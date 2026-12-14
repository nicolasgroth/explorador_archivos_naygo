// Naygo — ejecución y restauración de borrados por lote en la Papelera.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// La Papelera es una operación Shell y no una copia normal: este módulo adapta
// su progreso y sus recibos al contrato común de `ActiveOp`.

use super::*;

/// Transforma los fallos indexados del worker Shell al resumen por origen de la UI. La ruta del
/// recibo puede estar normalizada a absoluta; el índice evita compararla con una entrada relativa.
fn partial_trash_items(
    sources: &[PathBuf],
    failures: &[naygo_platform::trash::TrashItemFailure],
) -> (Vec<OpItem>, usize) {
    let items = sources
        .iter()
        .cloned()
        .enumerate()
        .map(|(source_index, path)| {
            let outcome = failures
                .iter()
                .find(|failure| failure.source_index == source_index)
                .map(|failure| OpOutcome::Failed(failure.detail.clone()))
                .unwrap_or(OpOutcome::Done);
            OpItem::new(path.clone(), outcome, Some(path))
        })
        .collect();
    let succeeded = sources.len().saturating_sub(failures.len());
    (items, succeeded)
}

/// Resultado por recibo de una restauración que terminó con error: `restored[i]` dice si el
/// recibo `i` volvió (lo informa la plataforma). Lo que volvió sale de la entrada; el resto queda
/// fallido con el error (y en el historial).
fn restore_outcomes(
    receipts: &[naygo_platform::trash::TrashReceipt],
    restored: &[bool],
    error: &str,
) -> Vec<OpItem> {
    receipts
        .iter()
        .enumerate()
        .map(|(index, receipt)| {
            let outcome = if restored.get(index).copied().unwrap_or(false) {
                OpOutcome::Done
            } else {
                OpOutcome::Failed(error.to_string())
            };
            OpItem::new(receipt.original.clone(), outcome, None)
        })
        .collect()
}

impl OpsCtrl {
    /// Restaura una entrada previamente enviada a Papelera sin bloquear la UI. Devuelve el id
    /// estable de la op (`None` si no había nada que restaurar).
    pub fn start_trash_restore(
        &mut self,
        receipts: Vec<naygo_platform::trash::TrashReceipt>,
        label: String,
    ) -> Option<u64> {
        if receipts.is_empty() {
            return None;
        }
        self.prune_finished();
        let id = self.alloc_op_id();
        let token = CancellationToken::new();
        let (tx, rx) = std::sync::mpsc::channel::<OpMsg>();
        let (conflict_tx, _conflict_rx) = std::sync::mpsc::channel::<ConflictDecision>();
        let items: Vec<OpItem> = receipts
            .iter()
            .map(|receipt| OpItem::new(receipt.original.clone(), OpOutcome::Done, None))
            .collect();
        std::thread::spawn(move || {
            let items = match naygo_platform::trash::restore_from_trash_reporting(&receipts) {
                Ok(()) => items,
                Err(failure) => {
                    let detail = failure.error.to_string();
                    crate::logging::log_line(&format!("restaurar desde la Papelera: {detail}"));
                    restore_outcomes(&receipts, &failure.restored, &detail)
                }
            };
            // Siempre un resumen por recibo: lo restaurado sale de la entrada y lo fallido queda.
            let _ = tx.send(OpMsg::Done(OpSummary {
                bytes_done: 0,
                elapsed_secs: 0.0,
                items,
                stepwise_dirs: Vec::new(),
                created_dirs: Vec::new(),
            }));
        });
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
            finished: Default::default(),
        });
        Some(id)
    }

    /// Promueve un borrado a papelera ya escaneado a un worker Shell observable.
    pub(super) fn promote_planning_to_trash(
        &mut self,
        idx: usize,
        plan: OpPlan,
        request: Option<OpRequest>,
    ) {
        let token = self.active_ops[idx].token.clone();
        let sources = request
            .as_ref()
            .map(|r| r.sources.clone())
            .unwrap_or_default();
        let total_bytes = plan.total_bytes;
        // Papelera de Deshacer: qué se manda se decide en el worker, recomprobando cada huella
        // justo antes de enviar (lo que cambió queda omitido con su motivo).
        let guarded = request.as_ref().and_then(|req| match &req.kind {
            OpKind::TrashIfUnchanged { targets } => Some(targets.clone()),
            _ => None,
        });
        let current = sources.first().cloned().unwrap_or_default();
        let (tx, rx) = std::sync::mpsc::channel::<OpMsg>();
        let (receipt_tx, receipt_rx) = std::sync::mpsc::channel();
        let worker_token = token.clone();
        let _ = std::thread::Builder::new()
            .name("naygo-trash".into())
            .spawn(move || {
                let (sources, skipped) = match guarded {
                    Some(targets) => {
                        let resolved = naygo_core::ops::undo::resolve_guarded_trash(&targets);
                        (resolved.paths, resolved.skipped)
                    }
                    None => (sources, Vec::new()),
                };
                // IFileOperation recibe y recicla los ORÍGENES de primer nivel de manera atómica.
                // El plan recursivo sirve para estimar bytes, pero no puede ser la fuente de verdad
                // del resumen: si el Shell rechaza el directorio raíz, no se deben informar sus
                // hijos como eliminados. Este vector conserva el diagnóstico aunque el plan sea
                // vacío.
                let total_items = sources.len();
                let completed_items: Vec<OpItem> = sources
                    .iter()
                    .cloned()
                    .map(|path| OpItem::new(path.clone(), OpOutcome::Done, Some(path)))
                    .collect();
                let failed_items = |error: &str| {
                    sources
                        .iter()
                        .cloned()
                        .map(|path| {
                            OpItem::new(
                                path.clone(),
                                OpOutcome::Failed(error.to_string()),
                                Some(path),
                            )
                        })
                        .collect::<Vec<_>>()
                };
                let (progress_tx, progress_rx) =
                    std::sync::mpsc::channel::<naygo_platform::trash::TrashProgress>();
                let progress_out = tx.clone();
                let progress_current = current.clone();
                let bridge = std::thread::spawn(move || {
                    while let Ok(p) = progress_rx.recv() {
                        let total = p.work_total.max(1) as u64;
                        let done = (p.work_done as u64).min(total);
                        let _ = progress_out.send(OpMsg::Progress(OpProgress {
                            bytes_done: total_bytes.saturating_mul(done) / total,
                            bytes_total: total_bytes,
                            files_done: total_items.saturating_mul(done as usize) / total as usize,
                            files_total: total_items,
                            current: progress_current.clone(),
                        }));
                    }
                });
                let cancel_token = worker_token.clone();
                // Si la recomprobación no dejó nada, no se llama al Shell.
                let result = if sources.is_empty() {
                    drop(progress_tx);
                    Ok(Vec::new())
                } else {
                    naygo_platform::trash::move_to_trash_with_progress(
                        &sources,
                        progress_tx,
                        std::sync::Arc::new(move || cancel_token.is_cancelled()),
                    )
                };
                let _ = bridge.join();
                let (receipts, mut items, successful_count, error_detail) = match result {
                    Ok(receipts) => (receipts, completed_items, total_items, None),
                    Err(naygo_platform::trash::TrashError::Partial { receipts, failures }) => {
                        let (items, succeeded) = partial_trash_items(&sources, &failures);
                        let detail = failures
                            .iter()
                            .map(|failure| {
                                format!("{}: {}", failure.original.display(), failure.detail)
                            })
                            .collect::<Vec<_>>()
                            .join("; ");
                        (receipts, items, succeeded, Some(detail))
                    }
                    Err(error) => {
                        let detail = error.to_string();
                        (Vec::new(), failed_items(&detail), 0, Some(detail))
                    }
                };
                items.extend(skipped);
                if !receipts.is_empty() {
                    let _ = receipt_tx.send(receipts);
                }
                if let Some(detail) = error_detail {
                    crate::logging::log_line(&format!(
                        "Papelera completó {successful_count}/{} ítem(s): {detail}",
                        sources.len()
                    ));
                }
                let summary = OpSummary {
                    bytes_done: if successful_count == total_items {
                        total_bytes
                    } else {
                        // El Shell no informa un tamaño fiable para los elementos parciales.
                        0
                    },
                    elapsed_secs: 0.0,
                    items,
                    stepwise_dirs: Vec::new(),
                    created_dirs: Vec::new(),
                };
                if successful_count == total_items {
                    let _ = tx.send(OpMsg::Progress(OpProgress {
                        bytes_done: total_bytes,
                        bytes_total: total_bytes,
                        files_done: total_items,
                        files_total: total_items,
                        current,
                    }));
                }
                if worker_token.is_cancelled() {
                    let _ = tx.send(OpMsg::Cancelled(summary));
                } else {
                    let _ = tx.send(OpMsg::Done(summary));
                }
            });
        let op = &mut self.active_ops[idx];
        op.rx = Some(rx);
        op.request = request;
        op.size_map = size_map_of(&plan);
        op.directory_sources = directory_sources_of(&plan);
        op.plan_rx = None;
        op.scan_files = 0;
        op.scan_bytes = 0;
        op.trash_receipts_rx = Some(receipt_rx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restauracion_con_error_conserva_lo_que_si_volvio() {
        let receipt = |path: &str| naygo_platform::trash::TrashReceipt {
            original: PathBuf::from(path),
            trashed_path: None,
        };
        let receipts = vec![
            receipt("Z:/a.txt"),
            receipt("Z:/b.txt"),
            receipt("Z:/c.txt"),
        ];
        // Lo informa la plataforma por índice; no se deduce por lo que haya en disco.
        let items = restore_outcomes(&receipts, &[true, false, false], "falló");
        assert_eq!(items[0].outcome, OpOutcome::Done);
        assert_eq!(items[0].dest, PathBuf::from("Z:/a.txt"));
        assert_eq!(items[1].outcome, OpOutcome::Failed("falló".into()));
        assert_eq!(items[2].outcome, OpOutcome::Failed("falló".into()));
        // Un informe más corto que el lote no inventa restaurados.
        let items = restore_outcomes(&receipts, &[true], "falló");
        assert_eq!(items[2].outcome, OpOutcome::Failed("falló".into()));
    }

    #[test]
    fn papelera_reencolada_en_modo_cola_va_al_shell_y_no_al_motor() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.txt");
        std::fs::write(&file, b"editado despues").unwrap();
        let other = tmp.path().join("otra.bin");
        std::fs::write(&other, vec![7u8; 999]).unwrap();
        let stale = naygo_core::ops::DestFingerprint::read(&other)
            .unwrap()
            .unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.ops_mode = OpsMode::Queue;
        let req = naygo_core::ops::OpRequest {
            kind: OpKind::TrashIfUnchanged {
                targets: vec![naygo_core::ops::undo::TrashTarget::File {
                    path: file.clone(),
                    expected: Some(stale),
                }],
            },
            sources: vec![file.clone()],
            dest_dir: None,
            conflict: naygo_core::ops::ConflictPolicy::FailIfOccupied,
            guards: Vec::new(),
        };
        c.start_op(req, "Papelera".into(), true);
        // Mientras se planifica, otra op ocupa el turno: la Papelera vuelve a la cola.
        let mut busy = crate::ops_ctrl::test_active_op(9_999);
        let (busy_tx, busy_rx) = std::sync::mpsc::channel::<OpMsg>();
        busy.rx = Some(busy_rx);
        c.active_ops.push(busy);
        for _ in 0..4000 {
            c.pump_ops();
            if c.active_ops
                .iter()
                .any(|o| o.label == "Papelera" && o.pending.is_some())
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(
            c.active_ops
                .iter()
                .any(|o| o.label == "Papelera" && o.pending.is_some()),
            "la Papelera volvió a la cola"
        );
        drop(busy_tx);
        for _ in 0..8000 {
            if c.pump_ops() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let op = c
            .active_ops
            .iter()
            .find(|o| o.label == "Papelera")
            .expect("op de Papelera");
        assert!(op.plan_record_undo, "conserva si registra su deshacer");
        let items = &op.summary.as_ref().expect("terminó").items;
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].outcome, OpOutcome::Skipped);
        assert!(matches!(
            items[0]
                .skip_reason
                .as_deref()
                .and_then(naygo_core::ops::parse_failure),
            Some(naygo_core::ops::OpFailure::ChangedSinceOperation { .. })
        ));
        assert!(file.exists(), "lo editado no se tocó");
    }

    /// De punta a punta: el usuario manda un archivo a la Papelera en modo cola, la op vuelve a la
    /// cola mientras otra trabaja y, al llegarle el turno, la Papelera de verdad la recicla y el
    /// historial gana su «restaurar desde la Papelera». Usa la Papelera real (y la deja limpia).
    #[cfg(windows)]
    #[test]
    fn papelera_del_usuario_reencolada_deja_su_restauracion_en_el_historial() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a-la-papelera.txt");
        std::fs::write(&file, b"contenido").unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.ops_mode = OpsMode::Queue;
        c.start_op(
            naygo_core::ops::delete(vec![file.clone()], true),
            "Papelera".into(),
            true,
        );
        let mut busy = crate::ops_ctrl::test_active_op(9_998);
        let (busy_tx, busy_rx) = std::sync::mpsc::channel::<OpMsg>();
        busy.rx = Some(busy_rx);
        c.active_ops.push(busy);
        for _ in 0..4000 {
            c.pump_ops();
            if c.active_ops
                .iter()
                .any(|o| o.label == "Papelera" && o.pending.is_some())
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(c
            .active_ops
            .iter()
            .any(|o| o.label == "Papelera" && o.pending.is_some()));
        drop(busy_tx);
        for _ in 0..20_000 {
            if c.pump_ops() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!file.exists(), "se recicló");
        let receipts: Vec<naygo_platform::trash::TrashReceipt> = c
            .undo_history
            .iter()
            .flat_map(|entry| super::super::undo_run::trash_restore_receipts(&entry.actions))
            .collect();
        // Limpieza antes de afirmar: el archivo vuelve de la Papelera del usuario.
        let restored = naygo_platform::trash::restore_from_trash(&receipts);
        assert_eq!(receipts.len(), 1, "{:?}", c.undo_history);
        assert!(restored.is_ok(), "{restored:?}");
        assert_eq!(std::fs::read(&file).unwrap(), b"contenido");
    }

    #[test]
    fn resultados_parciales_mapean_por_indice_si_la_ruta_es_relativa() {
        let sources = vec![
            PathBuf::from(r"docs\ok.txt"),
            PathBuf::from(r"docs\fail.txt"),
        ];
        let failures = vec![naygo_platform::trash::TrashItemFailure {
            source_index: 1,
            original: PathBuf::from(r"C:\work\docs\fail.txt"),
            detail: "acceso denegado".to_string(),
        }];

        let (items, succeeded) = partial_trash_items(&sources, &failures);

        assert_eq!(succeeded, 1);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].src.as_ref(), Some(&sources[0]));
        assert!(matches!(items[0].outcome, OpOutcome::Done));
        assert_eq!(items[1].src.as_ref(), Some(&sources[1]));
        assert!(matches!(
            &items[1].outcome,
            OpOutcome::Failed(detail) if detail == "acceso denegado"
        ));
    }
}
