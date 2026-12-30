// Naygo — ejecución de operaciones ZIP dentro del controlador de operaciones.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Mantiene aislado el worker de comprimir/extraer. Reutiliza el contrato de
// `ActiveOp`, por lo que el panel, la cancelación y los conflictos se comportan
// igual que para una copia o movimiento normal.

use super::*;

impl OpsCtrl {
    /// Lanza el worker de comprimir/extraer. Reusa el MISMO canal/panel/cancelación que las ops
    /// normales: crea una `ActiveOp` con `rx` vivo (como `spawn_op`), de modo que `pump_ops` drene
    /// su progreso y la cancelación por id funcione igual que para Copy/Move. La diferencia con
    /// `spawn_op` es que NO hay plan ni motor (`engine::spawn`): el trabajo (escaneo + compresión/
    /// extracción) corre dentro del hilo del worker, que habla por el mismo `OpMsg` channel.
    ///
    /// `record_undo`: si es `true`, el worker calcula las `UndoAction` SEGURAS (ver `zip_undo_rx`)
    /// y las manda por un canal aparte; `pump_ops` las recoge al recibir `Done` y arma el
    /// `UndoEntry`. El deshacer trashea SOLO lo que la op CREÓ: el .zip al comprimir; al extraer,
    /// solo las rutas nuevas (nunca archivos/carpetas preexistentes del usuario).
    pub(super) fn spawn_zip_op(
        &mut self,
        id: u64,
        req: OpRequest,
        label: String,
        record_undo: bool,
        staging_guards: Vec<naygo_platform::drop_target::StagedDrop>,
    ) {
        use naygo_core::archive_ops::{
            compress_zip, compress_zip_relative, extract_zip_into, ExtractConflict,
            ExtractConflictInfo,
        };
        let token = CancellationToken::new();
        let (tx, rx) = std::sync::mpsc::channel::<OpMsg>();
        // Canal de conflicto REAL para la extracción: el worker emite `OpMsg::Conflict` al chocar un
        // archivo y se BLOQUEA en `conflict_rx` esperando la decisión del usuario; `pump_ops` la
        // enruta de vuelta por `conflict_tx` (vía `resolve_conflict`). Para comprimir, el canal no se
        // usa: el `dest_name` ya viene DESAMBIGUADO desde `name_confirm` (`unique_zip_name`), así que
        // crear el `.zip` nunca pisa un archivo preexistente y no hay conflicto que preguntar. Se crea
        // igual para poblar `ActiveOp`.
        let (conflict_tx, conflict_rx) = std::sync::mpsc::channel::<ConflictDecision>();
        // Canal de UNA muestra para el inverso (deshacer) del zip: el worker lo calcula desde los
        // `ArchiveOpItem` (que traen `created`) y lo manda; `pump_ops` lo drena al `Done`. Solo se
        // engancha si `record_undo` (si no, ni se ofrece deshacer).
        let (undo_tx, undo_rx) = std::sync::mpsc::channel::<Vec<UndoAction>>();

        // Datos que el worker necesita (clonados antes de mover el closure al hilo).
        let token_worker = token.clone();
        let dest_dir = req.dest_dir.clone().unwrap_or_default();
        let kind = req.kind.clone();
        let sources = req.sources.clone();

        // Registrar la operación con el mismo contrato de `spawn_op`.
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
            request: record_undo.then(|| req.clone()),
            awaiting_conflict: None,
            awaiting_folders: None,
            resume_skipped: 0,
            started_at: None,
            last_sample: None,
            peak_speed: 0,
            plan_rx: None,
            // El tipo real (Comprimir/Extraer): el panel y el diálogo de conflicto lo usan para el
            // verbo, el ícono y las opciones que se ofrecen. Una op zip nunca pasa por
            // `pump_planning` (no tiene `plan_rx`), único otro lector de este campo.
            plan_kind: req.kind.clone(),
            plan_record_undo: false,
            scan_files: 0,
            scan_bytes: 0,
            pending_req: None,
            zip_undo_rx: record_undo.then_some(undo_rx),
            trash_receipts_rx: None,
            finished_epoch_secs: None,
            size_map: HashMap::new(),
            directory_sources: Default::default(),
            type_count_cursor: 0,
            type_counts: (0, 0, 0),
            staging_guards,
            current_file: Default::default(),
        });

        std::thread::spawn(move || {
            // `tx` (Sender<OpMsg>) es Clone. Se clona para cada clausura `FnMut` porque ambas lo
            // capturan: `on_progress` por su clon y `on_conflict` por el suyo (una `&mut dyn FnMut`
            // no podría co-capturar el mismo `tx` por valor). El `tx` original queda libre para los
            // mensajes terminales (`Done`/`Cancelled`/`Failed`) al final del worker.
            let tx_progress = tx.clone();
            let tx_conflict = tx.clone();
            // El progreso del zip es por BYTES (no archivos): se manda como `OpProgress` con los
            // contadores de archivos en 0; el panel pinta la barra por el porcentaje de bytes.
            let mut on_progress = |done: u64, total: u64| {
                let _ = tx_progress.send(OpMsg::Progress(OpProgress {
                    bytes_done: done,
                    bytes_total: total,
                    files_done: 0,
                    files_total: 0,
                    current: PathBuf::new(),
                    ..Default::default()
                }));
            };
            let result = match &kind {
                OpKind::Compress { dest_name } => {
                    let dest_zip = dest_dir.join(dest_name);
                    let same_parent =
                        sources
                            .first()
                            .and_then(|p| p.parent())
                            .is_some_and(|parent| {
                                let key = naygo_core::path_identity::key(parent);
                                sources.iter().all(|p| {
                                    p.parent()
                                        .is_some_and(|p| naygo_core::path_identity::key(p) == key)
                                })
                            });
                    let r = if same_parent {
                        compress_zip(&sources, &dest_zip, &mut on_progress, &token_worker)
                    } else {
                        compress_zip_relative(
                            &sources,
                            &dest_dir,
                            &dest_zip,
                            &mut on_progress,
                            &token_worker,
                        )
                    };
                    if record_undo {
                        // El inverso solo toca el ZIP nuevo; nunca los orígenes.
                        // Huella del ZIP recién publicado: deshacer no manda a la Papelera otro
                        // archivo que después ocupe ese nombre. Sin poder leerla, se bloquea.
                        let acts = match &r {
                            Ok(_) => match naygo_core::ops::DestFingerprint::read(&dest_zip) {
                                Ok(Some(fingerprint)) => vec![UndoAction::TrashCreated {
                                    path: dest_zip,
                                    expected: Some(fingerprint),
                                }],
                                _ => vec![UndoAction::Unverifiable { path: dest_zip }],
                            },
                            Err(_) => Vec::new(),
                        };
                        let _ = undo_tx.send(acts);
                    }
                    r
                }
                OpKind::Extract => {
                    let zip = sources.first().cloned().unwrap_or_default();
                    // El lado "nuevo" del diálogo muestra la ENTRADA del zip (tamaño y fecha de su
                    // cabecera), no el archivo existente otra vez. La memoria `sticky` implementa
                    // "aplicar a todos".
                    let mut sticky: Option<ExtractConflict> = None;
                    let zip_for_prompt = zip.clone();
                    let mut on_conflict = |info: &ExtractConflictInfo<'_>| -> ExtractConflict {
                        if let Some(s) = sticky {
                            return s;
                        }
                        let _ = tx_conflict.send(OpMsg::Conflict(extract_conflict_prompt(
                            &zip_for_prompt,
                            info,
                            crate::logging::tz_offset_secs(),
                        )));
                        loop {
                            if token_worker.is_cancelled() {
                                return ExtractConflict::Cancel;
                            }
                            match conflict_rx.recv_timeout(std::time::Duration::from_millis(50)) {
                                Ok(d) => {
                                    let mapped = map_action_to_extract(d.action);
                                    if d.apply_all {
                                        sticky = Some(mapped);
                                    }
                                    return mapped;
                                }
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                    return ExtractConflict::Skip;
                                }
                            }
                        }
                    };
                    // Lo publicado se acumula entrada por entrada: si la extracción se cancela
                    // o falla a mitad, lo que ya quedó en el destino igual se puede deshacer.
                    let mut items = Vec::new();
                    let r = extract_zip_into(
                        &zip,
                        &dest_dir,
                        &mut on_conflict,
                        &mut on_progress,
                        &token_worker,
                        // Sin «Sobrescribir», publicar nunca pisa un destino que apareció
                        // mientras se extraía (MoveFileExW sin REPLACE_EXISTING).
                        &naygo_platform::move_rename::PlatformNoReplaceRename,
                        &mut items,
                    );
                    if record_undo {
                        let _ = undo_tx.send(zip_undo_actions_from_items(&items));
                    }
                    match r {
                        Ok(()) => Ok(items),
                        // El panel muestra lo que alcanzó a extraerse antes de cancelar.
                        Err(naygo_core::archive_ops::ArchiveError::Cancelled) => {
                            let _ = tx.send(OpMsg::Cancelled(zip_summary(items)));
                            return;
                        }
                        Err(error) => Err(error),
                    }
                }
                // Este módulo solo recibe Compress/Extract. Reportar, en vez de panic, evita que
                // una op quede colgada si el invariante se rompe.
                other => {
                    let _ = tx.send(OpMsg::Failed(format!(
                        "worker de zip recibió un tipo de operación no soportado: {other:?}"
                    )));
                    return;
                }
            };
            match result {
                Ok(items) => {
                    let _ = tx.send(OpMsg::Done(zip_summary(items)));
                }
                Err(naygo_core::archive_ops::ArchiveError::Cancelled) => {
                    let _ = tx.send(OpMsg::Cancelled(zip_summary(Vec::new())));
                }
                Err(e) => {
                    let _ = tx.send(OpMsg::Failed(e.to_string()));
                }
            }
        });
    }
}

/// Prompt de conflicto de una extracción: el lado existente se lee del disco y el entrante sale
/// de la cabecera de la entrada (`info`). Su ruta "entrante" es `<zip>\<entrada>`, solo para
/// mostrar el nombre y de dónde viene.
///
/// Fecha: ZIP guarda la hora DOS local de quien lo creó, sin zona (`modified_wall_clock`). La
/// convención (Explorador de Windows, 7-Zip) es mostrarla tal cual como hora local. El diálogo
/// convierte de UTC a local sumando `tz_offset_secs`, así que aquí se RESTA ese mismo desfase:
/// la hora que ve el usuario es exactamente la de pared guardada en el zip. Usa el desfase
/// actual (no el de esa fecha): con horario de verano la hora mostrada es la del zip igual,
/// porque la resta y la suma se cancelan.
pub(super) fn extract_conflict_prompt(
    zip: &Path,
    info: &naygo_core::archive_ops::ExtractConflictInfo<'_>,
    tz_offset_secs: i64,
) -> ConflictPrompt {
    let incoming_utc = info
        .modified_wall_clock
        .and_then(|wall| u64::try_from(wall as i64 - tz_offset_secs).ok());
    ConflictPrompt::with_incoming_meta(
        info.target.to_path_buf(),
        zip.join(info.entry_name),
        info.size,
        incoming_utc,
        info.is_dir,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use naygo_core::archive_ops::ExtractConflictInfo;

    #[test]
    fn prompt_de_extraccion_muestra_la_entrada_y_no_el_existente() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("dato.txt");
        std::fs::write(&existing, b"viejo").unwrap();
        let zip = dir.path().join("paquete.zip");
        let entry = PathBuf::from("sub").join("dato.txt");
        let info = ExtractConflictInfo {
            target: &existing,
            entry_name: &entry,
            size: 4096,
            modified_wall_clock: Some(1_710_498_620),
            is_dir: false,
        };
        // Chile en verano: UTC-3.
        let prompt = extract_conflict_prompt(&zip, &info, -3 * 3600);
        assert_eq!(prompt.existing, existing);
        assert_eq!(prompt.existing_size, 5);
        assert_eq!(prompt.incoming, zip.join("sub").join("dato.txt"));
        assert_eq!(
            prompt.incoming_size, 4096,
            "tamaño de la ENTRADA, no del existente"
        );
        // UTC = hora de pared − desfase; el diálogo vuelve a sumar el desfase al mostrar.
        assert_eq!(prompt.incoming_modified, Some(1_710_498_620 + 3 * 3600));
        assert!(!prompt.incoming_is_dir);
    }

    #[test]
    fn prompt_de_extraccion_sin_fecha_valida_queda_sin_fecha() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("a.bin");
        std::fs::write(&existing, b"x").unwrap();
        let entry = PathBuf::from("a.bin");
        let info = ExtractConflictInfo {
            target: &existing,
            entry_name: &entry,
            size: 1,
            modified_wall_clock: None,
            is_dir: false,
        };
        let prompt = extract_conflict_prompt(&dir.path().join("z.zip"), &info, 0);
        assert_eq!(prompt.incoming_modified, None);
    }
}
