// Naygo — journal en disco de operaciones para retomar tras un crash (puro + FS).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Persiste el estado de una operación larga en `<config_dir>/ops-journal/<id>.json`
//! a medida que avanza (throttle, best-effort). Al arrancar, `scan` detecta las
//! interrumpidas y `resume_plan` poda el plan a lo pendiente revalidando que los
//! orígenes no cambiaron. El motor de ops-A se reutiliza tal cual.

use super::{ConflictPolicy, OpKind, OpPlan, OpStep};
use crate::cancel::CancellationToken;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Huella de un archivo de origen al planificar, para revalidar al retomar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileFingerprint {
    pub len: u64,
    /// Segundos epoch de la fecha de modificación; 0 si no disponible.
    pub mtime_secs: u64,
}

impl FileFingerprint {
    /// Lee la huella de `path`; la de un enlace roto es la del enlace mismo. `None` si no se puede leer
    /// la metadata (origen ausente).
    pub fn of(path: &Path) -> Option<FileFingerprint> {
        let meta = std::fs::metadata(path)
            .or_else(|_| std::fs::symlink_metadata(path))
            .ok()?;
        let len = meta.len();
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Some(FileFingerprint { len, mtime_secs })
    }
}

/// Estado persistido de una operación en curso.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpJournal {
    pub id: String,
    pub kind: OpKind,
    pub conflict: ConflictPolicy,
    pub plan: OpPlan,
    /// Cantidad de pasos completados: los índices `< done_through` ya están hechos.
    pub done_through: usize,
    /// Huella del origen por paso (alineado por índice). `None` para pasos sin `from`
    /// (crear) o cuando no se pudo leer la metadata al planificar.
    pub source_fingerprints: Vec<Option<FileFingerprint>>,
    /// Archivos que el usuario saltó con «Saltar», como (origen, destino) del plan: al retomar no se
    /// vuelven a copiar, aunque queden después del último paso resuelto. Son rutas y no índices
    /// porque [`JournalWriter::retire_published_tree`] renumera los pasos; y van las dos porque
    /// dos orígenes del mismo nombre comparten el destino planificado.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_by_user: Vec<(Option<PathBuf>, PathBuf)>,
}

impl OpJournal {
    /// Crea un journal nuevo (done_through=0), calculando la huella de cada origen. Consulta el
    /// disco una vez por paso: no llamar desde el hilo de UI (ver [`JournalSeed`]).
    pub fn new(id: String, kind: OpKind, conflict: ConflictPolicy, plan: OpPlan) -> OpJournal {
        let source_fingerprints = plan.steps.iter().map(source_fingerprint).collect();
        Self::with_fingerprints(id, kind, conflict, plan, source_fingerprints)
    }

    fn with_fingerprints(
        id: String,
        kind: OpKind,
        conflict: ConflictPolicy,
        plan: OpPlan,
        source_fingerprints: Vec<Option<FileFingerprint>>,
    ) -> OpJournal {
        OpJournal {
            id,
            kind,
            conflict,
            plan,
            done_through: 0,
            source_fingerprints,
            skipped_by_user: Vec::new(),
        }
    }

    /// Etiqueta corta para mostrar en el modal (kind + destino raíz).
    pub fn label(&self) -> String {
        let dest = self
            .plan
            .steps
            .first()
            .map(|s| s.to.display().to_string())
            .unwrap_or_default();
        let verb = match self.kind {
            OpKind::Copy => "Copiar",
            OpKind::Duplicate => "Duplicar",
            OpKind::Move | OpKind::MoveAs { .. } => "Mover",
            OpKind::Delete { .. } => "Eliminar",
            OpKind::Rename { .. } | OpKind::BatchRename { .. } => "Renombrar",
            OpKind::CreateDir { .. } | OpKind::CreateFile { .. } => "Crear",
            // El worker de zip (ui-slint) no usa este journal del motor de copia; arma defensiva.
            OpKind::Compress { .. } => "Comprimir",
            OpKind::Extract => "Extraer",
            OpKind::RemoveEmptyDirs => "Quitar carpetas vacías",
            OpKind::TrashIfUnchanged { .. } => "Deshacer: mandar a la Papelera",
        };
        format!("{verb} → {dest}")
    }
}

fn source_fingerprint(step: &OpStep) -> Option<FileFingerprint> {
    step.from.as_deref().and_then(FileFingerprint::of)
}

/// Pedido de journal para una operación que está por lanzarse. Leer la huella de cada origen y
/// escribir el journal inicial es I/O proporcional al número de archivos: la UI solo entrega este
/// pedido y el worker del motor lo cumple antes del primer paso.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalSeed {
    pub config_dir: PathBuf,
    pub id: String,
}

impl JournalSeed {
    /// Lee las huellas y deja el journal inicial en disco. `None` si la operación se canceló
    /// mientras tanto: no hay nada hecho que retomar.
    pub(super) fn open(
        self,
        kind: &OpKind,
        conflict: ConflictPolicy,
        plan: &OpPlan,
        token: &CancellationToken,
    ) -> Option<JournalWriter> {
        let mut fingerprints = Vec::with_capacity(plan.steps.len());
        for step in &plan.steps {
            if token.is_cancelled() {
                return None;
            }
            fingerprints.push(source_fingerprint(step));
        }
        let journal = OpJournal::with_fingerprints(
            self.id,
            kind.clone(),
            conflict,
            plan.clone(),
            fingerprints,
        );
        Some(JournalWriter::new(&self.config_dir, journal))
    }
}

/// Intervalo mínimo entre escrituras del journal (throttle).
const THROTTLE: std::time::Duration = std::time::Duration::from_millis(500);

/// Ruta del journal de la operación `id`.
pub fn journal_path(config_dir: &Path, id: &str) -> PathBuf {
    config_dir.join("ops-journal").join(format!("{id}.json"))
}

/// Borra el journal de `id` (al completar/descartar). Best-effort.
pub fn remove(config_dir: &Path, id: &str) {
    let _ = std::fs::remove_file(journal_path(config_dir, id));
}

/// Lee todas las operaciones interrumpidas de `<config_dir>/ops-journal/*.json`.
/// Ignora archivos corruptos. Orden: por id (estable).
pub fn scan(config_dir: &Path) -> Vec<OpJournal> {
    let jdir = config_dir.join("ops-journal");
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&jdir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                if let Ok(txt) = std::fs::read_to_string(&path) {
                    if let Ok(j) = serde_json::from_str::<OpJournal>(&txt) {
                        out.push(j);
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Escribe el journal a disco con throttle. Best-effort: si el write falla, no
/// propaga (la operación no debe romperse por el journal).
pub struct JournalWriter {
    config_dir: PathBuf,
    journal: OpJournal,
    last_write: Option<Instant>,
}

impl JournalWriter {
    /// Crea el escritor y persiste el journal inicial inmediatamente. Puede esperar (~0,4 s) a
    /// que un antivirus suelte el archivo: no llamar desde el hilo de UI (ver [`JournalSeed`]).
    pub fn new(config_dir: &Path, journal: OpJournal) -> JournalWriter {
        let w = JournalWriter {
            config_dir: config_dir.to_path_buf(),
            journal,
            last_write: None,
        };
        w.persist();
        w
    }

    /// Actualiza `done_through` y persiste si pasó el throttle (o es el primero).
    pub fn record(&mut self, done_through: usize, now: Instant) {
        self.journal.done_through = done_through;
        let due = match self.last_write {
            None => true,
            Some(prev) => now.duration_since(prev) >= THROTTLE,
        };
        if due {
            self.persist();
            self.last_write = Some(now);
        }
    }

    /// Anota que el usuario saltó el archivo de `step` (el paso del plan), y lo escribe en el acto:
    /// un cierre inesperado justo después no debe hacer que «Retomar» lo copie igual.
    pub fn skip_step(&mut self, step: &OpStep) {
        self.journal
            .skipped_by_user
            .push((step.from.clone(), step.to.clone()));
        self.persist();
    }

    /// Fuerza una escritura (al terminar la operación).
    pub fn flush(&mut self) {
        self.persist();
    }

    /// Como [`flush`](Self::flush), pero informa si el journal NO quedó escrito en disco. El
    /// motor lo usa antes de borrar orígenes de Move: sin journal al día, un retomar tras un
    /// crash podría rehacer trabajo sobre orígenes ya retirados.
    pub fn try_flush(&mut self) -> std::io::Result<()> {
        self.try_persist()?;
        self.last_write = Some(Instant::now());
        Ok(())
    }

    /// Saca del journal un reemplazo de árbol (`pre_delete`) ya publicado: su entrada de
    /// `pre_delete` y todos los pasos que escriben dentro de `target`, con sus huellas. El motor
    /// lo llama ANTES de retirar los orígenes de ese Move cuando otro ítem de la op quedó sin
    /// resolver: mientras quede un reemplazo pendiente, `resume_plan` reinicia desde cero, y
    /// volver a preparar este árbol desde un origen retirado a medias publicaría un árbol
    /// incompleto encima del completo. Los demás pasos siguen pendientes para retomar.
    ///
    /// Persiste en el acto (sin throttle) y, a diferencia de `record`, informa el error: si el
    /// journal no se pudo escribir, el motor conserva los orígenes en vez de arriesgarlos.
    pub fn retire_published_tree(&mut self, target: &Path) -> std::io::Result<()> {
        let journal = &mut self.journal;
        let retired: Vec<bool> = journal
            .plan
            .steps
            .iter()
            .map(|step| super::plan::path_starts_with_ci(&step.to, target))
            .collect();
        // El cursor cuenta pasos hechos del prefijo: baja tantos como se retiran de ese prefijo.
        let retired_before_cursor = retired
            .iter()
            .take(journal.done_through)
            .filter(|retired| **retired)
            .count();
        let steps = std::mem::take(&mut journal.plan.steps);
        let fingerprints = std::mem::take(&mut journal.source_fingerprints);
        for (idx, step) in steps.into_iter().enumerate() {
            if retired[idx] {
                continue;
            }
            journal.plan.steps.push(step);
            journal
                .source_fingerprints
                .push(fingerprints.get(idx).cloned().flatten());
        }
        journal
            .plan
            .pre_delete
            .retain(|path| !super::plan::paths_eq_ci(path, target));
        journal.plan.total_bytes = journal.plan.steps.iter().map(|step| step.bytes).sum();
        journal.plan.total_files = journal
            .plan
            .steps
            .iter()
            .filter(|step| !step.is_dir)
            .count();
        journal.done_through = journal
            .done_through
            .saturating_sub(retired_before_cursor)
            .min(journal.plan.steps.len());
        self.try_persist()?;
        self.last_write = Some(Instant::now());
        Ok(())
    }

    fn persist(&self) {
        // Best-effort: la operación no debe romperse por el journal.
        let _ = self.try_persist();
    }

    fn try_persist(&self) -> std::io::Result<()> {
        let path = journal_path(&self.config_dir, &self.journal.id);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let txt = serde_json::to_string(&self.journal).map_err(std::io::Error::other)?;
        // Atómico (tmp + rename): el journal ES la recuperación ante crashes;
        // no puede quedar truncado por un crash a media escritura.
        crate::fs_util::write_atomic(&path, &txt)
    }
}

/// Resultado de planificar un retomar: el plan podado a pendientes + los saltados.
#[derive(Clone, Debug, PartialEq)]
pub struct ResumePlan {
    /// Solo los pasos pendientes que revalidaron OK.
    pub plan: OpPlan,
    /// Orígenes que cambiaron/desaparecieron desde el journal → reportar en el resumen.
    pub skipped_changed: Vec<PathBuf>,
}

/// Construye el plan a ejecutar al retomar `journal`: normalmente toma los pasos con índice
/// `>= done_through`; los reemplazos de árbol interrumpidos antes de publicar reinician desde la
/// raíz y conservan su destino transaccional. Revalida cada origen contra su huella. Coincide →
/// el paso entra; difiere o el origen desapareció → va a `skipped_changed`. Los pasos sin `from`
/// (crear) siempre entran. Recalcula totales.
///
/// INTEGRIDAD: un reemplazo de árbol (`pre_delete`) solo se reinicia si TODOS sus pasos siguen
/// válidos. Si se omitiera aunque sea uno, el staging publicaría un árbol incompleto encima del
/// destino completo del usuario. Esa raíz se quita de `pre_delete` y se descartan todos los pasos
/// que escriben dentro de ella (sus orígenes van a `skipped_changed`): el destino previo queda
/// tal cual. Las demás raíces, completas, se reemplazan normalmente.
///
/// Consulta el disco una vez por paso: la UI usa [`super::spawn_resume_plan`].
pub fn resume_plan(journal: &OpJournal) -> ResumePlan {
    resume_plan_with(journal, &mut |_, _| {}, &|| false).expect("sin cancelación siempre hay plan")
}

/// Como [`resume_plan`], informando los pasos revalidados y sus bytes. `None` si se canceló: con
/// orígenes sin revalidar no se puede decidir qué entra.
pub(super) fn resume_plan_with(
    journal: &OpJournal,
    progress: &mut dyn FnMut(usize, u64),
    cancelled: &dyn Fn() -> bool,
) -> Option<ResumePlan> {
    let mut steps: Vec<OpStep> = Vec::new();
    let mut skipped_changed: Vec<PathBuf> = Vec::new();
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;

    // Un reemplazo transaccional no registra pasos individuales mientras escribe el staging.
    // Si se interrumpió antes de publicar, se reconstruye el árbol completo desde los orígenes y
    // se conserva `pre_delete` para volver a staging. Una vez publicado, el writer avanza todos
    // los pasos antes de retirar fuentes Move, así el retomar no vuelve a reemplazar el destino.
    let restart_replacement =
        !journal.plan.pre_delete.is_empty() && journal.done_through < journal.plan.steps.len();
    let resume_from = if restart_replacement {
        0
    } else {
        journal.done_through
    };
    let skipped_by_user: std::collections::HashSet<(Option<&Path>, &Path)> = journal
        .skipped_by_user
        .iter()
        .map(|(from, to)| (from.as_deref(), to.as_path()))
        .collect();
    let user_skipped = |step: &OpStep| {
        !step.is_dir && skipped_by_user.contains(&(step.from.as_deref(), step.to.as_path()))
    };

    // Revalidar cada paso pendiente UNA vez: `true` si entra (sin origen, o su origen coincide
    // con la huella del journal).
    let mut still_valid = vec![true; journal.plan.steps.len()];
    let mut checked = (0usize, 0u64);
    for (idx, step) in journal.plan.steps.iter().enumerate().skip(resume_from) {
        if cancelled() {
            return None;
        }
        if user_skipped(step) {
            continue;
        }
        if let Some(from) = &step.from {
            let recorded = journal.source_fingerprints.get(idx).and_then(|f| f.clone());
            let current = FileFingerprint::of(from);
            still_valid[idx] = current.is_some() && current == recorded;
        }
        if !step.is_dir {
            checked.0 += 1;
            checked.1 += step.bytes;
            progress(checked.0, checked.1);
        }
    }
    // Raíces de reemplazo con algún paso inválido dentro: no se pueden publicar completas.
    let blocked_roots: Vec<PathBuf> = if restart_replacement {
        journal
            .plan
            .pre_delete
            .iter()
            .filter(|root| {
                journal
                    .plan
                    .steps
                    .iter()
                    .zip(&still_valid)
                    .any(|(step, valid)| !valid && super::plan::path_starts_with_ci(&step.to, root))
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let in_blocked_root = |to: &Path| {
        blocked_roots
            .iter()
            .any(|root| super::plan::path_starts_with_ci(to, root))
    };

    for (idx, step) in journal.plan.steps.iter().enumerate() {
        if idx < resume_from || user_skipped(step) {
            continue;
        }
        if !still_valid[idx] || in_blocked_root(&step.to) {
            // Se omite: cambió, desapareció o pertenece a un reemplazo que ya no se publica. Se
            // reporta su origen para que el usuario sepa que no se procesó.
            if let Some(from) = &step.from {
                skipped_changed.push(from.clone());
            }
            continue;
        }
        steps.push(step.clone());
        if step.from.is_some() {
            total_bytes += step.bytes;
        }
        if !step.is_dir {
            total_files += 1;
        }
    }

    Some(ResumePlan {
        plan: OpPlan {
            steps,
            total_bytes,
            total_files,
            allow_directory_rename: false,
            verify_after_copy: journal.plan.verify_after_copy,
            links: journal.plan.links.clone(),
            pre_delete: if restart_replacement {
                journal
                    .plan
                    .pre_delete
                    .iter()
                    .filter(|root| !blocked_roots.contains(root))
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            },
            // Las huellas esperadas (Deshacer) siguen valiendo al retomar: se recomprueban igual.
            guards: journal.plan.guards.clone(),
        },
        skipped_changed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::OpStep;
    use std::fs;
    use std::path::PathBuf;

    fn sample_plan(dir: &Path) -> (OpPlan, PathBuf) {
        let src = dir.join("a.txt");
        fs::write(&src, b"hola").unwrap();
        let to = dir.join("dst").join("a.txt");
        let step = OpStep {
            from: Some(src.clone()),
            to,
            bytes: 4,
            is_dir: false,
            planned_failure: None,
        };
        (
            OpPlan {
                steps: vec![step],
                total_bytes: 4,
                total_files: 1,
                allow_directory_rename: false,
                verify_after_copy: false,
                links: Default::default(),
                pre_delete: Vec::new(),
                guards: Vec::new(),
            },
            src,
        )
    }

    #[test]
    fn fingerprint_of_archivo_existente() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        fs::write(&f, b"hola").unwrap();
        let fp = FileFingerprint::of(&f).unwrap();
        assert_eq!(fp.len, 4);
    }

    #[test]
    fn fingerprint_of_ausente_es_none() {
        assert!(FileFingerprint::of(Path::new("Z:/no/existe/x.txt")).is_none());
    }

    #[test]
    fn journal_new_calcula_fingerprints() {
        let dir = tempfile::tempdir().unwrap();
        let (plan, _src) = sample_plan(dir.path());
        let j = OpJournal::new("id1".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        assert_eq!(j.done_through, 0);
        assert_eq!(j.source_fingerprints.len(), 1);
        assert_eq!(j.source_fingerprints[0].as_ref().unwrap().len, 4);
    }

    #[test]
    fn journal_round_trip_serde() {
        let dir = tempfile::tempdir().unwrap();
        let (plan, _src) = sample_plan(dir.path());
        let j = OpJournal::new("id1".into(), OpKind::Move, ConflictPolicy::Skip, plan);
        let json = serde_json::to_string(&j).unwrap();
        let back: OpJournal = serde_json::from_str(&json).unwrap();
        assert_eq!(back, j);
    }

    #[test]
    fn journal_previo_sin_huellas_se_lee_y_se_retoma() {
        // Journal escrito por 0.5.7, tal cual: sin `guards` ni ningún campo posterior.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"hola").unwrap();
        let dst = dir.path().join("dst").join("a.txt");
        let quoted = |path: &Path| serde_json::to_string(path).unwrap();
        let mtime = FileFingerprint::of(&src).unwrap().mtime_secs;
        let old = r#"{
            "id": "op-7",
            "kind": "Copy",
            "conflict": "Skip",
            "plan": {
                "steps": [{"from": SRC, "to": DST, "bytes": 4, "is_dir": false}],
                "total_bytes": 4,
                "total_files": 1,
                "pre_delete": [],
                "allow_directory_rename": false
            },
            "done_through": 0,
            "source_fingerprints": [{"len": 4, "mtime_secs": MTIME}]
        }"#
        .replace("SRC", &quoted(&src))
        .replace("DST", &quoted(&dst))
        .replace("MTIME", &mtime.to_string());
        let back: OpJournal = serde_json::from_str(&old).expect("journal 0.5.7 válido");
        assert!(back.plan.guards.is_empty());
        assert_eq!(back.conflict, ConflictPolicy::Skip);
        let resumed = resume_plan(&back);
        assert!(resumed.plan.guards.is_empty());
        assert_eq!(resumed.plan.steps.len(), 1);
        assert_eq!(resumed.plan.steps[0].from.as_deref(), Some(src.as_path()));
        assert_eq!(resumed.plan.steps[0].to, dst);
    }

    use std::time::{Duration, Instant};

    #[test]
    fn writer_primer_record_escribe() {
        let dir = tempfile::tempdir().unwrap();
        let (plan, _s) = sample_plan(dir.path());
        let j = OpJournal::new("w1".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        let mut w = JournalWriter::new(dir.path(), j);
        let now = Instant::now();
        w.record(1, now);
        let path = journal_path(dir.path(), "w1");
        let txt = fs::read_to_string(&path).unwrap();
        let back: OpJournal = serde_json::from_str(&txt).unwrap();
        assert_eq!(back.done_through, 1);
    }

    #[test]
    fn writer_throttle_no_reescribe_dentro_del_umbral() {
        let dir = tempfile::tempdir().unwrap();
        let (plan, _s) = sample_plan(dir.path());
        let j = OpJournal::new("w2".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        let mut w = JournalWriter::new(dir.path(), j);
        let t0 = Instant::now();
        w.record(1, t0);
        w.record(2, t0 + Duration::from_millis(100));
        let back: OpJournal =
            serde_json::from_str(&fs::read_to_string(journal_path(dir.path(), "w2")).unwrap())
                .unwrap();
        assert_eq!(
            back.done_through, 1,
            "el 2º record dentro del umbral no se persiste"
        );
        w.record(3, t0 + Duration::from_millis(600));
        let back2: OpJournal =
            serde_json::from_str(&fs::read_to_string(journal_path(dir.path(), "w2")).unwrap())
                .unwrap();
        assert_eq!(back2.done_through, 3);
    }

    #[test]
    fn writer_flush_fuerza_persistencia() {
        let dir = tempfile::tempdir().unwrap();
        let (plan, _s) = sample_plan(dir.path());
        let j = OpJournal::new("w3".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        let mut w = JournalWriter::new(dir.path(), j);
        let t0 = Instant::now();
        w.record(1, t0);
        w.record(2, t0 + Duration::from_millis(50));
        w.flush();
        let back: OpJournal =
            serde_json::from_str(&fs::read_to_string(journal_path(dir.path(), "w3")).unwrap())
                .unwrap();
        assert_eq!(back.done_through, 2);
    }

    #[test]
    fn retire_published_tree_saca_el_arbol_y_deja_lo_demas_pendiente() {
        // Plan con dos reemplazos de árbol (T y U) y un archivo suelto. Al retirar T (ya
        // publicado), el journal persistido conserva solo U y el suelto, con huellas alineadas,
        // y el cursor baja por los pasos de T que estaban dentro del prefijo hecho.
        let dir = tempfile::tempdir().unwrap();
        let dst = dir.path().join("dst");
        let mk = |name: &str, to: PathBuf, is_dir: bool| {
            let from = dir.path().join(name);
            if is_dir {
                fs::create_dir_all(&from).unwrap();
            } else {
                fs::create_dir_all(from.parent().unwrap()).unwrap();
                fs::write(&from, name.as_bytes()).unwrap();
            }
            OpStep {
                from: Some(from),
                to,
                bytes: if is_dir { 0 } else { name.len() as u64 },
                is_dir,
                planned_failure: None,
            }
        };
        let tree_t = dst.join("T");
        let tree_u = dst.join("U");
        let plan = OpPlan {
            steps: vec![
                mk("T/a.txt", tree_t.join("a.txt"), false),
                mk("suelto.txt", dst.join("suelto.txt"), false),
                mk("T", tree_t.clone(), true),
                mk("U/b.txt", tree_u.join("b.txt"), false),
                mk("U", tree_u.clone(), true),
            ],
            total_bytes: 0,
            total_files: 3,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: vec![tree_t.clone(), tree_u.clone()],
            guards: Vec::new(),
        };
        let mut j = OpJournal::new("rt1".into(), OpKind::Move, ConflictPolicy::Skip, plan);
        j.done_through = 2;
        let mut w = JournalWriter::new(dir.path(), j);

        w.retire_published_tree(&tree_t).unwrap();

        let back: OpJournal =
            serde_json::from_str(&fs::read_to_string(journal_path(dir.path(), "rt1")).unwrap())
                .unwrap();
        let targets: Vec<PathBuf> = back.plan.steps.iter().map(|s| s.to.clone()).collect();
        assert_eq!(
            targets,
            vec![dst.join("suelto.txt"), tree_u.join("b.txt"), tree_u.clone()]
        );
        assert_eq!(back.plan.pre_delete, vec![tree_u.clone()]);
        assert_eq!(back.source_fingerprints.len(), 3);
        assert_eq!(
            back.source_fingerprints[0].as_ref().unwrap().len,
            "suelto.txt".len() as u64,
            "las huellas siguen alineadas con sus pasos"
        );
        assert_eq!(back.done_through, 1, "solo T/a.txt estaba antes del cursor");
        assert_eq!(back.plan.total_files, 2);
        // Retomar: U sigue reiniciándose como reemplazo; T no vuelve a prepararse.
        let resume = resume_plan(&back);
        assert_eq!(resume.plan.pre_delete, vec![tree_u]);
        assert!(!resume.plan.steps.iter().any(|s| s.to.starts_with(&tree_t)));
    }

    #[test]
    fn el_pedido_de_journal_deja_en_disco_lo_mismo_que_crearlo_directo() {
        let dir = tempfile::tempdir().unwrap();
        let (plan, _s) = sample_plan(dir.path());
        let expected = OpJournal::new("ui".into(), OpKind::Copy, ConflictPolicy::Skip, plan);
        assert!(expected.source_fingerprints.iter().any(Option::is_some));
        let seed = JournalSeed {
            config_dir: dir.path().to_path_buf(),
            id: "ui".into(),
        };
        let writer = seed.open(
            &OpKind::Copy,
            ConflictPolicy::Skip,
            &expected.plan,
            &CancellationToken::new(),
        );
        assert!(writer.is_some());
        let txt = fs::read_to_string(journal_path(dir.path(), "ui")).unwrap();
        let back: OpJournal = serde_json::from_str(&txt).unwrap();
        assert_eq!(back, expected);
    }

    #[test]
    fn una_operacion_cancelada_antes_de_partir_no_deja_journal() {
        let dir = tempfile::tempdir().unwrap();
        let (plan, _s) = sample_plan(dir.path());
        let first_destination = plan.steps[0].to.clone();
        let token = CancellationToken::new();
        token.cancel();
        let (_conflict_tx, conflict_rx) = std::sync::mpsc::channel();
        let (rx, worker) = crate::ops::spawn(
            plan,
            OpKind::Copy,
            ConflictPolicy::Skip,
            token,
            conflict_rx,
            Some(JournalSeed {
                config_dir: dir.path().to_path_buf(),
                id: "nada".into(),
            }),
        );
        worker.join().unwrap();
        assert!(matches!(
            rx.iter().last(),
            Some(crate::ops::OpMsg::Cancelled(_))
        ));
        assert!(!journal_path(dir.path(), "nada").exists());
        assert!(!first_destination.exists());
    }

    #[test]
    fn el_worker_escribe_el_journal_y_lo_deja_al_dia() {
        let dir = tempfile::tempdir().unwrap();
        let (plan, _s) = sample_plan(dir.path());
        let steps = plan.steps.len();
        let (_conflict_tx, conflict_rx) = std::sync::mpsc::channel();
        let (_rx, worker) = crate::ops::spawn(
            plan,
            OpKind::Copy,
            ConflictPolicy::Overwrite,
            CancellationToken::new(),
            conflict_rx,
            Some(JournalSeed {
                config_dir: dir.path().to_path_buf(),
                id: "w".into(),
            }),
        );
        worker.join().unwrap();
        let saved = scan(dir.path());
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].done_through, steps);
        assert_eq!(saved[0].source_fingerprints.len(), steps);
    }

    #[test]
    fn persist_es_atomico_y_no_deja_tmp() {
        // El journal se escribe con tmp + rename: el contenido queda correcto y NO
        // queda .tmp huérfano (un crash a media escritura no puede truncarlo).
        let dir = tempfile::tempdir().unwrap();
        let (plan, _s) = sample_plan(dir.path());
        let j = OpJournal::new("at1".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        let mut w = JournalWriter::new(dir.path(), j);
        w.record(1, Instant::now());
        w.flush();
        let path = journal_path(dir.path(), "at1");
        let back: OpJournal = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back.done_through, 1);
        assert!(
            !dir.path().join("ops-journal").join("at1.json.tmp").exists(),
            "la escritura atómica del journal no debe dejar .tmp"
        );
    }

    #[test]
    fn scan_lee_journals_e_ignora_corruptos() {
        let dir = tempfile::tempdir().unwrap();
        let jdir = dir.path().join("ops-journal");
        fs::create_dir_all(&jdir).unwrap();
        let (plan, _s) = sample_plan(dir.path());
        let j = OpJournal::new("ok".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        fs::write(jdir.join("ok.json"), serde_json::to_string(&j).unwrap()).unwrap();
        fs::write(jdir.join("bad.json"), b"{ no es json").unwrap();
        let found = scan(dir.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "ok");
    }

    #[test]
    fn remove_borra_el_journal() {
        let dir = tempfile::tempdir().unwrap();
        let (plan, _s) = sample_plan(dir.path());
        let j = OpJournal::new("r1".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        let mut w = JournalWriter::new(dir.path(), j);
        w.record(1, Instant::now());
        assert!(journal_path(dir.path(), "r1").exists());
        remove(dir.path(), "r1");
        assert!(!journal_path(dir.path(), "r1").exists());
    }

    #[test]
    fn resume_plan_poda_a_pendientes() {
        let dir = tempfile::tempdir().unwrap();
        let mk = |n: &str, b: u64| OpStep {
            from: Some(dir.path().join(n)),
            to: dir.path().join("dst").join(n),
            bytes: b,
            is_dir: false,
            planned_failure: None,
        };
        for (n, c) in [("a", "aa"), ("b", "bbb"), ("c", "cccc")] {
            fs::write(dir.path().join(n), c.as_bytes()).unwrap();
        }
        let plan = OpPlan {
            steps: vec![mk("a", 2), mk("b", 3), mk("c", 4)],
            total_bytes: 9,
            total_files: 3,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        };
        let mut j = OpJournal::new("p1".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        j.done_through = 1;
        let r = resume_plan(&j);
        assert!(!r.plan.verify_after_copy);
        let mut j2 = j.clone();
        j2.plan.verify_after_copy = true;
        assert!(
            resume_plan(&j2).plan.verify_after_copy,
            "retomar conserva «verificar después de copiar»"
        );
        assert_eq!(r.plan.steps.len(), 2);
        assert_eq!(r.plan.total_bytes, 7);
        assert_eq!(r.plan.total_files, 2);
        assert!(r.skipped_changed.is_empty());
    }

    #[test]
    fn resume_plan_reinicia_reemplazo_de_arbol_hasta_publicar() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        let source_file = source.join("a.txt");
        fs::write(&source_file, b"payload").unwrap();
        let destination = dir.path().join("destination");
        fs::create_dir(&destination).unwrap();
        let destination_root = destination.join("source");
        let plan = OpPlan {
            steps: vec![
                OpStep {
                    from: Some(source.clone()),
                    to: destination_root.clone(),
                    bytes: 0,
                    is_dir: true,
                    planned_failure: None,
                },
                OpStep {
                    from: Some(source_file),
                    to: destination_root.join("a.txt"),
                    bytes: 7,
                    is_dir: false,
                    planned_failure: None,
                },
            ],
            total_bytes: 7,
            total_files: 1,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: vec![destination_root.clone()],
            guards: Vec::new(),
        };
        let mut journal = OpJournal::new(
            "replace-tree".into(),
            OpKind::Copy,
            ConflictPolicy::Overwrite,
            plan,
        );
        journal.done_through = 1; // old journals may have persisted an intermediate cursor

        let resumed = resume_plan(&journal);
        assert_eq!(
            resumed.plan.steps.len(),
            2,
            "staging has to start from the root"
        );
        assert_eq!(resumed.plan.pre_delete, vec![destination_root.clone()]);
        assert_eq!(resumed.plan.total_bytes, 7);

        journal.done_through = journal.plan.steps.len(); // publication was journaled
        let completed = resume_plan(&journal);
        assert!(completed.plan.steps.is_empty());
        assert!(completed.plan.pre_delete.is_empty());
    }

    #[test]
    fn resume_plan_salta_origen_cambiado() {
        let dir = tempfile::tempdir().unwrap();
        let src_b = dir.path().join("b");
        let mk = |n: &str, b: u64| OpStep {
            from: Some(dir.path().join(n)),
            to: dir.path().join("dst").join(n),
            bytes: b,
            is_dir: false,
            planned_failure: None,
        };
        fs::write(dir.path().join("a"), b"aa").unwrap();
        fs::write(&src_b, b"bbb").unwrap();
        let plan = OpPlan {
            steps: vec![mk("a", 2), mk("b", 3)],
            total_bytes: 5,
            total_files: 2,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        };
        let j = OpJournal::new("p2".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        fs::write(&src_b, b"bbbbbbbb").unwrap(); // cambia tamaño
        let r = resume_plan(&j);
        assert_eq!(r.plan.steps.len(), 1);
        assert_eq!(r.skipped_changed, vec![src_b]);
    }

    #[test]
    fn resume_plan_salta_origen_ausente() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a");
        let mk = OpStep {
            from: Some(src.clone()),
            to: dir.path().join("dst").join("a"),
            bytes: 2,
            is_dir: false,
            planned_failure: None,
        };
        fs::write(&src, b"aa").unwrap();
        let plan = OpPlan {
            steps: vec![mk],
            total_bytes: 2,
            total_files: 1,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        };
        let j = OpJournal::new("p3".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        fs::remove_file(&src).unwrap();
        let r = resume_plan(&j);
        assert!(r.plan.steps.is_empty());
        assert_eq!(r.skipped_changed, vec![src]);
    }

    #[test]
    fn resume_plan_pasos_sin_from_siempre_entran() {
        let dir = tempfile::tempdir().unwrap();
        let dir_step = OpStep {
            from: None,
            to: dir.path().join("dst").join("sub"),
            bytes: 0,
            is_dir: true,
            planned_failure: None,
        };
        let src = dir.path().join("a");
        fs::write(&src, b"aa").unwrap();
        let file_step = OpStep {
            from: Some(src),
            to: dir.path().join("dst").join("sub").join("a"),
            bytes: 2,
            is_dir: false,
            planned_failure: None,
        };
        let plan = OpPlan {
            steps: vec![dir_step, file_step],
            total_bytes: 2,
            total_files: 1,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        };
        let j = OpJournal::new("p4".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        let r = resume_plan(&j);
        assert_eq!(r.plan.steps.len(), 2);
    }

    /// Dos reemplazos de árbol independientes (`T` y `U`) más un archivo suelto, con un journal
    /// interrumpido antes de publicar. Devuelve (journal, raíz T, raíz U, origen que cambia en T).
    fn two_replacements(dir: &Path, kind: OpKind) -> (OpJournal, PathBuf, PathBuf, PathBuf) {
        let src = dir.join("src");
        let dst = dir.join("dst");
        fs::create_dir_all(src.join("T")).unwrap();
        fs::create_dir_all(src.join("U")).unwrap();
        fs::create_dir_all(&dst).unwrap();
        for name in ["T/a.txt", "T/b.txt", "U/c.txt", "suelto.txt"] {
            fs::write(src.join(name), name.as_bytes()).unwrap();
        }
        let tree_t = dst.join("T");
        let tree_u = dst.join("U");
        let step = |rel: &str, is_dir: bool| OpStep {
            from: Some(src.join(rel)),
            to: dst.join(rel),
            bytes: if is_dir { 0 } else { rel.len() as u64 },
            is_dir,
            planned_failure: None,
        };
        let plan = OpPlan {
            steps: vec![
                step("T", true),
                step("T/a.txt", false),
                step("T/b.txt", false),
                step("U", true),
                step("U/c.txt", false),
                step("suelto.txt", false),
            ],
            total_bytes: 0,
            total_files: 4,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: vec![tree_t.clone(), tree_u.clone()],
            guards: Vec::new(),
        };
        let mut j = OpJournal::new("rr".into(), kind, ConflictPolicy::Overwrite, plan);
        j.done_through = 2; // interrumpido mientras preparaba T
        (j, tree_t, tree_u, src.join("T").join("b.txt"))
    }

    fn check_blocked_replacement(kind: OpKind) {
        let dir = tempfile::tempdir().unwrap();
        let (journal, tree_t, tree_u, changed) = two_replacements(dir.path(), kind);
        fs::write(&changed, b"otro contenido mas largo").unwrap();

        let r = resume_plan(&journal);

        // T (bloqueada) NO se reemplaza; U (completa) sí.
        assert_eq!(r.plan.pre_delete, vec![tree_u.clone()]);
        assert!(
            !r.plan.steps.iter().any(|s| s.to.starts_with(&tree_t)),
            "ningún paso escribe dentro del reemplazo bloqueado"
        );
        let targets: Vec<PathBuf> = r.plan.steps.iter().map(|s| s.to.clone()).collect();
        assert_eq!(
            targets,
            vec![
                tree_u.clone(),
                tree_u.join("c.txt"),
                dir.path().join("dst").join("suelto.txt")
            ]
        );
        // Los tres orígenes de T se informan como omitidos (el cambiado y los arrastrados).
        let src_t = dir.path().join("src").join("T");
        assert_eq!(
            r.skipped_changed,
            vec![src_t.clone(), src_t.join("a.txt"), changed]
        );
        assert_eq!(r.plan.total_files, 2);
        assert_eq!(
            r.plan.total_bytes,
            ("U/c.txt".len() + "suelto.txt".len()) as u64
        );
    }

    #[test]
    fn resume_plan_no_reemplaza_un_arbol_con_un_origen_cambiado_copia() {
        check_blocked_replacement(OpKind::Copy);
    }

    #[test]
    fn resume_plan_no_reemplaza_un_arbol_con_un_origen_cambiado_movimiento() {
        check_blocked_replacement(OpKind::Move);
    }

    #[test]
    fn resume_plan_origen_ausente_bloquea_su_reemplazo() {
        let dir = tempfile::tempdir().unwrap();
        let (journal, tree_t, tree_u, _) = two_replacements(dir.path(), OpKind::Move);
        fs::remove_file(dir.path().join("src").join("U").join("c.txt")).unwrap();
        let r = resume_plan(&journal);
        assert_eq!(r.plan.pre_delete, vec![tree_t.clone()]);
        assert!(!r.plan.steps.iter().any(|s| s.to.starts_with(&tree_u)));
        assert_eq!(r.skipped_changed.len(), 2, "U y U/c.txt");
        assert_eq!(r.plan.steps.len(), 4, "T completa (3 pasos) + suelto");
    }

    #[test]
    fn resume_plan_reemplazos_completos_siguen_normales() {
        let dir = tempfile::tempdir().unwrap();
        let (journal, tree_t, tree_u, _) = two_replacements(dir.path(), OpKind::Copy);
        let r = resume_plan(&journal);
        assert_eq!(r.plan.pre_delete, vec![tree_t, tree_u]);
        assert_eq!(r.plan.steps.len(), 6, "se reinicia desde la raíz");
        assert!(r.skipped_changed.is_empty());
    }
}
