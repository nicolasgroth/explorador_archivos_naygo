// Naygo — Deshacer en la UI: validez del historial en worker y ejecución por fases.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Tres responsabilidades, todas sin I/O en el hilo de UI:
// - Validez del historial: `undo::validate` (que consulta el disco) corre en un worker cuando
//   cambia el historial, termina una operación o se abre el panel Historial. El resultado se
//   cachea por entrada y se descarta si la entrada cambió; mientras, la fila dice «Comprobando…».
// - Arranque: antes de ejecutar (botón o Ctrl+Z) la entrada se revalida en un worker; recién con
//   ese resultado se arranca o se avisa el motivo.
// - Ejecución por fases: cada fase de `undo::to_requests` arranca sólo cuando terminaron todas las
//   operaciones de la anterior. Una fase con fallos o cancelación no lanza las siguientes. Al
//   terminar, las acciones completadas salen de la entrada: si no queda ninguna, la entrada queda
//   deshecha; si quedan, sigue disponible con lo que falta y un aviso dice cuántos pasos faltan.

use super::*;
use naygo_core::ops::undo::UndoBlock;
use naygo_core::path_identity::{key, PathIdentityKey};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// Cómo ve la UI una entrada del historial.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoStatus {
    /// Ya se deshizo entera.
    Undone,
    /// Se está revalidando para arrancar o sus operaciones están corriendo.
    Running,
    /// Aún no hay un resultado de validez vigente (el worker no respondió).
    Checking,
    /// Se puede deshacer (según la última comprobación).
    Ready,
    /// No se puede deshacer, con el motivo.
    Blocked(UndoBlock),
}

/// Aviso para el usuario; `WorkspaceCtrl` lo traduce a un toast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoNotice {
    /// Arrancó el deshacer de la entrada `label`.
    Started { label: String },
    /// Ctrl+Z sobre una entrada que ya se está deshaciendo.
    AlreadyRunning { label: String },
    /// Ctrl+Z sobre una entrada cuya validez aún se está comprobando.
    Checking { label: String },
    /// La entrada no se puede deshacer.
    Blocked { label: String, block: UndoBlock },
    /// Terminó, pero `remaining` pasos no se pudieron deshacer y quedan en la entrada.
    Partial { label: String, remaining: usize },
}

/// Deshacer que espera una respuesta: en la ruta original ya hay una carpeta con contenido.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeQuestion {
    pub entry_id: u64,
    pub label: String,
    pub path: PathBuf,
}

/// Función de validación inyectable (las pruebas cuentan llamadas y el hilo que las hace).
/// El segundo parámetro es el latido: se llama por cada acción comprobada.
pub(crate) type UndoValidator =
    Arc<dyn Fn(&[UndoAction], &dyn Fn()) -> Result<(), UndoBlock> + Send + Sync>;

/// Cuánto puede pasar una comprobación sin avanzar ni una acción antes de abandonarla. Deja
/// margen a un disco dormido que tiene que volver a girar.
const CHECK_STALL: Duration = Duration::from_secs(20);

/// Unidades (o recursos de red) que toca una entrada.
type Volumes = BTreeSet<String>;

/// Avance de un worker de comprobación. El worker conserva el contador mientras vive.
struct Probe {
    beats: Arc<AtomicU64>,
    seen: u64,
    since: Instant,
}

impl Probe {
    fn new() -> Self {
        Self {
            beats: Arc::default(),
            seen: 0,
            since: Instant::now(),
        }
    }

    /// ¿Lleva `stall` sin un solo avance?
    fn stalled(&mut self, stall: Duration) -> bool {
        let beats = self.beats.load(Ordering::Relaxed);
        if beats != self.seen {
            self.seen = beats;
            self.since = Instant::now();
        }
        self.since.elapsed() >= stall
    }
}

/// Una entrada enviada a comprobar que aún no responde.
struct CheckTarget {
    id: u64,
    stamp: u64,
    /// Ruta para el motivo si no llega un resultado.
    path: PathBuf,
    volumes: Volumes,
}

/// Tipo de operación de la que viene un resumen, para mapear resultados a acciones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UndoStep {
    Trash,
    Move,
    CreateDir,
    RemoveEmptyDirs,
    RestoreTrash,
}

impl UndoStep {
    fn of(kind: &OpKind) -> UndoStep {
        match kind {
            OpKind::TrashIfUnchanged { .. } | OpKind::Delete { .. } => UndoStep::Trash,
            OpKind::CreateDir { .. } | OpKind::CreateFile { .. } => UndoStep::CreateDir,
            OpKind::RemoveEmptyDirs => UndoStep::RemoveEmptyDirs,
            _ => UndoStep::Move,
        }
    }
}

/// Paso de un plan del deshacer: (origen, destino, es carpeta).
type PlanStep = (PathBuf, PathBuf, bool);

/// Resultado de validez de una entrada: (sello de la entrada al validar, resultado).
type Validity = (u64, Result<(), UndoBlock>);
/// Respuesta del worker de comprobación: (id de entrada, sello, resultado).
type CheckResult = (u64, u64, Result<(), UndoBlock>);

struct CheckBatch {
    generation: u64,
    /// Entradas sin respuesta todavía, en el orden en que se comprueban. Si el worker muere o se
    /// queda pegado, sus filas lo dicen en vez de seguir en «Comprobando…».
    pending: VecDeque<CheckTarget>,
    rx: Receiver<CheckResult>,
    probe: Probe,
}

/// Revalidación previa al arranque de una entrada.
struct PendingStart {
    entry_id: u64,
    stamp: u64,
    op_label: String,
    /// Validez y, si se puede deshacer, la carpeta con la que se mezclaría.
    rx: Receiver<(Result<(), UndoBlock>, Option<PathBuf>)>,
    probe: Probe,
}

/// Una fase pendiente: pedidos al motor y recibos de Papelera a restaurar.
struct UndoPhase {
    requests: Vec<OpRequest>,
    receipts: Vec<naygo_platform::trash::TrashReceipt>,
}

/// Un deshacer en curso.
struct UndoRun {
    entry_id: u64,
    op_label: String,
    phases: VecDeque<UndoPhase>,
    /// Operaciones de la fase actual (id estable y tipo).
    current: Vec<(u64, UndoStep)>,
    /// Resúmenes de todas las fases terminadas.
    results: Vec<(UndoStep, OpSummary)>,
}

/// Estado del deshacer en la UI (vive dentro de `OpsCtrl`).
pub struct UndoCoordinator {
    validity: HashMap<u64, Validity>,
    /// Sello por entrada: cambia cuando el deshacer modifica sus acciones (lo validado antes
    /// queda viejo). Las entradas sin sello tienen 0.
    stamps: HashMap<u64, u64>,
    next_stamp: u64,
    /// Sube al invalidar todo (abrir el panel Historial): descarta respuestas en vuelo.
    generation: u64,
    check: Option<CheckBatch>,
    check_requested: bool,
    /// Con el panel Historial a la vista se comprueban todas las entradas; si no, sólo la más
    /// reciente no deshecha (la que usaría Ctrl+Z).
    history_visible: bool,
    starts: Vec<PendingStart>,
    runs: Vec<UndoRun>,
    /// Terminales de las operaciones de un deshacer (id → terminó bien), los anota
    /// `settle_chained`.
    terminals: HashMap<u64, bool>,
    /// Pasos del plan de cada operación de un deshacer en curso (origen, destino, es carpeta),
    /// los anota [`UndoCoordinator::note_plan`] al arrancar el motor.
    plans: HashMap<u64, Vec<PlanStep>>,
    /// Operaciones de deshacer (de sus fases y sus reintentos) → entrada del historial. Dura lo
    /// que la op en el panel (se poda con él): «Reintentar» una de ellas liga el reintento a su
    /// entrada.
    op_entries: HashMap<u64, u64>,
    /// Reintentos de un paso del deshacer en curso: al terminar se aplican a su entrada.
    retries: HashSet<u64>,
    /// Operaciones que son de un deshacer, aunque su entrada ya no esté (salió del tope): sólo se
    /// podan con el panel ([`UndoCoordinator::retain_ops`]), nunca con [`UndoCoordinator::forget`].
    undo_ops: HashSet<u64>,
    notices: VecDeque<UndoNotice>,
    question: Option<MergeQuestion>,
    validator: UndoValidator,
    /// Comprobaciones abandonadas cuyo hilo sigue pegado en el sistema, con sus unidades: mientras
    /// viva, no se lanza otra que toque todas esas unidades (acota los hilos perdidos).
    stuck: Vec<(Volumes, Weak<AtomicU64>)>,
    stall: Duration,
}

impl Default for UndoCoordinator {
    fn default() -> Self {
        UndoCoordinator {
            validity: HashMap::new(),
            stamps: HashMap::new(),
            next_stamp: 1,
            generation: 0,
            check: None,
            check_requested: false,
            history_visible: false,
            starts: Vec::new(),
            runs: Vec::new(),
            terminals: HashMap::new(),
            plans: HashMap::new(),
            op_entries: HashMap::new(),
            retries: HashSet::new(),
            undo_ops: HashSet::new(),
            notices: VecDeque::new(),
            question: None,
            validator: Arc::new(|actions: &[UndoAction], beat: &dyn Fn()| {
                undo::validate_with_beat(actions, beat)
            }),
            stuck: Vec::new(),
            stall: CHECK_STALL,
        }
    }
}

impl UndoCoordinator {
    fn stamp(&self, id: u64) -> u64 {
        self.stamps.get(&id).copied().unwrap_or(0)
    }

    fn is_running(&self, id: u64) -> bool {
        self.starts.iter().any(|s| s.entry_id == id) || self.runs.iter().any(|r| r.entry_id == id)
    }

    /// Ids de las operaciones de las fases en curso: no se podan hasta leer su resumen.
    pub(crate) fn tracked_op_ids(&self) -> HashSet<u64> {
        self.runs
            .iter()
            .flat_map(|run| run.current.iter().map(|(id, _)| *id))
            .collect()
    }

    pub(crate) fn is_tracked(&self, op_id: u64) -> bool {
        self.runs
            .iter()
            .any(|run| run.current.iter().any(|(id, _)| *id == op_id))
    }

    /// Anota el terminal de una operación (sólo si pertenece a un deshacer en curso).
    pub(crate) fn note_terminal(&mut self, op_id: u64, clean: bool) {
        if self.is_tracked(op_id) {
            self.terminals.insert(op_id, clean);
        }
    }

    /// Anota los pasos de archivo (origen → destino) del plan de una operación de un deshacer en
    /// curso. Si la operación no termina limpia (p. ej. se cancela), lo que no alcanzó a intentar
    /// no aparece en su resumen; con esto se sabe qué faltó (ver [`with_unattempted_steps`]).
    pub(crate) fn note_plan(&mut self, op_id: u64, plan: &naygo_core::ops::OpPlan) {
        if !self.is_tracked(op_id) {
            return;
        }
        let steps = plan
            .steps
            .iter()
            .filter_map(|step| Some((step.from.clone()?, step.to.clone(), step.is_dir)))
            .collect();
        self.plans.insert(op_id, steps);
    }

    /// Abandona una comprobación que no avanza. Su hilo termina cuando el sistema responda.
    fn abandon(&mut self, volumes: Volumes, probe: &Probe) {
        self.stuck.push((volumes, Arc::downgrade(&probe.beats)));
    }

    /// ¿Sigue pegada una comprobación cuyas unidades están todas en `volumes`?
    fn is_stuck(&mut self, volumes: &Volumes) -> bool {
        self.stuck.retain(|(_, beats)| beats.strong_count() > 0);
        self.stuck
            .iter()
            .any(|(stuck, _)| stuck == volumes || (!stuck.is_empty() && stuck.is_subset(volumes)))
    }

    /// La entrada cambió: lo validado antes ya no vale.
    fn touch(&mut self, id: u64) {
        let stamp = self.next_stamp;
        self.next_stamp += 1;
        self.stamps.insert(id, stamp);
        self.validity.remove(&id);
    }

    /// La entrada salió del historial (tope): su validez y su sello ya no sirven.
    pub(crate) fn forget(&mut self, id: u64) {
        self.validity.remove(&id);
        self.stamps.remove(&id);
        let ops: Vec<u64> = self
            .op_entries
            .iter()
            .filter(|(_, entry)| **entry == id)
            .map(|(op, _)| *op)
            .collect();
        for op in ops {
            self.op_entries.remove(&op);
            self.retries.remove(&op);
        }
    }

    /// ¿La op `op_id` es de un deshacer (una fase o un reintento)? No registra historial, no
    /// lleva journal y su destino no cuenta como «reciente».
    pub(crate) fn is_undo_op(&self, op_id: u64) -> bool {
        self.undo_ops.contains(&op_id)
    }

    /// Marca la op `op_id` como de un deshacer sin ligarla a una entrada (el reintento de un paso
    /// cuya entrada ya salió del historial).
    pub(crate) fn mark_undo_op(&mut self, op_id: u64) {
        self.undo_ops.insert(op_id);
    }

    /// Liga la op de una fase a la entrada `entry_id` que está deshaciendo.
    fn link_phase_op(&mut self, op_id: u64, entry_id: u64) {
        self.op_entries.insert(op_id, entry_id);
        self.undo_ops.insert(op_id);
    }

    /// Entrada del historial de la op `op_id`, si es de un deshacer.
    pub(crate) fn entry_of(&self, op_id: u64) -> Option<u64> {
        self.op_entries.get(&op_id).copied()
    }

    /// Liga el reintento `retry_id` a la entrada `entry_id`: su resultado se le aplica al terminar.
    pub(crate) fn link_retry(&mut self, retry_id: u64, entry_id: u64) {
        self.link_phase_op(retry_id, entry_id);
        self.retries.insert(retry_id);
    }

    /// Olvida las ops que ya no están en el panel.
    pub(crate) fn retain_ops(&mut self, alive: &HashSet<u64>) {
        self.op_entries.retain(|op, _| alive.contains(op));
        self.retries.retain(|op| alive.contains(op));
        self.undo_ops.retain(|op| alive.contains(op));
    }

    /// ¿No hay nada del deshacer pendiente? (para dejar dormir el timer).
    pub(crate) fn idle(&self) -> bool {
        self.check.is_none()
            && !self.check_requested
            && self.starts.is_empty()
            && self.runs.is_empty()
    }
}

/// Unidades que toca una entrada: el prefijo de cada ruta (`D:`, `\\servidor\recurso`) o, sin
/// prefijo (Unix), sus tres primeros componentes (`/mnt/nas`).
fn volumes_of(actions: &[UndoAction]) -> Volumes {
    let mut volumes = Volumes::new();
    let mut add = |path: &Path| {
        let mut components = path.components();
        let volume = match components.next() {
            Some(std::path::Component::Prefix(prefix)) => {
                prefix.as_os_str().to_string_lossy().to_lowercase()
            }
            _ => path
                .components()
                .take(3)
                .collect::<PathBuf>()
                .to_string_lossy()
                .into_owned(),
        };
        volumes.insert(volume);
    };
    for action in actions {
        match action {
            UndoAction::MoveBack { now, back_to, .. } => {
                add(now);
                add(back_to);
            }
            UndoAction::RestoreDir { back_to: path }
            | UndoAction::Incomplete { path }
            | UndoAction::TrashCreated { path, .. }
            | UndoAction::TrashCreatedTree { root: path, .. }
            | UndoAction::KeptReplaced { path }
            | UndoAction::KeptExisting { path }
            | UndoAction::Unverifiable { path }
            | UndoAction::RemoveDirIfEmpty { path }
            | UndoAction::RestoreTrash { original: path, .. } => add(path),
        }
    }
    volumes
}

/// Ruta con la que se nombra una entrada en un motivo que no es de un paso concreto (la primera
/// que toca el deshacer).
fn reason_path(actions: &[UndoAction]) -> PathBuf {
    let Some(action) = actions.first() else {
        return PathBuf::new();
    };
    match action {
        UndoAction::TrashCreated { path, .. }
        | UndoAction::RemoveDirIfEmpty { path }
        | UndoAction::KeptReplaced { path }
        | UndoAction::KeptExisting { path }
        | UndoAction::Unverifiable { path }
        | UndoAction::Incomplete { path } => path.clone(),
        UndoAction::TrashCreatedTree { root, .. } => root.clone(),
        UndoAction::MoveBack { now, .. } => now.clone(),
        UndoAction::RestoreDir { back_to } => back_to.clone(),
        UndoAction::RestoreTrash { original, .. } => original.clone(),
    }
}

/// Recibos de Papelera de las `RestoreTrash` de una entrada. Mantenerlo aquí preserva la
/// frontera: core no depende de Windows.
pub(crate) fn trash_restore_receipts(
    actions: &[UndoAction],
) -> Vec<naygo_platform::trash::TrashReceipt> {
    actions
        .iter()
        .filter_map(|action| match action {
            UndoAction::RestoreTrash {
                original,
                trashed_path,
            } => Some(naygo_platform::trash::TrashReceipt {
                original: original.clone(),
                trashed_path: trashed_path.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// Completa el resumen de una operación del deshacer que no terminó limpia con los pasos de
/// archivo de su plan que no alcanzó a intentar (al cancelar, el motor corta sin informarlos),
/// como `Skipped`. Así [`remaining_after`] no da por devuelta una carpeta a la que le falta
/// contenido.
///
/// Sólo dentro de una carpeta en la que la operación llegó a hacer algo: si no tocó nada de esa
/// raíz, su `MoveBack` sigue entero, como unidad. Un paso cubierto por una carpeta que volvió
/// entera con un solo rename (su ancestro quedó `Done`) tampoco cuenta como pendiente. De las
/// carpetas sólo se agregan las que no tienen nada del plan adentro (vacías): las demás las rehace
/// la vuelta de su contenido y las del destino se quitan si quedan vacías. Sin I/O.
pub(crate) fn with_unattempted_steps(mut summary: OpSummary, steps: &[PlanStep]) -> OpSummary {
    let step_keys: HashSet<PathIdentityKey> = steps.iter().map(|(from, _, _)| key(from)).collect();
    // Raíz de un paso: su ancestro (o él mismo) más alto que también es un paso del plan.
    let root_of = |path: &Path| {
        path.ancestors()
            .filter(|ancestor| step_keys.contains(&key(ancestor)))
            .last()
            .map(key)
    };
    let mut reported = HashSet::new();
    let mut done = HashSet::new();
    let mut entered = HashSet::new();
    for item in &summary.items {
        let Some(src) = &item.src else { continue };
        reported.insert(key(src));
        if item.outcome == OpOutcome::Done {
            done.insert(key(src));
        }
        // Una carpeta cuya ruta estaba ocupada no se tocó: su `MoveBack` sigue entero.
        let untouched = item.is_dir
            && matches!(&item.outcome, OpOutcome::Failed(detail) if matches!(
                naygo_core::ops::parse_failure(detail),
                Some(naygo_core::ops::OpFailure::DestinationOccupied { .. })
            ));
        if let Some(root) = root_of(src).filter(|_| !untouched) {
            entered.insert(root);
        }
    }
    // Carpetas con algo del plan adentro: las rehace la vuelta de su contenido.
    let with_content: HashSet<PathIdentityKey> = steps
        .iter()
        .filter_map(|(from, _, _)| from.parent().map(key))
        .collect();
    for (from, to, is_dir) in steps {
        if (*is_dir && with_content.contains(&key(from))) || reported.contains(&key(from)) {
            continue;
        }
        if from
            .ancestors()
            .any(|ancestor| done.contains(&key(ancestor)))
        {
            continue;
        }
        if !root_of(from).is_some_and(|root| entered.contains(&root)) {
            continue;
        }
        summary.items.push(OpItem::new(
            to.clone(),
            OpOutcome::Skipped,
            Some(from.clone()),
        ));
    }
    summary
}

/// Lo que queda por deshacer de `actions` tras ejecutar sus fases con los resúmenes `results`,
/// y cuántos pasos se informan como no deshechos (0 = la entrada quedó deshecha entera).
///
/// Cada acción se da por completada según lo que informó su operación:
/// - `TrashCreated`: su ruta quedó `Done` en la Papelera;
/// - `TrashCreatedTree`: la raíz fue a la Papelera como unidad o, si no, cada archivo y cada
///   carpeta por separado (lo que falta queda como `TrashCreated`/`RemoveDirIfEmpty`);
/// - `MoveBack`: su origen (`now`) quedó `Done` en un Move/Rename y nada de lo que contenía quedó
///   sin volver (si no, queda un `MoveBack` por cada ítem que falta);
/// - `RestoreDir`: se creó la carpeta o algo volvió dentro de ella;
/// - `RemoveDirIfEmpty`: la fase de carpetas vacías la quitó o la dejó a propósito (con contenido
///   ajeno o ya ausente), salvo que dentro quede algo de esta entrada sin deshacer;
/// - `RestoreTrash`: volvió a su ruta original.
///
/// Un ítem omitido por «cambió desde la operación» (o fallido) queda en la entrada, con lo que
/// `validate` informará el motivo. Las acciones informativas se conservan sin contarse.
pub(crate) fn remaining_after(
    actions: &[UndoAction],
    results: &[(UndoStep, OpSummary)],
) -> (Vec<UndoAction>, usize) {
    let mut trashed = HashSet::new();
    let mut moved = HashSet::new();
    // Carpetas (origen del deshacer) con algo adentro que sí volvió.
    let mut moved_under: HashSet<PathIdentityKey> = HashSet::new();
    let mut restored = HashSet::new();
    let mut settled_dirs = HashSet::new();
    let mut reached: HashSet<PathIdentityKey> = HashSet::new();
    // Ítems de un Move que NO quedaron hechos, indexados por su origen y por cada carpeta que lo
    // contiene: una carpeta devuelta por pasos con la raíz `Done` y un hijo fallido no volvió.
    let mut unfinished: Vec<(&PathBuf, &PathBuf)> = Vec::new();
    let mut unfinished_under: HashMap<PathIdentityKey, Vec<usize>> = HashMap::new();
    // Lo que algún resultado dejó `Done` no queda sin terminar aunque otro lo informe fallido: un
    // «Reintentar» que termina con el deshacer aún en curso completa el paso fallido de su fase.
    let done_moves: HashSet<PathIdentityKey> = results
        .iter()
        .filter(|(step, _)| *step == UndoStep::Move)
        .flat_map(|(_, summary)| &summary.items)
        .filter(|item| item.outcome == OpOutcome::Done)
        .filter_map(|item| item.src.as_deref().map(key))
        .collect();
    // Subcarpetas (bajo el `now` de un `MoveBack`) con algo adentro que volvió: si el paso de su
    // carpeta no alcanzó a correr quedan vacías en el destino y se quitan con la raíz.
    let move_roots: HashSet<PathIdentityKey> = actions
        .iter()
        .filter_map(|action| match action {
            UndoAction::MoveBack { now, .. } => Some(key(now)),
            _ => None,
        })
        .collect();
    let mut emptied_subdirs: HashMap<PathIdentityKey, Vec<PathBuf>> = HashMap::new();
    let mut emptied_seen: HashSet<PathIdentityKey> = HashSet::new();
    for (step, summary) in results {
        for item in &summary.items {
            let done = item.outcome == OpOutcome::Done;
            if let (UndoStep::Move, true, Some(src)) = (step, done, &item.src) {
                let mut chain = Vec::new();
                for ancestor in src.ancestors().skip(1) {
                    let ancestor_key = key(ancestor);
                    if move_roots.contains(&ancestor_key) {
                        let subdirs = emptied_subdirs.entry(ancestor_key).or_default();
                        for dir in chain {
                            if emptied_seen.insert(key(dir)) {
                                subdirs.push(PathBuf::from(dir));
                            }
                        }
                        break;
                    }
                    chain.push(ancestor);
                }
            }
            if let (UndoStep::Move, false, Some(src)) = (step, done, &item.src) {
                if done_moves.contains(&key(src)) {
                    continue;
                }
                let index = unfinished.len();
                unfinished.push((src, &item.dest));
                for ancestor in src.ancestors() {
                    unfinished_under
                        .entry(key(ancestor))
                        .or_default()
                        .push(index);
                }
            }
            match step {
                UndoStep::Trash if done => {
                    trashed.insert(key(&item.dest));
                }
                UndoStep::Move if done => {
                    if let Some(src) = &item.src {
                        moved.insert(key(src));
                        for ancestor in src.ancestors().skip(1) {
                            if !moved_under.insert(key(ancestor)) {
                                break;
                            }
                        }
                    }
                }
                UndoStep::RemoveEmptyDirs
                    if matches!(item.outcome, OpOutcome::Done | OpOutcome::Skipped) =>
                {
                    settled_dirs.insert(key(&item.dest));
                }
                UndoStep::RestoreTrash if done => {
                    restored.insert(key(&item.dest));
                }
                _ => {}
            }
            if done && matches!(step, UndoStep::Move | UndoStep::CreateDir) {
                for ancestor in item.dest.ancestors() {
                    if !reached.insert(key(ancestor)) {
                        break;
                    }
                }
            }
        }
    }

    for subdirs in emptied_subdirs.values_mut() {
        subdirs.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
    }

    let mut pending: Vec<UndoAction> = Vec::new();
    let mut restore_dirs_seen: HashSet<PathIdentityKey> = HashSet::new();
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut informative: Vec<UndoAction> = Vec::new();
    for action in actions {
        match action {
            UndoAction::TrashCreated { path, .. } => {
                if !trashed.contains(&key(path)) {
                    pending.push(action.clone());
                }
            }
            UndoAction::TrashCreatedTree {
                root,
                files,
                dirs: tree_dirs,
            } => {
                if trashed.contains(&key(root)) {
                    continue;
                }
                let any_file_done = files.iter().any(|(file, _)| trashed.contains(&key(file)));
                let any_dir_settled = tree_dirs.iter().any(|d| settled_dirs.contains(&key(d)));
                if !any_file_done && !any_dir_settled {
                    // Nada de la carpeta se tocó (p. ej. falló la Papelera): sigue siendo una
                    // unidad para el próximo intento.
                    pending.push(action.clone());
                    continue;
                }
                for (file, fingerprint) in files {
                    if !trashed.contains(&key(file)) {
                        pending.push(UndoAction::TrashCreated {
                            path: file.clone(),
                            expected: Some(*fingerprint),
                        });
                    }
                }
                dirs.extend(tree_dirs.iter().cloned());
            }
            UndoAction::MoveBack { now, back_to, .. } => {
                let now_key = key(now);
                let left: Vec<usize> = unfinished_under
                    .get(&now_key)
                    .map(|indices| {
                        indices
                            .iter()
                            .copied()
                            .filter(|&i| key(unfinished[i].0) != now_key)
                            .collect()
                    })
                    .unwrap_or_default();
                if !left.is_empty() {
                    // Volvió a medias: queda lo que falta, ítem por ítem, y al final se quitan las
                    // carpetas del destino que queden vacías (de la más profunda a `now`). Las
                    // carpetas de origen que lo reciben se rehacen si faltan (`RestoreDir`, de
                    // `back_to` hacia adentro): sin ellas el resto quedaría trabado.
                    let root_key = key(back_to);
                    for &i in &left {
                        let src = unfinished[i].0;
                        for ancestor in src.ancestors().skip(1) {
                            dirs.push(ancestor.to_path_buf());
                            if key(ancestor) == now_key {
                                break;
                            }
                        }
                        let mut chain = Vec::new();
                        for ancestor in unfinished[i].1.ancestors().skip(1) {
                            chain.push(ancestor);
                            if key(ancestor) == root_key {
                                break;
                            }
                        }
                        if chain.last().is_some_and(|last| key(last) == root_key) {
                            for dir in chain.into_iter().rev() {
                                if restore_dirs_seen.insert(key(dir)) {
                                    pending.push(UndoAction::RestoreDir {
                                        back_to: dir.to_path_buf(),
                                    });
                                }
                            }
                        }
                    }
                    pending.extend(left.into_iter().map(|i| UndoAction::MoveBack {
                        now: unfinished[i].0.clone(),
                        back_to: unfinished[i].1.clone(),
                        expected: None,
                    }));
                    if let Some(subdirs) = emptied_subdirs.get(&now_key) {
                        dirs.extend(subdirs.iter().cloned());
                    }
                } else if moved.contains(&now_key) {
                    // Volvió entera.
                } else if moved_under.contains(&now_key) {
                    // Todo su contenido volvió pero la carpeta no se pudo retirar: moverla otra
                    // vez es imposible (su vuelta ya existe). Sólo queda quitarla si está vacía,
                    // con las subcarpetas cuyo paso no alcanzó a correr.
                    if let Some(subdirs) = emptied_subdirs.get(&now_key) {
                        dirs.extend(subdirs.iter().cloned());
                    }
                    dirs.push(now.clone());
                } else {
                    pending.push(action.clone());
                }
            }
            UndoAction::RestoreDir { back_to } => {
                if !reached.contains(&key(back_to)) {
                    pending.push(action.clone());
                }
            }
            UndoAction::RestoreTrash { original, .. } => {
                if !restored.contains(&key(original)) {
                    pending.push(action.clone());
                }
            }
            UndoAction::RemoveDirIfEmpty { path } => dirs.push(path.clone()),
            UndoAction::KeptReplaced { .. }
            | UndoAction::KeptExisting { .. }
            | UndoAction::Unverifiable { .. }
            | UndoAction::Incomplete { .. } => informative.push(action.clone()),
        }
    }

    // Carpetas que aún contienen algo de esta entrada sin deshacer: deben quedarse para cuando
    // eso se deshaga.
    let mut holds_pending = HashSet::new();
    for action in &pending {
        let path = match action {
            UndoAction::TrashCreated { path, .. } => path,
            UndoAction::TrashCreatedTree { root, .. } => root,
            UndoAction::MoveBack { now, .. } => now,
            _ => continue,
        };
        for ancestor in path.ancestors().skip(1) {
            if !holds_pending.insert(key(ancestor)) {
                break;
            }
        }
    }
    let mut seen = HashSet::new();
    let kept_dirs: Vec<UndoAction> = dirs
        .into_iter()
        .filter(|dir| {
            let k = key(dir);
            (!settled_dirs.contains(&k) || holds_pending.contains(&k)) && seen.insert(k)
        })
        .map(|path| UndoAction::RemoveDirIfEmpty { path })
        .collect();

    // Las carpetas vacías acompañan a lo pendiente: se cuentan sólo si es lo único que falta. Lo
    // mismo una carpeta a recrear: viene con lo que vuelve dentro de ella.
    let main_steps = pending
        .iter()
        .filter(|action| !matches!(action, UndoAction::RestoreDir { .. }))
        .count();
    let count = if main_steps > 0 {
        main_steps
    } else if !pending.is_empty() {
        pending.len()
    } else {
        kept_dirs.len()
    };
    let mut remaining = pending;
    remaining.extend(kept_dirs);
    if count > 0 {
        remaining.extend(informative);
    }
    (remaining, count)
}

impl OpsCtrl {
    /// Estado de deshacer de una entrada, sin tocar el disco.
    pub fn undo_status(&self, entry: &UndoEntry) -> UndoStatus {
        if entry.undone {
            return UndoStatus::Undone;
        }
        if self.undo.is_running(entry.id) {
            return UndoStatus::Running;
        }
        match self.undo.validity.get(&entry.id) {
            Some((stamp, result)) if *stamp == self.undo.stamp(entry.id) => match result {
                Ok(()) => UndoStatus::Ready,
                Err(block) => UndoStatus::Blocked(block.clone()),
            },
            _ => UndoStatus::Checking,
        }
    }

    /// Avisos pendientes para el usuario (se consumen una sola vez).
    pub fn take_undo_notices(&mut self) -> Vec<UndoNotice> {
        self.undo.notices.drain(..).collect()
    }

    /// Pide recomprobar la validez del historial en un worker (el historial cambió o terminó
    /// una operación que pudo mover rutas). Se agrupa: a lo sumo una comprobación en vuelo.
    pub(crate) fn request_undo_check(&mut self) {
        self.undo.check_requested = true;
    }

    /// El panel Historial está (o no) a la vista. Al aparecer, todo se recomprueba y las filas
    /// dicen «Comprobando…» hasta que el worker responda.
    pub fn set_history_visible(&mut self, visible: bool) {
        if visible && !self.undo.history_visible {
            self.undo.generation += 1;
            self.undo.validity.clear();
            self.undo.check_requested = true;
        }
        self.undo.history_visible = visible;
    }

    /// Reemplaza la validación (sólo pruebas: contar llamadas y el hilo que las hace).
    #[cfg(test)]
    pub(crate) fn set_undo_validator(&mut self, validator: UndoValidator) {
        self.undo.validator = validator;
    }

    /// Botón «Deshacer» del Historial (tras confirmar): revalida la entrada en un worker y, con
    /// ese resultado, arranca o avisa. `op_label` es la etiqueta de sus operaciones en el panel.
    /// Devuelve `true` si quedó algo en marcha. Si en la ruta original ya hay una carpeta con
    /// contenido, no arranca: deja la pregunta en [`Self::take_merge_question`].
    pub fn request_undo(&mut self, id: u64, op_label: String) -> bool {
        self.revalidate_and_start(id, op_label, false)
    }

    /// El usuario aceptó que lo que vuelve quede dentro de la carpeta que ya existe. Se revalida
    /// igual: entre la pregunta y la respuesta pudo aparecer un archivo con el mismo nombre.
    pub fn request_undo_into_existing(&mut self, id: u64, op_label: String) -> bool {
        self.revalidate_and_start(id, op_label, true)
    }

    /// Pregunta pendiente (se consume una sola vez).
    pub fn take_merge_question(&mut self) -> Option<MergeQuestion> {
        self.undo.question.take()
    }

    fn revalidate_and_start(&mut self, id: u64, op_label: String, merge_accepted: bool) -> bool {
        let Some(entry) = self.undo_history.iter().find(|e| e.id == id) else {
            return false;
        };
        if entry.undone || self.undo.is_running(id) {
            return false;
        }
        let actions = entry.actions.clone();
        let label = entry.label.clone();
        if self.undo.is_stuck(&volumes_of(&actions)) {
            let block = UndoBlock::CheckTimedOut {
                path: reason_path(&actions),
            };
            self.undo
                .notices
                .push_back(UndoNotice::Blocked { label, block });
            return true;
        }
        let stamp = self.undo.stamp(id);
        let validator = Arc::clone(&self.undo.validator);
        let (tx, rx) = std::sync::mpsc::channel();
        let probe = Probe::new();
        let beats = Arc::clone(&probe.beats);
        let spawned = std::thread::Builder::new()
            .name("naygo-undo-validate".into())
            .spawn(move || {
                let beat = || {
                    beats.fetch_add(1, Ordering::Relaxed);
                };
                let result = validator(&actions, &beat);
                let existing = if result.is_ok() && !merge_accepted {
                    undo::existing_folder(&actions, &beat)
                } else {
                    None
                };
                let _ = tx.send((result, existing));
            });
        if let Err(error) = spawned {
            crate::logging::log_line(&format!("no se pudo revalidar el deshacer: {error}"));
            return false;
        }
        self.undo.starts.push(PendingStart {
            entry_id: id,
            stamp,
            op_label,
            rx,
            probe,
        });
        true
    }

    /// Ctrl+Z: la entrada MÁS RECIENTE no deshecha. Si está bloqueada, comprobándose o ya
    /// deshaciéndose, sólo avisa (nunca deshace una anterior: para eso está el Historial).
    /// Devuelve `true` si arrancó la revalidación o dejó un aviso.
    pub fn request_undo_last(&mut self, op_label: impl Fn(&UndoEntry) -> String) -> bool {
        let Some(entry) = self.undo_history.iter().rev().find(|e| !e.undone) else {
            return false;
        };
        let label = entry.label.clone();
        let id = entry.id;
        match self.undo_status(entry) {
            UndoStatus::Ready => {
                let op_label = op_label(entry);
                self.request_undo(id, op_label)
            }
            UndoStatus::Running => {
                self.undo
                    .notices
                    .push_back(UndoNotice::AlreadyRunning { label });
                true
            }
            UndoStatus::Checking => {
                self.undo.notices.push_back(UndoNotice::Checking { label });
                self.request_undo_check();
                true
            }
            UndoStatus::Blocked(block) => {
                self.undo
                    .notices
                    .push_back(UndoNotice::Blocked { label, block });
                // El motivo pudo dejar de existir fuera de Naygo: el próximo Ctrl+Z ve el estado
                // recomprobado.
                self.request_undo_check();
                true
            }
            UndoStatus::Undone => false,
        }
    }

    /// Lanza un pedido de deshacer. Todos planifican en el worker (`spawn_plan`): ni el plan de
    /// un renombrado en lote toca el disco en el hilo de UI. Respeta el modo cola.
    fn start_undo_op(&mut self, req: OpRequest, label: String) -> u64 {
        self.prune_finished();
        if self.ops_mode == OpsMode::Queue && self.any_running() {
            return self.push_queued_req(req, label, false, Vec::new());
        }
        let id = self.alloc_op_id();
        self.start_planning(id, req, label, false, Vec::new());
        id
    }

    /// Avanza todo lo del deshacer: respuestas de validez, revalidaciones previas al arranque y
    /// fases. Lo llama `pump_ops` en cada vuelta; nunca hace I/O.
    pub(super) fn pump_undo(&mut self) {
        self.pump_undo_checks();
        self.pump_undo_starts();
        self.advance_undo_runs();
    }

    fn pump_undo_checks(&mut self) {
        if let Some(mut batch) = self.undo.check.take() {
            let current = batch.generation == self.undo.generation;
            let running = loop {
                match batch.rx.try_recv() {
                    Ok((id, stamp, result)) => {
                        batch.pending.retain(|target| target.id != id);
                        if current && stamp == self.undo.stamp(id) {
                            self.undo.validity.insert(id, (stamp, result));
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        if batch.pending.is_empty() {
                            break false;
                        }
                        if !batch.probe.stalled(self.undo.stall) {
                            break true;
                        }
                        // Se comprueban en orden: la primera sin respuesta es la pegada. Las demás
                        // se vuelven a pedir abajo, sin las que tocan las mismas unidades.
                        if let Some(target) = batch.pending.pop_front() {
                            crate::logging::log_line(
                                "la comprobación del deshacer no avanza: una unidad no responde",
                            );
                            self.undo.abandon(target.volumes, &batch.probe);
                            self.undo.check_requested = true;
                        }
                        break false;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        // Sin respuesta: no se deshace (fail-closed), pero la fila lo dice en vez
                        // de quedar en «Comprobando…». No se reintenta en bucle; el próximo cambio
                        // o Ctrl+Z lo vuelve a pedir.
                        if !batch.pending.is_empty() {
                            crate::logging::log_line(
                                "la comprobación del historial de deshacer se detuvo",
                            );
                        }
                        for target in batch.pending.drain(..) {
                            if current && target.stamp == self.undo.stamp(target.id) {
                                let block = UndoBlock::CheckStopped { path: target.path };
                                self.undo
                                    .validity
                                    .insert(target.id, (target.stamp, Err(block)));
                            }
                        }
                        break false;
                    }
                }
            };
            if running {
                self.undo.check = Some(batch);
            }
        }
        if !self.undo.check_requested || self.undo.check.is_some() {
            return;
        }
        self.undo.check_requested = false;
        let last_open = self
            .undo_history
            .iter()
            .rev()
            .find(|e| !e.undone)
            .map(|e| e.id);
        let mut targets: Vec<(u64, u64, Vec<UndoAction>)> = self
            .undo_history
            .iter()
            .filter(|e| !e.undone && !self.undo.is_running(e.id))
            .filter(|e| self.undo.history_visible || Some(e.id) == last_open)
            .map(|e| (e.id, self.undo.stamp(e.id), e.actions.clone()))
            .collect();
        let mut pending = VecDeque::new();
        targets.retain(|(id, stamp, actions)| {
            let path = reason_path(actions);
            let volumes = volumes_of(actions);
            if self.undo.is_stuck(&volumes) {
                let block = UndoBlock::CheckTimedOut { path };
                self.undo.validity.insert(*id, (*stamp, Err(block)));
                return false;
            }
            pending.push_back(CheckTarget {
                id: *id,
                stamp: *stamp,
                path,
                volumes,
            });
            true
        });
        if targets.is_empty() {
            return;
        }
        let validator = Arc::clone(&self.undo.validator);
        let (tx, rx) = std::sync::mpsc::channel();
        let probe = Probe::new();
        let beats = Arc::clone(&probe.beats);
        let spawned = std::thread::Builder::new()
            .name("naygo-undo-check".into())
            .spawn(move || {
                let beat = || {
                    beats.fetch_add(1, Ordering::Relaxed);
                };
                for (id, stamp, actions) in targets {
                    beat();
                    // Abandonada: nadie espera el resto.
                    if tx.send((id, stamp, validator(&actions, &beat))).is_err() {
                        break;
                    }
                }
            });
        match spawned {
            Ok(_) => {
                self.undo.check = Some(CheckBatch {
                    generation: self.undo.generation,
                    pending,
                    rx,
                    probe,
                });
            }
            Err(error) => crate::logging::log_line(&format!(
                "no se pudo comprobar el historial de deshacer: {error}"
            )),
        }
    }

    fn pump_undo_starts(&mut self) {
        let mut ready = Vec::new();
        // (entrada, ¿por tiempo?) de las que terminaron sin resultado.
        let mut stopped = Vec::new();
        let mut abandoned = Vec::new();
        let stall = self.undo.stall;
        self.undo
            .starts
            .retain_mut(|start| match start.rx.try_recv() {
                Ok(result) => {
                    ready.push((start.entry_id, start.stamp, start.op_label.clone(), result));
                    false
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if !start.probe.stalled(stall) {
                        return true;
                    }
                    // Se descarta el receptor: una respuesta tardía ya no puede arrancar el deshacer.
                    crate::logging::log_line("la revalidación del deshacer no avanza: se abandona");
                    stopped.push((start.entry_id, true));
                    abandoned.push((start.entry_id, Arc::downgrade(&start.probe.beats)));
                    false
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    crate::logging::log_line(
                        "la revalidación del deshacer se detuvo sin resultado",
                    );
                    stopped.push((start.entry_id, false));
                    false
                }
            });
        // Sin resultado no se deshace, pero se dice (Ctrl+Z no queda mudo).
        for (entry_id, beats) in abandoned {
            if let Some(entry) = self.undo_history.iter().find(|e| e.id == entry_id) {
                self.undo.stuck.push((volumes_of(&entry.actions), beats));
            }
        }
        for (entry_id, timed_out) in stopped {
            if let Some(entry) = self.undo_history.iter().find(|e| e.id == entry_id) {
                let path = reason_path(&entry.actions);
                let block = if timed_out {
                    UndoBlock::CheckTimedOut { path }
                } else {
                    UndoBlock::CheckStopped { path }
                };
                let label = entry.label.clone();
                self.undo
                    .notices
                    .push_back(UndoNotice::Blocked { label, block });
                self.request_undo_check();
            }
        }
        for (entry_id, stamp, op_label, (result, existing)) in ready {
            // La entrada pudo salir del historial (tope) o cambiar mientras se revalidaba.
            let Some(entry) = self.undo_history.iter().find(|e| e.id == entry_id) else {
                continue;
            };
            if entry.undone || stamp != self.undo.stamp(entry_id) {
                continue;
            }
            let label = entry.label.clone();
            self.undo.validity.insert(entry_id, (stamp, result.clone()));
            match (result, existing) {
                (Ok(()), None) => self.begin_undo_run(entry_id, op_label),
                (Ok(()), Some(path)) => {
                    self.undo.question = Some(MergeQuestion {
                        entry_id,
                        label,
                        path,
                    });
                }
                (Err(block), _) => self
                    .undo
                    .notices
                    .push_back(UndoNotice::Blocked { label, block }),
            }
        }
    }

    /// Arranca el deshacer ya validado de la entrada `entry_id`: arma sus fases y lanza la
    /// primera.
    pub(crate) fn begin_undo_run(&mut self, entry_id: u64, op_label: String) {
        let Some(entry) = self.undo_history.iter().find(|e| e.id == entry_id) else {
            return;
        };
        let label = entry.label.clone();
        let mut phases: VecDeque<UndoPhase> = undo::to_requests(&entry.actions)
            .into_iter()
            .map(|requests| UndoPhase {
                requests,
                receipts: Vec::new(),
            })
            .collect();
        let receipts = trash_restore_receipts(&entry.actions);
        if !receipts.is_empty() {
            match phases.front_mut() {
                Some(first) => first.receipts = receipts,
                None => phases.push_back(UndoPhase {
                    requests: Vec::new(),
                    receipts,
                }),
            }
        }
        self.undo.notices.push_back(UndoNotice::Started { label });
        self.undo.runs.push(UndoRun {
            entry_id,
            op_label,
            phases,
            current: Vec::new(),
            results: Vec::new(),
        });
        let idx = self.undo.runs.len() - 1;
        if !self.start_next_undo_phase(idx) {
            self.finish_undo_run(idx);
        }
    }

    /// Lanza la próxima fase del deshacer `idx`. `false` si no quedaba ninguna.
    fn start_next_undo_phase(&mut self, idx: usize) -> bool {
        while let Some(phase) = self.undo.runs[idx].phases.pop_front() {
            let label = self.undo.runs[idx].op_label.clone();
            let mut current = Vec::new();
            let entry_id = self.undo.runs[idx].entry_id;
            for req in phase.requests {
                let step = UndoStep::of(&req.kind);
                let id = self.start_undo_op(req, label.clone());
                self.undo.link_phase_op(id, entry_id);
                current.push((id, step));
            }
            if let Some(id) = self.start_trash_restore(phase.receipts, label) {
                self.undo.link_phase_op(id, entry_id);
                current.push((id, UndoStep::RestoreTrash));
            }
            if !current.is_empty() {
                self.undo.runs[idx].current = current;
                return true;
            }
        }
        false
    }

    /// Terminó la op `op_id`: si es un reintento de un paso del deshacer, su resultado se aplica a
    /// la entrada (a su deshacer en curso, si sigue corriendo). Lo que volvió sale de la entrada; si
    /// no queda nada, queda deshecha. Un reintento que vuelve a fallar la deja como estaba.
    pub(super) fn finish_undo_retry(&mut self, op_id: u64, kind: &OpKind, summary: &OpSummary) {
        if !self.undo.retries.remove(&op_id) {
            return;
        }
        let Some(entry_id) = self.undo.entry_of(op_id) else {
            return;
        };
        let result = (UndoStep::of(kind), summary.clone());
        if let Some(run) = self.undo.runs.iter_mut().find(|r| r.entry_id == entry_id) {
            run.results.push(result);
            return;
        }
        let Some(entry) = self.undo_history.iter_mut().find(|e| e.id == entry_id) else {
            return;
        };
        if entry.undone {
            return;
        }
        let (remaining, count) = remaining_after(&entry.actions, std::slice::from_ref(&result));
        if count == 0 {
            entry.undone = true;
        } else {
            entry.actions = remaining;
        }
        self.undo.touch(entry_id);
        self.request_undo_check();
    }

    /// Recoge las fases terminadas, lanza las siguientes y cierra los deshacer completos.
    fn advance_undo_runs(&mut self) {
        // Primero se leen TODOS los resúmenes (lanzar una fase poda el historial del panel).
        let mut finished_phases: Vec<(usize, bool)> = Vec::new();
        for idx in 0..self.undo.runs.len() {
            if self.undo.runs[idx].current.is_empty() {
                continue;
            }
            let mut collected = Vec::new();
            let mut all_clean = true;
            let mut all_ended = true;
            for (op_id, step) in &self.undo.runs[idx].current {
                let op = self.active_ops.iter().find(|o| o.id == *op_id);
                // Una op que no terminó limpia (cancelada) puede no informar lo que no intentó.
                let completed = |summary: OpSummary, clean: bool| match self.undo.plans.get(op_id) {
                    Some(steps) if !clean => with_unattempted_steps(summary, steps),
                    _ => summary,
                };
                match (self.undo.terminals.get(op_id), op) {
                    (Some(clean), Some(op)) if op.summary.is_some() => {
                        all_clean &= *clean;
                        let summary = op.summary.clone().unwrap_or_default();
                        collected.push((*step, completed(summary, *clean)));
                    }
                    // Cerrada sin terminal anotado (p. ej. un diálogo cancelado): no terminó bien.
                    (None, Some(op)) if op.summary.is_some() => {
                        all_clean = false;
                        let summary = op.summary.clone().unwrap_or_default();
                        collected.push((*step, completed(summary, false)));
                    }
                    // Ya no existe: nunca se sabrá qué hizo.
                    (_, None) => all_clean = false,
                    _ => all_ended = false,
                }
            }
            if !all_ended {
                continue;
            }
            let run = &mut self.undo.runs[idx];
            for (op_id, _) in std::mem::take(&mut run.current) {
                self.undo.terminals.remove(&op_id);
                self.undo.plans.remove(&op_id);
            }
            run.results.extend(collected);
            finished_phases.push((idx, all_clean));
        }
        // Después se lanza o se cierra, de atrás hacia adelante (cerrar quita del vector).
        for (idx, clean) in finished_phases.into_iter().rev() {
            let launched = clean && self.start_next_undo_phase(idx);
            if !launched {
                self.finish_undo_run(idx);
            }
        }
    }

    /// Cierra el deshacer `idx`: lo completado sale de la entrada; si no queda nada, la entrada
    /// queda deshecha; si queda algo, sigue disponible y se avisa cuántos pasos faltan.
    fn finish_undo_run(&mut self, idx: usize) {
        let run = self.undo.runs.remove(idx);
        for (op_id, _) in &run.current {
            self.undo.terminals.remove(op_id);
            self.undo.plans.remove(op_id);
        }
        // Lo que hizo el deshacer pudo cambiar la validez de otras entradas.
        self.request_undo_check();
        let Some(entry) = self.undo_history.iter_mut().find(|e| e.id == run.entry_id) else {
            return;
        };
        let (remaining, count) = remaining_after(&entry.actions, &run.results);
        if count == 0 {
            entry.undone = true;
            return;
        }
        let label = entry.label.clone();
        entry.actions = remaining;
        self.undo.touch(run.entry_id);
        self.undo.notices.push_back(UndoNotice::Partial {
            label,
            remaining: count,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naygo_core::ops::DestFingerprint;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    fn fp() -> DestFingerprint {
        DestFingerprint::read(std::env::current_exe().unwrap().as_path())
            .unwrap()
            .unwrap()
    }

    fn summary(items: Vec<OpItem>) -> OpSummary {
        OpSummary {
            items,
            ..Default::default()
        }
    }

    fn done(dest: &str, src: Option<&str>) -> OpItem {
        OpItem::new(p(dest), OpOutcome::Done, src.map(p))
    }

    #[test]
    fn todo_completado_deja_la_entrada_deshecha() {
        let actions = vec![
            UndoAction::MoveBack {
                now: p("D:/dst/a.txt"),
                back_to: p("D:/src/a.txt"),
                expected: None,
            },
            UndoAction::TrashCreated {
                path: p("D:/dst/b.txt"),
                expected: None,
            },
            UndoAction::RemoveDirIfEmpty {
                path: p("D:/dst/sub"),
            },
            UndoAction::KeptReplaced {
                path: p("D:/dst/c.txt"),
            },
        ];
        let results = vec![
            (
                UndoStep::Move,
                summary(vec![done("D:/src/a.txt", Some("D:/dst/a.txt"))]),
            ),
            (
                UndoStep::Trash,
                summary(vec![done("D:/dst/b.txt", Some("D:/dst/b.txt"))]),
            ),
            (
                UndoStep::RemoveEmptyDirs,
                summary(vec![OpItem::new(p("D:/dst/sub"), OpOutcome::Skipped, None)]),
            ),
        ];
        let (remaining, count) = remaining_after(&actions, &results);
        assert_eq!(count, 0, "{remaining:?}");
    }

    #[test]
    fn lo_omitido_por_cambio_queda_con_sus_carpetas() {
        let expected = Some(fp());
        let actions = vec![
            UndoAction::TrashCreated {
                path: p("D:/dst/sub/a.txt"),
                expected,
            },
            UndoAction::TrashCreated {
                path: p("D:/dst/sub/b.txt"),
                expected,
            },
            UndoAction::RemoveDirIfEmpty {
                path: p("D:/dst/sub"),
            },
            UndoAction::KeptReplaced {
                path: p("D:/dst/c.txt"),
            },
        ];
        let mut skipped = OpItem::new(p("D:/dst/sub/b.txt"), OpOutcome::Skipped, None);
        skipped.skip_reason = Some("cambió".into());
        let results = vec![
            (
                UndoStep::Trash,
                summary(vec![
                    done("D:/dst/sub/a.txt", Some("D:/dst/sub/a.txt")),
                    skipped,
                ]),
            ),
            (
                UndoStep::RemoveEmptyDirs,
                summary(vec![OpItem::new(p("D:/dst/sub"), OpOutcome::Skipped, None)]),
            ),
        ];
        let (remaining, count) = remaining_after(&actions, &results);
        assert_eq!(count, 1, "sólo el archivo cuenta: {remaining:?}");
        assert_eq!(
            remaining,
            vec![
                UndoAction::TrashCreated {
                    path: p("D:/dst/sub/b.txt"),
                    expected,
                },
                // La carpeta aún tiene algo de la entrada: se queda para después.
                UndoAction::RemoveDirIfEmpty {
                    path: p("D:/dst/sub"),
                },
                UndoAction::KeptReplaced {
                    path: p("D:/dst/c.txt"),
                },
            ]
        );
    }

    #[test]
    fn fase_no_ejecutada_deja_sus_acciones() {
        // La Papelera falló: la fase de carpetas no corrió. La carpeta creada entera sigue como
        // unidad y la carpeta vacía pendiente se queda.
        let tree = UndoAction::TrashCreatedTree {
            root: p("D:/dst/arbol"),
            files: vec![(p("D:/dst/arbol/x.txt"), fp())],
            dirs: vec![p("D:/dst/arbol")],
        };
        let actions = vec![
            tree.clone(),
            UndoAction::RemoveDirIfEmpty {
                path: p("D:/dst/vacia"),
            },
        ];
        let results = vec![(
            UndoStep::Trash,
            summary(vec![OpItem::new(
                p("D:/dst/arbol"),
                OpOutcome::Failed("acceso denegado".into()),
                None,
            )]),
        )];
        let (remaining, count) = remaining_after(&actions, &results);
        assert_eq!(count, 1);
        assert_eq!(
            remaining,
            vec![
                tree,
                UndoAction::RemoveDirIfEmpty {
                    path: p("D:/dst/vacia")
                }
            ]
        );
    }

    #[test]
    fn carpeta_restaurada_por_su_contenido_o_por_crearla() {
        let actions = vec![
            UndoAction::MoveBack {
                now: p("D:/dst/fotos/a.jpg"),
                back_to: p("D:/src/fotos/a.jpg"),
                expected: None,
            },
            UndoAction::RestoreDir {
                back_to: p("D:/src/fotos"),
            },
            UndoAction::RestoreDir {
                back_to: p("D:/src/vacia"),
            },
        ];
        let results = vec![
            (
                UndoStep::Move,
                summary(vec![done("D:/src/fotos/a.jpg", Some("D:/dst/fotos/a.jpg"))]),
            ),
            (
                UndoStep::CreateDir,
                summary(vec![done("D:/src/vacia", None)]),
            ),
        ];
        assert_eq!(remaining_after(&actions, &results).1, 0);
    }

    // --- Ejecución por fases contra el motor real (en un TempDir; nada va a la Papelera real) ---

    /// Bombea hasta que no quede nada en curso (operaciones ni deshacer).
    fn pump_all(c: &mut OpsCtrl) {
        for _ in 0..8000 {
            if c.pump_ops() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("las operaciones no terminaron");
    }

    fn real_fp(path: &Path) -> DestFingerprint {
        DestFingerprint::read(path).unwrap().unwrap()
    }

    /// Huella que NO coincide con `path` (la de otro archivo, de otro tamaño).
    fn other_fp(dir: &Path) -> DestFingerprint {
        let other = dir.join("otra-huella.bin");
        std::fs::write(&other, vec![1u8; 4321]).unwrap();
        real_fp(&other)
    }

    fn push_entry(c: &mut OpsCtrl, id: u64, label: &str, actions: Vec<UndoAction>) {
        c.undo_history.push(UndoEntry {
            id,
            label: label.into(),
            when_epoch_secs: 0,
            actions,
            undone: false,
        });
    }

    /// Una fase sólo arranca cuando terminó la anterior: mientras exista la op que quita carpetas
    /// vacías, todas las de la fase 1 (devolver y Papelera) ya terminaron. Al final la carpeta que
    /// la fase 1 vació se quitó.
    fn fases_en_orden(mode: OpsMode) {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let sub = tmp.path().join("destino").join("sub");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        let moved = sub.join("a.txt");
        std::fs::write(&moved, b"movido").unwrap();
        // Lo que el deshacer mandaría a la Papelera cambió: se omite sin llamar al Shell.
        let changed = tmp.path().join("destino").join("otro.txt");
        std::fs::write(&changed, b"del usuario").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.ops_mode = mode;
        push_entry(
            &mut c,
            1,
            "Mover",
            vec![
                UndoAction::MoveBack {
                    now: moved.clone(),
                    back_to: src.join("a.txt"),
                    expected: Some(real_fp(&moved)),
                },
                UndoAction::TrashCreated {
                    path: changed.clone(),
                    expected: Some(other_fp(tmp.path())),
                },
                UndoAction::RemoveDirIfEmpty { path: sub.clone() },
            ],
        );
        c.begin_undo_run(1, "Deshacer".into());
        for _ in 0..8000 {
            let idle = c.pump_ops();
            if c.active_ops
                .iter()
                .any(|o| matches!(o.plan_kind, OpKind::RemoveEmptyDirs))
            {
                assert!(
                    c.active_ops
                        .iter()
                        .filter(|o| !matches!(o.plan_kind, OpKind::RemoveEmptyDirs))
                        .all(|o| o.summary.is_some()),
                    "la fase de carpetas vacías arrancó antes de terminar la fase 1"
                );
            }
            if idle {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(std::fs::read(src.join("a.txt")).unwrap(), b"movido");
        assert!(!sub.exists(), "la carpeta vaciada por la fase 1 se quitó");
        assert_eq!(std::fs::read(&changed).unwrap(), b"del usuario");
        // Lo omitido por cambio queda en la entrada, que sigue disponible.
        let entry = &c.undo_history[0];
        assert!(!entry.undone);
        assert!(matches!(
            entry.actions.as_slice(),
            [UndoAction::TrashCreated { path, .. }] if *path == changed
        ));
        assert_eq!(
            c.take_undo_notices(),
            vec![
                UndoNotice::Started {
                    label: "Mover".into()
                },
                UndoNotice::Partial {
                    label: "Mover".into(),
                    remaining: 1
                }
            ]
        );
    }

    #[test]
    fn fases_en_orden_en_paralelo() {
        fases_en_orden(OpsMode::Parallel);
    }

    #[test]
    fn fases_en_orden_en_cola() {
        fases_en_orden(OpsMode::Queue);
    }

    /// Una fase con un fallo no lanza las siguientes: la carpeta vacía sigue ahí y la entrada
    /// queda disponible con todo lo que falta.
    fn fase_con_fallo_no_lanza_la_siguiente(mode: OpsMode) {
        let tmp = tempfile::tempdir().unwrap();
        let empty = tmp.path().join("vacia");
        std::fs::create_dir_all(&empty).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.ops_mode = mode;
        let actions = vec![
            // El origen ya no está: el renombrado falla al ejecutarse.
            UndoAction::MoveBack {
                now: tmp.path().join("no-existe.txt"),
                back_to: tmp.path().join("otra").join("nombre.txt"),
                expected: None,
            },
            UndoAction::RemoveDirIfEmpty {
                path: empty.clone(),
            },
        ];
        push_entry(&mut c, 7, "Renombrar", actions.clone());
        c.begin_undo_run(7, "Deshacer".into());
        pump_all(&mut c);
        assert!(empty.exists(), "la fase de carpetas vacías no corrió");
        assert!(
            !c.active_ops
                .iter()
                .any(|o| matches!(o.plan_kind, OpKind::RemoveEmptyDirs)),
            "no se lanzó la op de carpetas vacías"
        );
        let entry = &c.undo_history[0];
        assert!(!entry.undone);
        assert_eq!(entry.actions, actions);
        assert!(matches!(
            c.take_undo_notices().last(),
            Some(UndoNotice::Partial { remaining: 1, .. })
        ));
    }

    #[test]
    fn fase_con_fallo_no_lanza_la_siguiente_en_paralelo() {
        fase_con_fallo_no_lanza_la_siguiente(OpsMode::Parallel);
    }

    #[test]
    fn fase_con_fallo_no_lanza_la_siguiente_en_cola() {
        fase_con_fallo_no_lanza_la_siguiente(OpsMode::Queue);
    }

    #[test]
    fn deshacer_parcial_queda_disponible_con_lo_que_falta() {
        // Dos archivos vuelven en un mismo Move; uno fue reemplazado después de la op: el motor lo
        // omite («cambió») y sólo ése queda en la entrada. La recomprobación lo bloquea con motivo.
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let dst = tmp.path().join("destino");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let a = dst.join("a.txt");
        let b = dst.join("b.txt");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        push_entry(
            &mut c,
            3,
            "Mover",
            vec![
                UndoAction::MoveBack {
                    now: a.clone(),
                    back_to: src.join("a.txt"),
                    expected: Some(real_fp(&a)),
                },
                UndoAction::MoveBack {
                    now: b.clone(),
                    back_to: src.join("b.txt"),
                    expected: Some(other_fp(tmp.path())),
                },
            ],
        );
        c.begin_undo_run(3, "Deshacer".into());
        pump_all(&mut c);
        assert!(src.join("a.txt").exists() && !a.exists());
        assert!(b.exists() && !src.join("b.txt").exists(), "b no se tocó");
        let entry = c.undo_history[0].clone();
        assert!(!entry.undone, "queda disponible");
        assert!(matches!(
            entry.actions.as_slice(),
            [UndoAction::MoveBack { now, .. }] if *now == b
        ));
        assert!(matches!(
            c.undo_status(&entry),
            UndoStatus::Blocked(UndoBlock::Changed { .. })
        ));
    }

    #[test]
    fn deshacer_completo_marca_la_entrada_al_terminar_y_no_antes() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let dst = tmp.path().join("destino");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let a = dst.join("a.txt");
        std::fs::write(&a, b"a").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        push_entry(
            &mut c,
            4,
            "Mover",
            vec![UndoAction::MoveBack {
                now: a.clone(),
                back_to: src.join("a.txt"),
                expected: Some(real_fp(&a)),
            }],
        );
        pump_all(&mut c);
        assert!(c.request_undo(4, "Deshacer".into()));
        // Mientras se revalida y corre, la entrada está «deshaciendo»: no se ofrece otra vez.
        assert_eq!(
            c.undo_status(&c.undo_history[0].clone()),
            UndoStatus::Running
        );
        assert!(!c.undo_history[0].undone);
        assert!(
            !c.request_undo(4, "Deshacer".into()),
            "no se lanza dos veces"
        );
        assert!(c.request_undo_last(|_| "Deshacer".into()));
        assert!(matches!(
            c.take_undo_notices().as_slice(),
            [UndoNotice::AlreadyRunning { .. }]
        ));
        pump_all(&mut c);
        assert!(c.undo_history[0].undone);
        assert!(src.join("a.txt").exists());
    }

    #[test]
    fn ctrl_z_con_la_ultima_bloqueada_no_deshace_una_anterior() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let dst = tmp.path().join("destino");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let a = dst.join("a.txt");
        std::fs::write(&a, b"a").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        // La anterior se puede deshacer; la más reciente apunta a algo que ya no existe.
        push_entry(
            &mut c,
            1,
            "Mover",
            vec![UndoAction::MoveBack {
                now: a.clone(),
                back_to: src.join("a.txt"),
                expected: Some(real_fp(&a)),
            }],
        );
        push_entry(
            &mut c,
            2,
            "Copiar",
            vec![UndoAction::TrashCreated {
                path: dst.join("ya-no-esta.txt"),
                expected: None,
            }],
        );
        // Sin comprobación todavía: avisa «comprobando» y no hace nada más.
        assert!(c.request_undo_last(|_| "Deshacer".into()));
        assert!(matches!(
            c.take_undo_notices().as_slice(),
            [UndoNotice::Checking { label }] if label == "Copiar"
        ));
        pump_all(&mut c);
        assert!(c.request_undo_last(|_| "Deshacer".into()));
        assert!(matches!(
            c.take_undo_notices().as_slice(),
            [UndoNotice::Blocked { label, block: UndoBlock::Gone { .. } }] if label == "Copiar"
        ));
        pump_all(&mut c);
        assert!(
            a.exists() && !src.join("a.txt").exists(),
            "la anterior no se tocó"
        );
        assert!(!c.undo_history[0].undone && !c.undo_history[1].undone);
        assert!(c.active_ops.is_empty(), "no se lanzó ninguna operación");
    }

    #[test]
    fn la_validez_se_calcula_fuera_del_hilo_de_ui() {
        // Validador falso: cuenta llamadas y anota el hilo. Consultar el estado (lo que usan las
        // filas del Historial) nunca valida; la comprobación corre en otro hilo.
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::clone(&calls);
        let mut c = OpsCtrl::new(std::env::temp_dir());
        c.set_undo_validator(Arc::new(
            move |_actions: &[UndoAction], _beat: &dyn Fn()| {
                seen.lock().unwrap().push(std::thread::current().id());
                Err(UndoBlock::Gone {
                    path: PathBuf::from("Z:/x"),
                })
            },
        ));
        for id in 1..=3 {
            push_entry(
                &mut c,
                id,
                "Copiar",
                vec![UndoAction::TrashCreated {
                    path: PathBuf::from(format!("Z:/no-existe-{id}.txt")),
                    expected: None,
                }],
            );
        }
        c.set_history_visible(true);
        for entry in c.undo_history.clone() {
            assert_eq!(c.undo_status(&entry), UndoStatus::Checking);
        }
        assert!(calls.lock().unwrap().is_empty(), "consultar no valida");
        pump_all(&mut c);
        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 3, "una validación por entrada, en el worker");
        assert!(calls.iter().all(|t| *t != std::thread::current().id()));
        for entry in c.undo_history.clone() {
            assert!(matches!(c.undo_status(&entry), UndoStatus::Blocked(_)));
        }
    }

    #[test]
    fn sin_el_panel_historial_solo_se_comprueba_la_mas_reciente() {
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = Arc::clone(&count);
        let mut c = OpsCtrl::new(std::env::temp_dir());
        c.set_undo_validator(Arc::new(
            move |_actions: &[UndoAction], _beat: &dyn Fn()| {
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            },
        ));
        for id in 1..=3 {
            push_entry(&mut c, id, "Copiar", Vec::new());
        }
        c.request_undo_check();
        pump_all(&mut c);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(c.undo_status(&c.undo_history[2].clone()), UndoStatus::Ready);
        assert_eq!(
            c.undo_status(&c.undo_history[0].clone()),
            UndoStatus::Checking
        );
    }

    // ─────────────── Correcciones de la revisión 2b ───────────────

    #[test]
    fn carpeta_que_volvio_a_medias_no_queda_deshecha() {
        // El rename de la carpeta falló y el motor la devolvió por pasos: la raíz salió `Done`
        // (su carpeta origen se aceptó aunque no quedó vacía) pero un hijo falló.
        let actions = vec![UndoAction::MoveBack {
            now: p("D:/dst/fotos"),
            back_to: p("D:/src/fotos"),
            expected: None,
        }];
        let mut root = done("D:/src/fotos", Some("D:/dst/fotos"));
        root.is_dir = true;
        let results = vec![(
            UndoStep::Move,
            summary(vec![
                done("D:/src/fotos/a.jpg", Some("D:/dst/fotos/a.jpg")),
                OpItem::new(
                    p("D:/src/fotos/viaje/b.jpg"),
                    OpOutcome::Failed("en uso".into()),
                    Some(p("D:/dst/fotos/viaje/b.jpg")),
                ),
                root,
            ]),
        )];
        let (remaining, count) = remaining_after(&actions, &results);
        assert_eq!(count, 1, "{remaining:?}");
        assert!(remaining.contains(&UndoAction::MoveBack {
            now: p("D:/dst/fotos/viaje/b.jpg"),
            back_to: p("D:/src/fotos/viaje/b.jpg"),
            expected: None,
        }));
        // Sus carpetas de origen se rehacen si faltan (no cuentan como pasos aparte).
        for dir in ["D:/src/fotos", "D:/src/fotos/viaje"] {
            assert!(
                remaining.contains(&UndoAction::RestoreDir { back_to: p(dir) }),
                "{dir}: {remaining:?}"
            );
        }
        // Al final se quitan las carpetas que quedan vacías en el destino (si quedan vacías).
        for dir in ["D:/dst/fotos/viaje", "D:/dst/fotos"] {
            assert!(
                remaining.contains(&UndoAction::RemoveDirIfEmpty { path: p(dir) }),
                "{dir}: {remaining:?}"
            );
        }
        assert_eq!(remaining.len(), 5, "{remaining:?}");
    }

    #[test]
    fn carpeta_cuyo_contenido_volvio_pero_la_raiz_fallo_no_queda_imposible() {
        // Todo lo de adentro volvió; la carpeta del destino no se pudo retirar por otro motivo.
        // Volver a moverla es imposible (su vuelta ya existe): sólo queda quitarla si está vacía.
        let actions = vec![UndoAction::MoveBack {
            now: p("D:/dst/fotos"),
            back_to: p("D:/src/fotos"),
            expected: None,
        }];
        let mut root = OpItem::new(
            p("D:/src/fotos"),
            OpOutcome::Failed("acceso denegado".into()),
            Some(p("D:/dst/fotos")),
        );
        root.is_dir = true;
        let results = vec![(
            UndoStep::Move,
            summary(vec![
                done("D:/src/fotos/a.jpg", Some("D:/dst/fotos/a.jpg")),
                root,
            ]),
        )];
        let (remaining, count) = remaining_after(&actions, &results);
        assert_eq!(
            remaining,
            vec![UndoAction::RemoveDirIfEmpty {
                path: p("D:/dst/fotos")
            }]
        );
        assert_eq!(count, 1);
    }

    /// Una carpeta devuelta por pasos y CANCELADA a mitad: el motor no informa los pasos que no
    /// alcanzó a intentar. Lo que no volvió sigue en la entrada (no se da por devuelto).
    #[test]
    fn carpeta_cancelada_a_mitad_conserva_lo_que_no_se_intento() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        push_entry(
            &mut c,
            5,
            "Mover",
            vec![UndoAction::MoveBack {
                now: p("D:/dst/fotos"),
                back_to: p("D:/src/fotos"),
                expected: None,
            }],
        );
        let step = |from: &str, to: &str, is_dir: bool| naygo_core::ops::OpStep {
            from: Some(p(from)),
            to: p(to),
            bytes: 0,
            is_dir,
            planned_failure: None,
        };
        // Postorden, como lo planifica un Move: el contenido antes que su carpeta.
        let plan = naygo_core::ops::OpPlan {
            steps: vec![
                step("D:/dst/fotos/a.jpg", "D:/src/fotos/a.jpg", false),
                step(
                    "D:/dst/fotos/viaje/b.jpg",
                    "D:/src/fotos/viaje/b.jpg",
                    false,
                ),
                step("D:/dst/fotos/viaje", "D:/src/fotos/viaje", true),
                step("D:/dst/fotos/c.jpg", "D:/src/fotos/c.jpg", false),
                step("D:/dst/fotos", "D:/src/fotos", true),
            ],
            total_bytes: 0,
            total_files: 3,
            allow_directory_rename: true,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        };
        let mut op = crate::ops_ctrl::test_active_op(77);
        let (tx, rx) = std::sync::mpsc::channel::<OpMsg>();
        op.rx = Some(rx);
        c.active_ops.push(op);
        c.undo.runs.push(UndoRun {
            entry_id: 5,
            op_label: "Deshacer".into(),
            phases: VecDeque::new(),
            current: vec![(77, UndoStep::Move)],
            results: Vec::new(),
        });
        c.undo.note_plan(77, &plan);
        // Sólo alcanzó a devolver a.jpg antes de cancelar.
        tx.send(OpMsg::Cancelled(summary(vec![done(
            "D:/src/fotos/a.jpg",
            Some("D:/dst/fotos/a.jpg"),
        )])))
        .unwrap();
        drop(tx);
        pump_all(&mut c);
        let entry = &c.undo_history[0];
        assert!(!entry.undone);
        for (now, back_to) in [
            ("D:/dst/fotos/viaje/b.jpg", "D:/src/fotos/viaje/b.jpg"),
            ("D:/dst/fotos/c.jpg", "D:/src/fotos/c.jpg"),
        ] {
            assert!(
                entry.actions.contains(&UndoAction::MoveBack {
                    now: p(now),
                    back_to: p(back_to),
                    expected: None,
                }),
                "{now}: {:?}",
                entry.actions
            );
        }
        assert!(!entry.actions.iter().any(|action| matches!(
            action,
            UndoAction::MoveBack { now, .. } if *now == p("D:/dst/fotos/a.jpg")
        )));
    }

    /// Sin nada intentado en una raíz, su `MoveBack` queda entero; lo que vino con una carpeta
    /// movida con un solo rename no queda pendiente.
    #[test]
    fn lo_no_intentado_solo_cuenta_dentro_de_una_raiz_tocada() {
        let steps: Vec<PlanStep> = vec![
            (p("D:/dst/a/x.txt"), p("D:/src/a/x.txt"), false),
            (p("D:/dst/a"), p("D:/src/a"), true),
            (p("D:/dst/b/y.txt"), p("D:/src/b/y.txt"), false),
            (p("D:/dst/b"), p("D:/src/b"), true),
        ];
        // Cancelada antes de empezar: nada que agregar.
        assert!(with_unattempted_steps(summary(Vec::new()), &steps)
            .items
            .is_empty());
        // `a` volvió entera con un rename (sus hijos no se informan) y `b` no se tocó.
        let mut root = done("D:/src/a", Some("D:/dst/a"));
        root.is_dir = true;
        let completed = with_unattempted_steps(summary(vec![root]), &steps);
        assert_eq!(completed.items.len(), 1, "{:?}", completed.items);
    }

    /// Tras cancelar a mitad, lo que quedó se puede deshacer de verdad: sus carpetas de origen
    /// se rehacen (no queda trabado por «falta la carpeta») y una subcarpeta vacía no intentada
    /// también vuelve.
    #[test]
    fn lo_que_quedo_tras_cancelar_se_deshace_con_sus_carpetas() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src").join("fotos");
        let dst = tmp.path().join("dst").join("fotos");
        std::fs::create_dir_all(dst.join("viaje")).unwrap();
        std::fs::create_dir_all(dst.join("vacia")).unwrap();
        std::fs::write(dst.join("viaje").join("b.jpg"), b"b").unwrap();
        std::fs::write(dst.join("c.jpg"), b"c").unwrap();
        // a.jpg ya volvió antes de cancelar (su carpeta de origen se creó para recibirlo).
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.jpg"), b"a").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        push_entry(
            &mut c,
            5,
            "Mover",
            vec![UndoAction::MoveBack {
                now: dst.clone(),
                back_to: src.clone(),
                expected: None,
            }],
        );
        let step = |from: PathBuf, to: PathBuf, is_dir: bool| naygo_core::ops::OpStep {
            from: Some(from),
            to,
            bytes: 0,
            is_dir,
            planned_failure: None,
        };
        let plan = naygo_core::ops::OpPlan {
            steps: vec![
                step(dst.join("a.jpg"), src.join("a.jpg"), false),
                step(dst.join("vacia"), src.join("vacia"), true),
                step(
                    dst.join("viaje").join("b.jpg"),
                    src.join("viaje").join("b.jpg"),
                    false,
                ),
                step(dst.join("viaje"), src.join("viaje"), true),
                step(dst.join("c.jpg"), src.join("c.jpg"), false),
                step(dst.clone(), src.clone(), true),
            ],
            total_bytes: 0,
            total_files: 3,
            allow_directory_rename: true,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        };
        let mut op = crate::ops_ctrl::test_active_op(77);
        let (tx, rx) = std::sync::mpsc::channel::<OpMsg>();
        op.rx = Some(rx);
        c.active_ops.push(op);
        c.undo.runs.push(UndoRun {
            entry_id: 5,
            op_label: "Deshacer".into(),
            phases: VecDeque::new(),
            current: vec![(77, UndoStep::Move)],
            results: Vec::new(),
        });
        c.undo.note_plan(77, &plan);
        tx.send(OpMsg::Cancelled(summary(vec![OpItem::new(
            src.join("a.jpg"),
            OpOutcome::Done,
            Some(dst.join("a.jpg")),
        )])))
        .unwrap();
        drop(tx);
        pump_all(&mut c);
        let actions = c.undo_history[0].actions.clone();
        assert!(!c.undo_history[0].undone);
        assert_eq!(undo::validate(&actions), Ok(()), "{actions:?}");
        c.begin_undo_run(5, "Deshacer".into());
        pump_all(&mut c);
        assert_eq!(
            std::fs::read(src.join("viaje").join("b.jpg")).unwrap(),
            b"b"
        );
        assert_eq!(std::fs::read(src.join("c.jpg")).unwrap(), b"c");
        assert!(src.join("vacia").is_dir(), "la subcarpeta vacía volvió");
        assert!(!dst.exists(), "el destino quedó vacío y se quitó");
        assert!(c.undo_history[0].undone, "{:?}", c.undo_history[0].actions);
    }

    /// Un reintento que termina mientras el deshacer de su entrada sigue corriendo: el hijo de la
    /// carpeta que falló en la fase y volvió con el reintento no queda pendiente.
    #[test]
    fn reintento_que_termina_con_el_deshacer_en_curso_no_retraba_la_entrada() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        push_entry(
            &mut c,
            5,
            "Mover",
            vec![
                UndoAction::MoveBack {
                    now: p("D:/dst/fotos"),
                    back_to: p("D:/src/fotos"),
                    expected: None,
                },
                UndoAction::MoveBack {
                    now: p("D:/dst/x.txt"),
                    back_to: p("D:/otro/x.txt"),
                    expected: None,
                },
            ],
        );
        let fake = |c: &mut OpsCtrl, id: u64| {
            let mut op = crate::ops_ctrl::test_active_op(id);
            let (tx, rx) = std::sync::mpsc::channel::<OpMsg>();
            op.rx = Some(rx);
            c.active_ops.push(op);
            tx
        };
        let tx_fotos = fake(&mut c, 77);
        let tx_x = fake(&mut c, 78);
        c.undo.runs.push(UndoRun {
            entry_id: 5,
            op_label: "Deshacer".into(),
            phases: VecDeque::new(),
            current: vec![(77, UndoStep::Move), (78, UndoStep::Move)],
            results: Vec::new(),
        });
        let mut root = done("D:/src/fotos", Some("D:/dst/fotos"));
        root.is_dir = true;
        tx_fotos
            .send(OpMsg::Done(summary(vec![
                done("D:/src/fotos/a.jpg", Some("D:/dst/fotos/a.jpg")),
                OpItem::new(
                    p("D:/src/fotos/b.jpg"),
                    OpOutcome::Failed("en uso".into()),
                    Some(p("D:/dst/fotos/b.jpg")),
                ),
                root,
            ])))
            .unwrap();
        drop(tx_fotos);
        // El reintento de b.jpg termina antes que la op de x.txt.
        let tx_retry = fake(&mut c, 90);
        c.undo.link_retry(90, 5);
        tx_retry
            .send(OpMsg::Done(summary(vec![done(
                "D:/src/fotos/b.jpg",
                Some("D:/dst/fotos/b.jpg"),
            )])))
            .unwrap();
        drop(tx_retry);
        for _ in 0..20 {
            c.pump_ops();
        }
        assert!(!c.undo_history[0].undone, "x.txt todavía no terminó");
        tx_x.send(OpMsg::Done(summary(vec![done(
            "D:/otro/x.txt",
            Some("D:/dst/x.txt"),
        )])))
        .unwrap();
        drop(tx_x);
        pump_all(&mut c);
        assert!(c.undo_history[0].undone, "{:?}", c.undo_history[0].actions);
    }

    /// Todo el contenido volvió pero los pasos de sus carpetas no alcanzaron a correr: las
    /// subcarpetas del destino también se quitan si quedan vacías, no sólo la raíz.
    #[test]
    fn subcarpetas_vaciadas_se_quitan_aunque_su_paso_no_corriera() {
        let actions = vec![UndoAction::MoveBack {
            now: p("D:/dst/fotos"),
            back_to: p("D:/src/fotos"),
            expected: None,
        }];
        let results = vec![(
            UndoStep::Move,
            summary(vec![
                done("D:/src/fotos/a.jpg", Some("D:/dst/fotos/a.jpg")),
                done("D:/src/fotos/viaje/b.jpg", Some("D:/dst/fotos/viaje/b.jpg")),
            ]),
        )];
        let (remaining, _) = remaining_after(&actions, &results);
        for dir in ["D:/dst/fotos", "D:/dst/fotos/viaje"] {
            assert!(
                remaining.contains(&UndoAction::RemoveDirIfEmpty { path: p(dir) }),
                "{dir}: {remaining:?}"
            );
        }
    }

    /// «Reintentar» no ofrece lo de una carpeta del destino que no se pudo crear, pero sí lo de una
    /// que se creó y sólo no pudo retirar la de origen.
    #[test]
    fn reintentar_distingue_carpeta_no_creada_de_origen_conservado() {
        let offer_with = |dir_failure: String| {
            let mut c = OpsCtrl::new(std::env::temp_dir());
            let mut op = crate::ops_ctrl::test_active_op(50);
            op.rx = None;
            op.request = Some(naygo_core::ops::transfer(
                true,
                vec![p("D:/dst/carpeta")],
                p("D:/src"),
            ));
            op.size_map.insert(p("D:/dst/carpeta/a.txt"), 1);
            let mut dir = OpItem::new(
                p("D:/src/carpeta"),
                OpOutcome::Failed(dir_failure),
                Some(p("D:/dst/carpeta")),
            );
            dir.is_dir = true;
            op.summary = Some(summary(vec![
                OpItem::new(
                    p("D:/src/carpeta/a.txt"),
                    OpOutcome::Failed("en uso".into()),
                    Some(p("D:/dst/carpeta/a.txt")),
                ),
                dir,
            ]));
            c.active_ops.push(op);
            c.retry_files(50).map(|offer| offer.files.len())
        };
        assert_eq!(
            offer_with("Cannot create a file when that file already exists.".into()),
            None
        );
        assert_eq!(
            offer_with(naygo_core::ops::dir_source_kept_failure("Acceso denegado")),
            Some(1)
        );
    }

    #[test]
    fn una_carpeta_restaurada_no_cuenta_como_paso_aparte() {
        let actions = vec![
            UndoAction::MoveBack {
                now: p("D:/dst/fotos/a.jpg"),
                back_to: p("D:/src/fotos/a.jpg"),
                expected: None,
            },
            UndoAction::RestoreDir {
                back_to: p("D:/src/fotos"),
            },
        ];
        let results = vec![(
            UndoStep::Move,
            summary(vec![OpItem::new(
                p("D:/src/fotos/a.jpg"),
                OpOutcome::Failed("en uso".into()),
                Some(p("D:/dst/fotos/a.jpg")),
            )]),
        )];
        let (remaining, count) = remaining_after(&actions, &results);
        assert_eq!(count, 1, "un solo paso pendiente: {remaining:?}");
        assert_eq!(remaining.len(), 2);
    }

    #[test]
    fn un_destino_ocupado_falla_con_motivo_y_no_se_pisa() {
        // Entre validar y ejecutar, algo ocupó la ruta de vuelta: el deshacer no la reemplaza.
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let dst = tmp.path().join("destino");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let a = dst.join("a.txt");
        std::fs::write(&a, b"movido").unwrap();
        std::fs::write(src.join("a.txt"), b"ocupante").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        let action = UndoAction::MoveBack {
            now: a.clone(),
            back_to: src.join("a.txt"),
            expected: Some(real_fp(&a)),
        };
        push_entry(&mut c, 5, "Mover", vec![action.clone()]);
        c.begin_undo_run(5, "Deshacer".into());
        pump_all(&mut c);
        assert_eq!(std::fs::read(src.join("a.txt")).unwrap(), b"ocupante");
        assert_eq!(std::fs::read(&a).unwrap(), b"movido");
        let item = c
            .active_ops
            .iter()
            .filter_map(|o| o.summary.as_ref())
            .flat_map(|s| s.items.iter())
            .find(|i| i.src.as_deref() == Some(a.as_path()))
            .expect("ítem del deshacer");
        let OpOutcome::Failed(detail) = &item.outcome else {
            panic!("{item:?}");
        };
        assert!(
            matches!(
                naygo_core::ops::parse_failure(detail),
                Some(naygo_core::ops::OpFailure::DestinationOccupied { .. })
            ),
            "{detail}"
        );
        assert_eq!(c.undo_history[0].actions, vec![action]);
        assert!(!c.undo_history[0].undone);
    }

    /// Un paso del deshacer que falló por una ruta ocupada se puede reintentar desde su fila, con
    /// las huellas heredadas y sin reemplazar nada; el reintento no crea entradas de historial.
    #[test]
    fn un_paso_fallido_del_deshacer_ofrece_reintentar_sin_crear_historial() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let dst = tmp.path().join("destino");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let a = dst.join("a.txt");
        std::fs::write(&a, b"movido").unwrap();
        std::fs::write(src.join("a.txt"), b"ocupante").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        push_entry(
            &mut c,
            6,
            "Mover",
            vec![UndoAction::MoveBack {
                now: a.clone(),
                back_to: src.join("a.txt"),
                expected: Some(real_fp(&a)),
            }],
        );
        c.begin_undo_run(6, "Deshacer".into());
        pump_all(&mut c);
        let op_id = c
            .active_ops
            .iter()
            .find(|o| {
                o.summary.as_ref().is_some_and(|s| {
                    s.items
                        .iter()
                        .any(|i| i.src.as_deref() == Some(a.as_path()))
                })
            })
            .map(|o| o.id)
            .expect("op del deshacer");
        let offer = c.retry_files(op_id).expect("se ofrece reintentar");
        assert_eq!(offer.conflict, ConflictPolicy::FailIfOccupied);
        assert_eq!(offer.guards, vec![(a.clone(), real_fp(&a))]);
        assert_eq!(offer.files.len(), 1);
        // El usuario libera la ruta y reintenta: vuelve, sin agregar entradas.
        std::fs::remove_file(src.join("a.txt")).unwrap();
        let review = naygo_core::ops::retry::review(offer.files, &CancellationToken::new())
            .expect("revisión");
        c.start_retry(
            op_id,
            review.plan(&offer.guards),
            offer.kind,
            "Reintentar".into(),
            offer.conflict,
        )
        .expect("reintento");
        pump_all(&mut c);
        assert_eq!(std::fs::read(src.join("a.txt")).unwrap(), b"movido");
        assert!(!a.exists());
        assert_eq!(c.undo_history.len(), 1, "{:?}", c.undo_history);
    }

    /// Deshacer [a, b]: `a` falla por una ruta ocupada y `b` vuelve. Un reintento que vuelve a
    /// fallar deja la entrada como estaba; uno que funciona la deja deshecha (no trabada en un
    /// `MoveBack` que ya volvió). El reintento no lleva journal.
    #[test]
    fn reintentar_un_paso_del_deshacer_completa_su_entrada() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let dst = tmp.path().join("destino");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let a = dst.join("a.txt");
        let b = dst.join("b.txt");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        std::fs::write(src.join("a.txt"), b"ocupante").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        let move_a = UndoAction::MoveBack {
            now: a.clone(),
            back_to: src.join("a.txt"),
            expected: Some(real_fp(&a)),
        };
        push_entry(
            &mut c,
            7,
            "Mover",
            vec![
                move_a.clone(),
                UndoAction::MoveBack {
                    now: b.clone(),
                    back_to: src.join("b.txt"),
                    expected: Some(real_fp(&b)),
                },
            ],
        );
        c.begin_undo_run(7, "Deshacer".into());
        pump_all(&mut c);
        assert_eq!(std::fs::read(src.join("b.txt")).unwrap(), b"b");
        assert_eq!(c.undo_history[0].actions, vec![move_a.clone()]);
        let failed_op = |c: &OpsCtrl| {
            c.active_ops
                .iter()
                .rev()
                .find(|o| {
                    o.summary.as_ref().is_some_and(|s| {
                        s.items.iter().any(|i| {
                            i.src.as_deref() == Some(a.as_path())
                                && matches!(i.outcome, OpOutcome::Failed(_))
                        })
                    })
                })
                .map(|o| o.id)
                .expect("op con a fallido")
        };
        let retry = |c: &mut OpsCtrl, origin: u64| {
            let offer = c.retry_files(origin).expect("se ofrece reintentar");
            let review = naygo_core::ops::retry::review(offer.files, &CancellationToken::new())
                .expect("revisión");
            let id = c
                .start_retry(
                    origin,
                    review.plan(&offer.guards),
                    offer.kind,
                    "Reintentar".into(),
                    offer.conflict,
                )
                .expect("reintento");
            let op = c.active_ops.iter().find(|o| o.id == id).unwrap();
            assert!(
                op.journal_id.is_none(),
                "el reintento del deshacer no lleva journal"
            );
            pump_all(c);
        };
        // Sigue ocupada: el reintento vuelve a fallar y la entrada queda igual.
        let first = failed_op(&c);
        retry(&mut c, first);
        assert_eq!(std::fs::read(src.join("a.txt")).unwrap(), b"ocupante");
        assert_eq!(c.undo_history[0].actions, vec![move_a]);
        assert!(!c.undo_history[0].undone);
        // Liberada: el reintento (de la op del reintento anterior) la completa.
        std::fs::remove_file(src.join("a.txt")).unwrap();
        let second = failed_op(&c);
        assert_ne!(
            first, second,
            "se reintenta desde la fila del reintento fallido"
        );
        let _ = c.take_completed_changes();
        retry(&mut c, second);
        assert_eq!(std::fs::read(src.join("a.txt")).unwrap(), b"a");
        // Se refresca la carpeta adonde volvió el archivo.
        assert!(
            c.take_completed_changes()
                .iter()
                .any(|(req, _, _)| req.dest_dir.as_deref() == Some(src.as_path())),
            "el reintento refresca {src:?}"
        );
        assert!(c.undo_history[0].undone, "{:?}", c.undo_history[0].actions);
        assert_eq!(c.undo_history.len(), 1);
        // Los destinos del deshacer no cuentan como «recientes» de Copiar/Mover a.
        assert!(c.last_transfer_destinations(5).is_empty());
    }

    /// Si la carpeta que debía volver como unidad no se pudo rehacer (un archivo ocupa su
    /// nombre), lo de adentro no se ofrece: la revisión del reintento fallaría entera. Se ofrece
    /// sólo lo que sí se puede reintentar.
    #[test]
    fn reintentar_no_ofrece_lo_de_una_carpeta_que_no_se_pudo_rehacer() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let dst = tmp.path().join("destino");
        std::fs::create_dir_all(dst.join("carpeta").join("sub")).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(dst.join("carpeta").join("a.txt"), b"a").unwrap();
        std::fs::write(dst.join("carpeta").join("sub").join("b.txt"), b"b").unwrap();
        std::fs::write(dst.join("x.txt"), b"x").unwrap();
        // Después de validar, un archivo ocupa el nombre de la carpeta y otro el de x.txt.
        std::fs::write(src.join("carpeta"), b"ocupa").unwrap();
        std::fs::write(src.join("x.txt"), b"ocupa").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        push_entry(
            &mut c,
            9,
            "Mover",
            vec![
                UndoAction::MoveBack {
                    now: dst.join("carpeta"),
                    back_to: src.join("carpeta"),
                    expected: None,
                },
                UndoAction::MoveBack {
                    now: dst.join("x.txt"),
                    back_to: src.join("x.txt"),
                    expected: Some(real_fp(&dst.join("x.txt"))),
                },
            ],
        );
        c.begin_undo_run(9, "Deshacer".into());
        pump_all(&mut c);
        let op_id = c
            .active_ops
            .iter()
            .find(|o| o.summary.is_some())
            .map(|o| o.id)
            .expect("op del deshacer");
        let offer = c.retry_files(op_id).expect("x.txt sí se puede reintentar");
        assert_eq!(
            offer.files,
            vec![naygo_core::ops::retry::RetryFile {
                source: dst.join("x.txt"),
                destination: src.join("x.txt"),
            }]
        );
        assert!(naygo_core::ops::retry::review(offer.files, &CancellationToken::new()).is_ok());
    }

    /// Un reintento de un paso del deshacer cuya entrada ya salió del historial (tope de 100) sigue
    /// siendo del deshacer: no registra historial ni escribe journal.
    #[test]
    fn reintento_de_un_deshacer_olvidado_no_registra_ni_lleva_journal() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let dst = tmp.path().join("destino");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let a = dst.join("a.txt");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(src.join("a.txt"), b"ocupante").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        push_entry(
            &mut c,
            4,
            "Mover",
            vec![UndoAction::MoveBack {
                now: a.clone(),
                back_to: src.join("a.txt"),
                expected: Some(real_fp(&a)),
            }],
        );
        c.begin_undo_run(4, "Deshacer".into());
        pump_all(&mut c);
        let origin = c
            .active_ops
            .iter()
            .find(|o| o.summary.is_some())
            .map(|o| o.id)
            .unwrap();
        // La entrada sale por el tope.
        let gone = c.undo_history.remove(0);
        c.undo.forget(gone.id);
        std::fs::remove_file(src.join("a.txt")).unwrap();
        let offer = c.retry_files(origin).expect("se ofrece reintentar");
        let review = naygo_core::ops::retry::review(offer.files.clone(), &CancellationToken::new())
            .expect("revisión");
        let id = c
            .start_retry(
                origin,
                review.plan(&offer.guards),
                offer.kind.clone(),
                "Reintentar".into(),
                offer.conflict,
            )
            .unwrap();
        let op = c.active_ops.iter().find(|o| o.id == id).unwrap();
        assert!(op.journal_id.is_none());
        pump_all(&mut c);
        assert_eq!(std::fs::read(src.join("a.txt")).unwrap(), b"a");
        assert!(c.undo_history.is_empty(), "{:?}", c.undo_history);
    }

    #[test]
    fn cancelar_una_fase_no_lanza_las_siguientes() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let dst = tmp.path().join("destino");
        let empty = tmp.path().join("vacia");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::create_dir_all(&empty).unwrap();
        let a = dst.join("a.txt");
        std::fs::write(&a, b"a").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        push_entry(
            &mut c,
            8,
            "Mover",
            vec![
                UndoAction::MoveBack {
                    now: a.clone(),
                    back_to: src.join("a.txt"),
                    expected: Some(real_fp(&a)),
                },
                UndoAction::RemoveDirIfEmpty {
                    path: empty.clone(),
                },
            ],
        );
        c.begin_undo_run(8, "Deshacer".into());
        for op in &c.active_ops {
            op.token.cancel();
        }
        pump_all(&mut c);
        assert!(empty.exists(), "la fase de carpetas vacías no corrió");
        assert!(!c
            .active_ops
            .iter()
            .any(|o| matches!(o.plan_kind, OpKind::RemoveEmptyDirs)));
        assert!(!c.undo_history[0].undone);
        assert_eq!(c.undo_history[0].actions.len(), 2);
    }

    #[test]
    fn las_operaciones_del_deshacer_no_agregan_entradas() {
        // Move, Rename, CreateDir (carpeta a recrear) y RemoveEmptyDirs del deshacer.
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let dst = tmp.path().join("destino");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(dst.join("sub")).unwrap();
        let moved = dst.join("a.txt");
        let renamed = dst.join("nuevo.txt");
        std::fs::write(&moved, b"a").unwrap();
        std::fs::write(&renamed, b"r").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        push_entry(
            &mut c,
            9,
            "Varias",
            vec![
                UndoAction::MoveBack {
                    now: moved.clone(),
                    back_to: src.join("a.txt"),
                    expected: Some(real_fp(&moved)),
                },
                UndoAction::MoveBack {
                    now: renamed.clone(),
                    back_to: dst.join("viejo.txt"),
                    expected: Some(real_fp(&renamed)),
                },
                UndoAction::RestoreDir {
                    back_to: src.join("vacia"),
                },
                UndoAction::RemoveDirIfEmpty {
                    path: dst.join("sub"),
                },
            ],
        );
        c.begin_undo_run(9, "Deshacer".into());
        pump_all(&mut c);
        assert!(c.undo_history[0].undone, "{:?}", c.undo_history[0]);
        assert!(src.join("a.txt").exists() && dst.join("viejo.txt").exists());
        assert!(src.join("vacia").is_dir() && !dst.join("sub").exists());
        assert_eq!(c.undo_history.len(), 1, "ninguna entrada nueva");
    }

    #[test]
    fn los_move_del_deshacer_no_llevan_journal() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("origen");
        let dst = tmp.path().join("destino");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let a = dst.join("a.txt");
        std::fs::write(&a, b"a").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        push_entry(
            &mut c,
            3,
            "Mover",
            vec![UndoAction::MoveBack {
                now: a.clone(),
                back_to: src.join("a.txt"),
                expected: Some(real_fp(&a)),
            }],
        );
        c.begin_undo_run(3, "Deshacer".into());
        let tracked = c.undo.tracked_op_ids();
        assert!(!tracked.is_empty());
        for id in &tracked {
            assert!(!c.wants_journal(*id, &OpKind::Move));
        }
        assert!(c.wants_journal(123_456, &OpKind::Move), "las demás sí");
        for _ in 0..8000 {
            let idle = c.pump_ops();
            assert!(
                c.active_ops.iter().all(|o| o.journal_id.is_none()),
                "ninguna op del deshacer crea journal"
            );
            if idle {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(c.undo_history[0].undone);
    }

    /// Validador que espera a que la prueba lo suelte antes de responder (llamada `n`: suelta
    /// con `release[n]`). Devuelve el contador de llamadas iniciadas.
    fn gated_validator(
        c: &mut OpsCtrl,
        first: Result<(), UndoBlock>,
    ) -> (
        Arc<std::sync::atomic::AtomicUsize>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let started = Arc::new(AtomicUsize::new(0));
        let released = Arc::new(AtomicUsize::new(0));
        let (s, r) = (Arc::clone(&started), Arc::clone(&released));
        c.set_undo_validator(Arc::new(
            move |_actions: &[UndoAction], _beat: &dyn Fn()| {
                let call = s.fetch_add(1, Ordering::SeqCst);
                while r.load(Ordering::SeqCst) <= call {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                if call == 0 {
                    first.clone()
                } else {
                    Ok(())
                }
            },
        ));
        (started, released)
    }

    fn pump_until(c: &mut OpsCtrl, done: impl Fn() -> bool) {
        for _ in 0..8000 {
            c.pump_ops();
            if done() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("no se llegó al estado esperado");
    }

    #[test]
    fn una_respuesta_de_una_generacion_vieja_se_descarta() {
        use std::sync::atomic::Ordering;
        let mut c = OpsCtrl::new(std::env::temp_dir());
        let (started, released) = gated_validator(
            &mut c,
            Err(UndoBlock::Gone {
                path: PathBuf::from("Z:/viejo"),
            }),
        );
        push_entry(&mut c, 1, "Copiar", Vec::new());
        c.request_undo_check();
        c.pump_ops();
        // Mientras la primera comprobación está en vuelo, se abre el Historial (nueva generación).
        c.set_history_visible(true);
        released.store(1, Ordering::SeqCst);
        let s = Arc::clone(&started);
        pump_until(&mut c, move || s.load(Ordering::SeqCst) >= 2);
        assert_eq!(
            c.undo_status(&c.undo_history[0].clone()),
            UndoStatus::Checking,
            "la respuesta vieja no cuenta"
        );
        released.store(2, Ordering::SeqCst);
        pump_all(&mut c);
        assert_eq!(c.undo_status(&c.undo_history[0].clone()), UndoStatus::Ready);
    }

    #[test]
    fn una_respuesta_con_sello_viejo_se_descarta() {
        use std::sync::atomic::Ordering;
        let mut c = OpsCtrl::new(std::env::temp_dir());
        let (started, released) = gated_validator(
            &mut c,
            Err(UndoBlock::Gone {
                path: PathBuf::from("Z:/viejo"),
            }),
        );
        push_entry(&mut c, 1, "Copiar", Vec::new());
        c.request_undo_check();
        c.pump_ops();
        // La entrada cambia (un deshacer parcial) mientras se comprobaba.
        c.undo.touch(1);
        c.request_undo_check();
        released.store(1, Ordering::SeqCst);
        let s = Arc::clone(&started);
        pump_until(&mut c, move || s.load(Ordering::SeqCst) >= 2);
        assert_eq!(
            c.undo_status(&c.undo_history[0].clone()),
            UndoStatus::Checking
        );
        released.store(2, Ordering::SeqCst);
        pump_all(&mut c);
        assert_eq!(c.undo_status(&c.undo_history[0].clone()), UndoStatus::Ready);
    }

    #[test]
    fn comprobacion_que_se_cae_no_deja_la_fila_comprobando() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        c.set_undo_validator(Arc::new(|_actions: &[UndoAction], _beat: &dyn Fn()| {
            panic!("validador caído (prueba)")
        }));
        push_entry(
            &mut c,
            1,
            "Copiar",
            vec![UndoAction::TrashCreated {
                path: PathBuf::from("Z:/x.txt"),
                expected: None,
            }],
        );
        c.set_history_visible(true);
        pump_all(&mut c);
        assert!(
            matches!(
                c.undo_status(&c.undo_history[0].clone()),
                UndoStatus::Blocked(UndoBlock::CheckStopped { .. })
            ),
            "{:?}",
            c.undo_status(&c.undo_history[0].clone())
        );
    }

    /// Una unidad que no responde: su entrada lo dice, las demás se comprueban igual y no se
    /// acumulan hilos pegados. Cuando vuelve, se puede deshacer otra vez.
    #[test]
    fn una_unidad_que_no_responde_no_traba_el_resto_del_historial() {
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        let back = Arc::new(AtomicBool::new(false));
        let hung = Arc::new(AtomicUsize::new(0));
        let (back_worker, hung_worker) = (Arc::clone(&back), Arc::clone(&hung));
        let mut c = OpsCtrl::new(std::env::temp_dir());
        c.undo.stall = Duration::from_millis(600);
        c.set_undo_validator(Arc::new(move |actions: &[UndoAction], _beat: &dyn Fn()| {
            if reason_path(actions).starts_with("/mnt/nas") && !back_worker.load(Ordering::SeqCst) {
                hung_worker.fetch_add(1, Ordering::SeqCst);
                while !back_worker.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            Ok(())
        }));
        let entry = |path: &str| {
            vec![UndoAction::TrashCreated {
                path: PathBuf::from(path),
                expected: None,
            }]
        };
        push_entry(&mut c, 1, "Copiar", entry("/mnt/nas/a.txt"));
        push_entry(&mut c, 2, "Copiar", entry("/mnt/nas/b.txt"));
        push_entry(&mut c, 3, "Copiar", entry("/home/yo/c.txt"));
        c.set_history_visible(true);
        pump_all(&mut c);
        let status = |c: &OpsCtrl, i: usize| c.undo_status(&c.undo_history[i]);
        for i in [0, 1] {
            assert!(
                matches!(
                    status(&c, i),
                    UndoStatus::Blocked(UndoBlock::CheckTimedOut { .. })
                ),
                "{:?}",
                status(&c, i)
            );
        }
        assert_eq!(status(&c, 2), UndoStatus::Ready);
        // Volver a pedirlo, o pulsar Deshacer, no lanza otro hilo sobre la misma unidad.
        c.request_undo_check();
        pump_all(&mut c);
        let _ = c.take_undo_notices();
        assert!(c.request_undo(1, "Deshacer".into()));
        assert!(matches!(
            c.take_undo_notices().as_slice(),
            [UndoNotice::Blocked {
                block: UndoBlock::CheckTimedOut { .. },
                ..
            }]
        ));
        assert_eq!(hung.load(Ordering::SeqCst), 1);
        // La unidad vuelve: el hilo termina y la entrada se comprueba de nuevo.
        back.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(10);
        while status(&c, 0) != UndoStatus::Ready {
            assert!(Instant::now() < deadline, "{:?}", status(&c, 0));
            c.request_undo_check();
            pump_all(&mut c);
        }
    }

    /// Una entrada larga que avanza no se corta, aunque el total pase el plazo.
    #[test]
    fn una_comprobacion_lenta_que_avanza_no_se_abandona() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        c.undo.stall = Duration::from_millis(400);
        c.set_undo_validator(Arc::new(|_actions: &[UndoAction], beat: &dyn Fn()| {
            for _ in 0..12 {
                std::thread::sleep(Duration::from_millis(50));
                beat();
            }
            Ok(())
        }));
        push_entry(&mut c, 1, "Copiar", Vec::new());
        c.request_undo_check();
        pump_all(&mut c);
        assert_eq!(c.undo_status(&c.undo_history[0]), UndoStatus::Ready);
    }

    /// La unidad deja de responder entre la comprobación y el clic: se avisa y una respuesta
    /// tardía no arranca el deshacer.
    #[test]
    fn revalidacion_pegada_avisa_y_no_deshace_mas_tarde() {
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        let calls = Arc::new(AtomicUsize::new(0));
        let release = Arc::new(AtomicBool::new(false));
        let (seen, gate) = (Arc::clone(&calls), Arc::clone(&release));
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("ahora.txt");
        std::fs::write(&file, b"x").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.undo.stall = Duration::from_millis(600);
        c.set_undo_validator(Arc::new(
            move |_actions: &[UndoAction], _beat: &dyn Fn()| {
                if seen.fetch_add(1, Ordering::SeqCst) == 1 {
                    while !gate.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                Ok(())
            },
        ));
        push_entry(
            &mut c,
            1,
            "Renombrar",
            vec![UndoAction::MoveBack {
                now: file.clone(),
                back_to: tmp.path().join("antes.txt"),
                expected: None,
            }],
        );
        c.request_undo_check();
        pump_all(&mut c);
        assert!(c.request_undo(1, "Deshacer".into()));
        pump_all(&mut c);
        assert!(c.take_undo_notices().iter().any(|notice| matches!(
            notice,
            UndoNotice::Blocked {
                block: UndoBlock::CheckTimedOut { .. },
                ..
            }
        )));
        assert_eq!(calls.load(Ordering::SeqCst), 2, "la revalidación se pegó");
        release.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        pump_all(&mut c);
        assert!(file.exists(), "la respuesta tardía no deshizo nada");
        assert!(c.active_ops.is_empty());
    }

    /// En la ruta original hay otra carpeta: se pregunta antes de mezclar. Sin respuesta no se
    /// mueve nada; al aceptar, lo que vuelve queda junto a lo que había.
    #[test]
    fn pregunta_antes_de_volver_a_una_carpeta_con_contenido() {
        let tmp = tempfile::tempdir().unwrap();
        let now = tmp.path().join("destino").join("fotos");
        let back = tmp.path().join("origen").join("fotos");
        std::fs::create_dir_all(&now).unwrap();
        std::fs::create_dir_all(&back).unwrap();
        std::fs::write(now.join("a.jpg"), b"a").unwrap();
        std::fs::write(back.join("ajeno.txt"), b"ajeno").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        push_entry(
            &mut c,
            1,
            "Mover",
            vec![
                UndoAction::RestoreDir {
                    back_to: back.clone(),
                },
                UndoAction::MoveBack {
                    now: now.join("a.jpg"),
                    back_to: back.join("a.jpg"),
                    expected: Some(real_fp(&now.join("a.jpg"))),
                },
            ],
        );
        c.request_undo_check();
        pump_all(&mut c);
        assert!(c.request_undo_last(|_| "Deshacer".into()));
        pump_all(&mut c);
        assert_eq!(
            c.take_merge_question(),
            Some(MergeQuestion {
                entry_id: 1,
                label: "Mover".into(),
                path: back.clone(),
            })
        );
        assert_eq!(c.take_merge_question(), None);
        assert!(c.active_ops.is_empty() && now.join("a.jpg").exists());
        assert_eq!(
            c.undo_status(&c.undo_history[0].clone()),
            UndoStatus::Ready,
            "cancelar la deja disponible"
        );

        assert!(c.request_undo_into_existing(1, "Deshacer".into()));
        pump_all(&mut c);
        assert!(c.take_merge_question().is_none());
        assert_eq!(std::fs::read(back.join("a.jpg")).unwrap(), b"a");
        assert_eq!(std::fs::read(back.join("ajeno.txt")).unwrap(), b"ajeno");
        assert!(c.undo_history[0].undone);
    }

    /// Una carpeta que no pudo volver porque su ruta se ocupó sigue pendiente como unidad.
    #[test]
    fn una_carpeta_con_la_ruta_ocupada_sigue_entera_en_la_entrada() {
        let tmp = tempfile::tempdir().unwrap();
        let now = tmp.path().join("panel").join("fotos");
        let back_to = tmp.path().join("fotos");
        std::fs::create_dir_all(&now).unwrap();
        std::fs::write(now.join("a.jpg"), b"a").unwrap();
        std::fs::create_dir_all(&back_to).unwrap();
        std::fs::write(back_to.join("ajeno.txt"), b"ajeno").unwrap();
        let action = UndoAction::MoveBack {
            now: now.clone(),
            back_to: back_to.clone(),
            expected: DestFingerprint::read_moved_node(&now),
        };
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        push_entry(&mut c, 1, "Mover", vec![action.clone()]);
        c.begin_undo_run(1, "Deshacer".into());
        pump_all(&mut c);
        assert_eq!(c.undo_history[0].actions, vec![action]);
        assert!(!c.undo_history[0].undone);
        assert!(now.join("a.jpg").exists());
        assert_eq!(std::fs::read_dir(&back_to).unwrap().count(), 1);
        // «Reintentar» tampoco ofrece meter sus archivos en la carpeta ajena.
        let op = c.active_ops.last().unwrap().id;
        assert!(c.retry_files(op).is_none());
    }

    #[test]
    fn revalidacion_que_se_cae_avisa_en_vez_de_callar() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let mut c = OpsCtrl::new(std::env::temp_dir());
        c.set_undo_validator(Arc::new(
            move |_actions: &[UndoAction], _beat: &dyn Fn()| {
                if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                    Ok(())
                } else {
                    panic!("revalidación caída (prueba)")
                }
            },
        ));
        push_entry(
            &mut c,
            1,
            "Copiar",
            vec![UndoAction::TrashCreated {
                path: PathBuf::from("Z:/x.txt"),
                expected: None,
            }],
        );
        c.request_undo_check();
        pump_all(&mut c);
        assert_eq!(c.undo_status(&c.undo_history[0].clone()), UndoStatus::Ready);
        assert!(c.request_undo_last(|_| "Deshacer".into()));
        pump_all(&mut c);
        assert!(
            matches!(
                c.take_undo_notices().as_slice(),
                [UndoNotice::Blocked {
                    block: UndoBlock::CheckStopped { .. },
                    ..
                }]
            ),
            "Ctrl+Z no queda mudo"
        );
        assert!(c.active_ops.is_empty());
    }

    #[test]
    fn la_entrada_que_sale_por_el_tope_no_deja_validez_ni_sello() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        for id in 1..=100 {
            push_entry(&mut c, id, "Copiar", Vec::new());
        }
        c.next_undo_id = 101;
        c.undo.touch(1);
        c.undo.validity.insert(1, (c.undo.stamp(1), Ok(())));
        // Termina una copia que registra su deshacer: la entrada 101 empuja afuera a la 1.
        let mut op = crate::ops_ctrl::test_active_op(500);
        let (tx, rx) = std::sync::mpsc::channel::<OpMsg>();
        op.rx = Some(rx);
        op.request = Some(naygo_core::ops::transfer(
            false,
            vec![p("Z:/src/a.txt")],
            p("Z:/dst"),
        ));
        tx.send(OpMsg::Done(summary(vec![done(
            "Z:/dst/a.txt",
            Some("Z:/src/a.txt"),
        )])))
        .unwrap();
        c.active_ops.push(op);
        c.pump_ops();
        assert_eq!(c.undo_history.len(), 100);
        assert_eq!(c.undo_history[0].id, 2);
        assert!(!c.undo.validity.contains_key(&1));
        assert!(!c.undo.stamps.contains_key(&1));
    }
}
