// Naygo — planificación de copia/movimiento en segundo plano (worker + canal + cancelación).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Para una carpeta grande, planificar una copia/movimiento implica recorrer TODO el árbol
//! de orígenes con `read_dir`/`metadata` (lo hace `plan::expand`). Hacerlo en el hilo de UI
//! congela la ventana: viola la regla de oro del proyecto (la UI nunca hace I/O de disco).
//!
//! `spawn_plan` mueve ese recorrido a un worker, espejando el molde de `search::spawn_search`
//! y `deep_listing::spawn_deep_listing`: un hilo recorre el árbol con un `CancellationToken`,
//! emite `PlanMsg::Progress` con throttle (cada ~100 ms) mientras avanza, y al terminar emite
//! `PlanMsg::Done` (o `Cancelled`/`Failed`). La UI drena el `Receiver` frame a frame y
//! recién entonces arranca el motor de copia. El recorrido REUSA `plan::plan_transfer_with`
//! (no se duplica el walk); solo se le inyecta un sink de progreso y el predicado de cancelación.
//!
//! Copy/Move/Delete pasan por aquí porque recorren el árbol, y BatchRename porque consulta el disco
//! dos veces por archivo. Rename/Create usan la planificación O(1), también dentro del worker para
//! conservar un único contrato. Retomar una operación interrumpida (`spawn_resume_plan`) consulta un
//! archivo por paso y usa el mismo canal.

use super::journal::resume_plan_with;
use super::plan::{
    plan, plan_batch_rename_with, plan_delete_with, plan_duplicate_with, plan_following_links_with,
    plan_transfer_with, PlanError,
};
use super::{
    folder_conflicts_with, ConflictPolicy, FolderConflict, OpJournal, OpKind, OpPlan, OpRequest,
    ResumePlan,
};
use crate::cancel::CancellationToken;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Throttle del mensaje `Progress` mientras se recorre el árbol (igual idea que en `search`).
const PROGRESS_THROTTLE: Duration = Duration::from_millis(100);

/// Mensajes del worker de planificación hacia la UI. Espeja a `SearchMsg`/`DeepMsg`: progreso
/// incremental + un mensaje terminal (`Done`/`Cancelled`/`Failed`).
/// (No deriva `Eq` por consistencia con el resto; `PartialEq` basta para los tests.)
#[derive(Debug, Clone, PartialEq)]
pub enum PlanMsg {
    /// Avance del escaneo: archivos y bytes contabilizados hasta ahora (throttled).
    Progress { files: u64, bytes: u64 },
    /// Terminó de recorrer: el plan completo, listo para arrancar el motor, y las carpetas de
    /// origen que ya existen en el destino (solo Copy/Move).
    Done {
        plan: OpPlan,
        folder_conflicts: Vec<FolderConflict>,
    },
    /// Terminó de revalidar una operación interrumpida.
    Resumed(ResumePlan),
    /// Se abortó porque el token fue cancelado durante el escaneo.
    Cancelled,
    /// No se pudo planificar (origen ilegible, destino dentro del origen, etc.).
    Failed(PlanError),
}

/// Lanza la planificación de `req` en un worker. Devuelve el receptor del canal (la UI lo
/// drena frame a frame) y el `JoinHandle`. Cancelable vía `token`.
///
/// Para Copy/Move recorre el árbol emitiendo progreso. Para el resto (planificación O(1)) llama
/// a `plan()` directo y emite `Done`/`Failed` de una; igual corre en el worker para que la UI
/// tenga un único camino (siempre consume un `Receiver<PlanMsg>`), sin congelar nunca el hilo.
pub fn spawn_plan(req: OpRequest, token: CancellationToken) -> (Receiver<PlanMsg>, JoinHandle<()>) {
    spawn_plan_linked(req, token, false)
}

/// Como [`spawn_plan`] para una copia o un duplicado, con cada enlace anidado reemplazado por lo que
/// contiene. La UI lo lanza mientras pregunta, para decir cuánto pesaría.
pub fn spawn_plan_following_links(
    req: OpRequest,
    token: CancellationToken,
) -> (Receiver<PlanMsg>, JoinHandle<()>) {
    spawn_plan_linked(req, token, true)
}

fn spawn_plan_linked(
    req: OpRequest,
    token: CancellationToken,
    follow_links: bool,
) -> (Receiver<PlanMsg>, JoinHandle<()>) {
    let (tx, rx) = channel();
    let handle = thread::spawn(move || {
        // Copy/Move (también MoveAs) y Delete recorren árbol, y BatchRename consulta cada archivo; el
        // resto planifica en O(1).
        let scans_disk = matches!(
            req.kind,
            OpKind::Copy
                | OpKind::Duplicate
                | OpKind::Move
                | OpKind::MoveAs { .. }
                | OpKind::Delete { .. }
                | OpKind::BatchRename { .. }
        );
        if !scans_disk {
            let msg = match plan(&req) {
                Ok(plan) => PlanMsg::Done {
                    plan,
                    folder_conflicts: Vec::new(),
                },
                Err(e) => PlanMsg::Failed(e),
            };
            let _ = tx.send(msg);
            return;
        }

        // Recorrido con progreso: REUSA `plan_transfer_with`, inyectando el sink y el predicado.
        // El PRIMER archivo emite ya (feedback inmediato "Calculando… 1 archivo"); a partir de
        // ahí, throttle para no inundar el canal en árboles enormes.
        let mut sink = progress_sink(&tx);
        let cancelled = || token.is_cancelled();
        let result = if matches!(req.kind, OpKind::Delete { .. }) {
            plan_delete_with(&req, &mut sink, &cancelled)
        } else if follow_links && matches!(req.kind, OpKind::Copy | OpKind::Duplicate) {
            plan_following_links_with(&req, &mut sink, &cancelled)
        } else if matches!(req.kind, OpKind::Duplicate) {
            plan_duplicate_with(&req, &mut sink, &cancelled)
        } else if matches!(req.kind, OpKind::BatchRename { .. }) {
            plan_batch_rename_with(&req, &cancelled)
        } else {
            plan_transfer_with(&req, &mut sink, &cancelled)
        };

        // Deshacer (`FailIfOccupied`) nunca pregunta por carpetas: ahorrarle esas consultas.
        let folder_conflicts = match &result {
            Ok(_) if req.conflict != ConflictPolicy::FailIfOccupied => {
                folder_conflicts_with(&req, &cancelled)
            }
            _ => Vec::new(),
        };

        // Si se canceló durante el escaneo, prima el `Cancelled` (el plan parcial se descarta).
        if token.is_cancelled() {
            let _ = tx.send(PlanMsg::Cancelled);
            return;
        }
        let msg = match result {
            Ok(plan) => PlanMsg::Done {
                plan: super::plan::with_guards(plan, &req),
                folder_conflicts,
            },
            Err(e) => PlanMsg::Failed(e),
        };
        let _ = tx.send(msg);
    });
    (rx, handle)
}

/// Lanza la revalidación de una operación interrumpida: consulta cada origen pendiente y termina con
/// [`PlanMsg::Resumed`] o, si se canceló, con `Cancelled`. No modifica el journal.
pub fn spawn_resume_plan(
    journal: OpJournal,
    token: CancellationToken,
) -> (Receiver<PlanMsg>, JoinHandle<()>) {
    let (tx, rx) = channel();
    let handle = thread::spawn(move || {
        let resume = resume_plan_with(&journal, &mut progress_sink(&tx), &|| token.is_cancelled());
        let msg = match resume {
            Some(resume) if !token.is_cancelled() => PlanMsg::Resumed(resume),
            _ => PlanMsg::Cancelled,
        };
        let _ = tx.send(msg);
    });
    (rx, handle)
}

/// Emisor de `Progress` limitado a uno cada [`PROGRESS_THROTTLE`]; el primero sale siempre.
fn progress_sink(tx: &Sender<PlanMsg>) -> impl FnMut(usize, u64) + '_ {
    let mut last: Option<Instant> = None;
    move |files, bytes| {
        if last.is_none_or(|sent| sent.elapsed() >= PROGRESS_THROTTLE) {
            let _ = tx.send(PlanMsg::Progress {
                files: files as u64,
                bytes,
            });
            last = Some(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{transfer, OpKind, OpRequest};
    use std::fs;
    use std::path::PathBuf;

    fn drain(rx: Receiver<PlanMsg>) -> Vec<PlanMsg> {
        rx.into_iter().collect()
    }

    #[test]
    fn cancelar_un_lote_de_renombrado_informa_cancelado_y_no_un_error() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        fs::write(at("a"), b"a").unwrap();
        fs::write(at("b"), b"b").unwrap();
        // Sin cancelar, este lote falla: `b` está ocupado por un archivo ajeno.
        let req = crate::ops::batch_rename(vec![at("a")], vec!["b".into()]);
        let (rx, _h) = spawn_plan(req.clone(), CancellationToken::new());
        assert!(matches!(
            drain(rx)[..],
            [PlanMsg::Failed(PlanError::InvalidName(_))]
        ));

        let token = CancellationToken::new();
        token.cancel();
        let (rx, _h) = spawn_plan(req, token);
        assert_eq!(drain(rx), [PlanMsg::Cancelled]);
    }

    /// Árbol temporal con varios archivos y subcarpetas; devuelve (tempdir, src, dest).
    fn arbol() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("carpeta");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("a.txt"), b"aa").unwrap(); // 2 bytes
        fs::write(src.join("b.txt"), b"bbbb").unwrap(); // 4 bytes
        fs::create_dir(src.join("sub")).unwrap();
        fs::write(src.join("sub/c.txt"), b"cccccc").unwrap(); // 6 bytes
        fs::create_dir(src.join("sub/deep")).unwrap();
        fs::write(src.join("sub/deep/d.txt"), b"dddddddd").unwrap(); // 8 bytes
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        (dir, src, dest)
    }

    #[test]
    fn emite_progress_y_done_con_totales_correctos() {
        let (_dir, src, dest) = arbol();
        let req = transfer(false, vec![src], dest);
        // Verdad de referencia: el plan SÍNCRONO sobre el mismo árbol.
        let sync = plan(&req).unwrap();
        assert_eq!(sync.total_files, 4);
        assert_eq!(sync.total_bytes, 2 + 4 + 6 + 8);

        let token = CancellationToken::new();
        let (rx, _h) = spawn_plan(req, token);
        let msgs = drain(rx);

        // El último mensaje debe ser Done con el MISMO plan que el síncrono.
        let done = msgs
            .iter()
            .find_map(|m| match m {
                PlanMsg::Done { plan, .. } => Some(plan.clone()),
                _ => None,
            })
            .expect("emite Done");
        assert_eq!(done.total_files, sync.total_files);
        assert_eq!(done.total_bytes, sync.total_bytes);
        assert_eq!(done.steps.len(), sync.steps.len());
        // Llega al menos un Progress (el primer archivo lo dispara siempre).
        assert!(
            msgs.iter().any(|m| matches!(m, PlanMsg::Progress { .. })),
            "emite al menos un Progress durante el escaneo: {msgs:?}"
        );
        // No hubo cancelación ni fallo.
        assert!(!msgs.iter().any(|m| matches!(m, PlanMsg::Cancelled)));
        assert!(!msgs.iter().any(|m| matches!(m, PlanMsg::Failed(_))));
    }

    #[test]
    fn el_plan_llega_con_las_carpetas_que_ya_existen_en_el_destino() {
        let (_dir, src, dest) = arbol();
        fs::create_dir(dest.join("carpeta")).unwrap();
        for is_move in [false, true] {
            let req = transfer(is_move, vec![src.clone()], dest.clone());
            let (rx, _h) = spawn_plan(req.clone(), CancellationToken::new());
            let Some(PlanMsg::Done {
                folder_conflicts, ..
            }) = drain(rx).pop()
            else {
                panic!("sin plan");
            };
            assert_eq!(folder_conflicts, crate::ops::folder_conflicts(&req));
            assert_eq!(folder_conflicts.len(), 1);
        }
    }

    #[test]
    fn retomar_en_worker_da_el_mismo_plan_y_se_puede_cancelar() {
        let (_dir, src, dest) = arbol();
        let req = transfer(false, vec![src.clone()], dest);
        let journal = OpJournal::new(
            "op".into(),
            req.kind.clone(),
            req.conflict,
            plan(&req).unwrap(),
        );
        fs::write(src.join("a.txt"), b"otro contenido").unwrap();
        let expected = crate::ops::resume_plan(&journal);
        assert_eq!(expected.skipped_changed, [src.join("a.txt")]);

        let (rx, _h) = spawn_resume_plan(journal.clone(), CancellationToken::new());
        let msgs = drain(rx);
        assert!(matches!(msgs[0], PlanMsg::Progress { files: 1, .. }));
        assert_eq!(msgs.last(), Some(&PlanMsg::Resumed(expected)));

        let token = CancellationToken::new();
        token.cancel();
        let (rx, _h) = spawn_resume_plan(journal, token);
        assert_eq!(drain(rx), [PlanMsg::Cancelled]);
    }

    #[test]
    fn cancelar_antes_de_empezar_emite_cancelled_y_no_done() {
        let (_dir, src, dest) = arbol();
        let req = transfer(false, vec![src], dest);
        let token = CancellationToken::new();
        token.cancel(); // cancelado ANTES de drenar: el worker corta de inmediato
        let (rx, _h) = spawn_plan(req, token);
        let msgs = drain(rx);
        assert!(
            msgs.iter().any(|m| matches!(m, PlanMsg::Cancelled)),
            "emite Cancelled: {msgs:?}"
        );
        assert!(
            !msgs.iter().any(|m| matches!(m, PlanMsg::Done { .. })),
            "NO emite Done si se canceló"
        );
    }

    #[test]
    fn origen_inexistente_emite_failed() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("no_existe");
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let req = transfer(false, vec![src], dest);
        let token = CancellationToken::new();
        let (rx, _h) = spawn_plan(req, token);
        let msgs = drain(rx);
        assert!(
            msgs.iter()
                .any(|m| matches!(m, PlanMsg::Failed(PlanError::SourceUnreadable(_)))),
            "origen ilegible → Failed(SourceUnreadable): {msgs:?}"
        );
    }

    #[test]
    fn delete_recorre_arbol_y_reporta_items_y_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("borrar");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("a.txt"), b"123").unwrap();
        let sub = root.join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("b.bin"), b"12345").unwrap();
        let req = OpRequest {
            kind: OpKind::Delete { to_trash: false },
            sources: vec![root.clone()],
            dest_dir: None,
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let token = CancellationToken::new();
        let (rx, _h) = spawn_plan(req, token);
        let msgs = drain(rx);
        let plan = msgs
            .iter()
            .find_map(|m| match m {
                PlanMsg::Done { plan, .. } => Some(plan),
                _ => None,
            })
            .expect("emite el plan final");
        assert_eq!(plan.total_files, 4); // dos archivos + dos carpetas
        assert_eq!(plan.total_bytes, 8);
        assert_eq!(
            plan.steps.last().map(|s| s.to.as_path()),
            Some(root.as_path())
        );
        assert!(msgs.iter().any(|m| matches!(m, PlanMsg::Progress { .. })));
    }

    #[test]
    fn move_tambien_recorre_arbol_y_emite_progress() {
        // Move es transfer: pasa por el camino con recorrido y progreso (no por el O(1)).
        let (_dir, src, dest) = arbol();
        let req = transfer(true, vec![src], dest);
        let token = CancellationToken::new();
        let (rx, _h) = spawn_plan(req, token);
        let msgs = drain(rx);
        let done = msgs
            .iter()
            .find_map(|m| match m {
                PlanMsg::Done { plan, .. } => Some(plan.clone()),
                _ => None,
            })
            .expect("emite Done");
        assert_eq!(done.total_files, 4);
        assert!(
            msgs.iter().any(|m| matches!(m, PlanMsg::Progress { .. })),
            "Move recorre el árbol y emite Progress: {msgs:?}"
        );
    }

    #[test]
    fn destino_dentro_de_origen_emite_failed() {
        let (_dir, src, _dest) = arbol();
        let dest_dentro = src.join("sub"); // copiar una carpeta DENTRO de sí misma
        let req = transfer(false, vec![src], dest_dentro);
        let token = CancellationToken::new();
        let (rx, _h) = spawn_plan(req, token);
        let msgs = drain(rx);
        assert!(
            msgs.iter()
                .any(|m| matches!(m, PlanMsg::Failed(PlanError::DestInsideSource))),
            "destino dentro del origen → Failed(DestInsideSource): {msgs:?}"
        );
        assert!(!msgs.iter().any(|m| matches!(m, PlanMsg::Done { .. })));
    }

    #[test]
    fn rename_con_nombre_invalido_emite_failed() {
        // Op O(1) que falla: el worker emite Failed (no Done) por el camino directo.
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        fs::write(&f, b"x").unwrap();
        let req = OpRequest {
            kind: OpKind::Rename {
                new_name: "no/vale".to_string(),
            },
            sources: vec![f],
            dest_dir: None,
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let token = CancellationToken::new();
        let (rx, _h) = spawn_plan(req, token);
        let msgs = drain(rx);
        assert!(
            msgs.iter()
                .any(|m| matches!(m, PlanMsg::Failed(PlanError::InvalidName(_)))),
            "nombre inválido → Failed(InvalidName): {msgs:?}"
        );
    }

    #[test]
    fn receptor_caido_no_paniquea_y_worker_termina() {
        // La UI puede morir/cerrarse sin drenar el canal: todos los `send` fallan, pero el
        // worker NO debe paniquear y el JoinHandle debe terminar limpio.
        let (_dir, src, dest) = arbol();
        let req = transfer(false, vec![src], dest);
        let token = CancellationToken::new();
        let (rx, handle) = spawn_plan(req, token);
        drop(rx); // receptor caído de inmediato
        assert!(
            handle.join().is_ok(),
            "el worker debe terminar sin panic aunque el receptor esté caído"
        );
    }

    #[test]
    fn receptor_caido_en_camino_o1_tampoco_paniquea() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        fs::write(&f, b"x").unwrap();
        let req = OpRequest {
            kind: OpKind::Delete { to_trash: false },
            sources: vec![f],
            dest_dir: None,
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let token = CancellationToken::new();
        let (rx, handle) = spawn_plan(req, token);
        drop(rx);
        assert!(handle.join().is_ok());
    }

    #[test]
    fn cancelar_a_mitad_de_planificacion_termina_limpio() {
        // Cancelación MIENTRAS el worker recorre el árbol (no antes de empezar): el worker
        // debe terminar siempre con un mensaje terminal (Cancelled o Done si ganó la carrera)
        // y el JoinHandle debe cerrar limpio. El assert es laxo a propósito: la carrera es
        // inherente, lo exigible es que nunca se cuelgue ni paniquee.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("grande");
        fs::create_dir(&src).unwrap();
        for i in 0..500 {
            fs::write(src.join(format!("f{i:04}.txt")), b"datos").unwrap();
        }
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let req = transfer(false, vec![src], dest);
        let token = CancellationToken::new();
        let (rx, handle) = spawn_plan(req, token.clone());

        // Espera el primer Progress (garantiza que el escaneo ya arrancó) y cancela ahí.
        loop {
            match rx.recv() {
                Ok(PlanMsg::Progress { .. }) => {
                    token.cancel();
                    break;
                }
                Ok(_) => {}
                Err(_) => break, // el worker terminó antes de emitir Progress (no esperado)
            }
        }
        let cola: Vec<PlanMsg> = rx.iter().collect();
        assert!(
            handle.join().is_ok(),
            "el worker debe terminar limpio tras cancelar a mitad"
        );
        let ultimo = cola.last();
        assert!(
            matches!(
                ultimo,
                Some(PlanMsg::Cancelled) | Some(PlanMsg::Done { .. })
            ),
            "el último mensaje es terminal (Cancelled o Done): {ultimo:?}"
        );
    }
}
