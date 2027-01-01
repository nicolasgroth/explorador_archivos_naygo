// Naygo — controlador de operaciones de archivo de la UI Slint (Fase 3).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Posee TODO el estado de operaciones: ops en curso/terminadas, el modal activo, el
// historial de deshacer, el set de rutas "cortadas" (corte visual) y las ops a retomar.
// El motor de core corre en su hilo; `pump_ops` drena el progreso desde el slint::Timer.
// Espeja el patrón del NaygoApp de egui, pero aislado del resto del controlador.

use naygo_core::cancel::CancellationToken;
use naygo_core::ops::engine;
use naygo_core::ops::journal::{self, JournalSeed, OpJournal};
use naygo_core::ops::undo::{self, UndoAction, UndoEntry};
use naygo_core::ops::{
    apply_folder_decision, ConflictAction, ConflictDecision, ConflictPolicy, ConflictPrompt,
    FolderConflict, FolderDecision, OpItem, OpKind, OpMsg, OpOutcome, OpPlan, OpProgress,
    OpRequest, OpSummary, PlanError, PlanMsg, ResumePlan,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};

mod archive;
mod batch_delete;
mod chained;
mod clipboard_io;
mod current_file;
mod delivery;
mod file_users;
mod links;
mod resume;
mod undo_run;

pub use chained::ChainedOp;
pub(crate) use file_users::InUseTexts;
pub use undo_run::{MergeQuestion, UndoNotice, UndoStatus};

pub(crate) use clipboard_io::ClipboardNotice;
use clipboard_io::{ClipboardIo, ClipboardIoHandle, ClipboardWriteKind, PendingClipboardWrite};

/// Para qué se pide un nombre en el modal `NameInput`. (El rename pasó a ser inline en 6D;
/// el modal queda para crear archivo/carpeta, confirmar el nombre al pegar y renombrar un
/// archivo en conflicto.)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NamePurpose {
    /// Crear un archivo nuevo. `label` es el texto i18n YA RESUELTO (`op.new_file`) que el caller
    /// pasa porque `OpsCtrl` no tiene acceso a la configuración/idioma: se usa como título del
    /// modal y como etiqueta de la op en el panel de progreso. `template` es el tipo elegido en
    /// «Nuevo archivo ▸» (`None`: archivo vacío con el nombre que se escriba).
    NewFile {
        label: String,
        template: Option<naygo_core::new_file::NewFileType>,
    },
    /// Crear una carpeta nueva. `label` es el texto i18n YA RESUELTO (`op.new_folder`), igual que
    /// `NewFile`: título del modal + etiqueta de la op.
    NewDir { label: String },
    /// Confirmar el nombre de un archivo pegado (texto/imagen). `ext` es la extensión a
    /// concatenar (sin punto) y `bytes` el contenido ya codificado a escribir. Solo aparece si
    /// `Settings.paste_confirm` está activo; si no, el pegado escribe directo.
    Paste { ext: String, bytes: Vec<u8> },
    /// Renombrar un archivo en CONFLICTO (BUG 1): el usuario eligió "Renombrar" en el modal de
    /// conflicto y se le pide el nombre nuevo (con una sugerencia "(2)" precargada). Al confirmar,
    /// el destino del modal NO es crear un archivo nuevo sino resolver el conflicto de la op
    /// `op_id` con `ConflictAction::RenameTo(nombre)`. `display` es el nombre original en conflicto
    /// (para el título "Nuevo nombre para «X»").
    ConflictRename { op_id: u64, display: String },
    /// Confirmar el nombre del `.zip` al comprimir la selección. `sources` son los ítems a
    /// empaquetar y `dir` la carpeta donde se crea el zip. Al confirmar, `name_confirm` arma la
    /// op `Compress` (asegurando la extensión `.zip`) y la lanza por el worker de zip.
    Compress { sources: Vec<PathBuf> },
}

/// El modal de operaciones activo (uno a la vez).
#[derive(Clone, Debug)]
pub enum OpDialog {
    /// Confirmar borrado de `sources` (a papelera o permanente).
    ConfirmDelete {
        sources: Vec<PathBuf>,
        permanent: bool,
    },
    /// Conflicto por-ítem (ops-B): el motor preguntó por el choque en `prompt`.
    Conflict {
        /// Id ESTABLE de la op que espera la decisión (no su posición en `active_ops`). El
        /// vector se puede reordenar mientras el modal está abierto, así que guardar el id
        /// garantiza que la resolución vaya a la op correcta.
        op_id: u64,
        prompt: ConflictPrompt,
    },
    /// Conflicto por-CARPETA (P3): al copiar/mover una carpeta cuyo destino ya existe, se
    /// pregunta UNA vez a nivel de carpeta (Fusionar/Reemplazar/Saltar/Cancelar). Esto pasa tras
    /// el escaneo (antes de copiar), mientras la op está en fase "esperando decisión de carpeta".
    /// `op_id` resuelve la op por id estable (igual que `Conflict`); `name` es la carpeta actual a
    /// mostrar; `remaining` es cuántas carpetas más quedan por decidir (para el texto/checkbox).
    /// `source` es la carpeta de ORIGEN (la que se copia/mueve) y `dest_root` el DESTINO exacto que
    /// ya existe (`dest_dir.join(name)`): se muestran en el modal como "de dónde a dónde".
    FolderConflict {
        op_id: u64,
        name: String,
        remaining: usize,
        source: PathBuf,
        dest_root: PathBuf,
    },
    /// Lo que se copia tiene enlaces: recrearlos, omitirlos o copiar su contenido. Sale tras el escaneo
    /// y antes que los conflictos de carpeta (ver `links.rs`).
    Links { op_id: u64 },
    /// Pedir un nombre (nuevo archivo/carpeta, renombrar). `dir` es dónde se crea.
    NameInput {
        purpose: NamePurpose,
        dir: PathBuf,
        buf: String,
    },
    /// Retomar operaciones journaleadas tras un cierre inesperado.
    Resume { items: Vec<OpJournal> },
    /// Elegir un conjunto copiado/cortado dentro de Naygo durante esta sesión.
    ClipboardHistory,
}

/// Estado de una op detenida en el conflicto de CARPETA (P3): tras el escaneo se detectó que
/// una o más carpetas de origen ya existen en el destino. La op espera la decisión del usuario
/// (Fusionar/Reemplazar/Saltar por carpeta, o Cancelar toda la op). A medida que se decide cada
/// carpeta, `plan` se va ajustando (`apply_folder_decision`) y la carpeta sale de `conflicts`;
/// cuando `conflicts` queda vacío, se arranca el motor con el plan ajustado.
pub struct PendingFolderPlan {
    /// Plan ya escaneado, que se ajusta con cada decisión (Skip filtra pasos, Replace agrega
    /// borrado, Merge no toca).
    pub plan: OpPlan,
    pub kind: OpKind,
    pub conflict: ConflictPolicy,
    /// Request para el undo al terminar (None si no se registra deshacer).
    pub undo_req: Option<OpRequest>,
    /// Carpetas en conflicto aún sin decidir (se consumen de a una, o todas con "aplicar a todas").
    pub conflicts: Vec<FolderConflict>,
    /// Pregunta por los enlaces, si los hay y aún no se decide.
    pub links: Option<links::LinkQuestion>,
}

/// De dónde viene una op ya planificada: de nada en particular o del reintento de un paso de un
/// deshacer (ligado a su entrada, o sin entrada si ésta ya salió del historial). La op de un
/// deshacer no registra historial ni lleva journal.
#[derive(Clone, Copy)]
enum UndoOrigin {
    None,
    Undo(Option<u64>),
}

/// Lo que «Reintentar» puede ofrecer de una operación terminada.
pub struct RetryOffer {
    pub kind: OpKind,
    pub files: Vec<naygo_core::ops::retry::RetryFile>,
    pub total_failed: usize,
    /// Huellas del pedido original: el reintento sólo mueve lo que sigue siendo lo esperado.
    pub guards: Vec<(PathBuf, naygo_core::ops::DestFingerprint)>,
    /// `FailIfOccupied` si el original nunca reemplazaba (Deshacer); si no, `Ask`.
    pub conflict: ConflictPolicy,
}

/// Una operación en curso o terminada.
pub struct ActiveOp {
    /// Id estable y único en la sesión. NO cambia aunque el vector `active_ops` se reordene
    /// (poda de terminadas, avance de la cola). Es la clave con la que la UI identifica una
    /// op: los botones Pausar/Reanudar/Saltar/Cancelar resuelven la op por este id, no por su
    /// posición en el vector (que es volátil entre el render y el clic del usuario).
    pub id: u64,
    /// Canal de mensajes del motor; `None` cuando terminó.
    pub rx: Option<Receiver<OpMsg>>,
    /// Extremo de envío de decisiones de conflicto (ops-B).
    pub conflict_tx: Sender<ConflictDecision>,
    pub token: CancellationToken,
    pub label: String,
    pub progress: Option<OpProgress>,
    pub summary: Option<OpSummary>,
    /// `true` si ya se lanzó al motor; `false` si está en cola esperando turno.
    pub started: bool,
    /// Plan en espera (modo cola): se lanza cuando le toca el turno.
    pub pending: Option<(OpPlan, OpKind, ConflictPolicy)>,
    /// Id del journal (Copy/Move/Delete-permanente); se borra al terminar.
    pub journal_id: Option<String>,
    /// El request original, para construir el undo al terminar (None si no se registra).
    pub request: Option<OpRequest>,
    /// Si el motor está esperando una decisión de conflicto, el prompt pendiente.
    pub awaiting_conflict: Option<ConflictPrompt>,
    /// Si la op está detenida en el conflicto de CARPETA (P3): el plan escaneado + las carpetas
    /// que aún hay que decidir. `Some` mientras se espera la decisión del usuario; al resolver
    /// todas (o cancelar) se pone en `None`. Una op con esto en `Some` ya NO está "Calculando…"
    /// (el escaneo terminó) pero tampoco copia aún: muestra "esperando decisión…".
    pub awaiting_folders: Option<PendingFolderPlan>,
    /// Cuántos orígenes se omitieron al RETOMAR porque cambiaron/desaparecieron desde el
    /// journal (0 en una op normal). Se muestra en el estado para no perderlos en silencio.
    pub resume_skipped: usize,
    /// Instante del primer progreso recibido (arranque efectivo de la transferencia). Se usa
    /// para el transcurrido, la velocidad media y la ETA. `None` hasta el primer `Progress`.
    pub started_at: Option<std::time::Instant>,
    /// Última muestra (instante, bytes_done) para derivar la velocidad instantánea entre
    /// dos `Progress` y, de ahí, el pico.
    pub last_sample: Option<(std::time::Instant, u64)>,
    /// Velocidad pico observada (bytes/s): el máximo de las velocidades instantáneas.
    pub peak_speed: u64,
    // --- Fase "Calculando…" (planificación en segundo plano) ---
    /// Canal del worker de planificación (`spawn_plan`). `Some` mientras la op está en fase
    /// Planning: el escaneo del árbol corre en su hilo y por aquí llegan `PlanMsg`. Se pone en
    /// `None` al transicionar a la copia (o al cerrar la op). Mientras es `Some`, la op se pinta
    /// como "Calculando…" y NO tiene aún canal del motor (`rx`).
    pub plan_rx: Option<Receiver<PlanMsg>>,
    /// Datos para arrancar la copia cuando llegue `PlanMsg::Done`: el request original y si se
    /// registra el deshacer. Se consumen al transicionar de Planning a la fase de copia.
    pub plan_kind: OpKind,
    pub plan_record_undo: bool,
    /// Avance del escaneo (archivos/bytes contabilizados hasta ahora) para el VM "Calculando…".
    pub scan_files: u64,
    pub scan_bytes: u64,
    /// Op Copy/Move encolada que AÚN NO se planificó (modo cola): guarda el request crudo y si
    /// registra undo. Cuando le toca el turno, `pump_ops` lanza su `spawn_plan` (entra en fase
    /// "Calculando…") en vez de spawnear el motor directo. `None` en ops ya planificadas.
    pub pending_req: Option<(OpRequest, bool)>,
    /// Canal de UNA muestra para el deshacer de comprimir/extraer (`spawn_zip_op`). El undo de un
    /// zip NO lo arma `build_undo` (el motor de ops no procesó la op): el worker, que tiene los
    /// `ArchiveOpItem` con el flag `created`, calcula las `UndoAction` SEGURAS (trashear solo lo
    /// que la op creó: el .zip al comprimir; al extraer, solo rutas nuevas — nunca preexistentes
    /// del usuario) y las manda por aquí. `pump_ops` lo drena al recibir `Done`. `None` en ops que
    /// no son de zip. Es un canal aparte del de progreso porque `OpMsg` (de core) no transporta el
    /// inverso; mantenerlo separado evita tocar el enum compartido.
    pub zip_undo_rx: Option<Receiver<Vec<UndoAction>>>,
    /// Recibos Shell de un borrado a Papelera. Llegan antes del terminal para que
    /// `pump_ops` pueda registrar una restauración real con Ctrl+Z.
    pub trash_receipts_rx: Option<Receiver<Vec<naygo_platform::trash::TrashReceipt>>>,
    /// Segundos epoch UTC del instante en que la op pasó a TERMINADA (se asigna cuando se setea
    /// `summary`). `None` mientras la op está en curso/cola/planificación. Se usa para mostrar la
    /// fecha del registro en el historial del panel y para ordenar las filas terminadas por
    /// recencia (más nuevas arriba).
    pub finished_epoch_secs: Option<u64>,
    /// Tamaños (bytes) de cada paso del plan, indexados por ORIGEN (`step.from`, que es el
    /// `src` que el motor reporta en cada `OpItem`). El plan ya conoce los bytes de cada archivo
    /// al copiar/mover: el popup "archivos de la operación" los lee de aquí en vez de hacer un
    /// `fs::metadata` por ítem en el hilo de UI (potencialmente miles al abrir el detalle).
    /// Vacío en ops sin plan (zip, planning sin promover aún).
    pub size_map: HashMap<PathBuf, u64>,
    /// Orígenes de carpetas identificados durante la planificación, sin I/O de UI.
    pub directory_sources: std::collections::HashSet<PathBuf>,
    /// Contadores preparados en fragmentos acotados por tick para no bloquear la UI.
    pub type_count_cursor: usize,
    pub type_counts: (i32, i32, i32),
    /// Stagings de fuentes OLE virtuales usados por esta operación. Se vacían al terminal para
    /// que su guard RAII limpie los temporales en un worker; durante planificación/cola/conflicto
    /// mantienen los orígenes disponibles.
    pub staging_guards: Vec<naygo_platform::drop_target::StagedDrop>,
    /// Archivo que esta op procesa ahora: en qué carpeta va y si ofreció «Saltar».
    pub current_file: current_file::CurrentFile,
}

/// Resumen de una op cuyo hilo de trabajo se detuvo sin informar resultado: un único ítem
/// fallido (con el destino, si se conoce) para que el historial lo muestre como error.
fn worker_stopped_summary(request: Option<&OpRequest>) -> OpSummary {
    OpSummary {
        items: vec![OpItem::new(
            request
                .and_then(|req| req.dest_dir.clone())
                .unwrap_or_default(),
            OpOutcome::Failed(naygo_core::ops::WORKER_STOPPED_FAILURE.to_string()),
            None,
        )],
        ..Default::default()
    }
}

/// Mapa origen → bytes de un plan (solo archivos; las carpetas no muestran tamaño). Excluye los
/// pasos que la planificación ya dio por fallidos: no se sabe si son archivos, y ofrecerlos en
/// "Reintentar" haría que `retry::review` rechazara el lote entero si resultan ser carpetas.
fn size_map_of(plan: &OpPlan) -> HashMap<PathBuf, u64> {
    plan.steps
        .iter()
        .filter(|s| !s.is_dir && s.planned_failure.is_none())
        .filter_map(|s| s.from.clone().map(|from| (from, s.bytes)))
        .collect()
}

fn directory_sources_of(plan: &OpPlan) -> std::collections::HashSet<PathBuf> {
    plan.steps
        .iter()
        .filter(|s| s.is_dir)
        .filter_map(|s| s.from.clone())
        .collect()
}

/// Prefijo único por sesión: milisegundos de arranque (con ancho fijo, para que `journal::scan`
/// ordene por antigüedad) y proceso.
fn new_journal_session() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    format!("{millis:013}-{}", std::process::id())
}

impl ActiveOp {
    /// `true` si la op está en fase de planificación ("Calculando…"): el árbol se está
    /// recorriendo en segundo plano y aún no arrancó el motor de copia.
    pub fn is_planning(&self) -> bool {
        self.plan_rx.is_some()
    }
}

/// Modo de ejecución de operaciones múltiples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpsMode {
    /// Todas en paralelo (cada una su hilo).
    Parallel,
    /// Una por vez (las siguientes esperan en cola).
    Queue,
}

/// Estado completo de operaciones de archivo.
pub struct OpsCtrl {
    pub active_ops: Vec<ActiveOp>,
    /// «Verificar después de copiar»: se copia al plan de cada Copy/Move al lanzarlo.
    pub verify_after_copy: bool,
    /// Tests: último valor que `stamp_verify` puso en un plan al lanzar/promover/retomar.
    #[cfg(test)]
    pub(crate) last_stamped_verify: Option<bool>,
    /// Preparaciones OLE transitorias: se eliminan al terminar, sin crear historial falso.
    drop_preparations: HashSet<u64>,
    pub pending_dialog: Option<OpDialog>,
    pub undo_history: Vec<UndoEntry>,
    pub next_undo_id: u64,
    /// Rutas marcadas como "cortadas" (se pintan atenuadas hasta pegar/cancelar).
    pub cut_set: HashSet<PathBuf>,
    /// Conjuntos copiados/cortados dentro de Naygo, más reciente primero. Es efímero para no
    /// persistir rutas privadas y nunca requiere consultar el portapapeles para mostrarlo.
    clipboard_history: Vec<ClipboardHistoryEntry>,
    pub ops_mode: OpsMode,
    pub config_dir: PathBuf,
    /// Prefijo de los ids de journal de esta sesión. Un journal pendiente de otra sesión sigue en
    /// disco hasta que el usuario decide: si se repitiera el id, una operación nueva lo pisaría y
    /// lo borraría al terminar.
    journal_session: String,
    /// Secuencia para ids de journal únicos en la sesión.
    next_journal_seq: u64,
    /// Secuencia para ids ESTABLES de operación (campo `ActiveOp::id`). A diferencia de la
    /// posición en `active_ops`, este id no cambia al reordenar el vector, así que es la clave
    /// segura para que los botones del panel afecten siempre la op correcta.
    next_op_id: u64,
    /// Último error al preparar una operación, pendiente de ser anunciado por la UI. Tanto la
    /// planificación O(1) como el worker de Copy/Move escriben aquí en vez de fallar en silencio.
    pending_plan_error: Option<PlanError>,
    /// Canal de UNA muestra para la escritura ASYNC del pegado de texto/imagen. El `fs::write`
    /// corre en un hilo worker (un disco lento/lleno o un share de red no congelan la UI) y el
    /// resultado llega por aquí: `Ok(path)` si escribió, `Err((path, error))` si falló — antes
    /// el fallo se tragaba en silencio y el usuario creía haber pegado. `pump_ops` lo drena.
    paste_write_rx: Option<Receiver<Result<PathBuf, (PathBuf, String)>>>,
    paste_write_pending: Vec<Receiver<Result<PathBuf, (PathBuf, String)>>>,
    /// Error de la escritura de un pegado, pendiente de ser anunciado por la UI (toast).
    pending_paste_error: Option<(PathBuf, String)>,
    /// Worker único y serial para todos los accesos al portapapeles del sistema.
    clipboard_io: Option<ClipboardIo>,
    pending_clipboard_writes: VecDeque<PendingClipboardWrite>,
    pending_clipboard_errors: VecDeque<String>,
    /// Avisos de escrituras de texto que el SO ya confirmó (el «copiado» sale solo si es cierto).
    clipboard_notices: VecDeque<ClipboardNotice>,
    /// Notificaciones terminales, no snapshots del historial: se consumen una sola vez.
    completed_changes: Vec<(OpRequest, bool, Option<PathBuf>)>,
    /// `false` en modo multi-instancia de depuración: los journals del directorio de
    /// configuración pueden ser de OTRA instancia viva, así que no se ofrecen ni se reanudan.
    journal_resume_enabled: bool,
    /// Búsqueda de operaciones interrumpidas al arrancar, en su worker (ver `resume.rs`).
    resume_scan_rx: Option<Receiver<Vec<OpJournal>>>,
    /// Interrumpidas ya encontradas, a la espera de que no haya otro diálogo abierto.
    resume_found: Vec<OpJournal>,
    /// Ops que están revalidando sus orígenes para retomarse: id de op → journal del que vienen.
    resuming: HashMap<u64, resume::ResumeTicket>,
    /// Ops a lanzar solo si la op del id indicado termina bien (ver `chained.rs`).
    chained_after: HashMap<u64, ChainedOp>,
    /// Encadenadas cuya op previa ya terminó bien: se lanzan al final de `pump_ops`.
    ready_chained: Vec<ChainedOp>,
    /// Encadenadas NO lanzadas porque la previa falló o se canceló (para avisar).
    held_chained: Vec<ChainedOp>,
    /// Último «Saltar» aceptado y su op: el segundo clic de un doble clic no salta otro archivo.
    last_skip: Option<(i32, std::time::Instant)>,
    /// Deshacer: validez del historial (en worker) y ejecución por fases (ver `undo_run.rs`).
    pub(crate) undo: undo_run::UndoCoordinator,
    /// Qué programas tienen los archivos de las ops que fallaron (ver `file_users.rs`).
    file_users: file_users::FileUsers,
}

/// Escritura exclusivamente en worker. `create_new` arbitra colisiones concurrentes;
/// sólo se elimina un parcial reservado por esta llamada si su escritura falla.
fn write_unique_paste(preferred: &std::path::Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    loop {
        let path = naygo_core::ops::names::dedup_name(preferred, &|p| p.exists());
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                let result = file.write_all(bytes);
                drop(file);
                if let Err(error) = result {
                    let _ = std::fs::remove_file(&path);
                    return Err(error);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardHistoryEntry {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

/// Candidato inicial para el modal de renombrado de conflictos. La UI no comprueba el disco:
/// el motor vuelve a validar y deduplicar el nombre en su worker al ejecutar la decisión.
fn conflict_rename_suggestion(existing: &Path) -> PathBuf {
    let dir = existing.parent().unwrap_or_else(|| Path::new(""));
    let stem = existing
        .file_stem()
        .map(|value| value.to_string_lossy())
        .unwrap_or_default();
    match existing.extension() {
        Some(extension) => dir.join(format!("{} (2).{}", stem, extension.to_string_lossy())),
        None => dir.join(format!("{stem} (2)")),
    }
}

impl OpsCtrl {
    pub fn new(config_dir: PathBuf) -> OpsCtrl {
        OpsCtrl {
            active_ops: Vec::new(),
            verify_after_copy: false,
            #[cfg(test)]
            last_stamped_verify: None,
            drop_preparations: HashSet::new(),
            pending_dialog: None,
            undo_history: Vec::new(),
            next_undo_id: 1,
            cut_set: HashSet::new(),
            clipboard_history: Vec::new(),
            ops_mode: OpsMode::Parallel,
            config_dir,
            journal_session: new_journal_session(),
            next_journal_seq: 1,
            next_op_id: 1,
            pending_plan_error: None,
            paste_write_rx: None,
            paste_write_pending: Vec::new(),
            pending_paste_error: None,
            clipboard_io: None,
            pending_clipboard_writes: VecDeque::new(),
            pending_clipboard_errors: VecDeque::new(),
            clipboard_notices: VecDeque::new(),
            completed_changes: Vec::new(),
            journal_resume_enabled: true,
            resume_scan_rx: None,
            resume_found: Vec::new(),
            resuming: HashMap::new(),
            chained_after: HashMap::new(),
            ready_chained: Vec::new(),
            held_chained: Vec::new(),
            last_skip: None,
            undo: Default::default(),
            file_users: Default::default(),
        }
    }

    /// Modo multi-instancia (`NAYGO_DEBUG_MULTI_INSTANCE=1`): no ofrecer ni reanudar journals.
    pub fn disable_journal_resume(&mut self) {
        self.journal_resume_enabled = false;
    }

    pub fn last_transfer_destinations(&self, limit: usize) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for op in self.active_ops.iter().rev() {
            // Las del deshacer devuelven cosas a su lugar: no son un destino elegido.
            if self.undo.is_undo_op(op.id) {
                continue;
            }
            if let Some(dest) = op.request.as_ref().and_then(|r| r.dest_dir.clone()) {
                if !out.contains(&dest) {
                    out.push(dest);
                }
                if out.len() == limit {
                    break;
                }
            }
        }
        out
    }

    /// Escribe el archivo de un pegado de texto/imagen en un hilo worker (el `fs::write` puede
    /// tardar en un disco lento o colgar en un share de red: jamás en la UI). El resultado lo
    /// recoge `pump_ops`; si falla, queda en `pending_paste_error` para que la UI avise con un
    /// toast (antes el error se descartaba y el pegado parecía exitoso).
    pub fn spawn_paste_write(&mut self, path: PathBuf, bytes: Vec<u8>) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Reservar el nombre atómicamente: dos pegados en el mismo segundo nunca pisan
            // contenido, ni siquiera si ambos fueron planificados antes de escribir.
            let result = write_unique_paste(&path, &bytes).map_err(|e| (path, e.to_string()));
            let _ = tx.send(result);
        });
        if let Some(previous) = self.paste_write_rx.replace(rx) {
            self.paste_write_pending.push(previous);
        }
    }

    /// Drena la escritura async del pegado (sin bloquear). Un fallo queda en
    /// `pending_paste_error`; un éxito no avisa (el watcher de la carpeta muestra el archivo).
    fn pump_paste_write(&mut self) {
        let Some(rx) = self.paste_write_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(path)) => {
                if let (Some(dir), Some(name)) = (path.parent(), path.file_name()) {
                    self.completed_changes.push((
                        naygo_core::ops::create(
                            dir.to_path_buf(),
                            name.to_string_lossy().into(),
                            false,
                        ),
                        true,
                        None,
                    ));
                }
                self.paste_write_rx = None;
            }
            Ok(Err((path, err))) => {
                crate::logging::log_line(&format!(
                    "pegar texto/imagen: no se pudo escribir {}: {err}",
                    path.display()
                ));
                self.pending_paste_error = Some((path, err));
                self.paste_write_rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.paste_write_rx = None;
            }
        }
        if self.paste_write_rx.is_none() {
            self.paste_write_rx = self.paste_write_pending.pop();
        }
    }

    /// Consume el error de escritura de un pegado, si lo hay, para que la UI lo anuncie.
    pub fn take_paste_error(&mut self) -> Option<(PathBuf, String)> {
        self.pending_paste_error.take()
    }

    pub fn take_completed_changes(&mut self) -> Vec<(OpRequest, bool, Option<PathBuf>)> {
        std::mem::take(&mut self.completed_changes)
    }

    /// Mientras el motor puede cambiar nombres, el resultado será la fuente de identidad.
    pub(crate) fn rename_running_in(&self, dir: &std::path::Path) -> bool {
        self.active_ops.iter().any(|op| {
            op.rx.is_some()
                && op.request.as_ref().is_some_and(|req| {
                    matches!(req.kind, OpKind::Rename { .. } | OpKind::BatchRename { .. })
                        && req.sources.iter().any(|path| path.parent() == Some(dir))
                })
        })
    }

    /// Incluye solicitudes en cola y terminales aún no reconciliados, sin esperar a workers.
    pub(crate) fn has_unreconciled_folder_creation(&self, dir: &std::path::Path) -> bool {
        let matches = |req: &OpRequest| {
            matches!(req.kind, OpKind::CreateDir { .. }) && req.dest_dir.as_deref() == Some(dir)
        };
        self.active_ops
            .iter()
            .any(|op| op.summary.is_none() && op.request.as_ref().is_some_and(matches))
            || self
                .completed_changes
                .iter()
                .any(|(req, _, _)| matches(req))
    }

    /// Reserva el próximo id estable de operación (monótono, único en la sesión).
    fn alloc_op_id(&mut self) -> u64 {
        let id = self.next_op_id;
        self.next_op_id += 1;
        id
    }

    // --- Clipboard interno (corte visual) ---

    /// Encola `paths` al portapapeles del SO fuera de UI; el corte visual se aplica al confirmar.
    pub fn set_copy(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        match self
            .clipboard_io_handle()
            .and_then(|io| io.write_files(paths.to_vec(), false))
        {
            Ok(pending) => self.pending_clipboard_writes.push_back(pending),
            Err(error) => self.pending_clipboard_errors.push_back(error),
        }
    }

    /// Encola un corte; la marca visual e historial sólo cambian si el SO acepta la escritura.
    pub fn set_cut(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        match self
            .clipboard_io_handle()
            .and_then(|io| io.write_files(paths.to_vec(), true))
        {
            Ok(pending) => self.pending_clipboard_writes.push_back(pending),
            Err(error) => self.pending_clipboard_errors.push_back(error),
        }
    }

    /// Encola una escritura de texto del clipboard desde el hilo de UI.
    pub fn write_clipboard_text(&mut self, text: &str) -> bool {
        self.write_clipboard_owned(text.to_string())
    }

    /// Recibe el resultado de un worker sin duplicar un CSV grande en el hilo de UI.
    pub(crate) fn write_clipboard_owned(&mut self, text: String) -> bool {
        self.enqueue_clipboard_text(text, None)
    }

    /// Como `write_clipboard_text`, pero `notice` se publica (ver `take_clipboard_notice`) solo
    /// cuando el worker confirma la escritura. Si falla, encolar o escribir, el error sigue el
    /// camino de siempre (`take_clipboard_error` → toast de error) y el aviso no sale nunca.
    pub(crate) fn write_clipboard_text_with_notice(
        &mut self,
        text: &str,
        notice: ClipboardNotice,
    ) -> bool {
        self.enqueue_clipboard_text(text.to_string(), Some(notice))
    }

    fn enqueue_clipboard_text(&mut self, text: String, notice: Option<ClipboardNotice>) -> bool {
        match self
            .clipboard_io_handle()
            .and_then(|io| io.write_text(text))
        {
            Ok(mut pending) => {
                pending.notice = notice;
                self.pending_clipboard_writes.push_back(pending);
                true
            }
            Err(error) => {
                self.pending_clipboard_errors.push_back(error);
                false
            }
        }
    }

    pub(crate) fn clipboard_io_handle(&mut self) -> Result<ClipboardIoHandle, String> {
        if self.clipboard_io.is_none() {
            self.clipboard_io = Some(ClipboardIo::new().map_err(|error| error.to_string())?);
        }
        Ok(self
            .clipboard_io
            .as_ref()
            .expect("worker inicializado")
            .handle())
    }

    /// Aplica resultados en orden. El worker serializa lecturas y escrituras del SO; el modelo
    /// local sólo cambia después de que la operación correspondiente terminó correctamente.
    fn pump_clipboard_writes(&mut self) {
        while let Some(front) = self.pending_clipboard_writes.front() {
            match front.receiver.try_recv() {
                Ok(Ok(())) => {
                    let completed = self.pending_clipboard_writes.pop_front().unwrap();
                    if let Some(notice) = completed.notice {
                        self.clipboard_notices.push_back(notice);
                    }
                    if let ClipboardWriteKind::Files { paths, cut } = completed.kind {
                        self.remember_clipboard(&paths, cut);
                        if cut {
                            self.cut_set = paths.iter().cloned().collect();
                        } else {
                            self.cut_set.clear();
                        }
                    }
                }
                Ok(Err(error)) => {
                    self.pending_clipboard_writes.pop_front();
                    self.pending_clipboard_errors.push_back(error);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.pending_clipboard_writes.pop_front();
                    self.pending_clipboard_errors
                        .push_back("worker del portapapeles desconectado".to_string());
                }
            }
        }
    }

    pub fn take_clipboard_error(&mut self) -> Option<String> {
        self.pending_clipboard_errors.pop_front()
    }

    /// Siguiente aviso de una escritura de texto confirmada por el SO (lo muestra el tick).
    pub(crate) fn take_clipboard_notice(&mut self) -> Option<ClipboardNotice> {
        self.clipboard_notices.pop_front()
    }

    pub(crate) fn report_clipboard_error(&mut self, error: String) {
        self.pending_clipboard_errors.push_back(error);
    }

    fn remember_clipboard(&mut self, paths: &[PathBuf], cut: bool) {
        if paths.is_empty() {
            return;
        }
        self.clipboard_history
            .retain(|entry| entry.paths != paths || entry.cut != cut);
        self.clipboard_history.insert(
            0,
            ClipboardHistoryEntry {
                paths: paths.to_vec(),
                cut,
            },
        );
        self.clipboard_history.truncate(10);
    }

    pub fn open_clipboard_history(&mut self) -> bool {
        if self.clipboard_history.is_empty() {
            return false;
        }
        self.pending_dialog = Some(OpDialog::ClipboardHistory);
        true
    }

    pub fn clipboard_history(&self) -> &[ClipboardHistoryEntry] {
        &self.clipboard_history
    }

    pub fn take_clipboard_history_entry(&mut self, index: usize) -> Option<ClipboardHistoryEntry> {
        let entry = self.clipboard_history.get(index)?.clone();
        self.pending_dialog = None;
        Some(entry)
    }

    /// Limpia la marca de corte (tras pegar, o al cancelar con Esc).
    pub fn clear_cut(&mut self) {
        self.cut_set.clear();
    }

    /// ¿La ruta está marcada como cortada?
    pub fn is_cut(&self, path: &Path) -> bool {
        self.cut_set.contains(path)
    }

    // --- Lanzar y drenar operaciones ---

    /// Lanza una operación. `record_undo` indica si registrar el deshacer al terminar.
    /// Copy/Move/Delete/BatchRename NO planifican en línea: recorrer un árbol grande con `read_dir`/`metadata`
    /// congelaría el hilo de UI (viola la regla de oro). En su lugar se crea la op en fase
    /// "Calculando…" (`plan_rx`) y un worker (`spawn_plan`) escanea el árbol en segundo plano;
    /// `pump_ops` recoge el plan terminado y recién entonces arranca el motor. El resto de
    /// operaciones planifican en O(1) (no recorren árbol) y siguen el camino síncrono directo.
    pub fn start_op(&mut self, req: OpRequest, label: String, record_undo: bool) {
        self.start_op_with_staging(req, label, record_undo, Vec::new());
    }

    /// Lanza una operación conservando los stagings de un drop virtual hasta su terminal.
    pub fn start_op_with_staging(
        &mut self,
        req: OpRequest,
        label: String,
        record_undo: bool,
        staging_guards: Vec<naygo_platform::drop_target::StagedDrop>,
    ) {
        // Al comenzar una operación nueva, descartar las terminadas del panel (sus
        // resúmenes ya se vieron); las en curso/en cola se conservan.
        self.prune_finished();
        // Comprimir/extraer: worker propio de zip (no pasa por plan/exec_step). Reusa el panel,
        // el canal de progreso, el id de op y la cancelación, igual que el resto.
        //
        // Modo cola: a diferencia de Copy/Move, una op de zip NO recorre un árbol con
        // `read_dir`/`metadata` en una fase de planificación previa que congelaría la UI; toda su
        // tarea (escaneo + compresión/extracción) corre dentro de su propio hilo. Por eso NO viola
        // la invariante "un solo escaneo pesado a la vez" de la cola y se arranca directo, incluso
        // si hay otra op trabajando. (Si en el futuro se quisiera serializar también el zip, habría
        // que encolarlo como Copy/Move.)
        if matches!(req.kind, OpKind::Compress { .. } | OpKind::Extract) {
            let id = self.alloc_op_id();
            self.spawn_zip_op(id, req, label, record_undo, staging_guards);
            return;
        }

        // Copy/Move(As)/Delete/BatchRename: planificar en segundo plano (puede recorrer un árbol
        // enorme o consultar miles de nombres). El motor nunca reemplaza al renombrar. La
        // Papelera de Deshacer (`TrashIfUnchanged`) sigue el mismo camino que la Papelera normal.
        if matches!(
            req.kind,
            OpKind::Copy
                | OpKind::Duplicate
                | OpKind::Move
                | OpKind::MoveAs { .. }
                | OpKind::Delete { .. }
                | OpKind::TrashIfUnchanged { .. }
                | OpKind::BatchRename { .. }
        ) {
            // Modo cola: si ya hay otra op trabajando (escaneando o copiando), encolar el request
            // CRUDO sin planificar todavía (no se corren dos escaneos pesados a la vez). Su
            // `spawn_plan` arrancará cuando le toque el turno, en `pump_ops`.
            if self.ops_mode == OpsMode::Queue && self.any_running() {
                let _ = self.push_queued_req(req, label, record_undo, staging_guards);
                return;
            }
            let id = self.alloc_op_id();
            self.start_planning(id, req, label, record_undo, staging_guards);
            return;
        }

        // Resto (Rename/Create): plan O(1) síncrono, no congela.
        let plan = match naygo_core::ops::plan(&req) {
            Ok(p) => p,
            Err(error) => {
                crate::logging::log_line(&format!(
                    "operación no iniciada; error de planificación: {error:?}"
                ));
                self.pending_plan_error = Some(error);
                return;
            }
        };
        // Esta rama sólo incluye Rename/Create; conserva la política previa, ya que
        // La preconsulta sólo aplicaba a Copy/Move (que toman el camino de planificación worker).
        let conflict = ConflictPolicy::Overwrite;
        if self.ops_mode == OpsMode::Queue && self.any_running() {
            self.push_queued(
                plan,
                req.kind.clone(),
                conflict,
                label,
                record_undo.then_some(req),
                staging_guards,
            );
            return;
        }
        let id = self.alloc_op_id();
        self.spawn_op(
            id,
            CancellationToken::new(),
            plan,
            req.kind.clone(),
            conflict,
            label,
            record_undo.then_some(req),
            staging_guards,
        );
    }

    /// Lanza un plan ya calculado por otro asistente (por ejemplo, sincronización). El plan trae
    /// destinos exactos por archivo, algo que `OpRequest` no puede expresar cuando ambos lados
    /// contienen subcarpetas distintas. Reusa el mismo motor, cola, conflictos, progreso,
    /// cancelación y journal. No registra undo porque una sincronización puede sobrescribir
    /// archivos preexistentes y eliminar el resultado no restauraría esos bytes de forma segura.
    /// Devuelve el id estable de la op (para encadenarle otra), o `None` si el plan está vacío.
    pub fn start_preplanned(&mut self, plan: OpPlan, kind: OpKind, label: String) -> Option<u64> {
        self.start_preplanned_with(plan, kind, label, ConflictPolicy::Ask)
    }

    /// Como [`Self::start_preplanned`], con la política de conflictos dada (un reintento del
    /// deshacer conserva `FailIfOccupied`).
    pub fn start_preplanned_with(
        &mut self,
        plan: OpPlan,
        kind: OpKind,
        label: String,
        conflict: ConflictPolicy,
    ) -> Option<u64> {
        self.start_preplanned_for(plan, kind, label, conflict, UndoOrigin::None)
    }

    /// «Reintentar» los archivos fallidos de la op `origin_op`. Si esa op es de un deshacer, el
    /// reintento queda ligado a su entrada del historial: al terminar, lo que volvió sale de ella
    /// (y la entrada queda deshecha si no falta nada). Tampoco lleva journal.
    pub fn start_retry(
        &mut self,
        origin_op: u64,
        plan: OpPlan,
        kind: OpKind,
        label: String,
        conflict: ConflictPolicy,
    ) -> Option<u64> {
        let origin = if self.undo.is_undo_op(origin_op) {
            UndoOrigin::Undo(self.undo.entry_of(origin_op))
        } else {
            UndoOrigin::None
        };
        self.start_preplanned_for(plan, kind, label, conflict, origin)
    }

    /// Liga la op `id` al deshacer del que viene (ver [`UndoOrigin`]).
    fn link_undo_origin(&mut self, id: u64, origin: UndoOrigin) {
        match origin {
            UndoOrigin::None => {}
            UndoOrigin::Undo(Some(entry)) => self.undo.link_retry(id, entry),
            UndoOrigin::Undo(None) => self.undo.mark_undo_op(id),
        }
    }

    fn start_preplanned_for(
        &mut self,
        plan: OpPlan,
        kind: OpKind,
        label: String,
        conflict: ConflictPolicy,
        origin: UndoOrigin,
    ) -> Option<u64> {
        if plan.steps.is_empty() {
            return None;
        }
        self.prune_finished();
        // El reintento de un deshacer conserva un pedido (tipo, huellas y política) para que su
        // propia fila pueda volver a ofrecer «Reintentar»; no registra historial (ver terminal).
        let request = matches!(origin, UndoOrigin::Undo(_)).then(|| OpRequest {
            kind: kind.clone(),
            sources: plan.steps.iter().filter_map(|s| s.from.clone()).collect(),
            dest_dir: None,
            conflict,
            guards: plan.guards.clone(),
        });
        if self.ops_mode == OpsMode::Queue && self.any_running() {
            // Al arrancar desde la cola conserva este mismo id (ver `pump_ops`).
            let id = self.push_queued(plan, kind, conflict, label, request, Vec::new());
            self.link_undo_origin(id, origin);
            return Some(id);
        }
        let id = self.alloc_op_id();
        // Antes de arrancar el motor: decide el journal.
        self.link_undo_origin(id, origin);
        self.spawn_op(
            id,
            CancellationToken::new(),
            plan,
            kind,
            conflict,
            label,
            request,
            Vec::new(),
        );
        Some(id)
    }

    /// Crea una op en fase "Calculando…" y lanza el worker de planificación (`spawn_plan`). El
    /// token se crea aquí, de modo que el botón Cancelar del panel puede abortar el ESCANEO
    /// (no solo la copia). `pump_ops` drenará el `plan_rx` y, al llegar `Done`, decidirá
    /// conflicto/cola y arrancará el motor con `spawn_op`.
    fn start_planning(
        &mut self,
        id: u64,
        req: OpRequest,
        label: String,
        record_undo: bool,
        staging_guards: Vec<naygo_platform::drop_target::StagedDrop>,
    ) {
        let token = CancellationToken::new();
        let (rx, _h) = naygo_core::ops::spawn_plan(req.clone(), token.clone());
        let (conflict_tx, _crx) = std::sync::mpsc::channel::<ConflictDecision>();
        self.active_ops.push(ActiveOp {
            id,
            rx: None,
            conflict_tx,
            token,
            label,
            progress: None,
            summary: None,
            started: true, // ocupa el lugar de "la que corre" para el modo cola
            pending: None,
            journal_id: None,
            request: Some(req.clone()),
            awaiting_conflict: None,
            awaiting_folders: None,
            resume_skipped: 0,
            started_at: None,
            last_sample: None,
            peak_speed: 0,
            plan_rx: Some(rx),
            plan_kind: req.kind.clone(),
            plan_record_undo: record_undo,
            scan_files: 0,
            scan_bytes: 0,
            pending_req: None,
            zip_undo_rx: None,
            trash_receipts_rx: None,
            finished_epoch_secs: None,
            size_map: HashMap::new(),
            directory_sources: Default::default(),
            type_count_cursor: 0,
            type_counts: (0, 0, 0),
            staging_guards,
            current_file: Default::default(),
        });
    }

    /// Empuja una op a la cola (placeholder sin spawnear) con su plan ya resuelto.
    fn push_queued(
        &mut self,
        plan: OpPlan,
        kind: OpKind,
        conflict: ConflictPolicy,
        label: String,
        request: Option<OpRequest>,
        staging_guards: Vec<naygo_platform::drop_target::StagedDrop>,
    ) -> u64 {
        let (conflict_tx, _crx) = std::sync::mpsc::channel::<ConflictDecision>();
        let id = self.alloc_op_id();
        let plan_kind = kind.clone();
        self.active_ops.push(ActiveOp {
            id,
            rx: None,
            conflict_tx,
            token: CancellationToken::new(),
            label,
            progress: None,
            summary: None,
            started: false,
            pending: Some((plan, kind, conflict)),
            journal_id: None,
            request,
            awaiting_conflict: None,
            awaiting_folders: None,
            resume_skipped: 0,
            started_at: None,
            last_sample: None,
            peak_speed: 0,
            plan_rx: None,
            // El tipo real: el panel muestra su verbo e ícono mientras espera en la cola.
            plan_kind,
            plan_record_undo: false,
            scan_files: 0,
            scan_bytes: 0,
            pending_req: None,
            zip_undo_rx: None,
            trash_receipts_rx: None,
            finished_epoch_secs: None,
            size_map: HashMap::new(),
            directory_sources: Default::default(),
            type_count_cursor: 0,
            type_counts: (0, 0, 0),
            staging_guards,
            current_file: Default::default(),
        });
        id
    }

    /// Empuja una op Copy/Move a la cola SIN planificar todavía (guarda el request crudo). Su
    /// `spawn_plan` arranca cuando le toque el turno en `pump_ops` (fase "Calculando…").
    fn push_queued_req(
        &mut self,
        req: OpRequest,
        label: String,
        record_undo: bool,
        staging_guards: Vec<naygo_platform::drop_target::StagedDrop>,
    ) -> u64 {
        let (conflict_tx, _crx) = std::sync::mpsc::channel::<ConflictDecision>();
        let id = self.alloc_op_id();
        self.active_ops.push(ActiveOp {
            id,
            rx: None,
            conflict_tx,
            token: CancellationToken::new(),
            label,
            progress: None,
            summary: None,
            started: false,
            pending: None,
            journal_id: None,
            request: None,
            awaiting_conflict: None,
            awaiting_folders: None,
            resume_skipped: 0,
            started_at: None,
            last_sample: None,
            peak_speed: 0,
            plan_rx: None,
            plan_kind: req.kind.clone(),
            plan_record_undo: record_undo,
            scan_files: 0,
            scan_bytes: 0,
            pending_req: Some((req, record_undo)),
            zip_undo_rx: None,
            trash_receipts_rx: None,
            finished_epoch_secs: None,
            size_map: HashMap::new(),
            directory_sources: Default::default(),
            type_count_cursor: 0,
            type_counts: (0, 0, 0),
            staging_guards,
            current_file: Default::default(),
        });
        id
    }

    /// Spawnea el motor para un plan ya resuelto y agrega la `ActiveOp`. Crea un journal
    /// (para retomar tras un cierre inesperado) en Copy/Move/Delete-permanente.
    ///
    /// `id` es el id ESTABLE de la op: al lanzar una op nueva, el llamador reserva uno fresco
    /// con `alloc_op_id()`; al promover una op desde la cola, pasa el id del placeholder para
    /// CONSERVARLO (el usuario que la veía en cola la sigue refiriendo igual tras arrancar).
    // La transición de una cola/planificación al motor necesita conservar las siete piezas de
    // estado explícitas; agruparlas ocultaría ownership de `plan`, `request` y staging.
    ///
    /// `token` es el de la op: uno nuevo al lanzar, o el del placeholder al promoverla desde la
    /// cola, para que una cancelación pedida mientras esperaba turno (o después) llegue al motor.
    #[allow(clippy::too_many_arguments)]
    fn spawn_op(
        &mut self,
        id: u64,
        token: CancellationToken,
        mut plan: OpPlan,
        kind: OpKind,
        conflict: ConflictPolicy,
        label: String,
        request: Option<OpRequest>,
        staging_guards: Vec<naygo_platform::drop_target::StagedDrop>,
    ) {
        self.stamp_verify(&mut plan);
        // Deshacer: qué pasos tenía, por si se cancela antes de intentarlos todos.
        self.undo.note_plan(id, &plan);
        let (conflict_tx, conflict_rx) = std::sync::mpsc::channel::<ConflictDecision>();
        // Tamaños por origen para el popup "archivos de la operación" (se calcula ANTES de
        // mover el plan al motor).
        let size_map = size_map_of(&plan);
        let directory_sources = directory_sources_of(&plan);
        // Journal solo para operaciones largas y deshacibles-por-retomar.
        let (journal, journal_id) = if self.wants_journal(id, &kind) {
            let id = self.alloc_journal_id();
            (Some(self.journal_seed(id.clone())), Some(id))
        } else {
            (None, None)
        };
        let plan_kind = kind.clone();
        let (rx, _h) = engine::spawn_with_no_replace_rename(
            plan,
            kind,
            conflict,
            token.clone(),
            conflict_rx,
            journal,
            std::sync::Arc::new(naygo_platform::move_rename::PlatformNoReplaceRename),
        );
        self.active_ops.push(ActiveOp {
            id,
            rx: Some(rx),
            conflict_tx,
            token,
            label,
            progress: None,
            summary: None,
            started: true,
            pending: None,
            journal_id,
            request,
            awaiting_conflict: None,
            awaiting_folders: None,
            resume_skipped: 0,
            started_at: None,
            last_sample: None,
            peak_speed: 0,
            plan_rx: None,
            plan_kind,
            plan_record_undo: false,
            scan_files: 0,
            scan_bytes: 0,
            pending_req: None,
            zip_undo_rx: None,
            trash_receipts_rx: None,
            finished_epoch_secs: None,
            size_map,
            directory_sources,
            type_count_cursor: 0,
            type_counts: (0, 0, 0),
            staging_guards,
            current_file: Default::default(),
        });
    }

    /// Promueve una op que YA está en el vector (en fase Planning) a la fase de copia: spawnea el
    /// motor con el plan recién calculado, REUSANDO el id, token y posición de la op. A diferencia
    /// de `spawn_op` (que agrega una op nueva), esto MUTA la op existente en `idx` para que el
    /// usuario que la veía "Calculando…" la siga refiriendo con el mismo id al pasar a copiar.
    fn promote_planning_to_copy(
        &mut self,
        idx: usize,
        mut plan: OpPlan,
        kind: OpKind,
        conflict: ConflictPolicy,
        request: Option<OpRequest>,
    ) {
        self.stamp_verify(&mut plan);
        if matches!(
            kind,
            OpKind::Delete { to_trash: true } | OpKind::TrashIfUnchanged { .. }
        ) {
            self.promote_planning_to_trash(idx, plan, request);
            return;
        }
        let token = self.active_ops[idx].token.clone();
        // Deshacer: qué pasos tenía, por si se cancela antes de intentarlos todos.
        self.undo.note_plan(self.active_ops[idx].id, &plan);
        let (conflict_tx, conflict_rx) = std::sync::mpsc::channel::<ConflictDecision>();
        let (journal, journal_id) = if self.wants_journal(self.active_ops[idx].id, &kind) {
            let jid = self.alloc_journal_id();
            (Some(self.journal_seed(jid.clone())), Some(jid))
        } else {
            (None, None)
        };
        let size_map = size_map_of(&plan);
        let directory_sources = directory_sources_of(&plan);
        let (rx, _h) = engine::spawn_with_no_replace_rename(
            plan,
            kind,
            conflict,
            token,
            conflict_rx,
            journal,
            std::sync::Arc::new(naygo_platform::move_rename::PlatformNoReplaceRename),
        );
        let op = &mut self.active_ops[idx];
        op.rx = Some(rx);
        op.conflict_tx = conflict_tx;
        op.journal_id = journal_id;
        op.request = request;
        op.size_map = size_map;
        op.directory_sources = directory_sources;
        // Salir de la fase Planning: limpiar el canal de plan y los contadores de escaneo.
        op.plan_rx = None;
        op.scan_files = 0;
        op.scan_bytes = 0;
    }

    /// Cierra como canceladas las ops que esperan turno en la cola con el token ya cancelado (botón
    /// Cancelar o «Cancelar todo» mientras esperaban). No se spawnea nada: quedan en el historial
    /// con un resumen vacío y sus operaciones encadenadas no se lanzan.
    fn close_cancelled_queued(&mut self) {
        let now = now_epoch_secs();
        let mut closed = Vec::new();
        for op in self.active_ops.iter_mut() {
            if op.started || op.summary.is_some() || !op.token.is_cancelled() {
                continue;
            }
            op.pending = None;
            op.pending_req = None;
            // Ya no espera turno: pasa al historial (`started` evita que se vea «en cola»).
            op.started = true;
            op.summary = Some(OpSummary::default());
            op.finished_epoch_secs = Some(now);
            op.staging_guards.clear();
            closed.push(op.id);
        }
        for id in closed {
            crate::logging::log_line(&format!("op {id} cancelada mientras esperaba en la cola"));
            self.settle_chained(id, false);
        }
    }

    /// ¿La operación amerita journal (es larga y se puede retomar)?
    fn journalable(kind: &OpKind) -> bool {
        matches!(
            kind,
            OpKind::Copy | OpKind::Duplicate | OpKind::Move | OpKind::Delete { to_trash: false }
        )
    }

    /// ¿La op `id` lleva journal? Las de Deshacer no: retomarlas tras un cierre las ejecutaría
    /// sin revalidar, fuera de su entrada del historial (lo pendiente queda en la entrada).
    /// Aplica «Verificar después de copiar» al plan que está por lanzarse. Es el ESTRICTO de los
    /// dos: si el plan ya lo traía (un retomar de una op que lo tenía) o el ajuste actual está
    /// encendido, se verifica.
    pub(crate) fn stamp_verify(&mut self, plan: &mut OpPlan) {
        plan.verify_after_copy |= self.verify_after_copy;
        #[cfg(test)]
        {
            self.last_stamped_verify = Some(plan.verify_after_copy);
        }
    }

    /// Id de journal que no se repite entre sesiones ni entre ventanas de Naygo abiertas a la vez.
    fn alloc_journal_id(&mut self) -> String {
        let id = format!("op-{}-{:06}", self.journal_session, self.next_journal_seq);
        self.next_journal_seq += 1;
        id
    }

    /// Pedido de journal `id` para el motor. Lo crea su worker: aquí no se toca el disco.
    fn journal_seed(&self, id: String) -> JournalSeed {
        JournalSeed {
            config_dir: self.config_dir.clone(),
            id,
        }
    }

    fn wants_journal(&self, id: u64, kind: &OpKind) -> bool {
        Self::journalable(kind) && !self.undo.is_tracked(id) && !self.undo.is_undo_op(id)
    }

    /// ¿Hay alguna op realmente trabajando? Cuenta tanto las que copian (canal del motor vivo)
    /// como las que están "Calculando…" (canal de planificación vivo): ambas ocupan el turno en
    /// modo cola, así una segunda op espera a que la primera termine de escanear Y de copiar.
    pub(crate) fn any_running(&self) -> bool {
        self.active_ops.iter().any(|o| {
            o.started && (o.rx.is_some() || o.plan_rx.is_some() || o.awaiting_folders.is_some())
        })
    }

    /// Muestras de las operaciones ACTIVAS para el progreso global (título y barra de tareas).
    /// Se excluyen las terminadas (historial) y las que esperan turno en la cola. Las que
    /// recorren el árbol o esperan la decisión de carpetas cuentan como «planificando».
    fn progress_samples(&self) -> impl Iterator<Item = crate::taskbar_progress::OpSample> + '_ {
        use crate::taskbar_progress::{OpPhase, OpSample};
        self.active_ops
            .iter()
            .filter(|o| o.summary.is_none() && o.started)
            .filter_map(|o| {
                let phase = if o.is_planning() || o.awaiting_folders.is_some() {
                    OpPhase::Planning
                } else if o.rx.is_some() {
                    OpPhase::Transferring
                } else {
                    return None;
                };
                let p = o.progress.as_ref();
                Some(OpSample {
                    phase,
                    paused: o.token.is_paused(),
                    bytes_done: p.map_or(0, |p| p.bytes_done),
                    bytes_total: p.map_or(0, |p| p.bytes_total),
                    // Con cualquier resultado: lo saltado y lo fallido también es avance.
                    files_done: p.map_or(0, |p| p.finished_files() as u64),
                    files_total: p.map_or(0, |p| p.files_total as u64),
                })
            })
    }

    /// Progreso global de las operaciones activas (sin I/O; se recalcula por tick).
    pub(crate) fn global_progress(&self) -> crate::taskbar_progress::GlobalProgress {
        crate::taskbar_progress::aggregate(self.progress_samples())
    }

    /// Ids de las operaciones del historial que terminaron con algún fallo.
    pub(crate) fn failed_op_ids(&self) -> Vec<u64> {
        self.active_ops
            .iter()
            .filter(|o| o.summary.as_ref().is_some_and(|s| s.count_failed() > 0))
            .map(|o| o.id)
            .collect()
    }

    /// Drena el canal de planificación (`spawn_plan`) de cada op en fase "Calculando…".
    /// `Progress` actualiza los contadores de escaneo del VM; `Done(plan)` decide conflicto/cola
    /// y arranca el motor (o deja la op en cola); `Cancelled`/`Failed` cierran la op a historial.
    /// Es la transición Planning → copia: el escaneo terminó SIN haber congelado el hilo de UI.
    fn pump_planning(&mut self) {
        for i in 0..self.active_ops.len() {
            if self.active_ops[i].plan_rx.is_none() {
                continue;
            }
            // Drenar sin retener el préstamo del receptor mientras mutamos la op.
            let mut last_scan: Option<(u64, u64)> = None;
            let mut done_plan: Option<(OpPlan, Vec<FolderConflict>)> = None;
            let mut resumed: Option<ResumePlan> = None;
            let mut cancelled = false;
            let mut failed: Option<PlanError> = None;
            let mut worker_lost = false;
            if let Some(rx) = self.active_ops[i].plan_rx.as_ref() {
                loop {
                    let msg = match rx.try_recv() {
                        Ok(msg) => msg,
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            worker_lost = true;
                            break;
                        }
                    };
                    match msg {
                        PlanMsg::Progress { files, bytes } => last_scan = Some((files, bytes)),
                        PlanMsg::Done {
                            plan,
                            folder_conflicts,
                        } => {
                            done_plan = Some((plan, folder_conflicts));
                            break;
                        }
                        PlanMsg::Resumed(resume) => {
                            resumed = Some(resume);
                            break;
                        }
                        PlanMsg::Cancelled => {
                            cancelled = true;
                            break;
                        }
                        PlanMsg::Failed(error) => {
                            failed = Some(error);
                            break;
                        }
                    }
                }
            }
            if let Some((files, bytes)) = last_scan {
                self.active_ops[i].scan_files = files;
                self.active_ops[i].scan_bytes = bytes;
            }
            if let Some(resume) = resumed {
                // Cancelada con el resultado ya en el canal: el motor no haría nada, pero al
                // terminar borraría el journal. Se cierra como cualquier planificación cancelada.
                if self.active_ops[i].token.is_cancelled() {
                    cancelled = true;
                } else {
                    self.launch_resumed(i, resume);
                    continue;
                }
            }
            if worker_lost || cancelled || failed.is_some() {
                self.keep_resume_journal(self.active_ops[i].id);
            }

            if worker_lost {
                // El escaneo se detuvo sin resultado (panic del worker): fallo visible.
                crate::logging::log_line(&format!(
                    "op {} sin plan: el hilo de planificación se detuvo",
                    self.active_ops[i].id
                ));
                let op = &mut self.active_ops[i];
                op.plan_rx = None;
                op.summary = Some(worker_stopped_summary(op.request.as_ref()));
                op.finished_epoch_secs = Some(now_epoch_secs());
                op.staging_guards.clear();
                let op_id = op.id;
                self.settle_chained(op_id, false);
                continue;
            }

            if cancelled || failed.is_some() {
                // El escaneo se canceló o falló: cerrar la op (va a historial). Sin journal aún
                // (no se creó hasta arrancar el motor) ni undo (no se copió nada).
                if let Some(error) = failed {
                    crate::logging::log_line(&format!(
                        "operación no iniciada; error de planificación async: {error:?}"
                    ));
                    self.pending_plan_error = Some(error);
                }
                let op = &mut self.active_ops[i];
                op.plan_rx = None;
                op.request = None;
                op.summary = Some(OpSummary::default());
                op.finished_epoch_secs = Some(now_epoch_secs());
                op.staging_guards.clear();
                // Lo encadenado a una op que ni siquiera planificó no se lanza.
                let op_id = op.id;
                self.settle_chained(op_id, false);
                continue;
            }

            if let Some((plan, folder_conflicts)) = done_plan {
                // Reconstruir el request para el pre-check de conflicto y el undo.
                let req = self.active_ops[i].request.clone();
                let kind = self.active_ops[i].plan_kind.clone();
                let record_undo = self.active_ops[i].plan_record_undo;
                // Un pedido de Deshacer conserva su política (`FailIfOccupied`: jamás pisa nada) y
                // nunca pregunta por carpetas: su destino ya se validó.
                let undo_op = self.undo.is_tracked(self.active_ops[i].id);
                // La política se resuelve dentro del motor en worker; no hacer `exists()` aquí.
                let conflict = match (&req, undo_op) {
                    (Some(req), true) => req.conflict,
                    _ => ConflictPolicy::Ask,
                };
                let undo_req = if record_undo { req.clone() } else { None };
                // La papelera necesita SIEMPRE las rutas originales para pasárselas a
                // IFileOperation, aunque esta operación no registre Undo. Antes se reutilizaba
                // `undo_req`; con confirmación de papelera desactivada (`record_undo=false`) eso
                // convertía `sources` en un vector vacío y el Shell terminaba OK sin borrar nada.
                // Las del deshacer también lo conservan (sin registrar historial, ver el terminal):
                // «Reintentar» lo necesita para ofrecer un paso fallido con sus huellas.
                let execution_req = if undo_op
                    || matches!(
                        kind,
                        OpKind::Delete { to_trash: true } | OpKind::TrashIfUnchanged { .. }
                    ) {
                    req.clone()
                } else {
                    undo_req.clone()
                };

                // P3: ¿alguna carpeta de origen ya existe (como carpeta) en el destino? Si sí, la
                // op se detiene a esperar la decisión de carpeta (Fusionar/Reemplazar/Saltar/
                // Cancelar) ANTES de copiar. El escaneo ya terminó (sale de "Calculando…"), pero
                // no arranca el motor todavía: queda en `awaiting_folders` y `pump_ops` abrirá el
                // modal FolderConflict. Las detectó el worker del plan: aquí no se toca el disco.
                // Los enlaces de una copia se preguntan igual, antes que las carpetas.
                let mut plan = plan;
                let found_links = std::mem::take(&mut plan.links.found);
                let links = match &req {
                    Some(req) if !undo_op && !found_links.is_empty() => {
                        Some(links::LinkQuestion::start(req, found_links))
                    }
                    _ => None,
                };
                if !undo_op && (links.is_some() || !folder_conflicts.is_empty()) {
                    let op = &mut self.active_ops[i];
                    op.plan_rx = None;
                    op.scan_files = 0;
                    op.scan_bytes = 0;
                    op.awaiting_folders = Some(PendingFolderPlan {
                        plan,
                        kind,
                        conflict,
                        undo_req,
                        conflicts: folder_conflicts,
                        links,
                    });
                    continue;
                }

                // Sin conflicto de carpeta: arrancar/encolar como siempre.
                // Modo cola: si YA hay otra copiando, esta op vuelve a la cola (placeholder) con
                // su plan resuelto, conservando su id. Si no, arranca el motor en su mismo lugar.
                let another_copying = self
                    .active_ops
                    .iter()
                    .enumerate()
                    .any(|(j, o)| j != i && o.started && o.rx.is_some());
                if self.ops_mode == OpsMode::Queue && another_copying {
                    let op = &mut self.active_ops[i];
                    op.plan_rx = None;
                    op.started = false; // pasa a "en cola"
                    op.pending = Some((plan, kind, conflict));
                    op.request = execution_req;
                    op.scan_files = 0;
                    op.scan_bytes = 0;
                } else {
                    self.promote_planning_to_copy(i, plan, kind, conflict, execution_req);
                }
            }
        }
    }

    /// Drena los mensajes de todas las ops en curso. Abre el modal de conflicto si alguna
    /// op lo pide. Registra el undo de las que terminan. Lanza la siguiente de la cola si
    /// nada corre. Devuelve true si TODO está en reposo (para apagar el timer).
    pub fn pump_ops(&mut self) -> bool {
        self.pump_clipboard_writes();
        // Primero, la fase "Calculando…": recoger planes terminados y arrancar/encolar.
        self.pump_planning();
        self.pump_resume_scan();
        // La escritura async del pegado de texto/imagen (canal de una muestra).
        self.pump_paste_write();
        for i in 0..self.active_ops.len() {
            if self.active_ops[i].rx.is_none() {
                continue;
            }
            // Drenar sin bloquear hacia variables locales (sin retener el préstamo de rx
            // mientras mutamos otros campos de la misma ActiveOp).
            let mut finished: Option<OpSummary> = None;
            let mut last_progress: Option<OpProgress> = None;
            let mut new_conflict: Option<ConflictPrompt> = None;
            // `false` si el terminal fue Cancelled/Failed: decide si se lanzan sus encadenadas.
            let mut ended_done = true;
            // `true` si el worker se fue sin terminal: su journal se conserva para retomar.
            let mut worker_lost = false;
            let op = &mut self.active_ops[i];
            if let Some(rx) = op.rx.as_ref() {
                loop {
                    let msg = match rx.try_recv() {
                        Ok(msg) => msg,
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            // El worker se fue sin terminal (panic): cerrar la op como fallida
                            // en vez de dejarla «en curso» para siempre.
                            crate::logging::log_line(&format!(
                                "op {} terminó sin resultado: el hilo de trabajo se detuvo",
                                op.id
                            ));
                            ended_done = false;
                            worker_lost = true;
                            finished = Some(worker_stopped_summary(op.request.as_ref()));
                            break;
                        }
                    };
                    match msg {
                        OpMsg::Progress(p) => {
                            // Cada progreso, no solo el último del tick: basta con que uno de los archivos
                            // se pueda saltar para que el botón aparezca.
                            op.current_file.note(&p.current, op.request.as_ref());
                            op.current_file.offers_skip |= p.skip_id != 0;
                            last_progress = Some(p);
                        }
                        OpMsg::Conflict(prompt) => new_conflict = Some(prompt),
                        OpMsg::Done(s) => {
                            finished = Some(s);
                            break;
                        }
                        OpMsg::Cancelled(s) => {
                            finished = Some(s);
                            ended_done = false;
                            break;
                        }
                        OpMsg::Failed(error) => {
                            ended_done = false;
                            // Un fallo fatal debe conservar su detalle en el historial. No se
                            // registra origen para reintento: el estado parcial puede ser incierto.
                            let dest = op
                                .request
                                .as_ref()
                                .and_then(|req| req.dest_dir.clone())
                                .unwrap_or_default();
                            finished = Some(OpSummary {
                                items: vec![OpItem::new(dest, OpOutcome::Failed(error), None)],
                                ..Default::default()
                            });
                            break;
                        }
                    }
                }
            }
            if let Some(p) = last_progress {
                let now = std::time::Instant::now();
                let op = &mut self.active_ops[i];
                // Primer progreso = arranque efectivo de la transferencia.
                if op.started_at.is_none() {
                    op.started_at = Some(now);
                }
                // Velocidad instantánea = Δbytes / Δt respecto de la última muestra; el pico
                // es el máximo de todas. (La media y la ETA se derivan al vuelo en op_rows.)
                if let Some((prev_t, prev_bytes)) = op.last_sample {
                    let dt = now.duration_since(prev_t).as_secs_f64();
                    if dt > 0.0 && p.bytes_done >= prev_bytes {
                        let inst = ((p.bytes_done - prev_bytes) as f64 / dt) as u64;
                        op.peak_speed = op.peak_speed.max(inst);
                    }
                }
                op.last_sample = Some((now, p.bytes_done));
                op.progress = Some(p);
            }
            if let Some(prompt) = new_conflict {
                self.active_ops[i].awaiting_conflict = Some(prompt);
            }
            if let Some(summary) = finished {
                let op_id = self.active_ops[i].id;
                // Un archivo saltado a mano también retiene lo encadenado: los borrados de una
                // sincronización se pensaron para una copia completa.
                let clean = ended_done
                    && summary.count_failed() == 0
                    && summary.skipped_by_user().next().is_none();
                self.settle_chained(op_id, clean);
                let kind = self.active_ops[i].plan_kind.clone();
                self.finish_undo_retry(op_id, &kind, &summary);
                if let Some(req) = self.active_ops[i].request.clone() {
                    if matches!(req.kind, OpKind::BatchRename { .. }) {
                        // Reconciliar cada resultado real en orden de ejecución: una operación
                        // cancelada o fallida puede haber renombrado solo parte del lote.
                        for item in &summary.items {
                            if let (Some(source), naygo_core::ops::OpOutcome::Done) =
                                (&item.src, &item.outcome)
                            {
                                let Some(name) =
                                    item.dest.file_name().and_then(|name| name.to_str())
                                else {
                                    continue;
                                };
                                self.completed_changes.push((
                                    naygo_core::ops::rename(source.clone(), name.to_owned()),
                                    true,
                                    Some(item.dest.clone()),
                                ));
                            }
                        }
                    }
                    // En Rename el destino resuelto puede cambiar por conflicto. No inferirlo
                    // desde el nombre solicitado: el motor informa el destino realmente usado.
                    let actual = if matches!(req.kind, OpKind::Rename { .. }) {
                        req.sources
                            .first()
                            .and_then(|source| {
                                summary.items.iter().find(|item| {
                                    item.src.as_ref() == Some(source)
                                        && matches!(item.outcome, naygo_core::ops::OpOutcome::Done)
                                })
                            })
                            .map(|item| item.dest.clone())
                    } else {
                        None
                    };
                    let success = summary.count_done() > 0;
                    if req.dest_dir.is_none() && req.kind.is_move() && self.undo.is_undo_op(op_id) {
                        // El reintento de un paso del deshacer no tiene una carpeta destino: los
                        // archivos vuelven a la suya. Se refresca cada carpeta adonde volvió algo
                        // (y, con el pedido, la de origen).
                        let mut parents = std::collections::HashSet::new();
                        for item in &summary.items {
                            if item.outcome != naygo_core::ops::OpOutcome::Done {
                                continue;
                            }
                            if let Some(parent) = item.dest.parent() {
                                if parents.insert(naygo_core::path_identity::key(parent)) {
                                    let change = OpRequest {
                                        kind: req.kind.clone(),
                                        sources: Vec::new(),
                                        dest_dir: Some(parent.to_path_buf()),
                                        conflict: req.conflict,
                                        guards: Vec::new(),
                                    };
                                    self.completed_changes.push((change, success, None));
                                }
                            }
                        }
                    }
                    self.completed_changes.push((req, success, actual));
                }
                // Registrar el deshacer si corresponde. NO se hace `.take()` del request: se CONSERVA
                // en la op terminada para que el popup "Archivos de la operación" pueda mostrar el
                // contexto (tipo, origen, destino) y calcular las rutas relativas al destino (PUNTO
                // 3). Las ops terminadas están topeadas a 20 (HISTORY_CAP), así que el costo de
                // retener el request es despreciable.
                // Las operaciones de un deshacer conservan su pedido (para «Reintentar») pero no
                // crean un «deshacer el deshacer».
                let registers_undo = !self.undo.is_tracked(op_id) && !self.undo.is_undo_op(op_id);
                if let Some(req) = self.active_ops[i]
                    .request
                    .clone()
                    .filter(|_| registers_undo)
                {
                    // El deshacer de comprimir/extraer NO lo arma `build_undo` (devuelve None para
                    // Compress/Extract): el motor de ops no procesó esta op. El inverso lo calculó el
                    // WORKER (que tiene los `ArchiveOpItem` con el flag `created`) y lo mandó por
                    // `zip_undo_rx`: trashea SOLO lo que la op CREÓ (el .zip al comprimir; al extraer,
                    // solo rutas nuevas, NUNCA preexistentes del usuario). Esto evita los dos bugs de
                    // pérdida de datos (trashear orígenes al comprimir; trashear carpetas/archivos
                    // preexistentes al extraer). Para el resto de ops, el camino normal de `build_undo`.
                    let actions = if matches!(
                        req.kind,
                        OpKind::Delete { to_trash: true } | OpKind::TrashIfUnchanged { .. }
                    ) && !self.active_ops[i].plan_record_undo
                    {
                        // La Papelera siempre conserva su pedido (lo necesita el Shell), pero sólo
                        // registra la restauración si se pidió: las de Deshacer no crean un
                        // «deshacer el deshacer».
                        Vec::new()
                    } else if matches!(
                        req.kind,
                        OpKind::Delete { to_trash: true } | OpKind::TrashIfUnchanged { .. }
                    ) {
                        self.active_ops[i]
                            .trash_receipts_rx
                            .take()
                            .and_then(|rx| rx.recv_timeout(std::time::Duration::from_secs(1)).ok())
                            .unwrap_or_default()
                            .into_iter()
                            .map(|receipt| UndoAction::RestoreTrash {
                                original: receipt.original,
                                trashed_path: receipt.trashed_path,
                            })
                            .collect()
                    } else if matches!(req.kind, OpKind::Compress { .. } | OpKind::Extract) {
                        // El worker SIEMPRE manda el inverso por `undo_tx` ANTES del terminal
                        // (`Done`/`Cancelled`) — ver `spawn_zip_op`. Como aquí ya leímos ese terminal,
                        // el inverso está esperando en el canal y `recv` retorna al instante. Aun así
                        // usamos `recv_timeout` (no `recv` a secas): un `recv` bloqueante en el hilo de
                        // UI es frágil ante un cambio futuro de ese orden (colgaría la app). Con
                        // timeout, en el peor caso perdemos el deshacer de ESA op pero la UI sigue viva.
                        self.active_ops[i]
                            .zip_undo_rx
                            .take()
                            .and_then(|rx| rx.recv_timeout(std::time::Duration::from_secs(1)).ok())
                            .unwrap_or_default()
                    } else {
                        undo::build_undo(&req, &summary).unwrap_or_default()
                    };
                    if !actions.is_empty() {
                        let id = self.next_undo_id;
                        self.next_undo_id += 1;
                        self.undo_history.push(UndoEntry {
                            id,
                            label: self.active_ops[i].label.clone(),
                            when_epoch_secs: now_epoch_secs(),
                            actions,
                            undone: false,
                        });
                        // Tope de 100 entradas (descartar las más viejas).
                        if self.undo_history.len() > 100 {
                            let gone = self.undo_history.remove(0);
                            self.undo.forget(gone.id);
                        }
                    }
                }
                // Terminó una operación: pudo cambiar la validez de cualquier entrada.
                self.request_undo_check();
                // Borrar el journal: la op terminó, ya no hay que retomarla. Si el worker se cayó
                // sin informar, el journal es lo único que sabe hasta dónde llegó: se conserva
                // para que el próximo arranque ofrezca «Retomar».
                if let Some(jid) = self.active_ops[i].journal_id.take() {
                    if worker_lost {
                        crate::logging::log_line(&format!(
                            "journal {jid} conservado: la op terminó sin resultado"
                        ));
                    } else {
                        journal::remove(&self.config_dir, &jid);
                    }
                }
                // Averiguar en un worker quién tiene los archivos que fallaron por estar en uso. La
                // falla se muestra ya; el nombre se agrega cuando llega.
                self.file_users.look_up(op_id, &summary, &kind);
                self.active_ops[i].summary = Some(summary);
                self.active_ops[i].finished_epoch_secs = Some(now_epoch_secs());
                self.active_ops[i].rx = None;
                self.active_ops[i].staging_guards.clear();
            }
        }

        self.active_ops.retain(|op| {
            if op.summary.is_some() && self.drop_preparations.remove(&op.id) {
                return false;
            }
            true
        });
        // Fuera del recorrido por índice: lanzar las encadenadas cuya previa terminó bien.
        self.launch_ready_chained();
        // Deshacer: validez del historial, revalidación previa y fases siguientes.
        self.pump_undo();

        self.pump_link_questions();
        // Abrir el modal de conflicto de CARPETA (P3) si alguna op está parada esperando esa
        // decisión y no hay otro modal abierto. Se prioriza sobre el conflicto por archivo porque
        // ocurre antes en el ciclo (tras el escaneo, antes de copiar): una op no puede tener ambos.
        if self.pending_dialog.is_none() {
            if let Some(idx) = self
                .active_ops
                .iter()
                .position(|o| o.awaiting_folders.is_some())
            {
                let op_id = self.active_ops[idx].id;
                // El `position` de arriba garantiza el Some; si el invariante se rompe, no
                // abrir modal en vez de paniquear.
                if let Some(pf) = self.active_ops[idx].awaiting_folders.as_ref() {
                    if pf.links.is_some() {
                        self.pending_dialog = Some(OpDialog::Links { op_id });
                    } else if let Some(first) = pf.conflicts.first() {
                        let name = first.name.clone();
                        // Carpetas de origen y destino para mostrar "de dónde a dónde". `source` es la
                        // carpeta de origen MISMA (la que se copia/mueve); `dest_root` es el destino
                        // exacto que ya existe (`dest_dir.join(name)`).
                        let source = first.source.clone();
                        let dest_root = first.dest_root.clone();
                        // "restantes" = cuántas carpetas MÁS hay después de esta (para el checkbox).
                        let remaining = pf.conflicts.len().saturating_sub(1);
                        self.pending_dialog = Some(OpDialog::FolderConflict {
                            op_id,
                            name,
                            remaining,
                            source,
                            dest_root,
                        });
                    }
                }
            }
        }

        // Abrir el modal de conflicto por archivo si alguna op lo espera y no hay otro modal.
        if self.pending_dialog.is_none() {
            if let Some(idx) = self
                .active_ops
                .iter()
                .position(|o| o.awaiting_conflict.is_some())
            {
                // El `position` garantiza el Some; si el invariante se rompe, no abrir modal.
                if let Some(prompt) = self.active_ops[idx].awaiting_conflict.clone() {
                    let op_id = self.active_ops[idx].id;
                    self.pending_dialog = Some(OpDialog::Conflict { op_id, prompt });
                }
            }
        }

        // Las ops en cola que el usuario canceló mientras esperaban turno no llegan a correr: se
        // cierran ya como canceladas (y sus encadenadas quedan retenidas).
        self.close_cancelled_queued();

        // Si nada corre y hay una en cola, lanzarla. Una op en cola puede ser:
        //  - `pending_req`: Copy/Move que aún no se planificó → arrancar su `spawn_plan` (fase
        //    "Calculando…") en su mismo lugar, conservando el id.
        //  - `pending`: op ya planificada → spawnear el motor.
        if !self.any_running() {
            if let Some(idx) = self
                .active_ops
                .iter()
                .position(|o| !o.started && (o.pending.is_some() || o.pending_req.is_some()))
            {
                // CONSERVAR el id estable del placeholder: la op que el usuario veía en cola debe
                // seguir refiriéndose con el mismo id al arrancar (si no, un clic en su botón ya
                // no la encontraría).
                let id = self.active_ops[idx].id;
                let label = self.active_ops[idx].label.clone();
                if let Some((req, record_undo)) = self.active_ops[idx].pending_req.take() {
                    // Copy/Move sin planificar: arrancar el escaneo EN SU LUGAR (reusa id/posición).
                    let token = self.active_ops[idx].token.clone();
                    let (rx, _h) = naygo_core::ops::spawn_plan(req.clone(), token);
                    let op = &mut self.active_ops[idx];
                    op.started = true;
                    op.plan_rx = Some(rx);
                    op.request = Some(req.clone());
                    op.plan_kind = req.kind.clone();
                    op.plan_record_undo = record_undo;
                    op.scan_files = 0;
                    op.scan_bytes = 0;
                } else if let Some((plan, kind, conflict)) = self.active_ops[idx].pending.take() {
                    // El `position` garantiza que `pending` o `pending_req` es Some; como
                    // `pending_req` era None (rama else), corresponde `pending`. Si el
                    // invariante se rompe, no arrancar nada en vez de paniquear.
                    let request = self.active_ops[idx].request.take();
                    if matches!(
                        kind,
                        OpKind::Delete { to_trash: true } | OpKind::TrashIfUnchanged { .. }
                    ) {
                        // La Papelera no la ejecuta el motor: worker del Shell en su mismo lugar,
                        // conservando si registra su deshacer (`plan_record_undo`).
                        self.active_ops[idx].started = true;
                        self.promote_planning_to_trash(idx, plan, request);
                    } else {
                        let staging_guards =
                            std::mem::take(&mut self.active_ops[idx].staging_guards);
                        // Quitar el placeholder en cola y spawnear de verdad, con SU token: una
                        // cancelación posterior al arranque también debe llegar al motor.
                        let token = self.active_ops.remove(idx).token;
                        self.spawn_op(
                            id,
                            token,
                            plan,
                            kind,
                            conflict,
                            label,
                            request,
                            staging_guards,
                        );
                    }
                }
            }
        }

        // "En reposo" (apagar el timer) solo si NINGUNA op tiene canal vivo: ni del motor (`rx`)
        // ni de planificación (`plan_rx`), NI está parada esperando una decisión de carpeta
        // (`awaiting_folders`). Una op "Calculando…" mantiene el timer encendido para que
        // `pump_planning` siga drenando; una op parada en el conflicto de carpeta lo mantiene para
        // que el modal siga vivo y la decisión se procese al volver. La escritura async de un
        // pegado (`paste_write_rx`) también mantiene el timer hasta entregar su resultado.
        let counts_pending = self.pump_type_counts();
        let users_pending = self.pump_file_users();
        !counts_pending
            && !users_pending
            && self.undo.idle()
            && self.resume_scan_rx.is_none()
            && self.resume_found.is_empty()
            && self.paste_write_rx.is_none()
            && self.pending_clipboard_writes.is_empty()
            && self
                .active_ops
                .iter()
                .all(|o| o.rx.is_none() && o.plan_rx.is_none() && o.awaiting_folders.is_none())
    }

    /// Procesa a lo sumo 512 entradas por tick. Mientras termina, la presentación usa un total
    /// genérico; el tipo y el tamaño provienen del plan, sin acceso a disco ni copias del resumen.
    fn pump_type_counts(&mut self) -> bool {
        let mut budget = 512usize;
        let mut pending = false;
        for op in &mut self.active_ops {
            let Some(summary) = &op.summary else { continue };
            let start = op.type_count_cursor.min(summary.items.len());
            let end = start.saturating_add(budget).min(summary.items.len());
            let counts = done_type_counts(
                &summary.items[start..end],
                &op.size_map,
                &op.directory_sources,
            );
            op.type_counts.0 += counts.0;
            op.type_counts.1 += counts.1;
            op.type_counts.2 += counts.2;
            op.type_count_cursor = end;
            budget -= end - start;
            pending |= end < summary.items.len();
        }
        pending
    }

    /// Consume el error de planificación pendiente para mostrar un aviso localizado. Se conserva
    /// tipado hasta aquí para el log y las pruebas; la UI decide el texto visible.
    pub fn take_plan_error(&mut self) -> Option<PlanError> {
        self.pending_plan_error.take()
    }

    /// No ocultar automáticamente el progreso antes de anunciar un error pendiente.
    pub(crate) fn has_pending_operation_error(&self) -> bool {
        self.pending_plan_error.is_some() || self.pending_paste_error.is_some()
    }

    /// Resuelve el conflicto pendiente de la op identificada por `op_id` (id ESTABLE, no
    /// posición) con la acción dada. Se busca por id porque el vector se puede haber reordenado
    /// mientras el modal estaba abierto; resolver por posición mandaría la decisión a otra op.
    pub fn resolve_conflict(&mut self, op_id: u64, action: ConflictAction, apply_all: bool) {
        if let Some(op) = self.active_ops.iter_mut().find(|o| o.id == op_id) {
            let _ = op.conflict_tx.send(ConflictDecision { action, apply_all });
            op.awaiting_conflict = None;
        }
        self.pending_dialog = None;
    }

    /// BUG 1: el usuario eligió "Renombrar" en el modal de conflicto. En vez de resolver con un
    /// sufijo automático, abrimos el modal de NOMBRE (kind==3) precargado con una sugerencia "(N)"
    /// para que escriba el nombre nuevo. El conflicto sigue pendiente en el motor (no se envía
    /// ninguna decisión todavía); se resolverá al confirmar el modal de nombre, en `name_confirm`,
    /// con `ConflictAction::RenameTo`. Si no hay un conflicto abierto para `op_id`, no hace nada.
    pub fn begin_conflict_rename(&mut self, op_id: u64) {
        // Tomar el prompt del conflicto activo (el modal abierto es el de ESTA op).
        let existing = match &self.pending_dialog {
            Some(OpDialog::Conflict { op_id: did, prompt }) if *did == op_id => {
                prompt.existing.clone()
            }
            _ => return,
        };
        // Candidato sintáctico (2), sin tocar el filesystem desde el callback. El motor vuelve
        // a deduplicar en su worker si ese nombre también se ocupó mientras el modal estaba abierto.
        let suggestion = conflict_rename_suggestion(&existing);
        let suggested_name = suggestion
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Nombre original (para el título "Nuevo nombre para «X»").
        let display = existing
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Carpeta donde vive el archivo en conflicto (el destino del rename).
        let dir = existing
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        // Reemplazar el modal de conflicto por el de nombre. NO se borra `awaiting_conflict` de la
        // op: el motor sigue esperando la decisión; cancelar este modal debe volver a ofrecer el
        // conflicto (ver `name_cancel_reopens_conflict`).
        self.pending_dialog = Some(OpDialog::NameInput {
            purpose: NamePurpose::ConflictRename { op_id, display },
            dir,
            buf: suggested_name,
        });
    }

    /// Cancela TODA la operación identificada por `op_id` desde el diálogo de conflicto, SIN
    /// decidir el choque pendiente. Espeja `cancel_op` (cancela el token) más la limpieza que
    /// hace `resolve_conflict` (borra `awaiting_conflict` y cierra el modal), pero NO envía una
    /// `ConflictDecision`. El worker está bloqueado esperando la decisión con
    /// `recv_timeout(50ms)` y, entre timeouts, revisa el token (ver `engine::exec_copy_step`):
    /// al cancelarlo despierta dentro de ~50ms y aborta limpio (devuelve `Skipped`). Por eso
    /// basta cancelar el token; no hace falta cerrar el sender ni mandar una variante especial.
    /// Resuelve por id ESTABLE (no posición) por la misma razón que `cancel_op`/`resolve_conflict`.
    pub fn cancel_conflict(&mut self, op_id: u64) {
        if let Some(op) = self.active_ops.iter_mut().find(|o| o.id == op_id) {
            op.token.cancel();
            op.awaiting_conflict = None;
        }
        self.pending_dialog = None;
    }

    /// Resuelve el conflicto de CARPETA (P3) de la op `op_id` con la `decision` dada. Resuelve por
    /// id ESTABLE (no posición). `decision_int`: 0=Fusionar 1=Reemplazar 2=Saltar. Con `apply_all`,
    /// la misma decisión se aplica a TODAS las carpetas en conflicto de esa op; si no, solo a la
    /// primera (la que muestra el modal) y, si quedan más, el modal se reabre para la siguiente.
    /// Cuando ya no quedan carpetas por decidir, se arranca el motor con el plan ajustado.
    pub fn resolve_folder_conflict(&mut self, op_id: u64, decision_int: i32, apply_all: bool) {
        let decision = match decision_int {
            1 => FolderDecision::Replace,
            2 => FolderDecision::Skip,
            _ => FolderDecision::Merge,
        };
        self.pending_dialog = None;
        let Some(idx) = self.active_ops.iter().position(|o| o.id == op_id) else {
            return;
        };
        let Some(mut pf) = self.active_ops[idx].awaiting_folders.take() else {
            return;
        };
        if apply_all {
            // Aplicar la decisión a TODAS las carpetas en conflicto, en orden.
            let roots: Vec<PathBuf> = pf.conflicts.iter().map(|c| c.dest_root.clone()).collect();
            for root in &roots {
                apply_folder_decision(&mut pf.plan, root, decision);
            }
            pf.conflicts.clear();
        } else if !pf.conflicts.is_empty() {
            // Solo la primera carpeta (la del modal); el resto sigue pendiente.
            let root = pf.conflicts.remove(0).dest_root;
            apply_folder_decision(&mut pf.plan, &root, decision);
        }

        if pf.conflicts.is_empty() {
            // Todas decididas: arrancar el motor con el plan ajustado.
            self.launch_resolved_folder_plan(idx, pf);
        } else {
            // Quedan carpetas: volver a parquear la op; `pump_ops` reabrirá el modal para la
            // siguiente.
            self.active_ops[idx].awaiting_folders = Some(pf);
        }
    }

    /// Cancela TODA la operación parada en el conflicto de carpeta (botón "Cancelar", Esc o velo).
    /// A diferencia de `cancel_conflict` (que cancela un worker vivo), aquí NO hay motor lanzado
    /// todavía: la op estaba esperando la decisión de carpeta tras el escaneo. Se cancela el token
    /// (por prolijidad), se descarta el plan pendiente y se cierra la op a historial (sin copiar
    /// nada, sin journal ni undo). Resuelve por id ESTABLE.
    pub fn cancel_folder_conflict(&mut self, op_id: u64) {
        if let Some(op) = self.active_ops.iter_mut().find(|o| o.id == op_id) {
            op.token.cancel();
            op.awaiting_folders = None;
            op.request = None;
            // Cerrar a historial: la op no llegó a copiar nada.
            op.summary = Some(OpSummary::default());
            op.finished_epoch_secs = Some(now_epoch_secs());
            op.staging_guards.clear();
        }
        self.pending_dialog = None;
    }

    /// Arranca el motor para una op cuyo conflicto de carpeta ya se resolvió (plan ajustado). En
    /// modo cola, si ya hay otra copiando, vuelve la op a la cola (placeholder con su plan),
    /// conservando su id; si no, la promueve a copia en su mismo lugar. Espeja la rama de
    /// `pump_planning` que arranca/encola tras el escaneo.
    fn launch_resolved_folder_plan(&mut self, idx: usize, pf: PendingFolderPlan) {
        let PendingFolderPlan {
            plan,
            kind,
            conflict,
            undo_req,
            ..
        } = pf;
        let another_copying = self
            .active_ops
            .iter()
            .enumerate()
            .any(|(j, o)| j != idx && o.started && o.rx.is_some());
        if self.ops_mode == OpsMode::Queue && another_copying {
            let op = &mut self.active_ops[idx];
            op.started = false; // pasa a "en cola" con su plan ya resuelto
            op.pending = Some((plan, kind, conflict));
            op.request = undo_req;
        } else {
            self.promote_planning_to_copy(idx, plan, kind, conflict, undo_req);
        }
    }

    /// Cancela la op identificada por `op_id` (id ESTABLE de `ActiveOp`, no posición). Se
    /// resuelve por id porque el vector `active_ops` se reordena entre el render del panel y
    /// el clic del usuario (poda de terminadas, avance de la cola): un índice posicional
    /// cancelaría otra op real. Si la op ya no existe, no hace nada.
    pub fn cancel_op(&mut self, op_id: i32) {
        if let Some(op) = self.active_ops.iter().find(|o| o.id as i32 == op_id) {
            op.token.cancel();
        }
    }

    /// Cancela TODAS las operaciones activas de un golpe (botón "Cancelar todo" del panel, tras
    /// confirmar). Itera `active_ops` y cancela el token de cada op que NO terminó (las del
    /// historial ya no tienen nada que cancelar). Cubre los tres estados activos: copiando (el
    /// motor ve el token), "Calculando…" (el worker de plan ve el token) y en cola (su token queda
    /// cancelado y el siguiente `pump_ops` la cierra sin lanzarla: `close_cancelled_queued`). Una
    /// op detenida en un conflicto también se cancela (el worker sale del `recv_timeout` y
    /// aborta). Devuelve cuántas ops se cancelaron.
    pub fn cancel_all_ops(&mut self) -> usize {
        let mut n = 0;
        for op in self.active_ops.iter() {
            // "Activa" = aún no es historial: tiene canal del motor o de plan vivo, está esperando
            // una decisión de carpeta, o está en cola esperando turno.
            let active = op.rx.is_some()
                || op.plan_rx.is_some()
                || op.awaiting_folders.is_some()
                || !op.started;
            if active {
                op.token.cancel();
                n += 1;
            }
        }
        n
    }

    /// Pausa la op identificada por `op_id` (el motor se detiene en el siguiente
    /// `wait_if_paused`). Se resuelve por id estable, no por posición (ver `cancel_op`).
    pub fn pause_op(&mut self, op_id: i32) {
        if let Some(op) = self.active_ops.iter().find(|o| o.id as i32 == op_id) {
            op.token.pause();
        }
    }

    /// Reanuda la op identificada por `op_id` si estaba pausada. Se resuelve por id estable,
    /// no por posición (ver `cancel_op`).
    pub fn resume_op(&mut self, op_id: i32) {
        if let Some(op) = self.active_ops.iter().find(|o| o.id as i32 == op_id) {
            op.token.resume();
        }
    }

    /// Salta un archivo de la op `op_id` y sigue con el siguiente. `skip_id` es el número del
    /// archivo que la tarjeta mostraba al hacer clic ([`OpRowData::skip_id`]): si ya terminó, no
    /// pasa nada, y nunca se salta el que viene después. Tampoco cuenta un segundo clic
    /// inmediato: con un doble clic la tarjeta ya puede mostrar el archivo siguiente.
    pub fn skip_op(&mut self, op_id: i32, skip_id: i32) {
        let Some(skip_id) = u64::try_from(skip_id).ok().filter(|id| *id != 0) else {
            return;
        };
        if self.last_skip.is_some_and(|(last, at)| {
            last == op_id && at.elapsed() < naygo_platform::window::double_click_time()
        }) {
            return;
        }
        if let Some(op) = self.active_ops.iter().find(|o| o.id as i32 == op_id) {
            op.token.request_skip(skip_id);
            self.last_skip = Some((op_id, std::time::Instant::now()));
        }
    }

    /// Tope de operaciones terminadas que se conservan como historial reciente.
    const HISTORY_CAP: usize = 20;

    /// Poda las ops terminadas viejas, conservando como historial las `HISTORY_CAP` más
    /// recientes (con su resumen). Las en curso y las en cola se conservan siempre. El
    /// llamador decide cuándo podar (al iniciar una op nueva).
    pub fn prune_finished(&mut self) {
        // Una op cuenta como "terminada" (historial) si ya no tiene NINGÚN canal (ni del motor ni
        // de planificación), arrancó alguna vez y no quedó en cola. Excluir las "Calculando…"
        // (plan_rx vivo): aún están trabajando, no son historial.
        // Las de una fase de Deshacer en curso se conservan hasta leer su resumen.
        let tracked = self.undo.tracked_op_ids();
        let is_finished = |o: &ActiveOp| {
            o.rx.is_none()
                && o.plan_rx.is_none()
                && o.awaiting_folders.is_none()
                && o.started
                && o.pending.is_none()
                && o.pending_req.is_none()
                && !tracked.contains(&o.id)
        };
        let finished_total = self.active_ops.iter().filter(|o| is_finished(o)).count();
        if finished_total <= Self::HISTORY_CAP {
            return;
        }
        // Hay que descartar las más viejas: se conservan las últimas HISTORY_CAP terminadas
        // (las del final del vector, que es el orden de llegada) y todas las activas/en cola.
        let mut to_drop = finished_total - Self::HISTORY_CAP;
        self.active_ops.retain(|o| {
            if is_finished(o) && to_drop > 0 {
                to_drop -= 1;
                false
            } else {
                true
            }
        });
        let alive: std::collections::HashSet<u64> = self.active_ops.iter().map(|o| o.id).collect();
        self.undo.retain_ops(&alive);
    }

    // --- Datos para la UI (modal activo + filas de progreso) ---

    /// Datos planos del modal activo para Slint. `kind`: 0=ninguno 1=borrado 2=conflicto
    /// 3=nombre 4=pegar 5=retomar 6=conflicto de carpeta (P3) 7=portapapeles 8=enlaces.
    pub fn dialog_vm(&self) -> OpDialogVmData {
        match &self.pending_dialog {
            Some(OpDialog::ConfirmDelete { sources, permanent }) => OpDialogVmData {
                kind: 1,
                del_count: sources.len() as i32,
                del_permanent: *permanent,
                del_preview: delete_preview(sources),
                ..Default::default()
            },
            Some(OpDialog::Conflict { op_id, prompt }) => {
                // Comparación LADO A LADO: cada lado (existente | nuevo) trae nombre/tamaño/fecha/
                // tipo ya formateados para la UI. Tamaño con `SizeFormat::Auto` (igual que el panel
                // de ops); fecha en la zona local con el formato ISO por defecto.
                // Tipo de la op en conflicto (para el verbo del encabezado): se resuelve por id
                // estable en `active_ops` (el vector se puede reordenar). Si no se encuentra, "otro".
                let op_kind = self
                    .active_ops
                    .iter()
                    .find(|o| o.id == *op_id)
                    .map(|o| op_kind_code(&o.plan_kind))
                    .unwrap_or(5);
                let (ex_name, ex_size, ex_date, ex_ext) = conflict_side(
                    &prompt.existing,
                    prompt.existing_size,
                    prompt.existing_modified,
                    prompt.existing_is_dir,
                );
                let (in_name, in_size, in_date, in_ext) = conflict_side(
                    &prompt.incoming,
                    prompt.incoming_size,
                    prompt.incoming_modified,
                    prompt.incoming_is_dir,
                );
                OpDialogVmData {
                    kind: 2,
                    op_kind,
                    conflict_name: ex_name.clone(),
                    // "De dónde a dónde": la carpeta que CONTIENE el archivo entrante (`incoming` es
                    // el origen del paso) y la que CONTIENE el archivo que ya existe (`existing` es el
                    // destino). Se muestran como rutas atenuadas bajo el encabezado.
                    conflict_from: folder_of(&prompt.incoming),
                    conflict_to: folder_of(&prompt.existing),
                    existing_name: ex_name,
                    existing_size: ex_size,
                    existing_date: ex_date,
                    existing_ext: ex_ext,
                    existing_is_dir: prompt.existing_is_dir,
                    incoming_name: in_name,
                    incoming_size: in_size,
                    incoming_date: in_date,
                    incoming_ext: in_ext,
                    incoming_is_dir: prompt.incoming_is_dir,
                    conflict_advanced: op_kind != op_kind_code(&OpKind::Extract),
                    ..Default::default()
                }
            }
            Some(OpDialog::FolderConflict {
                name,
                remaining,
                source,
                dest_root,
                ..
            }) => OpDialogVmData {
                kind: 6,
                folder_name: name.clone(),
                // Solo ofrecer "aplicar a todas" cuando hay MÁS de una carpeta en conflicto.
                folder_more: *remaining > 0,
                // "De dónde a dónde": la carpeta que CONTIENE el origen y la que CONTIENE el destino
                // existente (ambos `parent()`), para que el usuario vea desde y hacia qué carpeta se
                // mueve/copia la carpeta en conflicto.
                conflict_from: folder_of(source),
                conflict_to: folder_of(dest_root),
                ..Default::default()
            },
            Some(OpDialog::NameInput { purpose, buf, .. }) => OpDialogVmData {
                kind: 3,
                name_title: match purpose {
                    // El título lo trae el caller ya traducido (`op.new_file`/`op.new_folder`),
                    // porque `OpsCtrl` no tiene acceso a la configuración/idioma. La UI lo muestra
                    // tal cual (ver `op-dialogs.slint`: usa `name-title` para nuevo archivo/carpeta).
                    NamePurpose::NewFile { label, .. } | NamePurpose::NewDir { label } => {
                        label.clone()
                    }
                    NamePurpose::Paste { ext, .. } => format!("Pegar como nombre.{ext}"),
                    // El título lo arma la UI (i18n) a partir de `name_conflict_for`; aquí solo
                    // dejamos un texto de respaldo por si se mostrara sin traducir.
                    NamePurpose::ConflictRename { display, .. } => {
                        format!("Nuevo nombre para «{display}»")
                    }
                    // El título del modal de comprimir lo pone la UI con `slint.zipname.title`
                    // (ver `name_is_compress`); este literal es solo un respaldo sin traducir.
                    NamePurpose::Compress { .. } => "Comprimir en .zip".to_string(),
                },
                // Nombre original en conflicto: la UI lo usa para el título traducido
                // "Nuevo nombre para «X»". Vacío para los demás propósitos.
                name_conflict_for: match purpose {
                    NamePurpose::ConflictRename { display, .. } => display.clone(),
                    _ => String::new(),
                },
                // La UI usa el título traducido del .zip cuando el modal es para comprimir.
                name_is_compress: matches!(purpose, NamePurpose::Compress { .. }),
                name_value: buf.clone(),
                name_valid: naygo_core::ops::names::is_valid_name(buf),
                name_select_len: match purpose {
                    NamePurpose::NewFile {
                        template: Some(kind),
                        ..
                    } => naygo_core::new_file::stem_len(buf, &kind.ext),
                    _ => 0,
                },
                ..Default::default()
            },
            Some(OpDialog::Links { op_id }) => OpDialogVmData {
                kind: 8,
                links: self.links_dialog_data(*op_id),
                ..Default::default()
            },
            Some(OpDialog::Resume { .. }) => OpDialogVmData {
                kind: 5,
                ..Default::default()
            },
            Some(OpDialog::ClipboardHistory) => OpDialogVmData {
                kind: 7,
                ..Default::default()
            },
            _ => OpDialogVmData::default(),
        }
    }

    /// Filas del modal "retomar" (id + etiqueta) si está activo; vacío si no.
    pub fn resume_rows(&self) -> Vec<(String, String)> {
        match &self.pending_dialog {
            Some(OpDialog::Resume { items }) => {
                items.iter().map(|j| (j.id.clone(), j.label())).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Filas del panel de progreso (una por op activa, en cola o terminada/historial).
    /// Calcula al vuelo el transcurrido, la velocidad media (bytes_done/elapsed), la velocidad
    /// pico (acumulada en el poll) y la ETA (bytes restantes / velocidad media). Los tamaños se
    /// formatean con `SizeFormat::Auto` (el OpsCtrl no tiene acceso a Settings).
    pub fn op_rows(
        &self,
        date_fmt: naygo_core::format::DateFormat,
        texts: &OpStatusTexts,
    ) -> Vec<OpRowData> {
        use naygo_core::format::{
            format_duration, format_size, format_speed, format_time, SizeFormat,
        };
        const FMT: SizeFormat = SizeFormat::Auto;
        // Sin velocidad medida todavía, nada: «0 B/s» parecería que está trabada.
        let speed_text = |speed: u64| {
            if speed > 0 {
                format_speed(speed)
            } else {
                String::new()
            }
        };
        let mut rows: Vec<OpRowData> = self
            .active_ops
            .iter()
            .map(|o| {
                let running = o.rx.is_some();
                let in_queue = !o.started;
                let paused = o.token.is_paused();

                let (bytes_done, bytes_total, files_done, files_total, current_file) =
                    match &o.progress {
                        Some(p) => (
                            p.bytes_done,
                            p.bytes_total,
                            p.files_done as i32,
                            p.files_total as i32,
                            p.current
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                        ),
                        None => (0, 0, 0, 0, String::new()),
                    };

                let percent = if bytes_total > 0 {
                    (bytes_done as f32 / bytes_total as f32) * 100.0
                } else if o.summary.is_some() {
                    100.0
                } else if let Some(p) = o.progress.as_ref().filter(|p| p.files_total > 0) {
                    // Sin bytes que medir (archivos vacíos, enlaces, o falló todo lo demás).
                    (p.finished_files().min(p.files_total) as f32 / p.files_total as f32) * 100.0
                } else {
                    0.0
                };

                // Transcurrido + velocidad media + ETA, derivados de `started_at`.
                let elapsed_secs = o
                    .started_at
                    .map(|t| t.elapsed().as_secs_f64())
                    .unwrap_or(0.0);
                let avg_speed = if elapsed_secs > 0.0 {
                    (bytes_done as f64 / elapsed_secs) as u64
                } else {
                    0
                };
                let eta = if avg_speed > 0 && bytes_total > bytes_done {
                    format_duration((bytes_total - bytes_done) / avg_speed)
                } else {
                    String::new()
                };

                let planning = o.is_planning();

                // 0=en curso 1=en cola 2=historial 3=calculando (escaneo del plan en curso).
                let kind = if o.summary.is_some() {
                    2
                } else if planning {
                    3
                } else if in_queue {
                    1
                } else {
                    0
                };

                // Detalle de elementos (solo historial): nombres inline si son 1-2, o un enlace
                // con tipos conocidos del plan si son más. No se accede al filesystem aquí.
                let (files_summary, has_file_list, files_done_count) = match &o.summary {
                    Some(s) => file_summary_of(s),
                    None => (String::new(), false, 0),
                };
                let (known_files, known_directories, unknown_entries) = match &o.summary {
                    Some(summary) if o.type_count_cursor < summary.items.len() => {
                        (0, 0, files_done_count)
                    }
                    Some(_) => o.type_counts,
                    None => (0, 0, 0),
                };

                let status = if planning {
                    // "Calculando… N archivos, M tamaño". El texto base "Calculando…" lo pinta el
                    // panel con Tr; aquí van los contadores del escaneo (ya formateados).
                    if o.scan_files > 0 {
                        texts
                            .scanning
                            .replace("{files}", &o.scan_files.to_string())
                            .replace("{size}", &format_size(o.scan_bytes, FMT))
                    } else {
                        String::new()
                    }
                } else if in_queue {
                    texts.queued.clone()
                } else if let Some(s) = &o.summary {
                    let mut t = texts
                        .done
                        .replace("{done}", &s.count_done().to_string())
                        .replace("{skipped}", &s.count_skipped().to_string())
                        .replace("{failed}", &s.count_failed().to_string());
                    // Al RETOMAR: avisar los orígenes que cambiaron/desaparecieron y se omitieron
                    // (antes se descartaban en silencio).
                    if o.resume_skipped > 0 {
                        t.push_str(" · ");
                        t.push_str(
                            &texts
                                .resume_skipped
                                .replace("{n}", &o.resume_skipped.to_string()),
                        );
                    }
                    t
                } else if paused {
                    texts.paused.clone()
                } else if o.awaiting_conflict.is_some() || o.awaiting_folders.is_some() {
                    texts.awaiting.clone()
                } else if o.progress.as_ref().is_some_and(|p| p.verifying) {
                    texts.verifying.clone()
                } else {
                    texts.running.clone()
                };

                // Lo que la detiene, si algo la detiene: el panel lo pone en el lugar del ritmo.
                let held = kind == 0
                    && (paused
                        || o.awaiting_conflict.is_some()
                        || o.awaiting_folders.is_some()
                        || o.progress.as_ref().is_some_and(|p| p.verifying));

                OpRowData {
                    // `index` lleva el id ESTABLE de la op (no su posición): la UI lo guarda y lo
                    // devuelve a los handlers, que resuelven la op por id. Así un clic siempre
                    // afecta a la op correcta aunque el vector se reordene entre render y clic.
                    index: o.id as i32,
                    label: o.label.clone(),
                    percent,
                    state_note: if held { status.clone() } else { String::new() },
                    status,
                    running,
                    paused,
                    bytes_done: format_size(bytes_done, FMT),
                    bytes_total: if bytes_total > 0 {
                        format_size(bytes_total, FMT)
                    } else {
                        String::new()
                    },
                    files_done,
                    files_total,
                    current_file,
                    speed: speed_text(avg_speed),
                    speed_peak: speed_text(o.peak_speed),
                    eta,
                    elapsed: format_duration(elapsed_secs as u64),
                    kind,
                    op_kind: op_kind_code(&o.plan_kind),
                    // Fecha de FIN solo para el historial: se ajusta el epoch UTC al huso local
                    // (mismo criterio que las columnas del panel) y se formatea con el formato de
                    // fecha con el formato elegido por el usuario (`date_fmt`, que el llamador toma
                    // de la config), igual que el historial de acciones. Vacío para las filas en
                    // curso/cola/planificación.
                    when: if kind == 2 {
                        format_time(
                            o.finished_epoch_secs
                                .map(|s| s as i64 + crate::logging::tz_offset_secs()),
                            date_fmt,
                        )
                    } else {
                        String::new()
                    },
                    files_summary,
                    // Con algo saltado también: la fila nombra a lo sumo dos, la lista los trae todos.
                    has_file_list: has_file_list
                        || o.summary.as_ref().is_some_and(|s| {
                            s.count_failed() > 0 || s.skipped_by_user().next().is_some()
                        }),
                    has_errors: o.summary.as_ref().is_some_and(|s| s.count_failed() > 0),
                    files_done_count,
                    known_files,
                    known_directories,
                    unknown_entries,
                    // Solo la fila EN CURSO muestra la carpeta del archivo actual.
                    current_folder: if kind == 0 {
                        o.current_file.folder()
                    } else {
                        String::new()
                    },
                    skip_id: match &o.progress {
                        Some(p) if kind == 0 => i32::try_from(p.skip_id).unwrap_or(0),
                        _ => 0,
                    },
                    offers_skip: kind == 0 && o.current_file.offers_skip,
                    skipped_note: match (&o.summary, &o.progress) {
                        (Some(summary), _) => skipped_names(summary),
                        (None, Some(p)) if p.files_skipped > 0 => Some(p.files_skipped.to_string()),
                        _ => None,
                    }
                    .map(|list| texts.skipped_list.replace("{list}", &list))
                    .unwrap_or_default(),
                    in_use_note: texts.in_use.note(self.file_users.of_op(o.id)),
                    file_position_n: file_position_n(
                        o.progress.as_ref().map_or(0, |p| p.finished_files()),
                        files_total,
                        o.summary.is_some(),
                    ),
                }
            })
            .collect();

        // Historial "nuevos arriba": solo se reordena la PRESENTACIÓN de las filas terminadas
        // (`kind==2`), de más reciente a más antigua según su instante de fin. Es un cambio
        // puramente visual sobre la copia de filas que se manda a la UI: NO altera `active_ops`
        // (el orden real de las ops), ni el undo, ni la ejecución. Las filas en curso/cola/
        // planificación conservan su orden.
        //
        // Se recogen las posiciones de las filas `kind==2` y, en esas MISMAS posiciones, se colocan
        // las filas de historial ordenadas por su timestamp de fin descendente. El timestamp se
        // busca por el id estable de la op (`row.index`), no por posición. `sort_by` es estable:
        // los empates de timestamp conservan su orden previo. Las ops sin fin registrado (clave 0)
        // quedan al final.
        let history_positions: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.kind == 2)
            .map(|(i, _)| i)
            .collect();
        if history_positions.len() > 1 {
            let mut history_rows: Vec<OpRowData> =
                history_positions.iter().map(|&i| rows[i].clone()).collect();
            history_rows.sort_by(|a, b| {
                let ts = |r: &OpRowData| {
                    // `index` guarda el id estable de la op; se busca su timestamp de fin.
                    self.active_ops
                        .iter()
                        .find(|o| o.id as i32 == r.index)
                        .and_then(|o| o.finished_epoch_secs)
                        .unwrap_or(0)
                };
                ts(b).cmp(&ts(a))
            });
            for (pos, row) in history_positions.iter().zip(history_rows) {
                rows[*pos] = row;
            }
        }

        rows
    }

    /// Archivos fallidos conocidos del plan original de copiar/mover. No se reenumera
    /// ningún árbol ni se repiten éxitos/saltados. Se calcula por demanda, sin I/O.
    pub fn retry_files(&self, op_id: u64) -> Option<RetryOffer> {
        let op = self.active_ops.iter().find(|o| o.id == op_id)?;
        let request = op.request.as_ref()?;
        if !(request.kind == OpKind::Copy || request.kind.is_move()) {
            return None;
        }
        let summary = op.summary.as_ref()?;
        let done_sources: std::collections::HashSet<_> = summary
            .items
            .iter()
            .filter(|i| matches!(i.outcome, OpOutcome::Done))
            .filter_map(|i| i.src.as_ref())
            .collect();
        let done_destinations: std::collections::HashSet<_> = summary
            .items
            .iter()
            .filter(|i| matches!(i.outcome, OpOutcome::Done))
            .map(|i| &i.dest)
            .collect();
        // Carpetas del destino que no se pudieron crear (p. ej. un archivo ocupa su nombre): lo de
        // adentro no se ofrece, la revisión del reintento fallaría entera por su carpeta. Una carpeta
        // que sí se creó y sólo no pudo retirar la de origen (en uso, acceso denegado) no cuenta:
        // sus hijos fallidos se pueden reintentar.
        let failed_dirs: std::collections::HashSet<_> = summary
            .items
            .iter()
            .filter(|i| {
                i.is_dir
                    && matches!(&i.outcome, OpOutcome::Failed(detail)
                        if !naygo_core::ops::is_dir_source_kept_failure(detail))
            })
            .map(|i| naygo_core::path_identity::key(&i.dest))
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut files = Vec::new();
        for item in &summary.items {
            let OpOutcome::Failed(detail) = &item.outcome else {
                continue;
            };
            if item
                .dest
                .ancestors()
                .any(|dir| failed_dirs.contains(&naygo_core::path_identity::key(dir)))
            {
                continue;
            }
            // Enlaces (resultado previsto), lo ya publicado en el destino con el origen conservado
            // (chocaría con su propia copia) y carpetas ilegibles no se reintentan: ver
            // `is_retryable_failure`.
            if !naygo_core::ops::is_retryable_failure(detail) {
                continue;
            }
            let Some(source) = &item.src else {
                continue;
            };
            if !op.size_map.contains_key(source) {
                continue;
            }
            if done_sources.contains(source) || done_destinations.contains(&item.dest) {
                continue;
            }
            let file = naygo_core::ops::retry::RetryFile {
                source: source.clone(),
                destination: item.dest.clone(),
            };
            if seen.insert((file.source.clone(), file.destination.clone())) {
                files.push(file);
                if files.len() > 10_000 {
                    return None;
                }
            }
        }
        if files.is_empty() || files.len() > 10_000 {
            return None;
        }
        Some(RetryOffer {
            kind: request.kind.clone(),
            files,
            total_failed: summary.count_failed(),
            // Lo reintentado conserva las protecciones del pedido original: las huellas de lo
            // que debía seguir intacto (Deshacer) y la política que nunca reemplaza.
            guards: request.guards.clone(),
            conflict: if request.conflict == ConflictPolicy::FailIfOccupied {
                ConflictPolicy::FailIfOccupied
            } else {
                ConflictPolicy::Ask
            },
        })
    }

    pub fn op_file_list(&self, op_id: u64) -> Vec<OpFileEntry> {
        use naygo_core::format::{format_size, SizeFormat};
        let Some(op) = self.active_ops.iter().find(|o| o.id == op_id) else {
            return Vec::new();
        };
        let Some(summary) = &op.summary else {
            return Vec::new();
        };
        // Raíz para calcular las rutas RELATIVAS (PUNTO 3): la carpeta DESTINO de la op. Las rutas de
        // `summary.items` son las de DESTINO (`step.to`), así que se recortan contra el destino. Si
        // no hay request/destino (Delete, Create…), `rel_path` cae al nombre del archivo.
        let dest_root: Option<&Path> = op.request.as_ref().and_then(|r| r.dest_dir.as_deref());
        summary
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let path = &item.dest;
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                // Ruta relativa al destino: ".git/config" en vez de solo "config". Si no comparte
                // prefijo (otra unidad, ruta rara) o no hay destino, cae al nombre.
                let rel_path = rel_to_root(path, dest_root).unwrap_or_else(|| name.clone());
                // Tamaño: se lee del mapa que el PLAN ya conocía al copiar/mover (origen →
                // bytes), NO del disco: un `fs::metadata` por ítem en el hilo de UI con archivos
                // de miles era una ráfaga de syscalls bloqueantes al abrir el popup. Solo los
                // Done con tamaño conocido muestran; saltados/fallidos/carpetas/ops de zip (sin
                // plan) quedan vacíos.
                let size = match (
                    &item.outcome,
                    item.src.as_ref().and_then(|s| op.size_map.get(s)),
                ) {
                    (naygo_core::ops::OpOutcome::Done, Some(bytes)) => {
                        format_size(*bytes, SizeFormat::Auto)
                    }
                    _ => String::new(),
                };
                // 0=hecho 1=saltado 2=fallido (la UI lo pinta con color).
                let (status, detail) = match &item.outcome {
                    naygo_core::ops::OpOutcome::Done => (0, String::new()),
                    // Un omitido con motivo (p. ej. Deshacer no tocó algo que cambió) lo muestra.
                    naygo_core::ops::OpOutcome::Skipped => {
                        (1, item.skip_reason.clone().unwrap_or_default())
                    }
                    naygo_core::ops::OpOutcome::Failed(why) => (2, why.clone()),
                };
                OpFileEntry {
                    name,
                    rel_path,
                    size,
                    status,
                    detail,
                    users: self.file_users.of_item(op_id, index).to_vec(),
                }
            })
            .collect()
    }

    /// Contexto de la op terminada `op_id` para el ENCABEZADO del popup (PUNTO 3): tipo + carpetas
    /// de origen/destino + estadísticas (totales + hechos/saltados/fallidos + tamaño total). Se
    /// deriva de `request` (sources/dest/kind) y `summary` (items + bytes). Vacío si la op no existe
    /// o no terminó.
    pub fn op_file_context(&self, op_id: u64) -> OpFileContext {
        use naygo_core::format::{format_size, SizeFormat};
        let Some(op) = self.active_ops.iter().find(|o| o.id == op_id) else {
            return OpFileContext::default();
        };
        let Some(summary) = &op.summary else {
            return OpFileContext::default();
        };
        // Tipo: 0=Copiar 1=Mover 2=otra. Se toma del request (si lo hay).
        let kind = match op.request.as_ref().map(|r| &r.kind) {
            Some(OpKind::Copy) | Some(OpKind::Duplicate) => 0,
            Some(OpKind::Move) | Some(OpKind::MoveAs { .. }) => 1,
            _ => 2,
        };
        // Origen = carpeta que CONTIENE la primera fuente (de dónde salen los archivos).
        let origin = op
            .request
            .as_ref()
            .and_then(|r| r.sources.first())
            .and_then(|s| s.parent())
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let dest = op
            .request
            .as_ref()
            .and_then(|r| r.dest_dir.as_deref())
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        OpFileContext {
            kind,
            origin,
            dest,
            total_files: summary.items.len() as i32,
            done: summary.count_done() as i32,
            skipped: summary.count_skipped() as i32,
            failed: summary.count_failed() as i32,
            total_size: format_size(summary.bytes_done, SizeFormat::Auto),
        }
    }

    // --- Aplicar decisiones de los modales ---

    /// Actualiza el texto del campo de nombre mientras el usuario escribe (revalida).
    pub fn name_changed(&mut self, value: String) {
        if let Some(OpDialog::NameInput { buf, .. }) = &mut self.pending_dialog {
            *buf = value;
        }
    }

    /// Confirma el modal de nombre: crea archivo/carpeta, pega, o resuelve un conflicto con el
    /// nombre elegido (BUG 1). Devuelve true si arrancó/empujó una op (para reactivar el timer).
    ///
    /// `compress_label` es la etiqueta i18n ya resuelta (`ops.kind_compress`) que el panel de
    /// progreso muestra para la op de comprimir; la pasa el llamador porque `OpsCtrl` no tiene
    /// acceso a la configuración/idioma.
    pub fn name_confirm(&mut self, compress_label: &str) -> bool {
        let Some(OpDialog::NameInput { purpose, dir, buf }) = self.pending_dialog.take() else {
            return false;
        };
        if !naygo_core::ops::names::is_valid_name(&buf) {
            // Reabrir el modal con el valor inválido (no debería pasar: el botón se inhabilita).
            self.pending_dialog = Some(OpDialog::NameInput { purpose, dir, buf });
            return false;
        }
        let (req, label) = match purpose {
            // `label` ya viene traducido desde el caller (`op.new_file`/`op.new_folder`).
            NamePurpose::NewFile {
                label,
                template: Some(kind),
            } => {
                let name = naygo_core::new_file::with_extension(buf, &kind.ext);
                let req = naygo_core::ops::create_file_with(dir, name, kind.content);
                (req, label)
            }
            NamePurpose::NewFile {
                label,
                template: None,
            } => (naygo_core::ops::create(dir, buf, false), label),
            NamePurpose::NewDir { label } => (naygo_core::ops::create(dir, buf, true), label),
            NamePurpose::Paste { ext, bytes } => {
                // El pegado escribe el archivo en un hilo worker (un disco lento/lleno o un
                // share de red no congelan la UI), igual que el camino sin confirmación. Si la
                // escritura falla, `pump_ops` deja el error para que la UI lo anuncie con un
                // toast (antes se tragaba en silencio). No pasa por el engine de ops.
                let path = dir.join(format!("{buf}.{ext}"));
                self.spawn_paste_write(path, bytes);
                return true;
            }
            NamePurpose::ConflictRename { op_id, .. } => {
                // BUG 1: resolver el conflicto pendiente de la op con el nombre elegido. NO se
                // crea una op nueva: se manda la decisión al motor que está esperando. apply_all
                // es SIEMPRE false (cada archivo necesita su propio nombre).
                self.resolve_conflict(op_id, ConflictAction::RenameTo(buf), false);
                // Reactivar el timer: el motor reanuda y `pump_ops` debe drenar su progreso.
                return true;
            }
            NamePurpose::Compress { sources } => {
                // Comprimir la selección en `dir/<buf>.zip`. La extensión `.zip` se asegura aquí
                // (el usuario puede haberla borrado del campo).
                //
                // El nombre se desambigua ANTES de armar la op: si `dir/<nombre>.zip` ya existe (p. ej. una
                // compresión anterior de la misma carpeta), se usa el primer "(N)" libre ("proyecto
                // (2).zip") y el `.zip` original del usuario queda INTACTO. Sin modal extra, mismo
                // criterio que KeepBoth al extraer. El worker usa creación exclusiva para rechazar
                // una carrera con otro proceso. El `dest_name` fluye al worker y al undo
                // (su `TrashCreated` apunta al `.zip` realmente creado, no al nombre pedido).
                let dest_name =
                    naygo_core::archive_ops::unique_zip_name(&dir, &ensure_zip_ext(&buf));
                let req = OpRequest {
                    kind: OpKind::Compress { dest_name },
                    sources,
                    dest_dir: Some(dir),
                    conflict: ConflictPolicy::Ask,
                    guards: Vec::new(),
                };
                self.start_op(req, compress_label.to_string(), true);
                return true;
            }
        };
        self.start_op(req, label, true);
        true
    }

    /// Cancela el modal activo (botón Cancelar o Esc).
    ///
    /// Caso especial (BUG 1): si se cancela el modal de NOMBRE abierto para renombrar un conflicto
    /// (`ConflictRename`), el motor sigue BLOQUEADO esperando la decisión del choque. Cerrar a secas
    /// dejaría la op colgada. En su lugar, se REABRE el modal de conflicto de esa op (con su prompt
    /// original) para que el usuario elija otra opción (Saltar/Sobrescribir/Cancelar todo). El
    /// prompt sigue guardado en `op.awaiting_conflict` (no se borró al abrir el modal de nombre).
    pub fn dialog_cancel(&mut self) {
        if let Some(OpDialog::NameInput {
            purpose: NamePurpose::ConflictRename { op_id, .. },
            ..
        }) = &self.pending_dialog
        {
            let op_id = *op_id;
            // Recuperar el prompt del conflicto que seguía pendiente y reabrir el modal de conflicto.
            if let Some(op) = self.active_ops.iter().find(|o| o.id == op_id) {
                if let Some(prompt) = op.awaiting_conflict.clone() {
                    self.pending_dialog = Some(OpDialog::Conflict { op_id, prompt });
                    return;
                }
            }
        }
        self.pending_dialog = None;
    }

    /// Confirma el borrado pendiente: lanza la op. Devuelve true si arrancó algo.
    pub fn delete_confirm(&mut self) -> bool {
        let Some(OpDialog::ConfirmDelete { sources, permanent }) = self.pending_dialog.take()
        else {
            return false;
        };
        let req = naygo_core::ops::delete(sources, !permanent);
        let label = if permanent {
            "Eliminar permanente"
        } else {
            "Enviar a papelera"
        };
        self.start_op(req, label.to_string(), true);
        true
    }
}

/// Una fila del popup "Archivos de la operación": nombre + ruta RELATIVA + tamaño + estado
/// (0=hecho 1=saltado 2=fallido) + detalle del error si falló. Espejo de `OpFileVm` de Slint.
#[derive(Clone, Debug, PartialEq)]
pub struct OpFileEntry {
    /// Solo el nombre del archivo (se conserva por compatibilidad/respaldo).
    pub name: String,
    /// Ruta RELATIVA a la carpeta destino de la op (PUNTO 3). P. ej. ".git/config" en vez de solo
    /// "config". Si no comparte prefijo con el destino, cae al nombre.
    pub rel_path: String,
    /// Tamaño del archivo ya formateado ("1,2 MB"); vacío si no se pudo leer o es carpeta.
    pub size: String,
    /// 0=hecho 1=saltado 2=fallido (la UI lo pinta con color).
    pub status: i32,
    /// Motivo del fallo (solo cuando status==2); vacío en los demás casos.
    pub detail: String,
    /// Programas que tienen abierto el archivo, si falló por eso y ya se sabe.
    pub users: Vec<naygo_core::ops::in_use::FileUser>,
}

/// Contexto de una operación terminada para el encabezado del popup (PUNTO 3): tipo (Copiar/Mover/
/// otra), carpetas de origen y destino, y estadísticas (totales + hechos/saltados/fallidos + tamaño
/// total). Todo ya como String listo para la UI. Lo arma `op_file_context`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpFileContext {
    /// 0=Copiar 1=Mover 2=otra (la UI compone la etiqueta con i18n).
    pub kind: i32,
    /// Carpeta de ORIGEN (la primera fuente del request), vacía si no se conoce.
    pub origin: String,
    /// Carpeta de DESTINO de la op, vacía si no se conoce.
    pub dest: String,
    pub total_files: i32,
    pub done: i32,
    pub skipped: i32,
    pub failed: i32,
    /// Tamaño total transferido ya formateado ("12,4 GB").
    pub total_size: String,
}

/// Resumen del detalle de archivos de una op terminada, para la fila de historial.
/// Devuelve `(inline, has_list, done_count)`:
///   - `inline`: nombres unidos por ", " cuando hay 1-2 archivos Done (caja chica que cabe en la
///     fila). Vacío cuando hay 3+ (se ofrece "Ver archivos") o cuando no hay nada Done.
///   - `has_list`: `true` con 3+ Done → la UI muestra el enlace "Ver archivos" que abre el popup.
///   - `done_count`: cuántos archivos Done (para el texto "Ver N archivos").
fn file_summary_of(summary: &OpSummary) -> (String, bool, i32) {
    let mut done = summary
        .items
        .iter()
        .filter(|i| matches!(i.outcome, naygo_core::ops::OpOutcome::Done));
    let Some(first) = done.next() else {
        return (String::new(), false, 0);
    };
    let second = done.next();
    if done.next().is_some() {
        // El enlace no muestra nombres: contarlos sin convertir ni reservar cada ruta.
        let count = 3usize.saturating_add(done.count());
        return (
            String::new(),
            true,
            i32::try_from(count).unwrap_or(i32::MAX),
        );
    }
    let name = |item: &OpItem| {
        item.dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| item.dest.display().to_string())
    };
    match second {
        Some(item) => (format!("{}, {}", name(first), name(item)), false, 2),
        None => (name(first), false, 1),
    }
}

/// Nombres de los archivos que el usuario saltó, para el historial: los dos primeros y «…» si hay
/// más. `None` si no saltó ninguno.
fn skipped_names(summary: &OpSummary) -> Option<String> {
    let mut skipped = summary.skipped_by_user().map(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    });
    let mut names = skipped.next()?;
    if let Some(second) = skipped.next() {
        names = format!("{names}, {second}");
    }
    if skipped.next().is_some() {
        names.push_str(", …");
    }
    Some(names)
}

/// Clasifica solo entradas conocidas por el plan, sin consultar archivos que pudieron cambiar.
/// Los productores sin plan conservan un recuento genérico en lugar de adivinar su tipo.
fn done_type_counts(
    items: &[OpItem],
    files: &HashMap<PathBuf, u64>,
    directories: &std::collections::HashSet<PathBuf>,
) -> (i32, i32, i32) {
    let mut counts = (0, 0, 0);
    for item in items
        .iter()
        .filter(|i| matches!(i.outcome, OpOutcome::Done))
    {
        match item.src.as_ref() {
            Some(src) if directories.contains(src) => counts.1 += 1,
            Some(src) if files.contains_key(src) => counts.0 += 1,
            _ => counts.2 += 1,
        }
    }
    counts
}

/// Ruta de `p` RELATIVA a `root` (PUNTO 3), con separadores `/` para la UI. Si `root` es `None` o
/// `p` no cuelga de `root` (otra unidad, ruta sin prefijo común), devuelve `None` (el llamador cae
/// al nombre). P. ej. `rel_to_root("D:/dst/.git/config", Some("D:/dst"))` → `".git/config"`.
fn rel_to_root(p: &Path, root: Option<&Path>) -> Option<String> {
    let root = root?;
    let rel = p.strip_prefix(root).ok()?;
    let s = rel.to_string_lossy().replace('\\', "/");
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Ruta de la CARPETA que contiene `p` (su `parent()`), como String para la UI. Se usa en el
/// modal de conflicto para mostrar de qué carpeta sale y a cuál va el archivo/carpeta. Si `p` no
/// tiene padre (p. ej. una raíz como `C:\`), se devuelve `p` tal cual; si está vacío, "".
fn folder_of(p: &Path) -> String {
    p.parent()
        .filter(|par| !par.as_os_str().is_empty())
        .unwrap_or(p)
        .display()
        .to_string()
}

/// Preview compacto y sin I/O del borrado: hasta ocho nombres de la selección superior. Una
/// carpeta representa explícitamente todo su subárbol; el escaneo detallado ocurre después en el
/// worker y alimenta el progreso, evitando congelar el popup sobre discos lentos.
fn delete_preview(paths: &[PathBuf]) -> String {
    const LIMIT: usize = 8;
    let mut lines: Vec<String> = paths
        .iter()
        .take(LIMIT)
        .map(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string());
            format!("• {name}")
        })
        .collect();
    if paths.len() > LIMIT {
        lines.push(format!("… y {} más", paths.len() - LIMIT));
    }
    lines.join("\n")
}

/// Asegura que `name` termine en `.zip` (sin duplicar si ya la trae, sin importar mayúsculas):
/// "foo" → "foo.zip"; "foo.zip" / "FOO.ZIP" se dejan tal cual. El nombre del zip que arma la op
/// de comprimir pasa por aquí (el usuario puede haber borrado la extensión del campo).
pub(crate) fn ensure_zip_ext(name: &str) -> String {
    if name.to_ascii_lowercase().ends_with(".zip") {
        name.to_string()
    } else {
        format!("{name}.zip")
    }
}

/// Arma los textos (nombre, tamaño, fecha) + la extensión de UN lado del conflicto de archivo,
/// listos para mostrar en la columna "Existente" o "Nuevo". El tamaño se formatea con
/// `SizeFormat::Auto` (carpeta → "—"); la fecha con el formato por defecto en la zona local (sin
/// fecha → "—"); la extensión va en mayúsculas ("TXT") o vacía si no tiene (la UI compone la
/// etiqueta de tipo con i18n: carpeta/extensión/archivo).
fn conflict_side(
    path: &Path,
    size: u64,
    modified: Option<u64>,
    is_dir: bool,
) -> (String, String, String, String) {
    use naygo_core::format::{format_size, format_time, DateFormat, SizeFormat};
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let size_str = if is_dir {
        "—".to_string()
    } else {
        format_size(size, SizeFormat::Auto)
    };
    // Fecha local: el epoch del prompt es UTC; se ajusta con el offset del huso (mismo criterio que
    // las columnas del panel). Sin fecha → "—".
    let date_str = match modified {
        Some(secs) => {
            let local = secs as i64 + crate::logging::tz_offset_secs();
            format_time(Some(local), DateFormat::default())
        }
        None => String::new(),
    };
    let date_str = if date_str.is_empty() {
        "—".to_string()
    } else {
        date_str
    };
    let ext = if is_dir {
        String::new()
    } else {
        match path.extension().and_then(|e| e.to_str()) {
            Some(e) if !e.is_empty() => e.to_uppercase(),
            _ => String::new(),
        }
    };
    (name, size_str, date_str, ext)
}

/// Datos planos del modal activo (espejo de `OpDialogVm` de Slint).
#[derive(Clone, Debug, Default)]
pub struct OpDialogVmData {
    pub kind: i32,
    pub del_count: i32,
    pub del_permanent: bool,
    pub del_preview: String,
    pub conflict_name: String,
    /// Tipo de la operación EN CONFLICTO (para que el modal anteponga la acción al encabezado):
    /// 0=copiar 1=mover 2=borrar 3=comprimir 4=extraer 5=otro. Aplica a kind==2 (archivo).
    pub op_kind: i32,
    /// Carpeta de ORIGEN de la operación en conflicto (de dónde sale el archivo/carpeta). Vacía si
    /// no se conoce. Aplica a kind==2 (archivo) y kind==6 (carpeta).
    pub conflict_from: String,
    /// Carpeta de DESTINO de la operación en conflicto (a dónde va). Vacía si no se conoce.
    pub conflict_to: String,
    pub name_title: String,
    /// Nombre original del archivo en conflicto cuando el modal de nombre se abre para "Renombrar"
    /// un choque (BUG 1). Vacío en los demás casos (nuevo archivo/carpeta/pegar). La UI lo usa para
    /// armar el título traducido "Nuevo nombre para «X»".
    pub name_conflict_for: String,
    /// `true` cuando el modal de nombre se abrió para comprimir en .zip. La UI usa el título
    /// traducido (`slint.zipname.title`) en vez de `name_title` (que solo es un respaldo).
    pub name_is_compress: bool,
    pub name_value: String,
    pub name_valid: bool,
    /// Ya hay algo con ese nombre en la carpeta (entonces `name_valid` es `false`).
    pub name_taken: bool,
    /// Bytes de `name_value` que parten seleccionados (el nombre sin su extensión).
    pub name_select_len: usize,
    pub paste_name: String,
    pub paste_is_image: bool,
    /// Conflicto de carpeta (P3): nombre de la carpeta que ya existe.
    pub folder_name: String,
    /// `true` si hay MÁS de una carpeta en conflicto (muestra el checkbox "aplicar a todas").
    pub folder_more: bool,
    /// Pregunta por los enlaces (kind==8).
    pub links: links::LinkDialogData,
    // --- Conflicto de archivo (kind==2): comparación LADO A LADO "Existente" | "Nuevo" ---
    // Cada lado trae nombre + tamaño + fecha + tipo YA FORMATEADOS como String (listos para la UI).
    /// Nombre del archivo EXISTENTE (el del destino).
    pub existing_name: String,
    /// Tamaño formateado del existente ("1,2 MB") o "—" si es carpeta/desconocido.
    pub existing_size: String,
    /// Fecha de modificación formateada del existente, o "—".
    pub existing_date: String,
    /// Extensión del existente en mayúsculas ("TXT"); vacía si no tiene. La UI compone la etiqueta
    /// de tipo con i18n: carpeta → "Carpeta", con extensión → la extensión, sin extensión → "Archivo".
    pub existing_ext: String,
    /// `true` si el existente es una carpeta (la UI muestra "Carpeta" como tipo).
    pub existing_is_dir: bool,
    /// Nombre del archivo NUEVO (entrante).
    pub incoming_name: String,
    pub incoming_size: String,
    pub incoming_date: String,
    pub incoming_ext: String,
    pub incoming_is_dir: bool,
    /// `true` si la op en conflicto cumple «Renombrar…», «Renombrar el existente» y «Saltar
    /// idénticos». La extracción de .zip no (ver `map_action_to_extract`): el diálogo las oculta.
    pub conflict_advanced: bool,
}

/// Mapea el tipo de operación al código que consume el panel (`OpRowVm.op-kind`).
/// 0=copiar 1=mover 2=borrar 3=comprimir 4=extraer 5=otro.
pub fn op_kind_code(kind: &OpKind) -> i32 {
    match kind {
        OpKind::Copy | OpKind::Duplicate => 0,
        OpKind::Move | OpKind::MoveAs { .. } => 1,
        OpKind::Delete { .. } | OpKind::TrashIfUnchanged { .. } => 2,
        OpKind::Compress { .. } => 3,
        OpKind::Extract => 4,
        // Rename/BatchRename/CreateDir/CreateFile y cualquier otra → "otro".
        _ => 5,
    }
}

/// Textos i18n ya resueltos del estado de cada fila del panel de operaciones (`op_rows`). El
/// controlador no conoce i18n: los arma quien tiene el idioma activo, una vez por refresco.
#[derive(Clone, Debug)]
pub struct OpStatusTexts {
    /// Contadores del escaneo («Calculando…»), con `{files}` y `{size}`.
    pub scanning: String,
    pub queued: String,
    /// Resumen de una op terminada, con `{done}`, `{skipped}` y `{failed}`.
    pub done: String,
    /// Agregado del resumen al retomar, con `{n}`.
    pub resume_skipped: String,
    pub paused: String,
    pub awaiting: String,
    pub running: String,
    /// «Verificando…»: fase de relectura de «Verificar después de copiar».
    pub verifying: String,
    /// «Saltados: …», con `{list}`: cuántos van (en curso) o cuáles fueron (historial).
    pub skipped_list: String,
    /// «En uso por …», para las ops que fallaron por eso.
    pub in_use: InUseTexts,
}

impl OpStatusTexts {
    pub fn from_i18n(i18n: &naygo_core::i18n::I18n) -> Self {
        let t = |key: &str| i18n.t(key).to_string();
        Self {
            scanning: t("ops.status.scanning"),
            queued: t("ops.status.queued"),
            done: t("ops.status.done"),
            resume_skipped: t("ops.status.resume_skipped"),
            paused: t("ops.status.paused"),
            awaiting: t("ops.status.awaiting"),
            running: t("ops.status.running"),
            skipped_list: t("ops.status.skipped_list"),
            verifying: t("ops.status.verifying"),
            in_use: InUseTexts::from_i18n(i18n),
        }
    }
}

/// Datos planos de una fila del panel de progreso (espejo de `OpRowVm` de Slint).
/// Los campos de tamaño/velocidad/tiempo vienen ya formateados como String (listos para la UI).
#[derive(Clone, Debug, Default)]
pub struct OpRowData {
    pub has_errors: bool,
    pub index: i32,
    pub label: String,
    pub percent: f32,
    pub status: String,
    /// Copia de `status` cuando la op en curso está detenida (pausa, decisión pendiente) o verifica;
    /// vacío si avanza normalmente.
    pub state_note: String,
    pub running: bool,
    pub paused: bool,
    pub bytes_done: String,
    /// Vacío si la op no tiene bytes que medir (borrar, archivos vacíos).
    pub bytes_total: String,
    pub files_done: i32,
    pub files_total: i32,
    pub current_file: String,
    pub speed: String,
    pub speed_peak: String,
    pub eta: String,
    pub elapsed: String,
    /// 0=en curso 1=en cola 2=historial.
    pub kind: i32,
    /// Tipo de operación para el ícono/verbo del panel: 0=copiar 1=mover 2=borrar 3=comprimir 4=extraer 5=otro.
    pub op_kind: i32,
    /// Fecha de FIN formateada (hora local) para las filas de HISTORIAL (`kind==2`); vacío en las
    /// filas en curso/cola/planificación. Se muestra inline en la primera línea del registro.
    pub when: String,
    /// Nombres inline de los archivos procesados cuando son POCOS (1-2 Done): "a.txt, b.txt".
    /// Vacío si la op procesó 3+ (entonces se ofrece "Ver archivos") o nada Done (o no es historial).
    pub files_summary: String,
    /// `true` si hay que ofrecer el enlace "Ver archivos" (op terminada con 3+ archivos Done).
    /// Cuando es `true`, la lista completa se pide con `op_file_list(index)`.
    pub has_file_list: bool,
    /// Total de entradas concretadas (Done), incluidas carpetas y tipos desconocidos.
    pub files_done_count: i32,
    pub known_files: i32,
    pub known_directories: i32,
    pub unknown_entries: i32,
    /// Carpeta del archivo en curso, relativa a la raíz de la op ("fotos\2024"); vacía en la raíz
    /// o fuera de la fila en curso.
    pub current_folder: String,
    /// N de «Archivo N de M» (ver `file_position_n`); 0 si la op no conoce su total.
    pub file_position_n: i32,
    /// Número del archivo en curso para `skip_op`; 0 si ese archivo no se puede saltar.
    pub skip_id: i32,
    /// Mostrar el botón «Saltar» (apagado mientras `skip_id` sea 0, para que no se corran los otros).
    pub offers_skip: bool,
    /// «Saltados: 2» en la fila en curso; «Saltados: a.txt, b.txt» en el historial. Vacío si el
    /// usuario no saltó nada.
    pub skipped_note: String,
    /// «En uso por Microsoft Word», si la op falló por eso y ya se sabe; vacío si no.
    pub in_use_note: String,
}

/// N de «Archivo N de M»: el archivo que se procesa ahora, o sea los terminados (con cualquier
/// resultado) más uno, sin pasar del total. Al terminar la op es M. 0 si no hay total.
pub fn file_position_n(finished: usize, files_total: i32, ended: bool) -> i32 {
    if files_total <= 0 {
        return 0;
    }
    if ended {
        return files_total;
    }
    i32::try_from(finished)
        .unwrap_or(i32::MAX)
        .saturating_add(1)
        .clamp(1, files_total)
}

/// Convierte el resultado del worker de zip (`ArchiveOpItem` por entrada) en un `OpSummary` para
/// que el panel de operaciones lo muestre con el MISMO formato que copiar/mover ("N hechos / M con
/// error"). Cada `ArchiveOpItem { path, outcome }` se mapea a un `OpItem { dest: path, outcome,
/// src: None }`: `src` es `None` porque las rutas del zip son CREADAS (no movidas de un origen). Los
/// totales de bytes/tiempo se dejan en 0: el progreso por bytes ya se mostró en vivo; el summary
/// solo necesita el desglose por archivo.
fn zip_summary(items: Vec<naygo_core::archive_ops::ArchiveOpItem>) -> OpSummary {
    use naygo_core::archive_ops::ArchiveOutcome;
    OpSummary {
        items: items
            .into_iter()
            .map(|it| {
                OpItem::new(
                    it.path,
                    match it.outcome {
                        ArchiveOutcome::Done => OpOutcome::Done,
                        ArchiveOutcome::Skipped => OpOutcome::Skipped,
                        ArchiveOutcome::Failed(s) => OpOutcome::Failed(s),
                    },
                    None,
                )
            })
            .collect(),
        bytes_done: 0,
        elapsed_secs: 0.0,
        stepwise_dirs: Vec::new(),
        created_dirs: Vec::new(),
    }
}

/// Construye el inverso (deshacer) de una EXTRACCIÓN desde los `ArchiveOpItem` crudos del worker.
/// CRÍTICO para no perder datos: trashea SOLO las rutas que la op CREÓ de cero (`created == true`)
/// — dirs/archivos nuevos y el destino "(2)" de KeepBoth — y NUNCA las preexistentes del usuario
/// (un dir poblado que ya estaba, o un archivo sobrescrito por Overwrite, tienen `created == false`).
/// Se trabaja sobre los items crudos (no sobre el `OpSummary`) porque el flag `created` solo vive en
/// `ArchiveOpItem`; el `OpSummary` ya lo perdió. El undo de COMPRIMIR no usa esto: es una sola acción
/// con el .zip, armada aparte en `spawn_zip_op`.
///
/// Cada ítem se describe como uno de copia y el inverso lo arma `undo::build_created_undo`, igual
/// que el de una copia: archivos nuevos a la Papelera con la huella tomada al publicarlos,
/// carpetas nuevas quitadas sólo si quedan vacías (o la carpeta entera como unidad si sigue
/// intacta) y lo sobrescrito se deja. Un archivo nuevo sin huella legible bloquea el deshacer.
fn zip_undo_actions_from_items(
    items: &[naygo_core::archive_ops::ArchiveOpItem],
) -> Vec<UndoAction> {
    use naygo_core::archive_ops::ArchiveOutcome;
    use naygo_core::ops::DestState;
    let as_copy: Vec<OpItem> = items
        .iter()
        .filter(|it| matches!(it.outcome, ArchiveOutcome::Done))
        .map(|it| OpItem {
            dest_state: match (it.created, it.is_dir) {
                (true, _) => DestState::Created,
                (false, true) => DestState::Reused,
                (false, false) => DestState::Replaced,
            },
            is_dir: it.is_dir,
            dest_fingerprint: it.fingerprint,
            fingerprint_unreadable: it.created && !it.is_dir && it.fingerprint.is_none(),
            ..OpItem::new(it.path.clone(), OpOutcome::Done, None)
        })
        .collect();
    // Sólo lo sobrescrito o lo que ya existía: queda en el historial bloqueado con el motivo,
    // igual que una copia (Ctrl+Z se detiene ahí en vez de deshacer una op anterior).
    naygo_core::ops::undo::build_created_undo(&as_copy)
}

/// Mapea la acción que eligió el usuario en el diálogo de conflicto a la variante de
/// `ExtractConflict` que entiende `extract_zip`. La extracción solo cumple tres acciones:
/// - `Overwrite` → reemplaza el archivo del destino.
/// - `Skip` → no extrae ese archivo (deja el del disco).
/// - `Rename` («Mantener ambos») → `KeepBoth`: el ENTRANTE se extrae con sufijo "(2)" (lo hace
///   `extract_zip` con `unique_path`) y el existente queda intacto.
///
/// `RenameTo` (nombre elegido), `RenameExisting` (apartar el del disco) y `SkipIdentical` no
/// tienen equivalente: el diálogo NO las ofrece en una extracción (`conflict_advanced = false`).
/// Si igual llegaran, se degradan a lo más seguro que deja ambos archivos o no toca nada:
/// `RenameTo`/`RenameExisting` → `KeepBoth`, `SkipIdentical` → `Skip`.
fn map_action_to_extract(a: ConflictAction) -> naygo_core::archive_ops::ExtractConflict {
    use naygo_core::archive_ops::ExtractConflict;
    match a {
        ConflictAction::Overwrite => ExtractConflict::Overwrite,
        ConflictAction::Skip | ConflictAction::SkipIdentical => ExtractConflict::Skip,
        ConflictAction::Rename | ConflictAction::RenameTo(_) | ConflictAction::RenameExisting => {
            ExtractConflict::KeepBoth
        }
    }
}

/// Segundos desde la época Unix (para el timestamp del UndoEntry).
fn now_epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Pruebas: una op «en curso» sin motor (canal sin emisor vivo), con todos sus campos en reposo.
#[cfg(test)]
pub(crate) fn test_active_op(id: u64) -> ActiveOp {
    let (conflict_tx, _crx) = std::sync::mpsc::channel::<ConflictDecision>();
    let (_dummy_tx, rx) = std::sync::mpsc::channel::<OpMsg>();
    ActiveOp {
        id,
        rx: Some(rx),
        conflict_tx,
        token: CancellationToken::new(),
        label: format!("op {id}"),
        progress: None,
        summary: None,
        started: true,
        pending: None,
        journal_id: None,
        request: None,
        awaiting_conflict: None,
        awaiting_folders: None,
        resume_skipped: 0,
        started_at: None,
        last_sample: None,
        peak_speed: 0,
        plan_rx: None,
        plan_kind: OpKind::Copy,
        plan_record_undo: false,
        scan_files: 0,
        scan_bytes: 0,
        pending_req: None,
        zip_undo_rx: None,
        trash_receipts_rx: None,
        finished_epoch_secs: None,
        size_map: HashMap::new(),
        directory_sources: Default::default(),
        type_count_cursor: 0,
        type_counts: (0, 0, 0),
        staging_guards: Vec::new(),
        current_file: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naygo_core::ops::JournalWriter;

    fn drain(c: &mut OpsCtrl) {
        for _ in 0..4000 {
            let done = c.pump_ops();
            if done && !c.active_ops.is_empty() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// M-7: el aviso «copiado» sale solo cuando el worker confirma la escritura; si el SO la
    /// rechaza, sale el error (toast de error del tick) y el aviso nunca.
    #[test]
    fn aviso_de_copiado_solo_si_la_escritura_tuvo_exito() {
        let notice = ClipboardNotice {
            toast: "Copiado".to_string(),
            status: true,
        };
        let wait = |c: &mut OpsCtrl| {
            for _ in 0..2000 {
                c.pump_clipboard_writes();
                if c.pending_clipboard_writes.is_empty() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            panic!("el worker de prueba no respondió");
        };

        let mut ok = OpsCtrl::new(std::env::temp_dir());
        ok.clipboard_io = Some(ClipboardIo::fake_text_writer(Ok(())));
        assert!(ok.write_clipboard_text_with_notice("C:/x", notice.clone()));
        assert_eq!(
            ok.take_clipboard_notice(),
            None,
            "no antes de la confirmación"
        );
        wait(&mut ok);
        assert_eq!(ok.take_clipboard_notice(), Some(notice.clone()));
        assert_eq!(ok.take_clipboard_error(), None);
        // Una escritura sin aviso (menú contextual, CSV) no publica nada.
        assert!(ok.write_clipboard_text("sin aviso"));
        wait(&mut ok);
        assert_eq!(ok.take_clipboard_notice(), None);

        let mut fail = OpsCtrl::new(std::env::temp_dir());
        fail.clipboard_io = Some(ClipboardIo::fake_text_writer(Err("ocupado".to_string())));
        assert!(fail.write_clipboard_text_with_notice("C:/x", notice));
        wait(&mut fail);
        assert_eq!(fail.take_clipboard_notice(), None, "sin «copiado» falso");
        assert_eq!(fail.take_clipboard_error().as_deref(), Some("ocupado"));
    }

    #[test]
    fn cut_set_marca_y_limpia() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        c.cut_set.insert(PathBuf::from("C:/x/a.txt"));
        assert!(c.is_cut(Path::new("C:/x/a.txt")));
        c.clear_cut();
        assert!(!c.is_cut(Path::new("C:/x/a.txt")));
    }

    #[test]
    fn preview_de_borrado_muestra_nombres_y_trunca_lotes_grandes() {
        let paths: Vec<PathBuf> = (0..11)
            .map(|i| PathBuf::from(format!("C:/datos/archivo-{i}.bin")))
            .collect();
        let preview = delete_preview(&paths);
        assert!(preview.contains("archivo-0.bin"));
        assert!(preview.contains("archivo-7.bin"));
        assert!(!preview.contains("archivo-8.bin"));
        assert!(preview.contains("3 más"));
    }

    #[test]
    #[cfg(windows)]
    fn papelera_sin_undo_conserva_las_rutas_y_borra_el_archivo() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("naygo-trash-no-undo.txt");
        std::fs::write(&file, b"descartar").unwrap();
        let mut c = OpsCtrl::new(dir.path().to_path_buf());
        c.start_op(
            naygo_core::ops::delete(vec![file.clone()], true),
            "Enviar a papelera".into(),
            false,
        );
        drain(&mut c);
        let was_recycled = !file.exists();
        if was_recycled {
            // La prueba usa la Papelera real. Restaurar sólo su fixture al directorio temporal
            // único permite que TempDir la limpie y evita acumular entradas con cada ejecución.
            naygo_platform::trash::restore_from_trash(&[naygo_platform::trash::TrashReceipt {
                original: file.clone(),
                trashed_path: None,
            }])
            .unwrap();
        }
        assert!(was_recycled, "IFileOperation recibió la ruta original");
        assert_eq!(std::fs::read(&file).unwrap(), b"descartar");
        let summary = c
            .active_ops
            .last()
            .and_then(|op| op.summary.as_ref())
            .unwrap();
        assert_eq!(summary.count_done(), 1, "el historial informa un elemento");
    }

    #[test]
    fn error_de_planificacion_queda_pendiente_para_la_ui() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        let req = naygo_core::ops::rename(PathBuf::from("C:/origen.txt"), "nombre?.txt".into());
        c.start_op(req, "Renombrar".into(), true);
        assert!(c.active_ops.is_empty(), "la operación inválida no arranca");
        assert!(matches!(
            c.take_plan_error(),
            Some(PlanError::InvalidName(_))
        ));
        assert!(
            c.take_plan_error().is_none(),
            "el aviso se consume una sola vez"
        );
    }

    #[test]
    fn renombrar_en_lote_planifica_en_el_worker_y_nunca_reemplaza() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        for name in ["foto1", "foto2"] {
            std::fs::write(at(name), name).unwrap();
        }
        let request = |to: [&str; 2]| {
            naygo_core::ops::batch_rename(
                vec![at("foto1"), at("foto2")],
                to.iter().map(|n| n.to_string()).collect(),
            )
        };
        let mut c = OpsCtrl::new(cfg.path().to_path_buf());

        c.start_op(request(["foto2", "foto3"]), "Lote".into(), true);
        assert!(
            c.active_ops[0].is_planning(),
            "el plan no se calcula en el hilo que lanza"
        );
        for _ in 0..4000 {
            c.pump_ops();
            if c.active_ops[0].summary.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(c.active_ops[0].summary.as_ref().unwrap().count_done(), 2);
        assert_eq!(std::fs::read(at("foto2")).unwrap(), b"foto1");
        assert_eq!(std::fs::read(at("foto3")).unwrap(), b"foto2");

        // Un nombre ocupado por un archivo ajeno al lote: se avisa y no se toca nada.
        std::fs::write(at("foto1"), b"nuevo").unwrap();
        std::fs::write(at("ajeno"), b"ajeno").unwrap();
        c.start_op(request(["ajeno", "libre"]), "Lote".into(), true);
        let mut error = None;
        for _ in 0..4000 {
            c.pump_ops();
            error = c.take_plan_error();
            if error.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(matches!(error, Some(PlanError::InvalidName(name)) if name == "ajeno"));
        assert_eq!(std::fs::read(at("ajeno")).unwrap(), b"ajeno");
        assert_eq!(std::fs::read(at("foto2")).unwrap(), b"foto1");
        assert!(!at("libre").exists());
    }

    #[test]
    fn map_action_to_extract_colapsa_las_acciones() {
        use naygo_core::archive_ops::ExtractConflict;
        assert_eq!(
            super::map_action_to_extract(ConflictAction::Overwrite),
            ExtractConflict::Overwrite
        );
        assert_eq!(
            super::map_action_to_extract(ConflictAction::Skip),
            ExtractConflict::Skip
        );
        assert_eq!(
            super::map_action_to_extract(ConflictAction::SkipIdentical),
            ExtractConflict::Skip
        );
        // Las tres variantes de renombrar colapsan en KeepBoth (el entrante sale con sufijo "(2)").
        assert_eq!(
            super::map_action_to_extract(ConflictAction::Rename),
            ExtractConflict::KeepBoth
        );
        assert_eq!(
            super::map_action_to_extract(ConflictAction::RenameTo("x".into())),
            ExtractConflict::KeepBoth
        );
        assert_eq!(
            super::map_action_to_extract(ConflictAction::RenameExisting),
            ExtractConflict::KeepBoth
        );
    }

    #[test]
    fn ensure_zip_ext_agrega_y_no_duplica() {
        assert_eq!(super::ensure_zip_ext("foo"), "foo.zip");
        assert_eq!(super::ensure_zip_ext("foo.zip"), "foo.zip");
        assert_eq!(super::ensure_zip_ext("FOO.ZIP"), "FOO.ZIP");
    }

    #[test]
    fn start_op_copia_y_pump_la_completa() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.txt");
        std::fs::write(&src, b"hola").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        let req = naygo_core::ops::transfer(false, vec![src], dst.clone());
        c.start_op(req, "Copiar".to_string(), true);
        drain(&mut c);
        assert!(dst.join("a.txt").exists());
    }

    #[test]
    fn copia_arranca_en_fase_calculando_y_luego_copia() {
        // Una copia entra primero en fase "Calculando…" (escaneo del plan en segundo plano): la
        // op existe con plan_rx vivo y SIN canal del motor. Tras pump_ops (que recoge el plan y
        // arranca el motor) la copia se completa. Esto prueba que el escaneo NO corre inline.
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("carpeta");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a.txt"), b"hola").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(
            naygo_core::ops::transfer(false, vec![src], dst.clone()),
            "Copiar".into(),
            true,
        );
        // Justo tras start_op: la op está en fase Planning (plan_rx vivo, rx aún None).
        assert_eq!(c.active_ops.len(), 1);
        assert!(
            c.active_ops[0].is_planning(),
            "la copia arranca en fase Calculando…"
        );
        assert!(
            c.active_ops[0].rx.is_none(),
            "aún no hay canal del motor (el plan no terminó)"
        );
        // pump_ops mientras planifica NO debe reportar reposo (mantiene el timer vivo).
        // Drenar hasta completar: el plan termina, arranca el motor y la copia finaliza.
        drain(&mut c);
        assert!(dst.join("carpeta/a.txt").exists(), "la copia se completó");
    }

    #[test]
    fn cancelar_durante_calculando_aborta_sin_copiar() {
        // Cancelar la op (botón Cancelar del panel) mientras está en fase Planning aborta el
        // escaneo: la op se cierra a historial y no se copia nada.
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("carpeta");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a.txt"), b"hola").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(
            naygo_core::ops::transfer(false, vec![src], dst.clone()),
            "Copiar".into(),
            true,
        );
        let id = c.active_ops[0].id;
        assert!(c.active_ops[0].is_planning());
        // Cancelar por id (lo que hace el botón del panel) mientras escanea.
        c.cancel_op(id as i32);
        // Drenar: el worker ve el token cancelado, emite Cancelled; pump la cierra a historial.
        drain(&mut c);
        assert!(
            !dst.join("carpeta").exists(),
            "no se copió nada al cancelar el escaneo"
        );
        // La op queda como historial (con resumen), sin canal vivo.
        assert!(c
            .active_ops
            .iter()
            .all(|o| o.rx.is_none() && !o.is_planning()));
    }

    #[test]
    fn cancel_all_ops_cancela_todas_las_activas() {
        // Dos copias grandes en paralelo → cancel_all_ops cancela AMBAS de un golpe; ninguna deja
        // su carpeta destino completa (se aborta a mitad). PUNTO 2.
        let tmp = tempfile::tempdir().unwrap();
        // Dos orígenes con SUFICIENTES archivos para que ninguna copia pueda completarse antes
        // de la cancelación. Con 50 archivos chicos este test era FLAKY en CI: una copia
        // alcanzaba a terminar durante la espera fija y cancel_all reportaba 1 en vez de 2.
        let mk_src = |name: &str| {
            let dir = tmp.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            for i in 0..400 {
                std::fs::write(dir.join(format!("f{i}.bin")), vec![0u8; 16 * 1024]).unwrap();
            }
            dir
        };
        let src1 = mk_src("a");
        let src2 = mk_src("b");
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        // Paralelo (default): ambas corren a la vez.
        assert_eq!(c.ops_mode, OpsMode::Parallel);
        c.start_op(
            naygo_core::ops::transfer(false, vec![src1], dst.clone()),
            "Copiar A".into(),
            true,
        );
        c.start_op(
            naygo_core::ops::transfer(false, vec![src2], dst.clone()),
            "Copiar B".into(),
            true,
        );
        assert_eq!(c.active_ops.len(), 2, "dos ops activas");
        // Esperar por CONDICIÓN (no tiempo fijo) a que ambas salgan de Planning y empiecen a
        // copiar, y cancelar INMEDIATAMENTE después: minimiza la ventana en la que una copia
        // podría completarse antes del cancel (la causa de la flakiness original en CI).
        for _ in 0..5000 {
            c.pump_ops();
            if c.active_ops.len() == 2 && c.active_ops.iter().all(|o| !o.is_planning()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(
            c.active_ops.len(),
            2,
            "ambas ops siguen activas al salir de Planning"
        );
        // Cancelar TODO: debe reportar 2 (ambas activas).
        let cancelled = c.cancel_all_ops();
        assert_eq!(cancelled, 2, "se cancelaron las dos ops");
        // Drenar hasta reposo: ambos workers ven el token cancelado y cierran.
        for _ in 0..4000 {
            if c.pump_ops() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        // Ambas terminaron (sin canal vivo) y ya no hay ops activas.
        assert!(
            c.active_ops
                .iter()
                .all(|o| o.rx.is_none() && o.plan_rx.is_none()),
            "ninguna op quedó con canal vivo tras cancelar todo"
        );
    }

    #[test]
    fn op_en_cola_cancelada_nunca_se_ejecuta() {
        // Modo cola: mientras corre una copia, se encolan una carpeta nueva (plan ya
        // resuelto, `pending`) y una copia (request crudo, `pending_req`). Ambas se cancelan
        // antes de su turno (aún no hubo `pump_ops`): ninguna debe llegar a ejecutarse. Pocos archivos:
        // cada uno se fuerza a disco, y con 300 un equipo cargado agotaba la espera.
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir(&src).unwrap();
        for i in 0..20 {
            std::fs::write(src.join(format!("f{i}.bin")), vec![0u8; 16 * 1024]).unwrap();
        }
        let first_dst = tmp.path().join("primera");
        let queued_dst = tmp.path().join("encolada");
        std::fs::create_dir(&first_dst).unwrap();
        std::fs::create_dir(&queued_dst).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.ops_mode = OpsMode::Queue;
        c.start_op(
            naygo_core::ops::transfer(false, vec![src.clone()], first_dst.clone()),
            "Primera".into(),
            false,
        );
        c.start_op(
            naygo_core::ops::create(tmp.path().to_path_buf(), "nueva".into(), true),
            "Nueva carpeta".into(),
            false,
        );
        c.start_op(
            naygo_core::ops::transfer(false, vec![src.clone()], queued_dst.clone()),
            "Encolada".into(),
            false,
        );
        let queued: Vec<u64> = c
            .active_ops
            .iter()
            .filter(|o| !o.started)
            .map(|o| o.id)
            .collect();
        assert_eq!(queued.len(), 2, "las dos últimas esperan turno");
        for id in &queued {
            c.cancel_op(*id as i32);
        }
        for _ in 0..20000 {
            let idle = c.pump_ops();
            if idle && c.active_ops.iter().all(|o| o.summary.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(c.active_ops.iter().all(|o| o.summary.is_some()));
        assert!(
            !tmp.path().join("nueva").exists(),
            "la carpeta encolada y cancelada no se creó"
        );
        assert!(
            std::fs::read_dir(&queued_dst).unwrap().next().is_none(),
            "la copia encolada y cancelada no copió nada"
        );
        assert!(
            first_dst.join("src").join("f19.bin").exists(),
            "la primera sí terminó"
        );
        for id in &queued {
            let op = c.active_ops.iter().find(|o| o.id == *id).unwrap();
            assert!(op.rx.is_none() && op.plan_rx.is_none());
            assert_eq!(op.summary.as_ref().unwrap().count_done(), 0);
        }
    }

    #[test]
    fn op_promovida_desde_la_cola_conserva_su_token() {
        // Una cancelación pedida después de que la op salió de la cola también debe llegar al
        // motor: la op promovida usa el token del placeholder.
        let tmp = tempfile::tempdir().unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.ops_mode = OpsMode::Queue;
        let plan = naygo_core::ops::plan(&naygo_core::ops::create(
            tmp.path().to_path_buf(),
            "x".into(),
            true,
        ))
        .unwrap();
        let id = c.push_queued(
            plan,
            OpKind::CreateDir { name: "x".into() },
            ConflictPolicy::Overwrite,
            "X".into(),
            None,
            Vec::new(),
        );
        let placeholder = c.active_ops[0].token.clone();
        c.pump_ops();
        let op = c.active_ops.iter().find(|o| o.id == id).unwrap();
        assert!(op.started, "se promovió");
        op.token.cancel();
        assert!(
            placeholder.is_cancelled(),
            "es el mismo token del placeholder"
        );
    }

    #[test]
    fn cancel_all_ops_sin_ops_no_cancela_nada() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        assert_eq!(c.cancel_all_ops(), 0, "sin ops, cancela 0");
    }

    #[test]
    fn paste_confirm_escribe_con_el_nombre_elegido() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        // Modal de confirmación de pegado: nombre propuesto "pegado", ext "txt", bytes.
        c.pending_dialog = Some(OpDialog::NameInput {
            purpose: NamePurpose::Paste {
                ext: "txt".into(),
                bytes: b"hola pegado".to_vec(),
            },
            dir: tmp.path().to_path_buf(),
            buf: "pegado".into(),
        });
        // El usuario edita el nombre y confirma.
        c.name_changed("mi_nota".into());
        assert!(c.name_confirm("Comprimir"), "el confirm escribe el archivo");
        // La escritura es ASYNC (worker): drenar hasta que termine antes de verificar.
        let dest = tmp.path().join("mi_nota.txt");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while c.paste_write_rx.is_some() {
            c.pump_ops();
            assert!(std::time::Instant::now() < deadline, "timeout");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(
            dest.exists(),
            "se creó con el nombre elegido + la extensión"
        );
        assert_eq!(std::fs::read(&dest).unwrap(), b"hola pegado");
        assert!(c.pending_dialog.is_none(), "el modal se cerró");
    }

    #[test]
    fn nav052_simultaneous_pastes_keep_both_contents_and_completion_events() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("paste 2026-09-10 12.34.56.txt");
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.spawn_paste_write(path.clone(), b"one".to_vec());
        c.spawn_paste_write(path, b"two".to_vec());
        for _ in 0..2000 {
            if c.pump_ops() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(c.take_paste_error().is_none());
        let changes = c.take_completed_changes();
        assert_eq!(changes.len(), 2);
        let mut contents: Vec<_> = changes
            .into_iter()
            .map(|(req, ok, _)| {
                assert!(ok);
                let OpKind::CreateFile { name, .. } = req.kind else {
                    panic!("expected file")
                };
                std::fs::read(req.dest_dir.unwrap().join(name)).unwrap()
            })
            .collect();
        contents.sort();
        assert_eq!(contents, vec![b"one".to_vec(), b"two".to_vec()]);
        assert!(c.take_completed_changes().is_empty());
    }

    #[test]
    fn copia_registra_undo() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.txt");
        std::fs::write(&src, b"hola").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(
            naygo_core::ops::transfer(false, vec![src], dst.clone()),
            "Copiar".into(),
            true,
        );
        drain(&mut c);
        assert_eq!(c.undo_history.len(), 1, "la copia registra un undo");
        assert!(!c.undo_history[0].label.is_empty());
    }

    // --- Regresión: undo de zip SEGURO (no perder datos) ---

    use naygo_core::archive_ops::{ArchiveOpItem, ArchiveOutcome};

    fn zip_fp() -> naygo_core::ops::DestFingerprint {
        naygo_core::ops::DestFingerprint {
            kind: Default::default(),
            size: 1,
            modified_secs: 1_700_000_000,
            modified_nanos: 0,
            created: None,
            dev: None,
            ino: None,
        }
    }

    /// Ítem de extracción: sin extensión es carpeta; un archivo nuevo publicado trae huella.
    fn zip_item(path: &str, outcome: ArchiveOutcome, created: bool) -> ArchiveOpItem {
        let is_dir = !path.rsplit('/').next().unwrap_or_default().contains('.');
        let fingerprint =
            (created && !is_dir && matches!(outcome, ArchiveOutcome::Done)).then(zip_fp);
        ArchiveOpItem {
            path: PathBuf::from(path),
            outcome,
            created,
            is_dir,
            fingerprint,
        }
    }

    #[test]
    fn zip_undo_actions_from_items_solo_trashea_created_done() {
        // Solo los items created==true Y Done generan un TrashCreated. Un dir preexistente
        // (created=false), un overwrite de preexistente (created=false), un saltado y un fallido NO
        // deben aparecer: trashearlos borraría datos del usuario.
        let items = vec![
            zip_item("D:/d/nuevo.txt", ArchiveOutcome::Done, true), // nuevo → sí
            zip_item("D:/d/sub", ArchiveOutcome::Done, false),      // dir preexistente → no
            zip_item("D:/d/pisado.txt", ArchiveOutcome::Done, false), // overwrite → no
            zip_item("D:/d/saltado.txt", ArchiveOutcome::Skipped, false), // skip → no
            zip_item("D:/d/fallo.txt", ArchiveOutcome::Failed("x".into()), false), // fail → no
            zip_item("D:/d/keepboth (2).txt", ArchiveOutcome::Done, true), // "(2)" nuevo → sí
        ];
        let acts = zip_undo_actions_from_items(&items);
        let trashed: Vec<_> = acts
            .iter()
            .filter(|a| matches!(a, UndoAction::TrashCreated { .. }))
            .cloned()
            .collect();
        assert_eq!(
            trashed,
            vec![
                UndoAction::TrashCreated {
                    path: PathBuf::from("D:/d/nuevo.txt"),
                    expected: Some(zip_fp()),
                },
                UndoAction::TrashCreated {
                    path: PathBuf::from("D:/d/keepboth (2).txt"),
                    expected: Some(zip_fp()),
                },
            ],
            "solo las rutas nuevas creadas por la op se trashean, con su huella"
        );
        // Lo sobrescrito sólo se informa; nada más pide acción.
        assert!(acts.contains(&UndoAction::KeptReplaced {
            path: PathBuf::from("D:/d/pisado.txt")
        }));
        assert_eq!(acts.len(), 3, "{acts:?}");
    }

    #[test]
    fn zip_undo_extraccion_en_carpeta_nueva_va_como_unidad_y_sin_huella_bloquea() {
        let items = vec![
            zip_item("D:/d/nueva", ArchiveOutcome::Done, true),
            zip_item("D:/d/nueva/x.txt", ArchiveOutcome::Done, true),
            zip_item("D:/d/nueva/sub", ArchiveOutcome::Done, true),
        ];
        assert_eq!(
            zip_undo_actions_from_items(&items),
            vec![UndoAction::TrashCreatedTree {
                root: PathBuf::from("D:/d/nueva"),
                files: vec![(PathBuf::from("D:/d/nueva/x.txt"), zip_fp())],
                dirs: vec![PathBuf::from("D:/d/nueva"), PathBuf::from("D:/d/nueva/sub")],
            }]
        );
        // Un archivo nuevo cuya huella no se pudo leer: no se actúa sin poder verificar.
        let mut blind = zip_item("D:/d/y.txt", ArchiveOutcome::Done, true);
        blind.fingerprint = None;
        let acts = zip_undo_actions_from_items(&[blind]);
        assert!(matches!(
            undo::validate(&acts),
            Err(undo::UndoBlock::Unverifiable { .. })
        ));
    }

    #[test]
    fn zip_undo_actions_from_items_vacio_si_nada_created() {
        // Una extracción que solo tocó preexistentes (dir poblado + overwrite) NO debe deshacer nada.
        let items = vec![
            zip_item("D:/d/sub", ArchiveOutcome::Done, false),
            zip_item("D:/d/pisado.txt", ArchiveOutcome::Done, false),
        ];
        // Queda registrada pero bloqueada con el motivo, y no pide nada.
        let acts = zip_undo_actions_from_items(&items);
        assert!(matches!(
            undo::validate(&acts),
            Err(undo::UndoBlock::NothingToUndo { overwritten: 1, .. })
        ));
        assert!(undo::to_requests(&acts).is_empty());
    }

    #[test]
    fn papelera_del_deshacer_omite_lo_que_cambio_sin_llamar_al_shell() {
        // La huella esperada no coincide: el worker de Papelera lo omite con el motivo y, como no
        // queda nada que mandar, no llama al Shell (nada sale del TempDir).
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("nuevo.txt");
        std::fs::write(&file, b"contenido del usuario").unwrap();
        let req = OpRequest {
            kind: OpKind::TrashIfUnchanged {
                targets: vec![naygo_core::ops::undo::TrashTarget::File {
                    path: file.clone(),
                    expected: Some(zip_fp()),
                }],
            },
            sources: vec![file.clone()],
            dest_dir: None,
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        };
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(req, "Deshacer".into(), false);
        drain(&mut c);
        assert!(file.exists(), "no se tocó");
        let summary = c.active_ops[0].summary.as_ref().expect("terminó");
        assert_eq!(summary.items.len(), 1, "{summary:?}");
        assert_eq!(summary.items[0].outcome, OpOutcome::Skipped);
        assert!(matches!(
            naygo_core::ops::parse_failure(summary.items[0].skip_reason.as_deref().unwrap()),
            Some(naygo_core::ops::OpFailure::ChangedSinceOperation { .. })
        ));
        assert!(c.undo_history.is_empty());
    }

    #[test]
    fn comprimir_undo_apunta_solo_al_zip_no_a_los_origenes() {
        // BUG 1 end-to-end: comprimir dos archivos del usuario. El undo registrado debe ser UNA sola
        // acción: trashear el .zip CREADO. JAMÁS los orígenes (que deben quedar intactos).
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a.txt");
        let b = tmp.path().join("b.txt");
        std::fs::write(&a, b"aaa").unwrap();
        std::fs::write(&b, b"bbb").unwrap();
        let dest_dir = tmp.path().to_path_buf();
        let zip_path = dest_dir.join("paquete.zip");
        let req = OpRequest {
            kind: OpKind::Compress {
                dest_name: "paquete.zip".into(),
            },
            sources: vec![a.clone(), b.clone()],
            dest_dir: Some(dest_dir),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(req, "Comprimir".into(), true);
        drain(&mut c);
        assert!(zip_path.exists(), "el .zip se creó");
        assert_eq!(c.undo_history.len(), 1, "comprimir registra un undo");
        assert_eq!(
            c.undo_history[0].actions,
            vec![UndoAction::TrashCreated {
                path: zip_path.clone(),
                expected: naygo_core::ops::DestFingerprint::read(&zip_path).unwrap(),
            }],
            "el undo de comprimir trashea SOLO el .zip (con su huella), nunca los orígenes"
        );
        // Los orígenes NO aparecen en ninguna acción de undo.
        for act in &c.undo_history[0].actions {
            if let UndoAction::TrashCreated { path, .. } = act {
                assert_ne!(path, &a, "el origen a.txt jamás debe trashearse");
                assert_ne!(path, &b, "el origen b.txt jamás debe trashearse");
            }
        }
    }

    #[test]
    fn comprimir_no_pisa_zip_existente_desambigua_y_undo_apunta_al_real() {
        // PÉRDIDA DE DATOS end-to-end (flujo del modal): el usuario comprime una carpeta cuyo
        // `proyecto.zip` por defecto YA existe (de una compresión anterior). El flujo debe
        // desambiguar a `proyecto (2).zip`, dejar el `proyecto.zip` original INTACTO, y registrar el
        // undo apuntando al `.zip` REALMENTE creado (el desambiguado), no al nombre original.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        // El usuario ya tiene "proyecto.zip" con contenido propio irrecuperable.
        let preexistente = dir.join("proyecto.zip");
        std::fs::write(&preexistente, b"contenido-original-del-usuario").unwrap();
        // Fuentes nuevas a comprimir.
        let src = dir.join("dato.txt");
        std::fs::write(&src, b"datos nuevos").unwrap();

        let mut c = OpsCtrl::new(dir.clone());
        // Abrir el modal de comprimir con el nombre por defecto "proyecto.zip" (como lo haría
        // `op_compress_prompt`).
        c.pending_dialog = Some(OpDialog::NameInput {
            purpose: NamePurpose::Compress {
                sources: vec![src.clone()],
            },
            dir: dir.clone(),
            buf: "proyecto.zip".into(),
        });
        // El usuario confirma sin cambiar el nombre.
        assert!(c.name_confirm("Comprimir"), "la op de comprimir arranca");
        drain(&mut c);

        // El "proyecto.zip" original NO fue pisado (mismo contenido).
        assert_eq!(
            std::fs::read(&preexistente).unwrap(),
            b"contenido-original-del-usuario",
            "el .zip preexistente del usuario NO debe ser pisado"
        );
        // Se creó el desambiguado "proyecto (2).zip" con la fuente nueva.
        let nuevo = dir.join("proyecto (2).zip");
        assert!(
            nuevo.exists(),
            "se creó el .zip desambiguado 'proyecto (2).zip'"
        );
        {
            let f = std::fs::File::open(&nuevo).unwrap();
            let mut z = zip::ZipArchive::new(f).unwrap();
            assert!(
                z.by_name("dato.txt").is_ok(),
                "el .zip nuevo trae la fuente"
            );
        }
        // El undo trashea SOLO el .zip desambiguado REAL, jamás el preexistente.
        assert_eq!(c.undo_history.len(), 1, "comprimir registra un undo");
        assert_eq!(
            c.undo_history[0].actions,
            vec![UndoAction::TrashCreated {
                expected: naygo_core::ops::DestFingerprint::read(&nuevo).unwrap(),
                path: nuevo,
            }],
            "el undo apunta al .zip REALMENTE creado (desambiguado), no al nombre original"
        );
        for act in &c.undo_history[0].actions {
            if let UndoAction::TrashCreated { path, .. } = act {
                assert_ne!(
                    path, &preexistente,
                    "el undo JAMÁS debe trashear el .zip preexistente del usuario"
                );
            }
        }
    }

    #[test]
    fn extraer_undo_no_toca_carpeta_preexistente_del_usuario() {
        // BUG 2 end-to-end: extraer un zip que trae una entrada de carpeta `sub/` dentro de un
        // destino donde el usuario YA tenía `sub/` poblada. El undo NO debe incluir esa carpeta
        // (trashearla borraría el contenido previo del usuario). Solo el archivo NUEVO del zip.
        let tmp = tempfile::tempdir().unwrap();
        // Construir el zip de prueba con una entrada de dir y un archivo nuevo dentro.
        let zip_path = tmp.path().join("in.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            z.add_directory("sub/", opts).unwrap();
            z.start_file("sub/nuevo.txt", opts).unwrap();
            std::io::Write::write_all(&mut z, b"x").unwrap();
            z.finish().unwrap();
        }
        let dest = tmp.path().join("destino");
        // El usuario ya tenía destino/sub/ con un archivo propio.
        std::fs::create_dir_all(dest.join("sub")).unwrap();
        std::fs::write(dest.join("sub/previo.txt"), b"mio").unwrap();

        let req = OpRequest {
            kind: OpKind::Extract,
            sources: vec![zip_path],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(req, "Extraer".into(), true);
        drain(&mut c);

        // El undo NO debe contener la carpeta preexistente sub/.
        let trashed: Vec<&PathBuf> = c
            .undo_history
            .iter()
            .flat_map(|e| &e.actions)
            .filter_map(|a| match a {
                UndoAction::TrashCreated { path, .. } => Some(path),
                UndoAction::MoveBack { now, .. } => Some(now),
                // Restaurar una entrada que YA estaba en la Papelera no creó una ruta que este
                // undo de extracción pueda mandar a la Papelera; no participa en esta aserción.
                UndoAction::RemoveDirIfEmpty { path } => Some(path),
                UndoAction::TrashCreatedTree { root, .. } => Some(root),
                UndoAction::RestoreTrash { .. }
                | UndoAction::RestoreDir { .. }
                | UndoAction::Incomplete { .. }
                | UndoAction::KeptReplaced { .. }
                | UndoAction::KeptExisting { .. }
                | UndoAction::Unverifiable { .. } => None,
            })
            .collect();
        assert!(
            !trashed.iter().any(|p| *p == &dest.join("sub")),
            "la carpeta preexistente del usuario NO debe estar en el undo: {trashed:?}"
        );
        // El archivo nuevo SÍ es trasheable.
        assert!(
            trashed.iter().any(|p| *p == &dest.join("sub/nuevo.txt")),
            "el archivo nuevo extraído sí debe estar en el undo"
        );
        // Y el archivo previo del usuario sigue intacto en disco.
        assert_eq!(std::fs::read(dest.join("sub/previo.txt")).unwrap(), b"mio");
    }

    /// Una Papelera simulada (sin Shell) que termina con un recibo: sólo registra la restauración
    /// si se pidió deshacer (`plan_record_undo`). Las de Deshacer no crean «deshacer el deshacer».
    fn trash_op_with_receipt(c: &mut OpsCtrl, id: u64, record_undo: bool) {
        let file = PathBuf::from(format!("Z:/papelera/{id}.txt"));
        let mut op = fake_active_op(id);
        let (tx, rx) = std::sync::mpsc::channel::<OpMsg>();
        let (receipt_tx, receipt_rx) = std::sync::mpsc::channel();
        receipt_tx
            .send(vec![naygo_platform::trash::TrashReceipt {
                original: file.clone(),
                trashed_path: None,
            }])
            .unwrap();
        tx.send(OpMsg::Done(OpSummary {
            items: vec![OpItem::new(
                file.clone(),
                OpOutcome::Done,
                Some(file.clone()),
            )],
            ..Default::default()
        }))
        .unwrap();
        op.rx = Some(rx);
        op.trash_receipts_rx = Some(receipt_rx);
        op.plan_record_undo = record_undo;
        op.request = Some(OpRequest {
            kind: OpKind::TrashIfUnchanged {
                targets: vec![naygo_core::ops::undo::TrashTarget::File {
                    path: file.clone(),
                    expected: None,
                }],
            },
            sources: vec![file],
            dest_dir: None,
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        });
        c.active_ops.push(op);
    }

    #[test]
    fn la_papelera_del_deshacer_no_registra_otra_entrada() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        trash_op_with_receipt(&mut c, 501, false);
        drain(&mut c);
        assert!(c.undo_history.is_empty(), "{:?}", c.undo_history);
        // Control: la misma Papelera pedida por el usuario sí registra su restauración.
        trash_op_with_receipt(&mut c, 502, true);
        drain(&mut c);
        assert!(matches!(
            c.undo_history.as_slice(),
            [UndoEntry { actions, .. }] if matches!(actions.as_slice(), [UndoAction::RestoreTrash { .. }])
        ));
    }

    #[test]
    fn extraccion_cancelada_conserva_el_deshacer_de_lo_publicado() {
        // B9: la primera entrada se publica; la segunda choca con un archivo del usuario y el
        // usuario cancela en el diálogo. Lo ya extraído queda en el historial para deshacer.
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("in.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("primero.txt", opts).unwrap();
            std::io::Write::write_all(&mut z, b"uno").unwrap();
            z.start_file("segundo.txt", opts).unwrap();
            std::io::Write::write_all(&mut z, b"dos").unwrap();
            z.finish().unwrap();
        }
        let dest = tmp.path().join("destino");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("segundo.txt"), b"del usuario").unwrap();
        let req = OpRequest {
            kind: OpKind::Extract,
            sources: vec![zip_path],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Ask,
            guards: Vec::new(),
        };
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(req, "Extraer".into(), true);
        let mut cancelled = false;
        for _ in 0..4000 {
            c.pump_ops();
            if let Some(OpDialog::Conflict { op_id, .. }) = c.pending_dialog.clone() {
                c.cancel_conflict(op_id);
                cancelled = true;
            }
            if cancelled && c.active_ops.iter().all(|o| o.summary.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(cancelled, "la segunda entrada pidió decisión");
        assert_eq!(std::fs::read(dest.join("primero.txt")).unwrap(), b"uno");
        assert_eq!(c.undo_history.len(), 1, "lo publicado se puede deshacer");
        assert!(matches!(
            c.undo_history[0].actions.as_slice(),
            [UndoAction::TrashCreated { path, expected: Some(_) }] if *path == dest.join("primero.txt")
        ));
        assert_eq!(
            std::fs::read(dest.join("segundo.txt")).unwrap(),
            b"del usuario"
        );
    }

    #[test]
    fn conflicto_de_carpeta_replace_borra_y_copia() {
        // Flujo P3 completo por el controlador: copiar una carpeta cuyo destino ya existe (con un
        // archivo extra) → tras el escaneo aparece el modal FolderConflict → se resuelve con
        // Reemplazar → el destino queda con SOLO el contenido del origen y el origen intacto.
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("carpeta");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a.txt"), b"nuevo").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let dest_root = dst.join("carpeta");
        std::fs::create_dir(&dest_root).unwrap();
        std::fs::write(dest_root.join("extra.txt"), b"viejo").unwrap();

        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(
            naygo_core::ops::transfer(false, vec![src.clone()], dst.clone()),
            "Copiar".into(),
            true,
        );
        // Pump hasta que aparezca el modal de conflicto de carpeta; resolver con Reemplazar (1).
        let mut resolved = false;
        for _ in 0..4000 {
            c.pump_ops();
            if !resolved {
                if let Some(OpDialog::FolderConflict { op_id, .. }) = c.pending_dialog.clone() {
                    c.resolve_folder_conflict(op_id, 1, false); // 1 = Reemplazar
                    resolved = true;
                }
            }
            if resolved && c.active_ops.iter().all(|o| o.summary.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(resolved, "se abrió y resolvió el conflicto de carpeta");
        assert!(dest_root.join("a.txt").exists(), "se copió el origen");
        assert!(
            !dest_root.join("extra.txt").exists(),
            "Reemplazar borró el archivo extra del destino"
        );
        assert!(src.join("a.txt").exists(), "el origen quedó intacto");
    }

    #[test]
    fn conflicto_de_carpeta_skip_no_copia_la_carpeta() {
        // Saltar: la carpeta en conflicto NO se copia; el destino conserva su contenido original.
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("carpeta");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a.txt"), b"nuevo").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let dest_root = dst.join("carpeta");
        std::fs::create_dir(&dest_root).unwrap();
        std::fs::write(dest_root.join("solo_destino.txt"), b"viejo").unwrap();

        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(
            naygo_core::ops::transfer(false, vec![src], dst.clone()),
            "Copiar".into(),
            true,
        );
        let mut resolved = false;
        for _ in 0..4000 {
            c.pump_ops();
            if !resolved {
                if let Some(OpDialog::FolderConflict { op_id, .. }) = c.pending_dialog.clone() {
                    c.resolve_folder_conflict(op_id, 2, false); // 2 = Saltar
                    resolved = true;
                }
            }
            if resolved && c.active_ops.iter().all(|o| o.summary.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(resolved, "se resolvió con Saltar");
        // No se copió a.txt; el archivo solo-del-destino sigue ahí.
        assert!(
            !dest_root.join("a.txt").exists(),
            "Saltar no copió la carpeta"
        );
        assert!(
            dest_root.join("solo_destino.txt").exists(),
            "el destino quedó intacto"
        );
    }

    #[test]
    fn cancel_folder_conflict_cierra_la_op_sin_copiar() {
        // Cancelar desde el conflicto de carpeta: la op se cierra a historial sin copiar nada.
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("carpeta");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a.txt"), b"nuevo").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        std::fs::create_dir(dst.join("carpeta")).unwrap();

        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(
            naygo_core::ops::transfer(false, vec![src], dst.clone()),
            "Copiar".into(),
            true,
        );
        let mut cancelled = false;
        for _ in 0..4000 {
            c.pump_ops();
            if let Some(OpDialog::FolderConflict { op_id, .. }) = c.pending_dialog.clone() {
                c.cancel_folder_conflict(op_id);
                cancelled = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(cancelled, "apareció el modal y se canceló");
        c.pump_ops();
        // No se copió a.txt; la op queda como historial (con resumen).
        assert!(
            !dst.join("carpeta/a.txt").exists(),
            "cancelar no copió nada"
        );
        assert!(c.pending_dialog.is_none(), "el modal se cerró");
        assert!(c
            .active_ops
            .iter()
            .all(|o| o.summary.is_some() || !o.started));
    }

    #[test]
    fn conflicto_se_resuelve_con_overwrite() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.txt");
        std::fs::write(&src, b"NUEVO").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        std::fs::write(dst.join("a.txt"), b"VIEJO").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(
            naygo_core::ops::transfer(false, vec![src], dst.clone()),
            "Copiar".into(),
            true,
        );
        let mut resolved = false;
        for _ in 0..4000 {
            c.pump_ops();
            if !resolved {
                if let Some(OpDialog::Conflict { op_id, .. }) = c.pending_dialog.clone() {
                    c.resolve_conflict(op_id, ConflictAction::Overwrite, false);
                    resolved = true;
                }
            }
            if c.active_ops.iter().all(|o| o.summary.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(resolved, "se abrió y resolvió el conflicto");
        assert_eq!(std::fs::read_to_string(dst.join("a.txt")).unwrap(), "NUEVO");
    }

    #[test]
    fn conflicto_overwrite_aplicar_a_todos_no_vuelve_a_preguntar() {
        // Flujo "aplicar a todos": copiar DOS archivos que chocan ambos en el destino. Al primer
        // conflicto se resuelve Overwrite con apply_all=true → el segundo conflicto NO debe abrir
        // otro modal; ambos quedan sobrescritos en disco. Cubre que la decisión global se propaga
        // por el controlador (no solo en el motor) y que el modal aparece UNA sola vez.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.txt"), b"NUEVO-A").unwrap();
        std::fs::write(tmp.path().join("b.txt"), b"NUEVO-B").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        std::fs::write(dst.join("a.txt"), b"VIEJO-A").unwrap();
        std::fs::write(dst.join("b.txt"), b"VIEJO-B").unwrap();

        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(
            naygo_core::ops::transfer(
                false,
                vec![tmp.path().join("a.txt"), tmp.path().join("b.txt")],
                dst.clone(),
            ),
            "Copiar".into(),
            true,
        );
        let mut prompts = 0;
        for _ in 0..4000 {
            c.pump_ops();
            if let Some(OpDialog::Conflict { op_id, .. }) = c.pending_dialog.clone() {
                prompts += 1;
                // La primera (y única) vez: Overwrite + aplicar a todos.
                c.resolve_conflict(op_id, ConflictAction::Overwrite, true);
            }
            if c.active_ops.iter().all(|o| o.summary.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        // Solo se preguntó UNA vez (apply_all silenció el segundo choque).
        assert_eq!(prompts, 1, "el modal de conflicto apareció una sola vez");
        // Ambos archivos quedaron sobrescritos con el contenido nuevo.
        assert_eq!(
            std::fs::read_to_string(dst.join("a.txt")).unwrap(),
            "NUEVO-A"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("b.txt")).unwrap(),
            "NUEVO-B"
        );
    }

    #[test]
    fn cola_lanza_la_segunda_al_terminar_la_primera() {
        let tmp = tempfile::tempdir().unwrap();
        for n in ["a.txt", "b.txt"] {
            std::fs::write(tmp.path().join(n), b"x").unwrap();
        }
        let d1 = tmp.path().join("d1");
        let d2 = tmp.path().join("d2");
        std::fs::create_dir(&d1).unwrap();
        std::fs::create_dir(&d2).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.ops_mode = OpsMode::Queue;
        c.start_op(
            naygo_core::ops::transfer(false, vec![tmp.path().join("a.txt")], d1.clone()),
            "Copiar a".into(),
            false,
        );
        c.start_op(
            naygo_core::ops::transfer(false, vec![tmp.path().join("b.txt")], d2.clone()),
            "Copiar b".into(),
            false,
        );
        // Solo una arrancó; la otra quedó en cola.
        assert_eq!(c.active_ops.iter().filter(|o| o.started).count(), 1);
        drain(&mut c);
        assert!(d1.join("a.txt").exists());
        assert!(d2.join("b.txt").exists());
    }

    #[test]
    fn una_copia_crea_journal_y_lo_borra_al_terminar() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("cfg");
        std::fs::create_dir(&cfg).unwrap();
        let src = tmp.path().join("a.txt");
        std::fs::write(&src, b"x").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let mut c = OpsCtrl::new(cfg.clone());
        c.start_op(
            naygo_core::ops::transfer(false, vec![src], dst.clone()),
            "Copiar".into(),
            true,
        );
        // Mientras corre, el journal existe en disco.
        let jdir = cfg.join("ops-journal");
        // (puede que ya haya terminado muy rápido; lo importante es que al final no queda)
        drain(&mut c);
        // Tras terminar, el journal se borró.
        let remaining = std::fs::read_dir(&jdir)
            .map(|rd| rd.flatten().count())
            .unwrap_or(0);
        assert_eq!(remaining, 0, "el journal se borra al completar la op");
    }

    #[test]
    fn scan_resume_desactivado_no_ofrece_ni_reanuda_journals() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("cfg");
        std::fs::create_dir(&cfg).unwrap();
        let src = tmp.path().join("a.txt");
        std::fs::write(&src, b"x").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let req = naygo_core::ops::transfer(false, vec![src], dst.clone());
        let plan = naygo_core::ops::plan(&req).unwrap();
        let j = OpJournal::new("op-ajena".into(), req.kind.clone(), req.conflict, plan);
        let _w = JournalWriter::new(&cfg, j);
        let mut c = OpsCtrl::new(cfg.clone());
        c.disable_journal_resume();
        c.scan_resume();
        assert!(c.pending_dialog.is_none(), "no se ofrece retomar");
        assert!(
            !c.resume("op-ajena"),
            "no se reanuda el journal de otra instancia"
        );
        assert!(!dst.join("a.txt").exists());
        assert_eq!(
            naygo_core::ops::scan(&cfg).len(),
            1,
            "el journal ajeno se conserva"
        );
    }

    #[test]
    fn operacion_nueva_no_pisa_el_journal_pendiente_de_otra_sesion() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("cfg");
        let (src, dst) = (tmp.path().join("a.txt"), tmp.path().join("dst"));
        std::fs::write(&src, b"x").unwrap();
        std::fs::create_dir(&dst).unwrap();
        let req = naygo_core::ops::transfer(false, vec![src], dst.clone());
        let plan = naygo_core::ops::plan(&req).unwrap();
        // El id que usaba siempre la primera operación de una sesión.
        let pending = OpJournal::new("op-1".into(), req.kind.clone(), req.conflict, plan);
        drop(JournalWriter::new(&cfg, pending));

        let mut c = OpsCtrl::new(cfg.clone());
        c.start_op(req, "Copiar".into(), false);
        for _ in 0..4000 {
            c.pump_ops();
            if c.active_ops[0].summary.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(c.active_ops[0].summary.as_ref().unwrap().count_done(), 1);
        assert!(dst.join("a.txt").exists());
        let left: Vec<String> = journal::scan(&cfg).into_iter().map(|j| j.id).collect();
        assert_eq!(left, ["op-1"], "el pendiente sigue y el propio se borró");
    }

    #[test]
    fn scan_resume_detecta_journal_pendiente() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("cfg");
        std::fs::create_dir(&cfg).unwrap();
        // Crear un journal manualmente (simula una op interrumpida).
        let src = tmp.path().join("a.txt");
        std::fs::write(&src, b"x").unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let req = naygo_core::ops::transfer(false, vec![src], dst);
        let plan = naygo_core::ops::plan(&req).unwrap();
        let j = OpJournal::new("op-test".into(), req.kind.clone(), req.conflict, plan);
        let _w = JournalWriter::new(&cfg, j); // persiste al crear
        let mut c = OpsCtrl::new(cfg);
        c.scan_resume();
        assert!(c.pending_dialog.is_none(), "la búsqueda corre en un worker");
        resume::wait_resume_scan(&mut c);
        assert!(
            matches!(c.pending_dialog, Some(OpDialog::Resume { .. })),
            "scan_resume abre el modal de retomar"
        );
        assert_eq!(c.resume_rows().len(), 1);
    }

    /// Textos de estado del panel en español (los embebidos), para las pruebas de `op_rows`.
    fn status_texts() -> OpStatusTexts {
        status_texts_in("es")
    }

    fn status_texts_in(lang: &str) -> OpStatusTexts {
        OpStatusTexts::from_i18n(&naygo_core::i18n::I18n::embedded(
            &naygo_core::i18n::LangId::new(lang),
        ))
    }

    #[test]
    fn el_estado_de_las_filas_sale_traducido() {
        let mut controller = OpsCtrl::new(std::env::temp_dir());
        let mut done = fake_active_op(81);
        done.rx = None;
        done.summary = Some(OpSummary::default());
        done.resume_skipped = 2;
        controller.active_ops.push(done);
        let mut queued = fake_active_op(82);
        queued.rx = None;
        queued.started = false;
        controller.active_ops.push(queued);
        controller.active_ops.push(fake_active_op(83));
        let status = |texts: &OpStatusTexts, id: i32| {
            controller
                .op_rows(naygo_core::format::DateFormat::default(), texts)
                .into_iter()
                .find(|row| row.index == id)
                .unwrap()
                .status
        };
        let es = status_texts();
        assert_eq!(
            status(&es, 81),
            "hecho: 0 copiados, 0 saltados, 0 fallidos · 2 omitidos por cambios al retomar"
        );
        assert_eq!(status(&es, 82), "en cola");
        assert_eq!(status(&es, 83), "en curso…");
        let en = status_texts_in("en");
        assert_eq!(
            status(&en, 81),
            "done: 0 copied, 0 skipped, 0 failed · 2 skipped because they changed before resuming"
        );
        assert_eq!(status(&en, 82), "queued");
        assert_eq!(status(&en, 83), "in progress…");
    }

    /// Construye una `ActiveOp` mínima "en curso" con el id dado, sin tocar el motor. Sirve para
    /// probar la resolución por id tras reordenar el vector, aislada de canales/hilos reales.
    fn fake_active_op(id: u64) -> ActiveOp {
        super::test_active_op(id)
    }

    fn with_progress(mut op: ActiveOp, done: u64, total: u64) -> ActiveOp {
        op.progress = Some(OpProgress {
            bytes_done: done,
            bytes_total: total,
            files_done: 0,
            files_total: 1,
            current: PathBuf::from("x"),
            ..Default::default()
        });
        op
    }

    #[test]
    fn progreso_global_mezcla_en_curso_pausada_planificando_cola_e_historial() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        assert_eq!(
            c.global_progress(),
            crate::taskbar_progress::GlobalProgress::default()
        );
        // En curso: 10 de 100. Pausada: 70 de 900. Total 80 de 1000 → 8 %.
        c.active_ops.push(with_progress(fake_active_op(1), 10, 100));
        let paused = with_progress(fake_active_op(2), 70, 900);
        paused.token.pause();
        c.active_ops.push(paused);
        // Planificando: no aporta bytes.
        let mut planning = fake_active_op(3);
        planning.rx = None;
        let (_plan_tx, plan_rx) = std::sync::mpsc::channel::<PlanMsg>();
        planning.plan_rx = Some(plan_rx);
        c.active_ops.push(planning);
        // En cola (aún no arrancó) e historial terminado: fuera del cálculo.
        let mut queued = with_progress(fake_active_op(4), 0, 5_000);
        queued.started = false;
        c.active_ops.push(queued);
        let mut finished = with_progress(fake_active_op(5), 0, 5_000);
        finished.rx = None;
        finished.summary = Some(OpSummary {
            items: vec![OpItem::new(
                PathBuf::from("dest/a"),
                OpOutcome::Failed("acceso denegado".into()),
                Some(PathBuf::from("src/a")),
            )],
            ..Default::default()
        });
        c.active_ops.push(finished);

        let g = c.global_progress();
        assert!(g.active);
        assert_eq!(g.percent, Some(8));
        assert!(!g.all_paused, "solo una de las activas está pausada");
        assert_eq!(c.failed_op_ids(), vec![5]);

        // Con todas las activas en pausa (también la que planifica), la pausa es global.
        for op in &c.active_ops {
            op.token.pause();
        }
        assert!(c.global_progress().all_paused);

        // Solo planificando → indeterminada (sin porcentaje).
        c.active_ops.retain(|o| o.id == 3);
        let g = c.global_progress();
        assert!(g.active);
        assert_eq!(g.percent, None);
    }

    #[test]
    fn history_counts_files_folders_and_unknown_without_disk_access() {
        let file = PathBuf::from("source/file.txt");
        let folder = PathBuf::from("source/folder");
        let summary = OpSummary {
            items: vec![
                OpItem::new(
                    PathBuf::from("dest/file.txt"),
                    OpOutcome::Done,
                    Some(file.clone()),
                ),
                OpItem::new(
                    PathBuf::from("dest/folder"),
                    OpOutcome::Done,
                    Some(folder.clone()),
                ),
                OpItem::new(PathBuf::from("dest/unknown"), OpOutcome::Done, None),
                OpItem::new(
                    PathBuf::from("dest/skipped"),
                    OpOutcome::Skipped,
                    Some(file.clone()),
                ),
            ],
            ..Default::default()
        };
        assert_eq!(
            done_type_counts(
                &summary.items,
                &HashMap::from([(file, 42)]),
                &std::collections::HashSet::from([folder])
            ),
            (1, 1, 1)
        );
    }

    #[test]
    fn history_counts_the_7zip_fixture_as_files_and_folders() {
        let mut summary = OpSummary::default();
        let mut files = HashMap::new();
        let mut directories = HashSet::new();
        for i in 0..259 {
            let path = PathBuf::from(format!("source/file-{i}"));
            files.insert(path.clone(), 0);
            summary.items.push(OpItem::new(
                PathBuf::from(format!("destination/file-{i}")),
                OpOutcome::Done,
                Some(path),
            ));
        }
        for i in 0..5 {
            let path = PathBuf::from(format!("source/folder-{i}"));
            directories.insert(path.clone());
            summary.items.push(OpItem::new(
                PathBuf::from(format!("destination/folder-{i}")),
                OpOutcome::Done,
                Some(path),
            ));
        }
        assert_eq!(
            done_type_counts(&summary.items, &files, &directories),
            (259, 5, 0)
        );
    }

    #[test]
    fn history_type_count_is_bounded_per_tick_and_not_partially_reported() {
        let mut controller = OpsCtrl::new(std::env::temp_dir());
        let mut op = fake_active_op(73);
        let mut summary = OpSummary::default();
        for i in 0..1025 {
            let source = PathBuf::from(format!("source/{i}"));
            op.size_map.insert(source.clone(), 0);
            summary.items.push(OpItem::new(
                PathBuf::from(format!("destination/{i}")),
                OpOutcome::Done,
                Some(source),
            ));
        }
        op.summary = Some(summary);
        controller.active_ops.push(op);
        assert!(controller.pump_type_counts());
        assert_eq!(controller.active_ops[0].type_count_cursor, 512);
        let row =
            &controller.op_rows(naygo_core::format::DateFormat::default(), &status_texts())[0];
        assert_eq!((row.known_files, row.unknown_entries), (0, 1025));
        assert!(controller.pump_type_counts());
        assert!(!controller.pump_type_counts());
        let row =
            &controller.op_rows(naygo_core::format::DateFormat::default(), &status_texts())[0];
        assert_eq!((row.known_files, row.unknown_entries), (1025, 0));
    }

    /// Progreso de prueba con el `current` dado (el resto de los contadores da igual aquí).
    fn progress_at(current: &str) -> OpMsg {
        OpMsg::Progress(OpProgress {
            bytes_done: 1,
            bytes_total: 10,
            files_done: 0,
            files_total: 4,
            current: PathBuf::from(current),
            ..Default::default()
        })
    }

    /// Progreso con contadores explícitos (para «Archivo N de M»).
    fn progress_with(current: &str, files_ended: usize, files_total: usize) -> OpMsg {
        OpMsg::Progress(OpProgress {
            bytes_done: 0,
            bytes_total: 10,
            files_ended,
            files_total,
            current: PathBuf::from(current),
            ..Default::default()
        })
    }

    #[test]
    fn file_position_advances_with_skips_and_never_exceeds_total() {
        let mut controller = OpsCtrl::new(std::env::temp_dir());
        let mut op = fake_active_op(61);
        let (tx, rx) = std::sync::mpsc::channel();
        op.rx = Some(rx);
        op.request = Some(OpRequest {
            kind: OpKind::Copy,
            sources: ["a", "b", "c", "d"]
                .iter()
                .map(|name| PathBuf::from("src").join(name))
                .collect(),
            dest_dir: Some(PathBuf::from("dst")),
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        });
        controller.active_ops.push(op);
        let position = |controller: &OpsCtrl| {
            controller.op_rows(naygo_core::format::DateFormat::default(), &status_texts())[0]
                .file_position_n
        };
        // Todo se salta o falla (`files_done` queda en 0), pero N avanza archivo a archivo.
        for (i, name) in ["a", "b", "c", "d"].iter().enumerate() {
            tx.send(progress_with(&format!("dst/{name}"), i, 4))
                .unwrap();
            tx.send(progress_with(&format!("src/{name}"), i, 4))
                .unwrap();
            controller.pump_ops();
            assert_eq!(position(&controller), i as i32 + 1, "archivo {name}");
        }
        // Sin bytes que medir, el avance es por archivos terminados: 3 de 4.
        let op = &mut controller.active_ops[0];
        op.progress.as_mut().unwrap().bytes_total = 0;
        assert_eq!(controller.global_progress().percent, Some(75));
        let rows = controller.op_rows(naygo_core::format::DateFormat::default(), &status_texts());
        assert_eq!(rows[0].percent, 75.0);
        drop(tx);
    }

    #[test]
    fn file_position_n_rules() {
        assert_eq!(file_position_n(0, 0, false), 0, "sin total");
        assert_eq!(file_position_n(37, 120, false), 38);
        assert_eq!(file_position_n(500, 120, false), 120, "nunca pasa de M");
        assert_eq!(file_position_n(3, 120, true), 120, "al terminar es M");
    }

    #[test]
    fn running_row_shows_the_folder_and_what_holds_it() {
        let mut controller = OpsCtrl::new(std::env::temp_dir());
        let mut op = fake_active_op(51);
        let (tx, rx) = std::sync::mpsc::channel();
        op.rx = Some(rx);
        op.request = Some(OpRequest {
            kind: OpKind::Copy,
            sources: vec![PathBuf::from("src/a.txt"), PathBuf::from("src/fotos")],
            dest_dir: Some(PathBuf::from("dst")),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        });
        controller.active_ops.push(op);
        for current in ["dst/a.txt", "src/a.txt", "dst/fotos", "dst/fotos/b.jpg"] {
            tx.send(progress_at(current)).unwrap();
        }
        controller.pump_ops();
        let row =
            &controller.op_rows(naygo_core::format::DateFormat::default(), &status_texts())[0];
        assert_eq!(row.kind, 0);
        assert_eq!(row.current_file, "b.jpg");
        assert_eq!(row.current_folder, "fotos");
        assert_eq!(row.state_note, "", "avanza: no hay nada que avisar");
        // El vaivén destino/origen del mismo archivo no cambia la carpeta.
        tx.send(progress_at("src/fotos/b.jpg")).unwrap();
        controller.pump_ops();
        let row =
            &controller.op_rows(naygo_core::format::DateFormat::default(), &status_texts())[0];
        assert_eq!(row.current_folder, "fotos");
        // En pausa, la fila dice por qué no avanza.
        controller.active_ops[0].token.pause();
        let row =
            &controller.op_rows(naygo_core::format::DateFormat::default(), &status_texts())[0];
        assert_eq!(row.state_note, "pausada");
        drop(tx);
    }

    #[test]
    fn saltar_pide_el_archivo_de_la_tarjeta_y_el_historial_dice_cual_fue() {
        let tmp = tempfile::tempdir().unwrap();
        let mut controller = OpsCtrl::new(tmp.path().to_path_buf());
        let mut op = fake_active_op(61);
        let token = op.token.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        op.rx = Some(rx);
        op.started = true;
        controller.active_ops.push(op);
        controller.run_after_success(61, chained_noop(tmp.path()));
        let row = |c: &OpsCtrl| {
            c.op_rows(naygo_core::format::DateFormat::default(), &status_texts())[0].clone()
        };
        let send = |skip_id: u64, files_skipped: usize| {
            tx.send(OpMsg::Progress(OpProgress {
                files_total: 5,
                skip_id,
                files_skipped,
                ..Default::default()
            }))
            .unwrap();
        };

        // Un archivo que no se puede saltar no ofrece el botón, y el 0 no pide nada.
        send(0, 0);
        controller.pump_ops();
        assert_eq!((row(&controller).skip_id, row(&controller).kind), (0, 0));
        assert!(!row(&controller).offers_skip);
        assert_eq!(row(&controller).skipped_note, "");
        controller.skip_op(61, 0);

        let first = token.begin_item();
        send(first, 0);
        controller.pump_ops();
        let shown = row(&controller);
        controller.skip_op(shown.index, shown.skip_id);
        assert!(token.is_item_skipped());

        // Segundo clic de un doble clic: la tarjeta ya muestra el archivo siguiente.
        let second = token.begin_item();
        send(second, 1);
        controller.pump_ops();
        let shown = row(&controller);
        assert_eq!(shown.skipped_note, "Saltados: 1");
        controller.skip_op(shown.index, shown.skip_id);
        assert!(!token.is_item_skipped(), "un doble clic salta uno solo");
        // Uno que no se puede saltar en medio: el botón conserva su lugar, apagado.
        send(0, 1);
        controller.pump_ops();
        assert!(row(&controller).offers_skip && row(&controller).skip_id == 0);
        controller.last_skip = None; // pasó el tiempo del doble clic
        controller.skip_op(shown.index, shown.skip_id);
        assert!(token.is_item_skipped());

        let item = |name: &str, outcome: OpOutcome, by_user: bool| OpItem {
            skip_reason: by_user.then(|| naygo_core::ops::SKIPPED_BY_USER.to_string()),
            ..OpItem::new(PathBuf::from(name), outcome, None)
        };
        tx.send(OpMsg::Done(OpSummary {
            items: vec![
                item("a.txt", OpOutcome::Done, false),
                item("choque.txt", OpOutcome::Skipped, false),
                item("b.zip", OpOutcome::Skipped, true),
                item("c.zip", OpOutcome::Skipped, true),
                item("d.zip", OpOutcome::Skipped, true),
            ],
            ..Default::default()
        }))
        .unwrap();
        controller.pump_ops();
        let ended = row(&controller);
        assert_eq!((ended.kind, ended.skip_id), (2, 0));
        assert_eq!(ended.skipped_note, "Saltados: b.zip, c.zip, …");
        assert!(!ended.has_errors, "saltar no es un error");
        assert!(ended.has_file_list, "el tercero solo se ve en la lista");
        assert_eq!(
            controller.take_held_chained().len(),
            1,
            "los borrados de una sincronización no siguen a una copia incompleta"
        );
    }

    #[test]
    fn worker_que_se_detiene_sin_terminal_cierra_la_op_como_fallida() {
        let tmp = tempfile::tempdir().unwrap();
        let mut controller = OpsCtrl::new(tmp.path().to_path_buf());
        let mut op = fake_active_op(71);
        let (tx, rx) = std::sync::mpsc::channel();
        op.rx = Some(rx);
        controller.active_ops.push(op);
        controller.run_after_success(
            71,
            ChainedOp {
                req: naygo_core::ops::delete(vec![tmp.path().join("x")], false),
                label: "Borrar".into(),
                record_undo: false,
            },
        );
        tx.send(progress_at("src/a.txt")).unwrap();
        // El worker paniquea: su emisor se suelta sin mandar Done/Cancelled/Failed.
        drop(tx);
        controller.pump_ops();
        let op = &controller.active_ops[0];
        assert!(op.rx.is_none(), "la op ya no queda «en curso»");
        let summary = op.summary.as_ref().expect("pasa al historial");
        assert_eq!(summary.count_failed(), 1);
        assert!(matches!(
            &summary.items[0].outcome,
            OpOutcome::Failed(detail) if detail == naygo_core::ops::WORKER_STOPPED_FAILURE
        ));
        assert_eq!(
            controller.take_held_chained().len(),
            1,
            "encadenada retenida"
        );
        assert_eq!(controller.active_ops.len(), 1, "no se lanzó el borrado");
    }

    #[test]
    fn planificacion_que_se_detiene_sin_terminal_cierra_la_op_como_fallida() {
        let tmp = tempfile::tempdir().unwrap();
        let mut controller = OpsCtrl::new(tmp.path().to_path_buf());
        let mut op = fake_active_op(72);
        let (tx, plan_rx) = std::sync::mpsc::channel::<PlanMsg>();
        op.rx = None;
        op.plan_rx = Some(plan_rx);
        controller.active_ops.push(op);
        controller.run_after_success(72, chained_noop(tmp.path()));
        drop(tx);
        controller.pump_ops();
        let op = &controller.active_ops[0];
        assert!(op.plan_rx.is_none(), "deja de mostrarse «Calculando…»");
        assert_eq!(op.summary.as_ref().map(|s| s.count_failed()), Some(1));
        assert_eq!(
            controller.take_held_chained().len(),
            1,
            "encadenada retenida"
        );
    }

    /// Op encadenada de prueba: borrado permanente de una ruta inexistente del TempDir.
    fn chained_noop(dir: &Path) -> ChainedOp {
        ChainedOp {
            req: naygo_core::ops::delete(vec![dir.join("no-existe")], false),
            label: "Borrar".into(),
            record_undo: false,
        }
    }

    #[test]
    fn planificacion_cancelada_o_fallida_retiene_sus_encadenadas() {
        for msg in [
            PlanMsg::Cancelled,
            PlanMsg::Failed(naygo_core::ops::PlanError::MissingDest),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let mut controller = OpsCtrl::new(tmp.path().to_path_buf());
            let mut op = fake_active_op(73);
            let (tx, plan_rx) = std::sync::mpsc::channel::<PlanMsg>();
            op.rx = None;
            op.plan_rx = Some(plan_rx);
            controller.active_ops.push(op);
            controller.run_after_success(73, chained_noop(tmp.path()));
            tx.send(msg).unwrap();
            controller.pump_ops();
            assert!(controller.active_ops[0].summary.is_some());
            assert_eq!(
                controller.take_held_chained().len(),
                1,
                "encadenada retenida"
            );
            assert!(controller.chained_after.is_empty());
            assert_eq!(controller.active_ops.len(), 1, "no se lanzó nada");
        }
    }

    #[test]
    fn worker_caido_conserva_el_journal_para_retomar() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        let src = tmp.path().join("a.txt");
        std::fs::write(&src, b"a").unwrap();
        let req = naygo_core::ops::transfer(false, vec![src], tmp.path().join("dst"));
        let plan = naygo_core::ops::plan(&req).unwrap();
        let mut writers = Vec::new();
        let mut controller = OpsCtrl::new(cfg.clone());
        for (id, jid) in [(74, "op-caida"), (75, "op-terminada")] {
            writers.push(JournalWriter::new(
                &cfg,
                OpJournal::new(jid.into(), OpKind::Copy, ConflictPolicy::Ask, plan.clone()),
            ));
            let mut op = fake_active_op(id);
            op.journal_id = Some(jid.into());
            controller.active_ops.push(op);
        }
        // 74: el worker se cae sin terminal. 75: termina normal con Done.
        let (tx_lost, rx_lost) = std::sync::mpsc::channel();
        controller.active_ops[0].rx = Some(rx_lost);
        drop(tx_lost);
        let (tx_done, rx_done) = std::sync::mpsc::channel();
        controller.active_ops[1].rx = Some(rx_done);
        tx_done.send(OpMsg::Done(OpSummary::default())).unwrap();
        controller.pump_ops();
        let ids: Vec<String> = naygo_core::ops::scan(&cfg)
            .into_iter()
            .map(|j| j.id)
            .collect();
        assert_eq!(
            ids,
            vec!["op-caida".to_string()],
            "solo queda la de la caída"
        );
        drop(writers);
    }

    #[test]
    fn fatal_worker_error_is_visible_and_not_automatically_retried() {
        let mut controller = OpsCtrl::new(std::env::temp_dir());
        let mut op = fake_active_op(41);
        let (tx, rx) = std::sync::mpsc::channel();
        op.rx = Some(rx);
        op.request = Some(naygo_core::ops::transfer(
            false,
            vec![],
            PathBuf::from("D:/dst"),
        ));
        controller.active_ops.push(op);
        tx.send(OpMsg::Failed("lectura rechazada".into())).unwrap();
        controller.pump_ops();
        let rows = controller.op_rows(naygo_core::format::DateFormat::default(), &status_texts());
        assert!(rows[0].has_errors && rows[0].has_file_list);
        let files = controller.op_file_list(41);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].detail, "lectura rechazada");
        assert_eq!(files[0].status, 2);
        assert!(controller.retry_files(41).is_none());
    }

    #[test]
    fn retry_excludes_successes_skips_directories_and_unsupported_kinds() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        let mut op = fake_active_op(42);
        op.rx = None;
        op.request = Some(naygo_core::ops::transfer(
            false,
            vec![],
            PathBuf::from("D:/dst"),
        ));
        let rows = [
            ("ok", OpOutcome::Done),
            ("skip", OpOutcome::Skipped),
            ("bad", OpOutcome::Failed("denied".into())),
            ("dir", OpOutcome::Failed("dir".into())),
        ];
        op.summary = Some(OpSummary {
            items: rows
                .into_iter()
                .map(|(name, outcome)| {
                    OpItem::new(
                        PathBuf::from(format!("D:/dst/{name}")),
                        outcome,
                        Some(PathBuf::from(format!("D:/src/{name}"))),
                    )
                })
                .collect(),
            bytes_done: 0,
            elapsed_secs: 0.0,
            stepwise_dirs: Vec::new(),
            created_dirs: Vec::new(),
        });
        for name in ["ok", "skip", "bad"] {
            op.size_map
                .insert(PathBuf::from(format!("D:/src/{name}")), 1);
        }
        c.active_ops.push(op);
        let RetryOffer {
            files,
            total_failed: failed,
            ..
        } = c.retry_files(42).unwrap();
        assert_eq!(failed, 2);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].source, PathBuf::from("D:/src/bad"));
        let row = &c.op_rows(naygo_core::format::DateFormat::default(), &status_texts())[0];
        assert!(
            row.has_errors && row.has_file_list,
            "failures always have accessible detail"
        );
        assert!(c.retry_files(99).is_none());
        c.active_ops[0].request.as_mut().unwrap().kind = OpKind::Delete { to_trash: true };
        assert!(c.retry_files(42).is_none());
    }

    #[test]
    fn retry_no_ofrece_lo_ya_publicado_con_el_origen_conservado() {
        // Mover con Reemplazar publicó el árbol, pero el origen se conservó: el destino ya tiene
        // esa copia y reintentar sólo chocaría con ella. El fallo común sí se ofrece.
        let mut c = OpsCtrl::new(std::env::temp_dir());
        let mut op = fake_active_op(43);
        op.rx = None;
        op.request = Some(naygo_core::ops::transfer(
            true,
            vec![],
            PathBuf::from("D:/dst"),
        ));
        let kept = PathBuf::from("D:/src/kept");
        let rows = [
            (
                "kept",
                OpOutcome::Failed(naygo_core::ops::source_kept_incomplete_failure(&kept)),
            ),
            (
                "copied",
                OpOutcome::Failed("copiado pero no se borró el origen: denegado".into()),
            ),
            ("bad", OpOutcome::Failed("denied".into())),
        ];
        op.summary = Some(OpSummary {
            items: rows
                .into_iter()
                .map(|(name, outcome)| {
                    OpItem::new(
                        PathBuf::from(format!("D:/dst/{name}")),
                        outcome,
                        Some(PathBuf::from(format!("D:/src/{name}"))),
                    )
                })
                .collect(),
            bytes_done: 0,
            elapsed_secs: 0.0,
            stepwise_dirs: Vec::new(),
            created_dirs: Vec::new(),
        });
        for name in ["kept", "copied", "bad"] {
            op.size_map
                .insert(PathBuf::from(format!("D:/src/{name}")), 1);
        }
        c.active_ops.push(op);
        let RetryOffer {
            files,
            total_failed: failed,
            ..
        } = c.retry_files(43).unwrap();
        assert_eq!(failed, 3);
        assert_eq!(
            files.iter().map(|f| f.source.clone()).collect::<Vec<_>>(),
            vec![PathBuf::from("D:/src/bad")]
        );
    }

    /// Copia real de una carpeta con un junction: devuelve el controlador con la op terminada
    /// (id 77), la carpeta de origen y el resumen del motor. `None` si no se pudo crear el enlace.
    fn copy_with_junction(tmp: &Path) -> Option<(OpsCtrl, PathBuf)> {
        let src = tmp.join("proyecto");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a.txt"), b"a").unwrap();
        std::fs::write(src.join("b.txt"), b"b").unwrap();
        let target = tmp.join("destino-del-enlace");
        std::fs::create_dir(&target).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(src.join("enlace"))
            .arg(&target)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !made {
            return None;
        }
        let dst = tmp.join("dst");
        std::fs::create_dir(&dst).unwrap();
        let req = naygo_core::ops::transfer(false, vec![src.clone()], dst);
        let plan = naygo_core::ops::plan(&req).unwrap();
        let token = CancellationToken::new();
        let (tx, _rx) = std::sync::mpsc::channel();
        let (_ctx, crx) = std::sync::mpsc::channel();
        let summary =
            naygo_core::ops::run_plan(&plan, &req.kind, req.conflict, &token, &tx, &crx, None);
        assert_eq!(summary.count_failed(), 1, "{summary:?}");
        let mut op = fake_active_op(77);
        op.rx = None;
        op.size_map = size_map_of(&plan);
        op.request = Some(req);
        op.summary = Some(summary);
        let mut c = OpsCtrl::new(tmp.join("cfg"));
        c.active_ops.push(op);
        Some((c, src))
    }

    #[cfg(windows)]
    #[test]
    fn retry_files_excluye_pasos_de_enlace_fallidos() {
        let tmp = tempfile::tempdir().unwrap();
        let Some((c, _src)) = copy_with_junction(tmp.path()) else {
            return;
        };
        assert!(
            c.retry_files(77).is_none(),
            "un enlace no copiado no es reintentable"
        );
    }

    /// Un fallo de enlace no envenena "Reintentar": el fallo reintentable de la misma op (aquí,
    /// un archivo bloqueado simulado) se sigue ofreciendo y la revisión lo acepta.
    #[cfg(windows)]
    #[test]
    fn retry_con_fallo_de_enlace_y_fallo_reintentable_ofrece_el_segundo() {
        let tmp = tempfile::tempdir().unwrap();
        let Some((mut c, src)) = copy_with_junction(tmp.path()) else {
            return;
        };
        let locked = src.join("b.txt");
        let summary = c.active_ops[0].summary.as_mut().unwrap();
        let item = summary
            .items
            .iter_mut()
            .find(|i| i.src.as_deref() == Some(locked.as_path()))
            .unwrap();
        std::fs::remove_file(&item.dest).unwrap();
        item.outcome = OpOutcome::Failed("El proceso no tiene acceso al archivo.".into());

        let RetryOffer {
            files,
            total_failed: failed,
            ..
        } = c.retry_files(77).expect("queda un fallo reintentable");
        assert_eq!(failed, 2);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].source, locked);
        let review = naygo_core::ops::retry::review(files, &CancellationToken::new());
        assert!(review.is_ok(), "{review:?}");
    }

    #[test]
    fn cancelar_por_id_afecta_la_op_correcta_tras_reordenar() {
        // El bug original: los botones del panel resolvían la op por su POSICIÓN en `active_ops`.
        // Si el vector se reordena entre el render y el clic (poda de terminadas, avance de la
        // cola), cancelar la op N cancelaba otra transferencia real. Con id estable, el clic
        // siempre va a la op correcta.
        let mut c = OpsCtrl::new(std::env::temp_dir());
        // Tres ops con ids 10, 20, 30 en las posiciones 0, 1, 2.
        c.active_ops.push(fake_active_op(10));
        c.active_ops.push(fake_active_op(20));
        c.active_ops.push(fake_active_op(30));
        // Clonar los tokens (comparten estado por Arc) para verificar después del reordenamiento.
        let tok10 = c.active_ops[0].token.clone();
        let tok20 = c.active_ops[1].token.clone();
        let tok30 = c.active_ops[2].token.clone();

        // Reordenar: quitar la primera (como hace `prune_finished`/`pump_ops`). Ahora la op 20
        // está en la posición 0 y la 30 en la 1. Un índice posicional viejo apuntaría mal.
        c.active_ops.remove(0);
        assert_eq!(c.active_ops[0].id, 20);
        assert_eq!(c.active_ops[1].id, 30);

        // Cancelar la op 30 POR ID: debe cancelar la 30 y solo la 30.
        c.cancel_op(30);
        assert!(tok30.is_cancelled(), "cancela la op 30 (la pedida)");
        assert!(
            !tok20.is_cancelled(),
            "NO toca la op 20 (vecina tras reordenar)"
        );
        assert!(
            !tok10.is_cancelled(),
            "NO toca la op 10 (ya quitada del vector)"
        );

        // Pausar la op 20 POR ID: debe pausar la 20 y solo la 20.
        c.pause_op(20);
        assert!(tok20.is_paused(), "pausa la op 20 (la pedida)");
        assert!(!tok30.is_paused(), "NO pausa la op 30");

        // Reanudar la op 20 POR ID.
        c.resume_op(20);
        assert!(!tok20.is_paused(), "reanuda la op 20");
    }

    #[test]
    fn cancelar_id_inexistente_no_hace_nada() {
        // Un id que ya no existe (op terminada y podada) es un no-op silencioso, sin pánico.
        let mut c = OpsCtrl::new(std::env::temp_dir());
        c.active_ops.push(fake_active_op(7));
        let tok = c.active_ops[0].token.clone();
        c.cancel_op(999);
        assert!(
            !tok.is_cancelled(),
            "un id desconocido no cancela ninguna op"
        );
    }

    #[test]
    fn resolve_conflict_por_id_va_a_la_op_correcta_tras_reordenar() {
        // El conflicto guarda el id estable de la op en el modal; resolverlo debe mandar la
        // decisión a ESA op aunque el vector se haya reordenado mientras el modal estaba abierto.
        let mut c = OpsCtrl::new(std::env::temp_dir());
        let mut op_a = fake_active_op(100);
        let mut op_b = fake_active_op(200);
        // Ambas esperan decisión; capturar el receptor de la decisión de cada una.
        let (tx_a, rx_a) = std::sync::mpsc::channel::<ConflictDecision>();
        let (tx_b, rx_b) = std::sync::mpsc::channel::<ConflictDecision>();
        op_a.conflict_tx = tx_a;
        op_b.conflict_tx = tx_b;
        op_a.awaiting_conflict = None;
        op_b.awaiting_conflict = None;
        c.active_ops.push(op_a);
        c.active_ops.push(op_b);

        // Reordenar: quitar la primera. La op 200 queda en la posición 0.
        c.active_ops.remove(0);
        assert_eq!(c.active_ops[0].id, 200);

        // Resolver el conflicto de la op 200 POR ID.
        c.resolve_conflict(200, ConflictAction::Overwrite, false);
        // La op 200 recibió su decisión; la 100 (ya quitada) no recibió nada por su canal.
        assert!(rx_b.try_recv().is_ok(), "la op 200 recibe la decisión");
        assert!(
            rx_a.try_recv().is_err(),
            "la op 100 NO recibe decisión ajena"
        );
    }

    #[test]
    fn cancel_conflict_cancela_el_token_sin_decidir() {
        // Cancelar toda la operación desde el modal de conflicto: el token de ESA op queda
        // cancelado (el worker bloqueado en `recv_timeout` lo verá y abortará), el conflicto
        // pendiente se limpia y el modal se cierra. Crucial: NO se envía ninguna `ConflictDecision`
        // por el canal (cancelar ≠ decidir el choque).
        let mut c = OpsCtrl::new(std::env::temp_dir());
        let mut op = fake_active_op(42);
        let (tx, rx) = std::sync::mpsc::channel::<ConflictDecision>();
        op.conflict_tx = tx;
        op.awaiting_conflict = Some(ConflictPrompt::from_paths(
            PathBuf::from("C:/dst/a.txt"),
            PathBuf::from("C:/src/a.txt"),
        ));
        let token = op.token.clone();
        c.active_ops.push(op);
        // El modal de conflicto está abierto apuntando a esta op.
        c.pending_dialog = Some(OpDialog::Conflict {
            op_id: 42,
            prompt: ConflictPrompt::from_paths(
                PathBuf::from("C:/dst/a.txt"),
                PathBuf::from("C:/src/a.txt"),
            ),
        });

        c.cancel_conflict(42);

        assert!(token.is_cancelled(), "el token de la op quedó cancelado");
        assert!(
            c.active_ops[0].awaiting_conflict.is_none(),
            "el conflicto pendiente se limpió"
        );
        assert!(c.pending_dialog.is_none(), "el modal se cerró");
        assert!(
            rx.try_recv().is_err(),
            "NO se envió ninguna decisión por el canal (cancelar no decide el choque)"
        );
    }

    #[test]
    fn cancel_conflict_id_inexistente_solo_cierra_el_modal() {
        // Un id que ya no existe (op terminada/podada) no debe entrar en pánico: solo cierra el
        // modal sin tocar otras ops.
        let mut c = OpsCtrl::new(std::env::temp_dir());
        c.active_ops.push(fake_active_op(7));
        let tok = c.active_ops[0].token.clone();
        c.pending_dialog = Some(OpDialog::Conflict {
            op_id: 999,
            prompt: ConflictPrompt::from_paths(
                PathBuf::from("C:/x/a.txt"),
                PathBuf::from("C:/y/a.txt"),
            ),
        });
        c.cancel_conflict(999);
        assert!(!tok.is_cancelled(), "no toca la op 7 (id distinto)");
        assert!(c.pending_dialog.is_none(), "igual cierra el modal");
    }

    /// Arma un OpsCtrl con UNA op (id 42) detenida en un conflicto cuyo destino `dst/a.txt` YA
    /// existe en disco (para que `dedup_name` sugiera "a (2).txt"). Devuelve (ctrl, rx_decisión,
    /// tempdir). El tempdir se conserva vivo para que las rutas existan durante el test.
    fn ctrl_en_conflicto_de_archivo() -> (
        OpsCtrl,
        std::sync::mpsc::Receiver<ConflictDecision>,
        tempfile::TempDir,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let existing = dst.join("a.txt");
        std::fs::write(&existing, b"VIEJO").unwrap();
        let incoming = tmp.path().join("a.txt");
        std::fs::write(&incoming, b"NUEVO").unwrap();

        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        let mut op = fake_active_op(42);
        let (tx, rx) = std::sync::mpsc::channel::<ConflictDecision>();
        op.conflict_tx = tx;
        op.awaiting_conflict = Some(ConflictPrompt::from_paths(
            existing.clone(),
            incoming.clone(),
        ));
        c.active_ops.push(op);
        c.pending_dialog = Some(OpDialog::Conflict {
            op_id: 42,
            prompt: ConflictPrompt::from_paths(existing, incoming),
        });
        (c, rx, tmp)
    }

    #[test]
    fn begin_conflict_rename_abre_modal_de_nombre_con_sugerencia() {
        // "Renombrar" abre el modal de NOMBRE (kind 3) con un candidato "(2)", en modo
        // ConflictRename ligado a la op. El candidato no consulta disco; el motor lo revalida.
        let (mut c, _rx, _tmp) = ctrl_en_conflicto_de_archivo();
        c.begin_conflict_rename(42);
        match &c.pending_dialog {
            Some(OpDialog::NameInput { purpose, buf, .. }) => {
                assert_eq!(
                    *purpose,
                    NamePurpose::ConflictRename {
                        op_id: 42,
                        display: "a.txt".to_string()
                    }
                );
                assert_eq!(buf, "a (2).txt", "sugiere un nombre inicial editable");
            }
            other => panic!("esperaba el modal de nombre, hay {other:?}"),
        }
        // El VM expone el nombre original para el título traducido.
        assert_eq!(c.dialog_vm().name_conflict_for, "a.txt");
        assert_eq!(c.dialog_vm().kind, 3);
    }

    #[test]
    fn sugerencia_rename_es_sintactica_y_preserva_extension() {
        assert_eq!(
            conflict_rename_suggestion(Path::new("C:/dest/a.tar.gz")),
            PathBuf::from("C:/dest/a.tar (2).gz")
        );
        assert_eq!(
            conflict_rename_suggestion(Path::new("C:/dest/README")),
            PathBuf::from("C:/dest/README (2)")
        );
    }

    #[test]
    fn name_confirm_en_conflict_rename_envia_rename_to() {
        // Al confirmar el modal de nombre en modo ConflictRename, el motor recibe una
        // ConflictDecision con RenameTo(nombre escrito) y apply_all=false.
        let (mut c, rx, _tmp) = ctrl_en_conflicto_de_archivo();
        c.begin_conflict_rename(42);
        // El usuario edita el nombre sugerido.
        c.name_changed("elegido.txt".to_string());
        let started = c.name_confirm("Comprimir");
        assert!(started, "name_confirm devuelve true (la op se reanuda)");
        let got = rx.try_recv().expect("el motor recibe la decisión");
        assert_eq!(
            got,
            ConflictDecision {
                action: ConflictAction::RenameTo("elegido.txt".to_string()),
                apply_all: false,
            }
        );
        assert!(c.pending_dialog.is_none(), "el modal se cierra");
        assert!(
            c.active_ops[0].awaiting_conflict.is_none(),
            "el conflicto pendiente se limpió al resolver"
        );
    }

    #[test]
    fn cancelar_modal_de_nombre_reabre_el_conflicto() {
        // Cancelar el modal de nombre (ConflictRename) NO deja la op colgada: reabre el modal de
        // conflicto (el motor sigue esperando la decisión).
        let (mut c, rx, _tmp) = ctrl_en_conflicto_de_archivo();
        c.begin_conflict_rename(42);
        assert!(matches!(c.pending_dialog, Some(OpDialog::NameInput { .. })));
        c.dialog_cancel();
        match &c.pending_dialog {
            Some(OpDialog::Conflict { op_id, .. }) => assert_eq!(*op_id, 42),
            other => panic!("esperaba reabrir el conflicto, hay {other:?}"),
        }
        // No se mandó ninguna decisión al motor (sigue esperando).
        assert!(
            rx.try_recv().is_err(),
            "no se decidió el choque al cancelar"
        );
    }

    #[test]
    fn dialog_vm_de_conflicto_trae_los_dos_lados_comparados() {
        // El VM del conflicto (kind 2) expone nombre/tamaño/tipo de AMBOS lados (existente | nuevo)
        // para la comparación lado a lado. El existente tiene 5 bytes ("VIEJO") y el nuevo también
        // ("NUEVO"); ambos son .txt → extensión "TXT".
        let (c, _rx, _tmp) = ctrl_en_conflicto_de_archivo();
        let vm = c.dialog_vm();
        assert_eq!(vm.kind, 2);
        assert_eq!(vm.existing_name, "a.txt");
        assert_eq!(vm.incoming_name, "a.txt");
        assert_eq!(vm.existing_ext, "TXT");
        assert_eq!(vm.incoming_ext, "TXT");
        assert!(!vm.existing_is_dir && !vm.incoming_is_dir);
        // Tamaños formateados no vacíos ni "—" (son archivos reales con bytes).
        assert!(!vm.existing_size.is_empty() && vm.existing_size != "—");
        assert!(!vm.incoming_size.is_empty() && vm.incoming_size != "—");
        // Las fechas se leyeron del disco (no "—").
        assert_ne!(vm.existing_date, "—");
        assert_ne!(vm.incoming_date, "—");
    }

    #[test]
    fn dialog_vm_de_copia_ofrece_opciones_avanzadas() {
        let (mut c, _rx, _tmp) = ctrl_en_conflicto_de_archivo();
        assert!(c.dialog_vm().conflict_advanced, "copiar cumple Renombrar…");
        c.active_ops[0].plan_kind = OpKind::Extract;
        let vm = c.dialog_vm();
        assert_eq!(vm.op_kind, 4);
        assert!(!vm.conflict_advanced, "extraer no cumple Renombrar…");
    }

    #[test]
    fn conflicto_de_extraccion_muestra_la_entrada_del_zip() {
        // El lado "nuevo" del diálogo debe ser la ENTRADA del zip (10 bytes), no el archivo
        // existente comparado consigo mismo (3 bytes). Y solo ofrece lo que la extracción cumple.
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("in.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut z = zip::ZipWriter::new(f);
            z.start_file("dato.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut z, b"0123456789").unwrap();
            z.finish().unwrap();
        }
        let dest = tmp.path().join("destino");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("dato.txt"), b"mio").unwrap();
        let req = OpRequest {
            kind: OpKind::Extract,
            sources: vec![zip_path],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Ask,
            guards: Vec::new(),
        };
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(req, "Extraer".into(), true);
        let mut vm = None;
        for _ in 0..4000 {
            c.pump_ops();
            if let Some(OpDialog::Conflict { op_id, .. }) = c.pending_dialog.clone() {
                vm = Some(c.dialog_vm());
                c.resolve_conflict(op_id, ConflictAction::Skip, false);
            }
            if c.active_ops.iter().all(|o| o.summary.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let vm = vm.expect("se abrió el diálogo de conflicto");
        // El texto que pinta el diálogo para este código lo comprueba
        // `tests/conflict_headline.rs` (4 → «Extraer — «dato.txt» — …»).
        assert_eq!(
            vm.op_kind,
            op_kind_code(&OpKind::Extract),
            "el encabezado usa el verbo de extraer"
        );
        assert!(!vm.conflict_advanced);
        assert_eq!(vm.incoming_name, "dato.txt");
        assert_ne!(vm.incoming_size, vm.existing_size, "lados distintos");
        assert_eq!(
            vm.incoming_size,
            naygo_core::format::format_size(10, naygo_core::format::SizeFormat::Auto)
        );
        assert_eq!(std::fs::read(dest.join("dato.txt")).unwrap(), b"mio");
    }

    #[test]
    fn resolve_conflict_reenvia_rename_existing_al_motor() {
        // "Renombrar el existente" (RenameExisting) llega al motor por el canal con la op correcta.
        let (mut c, rx, _tmp) = ctrl_en_conflicto_de_archivo();
        c.resolve_conflict(42, ConflictAction::RenameExisting, false);
        let got = rx.try_recv().expect("el motor recibe la decisión");
        assert_eq!(
            got,
            ConflictDecision {
                action: ConflictAction::RenameExisting,
                apply_all: false,
            }
        );
        assert!(c.pending_dialog.is_none());
        assert!(c.active_ops[0].awaiting_conflict.is_none());
    }

    #[test]
    fn resolve_conflict_reenvia_skip_identical_con_aplicar_a_todos() {
        // "Saltar idénticos" como política: se manda con apply_all=true.
        let (mut c, rx, _tmp) = ctrl_en_conflicto_de_archivo();
        c.resolve_conflict(42, ConflictAction::SkipIdentical, true);
        let got = rx.try_recv().expect("el motor recibe la decisión");
        assert_eq!(
            got,
            ConflictDecision {
                action: ConflictAction::SkipIdentical,
                apply_all: true,
            }
        );
    }

    #[test]
    fn id_estable_se_conserva_al_avanzar_la_cola() {
        // En modo cola, la 2ª op queda como placeholder con un id. Al terminar la 1ª y avanzar
        // la cola (`pump_ops` la respawnea), el placeholder debe CONSERVAR su id: el usuario que
        // la veía en cola la sigue refiriendo con el mismo id en el panel.
        let tmp = tempfile::tempdir().unwrap();
        for n in ["a.txt", "b.txt"] {
            std::fs::write(tmp.path().join(n), b"x").unwrap();
        }
        let d1 = tmp.path().join("d1");
        let d2 = tmp.path().join("d2");
        std::fs::create_dir(&d1).unwrap();
        std::fs::create_dir(&d2).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.ops_mode = OpsMode::Queue;
        c.start_op(
            naygo_core::ops::transfer(false, vec![tmp.path().join("a.txt")], d1.clone()),
            "Copiar a".into(),
            false,
        );
        c.start_op(
            naygo_core::ops::transfer(false, vec![tmp.path().join("b.txt")], d2.clone()),
            "Copiar b".into(),
            false,
        );
        // El id del placeholder en cola (la op que aún no arrancó).
        let queued_id = c
            .active_ops
            .iter()
            .find(|o| !o.started)
            .map(|o| o.id)
            .expect("hay una op en cola");
        drain(&mut c);
        // Tras avanzar la cola, debe seguir existiendo una op con ESE mismo id (la que arrancó).
        assert!(
            c.active_ops.iter().any(|o| o.id == queued_id),
            "el id del placeholder se conserva al respawnear desde la cola"
        );
        assert!(d2.join("b.txt").exists(), "la 2ª op se completó");
    }

    // --- PUNTO 2: detalle de QUÉ archivos se movieron/copiaron ---

    /// Copia `n` archivos a `dst` y drena hasta terminar. Devuelve el OpsCtrl ya con el summary y
    /// el id de la op. Cada archivo es `f{i}.txt`.
    fn copia_n_archivos(n: usize) -> (tempfile::TempDir, OpsCtrl, u64) {
        let tmp = tempfile::tempdir().unwrap();
        let mut sources = Vec::new();
        for i in 0..n {
            let f = tmp.path().join(format!("f{i}.txt"));
            std::fs::write(&f, b"x").unwrap();
            sources.push(f);
        }
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(
            naygo_core::ops::transfer(false, sources, dst),
            "Copiar".into(),
            true,
        );
        drain(&mut c);
        let id = c.active_ops[0].id;
        (tmp, c, id)
    }

    #[test]
    fn op_de_2_archivos_pone_nombres_inline_sin_lista() {
        // Una op que copió 2 archivos → la fila de historial lleva los 2 nombres inline y NO ofrece
        // "Ver archivos" (caben en la fila).
        let (_tmp, c, _id) = copia_n_archivos(2);
        let row = c
            .op_rows(naygo_core::format::DateFormat::default(), &status_texts())
            .into_iter()
            .find(|r| r.kind == 2)
            .expect("hay una fila de historial");
        assert!(!row.has_file_list, "2 archivos NO ofrecen 'Ver archivos'");
        assert_eq!(row.files_done_count, 2);
        // Ambos nombres aparecen inline (el orden lo fija el plan, así que solo chequeamos presencia).
        assert!(
            row.files_summary.contains("f0.txt") && row.files_summary.contains("f1.txt"),
            "los 2 nombres van inline, vino: {}",
            row.files_summary
        );
    }

    #[test]
    fn op_de_muchos_archivos_ofrece_ver_archivos_y_lista_completa() {
        // Una op que copió 5 archivos → la fila NO pone nombres inline pero SÍ ofrece "Ver
        // archivos", y `op_file_list` devuelve los 5 con estado Done.
        let (_tmp, c, id) = copia_n_archivos(5);
        let row = c
            .op_rows(naygo_core::format::DateFormat::default(), &status_texts())
            .into_iter()
            .find(|r| r.kind == 2)
            .expect("hay una fila de historial");
        assert!(row.has_file_list, "5 archivos ofrecen 'Ver archivos'");
        assert_eq!(row.files_done_count, 5);
        assert!(
            row.files_summary.is_empty(),
            "con muchos no se ponen nombres inline"
        );
        let list = c.op_file_list(id);
        assert_eq!(list.len(), 5, "la lista trae los 5 archivos");
        assert!(
            list.iter().all(|e| e.status == 0),
            "todos quedaron Done (status 0)"
        );
        let names: Vec<&str> = list.iter().map(|e| e.name.as_str()).collect();
        for i in 0..5 {
            assert!(
                names.contains(&format!("f{i}.txt").as_str()),
                "falta f{i}.txt en la lista"
            );
        }
    }

    #[test]
    fn file_summary_of_clasifica_por_cantidad() {
        use naygo_core::ops::OpOutcome;
        let mk = |items: Vec<(&str, OpOutcome)>| OpSummary {
            items: items
                .into_iter()
                .map(|(s, o)| naygo_core::ops::OpItem::new(PathBuf::from(s), o, None))
                .collect(),
            bytes_done: 0,
            elapsed_secs: 0.0,
            stepwise_dirs: Vec::new(),
            created_dirs: Vec::new(),
        };
        // 0 Done → sin detalle.
        let (s, has, n) = file_summary_of(&mk(vec![("D:/a.txt", OpOutcome::Skipped)]));
        assert!(s.is_empty() && !has && n == 0);
        // 1 Done → nombre inline.
        let (s, has, n) = file_summary_of(&mk(vec![("D:/a.txt", OpOutcome::Done)]));
        assert_eq!((s.as_str(), has, n), ("a.txt", false, 1));
        // 2 Done → ambos inline.
        let (s, has, n) = file_summary_of(&mk(vec![
            ("D:/a.txt", OpOutcome::Done),
            ("D:/b.txt", OpOutcome::Done),
        ]));
        assert_eq!((s.as_str(), has, n), ("a.txt, b.txt", false, 2));
        // 3 Done → sin inline, ofrece lista.
        let (s, has, n) = file_summary_of(&mk(vec![
            ("D:/a.txt", OpOutcome::Done),
            ("D:/b.txt", OpOutcome::Done),
            ("D:/c.txt", OpOutcome::Done),
        ]));
        assert!(s.is_empty() && has && n == 3);
    }

    #[test]
    fn historial_se_presenta_nuevos_arriba_sin_tocar_curso() {
        // El historial (kind==2) debe salir con la op terminada MÁS RECIENTE primero, ordenada por
        // su `finished_epoch_secs`. Las ops en curso (kind==0) NO se reordenan ni se mezclan.
        let mut c = OpsCtrl::new(std::env::temp_dir());

        // Tres ops TERMINADAS con timestamps de fin desordenados (100, 300, 200) y, entremedio, una
        // op EN CURSO (sin summary). Los ids se asignan crecientes para distinguirlas.
        let mk_done = |id: u64, ts: u64| {
            let mut op = fake_active_op(id);
            op.rx = None; // sin canal => terminada (junto con el summary)
            op.summary = Some(OpSummary {
                items: vec![],
                bytes_done: 0,
                elapsed_secs: 0.0,
                stepwise_dirs: Vec::new(),
                created_dirs: Vec::new(),
            });
            op.finished_epoch_secs = Some(ts);
            op
        };
        c.active_ops.push(mk_done(1, 100));
        c.active_ops.push(fake_active_op(2)); // en curso (kind==0)
        c.active_ops.push(mk_done(3, 300));
        c.active_ops.push(mk_done(4, 200));

        let rows = c.op_rows(naygo_core::format::DateFormat::default(), &status_texts());
        // La fila en curso (id 2) sigue presente y con kind==0.
        let running: Vec<i32> = rows
            .iter()
            .filter(|r| r.kind == 0)
            .map(|r| r.index)
            .collect();
        assert_eq!(
            running,
            vec![2],
            "la op en curso no se reordena ni desaparece"
        );
        // El historial sale por recencia: 300 (id 3), 200 (id 4), 100 (id 1).
        let history: Vec<i32> = rows
            .iter()
            .filter(|r| r.kind == 2)
            .map(|r| r.index)
            .collect();
        assert_eq!(
            history,
            vec![3, 4, 1],
            "el historial se presenta de la más reciente a la más antigua"
        );
    }

    #[test]
    fn op_file_list_marca_saltados_y_fallidos() {
        use naygo_core::ops::{OpItem, OpOutcome, OpSummary};
        // Inyectamos una op terminada a mano con un mix de outcomes y verificamos el mapeo de estado.
        let mut c = OpsCtrl::new(std::env::temp_dir());
        c.start_op(
            naygo_core::ops::create(std::env::temp_dir(), "z".into(), true),
            "x".into(),
            false,
        );
        // Reemplazamos el summary de la (única) op por uno controlado.
        let id = c.active_ops[0].id;
        c.active_ops[0].summary = Some(OpSummary {
            items: vec![
                OpItem::new(PathBuf::from("D:/dst/ok.txt"), OpOutcome::Done, None),
                OpItem::new(PathBuf::from("D:/dst/salt.txt"), OpOutcome::Skipped, None),
                OpItem::new(
                    PathBuf::from("D:/dst/mal.txt"),
                    OpOutcome::Failed("permiso".into()),
                    None,
                ),
            ],
            bytes_done: 0,
            elapsed_secs: 0.0,
            stepwise_dirs: Vec::new(),
            created_dirs: Vec::new(),
        });
        let list = c.op_file_list(id);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].status, 0); // Done
        assert_eq!(list[1].status, 1); // Skipped
        assert_eq!(list[2].status, 2); // Failed
        assert_eq!(list[2].detail, "permiso");
    }

    #[test]
    fn op_file_list_da_rutas_relativas_y_contexto() {
        // PUNTO 3: copiar una carpeta con un archivo ANIDADO → la lista del popup muestra la ruta
        // RELATIVA al destino (no solo el nombre) + el tamaño, y `op_file_context` trae el tipo
        // (Copiar), las carpetas origen/destino y las estadísticas.
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("proyecto");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("sub").join("config.txt"), vec![0u8; 2048]).unwrap();
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.start_op(
            naygo_core::ops::transfer(false, vec![src.clone()], dst.clone()),
            "Copiar".into(),
            true,
        );
        drain(&mut c);
        let id = c.active_ops[0].id;
        // La copia aterrizó: el archivo anidado existe en el destino.
        assert!(dst.join("proyecto/sub/config.txt").exists());
        let list = c.op_file_list(id);
        // La fila del archivo trae la ruta RELATIVA al destino (con separador /), no solo el nombre.
        let cfg = list
            .iter()
            .find(|e| e.name == "config.txt")
            .expect("config.txt está en la lista");
        assert_eq!(
            cfg.rel_path, "proyecto/sub/config.txt",
            "la ruta es relativa al destino, no solo el nombre"
        );
        assert!(!cfg.size.is_empty(), "trae el tamaño formateado");
        assert_eq!(cfg.status, 0, "se concretó (Done)");

        // Contexto del encabezado: tipo Copiar (0), origen = carpeta que contiene `src`, destino =
        // `dst`, y al menos un archivo hecho.
        let ctx = c.op_file_context(id);
        assert_eq!(ctx.kind, 0, "Copiar");
        assert_eq!(ctx.dest, dst.display().to_string());
        assert_eq!(ctx.origin, tmp.path().display().to_string());
        assert!(ctx.done >= 1, "al menos un archivo hecho");
        assert_eq!(ctx.failed, 0);
        assert!(!ctx.total_size.is_empty(), "tamaño total formateado");
    }

    #[test]
    fn op_file_list_toma_el_tamano_del_plan_sin_tocar_el_disco() {
        use naygo_core::ops::{OpItem, OpOutcome, OpSummary};
        // El tamaño de un ítem Done se lee del `size_map` (origen → bytes, que el plan ya
        // conocía al copiar), NO de un `fs::metadata`: aquí el archivo destino NO existe en
        // disco y aun así la fila muestra el tamaño.
        let mut c = OpsCtrl::new(std::env::temp_dir());
        let src = PathBuf::from("Z:/no/existe/origen.bin");
        let mut op = fake_active_op(42);
        op.summary = Some(OpSummary {
            items: vec![OpItem::new(
                PathBuf::from("Z:/no/existe/destino.bin"),
                OpOutcome::Done,
                Some(src.clone()),
            )],
            bytes_done: 4096,
            elapsed_secs: 0.0,
            stepwise_dirs: Vec::new(),
            created_dirs: Vec::new(),
        });
        op.size_map.insert(src, 4096);
        c.active_ops.push(op);
        let list = c.op_file_list(42);
        assert_eq!(list.len(), 1);
        assert!(
            !list[0].size.is_empty(),
            "el tamaño viene del plan, no del disco (la ruta no existe)"
        );
        // Un ítem sin entrada en el mapa (p. ej. op de zip, sin plan) queda sin tamaño.
        let mut op2 = fake_active_op(43);
        op2.summary = Some(OpSummary {
            items: vec![OpItem::new(
                PathBuf::from("Z:/no/existe/otro.bin"),
                OpOutcome::Done,
                None,
            )],
            bytes_done: 0,
            elapsed_secs: 0.0,
            stepwise_dirs: Vec::new(),
            created_dirs: Vec::new(),
        });
        c.active_ops.push(op2);
        let list2 = c.op_file_list(43);
        assert!(list2[0].size.is_empty(), "sin plan no hay tamaño");
    }

    #[test]
    fn size_map_of_solo_archivos_indexados_por_origen() {
        let plan = OpPlan {
            steps: vec![
                naygo_core::ops::OpStep {
                    from: Some(PathBuf::from("D:/src/a.txt")),
                    to: PathBuf::from("D:/dst/a.txt"),
                    bytes: 10,
                    is_dir: false,
                    planned_failure: None,
                },
                naygo_core::ops::OpStep {
                    from: Some(PathBuf::from("D:/src/sub")),
                    to: PathBuf::from("D:/dst/sub"),
                    bytes: 0,
                    is_dir: true,
                    planned_failure: None,
                },
                naygo_core::ops::OpStep {
                    from: None,
                    to: PathBuf::from("D:/dst/unknown"),
                    bytes: 0,
                    is_dir: true,
                    planned_failure: None,
                },
            ],
            total_bytes: 10,
            total_files: 1,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        };
        let map = size_map_of(&plan);
        assert_eq!(map.get(Path::new("D:/src/a.txt")), Some(&10));
        assert_eq!(map.len(), 1, "las carpetas no entran al mapa");
        assert_eq!(
            directory_sources_of(&plan),
            HashSet::from([PathBuf::from("D:/src/sub")])
        );
    }

    /// Un paso que la planificación ya dio por fallido (stat de un hijo que no se pudo leer)
    /// no entra al mapa: así nunca se ofrece en "Reintentar", que solo acepta archivos.
    #[test]
    fn size_map_of_excluye_los_pasos_fallidos_planificados() {
        let step = |name: &str, planned_failure: Option<&str>| naygo_core::ops::OpStep {
            from: Some(PathBuf::from(format!("D:/src/{name}"))),
            to: PathBuf::from(format!("D:/dst/{name}")),
            bytes: 0,
            is_dir: false,
            planned_failure: planned_failure.map(str::to_owned),
        };
        let plan = OpPlan {
            steps: vec![
                step("ok.txt", None),
                step("ilegible", Some("acceso denegado")),
            ],
            total_bytes: 0,
            total_files: 2,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        };
        let map = size_map_of(&plan);
        assert!(map.contains_key(Path::new("D:/src/ok.txt")));
        assert!(!map.contains_key(Path::new("D:/src/ilegible")));
        assert_eq!(map.len(), 1);
    }

    #[test]
    fn pegar_escribe_en_worker_y_reporta_el_fallo() {
        // Éxito: el worker escribe el archivo y el drenaje no deja error pendiente.
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("pegado.png");
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.spawn_paste_write(dest.clone(), vec![1, 2, 3]);
        assert!(c.paste_write_rx.is_some(), "worker en vuelo");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while c.paste_write_rx.is_some() {
            c.pump_ops();
            assert!(std::time::Instant::now() < deadline, "timeout");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(std::fs::read(&dest).unwrap(), vec![1, 2, 3]);
        assert!(c.take_paste_error().is_none(), "sin error que anunciar");

        // Fallo: escribir bajo una ruta imposible deja el error pendiente para el toast
        // (antes se tragaba en silencio).
        let imposible = tmp.path().join("no_existe/sub/pegado.png");
        c.spawn_paste_write(imposible.clone(), vec![9]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while c.paste_write_rx.is_some() {
            c.pump_ops();
            assert!(std::time::Instant::now() < deadline, "timeout");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let (path, err) = c.take_paste_error().expect("el fallo se reporta");
        assert_eq!(path, imposible);
        assert!(!err.is_empty());
    }

    #[test]
    fn historial_portapapeles_deduplica_limita_y_abre_selector() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());

        for index in 0..12 {
            c.remember_clipboard(&[PathBuf::from(format!("C:/src/{index}.txt"))], false);
        }
        assert_eq!(c.clipboard_history().len(), 10);
        assert_eq!(
            c.clipboard_history()[0].paths,
            vec![PathBuf::from("C:/src/11.txt")]
        );

        let repeated = vec![PathBuf::from("C:/src/5.txt")];
        c.remember_clipboard(&repeated, false);
        assert_eq!(c.clipboard_history().len(), 10);
        assert_eq!(c.clipboard_history()[0].paths, repeated);

        assert!(c.open_clipboard_history());
        assert_eq!(c.dialog_vm().kind, 7);
        let chosen = c.take_clipboard_history_entry(0).expect("entrada elegida");
        assert_eq!(chosen.paths, vec![PathBuf::from("C:/src/5.txt")]);
        assert!(c.pending_dialog.is_none());
    }
}
