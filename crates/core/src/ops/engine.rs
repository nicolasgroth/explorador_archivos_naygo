// Naygo — motor de operaciones: ejecuta un OpPlan en un worker, cancelable.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Ejecuta los pasos de un `OpPlan` copiando archivos POR BUFFERS (cancelable a
//! media copia), emitiendo `OpMsg` por canal. Un error de un paso no aborta la op
//! (se registra en el summary). Cancelar borra el parcial del archivo en curso.
//! Papelera: NO aquí (solo borrado permanente); la papelera la hace `platform`.
//! Conflictos: la UI los resuelve antes de spawnear (el motor recibe pasos limpios).

use super::journal::{JournalSeed, JournalWriter};
use super::{
    ConflictAction, ConflictDecision, ConflictPolicy, ConflictPrompt, DestState, NewFileContent,
    OpItem, OpKind, OpMsg, OpOutcome, OpPlan, OpProgress, OpStep, OpSummary,
};
use crate::cancel::CancellationToken;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};

/// Tamaño de buffer para copiar (y granularidad de cancelación dentro de un archivo).
const BUF_SIZE: usize = 256 * 1024;

/// Lanza la ejecución de un `OpPlan` en un hilo worker. Devuelve el extremo de
/// recepción del canal de mensajes y el `JoinHandle` del worker.
///
/// El worker emite `OpMsg::Progress` mientras trabaja y, al terminar, un único
/// `OpMsg::Cancelled(summary)` (si se canceló) o `OpMsg::Done(summary)`.
///
/// `conflict` es la política a aplicar ante un destino ya existente. En el modelo
/// de ops-A la UI resuelve los conflictos *antes* de spawnear, así que `conflict_rx`
/// queda sin uso (reservado para ops-B); la política se respeta directamente aquí.
///
/// `journal`: si la op debe poder retomarse tras un cierre inesperado. El worker lo crea antes
/// del primer paso, porque leer la huella de cada origen es I/O.
pub fn spawn(
    plan: OpPlan,
    kind: OpKind,
    conflict: ConflictPolicy,
    token: CancellationToken,
    conflict_rx: Receiver<ConflictDecision>,
    journal: Option<JournalSeed>,
) -> (Receiver<OpMsg>, std::thread::JoinHandle<()>) {
    spawn_with_no_replace_rename(
        plan,
        kind,
        conflict,
        token,
        conflict_rx,
        journal,
        std::sync::Arc::new(NativeNoReplaceRename),
    )
}

/// Lanza el motor con la operación de plataforma que publica movimientos rápidos sin reemplazar.
/// La UI debe usar esta entrada cuando la plataforma ofrece una implementación atómica; `core`
/// conserva `spawn` para consumidores autónomos y tests.
pub fn spawn_with_no_replace_rename(
    plan: OpPlan,
    kind: OpKind,
    conflict: ConflictPolicy,
    token: CancellationToken,
    conflict_rx: Receiver<ConflictDecision>,
    journal: Option<JournalSeed>,
    no_replace_rename: std::sync::Arc<dyn NoReplaceRename>,
) -> (Receiver<OpMsg>, std::thread::JoinHandle<()>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let mut journal = journal.and_then(|seed| seed.open(&kind, conflict, &plan, &token));
        let summary = run_plan_with_no_replace_rename(
            &plan,
            &kind,
            conflict,
            &token,
            &tx,
            &conflict_rx,
            journal.as_mut(),
            no_replace_rename.as_ref(),
        );
        if let Some(w) = journal.as_mut() {
            w.flush();
        }
        let final_msg = if token.is_cancelled() {
            OpMsg::Cancelled(summary)
        } else {
            OpMsg::Done(summary)
        };
        let _ = tx.send(final_msg);
    });
    (rx, handle)
}

/// Ejecuta todos los pasos de un `OpPlan` de forma síncrona, emitiendo progreso por
/// `tx`. Devuelve el `OpSummary` (no envía el mensaje final: eso lo hace `spawn`).
///
/// Reglas:
/// - Un paso que falla NO aborta la op: se registra como `OpOutcome::Failed` y se
///   sigue con el siguiente.
/// - La cancelación se chequea antes de cada paso y dentro de la copia (cada 256KB).
///   Una copia cancelada a media máquina borra el archivo parcial.
/// - Conflictos (destino existe): según `conflict` — Skip salta, Overwrite reemplaza,
///   Rename elige un nombre libre con `dedup_name`, Ask se trata como Overwrite (la
///   resolución real de Ask ocurre en la UI antes de spawnear, así que una llamada
///   directa al motor con Ask sobrescribe).
///
/// `_conflict_rx` queda reservado para ops-B (no se usa en ops-A).
pub fn run_plan(
    plan: &OpPlan,
    kind: &OpKind,
    conflict: ConflictPolicy,
    token: &CancellationToken,
    tx: &Sender<OpMsg>,
    conflict_rx: &Receiver<ConflictDecision>,
    journal: Option<&mut JournalWriter>,
) -> OpSummary {
    run_plan_with_no_replace_rename(
        plan,
        kind,
        conflict,
        token,
        tx,
        conflict_rx,
        journal,
        &NativeNoReplaceRename,
    )
}

/// Variante de [`run_plan`] que recibe el renombrado atómico de la plataforma.
#[allow(clippy::too_many_arguments)] // Mantiene juntas las dependencias explícitas de una ejecución.
pub fn run_plan_with_no_replace_rename(
    plan: &OpPlan,
    kind: &OpKind,
    conflict: ConflictPolicy,
    token: &CancellationToken,
    tx: &Sender<OpMsg>,
    conflict_rx: &Receiver<ConflictDecision>,
    mut journal: Option<&mut JournalWriter>,
    no_replace_rename: &dyn NoReplaceRename,
) -> OpSummary {
    let start = std::time::Instant::now();
    let mut summary = OpSummary::default();
    let mut files_done = 0usize;
    // Lo saltado (por «Saltar» o por la decisión de un conflicto) y lo fallido sale del total: la
    // barra llega al 100 % sin contar como copiado algo que no se copió.
    let mut dropped_bytes = 0u64;
    let mut files_dropped = 0usize;
    // Último total avisado: si el último archivo falla, falta avisar el definitivo.
    let mut announced_total = plan.total_bytes;
    let mut files_skipped = 0usize;
    // Mayor prefijo CONTIGUO de pasos resueltos (Done/Skipped). Solo este avanza el
    // journal: si un paso falla, dejamos de avanzar el cursor para el resto de la op,
    // de modo que ese paso (y los siguientes) se vuelvan a intentar al retomar tras un
    // crash, en vez de darse por hechos. Re-hacer un paso es seguro (idempotente bajo
    // Overwrite).
    let mut journal_cursor = 0usize;
    let mut barrier_hit = false;
    // Acción elegida con "aplicar a todos" en un conflicto interactivo (ops-B): mientras
    // sea `Some`, los choques siguientes la usan sin volver a preguntar.
    let mut applied_all: Option<ConflictAction> = None;
    // Un Replace de carpeta se construye junto al destino y se publica al final. Hasta entonces
    // el destino anterior y el origen de Move permanecen intactos. Los temporales comparten
    // volumen con el destino, de modo que la publicación final es un rename sin reemplazo.
    let mut replacements =
        match prepare_tree_replacements(plan, token, &mut summary, no_replace_rename) {
            Ok(replacements) => replacements,
            Err(()) => {
                summary.elapsed_secs = start.elapsed().as_secs_f64();
                return summary;
            }
        };
    let mut execution_plan = plan.clone();
    execution_plan.pre_delete.clear();
    for step in &mut execution_plan.steps {
        for replacement in &replacements {
            if let Some(staged_path) =
                rebase_path(&step.to, &replacement.destination, &replacement.staging)
            {
                step.to = staged_path;
                break;
            }
        }
    }
    let mut step_item_indices = Vec::with_capacity(plan.steps.len());
    // Con huellas (Deshacer) cada origen se recomprueba paso a paso: nada se mueve como unidad
    // sin revisar lo que lleva dentro.
    let mut local_trees = if plan.allow_directory_rename
        && kind.is_move()
        && plan.pre_delete.is_empty()
        && plan.guards.is_empty()
    {
        local_move_trees(plan)
    } else {
        Vec::new()
    };
    // Deshacer una carpeta exige su ruta libre: se comprueba justo antes de su primer paso, para
    // no mezclar su contenido con una carpeta ajena que apareció después de validar.
    let mut roots_to_check = if conflict == ConflictPolicy::FailIfOccupied && kind.is_move() {
        moved_dir_trees(plan)
    } else {
        Vec::new()
    };
    let mut moved_through = 0;
    // Carpetas que creó esta ejecución. En Move la carpeta va DESPUÉS de su contenido (postorden)
    // y la crean antes sus hijos como carpeta padre: sin este registro su paso la vería «ya
    // existente» y deshacer no sabría que es de esta op.
    let mut created_dirs = CreatedDirs::default();
    // Deshacer: huella esperada de cada origen. Se recomprueba justo antes de tocarlo.
    let guards: std::collections::HashMap<_, _> = plan
        .guards
        .iter()
        .map(|(path, fingerprint)| (crate::path_identity::key(path), *fingerprint))
        .collect();

    let skippable = allows_item_skip(plan, kind, conflict);

    for (idx, step) in execution_plan.steps.iter().enumerate() {
        if idx < moved_through {
            continue;
        }
        if token.is_cancelled() {
            break;
        }
        if let Some(tree) = local_trees.pop_if(|tree| tree.start == idx) {
            let root = &plan.steps[tree.end - 1];
            let from = root.from.as_deref().expect("el árbol tiene origen");
            token.wait_if_paused();
            if token.is_cancelled() {
                break;
            }
            // Un destino libre permite mover la carpeta como unidad. Un choque o un
            // cambio de volumen mantiene el comportamiento normal, paso a paso.
            if std::fs::symlink_metadata(from).is_ok_and(|metadata| metadata.is_dir())
                && no_replace_rename.rename_noreplace(from, &root.to).is_ok()
            {
                moved_through = tree.end;
                for child in &plan.steps[tree.clone()] {
                    summary.bytes_done += child.bytes;
                    files_done += usize::from(!child.is_dir);
                }
                let receipt = summary.items.len();
                // El rename sin reemplazo exige un destino libre: la carpeta es nueva.
                summary.items.push(OpItem {
                    is_dir: true,
                    dest_fingerprint: super::DestFingerprint::read_moved_node(&root.to),
                    ..OpItem::new(root.to.clone(), OpOutcome::Done, root.from.clone())
                });
                step_item_indices.resize(tree.end, Some(receipt));
                if !barrier_hit {
                    journal_cursor = tree.end;
                    if let Some(w) = journal.as_deref_mut() {
                        w.record(journal_cursor, std::time::Instant::now());
                        w.flush();
                    }
                }
                let _ = tx.send(OpMsg::Progress(OpProgress {
                    bytes_done: summary.bytes_done,
                    bytes_total: plan.total_bytes.saturating_sub(dropped_bytes),
                    files_done,
                    files_ended: files_done + files_dropped,
                    files_total: plan.total_files,
                    current: root.to.clone(),
                    files_skipped,
                    ..Default::default()
                }));
                continue;
            }
        }
        while roots_to_check.last().is_some_and(|tree| tree.start < idx) {
            roots_to_check.pop();
        }
        if let Some(tree) = roots_to_check.pop_if(|tree| tree.start == idx) {
            let root = &plan.steps[tree.end - 1];
            if std::fs::symlink_metadata(&root.to).is_ok() {
                // Un solo ítem por la carpeta entera: nada de su contenido se tocó.
                moved_through = tree.end;
                for step in &plan.steps[tree] {
                    dropped_bytes += step.bytes;
                    files_dropped += usize::from(!step.is_dir);
                }
                step_item_indices.resize(moved_through, Some(summary.items.len()));
                summary.items.push(OpItem {
                    is_dir: true,
                    ..OpItem::new(
                        root.to.clone(),
                        OpOutcome::Failed(super::destination_occupied_failure(&root.to)),
                        root.from.clone(),
                    )
                });
                barrier_hit = true;
                continue;
            }
        }
        let original_step = &plan.steps[idx];
        // La planificación ya sabe que este paso falla (p. ej. una subcarpeta ilegible): se
        // reporta sin tocar el disco. No se crea el destino ni se retira el origen; en Move la
        // carpeta padre conserva este hijo y `remove_empty_move_source` no puede retirarla.
        // Levanta la barrera del journal igual que cualquier otro fallo.
        if let Some(reason) = &original_step.planned_failure {
            dropped_bytes += original_step.bytes;
            files_dropped += usize::from(!original_step.is_dir);
            step_item_indices.push(Some(summary.items.len()));
            summary.items.push(OpItem::new(
                original_step.to.clone(),
                OpOutcome::Failed(reason.clone()),
                original_step.from.clone(),
            ));
            barrier_hit = true;
            continue;
        }
        // Deshacer: si el origen ya no es el archivo que dejó la operación (se modificó, lo
        // reemplazó otro o no está), no se toca. Queda omitido con el motivo codificado.
        if let Some(reason) = original_step
            .from
            .as_deref()
            .and_then(|from| guard_failure(&guards, from))
        {
            dropped_bytes += original_step.bytes;
            files_dropped += usize::from(!original_step.is_dir);
            step_item_indices.push(Some(summary.items.len()));
            summary.items.push(OpItem {
                skip_reason: Some(reason),
                ..OpItem::new(
                    original_step.to.clone(),
                    OpOutcome::Skipped,
                    original_step.from.clone(),
                )
            });
            continue;
        }
        let staged = replacements.iter().any(|replacement| {
            super::plan::path_starts_with_ci(&original_step.to, &replacement.destination)
        });

        // Un árbol de reemplazo se publica entero o no se publica: sin uno de sus archivos se
        // perdería todo el reemplazo, así que ahí no se ofrece saltar.
        let skip_id = if skippable && !staged && !original_step.is_dir {
            token.begin_item()
        } else {
            0
        };
        let bytes_total = plan.total_bytes.saturating_sub(dropped_bytes);
        announced_total = bytes_total;

        // Progreso antes de tocar este paso.
        let _ = tx.send(OpMsg::Progress(OpProgress {
            bytes_done: summary.bytes_done,
            bytes_total,
            files_done,
            files_ended: files_done + files_dropped,
            files_total: plan.total_files,
            current: original_step.to.clone(),
            verifying: false,
            files_skipped,
            skip_id,
        }));

        // Una pausa vale también entre archivos: al saltar uno en pausa, el siguiente espera aquí
        // aunque no copie bytes (un rename, un enlace o una carpeta) o fuera a preguntar algo.
        token.wait_if_paused();
        if token.is_cancelled() {
            token.end_item();
            break;
        }

        // Acumulados en este punto: lo ya copiado (archivos previos) es el piso del
        // progreso por bytes que emitirá la copia de este archivo.
        let progress = ProgressCtx {
            prev_bytes: summary.bytes_done,
            bytes_total,
            files_done,
            files_ended: files_done + files_dropped,
            files_total: plan.total_files,
            files_skipped,
            skip_id,
        };
        // Los pasos dentro de un árbol de reemplazo siempre copian al staging. Un Move retira
        // sus fuentes sólo tras publicar el árbol completo.
        let staged_move = staged && kind.is_move();
        let step_kind = if staged_move {
            OpKind::Copy
        } else {
            kind.clone()
        };
        // Aunque el paso corra como Copy, pertenece a un Move: sus orígenes se borran al
        // finalizar el árbol, así que la copia debe quedar en disco antes (corte de luz).
        let mut record = StepRecord::default();
        let (record_path, outcome, bytes_added, counts_as_file) = if token.is_item_skipped() {
            // Saltado antes de empezar: ni se toca el disco ni se pregunta por un conflicto.
            (step.to.clone(), OpOutcome::Skipped, 0, true)
        } else {
            exec_step(
                step,
                &step_kind,
                &mut record,
                &mut created_dirs,
                staged_move,
                plan.verify_after_copy,
                &plan.links,
                conflict,
                token,
                tx,
                conflict_rx,
                &mut applied_all,
                progress,
                no_replace_rename,
            )
        };
        let outcome =
            restore_displaced_after_failure(&record_path, outcome, &mut record, no_replace_rename);
        // Sólo cuenta como «lo saltó el usuario» si el paso terminó de verdad sin hacerse: un clic
        // que llega cuando la copia ya está publicada no cambia nada.
        let skipped_by_user =
            outcome == OpOutcome::Skipped && token.is_item_skipped() && !token.is_cancelled();
        token.end_item();
        summary.bytes_done += bytes_added;
        if counts_as_file && matches!(outcome, OpOutcome::Done) {
            files_done += 1;
        }
        if counts_as_file && outcome != OpOutcome::Done {
            // Un movimiento que copió pero no pudo borrar el origen falla con sus bytes ya sumados.
            dropped_bytes += step.bytes.saturating_sub(bytes_added);
            files_dropped += 1;
        }
        if skipped_by_user {
            files_skipped += 1;
            if let Some(w) = journal.as_deref_mut() {
                w.skip_step(original_step);
            }
        }
        let resolved = matches!(outcome, OpOutcome::Done | OpOutcome::Skipped);
        // Huella de lo recién publicado, en su ruta real de este momento (dentro del staging si es
        // un reemplazo de árbol: publicarlo después renombra la carpeta, no el archivo). Ver
        // `published_state`: una carpeta renombrada o un enlace movido llevan la huella del
        // elemento mismo; un archivo sin huella legible queda no verificable.
        let (dest_fingerprint, fingerprint_unreadable, published_dir) =
            if outcome == OpOutcome::Done && kind_publishes_files(kind) && !original_step.is_dir {
                published_state(kind, &record_path)
            } else {
                (None, false, false)
            };
        // «Renombrar el existente»: el archivo que ocupaba el destino quedó apartado. Sin su
        // huella no se podría devolver con seguridad: también cuenta como no verificable.
        let mut fingerprint_unreadable = fingerprint_unreadable;
        let displaced = match record.displaced.take() {
            Some(apartado) if outcome == OpOutcome::Done => {
                match super::DestFingerprint::read(&apartado) {
                    Ok(Some(fingerprint)) => {
                        Some((rebase_from_staging(&replacements, apartado), fingerprint))
                    }
                    _ => {
                        fingerprint_unreadable = true;
                        None
                    }
                }
            }
            _ => None,
        };
        // Provenance explícita: `dest` es el destino REAL del paso (puede diferir de `step.to`
        // por conflict-rename); `src` es el origen del paso (`step.from`, `None` al crear vacío).
        // Guardar el origen aquí es lo que permite deshacer un Move sin re-derivarlo por nombre.
        let record_path = rebase_from_staging(&replacements, record_path);
        // Un reemplazo de árbol ocupa el lugar de una carpeta que ya existía: ni su raíz ni nada
        // de lo que se publica dentro es nuevo para el usuario (lo anterior se reemplazó y no
        // vuelve). Deshacer no debe mandar a la Papelera ese contenido dejando la carpeta vacía.
        if replacements.iter().any(|replacement| {
            super::plan::path_starts_with_ci(&record_path, &replacement.destination)
        }) {
            record.dest_state = DestState::Replaced;
        }
        // Carpeta de un Move recorrida por pasos: deshacer la recrea, no la mueve como unidad.
        if original_step.is_dir && kind.is_move() && outcome == OpOutcome::Done {
            if let Some(from) = &original_step.from {
                summary
                    .stepwise_dirs
                    .push((from.clone(), record_path.clone()));
            }
        }
        step_item_indices.push(Some(summary.items.len()));
        summary.items.push(OpItem {
            dest_state: record.dest_state,
            is_dir: original_step.is_dir || published_dir,
            dest_fingerprint,
            fingerprint_unreadable,
            displaced,
            skip_reason: if skipped_by_user {
                Some(super::SKIPPED_BY_USER.to_string())
            } else {
                record.skip_reason.take()
            },
            ..OpItem::new(record_path, outcome, original_step.from.clone())
        });

        // El cursor del journal avanza solo mientras los pasos se resuelven de forma
        // contigua. El primer fallo levanta una barrera: a partir de ahí el cursor no
        // avanza más (aunque pasos posteriores tengan éxito), así el paso fallido queda
        // pendiente para el retomar. `done_through = journal_cursor` (throttled).
        if resolved && !barrier_hit {
            journal_cursor = idx + 1;
        } else if !resolved {
            barrier_hit = true;
        }
        if replacements.is_empty() {
            if let Some(w) = journal.as_deref_mut() {
                w.record(journal_cursor, std::time::Instant::now());
            }
        }
    }

    let bytes_total = plan.total_bytes.saturating_sub(dropped_bytes);
    if bytes_total != announced_total && !token.is_cancelled() {
        if let Some(last) = plan.steps.last() {
            let _ = tx.send(OpMsg::Progress(OpProgress {
                bytes_done: summary.bytes_done,
                bytes_total,
                files_done,
                files_ended: files_done + files_dropped,
                files_total: plan.total_files,
                current: last.to.clone(),
                files_skipped,
                ..Default::default()
            }));
        }
    }

    for replacement in &mut replacements {
        let step_indices = replacement_step_indices(&plan.steps, &replacement.destination);
        let staged_ok = !token.is_cancelled()
            && !step_indices.is_empty()
            && step_indices.iter().all(|idx| {
                step_item_indices
                    .get(*idx)
                    .and_then(|item_idx| *item_idx)
                    .and_then(|item_idx| summary.items.get(item_idx))
                    .is_some_and(|item| {
                        // Un enlace que el usuario pidió omitir no deja el árbol incompleto.
                        matches!(item.outcome, OpOutcome::Done) || is_skipped_link(item)
                    })
            });

        if !staged_ok {
            mark_unpublished_replacement_skipped(
                &step_indices,
                &plan.steps,
                &step_item_indices,
                &mut summary,
            );
            continue;
        }

        if let Err(error) =
            apply_replacement_directory_permissions(replacement, &plan.steps, &step_indices)
        {
            mark_unpublished_replacement_skipped(
                &step_indices,
                &plan.steps,
                &step_item_indices,
                &mut summary,
            );
            let reason = format!(
                "no se publicaron los cambios porque no se pudieron aplicar permisos de carpeta: {error}"
            );
            summary.items.push(OpItem::new(
                replacement.destination.clone(),
                OpOutcome::Failed(reason),
                Some(replacement.source.clone()),
            ));
            continue;
        }

        match publish_tree_replacement(replacement, no_replace_rename, kind.is_move()) {
            Ok(backup) => {
                replacement.published = true;
                let backup_removed = match &backup.backup {
                    Some(path) => match remove_tree_entry_cancelable(path, token) {
                        Ok(true) => true,
                        Ok(false) => {
                            summary
                                .items
                                .push(OpItem::new(path.clone(), OpOutcome::Skipped, None));
                            false
                        }
                        Err(error) => {
                            let reason = format!(
                                "el árbol nuevo quedó publicado; se conservó el respaldo anterior en {}: {error}",
                                path.display()
                            );
                            summary.items.push(OpItem::new(
                                path.clone(),
                                OpOutcome::Failed(reason),
                                None,
                            ));
                            false
                        }
                    },
                    None => true,
                };
                if backup_removed {
                    if let Err(error) = finalize_tree_replacement(&backup) {
                        let reason = format!(
                            "el árbol nuevo quedó publicado; se conserva el registro de recuperación {}: {error}",
                            backup.journal.display()
                        );
                        summary.items.push(OpItem::new(
                            replacement.destination.clone(),
                            OpOutcome::Failed(reason),
                            Some(replacement.source.clone()),
                        ));
                    }
                }
            }
            Err(error) => {
                mark_unpublished_replacement_skipped(
                    &step_indices,
                    &plan.steps,
                    &step_item_indices,
                    &mut summary,
                );
                summary.items.push(OpItem::new(
                    replacement.destination.clone(),
                    OpOutcome::Failed(error),
                    Some(replacement.source.clone()),
                ));
            }
        }
    }

    let replacements_published =
        !replacements.is_empty() && replacements.iter().all(|replacement| replacement.published);
    let all_steps_published = replacements_published
        && !token.is_cancelled()
        && !summary
            .items
            .iter()
            .any(|item| matches!(item.outcome, OpOutcome::Failed(_) | OpOutcome::Skipped))
        && step_item_indices.iter().all(|item_idx| {
            item_idx
                .and_then(|item_idx| summary.items.get(item_idx))
                .is_some_and(|item| matches!(item.outcome, OpOutcome::Done))
        });
    if all_steps_published {
        // Un crash durante staging reintenta desde cero; sólo avanzamos el journal cuando todos
        // los árboles nuevos ya están publicados y el origen de Move aún está intacto.
        // Fail-closed: si el journal no quedó en disco, un crash a media retirada haría que el
        // retomar volviera a reemplazar los árboles desde orígenes incompletos. Se conservan.
        let journal_written = match journal {
            Some(writer) => {
                writer.record(plan.steps.len(), std::time::Instant::now());
                writer.try_flush().map_err(|error| error.to_string())
            }
            None => Ok(()),
        };
        if kind.is_move() {
            for replacement in &replacements {
                let step_indices = replacement_step_indices(&plan.steps, &replacement.destination);
                if let Err(error) = &journal_written {
                    mark_kept_published_move_sources(
                        &plan.steps,
                        &step_indices,
                        &step_item_indices,
                        &mut summary,
                        &|source| super::source_kept_journal_failure(source, error),
                    );
                    continue;
                }
                finalize_published_move_replacement(
                    replacement,
                    &plan.steps,
                    &step_indices,
                    &step_item_indices,
                    &mut summary,
                    &plan.links,
                    token,
                );
            }
        }
    } else if kind.is_move() {
        // Otro ítem de la op falló, se omitió o se canceló. Cada árbol YA publicado se finaliza
        // por su cuenta: sus propios pasos estaban todos Done antes de publicarlo (staged_ok), y
        // su destino ya reemplazó al anterior. Si no se puede finalizar, sus orígenes se
        // conservan y se informa: ningún ítem queda como movido con su origen aún en disco.
        for replacement in replacements
            .iter()
            .filter(|replacement| replacement.published)
        {
            let step_indices = replacement_step_indices(&plan.steps, &replacement.destination);
            if token.is_cancelled() {
                mark_kept_published_move_sources(
                    &plan.steps,
                    &step_indices,
                    &step_item_indices,
                    &mut summary,
                    &super::source_kept_cancelled_failure,
                );
                continue;
            }
            // Mientras quede un reemplazo sin publicar o un paso sin resolver, retomar tras un
            // crash reinicia la op desde cero. Antes de borrar orígenes, este árbol sale del
            // journal: un retomar no debe volver a reemplazarlo con lo que quede de un origen ya
            // retirado a medias (perdería lo que sólo existe en el árbol publicado).
            if let Some(writer) = journal.as_deref_mut() {
                if let Err(error) = writer.retire_published_tree(&replacement.destination) {
                    let error = error.to_string();
                    mark_kept_published_move_sources(
                        &plan.steps,
                        &step_indices,
                        &step_item_indices,
                        &mut summary,
                        &|source| super::source_kept_journal_failure(source, &error),
                    );
                    continue;
                }
            }
            finalize_published_move_replacement(
                replacement,
                &plan.steps,
                &step_indices,
                &step_item_indices,
                &mut summary,
                &plan.links,
                token,
            );
        }
    }

    // Carpetas creadas por esta ejecución, para que deshacer las quite si quedan vacías. Las del
    // staging de un reemplazo quedan fuera: publicadas son parte del árbol reemplazado (no se
    // quitan) y sin publicar ya se limpiaron con el staging.
    summary.created_dirs = created_dirs
        .paths
        .into_iter()
        .filter(|dir| {
            !replacements
                .iter()
                .any(|replacement| super::plan::path_starts_with_ci(dir, &replacement.staging))
        })
        .collect();
    summary.elapsed_secs = start.elapsed().as_secs_f64();
    summary
}

/// Ruta real de algo escrito dentro del staging de un reemplazo de árbol, una vez publicado.
fn rebase_from_staging(replacements: &[TreeReplacementStage], path: PathBuf) -> PathBuf {
    replacements
        .iter()
        .find_map(|replacement| rebase_path(&path, &replacement.staging, &replacement.destination))
        .unwrap_or(path)
}

/// ¿`from` ya no es el archivo esperado? `None` si sigue siéndolo o si no hay huella registrada
/// para esa ruta ni para una carpeta que la contenga (lo normal fuera de Deshacer). Con huella:
/// debe existir, ser un archivo normal (no enlace ni carpeta) y coincidir exactamente; si no, el
/// motivo codificado («ya no existe» o «cambió»). Un paso que cae DENTRO de una ruta protegida es
/// contenido de algo que ya no es el archivo esperado (pasó a ser carpeta): «cambió».
fn guard_failure(
    guards: &std::collections::HashMap<
        crate::path_identity::PathIdentityKey,
        super::DestFingerprint,
    >,
    from: &Path,
) -> Option<String> {
    if guards.is_empty() {
        return None;
    }
    if from
        .ancestors()
        .skip(1)
        .any(|ancestor| guards.contains_key(&crate::path_identity::key(ancestor)))
    {
        return Some(super::changed_since_operation_failure(from));
    }
    let expected = guards.get(&crate::path_identity::key(from))?;
    match super::DestFingerprint::read(from) {
        Ok(Some(current)) if current == *expected => None,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Some(super::gone_since_operation_failure(from))
        }
        _ => Some(super::changed_since_operation_failure(from)),
    }
}

/// ¿Los pasos `Done` de este tipo de operación dejan un archivo publicado en su destino? Sólo para
/// ellos se toma la huella (un borrado no deja nada que leer).
/// Qué dejó en `path` un paso que no es de carpeta: `(huella, no_verificable, es_carpeta)`.
/// - Una carpeta de verdad (renombrar una carpeta) o un enlace (symlink o junction) trasladado o
///   recreado: la huella del elemento mismo ([`super::DestFingerprint::read_moved_node`]).
///   Deshacer los devuelve con un rename que nunca reemplaza, sin tocar lo enlazado.
/// - Lo demás: la huella del archivo; si no se puede leer, queda no verificable (fail-closed).
///
/// Hace E/S: corre en el worker del motor.
fn published_state(kind: &OpKind, path: &Path) -> (Option<super::DestFingerprint>, bool, bool) {
    let moves_in_place = matches!(
        kind,
        OpKind::Move | OpKind::MoveAs { .. } | OpKind::Rename { .. } | OpKind::BatchRename { .. }
    );
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if super::plan::is_link_like(&metadata) => {
            (super::DestFingerprint::read_moved_node(path), false, false)
        }
        Ok(metadata) if metadata.is_dir() && !super::plan::is_link_like(&metadata) => {
            let moved = moves_in_place.then(|| super::DestFingerprint::read_moved_node(path));
            (moved.flatten(), false, true)
        }
        _ => {
            let (fingerprint, unreadable) = super::DestFingerprint::read_published(path);
            (fingerprint, unreadable, false)
        }
    }
}

fn is_skipped_link(item: &OpItem) -> bool {
    item.outcome == OpOutcome::Skipped
        && item
            .skip_reason
            .as_deref()
            .and_then(super::parse_failure)
            .is_some_and(|reason| matches!(reason, super::OpFailure::LinkSkipped { .. }))
}

fn kind_publishes_files(kind: &OpKind) -> bool {
    matches!(
        kind,
        OpKind::Copy
            | OpKind::Duplicate
            | OpKind::Move
            | OpKind::MoveAs { .. }
            | OpKind::Rename { .. }
            | OpKind::BatchRename { .. }
            | OpKind::CreateFile { .. }
    )
}

/// Índices de los pasos del plan que escriben dentro del destino de un reemplazo de árbol.
fn replacement_step_indices(steps: &[OpStep], destination: &Path) -> Vec<usize> {
    steps
        .iter()
        .enumerate()
        .filter_map(|(idx, step)| {
            super::plan::path_starts_with_ci(&step.to, destination).then_some(idx)
        })
        .collect()
}

/// Finaliza un Move cuyo árbol de reemplazo ya se publicó: asegura en disco las carpetas del
/// árbol publicado, retira los orígenes que siguen iguales a lo publicado y deja como conservado
/// (no `Done`) cualquier origen que siga en disco, para que el resumen y el deshacer reflejen lo
/// que pasó de verdad.
fn finalize_published_move_replacement(
    replacement: &TreeReplacementStage,
    steps: &[OpStep],
    indices: &[usize],
    item_indices: &[Option<usize>],
    summary: &mut OpSummary,
    links: &super::LinkPlan,
    token: &CancellationToken,
) {
    sync_published_tree(replacement, steps, indices);
    remove_published_move_sources(
        replacement,
        steps,
        indices,
        item_indices,
        summary,
        links,
        token,
    );
    mark_kept_published_move_sources(
        steps,
        indices,
        item_indices,
        summary,
        &super::source_kept_incomplete_failure,
    );
}

/// Marca como fallido (origen conservado) cada paso `Done` del árbol publicado cuyo origen
/// sigue en disco. Un Move sólo puede informar `Done` si el origen ya no está: si no, el deshacer
/// emitiría un `MoveBack` hacia una ruta ocupada y `validate` lo rechazaría. `failure` arma el
/// fallo estructurado (con código, para la UI traducida) a partir de la ruta del origen.
fn mark_kept_published_move_sources(
    steps: &[OpStep],
    indices: &[usize],
    item_indices: &[Option<usize>],
    summary: &mut OpSummary,
    failure: &dyn Fn(&Path) -> String,
) {
    for idx in indices.iter().copied() {
        let Some(item) = item_indices
            .get(idx)
            .and_then(|index| *index)
            .and_then(|item_idx| summary.items.get_mut(item_idx))
        else {
            continue;
        };
        if !matches!(item.outcome, OpOutcome::Done) {
            continue;
        }
        let Some(source) = steps[idx].from.as_deref() else {
            continue;
        };
        // Sólo un origen confirmadamente ausente cuenta como movido; ante la duda, se conserva.
        if matches!(
            std::fs::symlink_metadata(source),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        ) {
            continue;
        }
        item.outcome = OpOutcome::Failed(failure(source));
    }
}

/// Unix: sincroniza cada carpeta del árbol publicado y el padre del destino, para que las
/// entradas creadas dentro del staging sean durables antes de borrar orígenes. Los archivos ya
/// se copiaron en modo durable y los renames de publicación de un Move usan
/// [`NoReplaceRename::rename_noreplace_durable`]. Best-effort, como [`sync_parent_dir`]; no-op
/// fuera de Unix. En Windows lo cubre el rename de publicación con `MOVEFILE_WRITE_THROUGH`:
/// las carpetas del staging se crearon antes en el MISMO volumen, y NTFS confirma su journal
/// en orden, así que al quedar en disco el rename también quedan las entradas previas.
fn sync_published_tree(replacement: &TreeReplacementStage, steps: &[OpStep], indices: &[usize]) {
    for idx in indices.iter().copied().filter(|idx| steps[*idx].is_dir) {
        sync_dir(&steps[idx].to);
    }
    sync_parent_dir(&replacement.destination);
}

/// Localiza los bloques en postorden que mueven una carpeta hacia una subcarpeta de su
/// propio panel. Validar el mapeo relativo deja otros planes y reemplazos en el motor normal.
///
/// Un árbol cuyo destino recibe además pasos de OTRO origen de la misma operación (vista
/// profunda o búsqueda: dos carpetas con el mismo nombre hacia la misma carpeta) no se mueve
/// como unidad: el rename no registra sus hijos, y deshacer no podría separar lo suyo de lo que
/// el otro origen fusionó dentro. Avanza por pasos, con un ítem por elemento.
fn local_move_trees(plan: &OpPlan) -> Vec<std::ops::Range<usize>> {
    local_move_trees_counting(plan).0
}

/// [`local_move_trees`] más la cantidad de pasos examinados al buscar destinos compartidos (para
/// fijar en tests que el caso común, un solo origen, no recorre nada).
///
/// Un paso de un árbol sólo puede caer bajo la raíz de OTRO árbol si las raíces están anidadas
/// (o son iguales): eso se detecta comparando las raíces entre sí, y únicamente entonces se
/// examinan los pasos de dentro. Fuera de eso, sólo se recorren los pasos que no pertenecen a
/// ningún árbol, y de cada uno sólo los ancestros con la profundidad de alguna raíz (una clave
/// por profundidad distinta, no una por ancestro).
fn local_move_trees_counting(plan: &OpPlan) -> (Vec<std::ops::Range<usize>>, usize) {
    let trees = local_move_tree_candidates(plan);
    if trees.is_empty() {
        return (trees, 0);
    }
    let key = |path: &Path| crate::path_identity::key(path);
    // Varias raíces pueden compartir destino (el mismo origen repetido en `sources`): cada clave
    // guarda todos sus árboles.
    let mut roots: std::collections::HashMap<_, Vec<usize>> = std::collections::HashMap::new();
    let mut root_depths = std::collections::BTreeSet::new();
    for (position, tree) in trees.iter().enumerate() {
        let root = &plan.steps[tree.end - 1].to;
        roots.entry(key(root)).or_default().push(position);
        root_depths.insert(root.components().count());
    }
    let mut shared = vec![false; trees.len()];
    let mut examined = 0;
    // Marca como compartido todo árbol cuya raíz es `to` o un ancestro suyo, salvo el que
    // contiene al propio paso `idx`.
    let mut check = |idx: usize, to: &Path, shared: &mut [bool]| {
        examined += 1;
        for ancestor in to.ancestors() {
            let depth = ancestor.components().count();
            if !root_depths.contains(&depth) {
                continue;
            }
            if let Some(positions) = roots.get(&key(ancestor)) {
                for position in positions {
                    if !trees[*position].contains(&idx) {
                        shared[*position] = true;
                    }
                }
            }
        }
    };
    // Raíces anidadas o iguales: la del ancestro recibe la raíz del otro árbol (que queda fuera
    // de su rango), y los pasos del árbol ancestro pueden caer bajo la raíz anidada: sólo en ese
    // caso se examinan sus pasos.
    let mut scan_inside = vec![false; trees.len()];
    for (position, tree) in trees.iter().enumerate() {
        let root = &plan.steps[tree.end - 1].to;
        for ancestor in root.ancestors() {
            if !root_depths.contains(&ancestor.components().count()) {
                continue;
            }
            for other in roots.get(&key(ancestor)).into_iter().flatten() {
                if *other != position {
                    shared[*other] = true;
                    scan_inside[*other] = true;
                }
            }
        }
    }
    for (position, tree) in trees.iter().enumerate() {
        if scan_inside[position] {
            for idx in tree.clone() {
                check(idx, &plan.steps[idx].to, &mut shared);
            }
        }
    }
    // Pasos fuera de todo árbol (los rangos son disjuntos).
    let mut ranges: Vec<std::ops::Range<usize>> = trees.clone();
    ranges.sort_by_key(|range| range.start);
    let mut cursor = 0;
    for range in ranges {
        for idx in cursor..range.start {
            check(idx, &plan.steps[idx].to, &mut shared);
        }
        cursor = cursor.max(range.end);
    }
    for idx in cursor..plan.steps.len() {
        check(idx, &plan.steps[idx].to, &mut shared);
    }
    let kept = trees
        .into_iter()
        .zip(shared)
        .filter_map(|(tree, shared)| (!shared).then_some(tree))
        .collect();
    (kept, examined)
}

fn local_move_tree_candidates(plan: &OpPlan) -> Vec<std::ops::Range<usize>> {
    dir_trees(plan, |from, to| {
        from.file_name() == to.file_name()
            && from
                .parent()
                .is_some_and(|parent| to.parent().and_then(Path::parent) == Some(parent))
    })
}

/// Bloques en postorden de cada carpeta que un Move traslada, cualquiera sea su destino. Mismo
/// orden que [`local_move_tree_candidates`]: el primero en ejecutarse queda al final.
fn moved_dir_trees(plan: &OpPlan) -> Vec<std::ops::Range<usize>> {
    dir_trees(plan, |from, to| {
        crate::path_identity::key(from) != crate::path_identity::key(to)
    })
}

/// Bloques en postorden (contenido y al final su carpeta) de las raíces que acepta `is_root`.
fn dir_trees(plan: &OpPlan, is_root: impl Fn(&Path, &Path) -> bool) -> Vec<std::ops::Range<usize>> {
    let mut trees = Vec::new();
    let mut end = plan.steps.len();
    while end > 0 {
        let root = &plan.steps[end - 1];
        // Un paso fallido nunca es raíz de un rename de árbol: su carpeta no se enumeró entera.
        let Some(from) = root.from.as_deref().filter(|from| {
            root.is_dir && root.planned_failure.is_none() && is_root(from, &root.to)
        }) else {
            end -= 1;
            continue;
        };
        let start = plan.steps[..end - 1]
            .iter()
            .rposition(|step| {
                let from_relative = step
                    .from
                    .as_deref()
                    .and_then(|path| path.strip_prefix(from).ok());
                let to_relative = step.to.strip_prefix(&root.to).ok();
                from_relative.is_none() || from_relative != to_relative
            })
            .map_or(0, |index| index + 1);
        trees.push(start..end);
        end = start;
    }
    trees
}

/// Árbol de reemplazo en staging del mismo volumen; su journal nace antes de crear el directorio.
struct TreeReplacementStage {
    destination: PathBuf,
    source: PathBuf,
    staging: PathBuf,
    transaction_id: String,
    backup: PathBuf,
    journal: PathBuf,
    marker: PathBuf,
    _active: ActiveReplacementGuard,
    preserve_recovery: bool,
    published: bool,
}

struct TreePublication {
    backup: Option<PathBuf>,
    journal: PathBuf,
    marker: PathBuf,
}

impl Drop for TreeReplacementStage {
    fn drop(&mut self) {
        if self.published || self.preserve_recovery {
            return;
        }
        let cleanup_token = CancellationToken::new();
        let _ = remove_tree_entry_cancelable(&self.staging, &cleanup_token);
        let _ = remove_file_if_present(&self.marker);
        let _ = remove_file_if_present(&self.journal);
        if let Some(parent) = self.journal.parent().and_then(Path::parent) {
            let _ = remove_empty_tree_recovery_dir(parent);
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct TreeReplacementRecord {
    version: u8,
    id: String,
    destination_name: PathBuf,
    staging_name: PathBuf,
    backup_name: PathBuf,
}

/// Prepara staging para destinos marcados Replace y protege cualquier origen del plan.
fn prepare_tree_replacements(
    plan: &OpPlan,
    token: &CancellationToken,
    summary: &mut OpSummary,
    no_replace_rename: &dyn NoReplaceRename,
) -> Result<Vec<TreeReplacementStage>, ()> {
    let mut replacements = Vec::new();
    for target in &plan.pre_delete {
        if token.is_cancelled() {
            break;
        }
        let source_root = plan
            .steps
            .iter()
            // Un paso fallido de la raíz (enumeración cortada) también sirve: su origen es el
            // mismo. El árbol se prepara y, como hay un fallo, nunca se publica.
            .find(|step| step.is_dir && super::plan::paths_eq_ci(&step.to, target))
            .and_then(|step| step.from.as_ref());
        let unsafe_target = plan.steps.iter().any(|step| {
            step.from.as_ref().is_some_and(|from| {
                super::plan::paths_eq_ci(from, target)
                    || super::plan::path_starts_with_ci(from, target)
            })
        });
        if unsafe_target {
            summary.items.push(OpItem::new(
                target.clone(),
                OpOutcome::Failed(
                    "reemplazo rechazado: el destino es (o contiene) un origen de la operación"
                        .into(),
                ),
                source_root.cloned(),
            ));
            return Err(());
        }

        let Some(parent) = target.parent() else {
            summary.items.push(OpItem::new(
                target.clone(),
                OpOutcome::Failed("destino sin carpeta padre para staging".into()),
                source_root.cloned(),
            ));
            return Err(());
        };
        let active_targets =
            match recover_tree_replacements_in_parent(parent, token, no_replace_rename) {
                Ok(active_targets) => active_targets,
                Err(error) => {
                    summary.items.push(OpItem::new(
                        target.clone(),
                        OpOutcome::Failed(format!(
                        "no se pudo recuperar el reemplazo interrumpido antes de continuar: {error}"
                    )),
                        source_root.cloned(),
                    ));
                    return Err(());
                }
            };
        if active_targets
            .iter()
            .any(|name| super::plan::paths_eq_ci(&parent.join(name), target))
        {
            summary.items.push(OpItem::new(
                target.clone(),
                OpOutcome::Failed(
                    "ya hay un reemplazo de esta carpeta en curso; inténtalo de nuevo al terminar"
                        .into(),
                ),
                source_root.cloned(),
            ));
            return Err(());
        }

        let target_metadata = match std::fs::symlink_metadata(target) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                summary.items.push(OpItem::new(
                    target.clone(),
                    OpOutcome::Failed(error.to_string()),
                    source_root.cloned(),
                ));
                return Err(());
            }
        };
        if target_metadata.file_type().is_symlink() {
            let reason =
                "el destino es un enlace; no se reemplazó para evitar seguir o retirar su destino";
            summary.items.push(OpItem::new(
                target.clone(),
                OpOutcome::Failed(reason.into()),
                source_root.cloned(),
            ));
            return Err(());
        }
        if !target_metadata.is_dir() {
            summary.items.push(OpItem::new(
                target.clone(),
                OpOutcome::Failed("el destino dejó de ser una carpeta; no se reemplazó".into()),
                source_root.cloned(),
            ));
            continue;
        }
        let Some(source_root) = source_root else {
            summary.items.push(OpItem::new(
                target.clone(),
                OpOutcome::Failed(
                    "reemplazo rechazado: falta la raíz de origen correspondiente en el plan"
                        .into(),
                ),
                None,
            ));
            return Err(());
        };
        let transaction_id = unique_replacement_id();
        let active = ActiveReplacementGuard::new(&transaction_id);
        let backup = match unique_replacement_backup_path(target) {
            Ok(path) => path,
            Err(error) => {
                summary.items.push(OpItem::new(
                    target.clone(),
                    OpOutcome::Failed(format!("no se pudo reservar respaldo del destino: {error}")),
                    Some(source_root.clone()),
                ));
                return Err(());
            }
        };
        let destination = target.clone();
        let staging = parent.join(format!("{TREE_STAGE_PREFIX}{transaction_id}"));
        let record_data = create_tree_replacement_record(
            &destination,
            &staging,
            &backup,
            &transaction_id,
            no_replace_rename,
        );
        let journal = match record_data {
            Ok(path) => path,
            Err(error) => {
                summary.items.push(OpItem::new(
                    target.clone(),
                    OpOutcome::Failed(format!(
                        "no se pudo preparar la recuperación del reemplazo: {error}"
                    )),
                    Some(source_root.clone()),
                ));
                return Err(());
            }
        };
        if let Err(error) = std::fs::create_dir(&staging) {
            let _ = remove_file_if_present(&journal);
            let _ = remove_empty_tree_recovery_dir(parent);
            summary.items.push(OpItem::new(
                target.clone(),
                OpOutcome::Failed(format!(
                    "no se pudo preparar el árbol temporal de reemplazo: {error}"
                )),
                Some(source_root.clone()),
            ));
            return Err(());
        }
        let marker = tree_marker_path(&staging, &transaction_id);
        if let Err(error) = create_tree_replacement_marker(&marker, &transaction_id) {
            let _ = remove_tree_entry_cancelable(&staging, &CancellationToken::new());
            let _ = remove_file_if_present(&journal);
            let _ = remove_empty_tree_recovery_dir(parent);
            summary.items.push(OpItem::new(
                target.clone(),
                OpOutcome::Failed(format!(
                    "no se pudo marcar el staging para recuperación: {error}"
                )),
                Some(source_root.clone()),
            ));
            return Err(());
        }
        replacements.push(TreeReplacementStage {
            destination,
            source: source_root.clone(),
            staging,
            transaction_id: transaction_id.clone(),
            backup,
            journal,
            marker,
            _active: active,
            preserve_recovery: false,
            published: false,
        });
    }
    Ok(replacements)
}

/// Traduce una ruta descendiente a su equivalente bajo staging o bajo el destino publicado.
fn rebase_path(path: &Path, root: &Path, replacement: &Path) -> Option<std::path::PathBuf> {
    let relative = path.strip_prefix(root).ok()?;
    if relative.as_os_str().is_empty() {
        Some(replacement.to_path_buf())
    } else {
        Some(replacement.join(relative))
    }
}

fn mark_unpublished_replacement_skipped(
    indices: &[usize],
    steps: &[OpStep],
    item_indices: &[Option<usize>],
    summary: &mut OpSummary,
) {
    for idx in indices {
        let Some(item_idx) = item_indices.get(*idx).and_then(|index| *index) else {
            continue;
        };
        if let Some(item) = summary.items.get_mut(item_idx) {
            if matches!(item.outcome, OpOutcome::Done) {
                item.outcome = OpOutcome::Skipped;
                if !steps[*idx].is_dir {
                    summary.bytes_done = summary.bytes_done.saturating_sub(steps[*idx].bytes);
                }
            }
        }
    }
}

fn apply_replacement_directory_permissions(
    replacement: &TreeReplacementStage,
    steps: &[OpStep],
    indices: &[usize],
) -> std::io::Result<()> {
    let mut directories: Vec<_> = indices
        .iter()
        .copied()
        .filter(|idx| steps[*idx].is_dir)
        .collect();
    directories.sort_by_key(|idx| std::cmp::Reverse(steps[*idx].to.components().count()));
    for idx in directories {
        let (Some(source), Some(staged)) = (
            steps[idx].from.as_deref(),
            rebase_path(
                &steps[idx].to,
                &replacement.destination,
                &replacement.staging,
            ),
        ) else {
            continue;
        };
        let permissions = std::fs::metadata(source)?.permissions();
        std::fs::set_permissions(staged, permissions)?;
    }
    Ok(())
}

/// Aparta el destino previo y publica el staging. La API de archivos no ofrece intercambio
/// atómico de directorios en Windows; entre ambos renames la ruta puede estar ausente. Si falla el
/// segundo rename, restaura el anterior sin reemplazar otra ruta que haya aparecido en la carrera.
/// Si la restauración también falla, conserva el respaldo e informa su ubicación.
///
/// `durable` (un Move, que luego borra los orígenes): cada rename queda en disco antes de
/// seguir ([`NoReplaceRename::rename_noreplace_durable`]). Un Copy conserva el rename rápido.
fn publish_tree_replacement(
    replacement: &mut TreeReplacementStage,
    no_replace_rename: &dyn NoReplaceRename,
    durable: bool,
) -> Result<TreePublication, String> {
    let rename_noreplace = |from: &Path, to: &Path| {
        if durable {
            no_replace_rename.rename_noreplace_durable(from, to)
        } else {
            no_replace_rename.rename_noreplace(from, to)
        }
    };
    // El marcador identifica el staging como de ESTA transacción. Si desapareció, otro proceso
    // pudo tomar el Replace por interrumpido y descartar (o recrear) el staging: no se publica.
    match marker_matches(&replacement.marker, &replacement.transaction_id) {
        Ok(true) => {}
        Ok(false) => {
            return Err(
                "el árbol temporal perdió su marca de Naygo antes de publicar; no se publicó"
                    .to_owned(),
            )
        }
        Err(error) => {
            return Err(format!(
                "no se pudo confirmar el árbol temporal antes de publicar: {error}"
            ))
        }
    }
    let backup = &replacement.backup;
    let had_destination = match std::fs::symlink_metadata(&replacement.destination) {
        Ok(_) => {
            rename_noreplace(&replacement.destination, backup).map_err(|error| {
                format!("no se pudo apartar el destino anterior sin reemplazarlo: {error}")
            })?;
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(format!("no se pudo revisar el destino anterior: {error}")),
    };

    if let Err(error) = rename_noreplace(&replacement.staging, &replacement.destination) {
        if had_destination {
            if let Err(restore_error) = rename_noreplace(backup, &replacement.destination) {
                replacement.preserve_recovery = true;
                return Err(format!(
                    "no se publicó el árbol nuevo ({error}); no se pudo restaurar el destino anterior ({restore_error}); recuperación pendiente en {}",
                    replacement.journal.display()
                ));
            }
        }
        return Err(format!("no se pudo publicar el árbol nuevo: {error}"));
    }
    replacement.published = true;
    Ok(TreePublication {
        backup: had_destination.then_some(backup.clone()),
        journal: replacement.journal.clone(),
        marker: tree_marker_path(&replacement.destination, &replacement.transaction_id),
    })
}

const TREE_RECOVERY_DIR: &str = ".naygo-recovery-naygo-v1";
const TREE_RECOVERY_OWNER: &str = ".owner";
const TREE_RECOVERY_OWNER_CONTENT: &[u8] = b"Naygo tree replacement recovery directory v1";
const TREE_RECORD_PREFIX: &str = "txn-";
const TREE_STAGE_PREFIX: &str = ".naygo-replace-";
const TREE_BACKUP_PREFIX: &str = ".naygo-backup-";
const TREE_MARKER_PREFIX: &str = ".naygo-replace-marker-";

fn unique_replacement_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{:x}-{:x}-{:x}",
        std::process::id(),
        time,
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    )
}

fn tree_recovery_dir(parent: &Path) -> PathBuf {
    parent.join(TREE_RECOVERY_DIR)
}

fn tree_marker_path(root: &Path, id: &str) -> PathBuf {
    root.join(format!("{TREE_MARKER_PREFIX}{id}"))
}

fn tree_record_path(parent: &Path, id: &str) -> PathBuf {
    tree_recovery_dir(parent).join(format!("{TREE_RECORD_PREFIX}{id}.json"))
}

fn tree_recovery_dir_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
}

fn ensure_tree_recovery_dir(parent: &Path) -> std::io::Result<PathBuf> {
    use std::fs::OpenOptions;
    let path = tree_recovery_dir(parent);
    let created = match std::fs::create_dir(&path) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(error) => return Err(error),
    };
    let metadata = std::fs::symlink_metadata(&path)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "la ruta reservada de recuperación no es una carpeta normal",
        ));
    }
    let owner = path.join(TREE_RECOVERY_OWNER);
    if created {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&owner)?;
        file.write_all(TREE_RECOVERY_OWNER_CONTENT)?;
        file.sync_all()?;
    } else if !owns_tree_recovery_dir(&path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "la ruta reservada de recuperación ya existe y no pertenece a Naygo",
        ));
    }
    Ok(path)
}

/// Identifica el directorio auxiliar por su sentinel sin seguir enlaces simbólicos.
pub fn owns_tree_recovery_dir(path: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    let Ok(owner_metadata) = std::fs::symlink_metadata(path.join(TREE_RECOVERY_OWNER)) else {
        return false;
    };
    metadata.is_dir()
        && !metadata.file_type().is_symlink()
        && owner_metadata.is_file()
        && !owner_metadata.file_type().is_symlink()
        && owner_metadata.len() == TREE_RECOVERY_OWNER_CONTENT.len() as u64
        && std::fs::read(path.join(TREE_RECOVERY_OWNER))
            .ok()
            .as_deref()
            == Some(TREE_RECOVERY_OWNER_CONTENT)
}

fn create_tree_replacement_record(
    destination: &Path,
    staging_root: &Path,
    backup: &Path,
    transaction_id: &str,
    no_replace_rename: &dyn NoReplaceRename,
) -> std::io::Result<PathBuf> {
    use std::fs::OpenOptions;
    let _lock = tree_recovery_dir_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let parent = destination.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "destino sin carpeta padre",
        )
    })?;
    let recovery_dir = ensure_tree_recovery_dir(parent)?;

    let destination_name = destination.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "destino sin nombre")
    })?;
    let staging_name = staging_root.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "staging sin nombre")
    })?;
    let backup_name = backup.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "respaldo sin nombre")
    })?;
    let record = TreeReplacementRecord {
        version: 1,
        id: transaction_id.to_owned(),
        destination_name: PathBuf::from(destination_name),
        staging_name: PathBuf::from(staging_name),
        backup_name: PathBuf::from(backup_name),
    };
    let journal = tree_record_path(parent, transaction_id);
    let temporary = recovery_dir.join(format!("tmp-{transaction_id}.json"));
    let bytes = serde_json::to_vec(&record).map_err(std::io::Error::other)?;
    let mut record_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    if let Err(error) = record_file
        .write_all(&bytes)
        .and_then(|()| record_file.sync_all())
    {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    drop(record_file);
    if let Err(error) = no_replace_rename.rename_noreplace(&temporary, &journal) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(journal)
}

fn create_tree_replacement_marker(marker: &Path, id: &str) -> std::io::Result<()> {
    use std::fs::OpenOptions;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(marker)?;
    file.write_all(id.as_bytes())?;
    file.sync_all()
}

struct ActiveReplacementGuard {
    id: String,
}

impl ActiveReplacementGuard {
    fn new(id: &str) -> Self {
        active_replacement_ids()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id.to_owned());
        Self { id: id.to_owned() }
    }
}

impl Drop for ActiveReplacementGuard {
    fn drop(&mut self) {
        active_replacement_ids()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.id);
    }
}

fn active_replacement_ids() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static ACTIVE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    ACTIVE.get_or_init(Default::default)
}

fn is_tree_replacement_active(id: &str) -> bool {
    active_replacement_ids()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(id)
}

/// Recupera Replace interrumpidos en el padre antes de listar sus contenidos o reintentar la op.
/// La consulta y los renames corren en un worker, validan registros/sentinels y nunca pisan una ruta
/// que apareció después. Los registros activos del mismo proceso no se consumen ni se duplican.
///
/// Con [`disable_tree_replacement_recovery`] (modo multi-instancia de depuración) no recupera
/// nada: solo informa como activos los destinos con registro, para no reemplazar encima.
pub fn recover_tree_replacements_in_parent(
    parent: &Path,
    token: &CancellationToken,
    no_replace_rename: &dyn NoReplaceRename,
) -> std::io::Result<Vec<PathBuf>> {
    scan_tree_replacements_in_parent(
        parent,
        token,
        no_replace_rename,
        tree_replacement_recovery_enabled(),
    )
}

static TREE_RECOVERY_DISABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Desactiva, para todo el proceso, la recuperación de Replace interrumpidos. La usa la UI cuando
/// corre en modo multi-instancia (`NAYGO_DEBUG_MULTI_INSTANCE=1`): los Replace "activos" son un
/// conjunto en memoria de cada proceso, así que una segunda instancia tomaría la transacción viva
/// de la primera como interrumpida y borraría su staging. No hay forma de reactivarla.
pub fn disable_tree_replacement_recovery() {
    TREE_RECOVERY_DISABLED.store(true, std::sync::atomic::Ordering::SeqCst);
}

fn tree_replacement_recovery_enabled() -> bool {
    !TREE_RECOVERY_DISABLED.load(std::sync::atomic::Ordering::SeqCst)
}

/// Recorre los registros de Replace del padre. Con `recover = false` no modifica nada en disco y
/// devuelve como activos todos los destinos con registro válido (propios o de otro proceso).
fn scan_tree_replacements_in_parent(
    parent: &Path,
    token: &CancellationToken,
    no_replace_rename: &dyn NoReplaceRename,
    recover: bool,
) -> std::io::Result<Vec<PathBuf>> {
    let recovery_dir = tree_recovery_dir(parent);
    let metadata = match std::fs::symlink_metadata(&recovery_dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "la ruta reservada de recuperación no es una carpeta normal",
        ));
    }
    if !owns_tree_recovery_dir(&recovery_dir) {
        return Ok(Vec::new());
    }

    let mut active_targets = Vec::new();
    for entry in std::fs::read_dir(&recovery_dir)? {
        if token.is_cancelled() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "recuperación cancelada",
            ));
        }
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(id) = name
            .strip_prefix("tmp-")
            .and_then(|name| name.strip_suffix(".json"))
        {
            if !is_safe_replacement_id(id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "nombre de temporal de recuperación inválido; no se modificó",
                ));
            }
            if !recover || is_tree_replacement_active(id) {
                continue;
            }
            let metadata = std::fs::symlink_metadata(entry.path())?;
            if metadata.is_file() && !metadata.file_type().is_symlink() {
                remove_file_if_present(&entry.path())?;
                continue;
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "temporal de recuperación inválido; no se modificó",
            ));
        }
        if !name.starts_with(TREE_RECORD_PREFIX) || !name.ends_with(".json") {
            continue;
        }
        let metadata = std::fs::symlink_metadata(entry.path())?;
        if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 16 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "registro de recuperación inválido; se conservaron los archivos relacionados",
            ));
        }
        let record: TreeReplacementRecord =
            serde_json::from_slice(&std::fs::read(entry.path())?)
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        validate_tree_replacement_record(name, &record)?;
        if !recover || is_tree_replacement_active(&record.id) {
            active_targets.push(record.destination_name);
            continue;
        }
        recover_tree_replacement_record(parent, &record, token, no_replace_rename)?;
    }

    if recover {
        remove_empty_tree_recovery_dir(parent)?;
    }
    Ok(active_targets)
}

fn validate_tree_replacement_record(
    filename: &str,
    record: &TreeReplacementRecord,
) -> std::io::Result<()> {
    let expected_filename = format!("{TREE_RECORD_PREFIX}{}.json", record.id);
    let single_component = |path: &Path| {
        let mut components = path.components();
        matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
    };
    let destination_name = record.destination_name.file_name();
    let backup_name = record.backup_name.file_name();
    let expected_backup_prefix = format!(
        "{TREE_BACKUP_PREFIX}{}-",
        record.destination_name.to_string_lossy()
    );
    if record.version != 1
        || !is_safe_replacement_id(&record.id)
        || filename != expected_filename
        || !single_component(&record.destination_name)
        || !single_component(&record.staging_name)
        || !single_component(&record.backup_name)
        || !record
            .staging_name
            .to_string_lossy()
            .starts_with(TREE_STAGE_PREFIX)
        || !record
            .backup_name
            .to_string_lossy()
            .starts_with(&expected_backup_prefix)
        || destination_name.is_none()
        || backup_name.is_none()
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "registro de recuperación no corresponde a una transacción Naygo segura",
        ));
    }
    Ok(())
}

fn is_safe_replacement_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

fn recover_tree_replacement_record(
    parent: &Path,
    record: &TreeReplacementRecord,
    token: &CancellationToken,
    no_replace_rename: &dyn NoReplaceRename,
) -> std::io::Result<()> {
    let destination = parent.join(&record.destination_name);
    let staging = parent.join(&record.staging_name);
    let backup = parent.join(&record.backup_name);
    let journal = tree_record_path(parent, &record.id);
    let marker_name = format!("{TREE_MARKER_PREFIX}{}", record.id);
    let marker_at_destination = destination.join(&marker_name);
    let marker_at_staging = staging.join(&marker_name);
    let destination_metadata = optional_symlink_metadata(&destination)?;
    let staging_metadata = optional_symlink_metadata(&staging)?;
    let backup_metadata = optional_symlink_metadata(&backup)?;

    if destination_metadata
        .as_ref()
        .is_some_and(|metadata| metadata.file_type().is_symlink() || !metadata.is_dir())
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "la ruta destino está ocupada por un elemento que no es una carpeta",
        ));
    }
    for metadata in [&staging_metadata, &backup_metadata].into_iter().flatten() {
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "staging o respaldo no es una carpeta Naygo normal; no se modificó",
            ));
        }
    }
    let marker_published = match destination_metadata.as_ref() {
        Some(_) => marker_matches(&marker_at_destination, &record.id)?,
        None => false,
    };
    if marker_published {
        remove_tree_entry_for_recovery(&backup, token)?;
        remove_tree_entry_for_recovery(&staging, token)?;
        remove_file_if_present(&marker_at_destination)?;
        remove_file_if_present(&journal)?;
        return Ok(());
    }

    match (&destination_metadata, &staging_metadata, &backup_metadata) {
        (None, Some(_), Some(_)) | (None, None, Some(_)) => {
            no_replace_rename.rename_noreplace(&backup, &destination)?;
            remove_tree_entry_for_recovery(&staging, token)?;
            remove_file_if_present(&marker_at_staging)?;
            remove_file_if_present(&journal)?;
            Ok(())
        }
        (None, Some(_), None) => {
            remove_tree_entry_for_recovery(&staging, token)?;
            remove_file_if_present(&marker_at_staging)?;
            remove_file_if_present(&journal)?;
            Ok(())
        }
        (Some(_), Some(_), None) => {
            // The old target was never moved. Discard only our identified staging tree.
            remove_tree_entry_for_recovery(&staging, token)?;
            remove_file_if_present(&marker_at_staging)?;
            remove_file_if_present(&journal)?;
            Ok(())
        }
        (Some(_), Some(_), Some(_)) => Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "otro proceso ocupó el destino durante Replace; se conservaron destino, staging y respaldo",
        )),
        (Some(_), None, Some(_)) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "no se pudo confirmar si el árbol publicado pertenece a Naygo; se conservó el respaldo",
        )),
        (Some(_), None, None) | (None, None, None) => {
            remove_file_if_present(&journal)?;
            Ok(())
        }
    }
}

fn remove_tree_entry_for_recovery(path: &Path, token: &CancellationToken) -> std::io::Result<()> {
    match remove_tree_entry_cancelable(path, token)? {
        true => Ok(()),
        false => Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "recuperación cancelada; el registro se conserva para reintentar",
        )),
    }
}

fn optional_symlink_metadata(path: &Path) -> std::io::Result<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn marker_matches(marker: &Path, expected: &str) -> std::io::Result<bool> {
    match optional_symlink_metadata(marker)? {
        Some(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
            Ok(std::fs::read(marker)? == expected.as_bytes())
        }
        Some(_) => Ok(false),
        None => Ok(false),
    }
}

fn remove_file_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn remove_empty_tree_recovery_dir(parent: &Path) -> std::io::Result<()> {
    let _lock = tree_recovery_dir_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = tree_recovery_dir(parent);
    if !owns_tree_recovery_dir(&path) {
        return Ok(());
    }
    let mut entries = match std::fs::read_dir(&path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    match entries.next() {
        None => match std::fs::remove_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        },
        Some(Ok(entry)) if entry.file_name() == TREE_RECOVERY_OWNER => {
            if entries.next().is_some() {
                return Ok(());
            }
            remove_file_if_present(&path.join(TREE_RECOVERY_OWNER))?;
            match std::fs::remove_dir(path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            }
        }
        Some(Ok(_)) => Ok(()),
        Some(Err(error)) => Err(error),
    }
}

fn finalize_tree_replacement(publication: &TreePublication) -> std::io::Result<()> {
    remove_file_if_present(&publication.marker)?;
    remove_file_if_present(&publication.journal)?;
    if let Some(parent) = publication.journal.parent().and_then(Path::parent) {
        remove_empty_tree_recovery_dir(parent)?;
    }
    Ok(())
}

fn unique_replacement_backup_path(destination: &Path) -> std::io::Result<std::path::PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_BACKUP_ID: AtomicU64 = AtomicU64::new(0);
    let parent = destination.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "destino sin carpeta padre",
        )
    })?;
    let name = destination
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("tree"));
    for _ in 0..128 {
        let id = NEXT_BACKUP_ID.fetch_add(1, Ordering::Relaxed);
        let mut backup_name = std::ffi::OsString::from(".naygo-backup-");
        backup_name.push(name);
        backup_name.push(format!("-{}-{id}", std::process::id()));
        let candidate = parent.join(backup_name);
        match std::fs::symlink_metadata(&candidate) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Ok(_) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "no se encontró un nombre libre para el respaldo",
    ))
}

fn remove_tree_entry_cancelable(path: &Path, token: &CancellationToken) -> std::io::Result<bool> {
    if token.is_cancelled() {
        return Ok(false);
    }
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(error) => return Err(error),
    };
    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        remove_dir_all_cancelable(path, token)
    } else {
        std::fs::remove_file(path).map(|()| true)
    }
}

/// Un Move de reemplazo retira sólo los archivos que siguen teniendo el contenido publicado.
/// Si un origen cambió mientras se copiaba, lo conserva y reporta la discrepancia.
fn remove_published_move_sources(
    replacement: &TreeReplacementStage,
    steps: &[OpStep],
    indices: &[usize],
    item_indices: &[Option<usize>],
    summary: &mut OpSummary,
    links: &super::LinkPlan,
    token: &CancellationToken,
) {
    for idx in indices.iter().copied().filter(|idx| !steps[*idx].is_dir) {
        if token.is_cancelled() {
            return;
        }
        let Some(item_idx) = item_indices.get(idx).and_then(|index| *index) else {
            continue;
        };
        if !matches!(summary.items[item_idx].outcome, OpOutcome::Done) {
            continue;
        }
        let Some(source) = steps[idx].from.as_deref() else {
            continue;
        };
        if !super::plan::path_starts_with_ci(source, &replacement.source) {
            continue;
        }
        let as_link = |path: &Path| {
            std::fs::symlink_metadata(path).is_ok_and(|m| super::plan::is_link_like(&m))
        };
        // Un enlace no se compara por contenido, sino por a dónde apunta.
        if as_link(source) && as_link(&steps[idx].to) {
            let same = std::fs::read_link(&steps[idx].to)
                .is_ok_and(|copied| super::links::still_matches(source, &copied, &links.roots));
            if !same {
                summary.items[item_idx].outcome = OpOutcome::Failed(format!(
                    "{}el origen cambió durante el movimiento y se conserva",
                    super::PUBLISHED_TREE_SOURCE_KEPT
                ));
                continue;
            }
            if let Err(error) = super::links::remove_link(source) {
                summary.items[item_idx].outcome = OpOutcome::Failed(format!(
                    "{}no se retiró el origen: {error}",
                    super::PUBLISHED_TREE_SOURCE_KEPT
                ));
            }
            continue;
        }
        let equal = match files_equal_content(source, &steps[idx].to, token) {
            Ok(Some(equal)) => equal,
            Ok(None) => return,
            Err(error) => {
                summary.items[item_idx].outcome = OpOutcome::Failed(format!(
                    "{}no se pudo revalidar el origen y se conserva: {error}",
                    super::PUBLISHED_TREE_SOURCE_KEPT
                ));
                continue;
            }
        };
        if !equal {
            summary.items[item_idx].outcome = OpOutcome::Failed(format!(
                "{}el origen cambió durante el movimiento y se conserva",
                super::PUBLISHED_TREE_SOURCE_KEPT
            ));
            continue;
        }
        if let Err(error) = std::fs::remove_file(source) {
            if error.kind() != std::io::ErrorKind::NotFound {
                summary.items[item_idx].outcome = OpOutcome::Failed(format!(
                    "{}no se retiró el origen: {error}",
                    super::PUBLISHED_TREE_SOURCE_KEPT
                ));
            }
        }
    }

    for idx in indices.iter().copied().filter(|idx| steps[*idx].is_dir) {
        if token.is_cancelled() {
            return;
        }
        let Some(source) = steps[idx].from.as_deref() else {
            continue;
        };
        if !super::plan::path_starts_with_ci(source, &replacement.source) {
            continue;
        }
        if let Err(error) = remove_empty_move_source(source) {
            if let Some(item_idx) = item_indices.get(idx).and_then(|index| *index) {
                summary.items[item_idx].outcome = OpOutcome::Failed(format!(
                    "{}no se retiró la carpeta origen: {error}",
                    super::PUBLISHED_TREE_SOURCE_KEPT
                ));
            }
        }
    }
}

fn files_equal_content(
    left: &Path,
    right: &Path,
    token: &CancellationToken,
) -> std::io::Result<Option<bool>> {
    let mut left = match std::fs::File::open(left) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Some(true)),
        Err(error) => return Err(error),
    };
    let mut right = std::fs::File::open(right)?;
    let mut left_buf = [0u8; 64 * 1024];
    let mut right_buf = [0u8; 64 * 1024];
    loop {
        if token.is_cancelled() {
            return Ok(None);
        }
        let left_len = std::io::Read::read(&mut left, &mut left_buf)?;
        let right_len = std::io::Read::read(&mut right, &mut right_buf)?;
        if left_len != right_len || left_buf[..left_len] != right_buf[..right_len] {
            return Ok(Some(false));
        }
        if left_len == 0 {
            return Ok(Some(true));
        }
    }
}

/// Acumulados de la operación en el momento de copiar este archivo, para que el
/// progreso por bytes refleje el avance total (no solo el del archivo actual).
#[derive(Clone, Copy)]
struct ProgressCtx {
    /// Bytes de los archivos YA terminados de esta operación.
    prev_bytes: u64,
    /// Total de bytes del plan completo.
    bytes_total: u64,
    /// Archivos ya terminados.
    files_done: usize,
    /// Archivos terminados con cualquier resultado.
    files_ended: usize,
    /// Total de archivos del plan.
    files_total: usize,
    /// Archivos que el usuario ya saltó.
    files_skipped: usize,
    /// Número para saltar este archivo; `0` si no se puede.
    skip_id: u64,
}

/// `true` si la UI puede ofrecer «Saltar» en esta operación: copiar o mover varios archivos.
/// Deshacer (`FailIfOccupied`, o con huellas) devuelve un conjunto completo: no se salta nada.
fn allows_item_skip(plan: &OpPlan, kind: &OpKind, conflict: ConflictPolicy) -> bool {
    matches!(
        kind,
        OpKind::Copy | OpKind::Duplicate | OpKind::Move | OpKind::MoveAs { .. }
    ) && plan.total_files > 1
        && conflict != ConflictPolicy::FailIfOccupied
        && plan.guards.is_empty()
}

/// La copia se interrumpió (cancelar o «Saltar») y no publicó nada. Si para hacerle lugar se
/// había renombrado el archivo existente, se le devuelve su nombre: `to` vuelve a estar como
/// antes de este paso.
fn interrupted_copy_outcome(
    to: &Path,
    record: &mut StepRecord,
    no_replace_rename: &dyn NoReplaceRename,
) -> OpOutcome {
    let Some(displaced) = record.displaced.take() else {
        return OpOutcome::Skipped;
    };
    match no_replace_rename.rename_noreplace(&displaced, to) {
        Ok(()) => OpOutcome::Skipped,
        Err(error) => OpOutcome::Failed(super::displaced_not_restored_failure(
            &displaced,
            &error.to_string(),
        )),
    }
}

/// El paso falló después de renombrar el archivo existente («Renombrar el existente»): se le devuelve
/// su nombre, salvo que el nuevo ya haya entrado. Si la ruta no quedó libre (o la unidad ya no está),
/// el fallo dice dónde quedó y lleva dentro el motivo original.
fn restore_displaced_after_failure(
    to: &Path,
    outcome: OpOutcome,
    record: &mut StepRecord,
    no_replace_rename: &dyn NoReplaceRename,
) -> OpOutcome {
    let OpOutcome::Failed(reason) = outcome else {
        return outcome;
    };
    if reason.starts_with(super::COPIED_SOURCE_KEPT) {
        return OpOutcome::Failed(reason);
    }
    let Some(displaced) = record.displaced.take() else {
        return OpOutcome::Failed(reason);
    };
    OpOutcome::Failed(match no_replace_rename.rename_noreplace(&displaced, to) {
        Ok(()) => reason,
        Err(error) => {
            tracing::warn!(
                "no se pudo devolver su nombre a {}: {error}",
                displaced.display()
            );
            super::displaced_not_restored_failure(&displaced, &reason)
        }
    })
}

/// Ejecuta un paso individual. Devuelve `(ruta_registrada, resultado, bytes_sumados,
/// cuenta_como_archivo)`. En `dest_state` (que llega como `Created`) deja qué se hizo con el
/// destino: `Reused` si la carpeta ya existía, `Replaced` si el archivo sobrescribió a otro.
///
/// `durable_copy` pide que una copia (`Copy`/`Duplicate`) llegue a disco antes de publicarse:
/// lo usa el staging de un Move con reemplazo de árbol, cuyos orígenes se borran después. Un
/// `Move` siempre copia en modo durable en su fallback entre volúmenes.
#[allow(clippy::too_many_arguments)]
fn exec_step(
    step: &OpStep,
    kind: &OpKind,
    record: &mut StepRecord,
    created_dirs: &mut CreatedDirs,
    durable_copy: bool,
    verify: bool,
    links: &super::LinkPlan,
    conflict: ConflictPolicy,
    token: &CancellationToken,
    tx: &Sender<OpMsg>,
    conflict_rx: &Receiver<ConflictDecision>,
    applied_all: &mut Option<ConflictAction>,
    progress: ProgressCtx,
    no_replace_rename: &dyn NoReplaceRename,
) -> (std::path::PathBuf, OpOutcome, u64, bool) {
    match kind {
        OpKind::Copy | OpKind::Duplicate => exec_copy_step(
            step,
            record,
            created_dirs,
            conflict,
            token,
            false,
            durable_copy,
            verify,
            links,
            tx,
            conflict_rx,
            applied_all,
            progress,
            no_replace_rename,
        ),
        OpKind::Move | OpKind::MoveAs { .. } => exec_copy_step(
            step,
            record,
            created_dirs,
            conflict,
            token,
            true,
            true,
            verify,
            links,
            tx,
            conflict_rx,
            applied_all,
            progress,
            no_replace_rename,
        ),
        // La Papelera de Deshacer también la maneja platform (worker de Papelera de la UI).
        OpKind::TrashIfUnchanged { .. } => (
            step.to.clone(),
            OpOutcome::Failed("papelera se maneja en platform".into()),
            0,
            !step.is_dir,
        ),
        OpKind::Delete { to_trash } => {
            if *to_trash {
                // El motor solo hace borrado permanente; la papelera la maneja platform.
                (
                    step.to.clone(),
                    OpOutcome::Failed("papelera se maneja en platform".into()),
                    0,
                    !step.is_dir,
                )
            } else {
                let outcome = exec_delete(step, token);
                let done = matches!(outcome, OpOutcome::Done);
                (
                    step.to.clone(),
                    outcome,
                    if done { step.bytes } else { 0 },
                    true,
                )
            }
        }
        // BatchRename: cada paso ya viene con su par from→to (ordenado por
        // dependencia en el plan); se ejecuta igual que un rename simple, pero nunca pisa un
        // destino que aparezca desde la planificación.
        OpKind::Rename { .. } | OpKind::BatchRename { .. } => {
            let outcome = exec_rename(step, no_replace_rename);
            (step.to.clone(), outcome, 0, true)
        }
        OpKind::CreateDir { name } => {
            let outcome =
                exec_create_dir(&step.to, name, token, &mut record.dest_state, created_dirs);
            (step.to.clone(), outcome, 0, false)
        }
        OpKind::CreateFile { content, .. } => {
            let outcome = exec_create_file(&step.to, content, token, created_dirs);
            (step.to.clone(), outcome, 0, true)
        }
        OpKind::RemoveEmptyDirs => {
            let outcome = exec_remove_empty_dir(&step.to);
            (step.to.clone(), outcome, 0, false)
        }
        OpKind::Compress { .. } | OpKind::Extract => {
            // El worker de zip (ui-slint) maneja estas ops; nunca deberían llegar al engine de pasos.
            debug_assert!(false, "Compress/Extract no pasan por exec_step");
            (
                step.to.clone(),
                OpOutcome::Failed("compress/extract fuera del engine".into()),
                0,
                false,
            )
        }
    }
}

/// Resuelve QUÉ acción aplicar a un choque (el destino `existing` ya existe). Encapsula la lógica
/// de la política y de "aplicar a todos":
///
/// - Políticas fijas (`Skip`/`Overwrite`/`Rename`) → su acción directa.
/// - `Ask` → si hay una acción memorizada (`applied_all`), la reusa SIN preguntar; si no, emite
///   `OpMsg::Conflict` (con metadatos) y espera la `ConflictDecision` de la UI, memorizando la
///   acción si pidió "aplicar a todos".
///
/// `SkipIdentical` es una POLÍTICA, no una acción terminal: cada vez que aplica (sea memorizada o
/// elegida por ítem) compara los metadatos de `existing` vs `incoming` con `are_identical`. Si son
/// idénticos devuelve `Skip` (no recopia lo que ya está igual); si difieren, vuelve a preguntar a
/// la UI (un choque real que merece decisión). Por eso esta función nunca devuelve `SkipIdentical`:
/// lo traduce a `Skip` u otra acción concreta.
#[allow(clippy::too_many_arguments)]
fn resolve_action(
    conflict: ConflictPolicy,
    existing: &Path,
    incoming: &Path,
    token: &CancellationToken,
    tx: &Sender<OpMsg>,
    conflict_rx: &Receiver<ConflictDecision>,
    applied_all: &mut Option<ConflictAction>,
) -> ConflictAction {
    match conflict {
        ConflictPolicy::Skip => ConflictAction::Skip,
        ConflictPolicy::Overwrite => ConflictAction::Overwrite,
        ConflictPolicy::Rename => ConflictAction::Rename,
        // `exec_copy_step` la resuelve antes (el ítem falla con «ocupado»); nunca pisa.
        ConflictPolicy::FailIfOccupied => ConflictAction::Skip,
        ConflictPolicy::Ask => {
            // Acción memorizada con "aplicar a todos". `SkipIdentical` memorizado NO se devuelve
            // tal cual: se evalúa por ítem (idénticos → Skip; si difieren, cae a preguntar).
            if let Some(prev) = applied_all.clone() {
                match prev {
                    ConflictAction::SkipIdentical => {
                        if super::are_identical(existing, incoming) {
                            return ConflictAction::Skip;
                        }
                        // Difieren: este choque merece decisión → preguntar (cae al loop de abajo).
                    }
                    other => return other,
                }
            }
            // Bucle de pregunta: normalmente se pregunta UNA vez. Pero "Saltar idénticos" sobre un
            // par que DIFIERE no es una decisión terminal (la palabra es "saltar", nunca debe
            // sobrescribir en silencio): si difieren, se vuelve a mostrar el modal para que el
            // usuario decida de verdad qué hacer con ESE archivo. Idénticos → Skip y listo.
            loop {
                // Preguntar a la UI: prompt ENRIQUECIDO con metadatos de ambos lados (la UI los
                // muestra LADO A LADO). El motor ya tiene las rutas a mano.
                let _ = tx.send(OpMsg::Conflict(ConflictPrompt::from_paths(
                    existing.to_path_buf(),
                    incoming.to_path_buf(),
                )));
                // Esperar la decisión sin colgar si se cancela: poll con timeout.
                let decision = loop {
                    if token.is_cancelled() {
                        return ConflictAction::Skip;
                    }
                    match conflict_rx.recv_timeout(std::time::Duration::from_millis(50)) {
                        Ok(d) => break d,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            return ConflictAction::Skip;
                        }
                    }
                };
                // "Saltar idénticos" elegido suelto o como política: evaluarlo YA para este ítem.
                // Idénticos → Skip. Si DIFIEREN: memorizar la política si pidió "aplicar a todos"
                // (para que los siguientes idénticos se salten solos) y volver a preguntar por ESTE
                // archivo (nunca sobrescribir sin que el usuario lo confirme explícitamente).
                if matches!(decision.action, ConflictAction::SkipIdentical) {
                    if super::are_identical(existing, incoming) {
                        if decision.apply_all {
                            *applied_all = Some(ConflictAction::SkipIdentical);
                        }
                        return ConflictAction::Skip;
                    }
                    if decision.apply_all {
                        *applied_all = Some(ConflictAction::SkipIdentical);
                    }
                    // Difieren: re-preguntar (el loop vuelve a enviar el prompt).
                    continue;
                }
                // Cualquier otra acción es terminal. "Aplicar a todos" no aplica a `RenameTo` (cada
                // archivo necesita su propio nombre); la UI ya lo deshabilita, pero por las dudas
                // no lo memorizamos.
                if decision.apply_all && !matches!(decision.action, ConflictAction::RenameTo(_)) {
                    *applied_all = Some(decision.action.clone());
                }
                return decision.action;
            }
        }
    }
}

/// Ejecuta un paso de copia (o mover, si `is_move`). Maneja carpetas (crea el dir),
/// conflictos según la política, y copia archivos por buffers (cancelable).
///
/// `durable`: la copia llega a disco antes de publicarse. Lo piden quienes borran el origen
/// después (un Move entre volúmenes, o el staging de un Move con reemplazo de árbol).
#[allow(clippy::too_many_arguments)]
fn exec_copy_step(
    step: &OpStep,
    record: &mut StepRecord,
    created_dirs: &mut CreatedDirs,
    conflict: ConflictPolicy,
    token: &CancellationToken,
    is_move: bool,
    durable: bool,
    verify: bool,
    links: &super::LinkPlan,
    tx: &Sender<OpMsg>,
    conflict_rx: &Receiver<ConflictDecision>,
    applied_all: &mut Option<ConflictAction>,
    progress: ProgressCtx,
    no_replace_rename: &dyn NoReplaceRename,
) -> (std::path::PathBuf, OpOutcome, u64, bool) {
    // Paso de carpeta: asegurar el directorio destino, no cuenta como archivo.
    if step.is_dir {
        let outcome = match ensure_dir(&step.to, &mut record.dest_state, created_dirs) {
            Err(error) => OpOutcome::Failed(error.to_string()),
            Ok(()) if is_move && !token.is_cancelled() => match step.from.as_deref() {
                Some(from) => match remove_empty_move_source(from) {
                    Ok(()) => OpOutcome::Done,
                    Err(error) => {
                        OpOutcome::Failed(super::dir_source_kept_failure(&error.to_string()))
                    }
                },
                None => OpOutcome::Done,
            },
            Ok(()) => OpOutcome::Done,
        };
        return (step.to.clone(), outcome, 0, false);
    }

    let from = match &step.from {
        Some(p) => p.clone(),
        None => {
            return (
                step.to.clone(),
                OpOutcome::Failed("paso sin origen".into()),
                0,
                true,
            )
        }
    };

    // Los enlaces (symlink/junction) nunca se borran a través de ellos. Mover los traslada como enlace
    // (entre unidades: lo recrea y quita el original). En Copiar manda lo que eligió el usuario; sin
    // elección, un enlace a archivo se copia leyendo su contenido y uno a carpeta falla. El origen que
    // el usuario seleccionó se copia siempre por contenido.
    let is_link =
        std::fs::symlink_metadata(&from).is_ok_and(|meta| super::plan::is_link_like(&meta));
    let as_link = is_link
        && (is_move || (links.mode == super::LinkMode::Recreate && !links.is_selected(&from)));
    if is_link && !as_link {
        if links.mode == super::LinkMode::Skip && !links.is_selected(&from) {
            record.skip_reason = Some(super::link_skipped_reason(&from));
            return (step.to.clone(), OpOutcome::Skipped, 0, true);
        }
        if !std::fs::metadata(&from).is_ok_and(|meta| meta.is_file()) {
            let outcome = if token.is_item_interrupted() {
                OpOutcome::Skipped
            } else {
                OpOutcome::Failed(super::link_not_copied_failure(&from))
            };
            return (step.to.clone(), outcome, 0, true);
        }
    }

    // Resolver el destino según la política de conflictos. Con `Ask` (ops-B), si el
    // destino existe se consulta a la UI por ítem: emite `OpMsg::Conflict` y bloquea
    // esperando una `ConflictDecision` por `conflict_rx`. Con "aplicar a todos", la acción
    // elegida se memoriza en `applied_all` y los choques siguientes no vuelven a preguntar.
    let mut overwrite_destination = false;
    // Identidad real: si destino y origen son el mismo archivo (hard link, `\?\`, unidad
    // mapeada vs UNC, nombre 8.3), publicar y luego borrar el origen destruiría el único contenido.
    // Fail-closed: si el destino existe y no se puede saber si es el mismo archivo, el paso falla
    // en vez de arriesgarse a sobrescribirlo o a borrar el origen.
    // Un enlace se compara por el enlace mismo (misma carpeta y nombre), no por lo que enlaza: dos
    // enlaces al mismo lugar son elementos distintos.
    let same_element = || match (from.parent(), step.to.parent()) {
        (Some(source_dir), Some(dest_dir)) if as_link => {
            let same_name = from
                .file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                == step
                    .to
                    .file_name()
                    .map(|name| name.to_string_lossy().to_lowercase());
            Ok(same_name && super::same_identity(source_dir, dest_dir)?)
        }
        _ => super::same_identity(&from, &step.to),
    };
    if step.to.exists() {
        match same_element() {
            Ok(true) => return (step.to.clone(), OpOutcome::Skipped, 0, true),
            Ok(false) => {}
            Err(error) => {
                return (
                    step.to.clone(),
                    OpOutcome::Failed(super::identity_unknown_failure(&error.to_string())),
                    0,
                    true,
                )
            }
        }
    }
    // Deshacer: un destino ocupado no se pisa ni se omite en silencio; falla con el motivo. Sin
    // seguir enlaces: un enlace colgante también ocupa la ruta.
    let fail_if_occupied = conflict == ConflictPolicy::FailIfOccupied;
    if fail_if_occupied && std::fs::symlink_metadata(&step.to).is_ok() {
        return (
            step.to.clone(),
            OpOutcome::Failed(super::destination_occupied_failure(&step.to)),
            0,
            true,
        );
    }
    let to = if step.to.exists() {
        let effective: ConflictAction = resolve_action(
            conflict,
            &step.to,
            &from,
            token,
            tx,
            conflict_rx,
            applied_all,
        );
        match effective {
            ConflictAction::Skip => return (step.to.clone(), OpOutcome::Skipped, 0, true),
            ConflictAction::Rename => super::dedup_name(&step.to, &|p: &Path| p.exists()),
            ConflictAction::Overwrite => {
                overwrite_destination = true;
                step.to.clone()
            }
            // Nombre elegido por el usuario: destino = mismo directorio, nombre nuevo. Si ESE
            // nombre también existe, `dedup_name` lo desambigua (salvaguarda: nunca pisar). Si el
            // nombre quedó vacío/inválido (no debería: la UI valida), se cae a `dedup_name` del
            // destino original para no fallar.
            ConflictAction::RenameTo(name) => {
                let chosen = if name.trim().is_empty() {
                    step.to.clone()
                } else {
                    step.to.with_file_name(name)
                };
                super::dedup_name(&chosen, &|p: &Path| p.exists())
            }
            // "Renombrar antiguo": apartar el EXISTENTE a un nombre " (N)" libre y dejar entrar el
            // nuevo con su nombre original (`step.to`). El rename sin reemplazo cierra la carrera
            // si otro proceso ocupa el respaldo tras dedup_name; ante cualquier error, no se pisa
            // el destino y se reporta el paso como fallido.
            ConflictAction::RenameExisting => {
                let apartado = super::dedup_name(&step.to, &|p: &Path| p.exists());
                if let Err(e) = no_replace_rename.rename_noreplace(&step.to, &apartado) {
                    return (
                        step.to.clone(),
                        OpOutcome::Failed(format!(
                            "no se pudo renombrar el archivo existente: {e}"
                        )),
                        0,
                        true,
                    );
                }
                // El existente ya no está en `step.to`: el nuevo entra con su nombre original.
                // Deshacer lo devuelve a su nombre después de retirar el nuevo.
                record.displaced = Some(apartado);
                step.to.clone()
            }
            // `SkipIdentical` ya se resolvió a Skip/Overwrite (o re-preguntó) dentro de
            // `resolve_action`; nunca debería llegar aquí. Por las dudas, tratamos como Skip.
            ConflictAction::SkipIdentical => return (step.to.clone(), OpOutcome::Skipped, 0, true),
        }
    } else {
        step.to.clone()
    };

    // Asegurar que el directorio padre del destino existe.
    if let Some(parent) = to.parent() {
        if let Err(e) = create_dir_all_tracked(parent, created_dirs) {
            return (to.clone(), OpOutcome::Failed(e.to_string()), 0, true);
        }
    }

    if as_link {
        // Las comprobaciones de arriba pueden preguntar o tardar: vale lo que se pidió mientras tanto.
        if token.is_item_interrupted() {
            let outcome = interrupted_copy_outcome(&to, record, no_replace_rename);
            return (to, outcome, 0, true);
        }
        let placed = place_link(
            &from,
            &to,
            overwrite_destination,
            is_move,
            links,
            no_replace_rename,
        );
        let outcome = match placed {
            Ok(()) => {
                if overwrite_destination {
                    record.dest_state = DestState::Replaced;
                }
                OpOutcome::Done
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                OpOutcome::Failed(super::destination_occupied_failure(&to))
            }
            // Ya trae su propio código: dice dónde quedó el elemento que había.
            Err(error) if super::parse_failure(&error.to_string()).is_some() => {
                OpOutcome::Failed(error.to_string())
            }
            Err(error) if is_move => {
                OpOutcome::Failed(super::link_not_moved_failure(&from, &error.to_string()))
            }
            Err(error) => {
                OpOutcome::Failed(super::link_not_recreated_failure(&from, &error.to_string()))
            }
        };
        return (to, outcome, 0, true);
    }

    // Mover en el mismo volumen: rename rápido, con NOREPLACE cuando el usuario no autorizó
    // sobrescribir. En Linux `rename(2)` reemplaza un destino que aparezca tras el check de
    // conflicto; `rename_noreplace` cierra esa carrera. Si el kernel informa EXDEV, copiamos
    // a un temporal junto al destino y retiramos el origen sólo después de publicar el archivo.
    if is_move {
        // Las comprobaciones de arriba pueden tardar (unidades de red) o preguntar por un conflicto:
        // lo que se pidió mientras tanto vale, porque un rename ya no se puede interrumpir.
        if token.is_item_interrupted() {
            let outcome = interrupted_copy_outcome(&to, record, no_replace_rename);
            return (to, outcome, 0, true);
        }
        let moved = if overwrite_destination {
            std::fs::rename(&from, &to)
        } else {
            no_replace_rename.rename_noreplace(&from, &to)
        };
        match moved {
            Ok(()) => {
                if overwrite_destination {
                    record.dest_state = DestState::Replaced;
                }
                return (to, OpOutcome::Done, step.bytes, true);
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::CrossesDevices || overwrite_destination => {}
            // Algo ocupó el destino tras el chequeo: no se pisó; se dice así.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let failure = super::destination_occupied_failure(&to);
                return (to, OpOutcome::Failed(failure), 0, true);
            }
            Err(error) => return (to, OpOutcome::Failed(error.to_string()), 0, true),
        }
    }

    // Closure que arma y envía el progreso por bytes durante la copia. `this_file`
    // son los bytes de ESTE archivo copiados hasta ahora; se suman a los bytes de
    // los archivos ya terminados (`prev_bytes`) para el total acumulado de la op.
    let mut on_bytes = |this_file: u64| {
        let _ = tx.send(OpMsg::Progress(OpProgress {
            bytes_done: progress.prev_bytes + this_file,
            bytes_total: progress.bytes_total,
            files_done: progress.files_done,
            files_ended: progress.files_ended,
            files_total: progress.files_total,
            current: from.clone(),
            verifying: false,
            files_skipped: progress.files_skipped,
            skip_id: progress.skip_id,
        }));
    };

    // Un Move entre volúmenes borra el origen justo después de publicar (y un Move con
    // reemplazo de árbol, al finalizar el árbol): la copia debe ser durable (en disco) antes de
    // eso, o un corte de luz perdería ambos lados.
    match no_replace_rename.copy_and_publish(
        &from,
        &to,
        overwrite_destination,
        is_move || durable,
        token,
        &mut on_bytes,
    ) {
        Ok(true) => {
            if overwrite_destination {
                record.dest_state = DestState::Replaced;
            }
            // «Verificar después de copiar»: releer origen y destino ANTES de retirar el origen
            // de un Move. Si no coinciden (o no se puede releer) el origen queda intacto; el
            // destino se borra solo si lo creó esta op (si reemplazó otro archivo, ese ya se
            // sustituyó al publicar y queda la copia dudosa: el fallo avisa para reintentar).
            if verify {
                // Si la copia ya reemplazó un archivo, saltarla no lo devolvería: desde aquí este
                // archivo sólo se puede verificar (o cancelar todo).
                let skip_id = if overwrite_destination {
                    token.end_item();
                    0
                } else {
                    progress.skip_id
                };
                let mut on_verify = |_checked: u64| {
                    let _ = tx.send(OpMsg::Progress(OpProgress {
                        bytes_done: progress.prev_bytes + step.bytes,
                        bytes_total: progress.bytes_total,
                        files_done: progress.files_done,
                        files_ended: progress.files_ended,
                        files_total: progress.files_total,
                        current: from.clone(),
                        verifying: true,
                        files_skipped: progress.files_skipped,
                        skip_id,
                    }));
                };
                let verdict = verify_same_content(&from, &to, token, &mut on_verify);
                // Borra la copia dudosa solo si la creó esta op. La copia hereda «solo lectura»
                // del origen: se quita antes de borrar. Si aun así no se puede (otro programa
                // la tiene abierta), se informa en vez de dejarla en silencio.
                let discard_created = |to: &Path| -> Result<(), String> {
                    if overwrite_destination {
                        return Ok(());
                    }
                    clear_readonly(to);
                    match std::fs::remove_file(to) {
                        Ok(()) => Ok(()),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        Err(error) => {
                            Err(super::verify_discard_failed_failure(to, &error.to_string()))
                        }
                    }
                };
                match verdict {
                    Ok(VerifyVerdict::Same) => {}
                    Ok(VerifyVerdict::Cancelled) => {
                        let outcome = match discard_created(&to) {
                            Ok(()) => interrupted_copy_outcome(&to, record, no_replace_rename),
                            Err(failure) => OpOutcome::Failed(failure),
                        };
                        return (to, outcome, 0, true);
                    }
                    Ok(VerifyVerdict::Different) => {
                        let failure = match discard_created(&to) {
                            Err(failure) => failure,
                            Ok(()) if overwrite_destination => {
                                super::verify_mismatch_replaced_failure(&to)
                            }
                            Ok(()) => super::verify_mismatch_failure(&to),
                        };
                        return (to, OpOutcome::Failed(failure), 0, true);
                    }
                    Err(error) => {
                        let failure = match discard_created(&to) {
                            Err(failure) => failure,
                            Ok(()) => super::verify_unreadable_failure(&error.to_string()),
                        };
                        return (to, OpOutcome::Failed(failure), 0, true);
                    }
                }
            }
            if is_move {
                // Borrar el origen solo tras una copia publicada (fin del move cross-volume).
                if let Err(e) = std::fs::remove_file(&from) {
                    return (
                        to,
                        OpOutcome::Failed(format!("{}{e}", super::COPIED_SOURCE_KEPT)),
                        step.bytes,
                        true,
                    );
                }
            }
            (to, OpOutcome::Done, step.bytes, true)
        }
        Ok(false) => {
            // Por cancelación o «Saltar»: el parcial vive en un temporal junto al destino y se
            // limpia al descartarlo. El destino anterior nunca se abre ni se trunca antes de
            // publicar.
            let outcome = interrupted_copy_outcome(&to, record, no_replace_rename);
            (to, outcome, 0, true)
        }
        // Publicar sin reemplazo encontró el destino ocupado (apareció durante la copia).
        Err(e) if !overwrite_destination && e.kind() == std::io::ErrorKind::AlreadyExists => {
            let failure = super::destination_occupied_failure(&to);
            (to, OpOutcome::Failed(failure), 0, true)
        }
        Err(e) => {
            // El temporal se limpia al salir; cualquier destino previo se conserva.
            (to, OpOutcome::Failed(e.to_string()), 0, true)
        }
    }
}

/// Deja en `to` el enlace `from`: lo renombra (Mover en la misma unidad) o crea uno equivalente y, si
/// es un Move, quita el original. Nunca toca aquello a lo que apunta. Con `overwrite` reemplaza un
/// archivo u otro enlace, pero jamás una carpeta de verdad (`AlreadyExists`): lo anterior se aparta al
/// lado y vuelve a su nombre si algo falla.
fn place_link(
    from: &Path,
    to: &Path,
    overwrite: bool,
    is_move: bool,
    links: &super::LinkPlan,
    platform: &dyn NoReplaceRename,
) -> std::io::Result<()> {
    let previous = match optional_symlink_metadata(to)? {
        None => None,
        Some(metadata)
            if overwrite && (!metadata.is_dir() || super::plan::is_link_like(&metadata)) =>
        {
            let mut name = std::ffi::OsString::from(".naygo-anterior-");
            name.push(to.file_name().unwrap_or_default());
            let aside = super::dedup_name(&to.with_file_name(name), &|path: &Path| {
                std::fs::symlink_metadata(path).is_ok()
            });
            platform.rename_noreplace(to, &aside)?;
            Some((aside, super::plan::is_link_like(&metadata)))
        }
        Some(_) => return Err(std::io::ErrorKind::AlreadyExists.into()),
    };
    if let Err(error) = place_link_in_free_path(from, to, is_move, links, platform) {
        if let Some((aside, _)) = &previous {
            if let Err(restore) = platform.rename_noreplace(aside, to) {
                tracing::warn!(
                    "no se pudo devolver su nombre a {}: {restore}",
                    aside.display()
                );
                return Err(std::io::Error::other(
                    super::displaced_not_restored_failure(aside, &error.to_string()),
                ));
            }
        }
        return Err(error);
    }
    if let Some((aside, was_link)) = previous {
        let removed = if was_link {
            super::links::remove_link(&aside)
        } else {
            clear_readonly(&aside);
            std::fs::remove_file(&aside)
        };
        if let Err(error) = removed {
            // El enlace ya está en su lugar: sólo sobra el elemento apartado.
            tracing::warn!("no se pudo quitar {}: {error}", aside.display());
        }
    }
    Ok(())
}

fn place_link_in_free_path(
    from: &Path,
    to: &Path,
    is_move: bool,
    links: &super::LinkPlan,
    platform: &dyn NoReplaceRename,
) -> std::io::Result<()> {
    if is_move {
        match platform.rename_noreplace(from, to) {
            Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {}
            result => return result,
        }
    }
    let target = super::links::target_for_copy(from, &links.roots)?;
    platform.recreate_link(from, &target, to)?;
    if is_move {
        let removed = if super::links::still_matches(from, &target, &links.roots) {
            super::links::remove_link(from)
        } else {
            Err(std::io::Error::other(
                "el origen cambió durante el movimiento y se conserva",
            ))
        };
        if let Err(error) = removed {
            // No se pudo mover de verdad: queda como estaba, no duplicado.
            let _ = super::links::remove_link(to);
            return Err(error);
        }
    }
    Ok(())
}

/// Resultado de comparar origen y destino tras copiar.
#[derive(Debug, PartialEq, Eq)]
enum VerifyVerdict {
    Same,
    Different,
    Cancelled,
}

/// Lee de `reader` hasta llenar `buf` o llegar al final; devuelve los bytes leídos.
fn read_full(reader: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// Compara byte a byte `from` con `to` en bloques de `BUF_SIZE`, sin hash ni dependencias. Es
/// cancelable (y respeta la pausa) entre bloques; `on_checked` recibe los bytes ya comparados
/// con throttle (~100 ms). Limitación: Windows puede servir `to` desde su caché, así que esto no
/// garantiza lo que hay en el disco físico.
fn verify_same_content(
    from: &Path,
    to: &Path,
    token: &CancellationToken,
    mut on_checked: impl FnMut(u64),
) -> std::io::Result<VerifyVerdict> {
    let mut a = std::fs::File::open(from)?;
    let mut b = std::fs::File::open(to)?;
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(VerifyVerdict::Different);
    }
    let mut buf_a = vec![0u8; BUF_SIZE];
    let mut buf_b = vec![0u8; BUF_SIZE];
    let mut checked: u64 = 0;
    let mut last_emit = std::time::Instant::now();
    on_checked(0);
    loop {
        token.wait_if_paused();
        if token.is_item_interrupted() {
            return Ok(VerifyVerdict::Cancelled);
        }
        let n_a = read_full(&mut a, &mut buf_a)?;
        let n_b = read_full(&mut b, &mut buf_b)?;
        if n_a != n_b || buf_a[..n_a] != buf_b[..n_b] {
            return Ok(VerifyVerdict::Different);
        }
        if n_a == 0 {
            return Ok(VerifyVerdict::Same);
        }
        checked += n_a as u64;
        if last_emit.elapsed() >= std::time::Duration::from_millis(100) {
            on_checked(checked);
            last_emit = std::time::Instant::now();
        }
    }
}

/// Lo que un paso deja anotado además de su resultado (lo lee deshacer).
#[derive(Default)]
struct StepRecord {
    /// Qué se hizo con el destino (`Created` salvo que el paso diga otra cosa).
    dest_state: DestState,
    /// «Renombrar el existente»: dónde quedó apartado el archivo que ocupaba el destino.
    displaced: Option<PathBuf>,
    /// Motivo codificado de un paso omitido.
    skip_reason: Option<String>,
}

/// Carpetas de una ejecución del motor: las que creó (en orden de creación) y las que ya se
/// aseguraron como carpeta padre, para no volver a consultarlas en cada archivo.
#[derive(Default)]
struct CreatedDirs {
    created: std::collections::HashSet<crate::path_identity::PathIdentityKey>,
    paths: Vec<PathBuf>,
    ensured: std::collections::HashSet<crate::path_identity::PathIdentityKey>,
}

impl CreatedDirs {
    fn record(&mut self, dir: &Path) {
        let key = crate::path_identity::key(dir);
        if self.created.insert(key.clone()) {
            self.paths.push(dir.to_path_buf());
        }
        self.ensured.insert(key);
    }

    fn was_created(&self, dir: &Path) -> bool {
        self.created.contains(&crate::path_identity::key(dir))
    }
}

/// Asegura que exista la carpeta `dir` creando, de arriba hacia abajo y con `create_dir`, cada
/// ancestro que falte. Sólo se anotan como creadas las que esta llamada creó de verdad (`Ok`): un
/// `AlreadyExists` es una carpeta que hizo otro y no es de esta op. Una carpeta ya asegurada en
/// esta ejecución no se vuelve a consultar: copiar N archivos en una carpeta cuesta una sola
/// consulta, no una por archivo (antes del lote, `create_dir_all` hacía 2 llamadas por archivo).
fn create_dir_all_tracked(dir: &Path, dirs: &mut CreatedDirs) -> std::io::Result<()> {
    if dir.as_os_str().is_empty() || dirs.ensured.contains(&crate::path_identity::key(dir)) {
        return Ok(());
    }
    // Tramo que falta, de la más profunda a la menos profunda; corta en la primera que existe.
    let mut missing = Vec::new();
    for ancestor in dir.ancestors() {
        if ancestor.as_os_str().is_empty()
            || dirs.ensured.contains(&crate::path_identity::key(ancestor))
        {
            break;
        }
        match std::fs::symlink_metadata(ancestor) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => missing.push(ancestor),
            Err(error) => return Err(error),
            Ok(metadata) if ancestor == dir && metadata.is_dir() => {
                // Caso común: la carpeta ya existe. Una sola consulta por carpeta y ejecución.
                dirs.ensured.insert(crate::path_identity::key(dir));
                return Ok(());
            }
            Ok(_) => {
                // Existe: si no es carpeta (o es un enlace que no lleva a una), el `create_dir`
                // del hijo fallará con su error, igual que antes con `create_dir_all`.
                break;
            }
        }
    }
    for ancestor in missing.into_iter().rev() {
        match std::fs::create_dir(ancestor) {
            Ok(()) => dirs.record(ancestor),
            // La creó otro entre la consulta y ahora: existe, pero no es nuestra.
            Err(error)
                if error.kind() == std::io::ErrorKind::AlreadyExists && ancestor.is_dir() => {}
            Err(error) => return Err(error),
        }
    }
    if !dir.is_dir() {
        return Err(std::io::Error::from(std::io::ErrorKind::NotADirectory));
    }
    dirs.ensured.insert(crate::path_identity::key(dir));
    Ok(())
}

/// Asegura que `dir` exista como carpeta (creando las carpetas padre que falten) y deja en
/// `dest_state` si es de esta ejecución (`Created`: la creó ahora o antes, como carpeta padre de
/// otro paso) o ya estaba (`Reused`). La última carpeta se crea con `create_dir`, así un
/// `AlreadyExists` fuera de `created` dice con certeza que no es nuestra.
fn ensure_dir(
    dir: &Path,
    dest_state: &mut DestState,
    created: &mut CreatedDirs,
) -> std::io::Result<()> {
    if let Some(parent) = dir.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        create_dir_all_tracked(parent, created)?;
    }
    match std::fs::create_dir(dir) {
        Ok(()) => {
            created.record(dir);
            *dest_state = DestState::Created;
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() => {
            *dest_state = if created.was_created(dir) {
                DestState::Created
            } else {
                DestState::Reused
            };
            created.ensured.insert(crate::path_identity::key(dir));
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// Paso de [`OpKind::RemoveEmptyDirs`]: quita `dir` sólo si es una carpeta real y está vacía.
/// Una carpeta con contenido, un enlace, un archivo o una ruta ausente quedan como están
/// (`Skipped`): ese contenido pudo ser del usuario. No recorre ni borra nada más.
fn exec_remove_empty_dir(dir: &Path) -> OpOutcome {
    let metadata = match std::fs::symlink_metadata(dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return OpOutcome::Skipped,
        Err(error) => return OpOutcome::Failed(error.to_string()),
    };
    if !metadata.is_dir() || super::plan::is_link_like(&metadata) {
        return OpOutcome::Skipped;
    }
    match std::fs::remove_dir(dir) {
        Ok(()) => OpOutcome::Done,
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::DirectoryNotEmpty | std::io::ErrorKind::NotFound
            ) =>
        {
            OpOutcome::Skipped
        }
        Err(error) => OpOutcome::Failed(error.to_string()),
    }
}

/// Retira únicamente un directorio de origen vacío después de mover sus descendientes.
/// Los directorios que aún contienen archivos (por ejemplo, omitidos o fallidos) se conservan.
/// No sigue ni elimina symlinks/junctions y trata una ruta ya ausente como trabajo terminado.
fn remove_empty_move_source(from: &Path) -> std::io::Result<()> {
    let metadata = match std::fs::symlink_metadata(from) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Ok(());
    }
    match std::fs::remove_dir(from) {
        Ok(()) => Ok(()),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::DirectoryNotEmpty | std::io::ErrorKind::NotFound
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// Copia `from` → `to` por bloques de 256KB, chequeando la cancelación y la pausa
/// entre bloques. Devuelve `Ok(true)` si copió todo, `Ok(false)` si se canceló a
/// media copia, `Err` ante un error de I/O.
///
/// `on_bytes` recibe los bytes copiados de ESTE archivo hasta el momento. Se llama
/// con throttle (cada ~100 ms, no por bloque) durante la copia y una vez al final
/// con el total del archivo; así una copia larga emite progreso en vivo sin inundar
/// el canal. El llamador arma el `OpProgress` sumando los bytes de archivos previos.
///
/// Antes de publicar copia las fechas del origen (modificación y acceso; creación en Windows)
/// y, si `durable`, fuerza el contenido a disco (`sync_all`). Los permisos se aplican antes de
/// publicar en Unix (modo POSIX) y después en Windows, porque `persist` de tempfile resetea los
/// atributos del temporal a `NORMAL` y borraría el solo lectura.
fn copy_buffered(
    from: &Path,
    to: &Path,
    overwrite: bool,
    durable: bool,
    token: &CancellationToken,
    mut on_bytes: impl FnMut(u64),
    mut after_chunk: impl FnMut(),
) -> std::io::Result<bool> {
    let mut reader = std::fs::File::open(from)?;
    let source_metadata = reader.metadata()?;
    let source_permissions = source_metadata.permissions();
    let parent = to
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut writer = tempfile::Builder::new()
        .prefix(".naygo-copy-")
        .tempfile_in(parent)?;
    let mut buf = vec![0u8; BUF_SIZE];
    let mut copied: u64 = 0;
    let mut last_emit = std::time::Instant::now();
    loop {
        // Pausa: suspende sin cerrar el archivo; retorna al reanudar, cancelar o saltar.
        token.wait_if_paused();
        if token.is_item_interrupted() {
            return Ok(false);
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        copied += n as u64;
        after_chunk();
        if last_emit.elapsed() >= std::time::Duration::from_millis(100) {
            on_bytes(copied);
            last_emit = std::time::Instant::now();
        }
    }
    writer.flush()?;
    if token.is_item_interrupted() {
        return Ok(false);
    }
    // Fechas después de la última escritura (escribir actualiza la de modificación).
    writer.as_file().set_times(source_times(&source_metadata))?;
    if durable {
        writer.as_file().sync_all()?;
        // En una unidad lenta ese paso puede tardar bastante: lo que se pidió mientras tanto vale.
        if token.is_item_interrupted() {
            return Ok(false);
        }
    }
    #[cfg(not(windows))]
    std::fs::set_permissions(writer.path(), source_permissions)?;
    // Publicar sólo después de copiar y aplicar metadatos: persist reemplaza atómicamente cuando
    // se autorizó Overwrite; persist_noclobber vuelve a validar el destino al final y no puede
    // pisar una ruta que apareció durante la copia. El temporal comparte filesystem con `to`.
    let persisted = if overwrite {
        match writer.persist(to) {
            // Sobrescribir autorizado sobre un destino de solo lectura: `persist` (rename con
            // reemplazo) da acceso denegado. Se quita el atributo y se reintenta una vez.
            Err(error) if error.error.kind() == std::io::ErrorKind::PermissionDenied => {
                let mut pending = Some(error.file);
                let mut published = None;
                super::retry_over_readonly_destination(to, error.error, || {
                    let file = pending
                        .take()
                        .ok_or_else(|| std::io::Error::other("temporal ya consumido"))?;
                    match file.persist(to) {
                        Ok(file) => {
                            published = Some(file);
                            Ok(())
                        }
                        Err(error) => {
                            pending = Some(error.file);
                            Err(error.error)
                        }
                    }
                })
                .map(|()| published.expect("persist devolvió Ok"))
            }
            other => other.map_err(|error| error.error),
        }
    } else {
        writer.persist_noclobber(to).map_err(|error| error.error)
    };
    let published = match persisted {
        Ok(file) => file,
        Err(error) => {
            return Err(std::io::Error::new(
                error.kind(),
                super::publish_failed_failure(&error.to_string()),
            ));
        }
    };
    if durable {
        sync_parent_dir(to);
    }
    drop(published);
    // Windows: persist dejó el archivo con atributos NORMAL. `Permissions` de Windows guarda los
    // atributos del origen (solo lectura, oculto, sistema, archivo) y `set_permissions` los
    // reaplica todos con SetFileAttributesW.
    #[cfg(windows)]
    std::fs::set_permissions(to, source_permissions).map_err(|error| {
        std::io::Error::new(
            error.kind(),
            format!("copiado pero no se aplicaron los atributos del origen: {error}"),
        )
    })?;
    // Emisión final sólo después de que la publicación tuvo éxito.
    on_bytes(copied);
    Ok(true)
}

/// Fechas del origen a aplicar a la copia. Las que la plataforma no informa se omiten (el
/// filesystem deja la actual) en vez de fallar la copia entera.
fn source_times(metadata: &std::fs::Metadata) -> std::fs::FileTimes {
    let mut times = std::fs::FileTimes::new();
    if let Ok(modified) = metadata.modified() {
        times = times.set_modified(modified);
    }
    if let Ok(accessed) = metadata.accessed() {
        times = times.set_accessed(accessed);
    }
    #[cfg(windows)]
    if let Ok(created) = metadata.created() {
        use std::os::windows::fs::FileTimesExt;
        times = times.set_created(created);
    }
    times
}

/// Unix: tras el rename, sincroniza el directorio para que la entrada nueva también sea durable
/// antes de que un Move borre el origen. Best-effort: algunos filesystems no lo admiten. No-op
/// en Windows: ahí la durabilidad del rename la da `MOVEFILE_WRITE_THROUGH` en `platform`
/// (publicación de cada copia durable y [`NoReplaceRename::rename_noreplace_durable`]).
fn sync_parent_dir(to: &Path) {
    if let Some(parent) = to.parent().filter(|p| !p.as_os_str().is_empty()) {
        sync_dir(parent);
    }
}

/// Unix: fuerza a disco las entradas de la carpeta `dir`. Best-effort; no-op fuera de Unix.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(dir) = std::fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Abstrae la operación de renombrado rápido de Move para mantener Win32 fuera de `core`.
/// Las implementaciones de plataforma deben fallar si el destino ya existe. El fallback nativo
/// de `core` queda para consumidores autónomos; en Windows la UI inyecta el adaptador de `platform`.
pub trait NoReplaceRename: Send + Sync {
    fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()>;

    /// Igual que [`rename_noreplace`](Self::rename_noreplace), pero el rename queda en disco
    /// antes de volver. Lo usa la publicación del árbol de un Move con reemplazo: después se
    /// borran los orígenes, quizá en otro volumen, y un corte de luz no puede deshacer la
    /// publicación sin deshacer también ese borrado.
    ///
    /// Por defecto: el rename normal + sincronizar en Unix las carpetas que cambiaron
    /// (best-effort). `platform` lo reemplaza en Windows por `MoveFileExW` con
    /// `MOVEFILE_WRITE_THROUGH`.
    fn rename_noreplace_durable(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        self.rename_noreplace(from, to)?;
        sync_parent_dir(to);
        if from.parent() != to.parent() {
            sync_parent_dir(from);
        }
        Ok(())
    }

    /// Crea en `to` (libre; si no, falla) un enlace del mismo tipo que `from`, apuntando a `target`.
    ///
    /// Por defecto crea un symlink; `platform` lo reemplaza en Windows para recrear una junction como
    /// junction, que a diferencia del symlink no pide permisos.
    fn recreate_link(&self, from: &Path, target: &Path, to: &Path) -> std::io::Result<()> {
        super::links::symlink_like(from, target, to)
    }

    /// Copia `from` a un temporal junto a `to` y lo publica en `to` solo al terminar.
    ///
    /// - `overwrite`: la publicación reemplaza un `to` existente; si es `false`, un destino que
    ///   aparezca durante la copia hace fallar la publicación (`AlreadyExists`) sin pisarlo.
    /// - `durable`: el contenido llega a disco antes de publicar (lo pide un Move entre
    ///   volúmenes, que borra el origen justo después).
    /// - `on_bytes`: bytes de ESTE archivo copiados hasta ahora, con throttle (~100 ms) y una
    ///   emisión final tras publicar.
    ///
    /// Devuelve `Ok(true)` si publicó, `Ok(false)` si se canceló o se saltó el archivo
    /// ([`CancellationToken::is_item_interrupted`]; sin parcial ni temporal) y
    /// `Err` ante un error de I/O (el temporal se borra; un destino previo queda intacto).
    ///
    /// La implementación por defecto es la copia por buffers de `core` (fechas, permisos y
    /// solo lectura preservados); `platform` la reemplaza en Windows por `CopyFile2`, que además
    /// preserva atributos y flujos alternativos (ADS).
    fn copy_and_publish(
        &self,
        from: &Path,
        to: &Path,
        overwrite: bool,
        durable: bool,
        token: &CancellationToken,
        on_bytes: &mut dyn FnMut(u64),
    ) -> std::io::Result<bool> {
        copy_buffered(from, to, overwrite, durable, token, on_bytes, || {})
    }
}

/// Implementación autónoma del core: atómica en Linux y best-effort en Windows/otros targets.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeNoReplaceRename;

impl NoReplaceRename for NativeNoReplaceRename {
    fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        rename_noreplace(from, to)
    }
}

/// Renombra sin reemplazar un destino que pudiera aparecer durante la operación.
#[cfg(target_os = "linux")]
fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        from,
        rustix::fs::CWD,
        to,
        rustix::fs::RenameFlags::NOREPLACE,
    )
    .map_err(std::io::Error::from)
}

/// Windows permite que `std::fs::rename` reemplace el destino; comprobar primero evita
/// sobrescrituras ante conflictos ya visibles para consumidores autónomos, pero no cierra una
/// creación concurrente. La UI debe inyectar la implementación de `platform`, que sí renombra
/// atómicamente sin reemplazar; el fallback entre volúmenes permanece cancelable en el motor.
#[cfg(windows)]
fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(to) {
        Ok(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "el destino ya existe",
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    std::fs::rename(from, to)
}

/// Fallback para targets fuera del alfa Ubuntu/Windows: comprueba antes de `rename`, pero la
/// operación no ofrece garantía atómica de no reemplazo en todos los sistemas.
#[cfg(not(any(target_os = "linux", windows)))]
fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "el destino apareció antes del movimiento",
        ));
    }
    std::fs::rename(from, to)
}

/// Borra (permanente) un archivo o carpeta del paso. El borrado de carpetas es
/// CANCELABLE por entrada (un `remove_dir_all` crudo no se puede interrumpir: una
/// carpeta grande congelaría el worker hasta terminar). Cancelar a mitad deja lo no
/// alcanzado en disco y reporta el paso como Skipped (la op entera sale como Cancelled).
fn exec_delete(step: &OpStep, token: &CancellationToken) -> OpOutcome {
    let target = step.from.as_ref().unwrap_or(&step.to);
    if step.is_dir {
        if token.is_cancelled() {
            return OpOutcome::Skipped;
        }
        match remove_dir_tolerante(target) {
            Ok(()) => OpOutcome::Done,
            // Compatibilidad con journals antiguos, donde una carpeta completa era un solo paso.
            Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => {
                match remove_dir_all_cancelable(target, token) {
                    Ok(true) => OpOutcome::Done,
                    Ok(false) => OpOutcome::Skipped,
                    Err(e) => OpOutcome::Failed(e.to_string()),
                }
            }
            Err(e) => OpOutcome::Failed(e.to_string()),
        }
    } else {
        match std::fs::remove_file(target) {
            Ok(()) => OpOutcome::Done,
            Err(e) => OpOutcome::Failed(e.to_string()),
        }
    }
}

/// Borrado recursivo CANCELABLE de un directorio: recorre el árbol con una pila
/// propia (post-orden: primero el contenido, luego el dir vacío) y chequea `token`
/// por entrada (mismo patrón que `sizing::dir_size_walk`). Devuelve `Ok(true)` si
/// borró todo, `Ok(false)` si se canceló a mitad (queda en disco lo no alcanzado),
/// `Err` ante un error de I/O (permiso denegado, archivo en uso). Una ruta que
/// desaparece a mitad del recorrido NO es error (el objetivo —que no exista— ya se
/// cumplió). No sigue symlinks: borra el enlace, nunca el destino del enlace.
fn remove_dir_all_cancelable(root: &Path, token: &CancellationToken) -> std::io::Result<bool> {
    // Contrato de `remove_dir_all`: la raíz debe ser un directorio; un archivo aquí
    // es un error de planificación (no se borra un archivo suelto por esta vía).
    let root_meta = std::fs::symlink_metadata(root)?;
    if !root_meta.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("no es un directorio: {}", root.display()),
        ));
    }
    // Pila de trabajo: (ruta, contenido_ya_borrado). El bool marca el pase de
    // post-orden: al re-encontrar un dir con el flag en true, ya está vacío y se borra.
    let mut stack: Vec<(std::path::PathBuf, bool)> = vec![(root.to_path_buf(), false)];
    while let Some((path, emptied)) = stack.pop() {
        if token.is_cancelled() {
            return Ok(false);
        }
        if emptied {
            remove_dir_tolerante(&path)?;
            continue;
        }
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            // Desapareció a mitad del borrado (otro proceso): objetivo cumplido.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let ft = meta.file_type();
        if ft.is_symlink() {
            // Enlace: borrar el ENLACE, nunca seguirlo. En Windows un symlink a
            // carpeta/junction solo se borra con remove_dir (remove_file falla).
            if std::fs::remove_file(&path).is_err() {
                remove_dir_tolerante(&path)?;
            }
        } else if ft.is_dir() {
            stack.push((path.clone(), true));
            for entry in std::fs::read_dir(&path)? {
                let entry = entry?;
                stack.push((entry.path(), false));
            }
        } else {
            clear_readonly(&path);
            remove_file_tolerante(&path)?;
        }
    }
    Ok(true)
}

/// Borra un archivo tolerando que haya desaparecido (NotFound = objetivo cumplido).
fn remove_file_tolerante(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Borra un directorio (vacío o enlace) tolerando que haya desaparecido.
fn remove_dir_tolerante(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Quita el atributo de solo-lectura antes de borrar (Windows no deja borrar
/// archivos readonly; el `remove_dir_all` de std hace esto internamente).
// allow: el lint advierte por Unix (world-writable), pero esta fn es Windows-only.
#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
fn clear_readonly(path: &Path) {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
}

/// En no-Windows el atributo readonly no bloquea el borrado: no-op.
#[cfg(not(windows))]
fn clear_readonly(_path: &Path) {}

/// Renombra `from` → `to` (mismo directorio, nombre nuevo) sin pisar un destino concurrente.
fn exec_rename(step: &OpStep, no_replace_rename: &dyn NoReplaceRename) -> OpOutcome {
    let from = match &step.from {
        Some(p) => p,
        None => return OpOutcome::Failed("rename sin origen".into()),
    };
    // Rename hacia otra carpeta (deshacer un Move con conflicto renombrado): la carpeta pudo
    // retirarse con el Move y la recrea otro pedido del mismo deshacer, sin orden garantizado.
    if from.parent() != step.to.parent() {
        if let Some(parent) = step.to.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                return OpOutcome::Failed(error.to_string());
            }
        }
    }
    // En Windows, un cambio que solo altera el case apunta al mismo nombre lógico. Debe usar
    // rename normal para que NTFS actualice la grafía; el adaptador no-clobber lo interpretaría
    // como un destino ya ocupado. No puede reemplazar otro archivo: ambas rutas son el mismo
    // componente dentro del mismo directorio lógico.
    #[cfg(windows)]
    let result = if crate::path_identity::key(from) == crate::path_identity::key(&step.to) {
        std::fs::rename(from, &step.to)
    } else {
        no_replace_rename.rename_noreplace(from, &step.to)
    };
    #[cfg(not(windows))]
    let result = no_replace_rename.rename_noreplace(from, &step.to);

    match result {
        Ok(()) => OpOutcome::Done,
        // El rename nunca reemplaza: si el nombre ya estaba tomado, se dice así.
        Err(e)
            if e.kind() == std::io::ErrorKind::AlreadyExists
                || (e.kind() != std::io::ErrorKind::NotFound
                    && crate::path_identity::key(from) != crate::path_identity::key(&step.to)
                    && std::fs::symlink_metadata(&step.to).is_ok()) =>
        {
            OpOutcome::Failed(super::destination_occupied_failure(&step.to))
        }
        Err(e) => OpOutcome::Failed(e.to_string()),
    }
}

/// Recupera el directorio base del plan sin canonicalizar ni consultar el filesystem.
fn creation_base<'a>(to: &'a Path, name: &str) -> Option<&'a Path> {
    let parts = super::names::relative_components(name)?;
    let mut base = to;
    for _ in parts {
        base = base.parent()?;
    }
    // Una ruta relativa sin directorio explícito tiene como base el directorio de trabajo.
    Some(if base.as_os_str().is_empty() {
        Path::new(".")
    } else {
        base
    })
}

/// Crea la jerarquía relativa en el worker, sin recrear deliberadamente el destino base si ya
/// falta. La comprobación y la creación no son atómicas ante cambios concurrentes del filesystem.
fn exec_create_dir(
    to: &Path,
    name: &str,
    token: &CancellationToken,
    dest_state: &mut DestState,
    created: &mut CreatedDirs,
) -> OpOutcome {
    exec_create_dir_with_probe(to, name, token, dest_state, created, |base| {
        let metadata = std::fs::metadata(base)?;
        if metadata.is_dir() {
            Ok(())
        } else {
            Err(std::io::Error::from(std::io::ErrorKind::NotADirectory))
        }
    })
}

/// La consulta puede quedar bloqueada en el SO. Al retornar, observar cancelación antes de
/// cualquier creación; el cierre de esta ventana no hace atómica la operación del filesystem.
fn exec_create_dir_with_probe(
    to: &Path,
    name: &str,
    token: &CancellationToken,
    dest_state: &mut DestState,
    created: &mut CreatedDirs,
    probe: impl FnOnce(&Path) -> std::io::Result<()>,
) -> OpOutcome {
    let Some(base) = creation_base(to, name) else {
        return OpOutcome::Failed(
            std::io::Error::from(std::io::ErrorKind::InvalidInput).to_string(),
        );
    };
    if token.is_cancelled() {
        return OpOutcome::Skipped;
    }
    let result = probe(base);
    if token.is_cancelled() {
        return OpOutcome::Skipped;
    }
    if let Err(error) = result {
        return OpOutcome::Failed(error.to_string());
    }
    // «Nueva carpeta» sobre una existente termina bien, pero la carpeta no es de esta op.
    // Las intermedias que faltaban («a/b/c») quedan anotadas como creadas por esta op.
    match ensure_dir(to, dest_state, created) {
        Ok(()) => OpOutcome::Done,
        Err(e) => OpOutcome::Failed(e.to_string()),
    }
}

/// Tope de una plantilla de archivo nuevo: las reales pesan pocos KB y se leen enteras a memoria.
const MAX_TEMPLATE_BYTES: u64 = 64 * 1024 * 1024;
/// Tramo entre dos consultas de cancelación al leer la plantilla y al escribir el archivo nuevo.
const NEW_FILE_CHUNK: usize = 256 * 1024;

/// Contenido inicial del archivo nuevo, o `None` si se canceló mientras se leía la plantilla.
fn read_new_file_content(
    content: &NewFileContent,
    token: &CancellationToken,
) -> std::io::Result<Option<Vec<u8>>> {
    let path = match content {
        NewFileContent::Empty => return Ok(Some(Vec::new())),
        NewFileContent::Bytes(bytes) => return Ok(Some(bytes.clone())),
        NewFileContent::Template(path) => path,
    };
    std::fs::File::open(path)
        .and_then(|file| read_template(file, token))
        .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

/// Lee la plantilla por tramos: puede estar en un disco lento o de red.
fn read_template(
    mut source: impl Read,
    token: &CancellationToken,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    loop {
        let read = source
            .by_ref()
            .take(NEW_FILE_CHUNK as u64)
            .read_to_end(&mut bytes)?;
        if token.is_cancelled() {
            return Ok(None);
        }
        if bytes.len() as u64 > MAX_TEMPLATE_BYTES {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        if read == 0 {
            return Ok(Some(bytes));
        }
    }
}

/// Escribe `bytes` por tramos. `false` si se canceló antes de terminar.
fn write_new_file(
    mut out: impl Write,
    bytes: &[u8],
    token: &CancellationToken,
) -> std::io::Result<bool> {
    for chunk in bytes.chunks(NEW_FILE_CHUNK) {
        if token.is_cancelled() {
            return Ok(false);
        }
        out.write_all(chunk)?;
    }
    Ok(true)
}

/// Crea `to` sin reemplazar nunca un archivo existente. La plantilla se lee ANTES de crear, para
/// no dejar un archivo vacío si falta; si la escritura falla o se cancela, se quita lo recién
/// creado. Cancelar reporta el paso como `Skipped` (la op entera sale como Cancelled).
fn exec_create_file(
    to: &Path,
    content: &NewFileContent,
    token: &CancellationToken,
    created: &mut CreatedDirs,
) -> OpOutcome {
    let bytes = match read_new_file_content(content, token) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return OpOutcome::Skipped,
        Err(e) => return OpOutcome::Failed(e.to_string()),
    };
    if let Some(parent) = to.parent() {
        if let Err(e) = create_dir_all_tracked(parent, created) {
            return OpOutcome::Failed(e.to_string());
        }
    }
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
    {
        Ok(file) => file,
        Err(e) => return OpOutcome::Failed(e.to_string()),
    };
    let outcome = match write_new_file(&mut file, &bytes, token) {
        Ok(true) => return OpOutcome::Done,
        Ok(false) => OpOutcome::Skipped,
        Err(e) => OpOutcome::Failed(e.to_string()),
    };
    drop(file);
    let _ = std::fs::remove_file(to);
    outcome
}

#[cfg(test)]
mod tests {
    use super::super::plan::plan;
    use super::super::{ConflictPolicy, OpKind, OpRequest};
    use super::*;
    use std::fs;
    use std::sync::mpsc;

    /// Cancela el token en cuanto entrega (o recibe) el primer tramo.
    struct CancelaAlUsar(CancellationToken, usize);
    impl Read for CancelaAlUsar {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.cancel();
            self.1 += buf.len();
            Ok(buf.len())
        }
    }
    impl Write for CancelaAlUsar {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.cancel();
            self.1 += buf.len();
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn cancelar_durante_la_lectura_o_escritura_del_archivo_nuevo_lo_detiene() {
        let token = CancellationToken::new();
        let mut fuente = CancelaAlUsar(token.clone(), 0);
        assert!(read_template(&mut fuente, &token).unwrap().is_none());
        assert_eq!(fuente.1, NEW_FILE_CHUNK, "se detiene en el primer tramo");

        let token = CancellationToken::new();
        let mut salida = CancelaAlUsar(token.clone(), 0);
        let bytes = vec![0; NEW_FILE_CHUNK * 3];
        assert!(!write_new_file(&mut salida, &bytes, &token).unwrap());
        assert_eq!(salida.1, NEW_FILE_CHUNK);
    }

    #[test]
    fn crear_archivo_cancelado_no_deja_nada_en_el_destino() {
        let dir = tempfile::tempdir().unwrap();
        let plantilla = dir.path().join("plantilla.docx");
        fs::write(&plantilla, b"PK").unwrap();
        let token = CancellationToken::new();
        token.cancel();
        for content in [
            NewFileContent::Template(plantilla),
            NewFileContent::Bytes(b"contenido".to_vec()),
        ] {
            let to = dir.path().join("sub").join("nuevo.docx");
            let outcome = exec_create_file(&to, &content, &token, &mut CreatedDirs::default());
            assert!(matches!(outcome, OpOutcome::Skipped));
            assert!(!to.exists());
        }
    }

    fn tree_step(from: &str, to: &str, is_dir: bool) -> OpStep {
        OpStep {
            from: Some(PathBuf::from(from)),
            to: PathBuf::from(to),
            bytes: 0,
            is_dir,
            planned_failure: None,
        }
    }

    fn tree_plan(steps: Vec<OpStep>) -> OpPlan {
        OpPlan {
            steps,
            total_bytes: 0,
            total_files: 0,
            allow_directory_rename: true,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        }
    }

    #[test]
    fn arbol_de_un_solo_origen_no_examina_ningun_paso() {
        // El rename rápido de un árbol enorme no puede pagar un recorrido de todos sus pasos.
        let plan = tree_plan(vec![
            tree_step("/a/fotos/viaje/v.jpg", "/a/y/fotos/viaje/v.jpg", false),
            tree_step("/a/fotos/viaje", "/a/y/fotos/viaje", true),
            tree_step("/a/fotos/x.jpg", "/a/y/fotos/x.jpg", false),
            tree_step("/a/fotos", "/a/y/fotos", true),
        ]);
        let (trees, examined) = local_move_trees_counting(&plan);
        assert_eq!(trees, vec![0..4]);
        assert_eq!(examined, 0);
    }

    #[test]
    fn arbol_cuyo_destino_recibe_otro_origen_no_se_mueve_como_unidad() {
        // Un archivo de otro origen entra en la carpeta del árbol: el árbol va por pasos.
        let plan = tree_plan(vec![
            tree_step("/a/fotos/x.jpg", "/a/y/fotos/x.jpg", false),
            tree_step("/a/fotos", "/a/y/fotos", true),
            tree_step("/a/sub/fotos/z.jpg", "/a/y/fotos/z.jpg", false),
            tree_step("/a/sub/fotos", "/a/y/fotos", true),
            tree_step("/a/suelto.txt", "/a/y/suelto.txt", false),
        ]);
        let (trees, examined) = local_move_trees_counting(&plan);
        assert!(trees.is_empty(), "{trees:?}");
        // Sólo los pasos fuera del árbol candidato.
        assert_eq!(examined, 3);
    }

    #[test]
    fn dos_arboles_con_la_misma_raiz_no_se_pierden_en_el_indice() {
        // El mismo origen repetido, separado por otro paso: dos candidatos con igual destino.
        // Ninguno puede moverse como unidad (cada uno recibe los pasos del otro).
        let plan = tree_plan(vec![
            tree_step("/a/fotos/x.jpg", "/a/y/fotos/x.jpg", false),
            tree_step("/a/fotos", "/a/y/fotos", true),
            tree_step("/b/otro.txt", "/a/y/otro.txt", false),
            tree_step("/a/fotos/x.jpg", "/a/y/fotos/x.jpg", false),
            tree_step("/a/fotos", "/a/y/fotos", true),
        ]);
        assert_eq!(local_move_tree_candidates(&plan), vec![3..5, 0..2]);
        assert!(local_move_trees(&plan).is_empty());
    }

    fn run(req: OpRequest) -> (Vec<OpMsg>, OpSummary) {
        let p = plan(&req).unwrap();
        let token = CancellationToken::new();
        let (tx, rx) = mpsc::channel();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let summary = run_plan(&p, &req.kind, req.conflict, &token, &tx, &crx, None);
        drop(tx);
        let msgs: Vec<OpMsg> = rx.into_iter().collect();
        (msgs, summary)
    }

    #[test]
    fn copia_grande_emite_progreso_durante_la_copia() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("big.bin");
        // 2 MiB → 8 bloques de 256K → debe emitir más de un Progress durante la copia.
        fs::write(&src, vec![7u8; 2 * 1024 * 1024]).unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let req = OpRequest {
            kind: OpKind::Copy,
            sources: vec![src],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let p = plan(&req).unwrap();
        let token = CancellationToken::new();
        let (tx, rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        run_plan(
            &p,
            &OpKind::Copy,
            ConflictPolicy::Overwrite,
            &token,
            &tx,
            &crx,
            None,
        );
        drop(tx);
        let progresos = rx
            .iter()
            .filter(|m| matches!(m, OpMsg::Progress(_)))
            .count();
        assert!(
            progresos >= 2,
            "esperaba >=2 Progress durante la copia, hubo {progresos}"
        );
        assert_eq!(
            fs::read(dest.join("big.bin")).unwrap().len(),
            2 * 1024 * 1024
        );
    }

    #[test]
    fn create_dir_anidada_crea_la_jerarquia_en_disco() {
        // El nombre `a\b\c` (ruta relativa anidada) debe materializar dir/a/b/c en disco.
        // Cubre el camino completo plan() + run_plan() (exec_create_dir usa create_dir_all).
        let dir = tempfile::tempdir().unwrap();
        let req = OpRequest {
            kind: OpKind::CreateDir {
                name: "a\\b\\c".into(),
            },
            sources: vec![],
            dest_dir: Some(dir.path().to_path_buf()),
            conflict: ConflictPolicy::Ask,
            guards: Vec::new(),
        };
        let (_msgs, summary) = run(req);
        assert!(
            !summary
                .items
                .iter()
                .any(|i| matches!(i.outcome, OpOutcome::Failed(_))),
            "no debe fallar ningún paso"
        );
        let anidada = dir.path().join("a").join("b").join("c");
        assert!(anidada.is_dir(), "la cadena anidada debe existir en disco");
    }

    #[test]
    fn create_dir_does_not_recreate_a_missing_base() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("missing");
        let req = OpRequest {
            kind: OpKind::CreateDir {
                name: "child".into(),
            },
            sources: vec![],
            dest_dir: Some(missing.clone()),
            conflict: ConflictPolicy::Ask,
            guards: Vec::new(),
        };
        let (_, summary) = run(req);
        assert!(summary
            .items
            .iter()
            .any(|item| matches!(item.outcome, OpOutcome::Failed(_))));
        assert!(!missing.exists());
    }

    #[test]
    fn create_dir_relative_target_uses_current_directory_as_base() {
        assert_eq!(
            super::creation_base(Path::new("child"), "child"),
            Some(Path::new("."))
        );
    }

    #[test]
    fn create_dir_cancellation_during_base_probe_prevents_creation() {
        let root = tempfile::tempdir().unwrap();
        let child = root.path().join("child");
        let token = CancellationToken::new();
        let outcome = super::exec_create_dir_with_probe(
            &child,
            "child",
            &token,
            &mut DestState::Created,
            &mut CreatedDirs::default(),
            |_| {
                token.cancel();
                Ok(())
            },
        );
        assert_eq!(outcome, OpOutcome::Skipped);
        assert!(!child.exists());
    }

    #[test]
    fn create_dir_cancelled_before_base_probe_does_not_probe() {
        let token = CancellationToken::new();
        token.cancel();
        let outcome = super::exec_create_dir_with_probe(
            Path::new("child"),
            "child",
            &token,
            &mut DestState::Created,
            &mut CreatedDirs::default(),
            |_| panic!("no debe consultar el filesystem con la operación cancelada"),
        );
        assert_eq!(outcome, OpOutcome::Skipped);
    }

    #[test]
    fn create_dir_rejects_a_file_as_base_without_changing_it() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("file");
        fs::write(&file, b"unchanged").unwrap();
        let req = OpRequest {
            kind: OpKind::CreateDir {
                name: "child".into(),
            },
            sources: vec![],
            dest_dir: Some(file.clone()),
            conflict: ConflictPolicy::Ask,
            guards: Vec::new(),
        };
        let (_, summary) = run(req);
        assert!(summary
            .items
            .iter()
            .any(|item| matches!(item.outcome, OpOutcome::Failed(_))));
        assert_eq!(fs::read(file).unwrap(), b"unchanged");
    }

    #[test]
    fn create_dir_anidada_no_escapa_del_destino() {
        // SEGURIDAD de extremo a extremo: `..` se rechaza en el plan, así que NUNCA se crea
        // nada fuera de la carpeta destino.
        let parent = tempfile::tempdir().unwrap();
        let dest = parent.path().join("dest");
        std::fs::create_dir(&dest).unwrap();
        let req = OpRequest {
            kind: OpKind::CreateDir {
                name: "..\\fuera".into(),
            },
            sources: vec![],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Ask,
            guards: Vec::new(),
        };
        // El plan rechaza el nombre: no hay ejecución posible.
        assert!(matches!(
            super::super::plan::plan(&req),
            Err(super::super::plan::PlanError::InvalidName(_))
        ));
        assert!(
            !parent.path().join("fuera").exists(),
            "no debe crearse nada fuera del destino"
        );
    }

    #[test]
    fn copy_archivo_crea_destino() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"contenido").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let req = OpRequest {
            kind: OpKind::Copy,
            sources: vec![src],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let (_msgs, summary) = run(req);
        assert!(dest.join("a.txt").exists());
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"contenido");
        assert_eq!(summary.count_done(), 1);
    }

    #[test]
    fn copy_conflicto_skip_no_sobrescribe() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"nuevo").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("a.txt"), b"viejo").unwrap();
        let req = OpRequest {
            kind: OpKind::Copy,
            sources: vec![src],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        };
        let (_m, summary) = run(req);
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"viejo");
        assert_eq!(summary.count_skipped(), 1);
    }

    #[test]
    fn copy_conflicto_overwrite_reemplaza() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"nuevo").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("a.txt"), b"viejo").unwrap();
        let req = OpRequest {
            kind: OpKind::Copy,
            sources: vec![src],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let (_m, _s) = run(req);
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"nuevo");
    }

    #[test]
    fn replace_borra_el_destino_y_deja_solo_el_origen_con_origen_intacto() {
        // Conflicto de carpeta resuelto con "Reemplazar": el destino existe y tiene un archivo
        // EXTRA que no está en el origen. Tras aplicar Replace (pre_delete) + copiar, el destino
        // debe quedar con SOLO el contenido del origen (el extra desapareció) y el ORIGEN intacto.
        use crate::ops::{apply_folder_decision, folder_conflicts, FolderDecision};
        let dir = tempfile::tempdir().unwrap();
        // Origen: carpeta/ con a.txt ("nuevo").
        let src = dir.path().join("carpeta");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("a.txt"), b"nuevo").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&src, fs::Permissions::from_mode(0o750)).unwrap();
        }
        // Destino: dst/carpeta/ con extra.txt ("viejo") — archivo que solo existe en el destino.
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let dest_root = dest.join("carpeta");
        fs::create_dir(&dest_root).unwrap();
        fs::write(dest_root.join("extra.txt"), b"viejo").unwrap();

        let req = super::super::transfer(false, vec![src.clone()], dest.clone());
        // Detectar el conflicto y aplicar Replace al plan.
        let conflicts = folder_conflicts(&req);
        assert_eq!(conflicts.len(), 1);
        let mut p = plan(&req).unwrap();
        apply_folder_decision(&mut p, &conflicts[0].dest_root, FolderDecision::Replace);
        assert_eq!(p.pre_delete, vec![dest_root.clone()]);

        // Ejecutar el plan (con el pre_delete dentro del motor).
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let summary = run_plan(&p, &req.kind, req.conflict, &token, &tx, &crx, None);
        drop(tx);

        // El destino quedó con SOLO a.txt (el extra.txt se borró con el Replace).
        assert!(dest_root.join("a.txt").exists(), "se copió el origen");
        assert_eq!(fs::read(dest_root.join("a.txt")).unwrap(), b"nuevo");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&dest_root).unwrap().permissions().mode() & 0o777,
                0o750,
                "el root conserva los permisos POSIX del origen"
            );
        }
        assert!(
            !dest_root.join("extra.txt").exists(),
            "el archivo extra del destino desapareció (Replace borró la carpeta)"
        );
        // El ORIGEN sigue intacto: NUNCA se borra el origen.
        assert!(src.join("a.txt").exists(), "el origen no se tocó");
        assert_eq!(fs::read(src.join("a.txt")).unwrap(), b"nuevo");
        assert!(summary.count_failed() == 0, "sin fallos");
        assert!(
            !tree_recovery_dir(&dest).exists(),
            "un Replace exitoso retira su registro de recuperación"
        );
    }

    #[test]
    fn replace_falla_al_preparar_y_conserva_destino_y_origen() {
        use crate::ops::{apply_folder_decision, folder_conflicts, FolderDecision};
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("folder");
        fs::create_dir(&src).unwrap();
        let source_file = src.join("new.txt");
        fs::write(&source_file, b"new").unwrap();
        let dest_parent = dir.path().join("dest");
        fs::create_dir(&dest_parent).unwrap();
        let dest_root = dest_parent.join("folder");
        fs::create_dir(&dest_root).unwrap();
        fs::write(dest_root.join("old.txt"), b"old tree").unwrap();

        let req = super::super::transfer(false, vec![src.clone()], dest_parent);
        let conflict = folder_conflicts(&req).pop().unwrap();
        let mut plan = plan(&req).unwrap();
        apply_folder_decision(&mut plan, &conflict.dest_root, FolderDecision::Replace);
        fs::remove_file(&source_file).unwrap(); // induce a failure after staging starts

        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, conflict_rx) = mpsc::channel::<ConflictDecision>();
        let summary = run_plan(
            &plan,
            &req.kind,
            req.conflict,
            &token,
            &tx,
            &conflict_rx,
            None,
        );

        assert!(summary.count_failed() > 0);
        assert_eq!(fs::read(dest_root.join("old.txt")).unwrap(), b"old tree");
        assert!(!dest_root.join("new.txt").exists());
        assert!(src.is_dir());
        assert!(!dir
            .path()
            .join("dest")
            .read_dir()
            .unwrap()
            .flatten()
            .any(|entry| entry
                .file_name()
                .to_string_lossy()
                .starts_with(".naygo-replace-")));
    }

    #[test]
    fn move_replace_publica_el_arbol_y_retira_solo_los_origenes_sin_cambios() {
        use crate::ops::{apply_folder_decision, folder_conflicts, FolderDecision};
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("folder");
        fs::create_dir_all(src.join("nested")).unwrap();
        fs::write(src.join("nested/new.txt"), b"new payload").unwrap();
        let dest_parent = dir.path().join("dest");
        fs::create_dir(&dest_parent).unwrap();
        let dest_root = dest_parent.join("folder");
        fs::create_dir(&dest_root).unwrap();
        fs::write(dest_root.join("old.txt"), b"old tree").unwrap();

        let req = super::super::transfer(true, vec![src.clone()], dest_parent.clone());
        let conflict = folder_conflicts(&req).pop().unwrap();
        let mut plan = plan(&req).unwrap();
        apply_folder_decision(&mut plan, &conflict.dest_root, FolderDecision::Replace);
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, conflict_rx) = mpsc::channel::<ConflictDecision>();
        let summary = run_plan(
            &plan,
            &req.kind,
            req.conflict,
            &token,
            &tx,
            &conflict_rx,
            None,
        );

        assert_eq!(summary.count_failed(), 0, "{summary:?}");
        assert_eq!(
            fs::read(dest_root.join("nested/new.txt")).unwrap(),
            b"new payload"
        );
        assert!(!dest_root.join("old.txt").exists());
        assert!(!src.exists(), "el origen se retira después de publicar");
        assert_eq!(
            summary
                .items
                .iter()
                .filter(|item| matches!(item.outcome, OpOutcome::Done))
                .count(),
            plan.steps.len()
        );
    }

    /// Escenario Move + Replace: `folder/` (con `top.txt` y `nested/new.txt`) reemplaza a
    /// `dest/folder/` (con `old.txt`); además se mueve el archivo suelto `loose.txt`.
    struct MoveReplaceScenario {
        dir: tempfile::TempDir,
        src: PathBuf,
        loose: PathBuf,
        dest: PathBuf,
        dest_root: PathBuf,
        req: OpRequest,
    }

    fn move_replace_scenario() -> MoveReplaceScenario {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("folder");
        fs::create_dir_all(src.join("nested")).unwrap();
        fs::write(src.join("top.txt"), b"top payload").unwrap();
        fs::write(src.join("nested/new.txt"), b"new payload").unwrap();
        let loose = dir.path().join("loose.txt");
        fs::write(&loose, b"loose payload").unwrap();
        let dest = dir.path().join("dest");
        let dest_root = dest.join("folder");
        fs::create_dir_all(&dest_root).unwrap();
        fs::write(dest_root.join("old.txt"), b"old tree").unwrap();
        let mut req = super::super::transfer(true, vec![src.clone(), loose.clone()], dest.clone());
        // Política fija: ningún test de este escenario debe quedar esperando un modal.
        req.conflict = ConflictPolicy::Skip;
        MoveReplaceScenario {
            dir,
            src,
            loose,
            dest,
            dest_root,
            req,
        }
    }

    fn plan_with_replace(req: &OpRequest) -> OpPlan {
        use crate::ops::{apply_folder_decision, folder_conflicts, FolderDecision};
        let conflicts = folder_conflicts(req);
        assert_eq!(conflicts.len(), 1, "solo la carpeta choca");
        let mut plan = plan(req).unwrap();
        apply_folder_decision(&mut plan, &conflicts[0].dest_root, FolderDecision::Replace);
        plan
    }

    /// Un Move sólo puede informar `Done` si su origen ya no está, y el deshacer resultante no
    /// puede apuntar a un origen ocupado (lo que `validate` rechaza como "destino ocupado").
    fn assert_move_summary_matches_disk(req: &OpRequest, summary: &OpSummary) {
        for item in &summary.items {
            if let (OpOutcome::Done, Some(src)) = (&item.outcome, &item.src) {
                assert!(
                    fs::symlink_metadata(src).is_err(),
                    "ítem informado como movido con su origen aún en disco: {} ({summary:?})",
                    src.display()
                );
            }
        }
        let actions = super::super::undo::build_undo(req, summary).unwrap_or_default();
        for action in &actions {
            if let super::super::undo::UndoAction::MoveBack { now, back_to, .. } = action {
                assert!(
                    now.exists(),
                    "el deshacer apunta a algo que no está: {now:?}"
                );
                assert!(
                    !back_to.exists(),
                    "el deshacer devolvería a un origen ocupado: {}",
                    back_to.display()
                );
            }
        }
        // `validate` completo: el deshacer por pasos de un Move de CARPETA también es válido (la
        // carpeta origen la recrea el propio deshacer al devolver su contenido).
        if let Err(reason) = super::super::undo::validate(&actions) {
            panic!("el deshacer quedó inconsistente con el disco: {reason}");
        }
    }

    #[test]
    fn move_replace_sin_journal_escrito_conserva_los_origenes() {
        // Fail-closed del journal en ambos caminos: (a) otro ítem falló y `retire_published_tree`
        // no puede escribir; (b) todo se publicó y `try_flush` no puede escribir. En los dos, el
        // árbol queda publicado pero los orígenes NO se retiran y se informan conservados.
        use crate::ops::journal::{JournalWriter, OpJournal};
        for other_item_fails in [true, false] {
            let MoveReplaceScenario {
                dir,
                src,
                loose,
                dest_root,
                mut req,
                ..
            } = move_replace_scenario();
            if !other_item_fails {
                req.sources = vec![src.clone()];
            }
            let plan = plan_with_replace(&req);
            let cfg = dir.path().join("cfg");
            let mut writer = JournalWriter::new(
                &cfg,
                OpJournal::new("nojr".into(), req.kind.clone(), req.conflict, plan.clone()),
            );
            // La carpeta del journal pasa a ser un archivo: toda escritura posterior falla.
            fs::remove_dir_all(cfg.join("ops-journal")).unwrap();
            fs::write(cfg.join("ops-journal"), b"bloqueo").unwrap();
            if other_item_fails {
                fs::remove_file(&loose).unwrap();
            }

            let token = CancellationToken::new();
            let (tx, _rx) = mpsc::channel::<OpMsg>();
            let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
            let summary = run_plan(
                &plan,
                &req.kind,
                req.conflict,
                &token,
                &tx,
                &crx,
                Some(&mut writer),
            );

            assert_eq!(
                fs::read(dest_root.join("nested/new.txt")).unwrap(),
                b"new payload",
                "el árbol queda publicado (other_item_fails={other_item_fails})"
            );
            assert_eq!(
                fs::read(src.join("nested/new.txt")).unwrap(),
                b"new payload",
                "sin journal escrito no se retira el origen (other_item_fails={other_item_fails})"
            );
            assert_eq!(fs::read(src.join("top.txt")).unwrap(), b"top payload");
            let tree_items: Vec<&OpItem> = summary
                .items
                .iter()
                .filter(|item| item.dest.starts_with(&dest_root))
                .collect();
            assert_eq!(tree_items.len(), plan_steps_under(&plan, &dest_root));
            for item in tree_items {
                let OpOutcome::Failed(detail) = &item.outcome else {
                    panic!("ítem del árbol sin informar conservado: {item:?}");
                };
                assert!(
                    matches!(
                        super::super::parse_failure(detail),
                        Some(super::super::OpFailure::SourceKeptJournal { .. })
                    ),
                    "fallo con código traducible: {detail}"
                );
            }
            assert_move_summary_matches_disk(&req, &summary);
        }
    }

    fn plan_steps_under(plan: &OpPlan, root: &Path) -> usize {
        plan.steps
            .iter()
            .filter(|step| step.to.starts_with(root))
            .count()
    }

    #[test]
    fn move_replace_copia_el_staging_en_modo_durable() {
        // El staging de un Move con Replace corre como Copy, pero sus orígenes se borran al
        // finalizar el árbol: cada copia debe pedirse durable. Un Copy con Replace no la pide.
        struct RecordDurable(std::sync::Mutex<Vec<bool>>);
        impl NoReplaceRename for RecordDurable {
            fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
                NativeNoReplaceRename.rename_noreplace(from, to)
            }
            fn copy_and_publish(
                &self,
                from: &Path,
                to: &Path,
                overwrite: bool,
                durable: bool,
                token: &CancellationToken,
                on_bytes: &mut dyn FnMut(u64),
            ) -> std::io::Result<bool> {
                self.0.lock().unwrap().push(durable);
                NativeNoReplaceRename
                    .copy_and_publish(from, to, overwrite, durable, token, on_bytes)
            }
        }

        for kind_move in [true, false] {
            let MoveReplaceScenario {
                dir: _dir,
                src,
                dest_root,
                mut req,
                ..
            } = move_replace_scenario();
            req.sources = vec![src.clone()];
            if !kind_move {
                req.kind = OpKind::Copy;
            }
            let plan = plan_with_replace(&req);
            let token = CancellationToken::new();
            let (tx, _rx) = mpsc::channel::<OpMsg>();
            let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
            let copier = RecordDurable(std::sync::Mutex::new(Vec::new()));
            let summary = run_plan_with_no_replace_rename(
                &plan,
                &req.kind,
                req.conflict,
                &token,
                &tx,
                &crx,
                None,
                &copier,
            );

            assert_eq!(summary.count_failed(), 0, "{summary:?}");
            assert_eq!(
                fs::read(dest_root.join("nested/new.txt")).unwrap(),
                b"new payload"
            );
            let flags = copier.0.lock().unwrap().clone();
            assert_eq!(flags.len(), 2, "una copia por archivo del árbol: {flags:?}");
            assert!(
                flags.iter().all(|durable| *durable == kind_move),
                "Move con Replace pide copias durables y Copy no (kind_move={kind_move}): {flags:?}"
            );
            assert_eq!(src.exists(), !kind_move);
        }
    }

    #[test]
    fn move_replace_con_otro_item_fallido_finaliza_el_arbol_publicado() {
        // El árbol se publica bien pero el archivo suelto falla (su origen desaparece tras
        // planificar). El árbol publicado debe finalizarse igual: origen retirado, ítems Done
        // coherentes con el disco y el journal sin ese árbol (retomar no lo re-reemplaza).
        use crate::ops::journal::{journal_path, resume_plan, JournalWriter, OpJournal};
        let MoveReplaceScenario {
            dir,
            src,
            loose,
            dest,
            dest_root,
            req,
        } = move_replace_scenario();
        let plan = plan_with_replace(&req);
        let cfg = dir.path().join("cfg");
        let mut writer = JournalWriter::new(
            &cfg,
            OpJournal::new("mvrep".into(), req.kind.clone(), req.conflict, plan.clone()),
        );
        fs::remove_file(&loose).unwrap();

        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let summary = run_plan(
            &plan,
            &req.kind,
            req.conflict,
            &token,
            &tx,
            &crx,
            Some(&mut writer),
        );
        writer.flush();

        assert_eq!(
            summary.count_failed(),
            1,
            "solo falla el suelto: {summary:?}"
        );
        assert_eq!(
            fs::read(dest_root.join("nested/new.txt")).unwrap(),
            b"new payload"
        );
        assert_eq!(fs::read(dest_root.join("top.txt")).unwrap(), b"top payload");
        assert!(!dest_root.join("old.txt").exists());
        assert!(
            !src.exists(),
            "el árbol publicado se finaliza aunque otro ítem de la op falle"
        );
        assert!(!dest.join("loose.txt").exists());
        assert_move_summary_matches_disk(&req, &summary);

        let back: OpJournal =
            serde_json::from_str(&fs::read_to_string(journal_path(&cfg, "mvrep")).unwrap())
                .unwrap();
        assert!(
            back.plan.pre_delete.is_empty(),
            "el árbol publicado sale del journal antes de retirar su origen"
        );
        assert!(!back
            .plan
            .steps
            .iter()
            .any(|step| step.to.starts_with(&dest_root)));
        assert!(
            back.plan
                .steps
                .iter()
                .any(|step| step.from.as_deref() == Some(loose.as_path())),
            "el paso fallido sigue pendiente para retomar"
        );
        let resume = resume_plan(&back);
        assert!(resume.plan.pre_delete.is_empty());
        assert!(!resume
            .plan
            .steps
            .iter()
            .any(|step| step.to.starts_with(&dest_root)));
    }

    #[test]
    fn move_replace_con_otro_item_omitido_finaliza_el_arbol_publicado() {
        // Variante con el suelto omitido por conflicto (Skip): el árbol publicado se finaliza y
        // el suelto queda intacto en ambos lados.
        let MoveReplaceScenario {
            dir: _dir,
            src,
            loose,
            dest,
            dest_root,
            req,
        } = move_replace_scenario();
        fs::write(dest.join("loose.txt"), b"existing loose").unwrap();
        let plan = plan_with_replace(&req);

        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let summary = run_plan(&plan, &req.kind, req.conflict, &token, &tx, &crx, None);

        assert_eq!(summary.count_failed(), 0, "{summary:?}");
        assert_eq!(summary.count_skipped(), 1, "{summary:?}");
        assert!(!src.exists(), "el árbol publicado se finaliza");
        assert_eq!(
            fs::read(dest_root.join("nested/new.txt")).unwrap(),
            b"new payload"
        );
        assert_eq!(fs::read(&loose).unwrap(), b"loose payload");
        assert_eq!(fs::read(dest.join("loose.txt")).unwrap(), b"existing loose");
        assert_move_summary_matches_disk(&req, &summary);
    }

    #[test]
    fn move_replace_cancelado_tras_publicar_conserva_el_origen_sin_informarlo_movido() {
        // La cancelación llega justo después de publicar el árbol: el destino ya tiene el árbol
        // nuevo, pero el origen no se retira (cancelar nunca borra más). Sus ítems no pueden
        // quedar como Done, o el deshacer apuntaría a orígenes ocupados.
        struct CancelAfterPublish {
            token: CancellationToken,
            destination: PathBuf,
        }
        impl NoReplaceRename for CancelAfterPublish {
            fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
                NativeNoReplaceRename.rename_noreplace(from, to)?;
                let publishing_stage = from
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(TREE_STAGE_PREFIX));
                if to == self.destination && publishing_stage {
                    self.token.cancel();
                }
                Ok(())
            }
        }

        let MoveReplaceScenario {
            dir: _dir,
            src,
            dest_root,
            mut req,
            ..
        } = move_replace_scenario();
        req.sources = vec![src.clone()];
        let plan = plan_with_replace(&req);
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let summary = run_plan_with_no_replace_rename(
            &plan,
            &req.kind,
            req.conflict,
            &token,
            &tx,
            &crx,
            None,
            &CancelAfterPublish {
                token: token.clone(),
                destination: dest_root.clone(),
            },
        );

        assert!(token.is_cancelled());
        assert_eq!(
            fs::read(dest_root.join("nested/new.txt")).unwrap(),
            b"new payload",
            "el árbol quedó publicado"
        );
        assert_eq!(
            fs::read(src.join("nested/new.txt")).unwrap(),
            b"new payload"
        );
        assert_eq!(fs::read(src.join("top.txt")).unwrap(), b"top payload");
        assert_eq!(summary.count_done(), 0, "{summary:?}");
        assert!(
            summary.count_failed() > 0,
            "se informa el origen conservado"
        );
        assert_move_summary_matches_disk(&req, &summary);
    }

    #[test]
    fn replace_si_falla_publicar_restaurar_destino_anterior() {
        use crate::ops::{
            apply_folder_decision, folder_conflicts, FolderDecision, NativeNoReplaceRename,
            NoReplaceRename,
        };
        struct FailStagingPublish(std::path::PathBuf);
        impl NoReplaceRename for FailStagingPublish {
            fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
                if to == self.0
                    && from
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy().starts_with(".naygo-replace-"))
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "fallo de publicación simulado",
                    ));
                }
                NativeNoReplaceRename.rename_noreplace(from, to)
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("folder");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("new.txt"), b"new").unwrap();
        let dest_parent = dir.path().join("dest");
        fs::create_dir(&dest_parent).unwrap();
        let dest_root = dest_parent.join("folder");
        fs::create_dir(&dest_root).unwrap();
        fs::write(dest_root.join("old.txt"), b"old").unwrap();
        let req = super::super::transfer(false, vec![src.clone()], dest_parent.clone());
        let conflict = folder_conflicts(&req).pop().unwrap();
        let mut plan = plan(&req).unwrap();
        apply_folder_decision(&mut plan, &conflict.dest_root, FolderDecision::Replace);
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, conflict_rx) = mpsc::channel::<ConflictDecision>();
        let summary = super::run_plan_with_no_replace_rename(
            &plan,
            &req.kind,
            req.conflict,
            &token,
            &tx,
            &conflict_rx,
            None,
            &FailStagingPublish(dest_root.clone()),
        );

        assert!(summary.count_failed() > 0);
        assert_eq!(fs::read(dest_root.join("old.txt")).unwrap(), b"old");
        assert!(!dest_root.join("new.txt").exists());
        assert_eq!(fs::read(src.join("new.txt")).unwrap(), b"new");
        assert!(!dest_parent.read_dir().unwrap().flatten().any(|entry| entry
            .file_name()
            .to_string_lossy()
            .starts_with(".naygo-backup-")));
    }

    #[test]
    fn replace_concurrente_en_publicacion_no_pisa_y_conserva_respaldo() {
        use crate::ops::{
            apply_folder_decision, folder_conflicts, FolderDecision, NativeNoReplaceRename,
            NoReplaceRename,
        };
        struct CreateDestinationAtPublish(std::path::PathBuf);
        impl NoReplaceRename for CreateDestinationAtPublish {
            fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
                if to == self.0
                    && from
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy().starts_with(".naygo-replace-"))
                {
                    fs::create_dir(&self.0)?;
                    fs::write(self.0.join("racing.txt"), b"concurrent")?;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        "destino creado durante la publicación",
                    ));
                }
                NativeNoReplaceRename.rename_noreplace(from, to)
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("folder");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("new.txt"), b"new").unwrap();
        let dest_parent = dir.path().join("dest");
        fs::create_dir(&dest_parent).unwrap();
        let dest_root = dest_parent.join("folder");
        fs::create_dir(&dest_root).unwrap();
        fs::write(dest_root.join("old.txt"), b"old").unwrap();
        let req = super::super::transfer(false, vec![src.clone()], dest_parent.clone());
        let conflict = folder_conflicts(&req).pop().unwrap();
        let mut plan = plan(&req).unwrap();
        apply_folder_decision(&mut plan, &conflict.dest_root, FolderDecision::Replace);
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, conflict_rx) = mpsc::channel::<ConflictDecision>();
        let summary = super::run_plan_with_no_replace_rename(
            &plan,
            &req.kind,
            req.conflict,
            &token,
            &tx,
            &conflict_rx,
            None,
            &CreateDestinationAtPublish(dest_root.clone()),
        );

        assert!(summary.count_failed() > 0);
        assert_eq!(
            fs::read(dest_root.join("racing.txt")).unwrap(),
            b"concurrent"
        );
        let backup = dest_parent
            .read_dir()
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".naygo-backup-")
            })
            .expect("el árbol anterior queda en el respaldo si la ruta vuelve a ocuparse");
        assert_eq!(fs::read(backup.path().join("old.txt")).unwrap(), b"old");
        assert_eq!(fs::read(src.join("new.txt")).unwrap(), b"new");
    }

    fn write_interrupted_replace_record(
        parent: &Path,
        id: &str,
        destination_name: &str,
        staging_name: &str,
        backup_name: &str,
    ) -> PathBuf {
        let recovery_dir = tree_recovery_dir(parent);
        fs::create_dir_all(&recovery_dir).unwrap();
        fs::write(
            recovery_dir.join(TREE_RECOVERY_OWNER),
            TREE_RECOVERY_OWNER_CONTENT,
        )
        .unwrap();
        let record = TreeReplacementRecord {
            version: 1,
            id: id.to_owned(),
            destination_name: PathBuf::from(destination_name),
            staging_name: PathBuf::from(staging_name),
            backup_name: PathBuf::from(backup_name),
        };
        let path = tree_record_path(parent, id);
        fs::write(
            path.with_extension("tmp"),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        fs::rename(path.with_extension("tmp"), &path).unwrap();
        path
    }

    fn add_interrupted_replace_marker(staging: &Path, id: &str) {
        fs::write(tree_marker_path(staging, id), id.as_bytes()).unwrap();
    }

    #[test]
    fn recupera_replace_interrumpido_entre_renames_y_restablece_el_destino_anterior() {
        let parent = tempfile::tempdir().unwrap();
        let destination = parent.path().join("dest");
        let staging = parent.path().join(".naygo-replace-staged");
        let backup = parent.path().join(".naygo-backup-dest-11-2");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("old.txt"), b"old tree").unwrap();
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("new.txt"), b"new tree").unwrap();
        add_interrupted_replace_marker(&staging, "a1-b2-c3");
        fs::rename(&destination, &backup).unwrap();
        let journal = write_interrupted_replace_record(
            parent.path(),
            "a1-b2-c3",
            "dest",
            ".naygo-replace-staged",
            ".naygo-backup-dest-11-2",
        );

        recover_tree_replacements_in_parent(
            parent.path(),
            &CancellationToken::new(),
            &NativeNoReplaceRename,
        )
        .unwrap();

        assert_eq!(fs::read(destination.join("old.txt")).unwrap(), b"old tree");
        assert!(!destination.join("new.txt").exists());
        assert!(!staging.exists());
        assert!(!backup.exists());
        assert!(!journal.exists());
        assert!(!tree_recovery_dir(parent.path()).exists());
    }

    #[test]
    fn recupera_replace_interrumpido_durante_staging_y_conserva_el_destino_anterior() {
        let parent = tempfile::tempdir().unwrap();
        let destination = parent.path().join("dest");
        let staging = parent.path().join(".naygo-replace-staged");
        let backup = parent.path().join(".naygo-backup-dest-11-2");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("old.txt"), b"old tree").unwrap();
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("partial.txt"), b"partial copy").unwrap();
        add_interrupted_replace_marker(&staging, "a1-b2-c3");
        let journal = write_interrupted_replace_record(
            parent.path(),
            "a1-b2-c3",
            "dest",
            ".naygo-replace-staged",
            ".naygo-backup-dest-11-2",
        );

        recover_tree_replacements_in_parent(
            parent.path(),
            &CancellationToken::new(),
            &NativeNoReplaceRename,
        )
        .unwrap();

        assert_eq!(fs::read(destination.join("old.txt")).unwrap(), b"old tree");
        assert!(!destination.join("partial.txt").exists());
        assert!(!staging.exists());
        assert!(!backup.exists());
        assert!(!journal.exists());
    }

    #[test]
    fn recupera_replace_publicado_y_limpia_el_respaldo_sin_borrar_el_arbol_nuevo() {
        let parent = tempfile::tempdir().unwrap();
        let destination = parent.path().join("dest");
        let staging = parent.path().join(".naygo-replace-staged");
        let backup = parent.path().join(".naygo-backup-dest-11-2");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("old.txt"), b"old tree").unwrap();
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("new.txt"), b"new tree").unwrap();
        add_interrupted_replace_marker(&staging, "a1-b2-c3");
        fs::rename(&destination, &backup).unwrap();
        fs::rename(&staging, &destination).unwrap();
        let journal = write_interrupted_replace_record(
            parent.path(),
            "a1-b2-c3",
            "dest",
            ".naygo-replace-staged",
            ".naygo-backup-dest-11-2",
        );

        recover_tree_replacements_in_parent(
            parent.path(),
            &CancellationToken::new(),
            &NativeNoReplaceRename,
        )
        .unwrap();

        assert_eq!(fs::read(destination.join("new.txt")).unwrap(), b"new tree");
        assert!(!destination.join("old.txt").exists());
        assert!(!backup.exists());
        assert!(!journal.exists());
    }

    #[test]
    fn replace_reinicia_despues_de_terminar_el_proceso_entre_los_renames() {
        const CHILD_ROOT: &str = "NAYGO_REPLACE_RECOVERY_CHILD_ROOT";
        const CHILD_PHASE: &str = "NAYGO_REPLACE_RECOVERY_CHILD_PHASE";
        const TEST_NAME: &str =
            "ops::engine::tests::replace_reinicia_despues_de_terminar_el_proceso_entre_los_renames";

        if let Ok(root) = std::env::var(CHILD_ROOT) {
            struct ExitAtRename {
                target: PathBuf,
                phase: String,
            }
            impl NoReplaceRename for ExitAtRename {
                fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
                    NativeNoReplaceRename.rename_noreplace(from, to)?;
                    let stopped_between = self.phase == "between"
                        && from == self.target
                        && to.file_name().is_some_and(|name| {
                            name.to_string_lossy().starts_with(TREE_BACKUP_PREFIX)
                        });
                    let stopped_published = self.phase == "published"
                        && from.file_name().is_some_and(|name| {
                            name.to_string_lossy().starts_with(TREE_STAGE_PREFIX)
                        })
                        && to == self.target;
                    if stopped_between {
                        std::process::exit(86);
                    }
                    if stopped_published {
                        std::process::exit(87);
                    }
                    Ok(())
                }
            }

            let parent = PathBuf::from(root);
            let source = parent.join("source/folder");
            let destination_parent = parent.join("dest");
            let destination = destination_parent.join("folder");
            let request = super::super::transfer(false, vec![source], destination_parent);
            let conflict = crate::ops::folder_conflicts(&request).pop().unwrap();
            let mut plan = plan(&request).unwrap();
            crate::ops::apply_folder_decision(
                &mut plan,
                &conflict.dest_root,
                crate::ops::FolderDecision::Replace,
            );
            let (tx, _rx) = mpsc::channel::<OpMsg>();
            let (_ctx, conflict_rx) = mpsc::channel::<ConflictDecision>();
            let summary = run_plan_with_no_replace_rename(
                &plan,
                &request.kind,
                request.conflict,
                &CancellationToken::new(),
                &tx,
                &conflict_rx,
                None,
                &ExitAtRename {
                    target: destination,
                    phase: std::env::var(CHILD_PHASE).unwrap(),
                },
            );
            assert_eq!(
                summary.count_failed(),
                0,
                "child must exit at injected boundary"
            );
            return;
        }

        for (phase, exit_code) in [("between", 86), ("published", 87)] {
            let root = tempfile::tempdir().unwrap();
            let source = root.path().join("source/folder");
            let destination = root.path().join("dest/folder");
            fs::create_dir_all(&source).unwrap();
            fs::create_dir_all(&destination).unwrap();
            fs::write(source.join("new.txt"), b"new tree").unwrap();
            fs::write(destination.join("old.txt"), b"old tree").unwrap();

            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg(TEST_NAME)
                .arg("--nocapture")
                .env(CHILD_ROOT, root.path())
                .env(CHILD_PHASE, phase)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(exit_code), "phase={phase}, {status:?}");

            let active = recover_tree_replacements_in_parent(
                root.path().join("dest").as_path(),
                &CancellationToken::new(),
                &NativeNoReplaceRename,
            )
            .unwrap();
            assert!(active.is_empty());
            if phase == "between" {
                assert_eq!(fs::read(destination.join("old.txt")).unwrap(), b"old tree");
                assert!(!destination.join("new.txt").exists());
            } else {
                assert_eq!(fs::read(destination.join("new.txt")).unwrap(), b"new tree");
                assert!(!destination.join("old.txt").exists());
            }
            assert!(!tree_recovery_dir(root.path().join("dest").as_path()).exists());
            assert_eq!(fs::read(source.join("new.txt")).unwrap(), b"new tree");
        }
    }

    #[test]
    fn recuperacion_no_pisa_una_ruta_concurrente_y_conserva_respaldo_y_staging() {
        let parent = tempfile::tempdir().unwrap();
        let destination = parent.path().join("dest");
        let staging = parent.path().join(".naygo-replace-staged");
        let backup = parent.path().join(".naygo-backup-dest-11-2");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("old.txt"), b"old tree").unwrap();
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("new.txt"), b"new tree").unwrap();
        add_interrupted_replace_marker(&staging, "a1-b2-c3");
        fs::rename(&destination, &backup).unwrap();
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("external.txt"), b"external").unwrap();
        let journal = write_interrupted_replace_record(
            parent.path(),
            "a1-b2-c3",
            "dest",
            ".naygo-replace-staged",
            ".naygo-backup-dest-11-2",
        );

        let error = recover_tree_replacements_in_parent(
            parent.path(),
            &CancellationToken::new(),
            &NativeNoReplaceRename,
        )
        .unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read(destination.join("external.txt")).unwrap(),
            b"external"
        );
        assert_eq!(fs::read(backup.join("old.txt")).unwrap(), b"old tree");
        assert_eq!(fs::read(staging.join("new.txt")).unwrap(), b"new tree");
        assert!(journal.exists());
    }

    #[test]
    fn registro_de_recuperacion_con_ruta_ascendente_se_rechaza_sin_tocar_archivos() {
        let parent = tempfile::tempdir().unwrap();
        let outside = parent.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep.txt"), b"keep").unwrap();
        let destination = parent.path().join("dest");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("old.txt"), b"old tree").unwrap();
        write_interrupted_replace_record(
            parent.path(),
            "a1-b2-c3",
            "dest",
            "..\\outside",
            ".naygo-backup-dest-11-2",
        );

        let error = recover_tree_replacements_in_parent(
            parent.path(),
            &CancellationToken::new(),
            &NativeNoReplaceRename,
        )
        .unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"keep");
        assert_eq!(fs::read(destination.join("old.txt")).unwrap(), b"old tree");
    }

    #[test]
    fn carpeta_reservada_de_recuperacion_de_usuario_no_se_reutiliza_ni_se_borra() {
        use crate::ops::{apply_folder_decision, folder_conflicts, FolderDecision};
        let parent = tempfile::tempdir().unwrap();
        let source = parent.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("new.txt"), b"new").unwrap();
        let destination_parent = parent.path().join("dest");
        fs::create_dir(&destination_parent).unwrap();
        let destination = destination_parent.join("source");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("old.txt"), b"old").unwrap();
        let user_recovery_dir = tree_recovery_dir(&destination_parent);
        fs::create_dir(&user_recovery_dir).unwrap();
        fs::write(user_recovery_dir.join("user-data.txt"), b"keep").unwrap();
        let request =
            super::super::transfer(false, vec![source.clone()], destination_parent.clone());
        let conflict = folder_conflicts(&request).pop().unwrap();
        let mut plan = plan(&request).unwrap();
        apply_folder_decision(&mut plan, &conflict.dest_root, FolderDecision::Replace);
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, conflict_rx) = mpsc::channel::<ConflictDecision>();

        let summary = run_plan_with_no_replace_rename(
            &plan,
            &request.kind,
            request.conflict,
            &CancellationToken::new(),
            &tx,
            &conflict_rx,
            None,
            &NativeNoReplaceRename,
        );

        assert!(summary.count_failed() > 0);
        assert_eq!(fs::read(destination.join("old.txt")).unwrap(), b"old");
        assert_eq!(fs::read(source.join("new.txt")).unwrap(), b"new");
        assert_eq!(
            fs::read(user_recovery_dir.join("user-data.txt")).unwrap(),
            b"keep"
        );
        assert!(!owns_tree_recovery_dir(&user_recovery_dir));
    }

    #[test]
    fn listado_no_interfiere_con_un_replace_activo_en_el_mismo_proceso() {
        let parent = tempfile::tempdir().unwrap();
        let destination = parent.path().join("dest");
        let staging = parent.path().join(".naygo-replace-staged");
        let backup = parent.path().join(".naygo-backup-dest-11-2");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("old.txt"), b"old tree").unwrap();
        fs::create_dir(&staging).unwrap();
        add_interrupted_replace_marker(&staging, "a1-b2-c3");
        fs::rename(&destination, &backup).unwrap();
        let _active = ActiveReplacementGuard::new("a1-b2-c3");
        write_interrupted_replace_record(
            parent.path(),
            "a1-b2-c3",
            "dest",
            ".naygo-replace-staged",
            ".naygo-backup-dest-11-2",
        );

        recover_tree_replacements_in_parent(
            parent.path(),
            &CancellationToken::new(),
            &NativeNoReplaceRename,
        )
        .unwrap();

        assert!(!destination.exists());
        assert_eq!(fs::read(backup.join("old.txt")).unwrap(), b"old tree");
        assert!(staging.exists());
    }

    /// Modo multi-instancia (depuración): un registro de OTRO proceso no se recupera ni se
    /// borra; su destino se informa como activo para que esta instancia no lo reemplace encima.
    #[test]
    fn sin_recuperacion_no_toca_un_replace_ajeno_y_lo_informa_activo() {
        let parent = tempfile::tempdir().unwrap();
        let destination = parent.path().join("dest");
        let staging = parent.path().join(".naygo-replace-ajeno");
        let backup = parent.path().join(".naygo-backup-dest-21-3");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("old.txt"), b"old tree").unwrap();
        fs::create_dir(&staging).unwrap();
        add_interrupted_replace_marker(&staging, "d4-e5-f6");
        fs::rename(&destination, &backup).unwrap();
        let record = write_interrupted_replace_record(
            parent.path(),
            "d4-e5-f6",
            "dest",
            ".naygo-replace-ajeno",
            ".naygo-backup-dest-21-3",
        );
        let temporary = tree_recovery_dir(parent.path()).join("tmp-a7.json");
        fs::write(&temporary, b"{}").unwrap();

        let active = scan_tree_replacements_in_parent(
            parent.path(),
            &CancellationToken::new(),
            &NativeNoReplaceRename,
            false,
        )
        .unwrap();

        assert_eq!(active, vec![PathBuf::from("dest")]);
        assert!(!destination.exists(), "no se restauró nada");
        assert_eq!(fs::read(backup.join("old.txt")).unwrap(), b"old tree");
        assert!(staging.exists(), "el staging ajeno se conserva");
        assert!(record.exists(), "el registro ajeno se conserva");
        assert!(temporary.exists(), "el temporal ajeno se conserva");
    }

    /// Endurecimiento: si el marcador del staging desapareció antes de publicar (otra instancia
    /// lo tomó por interrumpido), no se publica y el destino anterior queda intacto.
    #[test]
    fn replace_no_publica_si_el_marcador_del_staging_desaparecio() {
        use crate::ops::{apply_folder_decision, folder_conflicts, FolderDecision};
        struct RemoveMarkerAfterCopy;
        impl NoReplaceRename for RemoveMarkerAfterCopy {
            fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
                NativeNoReplaceRename.rename_noreplace(from, to)
            }
            fn copy_and_publish(
                &self,
                from: &Path,
                to: &Path,
                overwrite: bool,
                durable: bool,
                token: &CancellationToken,
                on_bytes: &mut dyn FnMut(u64),
            ) -> std::io::Result<bool> {
                let published = NativeNoReplaceRename
                    .copy_and_publish(from, to, overwrite, durable, token, on_bytes)?;
                let staging = to.parent().unwrap();
                for entry in fs::read_dir(staging).unwrap().flatten() {
                    if entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(TREE_MARKER_PREFIX)
                    {
                        fs::remove_file(entry.path()).unwrap();
                    }
                }
                Ok(published)
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("folder");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("new.txt"), b"new").unwrap();
        let dest_parent = dir.path().join("dest");
        fs::create_dir(&dest_parent).unwrap();
        let dest_root = dest_parent.join("folder");
        fs::create_dir(&dest_root).unwrap();
        fs::write(dest_root.join("old.txt"), b"old").unwrap();
        let req = super::super::transfer(false, vec![src.clone()], dest_parent.clone());
        let conflict = folder_conflicts(&req).pop().unwrap();
        let mut plan = plan(&req).unwrap();
        apply_folder_decision(&mut plan, &conflict.dest_root, FolderDecision::Replace);
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, conflict_rx) = mpsc::channel::<ConflictDecision>();
        let summary = super::run_plan_with_no_replace_rename(
            &plan,
            &req.kind,
            req.conflict,
            &token,
            &tx,
            &conflict_rx,
            None,
            &RemoveMarkerAfterCopy,
        );

        assert!(summary.count_failed() > 0, "{summary:?}");
        assert_eq!(fs::read(dest_root.join("old.txt")).unwrap(), b"old");
        assert!(!dest_root.join("new.txt").exists());
        assert_eq!(fs::read(src.join("new.txt")).unwrap(), b"new");
    }

    #[test]
    fn replace_cancelado_antes_de_empezar_conserva_ambos_arboles() {
        use crate::ops::{apply_folder_decision, folder_conflicts, FolderDecision};
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("folder");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("new.txt"), b"new").unwrap();
        let dest_parent = dir.path().join("dest");
        fs::create_dir(&dest_parent).unwrap();
        let dest_root = dest_parent.join("folder");
        fs::create_dir(&dest_root).unwrap();
        fs::write(dest_root.join("old.txt"), b"old").unwrap();
        let req = super::super::transfer(false, vec![src.clone()], dest_parent.clone());
        let conflict = folder_conflicts(&req).pop().unwrap();
        let mut plan = plan(&req).unwrap();
        apply_folder_decision(&mut plan, &conflict.dest_root, FolderDecision::Replace);
        let token = CancellationToken::new();
        token.cancel();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, conflict_rx) = mpsc::channel::<ConflictDecision>();
        let _ = run_plan(
            &plan,
            &req.kind,
            req.conflict,
            &token,
            &tx,
            &conflict_rx,
            None,
        );

        assert_eq!(fs::read(dest_root.join("old.txt")).unwrap(), b"old");
        assert_eq!(fs::read(src.join("new.txt")).unwrap(), b"new");
        assert!(!dest_parent.read_dir().unwrap().flatten().any(|entry| entry
            .file_name()
            .to_string_lossy()
            .starts_with(".naygo-replace-")));
    }

    #[test]
    fn pre_delete_jamas_borra_un_origen_del_plan() {
        // RED DE SEGURIDAD CRÍTICA (cinturón-y-tirantes del motor): si por CUALQUIER camino el
        // `pre_delete` viene contaminado con una ruta que ES un `step.from` (o un ancestro de uno),
        // el motor JAMÁS debe ejecutar `remove_dir_all` sobre ella: borraría el ORIGEN de la copia
        // (pérdida total de datos). Simulamos ese plan envenenado a mano y verificamos que tras
        // `run_plan` el origen sigue intacto con su contenido.
        let dir = tempfile::tempdir().unwrap();
        // Origen: carpeta/ con a.txt.
        let origen = dir.path().join("carpeta");
        fs::create_dir(&origen).unwrap();
        fs::write(origen.join("a.txt"), b"datos-importantes").unwrap();
        // Destino donde se copiaría el árbol del origen.
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let dest_root = dest.join("carpeta");

        // Plan ENVENENADO: copia desde DENTRO del origen, pero pre_delete apunta al origen MISMO
        // (lo que ocurriría si folder_conflicts no descartara dest_root==src y se eligiera Replace).
        let plan = OpPlan {
            steps: vec![
                OpStep {
                    from: None,
                    to: dest_root.clone(),
                    bytes: 0,
                    is_dir: true,
                    planned_failure: None,
                },
                OpStep {
                    from: Some(origen.join("a.txt")),
                    to: dest_root.join("a.txt"),
                    bytes: 17,
                    is_dir: false,
                    planned_failure: None,
                },
            ],
            total_bytes: 17,
            total_files: 1,
            // El origen entero, marcado (erróneamente) para borrar antes de copiar.
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: vec![origen.clone()],
            guards: Vec::new(),
        };

        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let _summary = run_plan(
            &plan,
            &OpKind::Copy,
            ConflictPolicy::Overwrite,
            &token,
            &tx,
            &crx,
            None,
        );
        drop(tx);

        // LO CRUCIAL: el origen NUNCA se borró. Sigue existiendo con su contenido.
        assert!(
            origen.exists(),
            "el motor borró el ORIGEN (pre_delete contaminado): pérdida total de datos"
        );
        assert!(
            origen.join("a.txt").exists(),
            "el contenido del origen sigue intacto"
        );
        assert_eq!(
            fs::read(origen.join("a.txt")).unwrap(),
            b"datos-importantes"
        );
    }

    /// Ejecuta un único paso de archivo con `Overwrite` y devuelve el resumen.
    fn run_single_overwrite_step(kind: OpKind, from: PathBuf, to: PathBuf) -> OpSummary {
        let plan = OpPlan {
            steps: vec![OpStep {
                from: Some(from),
                to,
                bytes: 1,
                is_dir: false,
                planned_failure: None,
            }],
            total_bytes: 1,
            total_files: 1,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: vec![],
            guards: Vec::new(),
        };
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        run_plan(
            &plan,
            &kind,
            ConflictPolicy::Overwrite,
            &token,
            &tx,
            &crx,
            None,
        )
    }

    #[test]
    fn mover_sobre_hard_link_del_mismo_archivo_no_pierde_datos() {
        let dir = tempfile::tempdir().unwrap();
        let a_dir = dir.path().join("a");
        let b_dir = dir.path().join("b");
        fs::create_dir_all(&a_dir).unwrap();
        fs::create_dir_all(&b_dir).unwrap();
        let a = a_dir.join("a.txt");
        let b = b_dir.join("b.txt");
        fs::write(&a, b"contenido-unico").unwrap();
        fs::hard_link(&a, &b).unwrap();

        let summary = run_single_overwrite_step(OpKind::Move, a.clone(), b.clone());

        assert_eq!(summary.items.len(), 1);
        assert_eq!(summary.items[0].outcome, OpOutcome::Skipped);
        assert_eq!(fs::read(&b).unwrap(), b"contenido-unico");
        assert!(
            a.exists(),
            "el origen no debe borrarse: es el mismo archivo"
        );
    }

    #[cfg(windows)]
    #[test]
    fn copiar_sobre_si_mismo_con_otra_ortografia_es_noop() {
        let dir = tempfile::tempdir().unwrap();
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).unwrap();
        let a = src_dir.join("a.txt");
        fs::write(&a, b"intacto").unwrap();
        let abs = fs::canonicalize(&a).unwrap();
        // `canonicalize` ya devuelve `\\?\C:\...`; se normaliza a la forma verbatim explícita.
        let plain = abs
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_string();
        let verbatim = PathBuf::from(format!(r"\\?\{plain}"));

        let summary = run_single_overwrite_step(OpKind::Copy, a.clone(), verbatim);

        assert_eq!(summary.items.len(), 1);
        assert_eq!(summary.items[0].outcome, OpOutcome::Skipped);
        assert_eq!(fs::read(&a).unwrap(), b"intacto");
    }

    #[test]
    fn pre_delete_no_borra_un_ancestro_de_un_origen() {
        // Variante: pre_delete apunta a un ANCESTRO de un `step.from` (no al from exacto). El motor
        // debe igual abstenerse: borrar el ancestro se llevaría el origen por delante.
        let dir = tempfile::tempdir().unwrap();
        // Ancestro/ contiene origen/ que contiene a.txt; el step copia desde origen/a.txt.
        let ancestro = dir.path().join("ancestro");
        let origen = ancestro.join("origen");
        fs::create_dir_all(&origen).unwrap();
        fs::write(origen.join("a.txt"), b"x").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();

        let plan = OpPlan {
            steps: vec![OpStep {
                from: Some(origen.join("a.txt")),
                to: dest.join("a.txt"),
                bytes: 1,
                is_dir: false,
                planned_failure: None,
            }],
            total_bytes: 1,
            total_files: 1,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: vec![ancestro.clone()],
            guards: Vec::new(),
        };

        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let _ = run_plan(
            &plan,
            &OpKind::Copy,
            ConflictPolicy::Overwrite,
            &token,
            &tx,
            &crx,
            None,
        );
        drop(tx);

        assert!(
            origen.join("a.txt").exists(),
            "el motor borró un ancestro del origen: pérdida de datos"
        );
    }

    #[test]
    fn pre_delete_no_borra_un_origen_que_solo_difiere_en_capitalizacion() {
        // BUG DE PÉRDIDA DE DATOS (case-sensitivity): el `pre_delete` apunta al origen pero escrito
        // con OTRA capitalización (`CARPETA` vs el real `carpeta`). Con `==`/`starts_with` crudos,
        // la red de seguridad NO reconocía que es el mismo directorio y `remove_dir_all` borraba el
        // ORIGEN. En Windows ambas grafías son la MISMA carpeta: la guarda case-insensitive DEBE
        // abstenerse de borrar.
        let dir = tempfile::tempdir().unwrap();
        // El directorio real en disco se llama "carpeta".
        let origen = dir.path().join("carpeta");
        fs::create_dir(&origen).unwrap();
        fs::write(origen.join("a.txt"), b"datos-importantes").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let dest_root = dest.join("carpeta");
        // `pre_delete` apunta al origen pero con la grafía "CARPETA" (mismo dir en Windows).
        let origen_otra_grafia = dir.path().join("CARPETA");

        let plan = OpPlan {
            steps: vec![
                OpStep {
                    from: None,
                    to: dest_root.clone(),
                    bytes: 0,
                    is_dir: true,
                    planned_failure: None,
                },
                OpStep {
                    from: Some(origen.join("a.txt")),
                    to: dest_root.join("a.txt"),
                    bytes: 17,
                    is_dir: false,
                    planned_failure: None,
                },
            ],
            total_bytes: 17,
            total_files: 1,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: vec![origen_otra_grafia],
            guards: Vec::new(),
        };

        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let _ = run_plan(
            &plan,
            &OpKind::Copy,
            ConflictPolicy::Overwrite,
            &token,
            &tx,
            &crx,
            None,
        );
        drop(tx);

        // LO CRUCIAL: el origen NO se borró pese a la grafía distinta en pre_delete.
        assert!(
            origen.join("a.txt").exists(),
            "el motor borró el origen por diferencia de capitalización: pérdida total de datos"
        );
        assert_eq!(
            fs::read(origen.join("a.txt")).unwrap(),
            b"datos-importantes"
        );
    }

    #[test]
    fn pre_delete_de_destino_ausente_no_falla() {
        // Si la carpeta a borrar ya no existe (objetivo cumplido), no es un error: la op corre OK.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"x").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let mut p = plan(&super::super::transfer(false, vec![src], dest.clone())).unwrap();
        // pre_delete apunta a una carpeta inexistente.
        p.pre_delete.push(dest.join("no_existe"));
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let summary = run_plan(
            &p,
            &OpKind::Copy,
            ConflictPolicy::Overwrite,
            &token,
            &tx,
            &crx,
            None,
        );
        drop(tx);
        assert_eq!(summary.count_failed(), 0, "borrar lo ausente no falla");
        assert!(dest.join("a.txt").exists(), "la copia siguió normal");
    }

    #[test]
    fn pre_delete_que_falla_no_paniquea_y_la_op_sigue() {
        // El borrado del destino falla (lo simulamos apuntando a un ARCHIVO, no a una carpeta:
        // remove_dir_all sobre un archivo da Err). La op NO debe paniquear: registra un Failed y
        // continúa copiando los pasos.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"hola").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        // Un archivo (no carpeta) que será el blanco "no borrable como dir".
        let archivo_no_dir = dest.join("soy_un_archivo");
        fs::write(&archivo_no_dir, b"no soy carpeta").unwrap();
        let mut p = plan(&super::super::transfer(false, vec![src], dest.clone())).unwrap();
        p.pre_delete.push(archivo_no_dir.clone());
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let _summary = run_plan(
            &p,
            &OpKind::Copy,
            ConflictPolicy::Overwrite,
            &token,
            &tx,
            &crx,
            None,
        );
        drop(tx);
        // En Windows remove_dir_all sobre un archivo falla → un Failed registrado, sin pánico.
        // (Defensivo: en plataformas donde no falle, simplemente habrá 0 fallos; lo crucial es que
        // la copia siguió y no hubo pánico.)
        assert!(
            dest.join("a.txt").exists(),
            "la copia siguió pese al pre_delete"
        );
    }

    #[test]
    fn pre_delete_no_corre_si_ya_se_cancelo() {
        // Si el token ya está cancelado, el pre_delete NO borra el destino (cancelación universal).
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"x").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let dest_root = dest.join("carpeta");
        fs::create_dir(&dest_root).unwrap();
        fs::write(dest_root.join("keep.txt"), b"conservar").unwrap();
        let mut p = plan(&super::super::transfer(false, vec![src], dest.clone())).unwrap();
        p.pre_delete.push(dest_root.clone());
        let token = CancellationToken::new();
        token.cancel(); // cancelado ANTES de correr
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let _summary = run_plan(
            &p,
            &OpKind::Copy,
            ConflictPolicy::Overwrite,
            &token,
            &tx,
            &crx,
            None,
        );
        drop(tx);
        assert!(
            dest_root.join("keep.txt").exists(),
            "cancelado antes → el pre_delete no borró el destino"
        );
    }

    #[test]
    fn move_borra_el_origen() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"x").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let req = OpRequest {
            kind: OpKind::Move,
            sources: vec![src.clone()],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let (_m, _s) = run(req);
        assert!(!src.exists());
        assert!(dest.join("a.txt").exists());
    }

    /// raiz/{a.txt, mid/{b.txt, secreta/{s.txt}}}: `secreta` es la subcarpeta ilegible.
    fn unreadable_tree(dir: &Path) -> (PathBuf, PathBuf) {
        let root = dir.join("origen").join("raiz");
        let secret = root.join("mid").join("secreta");
        fs::create_dir_all(&secret).unwrap();
        fs::write(root.join("a.txt"), b"a").unwrap();
        fs::write(root.join("mid").join("b.txt"), b"bb").unwrap();
        fs::write(secret.join("s.txt"), b"dato unico").unwrap();
        (root, secret)
    }

    fn run_with_unreadable(
        kind: OpKind,
        root: &Path,
        dest: &Path,
        secret: &Path,
        rename: &dyn NoReplaceRename,
    ) -> OpSummary {
        let reader = super::super::plan::FakeDirReader {
            unreadable: Some(secret.to_path_buf()),
            ..Default::default()
        };
        run_with_reader(kind, root, dest, &reader, None, rename)
    }

    /// Planifica con un lector falso y ejecuta el plan; `replace` marca ese destino de carpeta
    /// como "Reemplazar" (igual que la decisión de conflicto de la UI).
    fn run_with_reader(
        kind: OpKind,
        root: &Path,
        dest: &Path,
        reader: &super::super::plan::FakeDirReader,
        replace: Option<&Path>,
        rename: &dyn NoReplaceRename,
    ) -> OpSummary {
        let request = OpRequest {
            kind,
            sources: vec![root.to_path_buf()],
            dest_dir: Some(dest.to_path_buf()),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let mut plan = super::super::plan::plan_transfer_with_reader(
            &request,
            &mut |_, _| {},
            &|| false,
            reader,
        )
        .expect("una subcarpeta ilegible no aborta el plan");
        if let Some(target) = replace {
            super::super::apply_folder_decision(
                &mut plan,
                target,
                super::super::FolderDecision::Replace,
            );
        }
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        run_plan_with_no_replace_rename(
            &plan,
            &request.kind,
            request.conflict,
            &token,
            &tx,
            &crx,
            None,
            rename,
        )
    }

    /// Ítems del resumen cuyo origen es `src`.
    fn items_for<'a>(summary: &'a OpSummary, src: &Path) -> Vec<&'a OpOutcome> {
        summary
            .items
            .iter()
            .filter(|item| item.src.as_deref() == Some(src))
            .map(|item| &item.outcome)
            .collect()
    }

    #[test]
    fn enumeracion_cortada_deja_la_carpeta_solo_como_fallida_y_move_la_conserva() {
        for kind in [OpKind::Copy, OpKind::Move] {
            let dir = tempfile::tempdir().unwrap();
            let (root, _) = unreadable_tree(dir.path());
            let mid = root.join("mid");
            fs::write(mid.join("c.txt"), b"ccc").unwrap();
            let dest = dir.path().join("dest");
            fs::create_dir(&dest).unwrap();
            let reader = super::super::plan::FakeDirReader {
                broken_listing: Some(mid.clone()),
                ..Default::default()
            };
            let summary = run_with_reader(
                kind.clone(),
                &root,
                &dest,
                &reader,
                None,
                &NativeNoReplaceRename,
            );
            let outcomes = items_for(&summary, &mid);
            assert_eq!(outcomes.len(), 1, "{kind:?}: {summary:?}");
            assert!(matches!(outcomes[0], OpOutcome::Failed(_)));
            assert_eq!(summary.count_failed(), 1, "{summary:?}");
            let copied = dest.join("raiz").join("mid");
            // `b.txt` se enumeró antes del corte; `c.txt` y `secreta` no.
            assert_eq!(fs::read(copied.join("b.txt")).unwrap(), b"bb");
            assert!(!copied.join("c.txt").exists());
            assert_eq!(fs::read(mid.join("c.txt")).unwrap(), b"ccc");
            assert_eq!(
                fs::read(mid.join("secreta").join("s.txt")).unwrap(),
                b"dato unico"
            );
            if kind.is_move() {
                assert!(!mid.join("b.txt").exists(), "lo enumerado se movió");
                assert!(mid.is_dir() && root.is_dir());
            }
        }
    }

    #[test]
    fn replace_con_subcarpeta_ilegible_no_publica_y_conserva_destino_y_origen() {
        for kind in [OpKind::Copy, OpKind::Move] {
            let dir = tempfile::tempdir().unwrap();
            let (root, secret) = unreadable_tree(dir.path());
            let dest = dir.path().join("dest");
            let previous = dest.join("raiz");
            fs::create_dir_all(&previous).unwrap();
            fs::write(previous.join("viejo.txt"), b"contenido anterior").unwrap();
            let reader = super::super::plan::FakeDirReader {
                unreadable: Some(secret.clone()),
                ..Default::default()
            };
            let summary = run_with_reader(
                kind.clone(),
                &root,
                &dest,
                &reader,
                Some(&previous),
                &NativeNoReplaceRename,
            );
            assert_only_secret_failed(&summary, &secret);
            assert!(
                !summary
                    .items
                    .iter()
                    .any(|item| matches!(item.outcome, OpOutcome::Done)),
                "{kind:?}: nada se da por hecho sin publicar: {summary:?}"
            );
            // El destino anterior sigue tal cual y el árbol nuevo no se publicó.
            assert_eq!(
                fs::read(previous.join("viejo.txt")).unwrap(),
                b"contenido anterior"
            );
            assert!(!previous.join("a.txt").exists());
            assert!(!previous.join("mid").exists());
            let names: Vec<_> = fs::read_dir(&dest)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert_eq!(names, ["raiz"], "sin staging ni respaldo sobrantes");
            // El origen queda completo, también en Move.
            assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"a");
            assert_eq!(fs::read(root.join("mid").join("b.txt")).unwrap(), b"bb");
            assert_eq!(fs::read(secret.join("s.txt")).unwrap(), b"dato unico");
        }
    }

    fn assert_only_secret_failed(summary: &OpSummary, secret: &Path) {
        let failed: Vec<_> = summary
            .items
            .iter()
            .filter(|item| matches!(item.outcome, OpOutcome::Failed(_)))
            .collect();
        assert_eq!(failed.len(), 1, "{summary:?}");
        assert_eq!(failed[0].src.as_deref(), Some(secret));
    }

    #[test]
    fn copia_con_subcarpeta_ilegible_copia_el_resto_y_reporta_la_subcarpeta() {
        let dir = tempfile::tempdir().unwrap();
        let (root, secret) = unreadable_tree(dir.path());
        let dest = dir.path().join("dest");
        fs::create_dir(&dest).unwrap();
        let summary =
            run_with_unreadable(OpKind::Copy, &root, &dest, &secret, &NativeNoReplaceRename);
        assert_only_secret_failed(&summary, &secret);
        let copied = dest.join("raiz");
        assert_eq!(fs::read(copied.join("a.txt")).unwrap(), b"a");
        assert_eq!(fs::read(copied.join("mid").join("b.txt")).unwrap(), b"bb");
        assert!(
            !copied.join("mid").join("secreta").exists(),
            "el paso fallido no crea el destino"
        );
        assert_eq!(fs::read(secret.join("s.txt")).unwrap(), b"dato unico");
    }

    fn assert_move_kept_unreadable_branch(root: &Path, secret: &Path, dest: &Path) {
        let moved = dest.join("raiz");
        assert_eq!(fs::read(moved.join("a.txt")).unwrap(), b"a");
        assert_eq!(fs::read(moved.join("mid").join("b.txt")).unwrap(), b"bb");
        assert!(!moved.join("mid").join("secreta").exists());
        assert!(!root.join("a.txt").exists(), "lo legible se movió");
        assert!(!root.join("mid").join("b.txt").exists());
        // La subcarpeta y sus ancestros siguen en el origen, con su contenido intacto.
        assert!(root.is_dir() && root.join("mid").is_dir());
        assert_eq!(fs::read(secret.join("s.txt")).unwrap(), b"dato unico");
    }

    #[test]
    fn move_con_subcarpeta_ilegible_mueve_el_resto_y_conserva_la_rama_en_el_origen() {
        let dir = tempfile::tempdir().unwrap();
        let (root, secret) = unreadable_tree(dir.path());
        let dest = dir.path().join("dest");
        fs::create_dir(&dest).unwrap();
        let summary =
            run_with_unreadable(OpKind::Move, &root, &dest, &secret, &NativeNoReplaceRename);
        assert_only_secret_failed(&summary, &secret);
        assert_move_kept_unreadable_branch(&root, &secret, &dest);
    }

    #[test]
    fn move_entre_volumenes_con_subcarpeta_ilegible_conserva_la_rama_en_el_origen() {
        struct SiempreOtroVolumen;
        impl NoReplaceRename for SiempreOtroVolumen {
            fn rename_noreplace(&self, _from: &Path, _to: &Path) -> std::io::Result<()> {
                Err(std::io::Error::from(std::io::ErrorKind::CrossesDevices))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let (root, secret) = unreadable_tree(dir.path());
        let dest = dir.path().join("dest");
        fs::create_dir(&dest).unwrap();
        let summary = run_with_unreadable(OpKind::Move, &root, &dest, &secret, &SiempreOtroVolumen);
        assert_only_secret_failed(&summary, &secret);
        assert_move_kept_unreadable_branch(&root, &secret, &dest);
    }

    /// Mover una carpeta a una subcarpeta hermana usa el rename del árbol completo: la rama
    /// ilegible viaja dentro de ese rename atómico, sin enumerarla ni borrar nada.
    #[test]
    fn move_por_rename_de_arbol_lleva_la_rama_ilegible_intacta() {
        let dir = tempfile::tempdir().unwrap();
        let (root, secret) = unreadable_tree(dir.path());
        let dest = dir.path().join("origen").join("hermana");
        fs::create_dir(&dest).unwrap();
        let summary =
            run_with_unreadable(OpKind::Move, &root, &dest, &secret, &NativeNoReplaceRename);
        assert_eq!(summary.count_failed(), 0, "{summary:?}");
        assert!(!root.exists());
        let moved = dest.join("raiz");
        assert_eq!(fs::read(moved.join("a.txt")).unwrap(), b"a");
        assert_eq!(
            fs::read(moved.join("mid").join("secreta").join("s.txt")).unwrap(),
            b"dato unico"
        );
    }

    /// Lo mismo con una carpeta realmente sin permiso de listado (ACL de denegación).
    #[cfg(windows)]
    #[test]
    fn move_con_carpeta_sin_permiso_real_conserva_la_rama_en_el_origen() {
        struct DenyList(PathBuf);
        impl Drop for DenyList {
            fn drop(&mut self) {
                let _ = std::process::Command::new("icacls")
                    .arg(&self.0)
                    .args(["/remove:d", "*S-1-1-0"])
                    .output();
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let (root, secret) = unreadable_tree(dir.path());
        let dest = dir.path().join("dest");
        fs::create_dir(&dest).unwrap();
        let denied = std::process::Command::new("icacls")
            .arg(&secret)
            .args(["/deny", "*S-1-1-0:(RD)"])
            .output()
            .is_ok_and(|output| output.status.success());
        let guard = DenyList(secret.clone());
        if !denied || fs::read_dir(&secret).is_ok() {
            // Sin icacls o con privilegio de respaldo: la ACL no aplica a este proceso.
            eprintln!("omitido: no se pudo quitar el permiso de listado con icacls");
            return;
        }
        let request = OpRequest {
            kind: OpKind::Move,
            sources: vec![root.clone()],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let plan = plan(&request).expect("la subcarpeta sin permiso no aborta el plan");
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let summary = run_plan(
            &plan,
            &request.kind,
            request.conflict,
            &token,
            &tx,
            &crx,
            None,
        );
        drop(guard);
        assert_only_secret_failed(&summary, &secret);
        assert_move_kept_unreadable_branch(&root, &secret, &dest);
    }

    #[test]
    fn move_destino_ocupado_atomicamente_por_platform_conserva_ambos() {
        struct DestinationAppearsDuringRename;
        impl NoReplaceRename for DestinationAppearsDuringRename {
            fn rename_noreplace(&self, _from: &Path, to: &Path) -> std::io::Result<()> {
                fs::write(to, b"external").unwrap();
                Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "destino ocupado durante el rename atómico",
                ))
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let dest = dir.path().join("dest");
        fs::write(&source, b"source").unwrap();
        fs::create_dir(&dest).unwrap();
        let request = super::super::transfer(true, vec![source.clone()], dest.clone());
        let plan = plan(&request).unwrap();
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel();
        let (_conflict_tx, conflict_rx) = mpsc::channel();

        let summary = run_plan_with_no_replace_rename(
            &plan,
            &request.kind,
            request.conflict,
            &token,
            &tx,
            &conflict_rx,
            None,
            &DestinationAppearsDuringRename,
        );

        assert_eq!(summary.count_failed(), 1);
        assert_eq!(fs::read(&source).unwrap(), b"source");
        assert_eq!(fs::read(dest.join("source.txt")).unwrap(), b"external");
    }

    #[test]
    fn move_platform_informa_otro_volumen_y_motor_usa_fallback_cancelable() {
        struct CrossVolumeRename;
        impl NoReplaceRename for CrossVolumeRename {
            fn rename_noreplace(&self, _from: &Path, _to: &Path) -> std::io::Result<()> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::CrossesDevices,
                    "volúmenes distintos",
                ))
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let dest = dir.path().join("dest");
        fs::write(&source, b"payload").unwrap();
        fs::create_dir(&dest).unwrap();
        let request = super::super::transfer(true, vec![source.clone()], dest.clone());
        let plan = plan(&request).unwrap();
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel();
        let (_conflict_tx, conflict_rx) = mpsc::channel();

        let summary = run_plan_with_no_replace_rename(
            &plan,
            &request.kind,
            request.conflict,
            &token,
            &tx,
            &conflict_rx,
            None,
            &CrossVolumeRename,
        );

        assert_eq!(summary.count_done(), 1);
        assert!(
            !source.exists(),
            "se retira el origen tras publicar el fallback"
        );
        assert_eq!(fs::read(dest.join("source.txt")).unwrap(), b"payload");
    }

    #[test]
    fn move_carpeta_retirada_directorios_vacios_en_postorden() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("origen");
        let nested = src.join("sub").join("vacio");
        fs::create_dir_all(&nested).unwrap();
        fs::write(src.join("raiz.txt"), b"raiz").unwrap();
        fs::write(src.join("sub").join("hijo.txt"), b"hijo").unwrap();
        let dest = dir.path().join("destino");
        fs::create_dir(&dest).unwrap();

        let req = super::super::transfer(true, vec![src.clone()], dest.clone());
        let plan = plan(&req).unwrap();
        let directory_sources: Vec<_> = plan
            .steps
            .iter()
            .filter(|step| step.is_dir)
            .filter_map(|step| step.from.clone())
            .collect();
        assert_eq!(
            directory_sources,
            vec![nested.clone(), src.join("sub"), src.clone()]
        );

        let (_messages, summary) = run(req);
        let moved = dest.join("origen");
        assert_eq!(fs::read(moved.join("raiz.txt")).unwrap(), b"raiz");
        assert_eq!(
            fs::read(moved.join("sub").join("hijo.txt")).unwrap(),
            b"hijo"
        );
        assert!(moved.join("sub").join("vacio").is_dir());
        assert!(!src.exists(), "las carpetas de origen vacías se retiran");
        assert_eq!(summary.count_failed(), 0);
        assert_eq!(summary.count_done(), 1);
        assert_eq!(summary.items[0].src.as_ref(), Some(&src));
        assert_eq!(summary.items[0].dest, moved);
        assert_eq!(summary.bytes_done, 8);
    }

    #[test]
    fn move_skip_archivo_conserva_su_directorio_de_origen() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("origen");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("sub").join("igual.txt"), b"origen").unwrap();
        let dest = dir.path().join("destino");
        fs::create_dir_all(dest.join("origen").join("sub")).unwrap();
        fs::write(
            dest.join("origen").join("sub").join("igual.txt"),
            b"destino",
        )
        .unwrap();
        fs::write(dest.join("origen").join("ajeno.txt"), b"ajeno").unwrap();
        fs::write(src.join("libre.txt"), b"libre").unwrap();
        let req = OpRequest {
            kind: OpKind::Move,
            sources: vec![src.clone()],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        };

        let (_messages, summary) = run(req);

        assert_eq!(summary.count_skipped(), 1);
        assert_eq!(
            fs::read(src.join("sub").join("igual.txt")).unwrap(),
            b"origen"
        );
        assert!(src.join("sub").is_dir());
        assert_eq!(
            fs::read(dest.join("origen").join("sub").join("igual.txt")).unwrap(),
            b"destino"
        );
        assert_eq!(fs::read(dest.join("origen/libre.txt")).unwrap(), b"libre");
        assert_eq!(fs::read(dest.join("origen/ajeno.txt")).unwrap(), b"ajeno");
    }

    #[test]
    fn cancelar_antes_de_empezar_no_copia() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"x").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let p = plan(&OpRequest {
            kind: OpKind::Copy,
            sources: vec![src],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        })
        .unwrap();
        let token = CancellationToken::new();
        token.cancel();
        let (tx, _rx) = mpsc::channel();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let _summary = run_plan(
            &p,
            &OpKind::Copy,
            ConflictPolicy::Overwrite,
            &token,
            &tx,
            &crx,
            None,
        );
        assert!(!dest.join("a.txt").exists());
    }

    #[test]
    fn run_plan_con_journal_actualiza_done_through() {
        use crate::ops::journal::{journal_path, JournalWriter, OpJournal};
        let dir = tempfile::tempdir().unwrap();
        for (n, c) in [("a", "aa"), ("b", "bbb")] {
            std::fs::write(dir.path().join(n), c.as_bytes()).unwrap();
        }
        let dest = dir.path().join("dst");
        std::fs::create_dir(&dest).unwrap();
        let req = OpRequest {
            kind: OpKind::Copy,
            sources: vec![dir.path().join("a"), dir.path().join("b")],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let p = plan(&req).unwrap();
        let cfg = dir.path();
        let journal = OpJournal::new("eng1".into(), req.kind.clone(), req.conflict, p.clone());
        let mut writer = JournalWriter::new(cfg, journal);
        let token = CancellationToken::new();
        let (tx, _rx) = std::sync::mpsc::channel();
        let (_ctx, crx) = std::sync::mpsc::channel();
        let _summary = run_plan(
            &p,
            &req.kind,
            req.conflict,
            &token,
            &tx,
            &crx,
            Some(&mut writer),
        );
        writer.flush();
        let back: OpJournal =
            serde_json::from_str(&std::fs::read_to_string(journal_path(cfg, "eng1")).unwrap())
                .unwrap();
        assert_eq!(back.done_through, 2);
        assert!(dest.join("a").exists() && dest.join("b").exists());
    }

    #[test]
    fn run_plan_con_journal_no_avanza_sobre_paso_fallido() {
        // Plan de 3 pasos de copia donde el 2º (índice 1) falla porque el origen no
        // existe. El cursor del journal debe quedarse en 1 (solo el 1er paso resuelto),
        // de modo que al retomar se re-intente el paso fallido y los siguientes.
        use crate::ops::journal::{journal_path, JournalWriter, OpJournal};
        use crate::ops::{OpPlan, OpStep};
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), b"aa").unwrap();
        std::fs::write(dir.path().join("c"), b"cccc").unwrap();
        // "b" NO se crea → su paso de copia fallará.
        let dest = dir.path().join("dst");
        std::fs::create_dir(&dest).unwrap();
        let mk = |n: &str, b: u64| OpStep {
            from: Some(dir.path().join(n)),
            to: dest.join(n),
            bytes: b,
            is_dir: false,
            planned_failure: None,
        };
        let p = OpPlan {
            steps: vec![mk("a", 2), mk("b", 3), mk("c", 4)],
            total_bytes: 9,
            total_files: 3,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        };
        let cfg = dir.path();
        let journal = OpJournal::new(
            "engbar".into(),
            OpKind::Copy,
            ConflictPolicy::Overwrite,
            p.clone(),
        );
        let mut writer = JournalWriter::new(cfg, journal);
        let token = CancellationToken::new();
        let (tx, _rx) = std::sync::mpsc::channel();
        let (_ctx, crx) = std::sync::mpsc::channel();
        let summary = run_plan(
            &p,
            &OpKind::Copy,
            ConflictPolicy::Overwrite,
            &token,
            &tx,
            &crx,
            Some(&mut writer),
        );
        writer.flush();
        let back: OpJournal =
            serde_json::from_str(&std::fs::read_to_string(journal_path(cfg, "engbar")).unwrap())
                .unwrap();
        // Barrera en el paso 1 (índice 1, falló): el cursor no pasa de 1, aunque el
        // paso 2 (índice 2, "c") sí se copia con éxito.
        assert_eq!(back.done_through, 1);
        assert_eq!(summary.count_failed(), 1);
    }

    #[test]
    fn delete_permanente_borra() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"x").unwrap();
        let req = OpRequest {
            kind: OpKind::Delete { to_trash: false },
            sources: vec![src.clone()],
            dest_dir: None,
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let (_m, summary) = run(req);
        assert!(!src.exists());
        assert_eq!(summary.count_done(), 1);
    }

    #[test]
    fn remove_dir_all_cancelable_completo_borra_el_arbol() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("arbol");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.txt"), b"x").unwrap();
        fs::write(root.join("sub").join("b.txt"), b"y").unwrap();
        let token = CancellationToken::new();
        let done = remove_dir_all_cancelable(&root, &token).unwrap();
        assert!(done, "sin cancelar borra todo");
        assert!(!root.exists(), "el árbol completo desapareció");
    }

    #[test]
    fn remove_dir_all_cancelable_con_token_cancelado_no_toca_nada() {
        // Token cancelado ANTES de empezar: el chequeo por entrada aborta limpio en
        // la primera entrada y el árbol queda intacto.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("arbol");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.txt"), b"x").unwrap();
        fs::write(root.join("sub").join("b.txt"), b"y").unwrap();
        let token = CancellationToken::new();
        token.cancel();
        let done = remove_dir_all_cancelable(&root, &token).unwrap();
        assert!(!done, "cancelado → no completó");
        assert!(root.join("sub").join("b.txt").exists(), "no borró nada");
    }

    #[test]
    fn remove_dir_all_cancelable_cancelado_a_mitad_aborta() {
        // Árbol grande + cancelación desde otro hilo a ~1ms: puede alcanzar a
        // terminar (disco rápido) o abortar a mitad. Si aborta, la raíz NO puede
        // haber desaparecido (post-orden: la raíz se borra ÚLTIMA, solo si terminó).
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("arbol");
        for i in 0..50 {
            let sub = root.join(format!("sub{i}"));
            fs::create_dir_all(&sub).unwrap();
            for j in 0..100 {
                fs::write(sub.join(format!("f{j}.txt")), b"x").unwrap();
            }
        }
        let token = CancellationToken::new();
        let t2 = token.clone();
        let h = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1));
            t2.cancel();
        });
        let done = remove_dir_all_cancelable(&root, &token).unwrap();
        h.join().unwrap();
        if !done {
            assert!(root.exists(), "abortó a mitad: queda lo no alcanzado");
        }
    }

    #[test]
    fn remove_dir_all_cancelable_raiz_archivo_es_error() {
        // Contrato de remove_dir_all: borrar un ARCHIVO por esta vía es error (no se
        // borra un archivo suelto disfrazado de carpeta).
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        fs::write(&f, b"x").unwrap();
        let token = CancellationToken::new();
        assert!(remove_dir_all_cancelable(&f, &token).is_err());
        assert!(f.exists(), "el archivo no se tocó");
    }

    #[test]
    fn exec_delete_carpeta_cancelada_aborta_limpio() {
        // exec_delete con token cancelado: el borrado recursivo aborta limpio, el paso
        // queda Skipped (no Done) y la carpeta queda intacta en disco.
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("carpeta");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("a.txt"), b"datos").unwrap();
        let step = OpStep {
            from: Some(target.clone()),
            to: target.clone(),
            bytes: 0,
            is_dir: true,
            planned_failure: None,
        };
        let token = CancellationToken::new();
        token.cancel();
        let outcome = exec_delete(&step, &token);
        assert!(
            matches!(outcome, OpOutcome::Skipped),
            "cancelado → Skipped, no Done ni Failed"
        );
        assert!(target.join("a.txt").exists(), "no borró nada");
    }

    // --- ops-B: conflicto interactivo por-ítem ---

    use super::super::ConflictAction;

    /// Corre un plan con política `Ask`, respondiendo cada `OpMsg::Conflict` con la
    /// `ConflictDecision` dada (en un hilo aparte). Devuelve el summary y cuántos
    /// `Conflict` se emitieron. Si nunca llega un `Conflict` y sí un `Done`, se considera
    /// error de la lógica (el motor no preguntó cuando debía).
    fn run_ask(req: OpRequest, decision: ConflictDecision) -> (OpSummary, usize) {
        let p = plan(&req).unwrap();
        let token = CancellationToken::new();
        let (tx, rx) = mpsc::channel::<OpMsg>();
        let (ctx, crx) = mpsc::channel::<ConflictDecision>();
        let conflicts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let conflicts2 = conflicts.clone();
        let resp = std::thread::spawn(move || {
            while let Ok(msg) = rx.recv() {
                if let OpMsg::Conflict(_) = msg {
                    conflicts2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    // `ConflictDecision` ya no es `Copy` (puede llevar un nombre en `RenameTo`);
                    // se clona para responder a cada conflicto.
                    let _ = ctx.send(decision.clone());
                }
            }
        });
        let summary = run_plan(&p, &req.kind, ConflictPolicy::Ask, &token, &tx, &crx, None);
        drop(tx);
        let _ = resp.join();
        (summary, conflicts.load(std::sync::atomic::Ordering::SeqCst))
    }

    #[test]
    fn ask_emite_conflict_y_aplica_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"NUEVO").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        fs::write(dst.join("a.txt"), b"VIEJO").unwrap();
        let req = super::super::transfer(false, vec![src], dst.clone());
        let (summary, conflicts) = run_ask(
            req,
            ConflictDecision {
                action: ConflictAction::Overwrite,
                apply_all: false,
            },
        );
        assert_eq!(conflicts, 1, "debió emitir exactamente un Conflict");
        assert_eq!(summary.count_done(), 1);
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "NUEVO");
    }

    #[test]
    fn cancelar_overwrite_a_mitad_conserva_el_destino_anterior() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let destination = dir.path().join("destination.bin");
        fs::write(&source, vec![0x5A; BUF_SIZE * 2]).unwrap();
        fs::write(&destination, b"contenido anterior").unwrap();

        let token = CancellationToken::new();
        let mut chunks = 0;
        let copied = copy_buffered(
            &source,
            &destination,
            true,
            false,
            &token,
            |_| {},
            || {
                chunks += 1;
                if chunks == 1 {
                    token.cancel();
                }
            },
        )
        .unwrap();

        assert!(!copied, "la cancelación tras el primer bloque debe abortar");
        assert_eq!(fs::read(&destination).unwrap(), b"contenido anterior");
        assert!(source.exists(), "la fuente de copia se conserva");
        assert!(
            fs::read_dir(dir.path()).unwrap().all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".naygo-copy-")),
            "el temporal parcial se limpia"
        );
    }

    #[test]
    fn copy_noclobber_preserva_un_destino_que_aparece_durante_la_copia() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let destination = dir.path().join("destination.bin");
        fs::write(&source, vec![0x6B; BUF_SIZE * 2]).unwrap();

        let token = CancellationToken::new();
        let mut destination_created = false;
        let result = copy_buffered(
            &source,
            &destination,
            false,
            false,
            &token,
            |_| {},
            || {
                if !destination_created {
                    fs::write(&destination, b"created by another process").unwrap();
                    destination_created = true;
                }
            },
        );

        assert!(
            matches!(result, Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists),
            "la publicación debe fallar sin reemplazar"
        );
        assert_eq!(
            fs::read(&destination).unwrap(),
            b"created by another process"
        );
        assert!(
            fs::read_dir(dir.path()).unwrap().all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".naygo-copy-")),
            "el temporal se limpia al fallar la publicación"
        );
    }

    #[test]
    fn move_rename_noreplace_no_pisa_un_destino_existente() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let destination = dir.path().join("destination.txt");
        fs::write(&source, b"source").unwrap();
        fs::write(&destination, b"destination").unwrap();

        let result = rename_noreplace(&source, &destination);

        assert!(
            matches!(result, Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists),
            "el movimiento no debe reemplazar un destino existente"
        );
        assert_eq!(fs::read(&source).unwrap(), b"source");
        assert_eq!(fs::read(&destination).unwrap(), b"destination");
    }

    #[test]
    fn rename_no_pisa_destino_que_aparece_despues_de_planificar() {
        struct DestinationAppears;
        impl NoReplaceRename for DestinationAppears {
            fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
                fs::write(to, b"created by another process")?;
                NativeNoReplaceRename.rename_noreplace(from, to)
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let destination = dir.path().join("destination.txt");
        fs::write(&source, b"source").unwrap();
        let req = OpRequest {
            kind: OpKind::Rename {
                new_name: "destination.txt".into(),
            },
            sources: vec![source.clone()],
            dest_dir: None,
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        let plan = plan(&req).unwrap();
        let token = CancellationToken::new();
        let (tx, rx) = mpsc::channel::<OpMsg>();
        let (_ctx, conflict_rx) = mpsc::channel::<ConflictDecision>();

        let summary = run_plan_with_no_replace_rename(
            &plan,
            &req.kind,
            req.conflict,
            &token,
            &tx,
            &conflict_rx,
            None,
            &DestinationAppears,
        );
        drop(tx);
        let _ = rx.into_iter().collect::<Vec<_>>();

        assert_eq!(summary.count_failed(), 1);
        assert_eq!(fs::read(&source).unwrap(), b"source");
        assert_eq!(
            fs::read(&destination).unwrap(),
            b"created by another process"
        );
    }

    #[cfg(windows)]
    #[test]
    fn rename_solo_case_actualiza_la_grafia_en_windows() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("naygo-case-source.txt");
        fs::write(&source, b"source").unwrap();
        let req = OpRequest {
            kind: OpKind::Rename {
                new_name: "NAYGO-CASE-SOURCE.TXT".into(),
            },
            sources: vec![source.clone()],
            dest_dir: None,
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };

        let (_messages, summary) = run(req);

        assert_eq!(summary.count_done(), 1);
        let actual_name = fs::read_dir(dir.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .file_name();
        assert_eq!(actual_name, "NAYGO-CASE-SOURCE.TXT");
        assert_eq!(
            fs::read(dir.path().join("NAYGO-CASE-SOURCE.TXT")).unwrap(),
            b"source"
        );
    }

    #[cfg(unix)]
    #[test]
    fn copy_preserva_el_modo_ejecutable_posix() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("script.sh");
        let destination = dir.path().join("copied.sh");
        fs::write(&source, b"#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o751)).unwrap();

        let copied = copy_buffered(
            &source,
            &destination,
            false,
            false,
            &CancellationToken::new(),
            |_| {},
            || {},
        )
        .unwrap();

        assert!(copied);
        assert_eq!(
            fs::metadata(destination).unwrap().permissions().mode() & 0o777,
            0o751
        );
    }

    /// Fecha fija y antigua (2023-11-14) para que una copia que la pierda sea evidente.
    fn fecha_antigua() -> std::time::SystemTime {
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)
    }

    fn fijar_modificacion(path: &Path, t: std::time::SystemTime) {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn copia_preserva_fecha_de_modificacion() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("fecha.txt");
        fs::write(&source, b"contenido con fecha").unwrap();
        fijar_modificacion(&source, fecha_antigua());
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();

        let (_messages, summary) = run(super::super::transfer(
            false,
            vec![source.clone()],
            dest.clone(),
        ));

        assert_eq!(summary.count_done(), 1);
        assert_eq!(
            fs::metadata(dest.join("fecha.txt"))
                .unwrap()
                .modified()
                .unwrap(),
            fecha_antigua(),
            "la copia conserva la fecha de modificación del origen"
        );
    }

    #[test]
    fn copia_preserva_solo_lectura() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("protegido.txt");
        fs::write(&source, b"no tocar").unwrap();
        let mut permissions = fs::metadata(&source).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&source, permissions).unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();

        let (_messages, summary) = run(super::super::transfer(
            false,
            vec![source.clone()],
            dest.clone(),
        ));

        let copied = dest.join("protegido.txt");
        let copied_readonly = fs::metadata(&copied)
            .map(|m| m.permissions().readonly())
            .unwrap_or(false);
        // Limpiar el solo-lectura antes de afirmar: en Windows un archivo de solo lectura no se
        // puede borrar y el TempDir quedaría con basura si el test falla.
        for path in [&source, &copied] {
            if let Ok(meta) = fs::metadata(path) {
                let mut p = meta.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                p.set_readonly(false);
                let _ = fs::set_permissions(path, p);
            }
        }
        assert_eq!(summary.count_done(), 1);
        assert!(
            copied_readonly,
            "la copia conserva el atributo solo lectura"
        );
    }

    /// Comprobación de mismo archivo fail-closed: si el destino existe y su identidad no se puede
    /// determinar, el paso falla (código estructurado) y no se sobrescribe ni se mueve nada.
    #[test]
    fn identidad_indeterminable_con_destino_existente_falla_sin_tocar_nada() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a.txt");
        fs::write(&source, b"nuevo").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("a.txt"), b"viejo").unwrap();
        let mut request = super::super::transfer(true, vec![source.clone()], dest.clone());
        request.conflict = ConflictPolicy::Overwrite;
        let p = plan(&request).unwrap();

        let _forced = crate::ops::force_identity_error_for_tests();
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let summary = run_plan(&p, &request.kind, request.conflict, &token, &tx, &crx, None);

        assert_eq!(summary.count_failed(), 1, "{summary:?}");
        let OpOutcome::Failed(detail) = &summary.items[0].outcome else {
            unreachable!()
        };
        assert!(
            matches!(
                crate::ops::parse_failure(detail),
                Some(crate::ops::OpFailure::IdentityUnknown { .. })
            ),
            "{detail}"
        );
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"viejo");
        assert_eq!(fs::read(&source).unwrap(), b"nuevo");
    }

    /// Si el destino no existe no hace falta la identidad: la copia sigue como siempre.
    #[test]
    fn identidad_indeterminable_sin_destino_copia_igual() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a.txt");
        fs::write(&source, b"nuevo").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let request = super::super::transfer(false, vec![source.clone()], dest.clone());
        let p = plan(&request).unwrap();

        let _forced = crate::ops::force_identity_error_for_tests();
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let summary = run_plan(&p, &request.kind, request.conflict, &token, &tx, &crx, None);

        assert_eq!(summary.count_done(), 1, "{summary:?}");
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"nuevo");
    }

    fn set_readonly(path: &Path, readonly: bool) {
        let mut permissions = fs::metadata(path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(readonly);
        fs::set_permissions(path, permissions).unwrap();
    }

    /// Copiar dos veces con Sobrescribir un origen de solo lectura: la primera copia conserva el
    /// atributo, así que la segunda publica sobre un destino de solo lectura. El usuario autorizó
    /// sobrescribir: el motor reemplaza el archivo (y la copia vuelve a quedar de solo lectura).
    #[test]
    fn copiar_dos_veces_con_sobrescribir_origen_solo_lectura() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("objeto.pack");
        fs::write(&source, b"v1").unwrap();
        set_readonly(&source, true);
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let copied = dest.join("objeto.pack");

        let mut request = super::super::transfer(false, vec![source.clone()], dest.clone());
        request.conflict = ConflictPolicy::Overwrite;
        let (_m, first) = run(request.clone());
        set_readonly(&source, false);
        fs::write(&source, b"v2").unwrap();
        set_readonly(&source, true);
        let (_m, second) = run(request);

        let content = fs::read(&copied).ok();
        let still_readonly = fs::metadata(&copied)
            .map(|m| m.permissions().readonly())
            .unwrap_or(false);
        for path in [&source, &copied] {
            if path.exists() {
                set_readonly(path, false);
            }
        }
        assert_eq!(first.count_done(), 1, "{first:?}");
        assert_eq!(second.count_failed(), 0, "{second:?}");
        assert_eq!(second.count_done(), 1, "{second:?}");
        assert_eq!(content.as_deref(), Some(&b"v2"[..]));
        assert!(still_readonly, "la copia nueva conserva el solo lectura");
    }

    /// Sin autorización de sobrescribir no cambia nada: el destino de solo lectura no se toca.
    #[test]
    fn sin_sobrescribir_un_destino_de_solo_lectura_no_se_toca() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a.txt");
        fs::write(&source, b"nuevo").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let existing = dest.join("a.txt");
        fs::write(&existing, b"viejo").unwrap();
        set_readonly(&existing, true);

        let mut request = super::super::transfer(false, vec![source.clone()], dest.clone());
        request.conflict = ConflictPolicy::Skip;
        let (_m, summary) = run(request);

        let content = fs::read(&existing).unwrap();
        let readonly = fs::metadata(&existing).unwrap().permissions().readonly();
        set_readonly(&existing, false);
        assert_eq!(summary.count_skipped(), 1, "{summary:?}");
        assert_eq!(content, b"viejo");
        assert!(readonly);
    }

    #[test]
    fn copiar_dos_veces_con_saltar_identicos_salta_todo() {
        let dir = tempfile::tempdir().unwrap();
        let sources: Vec<_> = (0..3)
            .map(|i| {
                let path = dir.path().join(format!("f{i}.txt"));
                fs::write(&path, format!("contenido {i}")).unwrap();
                // Fecha antigua: si la copia no la preserva, la segunda pasada ve fechas distintas.
                fijar_modificacion(&path, fecha_antigua());
                path
            })
            .collect();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();

        // Primera pasada: destino vacío, sin conflictos.
        let (_messages, first) = run(super::super::transfer(false, sources.clone(), dest.clone()));
        assert_eq!(first.count_done(), 3);

        // Segunda pasada con Ask: el primer conflicto responde "Saltar idénticos" para todos; si
        // algún par difiere el motor vuelve a preguntar y el test responde Overwrite (→ Done).
        let req = super::super::transfer(false, sources, dest.clone());
        let p = plan(&req).unwrap();
        let token = CancellationToken::new();
        let (tx, rx) = mpsc::channel::<OpMsg>();
        let (ctx, crx) = mpsc::channel::<ConflictDecision>();
        let prompts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let prompts2 = prompts.clone();
        let resp = std::thread::spawn(move || {
            while let Ok(msg) = rx.recv() {
                if let OpMsg::Conflict(_) = msg {
                    let n = prompts2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let action = if n == 0 {
                        ConflictAction::SkipIdentical
                    } else {
                        ConflictAction::Overwrite
                    };
                    let _ = ctx.send(ConflictDecision {
                        action,
                        apply_all: n == 0,
                    });
                }
            }
        });
        let second = run_plan(&p, &req.kind, ConflictPolicy::Ask, &token, &tx, &crx, None);
        drop(tx);
        let _ = resp.join();

        assert_eq!(second.count_done(), 0, "nada se recopia");
        assert_eq!(second.count_skipped(), 3, "todos idénticos → Skipped");
        assert_eq!(
            prompts.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "solo el primer conflicto pregunta"
        );
    }

    #[test]
    fn move_cross_volume_pide_copia_durable() {
        struct OtroVolumenRegistraDurable(std::sync::Mutex<Vec<bool>>);
        impl NoReplaceRename for OtroVolumenRegistraDurable {
            fn rename_noreplace(&self, _from: &Path, _to: &Path) -> std::io::Result<()> {
                Err(std::io::Error::from(std::io::ErrorKind::CrossesDevices))
            }
            fn copy_and_publish(
                &self,
                from: &Path,
                to: &Path,
                overwrite: bool,
                durable: bool,
                token: &CancellationToken,
                on_bytes: &mut dyn FnMut(u64),
            ) -> std::io::Result<bool> {
                self.0.lock().unwrap().push(durable);
                NativeNoReplaceRename
                    .copy_and_publish(from, to, overwrite, durable, token, on_bytes)
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let dest = dir.path().join("dest");
        fs::write(&source, b"payload").unwrap();
        fs::create_dir(&dest).unwrap();
        let request = super::super::transfer(true, vec![source.clone()], dest.clone());
        let plan = plan(&request).unwrap();
        let token = CancellationToken::new();
        let (tx, _rx) = mpsc::channel();
        let (_conflict_tx, conflict_rx) = mpsc::channel();
        let copier = OtroVolumenRegistraDurable(std::sync::Mutex::new(Vec::new()));

        let summary = run_plan_with_no_replace_rename(
            &plan,
            &request.kind,
            request.conflict,
            &token,
            &tx,
            &conflict_rx,
            None,
            &copier,
        );

        assert_eq!(summary.count_done(), 1);
        assert_eq!(
            *copier.0.lock().unwrap(),
            vec![true],
            "el move entre volúmenes copia en modo durable antes de borrar el origen"
        );
        assert!(!source.exists(), "se retira el origen tras publicar");
        assert_eq!(fs::read(dest.join("source.txt")).unwrap(), b"payload");
    }

    // --- «Verificar después de copiar» ---

    /// Qué hace `Saboteador` justo después de publicar la copia.
    #[derive(Clone, Copy)]
    enum Sabotaje {
        Ninguno,
        /// Cambia un byte del destino (mismo tamaño) antes de la verificación.
        AlterarDestino,
        /// Cancela la operación justo después de publicar (la verificación se interrumpe).
        Cancelar,
        /// Borra el destino recién publicado: la relectura falla con un error de E/S.
        BorrarDestino,
    }

    /// Copia con el motor nativo y luego sabotea el destino; opcionalmente simula otro volumen.
    struct Saboteador {
        sabotaje: Sabotaje,
        otro_volumen: bool,
    }

    impl NoReplaceRename for Saboteador {
        fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            if self.otro_volumen {
                Err(std::io::Error::from(std::io::ErrorKind::CrossesDevices))
            } else {
                NativeNoReplaceRename.rename_noreplace(from, to)
            }
        }
        fn copy_and_publish(
            &self,
            from: &Path,
            to: &Path,
            overwrite: bool,
            durable: bool,
            token: &CancellationToken,
            on_bytes: &mut dyn FnMut(u64),
        ) -> std::io::Result<bool> {
            let published = NativeNoReplaceRename
                .copy_and_publish(from, to, overwrite, durable, token, on_bytes)?;
            match self.sabotaje {
                Sabotaje::Ninguno => {}
                Sabotaje::AlterarDestino => {
                    // Si la copia heredó «solo lectura», se abre para escribir y se vuelve a
                    // dejar igual: la verificación debe encontrar el atributo intacto.
                    let original = fs::metadata(to)?.permissions();
                    if original.readonly() {
                        let mut writable = original.clone();
                        #[allow(clippy::permissions_set_readonly_false)]
                        writable.set_readonly(false);
                        fs::set_permissions(to, writable)?;
                    }
                    let mut bytes = fs::read(to)?;
                    let last = bytes.len() - 1;
                    bytes[last] ^= 0xFF;
                    fs::write(to, bytes)?;
                    fs::set_permissions(to, original)?;
                }
                Sabotaje::Cancelar => token.cancel(),
                Sabotaje::BorrarDestino => fs::remove_file(to)?,
            }
            Ok(published)
        }
    }

    /// Ejecuta una transferencia de `payload` con el saboteador; devuelve (resumen, mensajes,
    /// ruta origen, ruta destino).
    fn transferir_verificando(
        kind_move: bool,
        verify: bool,
        sabotaje: Sabotaje,
        otro_volumen: bool,
        destino_previo: Option<&[u8]>,
    ) -> (OpSummary, Vec<OpMsg>, PathBuf, PathBuf, tempfile::TempDir) {
        transferir_verificando_con(
            kind_move,
            verify,
            sabotaje,
            otro_volumen,
            destino_previo,
            false,
        )
    }

    /// Como [`transferir_verificando`], con la opción de marcar el origen como de solo lectura
    /// (la copia hereda el atributo en Windows).
    fn transferir_verificando_con(
        kind_move: bool,
        verify: bool,
        sabotaje: Sabotaje,
        otro_volumen: bool,
        destino_previo: Option<&[u8]>,
        origen_solo_lectura: bool,
    ) -> (OpSummary, Vec<OpMsg>, PathBuf, PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("grande.bin");
        let dest_dir = dir.path().join("dest");
        // Más de un bloque (256 KiB) para recorrer varios ciclos de lectura.
        let payload: Vec<u8> = (0..600 * 1024).map(|i| (i % 251) as u8).collect();
        fs::write(&source, &payload).unwrap();
        if origen_solo_lectura {
            let mut permissions = fs::metadata(&source).unwrap().permissions();
            permissions.set_readonly(true);
            fs::set_permissions(&source, permissions).unwrap();
        }
        fs::create_dir(&dest_dir).unwrap();
        let dest = dest_dir.join("grande.bin");
        let mut request = super::super::transfer(kind_move, vec![source.clone()], dest_dir);
        if let Some(previo) = destino_previo {
            fs::write(&dest, previo).unwrap();
            request.conflict = ConflictPolicy::Overwrite;
        }
        let mut plan = plan(&request).unwrap();
        plan.verify_after_copy = verify;
        let token = CancellationToken::new();
        let (tx, rx) = mpsc::channel();
        let (_conflict_tx, conflict_rx) = mpsc::channel();
        let summary = run_plan_with_no_replace_rename(
            &plan,
            &request.kind,
            request.conflict,
            &token,
            &tx,
            &conflict_rx,
            None,
            &Saboteador {
                sabotaje,
                otro_volumen,
            },
        );
        drop(tx);
        (summary, rx.try_iter().collect(), source, dest, dir)
    }

    #[test]
    fn verificar_copia_identica_pasa_y_reporta_fase_verificando() {
        let (summary, msgs, source, dest, _dir) =
            transferir_verificando(false, true, Sabotaje::Ninguno, false, None);
        assert_eq!(summary.count_done(), 1);
        assert_eq!(summary.count_failed(), 0);
        assert_eq!(fs::read(&source).unwrap(), fs::read(&dest).unwrap());
        assert!(
            msgs.iter()
                .any(|m| matches!(m, OpMsg::Progress(p) if p.verifying)),
            "debe haber progreso de la fase de verificación"
        );
    }

    #[test]
    fn verificar_detecta_destino_alterado_y_borra_el_que_creo() {
        let (summary, _msgs, source, dest, _dir) =
            transferir_verificando(false, true, Sabotaje::AlterarDestino, false, None);
        assert_eq!(summary.count_done(), 0);
        assert_eq!(summary.count_failed(), 1);
        let OpOutcome::Failed(reason) = &summary.items[0].outcome else {
            panic!("se esperaba un fallo: {:?}", summary.items[0].outcome);
        };
        assert!(
            matches!(
                super::super::parse_failure(reason),
                Some(super::super::OpFailure::VerifyMismatch { .. })
            ),
            "motivo codificado: {reason}"
        );
        assert!(!dest.exists(), "el destino que creó la op se borra");
        assert!(source.exists(), "el origen no se toca");
        assert!(super::super::is_retryable_failure(reason));
    }

    #[test]
    #[allow(clippy::permissions_set_readonly_false)]
    fn verificar_borra_la_copia_dudosa_aunque_herede_solo_lectura() {
        let (summary, _msgs, source, dest, _dir) =
            transferir_verificando_con(false, true, Sabotaje::AlterarDestino, false, None, true);
        assert_eq!(summary.count_failed(), 1, "{:?}", summary.items);
        let OpOutcome::Failed(reason) = &summary.items[0].outcome else {
            panic!("se esperaba un fallo: {:?}", summary.items[0].outcome);
        };
        assert!(
            matches!(
                super::super::parse_failure(reason),
                Some(super::super::OpFailure::VerifyMismatch { .. })
            ),
            "motivo codificado: {reason}"
        );
        assert!(
            !dest.exists(),
            "la copia dudosa de solo lectura que creó la op se borra"
        );
        let mut permissions = fs::metadata(&source).unwrap().permissions();
        permissions.set_readonly(false);
        fs::set_permissions(&source, permissions).unwrap();
    }

    #[test]
    fn verificar_move_entre_volumenes_no_borra_el_origen_si_no_coincide() {
        let (summary, _msgs, source, dest, _dir) =
            transferir_verificando(true, true, Sabotaje::AlterarDestino, true, None);
        assert_eq!(summary.count_failed(), 1);
        assert!(source.exists(), "sin coincidencia no se borra el origen");
        assert!(!dest.exists());
        // Con la copia íntegra, el move sí retira el origen.
        let (summary, _msgs, source, dest, _dir) =
            transferir_verificando(true, true, Sabotaje::Ninguno, true, None);
        assert_eq!(summary.count_done(), 1);
        assert!(!source.exists());
        assert!(dest.exists());
    }

    #[test]
    fn verificar_con_destino_reemplazado_falla_pero_no_borra_el_destino() {
        let (summary, _msgs, source, dest, _dir) = transferir_verificando(
            false,
            true,
            Sabotaje::AlterarDestino,
            false,
            Some(b"contenido previo"),
        );
        assert_eq!(summary.count_failed(), 1);
        assert!(source.exists());
        // El reemplazo ya se publicó: el destino sigue ahí (la copia dudosa), documentado.
        assert!(dest.exists());
        let OpOutcome::Failed(reason) = &summary.items[0].outcome else {
            panic!("se esperaba un fallo");
        };
        assert!(matches!(
            super::super::parse_failure(reason),
            Some(super::super::OpFailure::VerifyMismatchReplaced { .. })
        ));
    }

    #[test]
    fn verificar_con_destino_ilegible_da_fallo_codificado_no_texto_crudo() {
        let (summary, _msgs, source, _dest, _dir) =
            transferir_verificando(false, true, Sabotaje::BorrarDestino, false, None);
        assert_eq!(summary.count_failed(), 1);
        let OpOutcome::Failed(reason) = &summary.items[0].outcome else {
            panic!("se esperaba un fallo");
        };
        assert!(
            matches!(
                super::super::parse_failure(reason),
                Some(super::super::OpFailure::VerifyUnreadable { .. })
            ),
            "{reason}"
        );
        assert!(source.exists());
    }

    #[test]
    fn verificar_move_cancelado_durante_la_verificacion_deja_el_origen() {
        let (summary, _msgs, source, dest, _dir) =
            transferir_verificando(true, true, Sabotaje::Cancelar, true, None);
        assert_eq!(summary.count_failed(), 0);
        assert!(source.exists(), "cancelado: el origen no se borra");
        assert!(!dest.exists(), "y no queda la copia");
    }

    #[test]
    fn verificar_cancelado_limpia_como_copia_cancelada() {
        let (summary, _msgs, source, dest, _dir) =
            transferir_verificando(false, true, Sabotaje::Cancelar, false, None);
        assert_eq!(summary.count_done(), 0);
        assert_eq!(summary.count_failed(), 0);
        assert_eq!(summary.count_skipped(), 1);
        assert!(!dest.exists(), "la copia cancelada no deja el destino");
        assert!(source.exists());
    }

    #[test]
    fn con_el_ajuste_apagado_no_se_relee_nada() {
        // Si se releyera, el destino alterado se detectaría; apagado, el paso termina Done.
        let (summary, msgs, _source, dest, _dir) =
            transferir_verificando(false, false, Sabotaje::AlterarDestino, false, None);
        assert_eq!(summary.count_done(), 1);
        assert!(dest.exists());
        assert!(
            !msgs
                .iter()
                .any(|m| matches!(m, OpMsg::Progress(p) if p.verifying)),
            "sin ajuste no hay fase de verificación"
        );
    }

    // Confirma la causa raíz del bug "pegar+sobrescribir copió solo unos MB de un archivo
    // grande": el camino Ask+Overwrite NO trunca. Copia un archivo MULTI-CHUNK (mayor que
    // BUF_SIZE) y verifica que el destino queda con TODOS los bytes. Si esto pasa, el motor
    // copia completo y el síntoma de "se detuvo en N MB" es de la UI (sin progreso visible
    // la copia en curso parece detenida) o de un cierre prematuro, no del motor.
    #[test]
    fn ask_overwrite_copia_archivo_grande_completo() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("big.bin");
        // 1 MiB = 4 chunks de 256 KiB + cambia el patrón por byte para detectar truncamiento.
        let size = 1024 * 1024;
        let payload: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        fs::write(&src, &payload).unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        // El destino YA existe (con otro contenido más corto) → fuerza el camino de conflicto.
        fs::write(dst.join("big.bin"), b"viejo-corto").unwrap();
        let req = super::super::transfer(false, vec![src], dst.clone());
        let (summary, conflicts) = run_ask(
            req,
            ConflictDecision {
                action: ConflictAction::Overwrite,
                apply_all: false,
            },
        );
        assert_eq!(conflicts, 1, "debió preguntar una vez");
        assert_eq!(summary.count_done(), 1, "debió completar la copia");
        let copied = fs::read(dst.join("big.bin")).unwrap();
        assert_eq!(copied.len(), size, "copió {} bytes de {size}", copied.len());
        assert_eq!(
            copied, payload,
            "el contenido copiado no coincide byte a byte"
        );
    }

    #[test]
    fn ask_skip_deja_el_existente() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"NUEVO").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        fs::write(dst.join("a.txt"), b"VIEJO").unwrap();
        let req = super::super::transfer(false, vec![src], dst.clone());
        let (summary, conflicts) = run_ask(
            req,
            ConflictDecision {
                action: ConflictAction::Skip,
                apply_all: false,
            },
        );
        assert_eq!(conflicts, 1);
        assert_eq!(summary.count_skipped(), 1);
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "VIEJO");
    }

    #[test]
    fn ask_rename_crea_copia() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"NUEVO").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        fs::write(dst.join("a.txt"), b"VIEJO").unwrap();
        let req = super::super::transfer(false, vec![src], dst.clone());
        let (summary, conflicts) = run_ask(
            req,
            ConflictDecision {
                action: ConflictAction::Rename,
                apply_all: false,
            },
        );
        assert_eq!(conflicts, 1);
        assert_eq!(summary.count_done(), 1);
        // El original intacto; la copia con sufijo " (2)".
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "VIEJO");
        assert_eq!(fs::read_to_string(dst.join("a (2).txt")).unwrap(), "NUEVO");
    }

    #[test]
    fn ask_rename_to_usa_el_nombre_elegido() {
        // BUG 1: "Renombrar" con nombre custom escribe en el nombre ELEGIDO (no en un sufijo
        // automático). El original queda intacto; el nuevo aparece con el nombre del usuario.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"NUEVO").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        fs::write(dst.join("a.txt"), b"VIEJO").unwrap();
        let req = super::super::transfer(false, vec![src], dst.clone());
        let (summary, conflicts) = run_ask(
            req,
            ConflictDecision {
                action: ConflictAction::RenameTo("elegido.txt".to_string()),
                apply_all: false,
            },
        );
        assert_eq!(conflicts, 1);
        assert_eq!(summary.count_done(), 1);
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "VIEJO");
        assert_eq!(
            fs::read_to_string(dst.join("elegido.txt")).unwrap(),
            "NUEVO"
        );
        // No debe haber creado el sufijo automático.
        assert!(!dst.join("a (2).txt").exists());
    }

    #[test]
    fn ask_rename_to_choca_aplica_dedup_como_salvaguarda() {
        // Si el nombre elegido TAMBIÉN existe, el motor NO pisa: desambigua con " (N)".
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"NUEVO").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        fs::write(dst.join("a.txt"), b"VIEJO").unwrap();
        // El nombre elegido ya está ocupado en el destino.
        fs::write(dst.join("ocupado.txt"), b"YA-ESTABA").unwrap();
        let req = super::super::transfer(false, vec![src], dst.clone());
        let (summary, conflicts) = run_ask(
            req,
            ConflictDecision {
                action: ConflictAction::RenameTo("ocupado.txt".to_string()),
                apply_all: false,
            },
        );
        assert_eq!(conflicts, 1);
        assert_eq!(summary.count_done(), 1);
        // El ocupado intacto; el nuevo desambiguado a "ocupado (2).txt".
        assert_eq!(
            fs::read_to_string(dst.join("ocupado.txt")).unwrap(),
            "YA-ESTABA"
        );
        assert_eq!(
            fs::read_to_string(dst.join("ocupado (2).txt")).unwrap(),
            "NUEVO"
        );
    }

    #[test]
    fn ask_rename_to_respeta_el_move() {
        // RenameTo en un MOVER: el origen se borra (es mover) y el destino lleva el nombre nuevo.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"NUEVO").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        fs::write(dst.join("a.txt"), b"VIEJO").unwrap();
        // is_move = true.
        let req = super::super::transfer(true, vec![src.clone()], dst.clone());
        let (summary, conflicts) = run_ask(
            req,
            ConflictDecision {
                action: ConflictAction::RenameTo("movido.txt".to_string()),
                apply_all: false,
            },
        );
        assert_eq!(conflicts, 1);
        assert_eq!(summary.count_done(), 1);
        assert_eq!(fs::read_to_string(dst.join("movido.txt")).unwrap(), "NUEVO");
        // El existente quedó intacto y el ORIGEN se borró (era mover).
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "VIEJO");
        assert!(!src.exists(), "el origen debe borrarse en un mover");
    }

    #[test]
    fn apply_all_no_vuelve_a_preguntar() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, b"NA").unwrap();
        fs::write(&b, b"NB").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        fs::write(dst.join("a.txt"), b"VA").unwrap();
        fs::write(dst.join("b.txt"), b"VB").unwrap();
        let req = super::super::transfer(false, vec![a, b], dst.clone());
        let (summary, conflicts) = run_ask(
            req,
            ConflictDecision {
                action: ConflictAction::Overwrite,
                apply_all: true,
            },
        );
        // Dos choques pero "aplicar a todos" → un solo Conflict emitido.
        assert_eq!(conflicts, 1, "con apply_all solo se pregunta una vez");
        assert_eq!(summary.count_done(), 2);
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "NA");
        assert_eq!(fs::read_to_string(dst.join("b.txt")).unwrap(), "NB");
    }

    #[test]
    fn ask_rename_existing_aparta_el_viejo_y_entra_el_nuevo() {
        // "Renombrar antiguo": el EXISTENTE se aparta a "a (2).txt" y el NUEVO entra como "a.txt".
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"NUEVO").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        fs::write(dst.join("a.txt"), b"VIEJO").unwrap();
        let req = super::super::transfer(false, vec![src], dst.clone());
        let (summary, conflicts) = run_ask(
            req,
            ConflictDecision {
                action: ConflictAction::RenameExisting,
                apply_all: false,
            },
        );
        assert_eq!(conflicts, 1);
        assert_eq!(summary.count_done(), 1);
        // El nuevo entró con el nombre original; el viejo quedó apartado con sufijo.
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "NUEVO");
        assert_eq!(fs::read_to_string(dst.join("a (2).txt")).unwrap(), "VIEJO");
    }

    #[test]
    fn ask_rename_existing_no_pisa_un_destino_de_respaldo_que_aparece_en_la_carrera() {
        struct BackupDestinationAppears;
        impl NoReplaceRename for BackupDestinationAppears {
            fn rename_noreplace(&self, _from: &Path, to: &Path) -> std::io::Result<()> {
                fs::write(to, b"EXTERNO").unwrap();
                Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "el nombre de respaldo se ocupó durante el rename",
                ))
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"NUEVO").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        let existing = dst.join("a.txt");
        let backup = dst.join("a (2).txt");
        fs::write(&existing, b"VIEJO").unwrap();
        let req = super::super::transfer(false, vec![src.clone()], dst);
        let p = plan(&req).unwrap();
        let token = CancellationToken::new();
        let (tx, rx) = mpsc::channel::<OpMsg>();
        let (ctx, crx) = mpsc::channel::<ConflictDecision>();
        let responder = std::thread::spawn(move || {
            while let Ok(msg) = rx.recv() {
                if matches!(msg, OpMsg::Conflict(_)) {
                    let _ = ctx.send(ConflictDecision {
                        action: ConflictAction::RenameExisting,
                        apply_all: false,
                    });
                }
            }
        });

        let summary = run_plan_with_no_replace_rename(
            &p,
            &req.kind,
            ConflictPolicy::Ask,
            &token,
            &tx,
            &crx,
            None,
            &BackupDestinationAppears,
        );
        drop(tx);
        responder.join().unwrap();

        assert_eq!(summary.count_failed(), 1);
        assert_eq!(fs::read(&src).unwrap(), b"NUEVO");
        assert_eq!(fs::read(&existing).unwrap(), b"VIEJO");
        assert_eq!(fs::read(&backup).unwrap(), b"EXTERNO");
    }

    #[test]
    fn ask_skip_identical_salta_los_iguales() {
        // "Saltar idénticos": el existente y el entrante son IGUALES (mismo tamaño y mtime) → se
        // salta sin recopiar (el existente queda intacto).
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"mismo").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        let existing = dst.join("a.txt");
        fs::write(&existing, b"mismo").unwrap();
        // Igualar el mtime para que `are_identical` los considere idénticos.
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&src)
            .unwrap()
            .set_modified(t)
            .unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&existing)
            .unwrap()
            .set_modified(t)
            .unwrap();
        let req = super::super::transfer(false, vec![src], dst.clone());
        let (summary, conflicts) = run_ask(
            req,
            ConflictDecision {
                action: ConflictAction::SkipIdentical,
                apply_all: false,
            },
        );
        assert_eq!(conflicts, 1, "preguntó una vez");
        assert_eq!(summary.count_skipped(), 1, "idénticos → saltado");
    }

    #[test]
    fn skip_identical_suelto_sobre_distintos_repregunta_no_sobrescribe() {
        // "Saltar idénticos" elegido SUELTO (sin aplicar-a-todos) sobre un par que DIFIERE NO debe
        // sobrescribir en silencio (la palabra es "saltar"): debe volver a preguntar para que el
        // usuario decida de verdad. El test responde el primer prompt con SkipIdentical y el segundo
        // con Skip → el destino queda INTACTO (no pisado). Esperado: 2 prompts, destino sin cambiar.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"origen-distinto").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        let existing = dst.join("a.txt");
        fs::write(&existing, b"destino-original").unwrap();
        // mtime distinto a propósito (no igualamos) → are_identical = false.

        let req = super::super::transfer(false, vec![src], dst.clone());
        let p = plan(&req).unwrap();
        let token = CancellationToken::new();
        let (tx, rx) = mpsc::channel::<OpMsg>();
        let (ctx, crx) = mpsc::channel::<ConflictDecision>();
        let prompts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let prompts2 = prompts.clone();
        // 1er prompt: SkipIdentical (suelto). Como difieren, el motor RE-pregunta. 2º prompt: Skip.
        let resp = std::thread::spawn(move || {
            let mut first = true;
            while let Ok(msg) = rx.recv() {
                if let OpMsg::Conflict(_) = msg {
                    prompts2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let action = if first {
                        first = false;
                        ConflictAction::SkipIdentical
                    } else {
                        ConflictAction::Skip
                    };
                    let _ = ctx.send(ConflictDecision {
                        action,
                        apply_all: false,
                    });
                }
            }
        });
        let summary = run_plan(&p, &req.kind, ConflictPolicy::Ask, &token, &tx, &crx, None);
        drop(tx);
        let _ = resp.join();

        assert_eq!(
            prompts.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "difieren → SkipIdentical suelto vuelve a preguntar (2 prompts)"
        );
        assert_eq!(
            fs::read_to_string(&existing).unwrap(),
            "destino-original",
            "el destino NO se sobrescribió: 'saltar idénticos' jamás pisa sin confirmar"
        );
        assert_eq!(summary.count_skipped(), 1);
    }

    #[test]
    fn skip_identical_apply_all_salta_iguales_y_repregunta_distintos() {
        // Política "saltar idénticos" con aplicar-a-todos: dos choques, uno IDÉNTICO (se salta sin
        // re-preguntar) y otro DISTINTO (se vuelve a preguntar). El test responde el segundo prompt
        // con Overwrite. Esperado: 2 prompts (el inicial que activa la política + el del distinto),
        // el idéntico saltado, el distinto sobrescrito.
        let dir = tempfile::tempdir().unwrap();
        // "ig.txt" idéntico en ambos lados; "di.txt" distinto.
        let ig_src = dir.path().join("ig.txt");
        let di_src = dir.path().join("di.txt");
        fs::write(&ig_src, b"igual").unwrap();
        fs::write(&di_src, b"origen-nuevo").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        fs::write(dst.join("ig.txt"), b"igual").unwrap();
        fs::write(dst.join("di.txt"), b"destino-viejo").unwrap();
        // Igualar mtime SOLO del par idéntico.
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        for p in [ig_src.clone(), dst.join("ig.txt")] {
            std::fs::OpenOptions::new()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }

        // Orden de los orígenes: el plan los procesa en el orden dado. Ponemos el idéntico PRIMERO
        // para que active la política, y el distinto después.
        let req = super::super::transfer(false, vec![ig_src, di_src], dst.clone());
        let p = plan(&req).unwrap();
        let token = CancellationToken::new();
        let (tx, rx) = mpsc::channel::<OpMsg>();
        let (ctx, crx) = mpsc::channel::<ConflictDecision>();
        let prompts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let prompts2 = prompts.clone();
        // Primer prompt: SkipIdentical + aplicar a todos (activa la política). Siguientes: Overwrite.
        let resp = std::thread::spawn(move || {
            let mut first = true;
            while let Ok(msg) = rx.recv() {
                if let OpMsg::Conflict(_) = msg {
                    prompts2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let action = if first {
                        first = false;
                        ConflictDecision {
                            action: ConflictAction::SkipIdentical,
                            apply_all: true,
                        }
                    } else {
                        ConflictDecision {
                            action: ConflictAction::Overwrite,
                            apply_all: false,
                        }
                    };
                    let _ = ctx.send(action);
                }
            }
        });
        let summary = run_plan(&p, &req.kind, ConflictPolicy::Ask, &token, &tx, &crx, None);
        drop(tx);
        let _ = resp.join();
        let n = prompts.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            n, 2,
            "el idéntico se saltó solo; el distinto volvió a preguntar (2 prompts)"
        );
        // El idéntico quedó intacto (skip), el distinto fue sobrescrito por el origen.
        assert_eq!(fs::read_to_string(dst.join("ig.txt")).unwrap(), "igual");
        assert_eq!(
            fs::read_to_string(dst.join("di.txt")).unwrap(),
            "origen-nuevo"
        );
        assert_eq!(summary.count_skipped(), 1);
        assert_eq!(summary.count_done(), 1);
    }

    #[test]
    fn cancelar_durante_espera_aborta() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"NUEVO").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        fs::write(dst.join("a.txt"), b"VIEJO").unwrap();
        let req = super::super::transfer(false, vec![src], dst.clone());
        let p = plan(&req).unwrap();
        let token = CancellationToken::new();
        let (tx, rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        let token2 = token.clone();
        // Cuando llegue el Conflict, NO responder: cancelar el token.
        let resp = std::thread::spawn(move || {
            while let Ok(msg) = rx.recv() {
                if let OpMsg::Conflict(_) = msg {
                    token2.cancel();
                }
            }
        });
        let summary = run_plan(&p, &req.kind, ConflictPolicy::Ask, &token, &tx, &crx, None);
        drop(tx);
        let _ = resp.join();
        // El item quedó Skipped (no se copió) y el existente intacto.
        assert_eq!(summary.count_done(), 0);
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "VIEJO");
    }

    // ── Lote B: qué hizo el motor con cada destino ──────────────────────────────────────────

    fn run_req(req: &OpRequest, plan: &OpPlan) -> OpSummary {
        let (tx, _rx) = mpsc::channel::<OpMsg>();
        let (_ctx, crx) = mpsc::channel::<ConflictDecision>();
        run_plan(
            plan,
            &req.kind,
            req.conflict,
            &CancellationToken::new(),
            &tx,
            &crx,
            None,
        )
    }

    fn item<'a>(summary: &'a OpSummary, dest: &Path) -> &'a OpItem {
        summary
            .items
            .iter()
            .find(|item| item.dest == dest)
            .unwrap_or_else(|| panic!("sin ítem para {}: {summary:?}", dest.display()))
    }

    #[test]
    fn copia_fusionada_marca_reutilizada_la_carpeta_que_ya_existia() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src").join("carpeta");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"nuevo").unwrap();
        let dest = dir.path().join("dest");
        fs::create_dir_all(dest.join("carpeta")).unwrap();
        let req = OpRequest {
            kind: OpKind::Copy,
            sources: vec![src],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        };
        let summary = run_req(&req, &plan(&req).unwrap());
        let root = item(&summary, &dest.join("carpeta"));
        assert_eq!((root.dest_state, root.is_dir), (DestState::Reused, true));
        let sub = item(&summary, &dest.join("carpeta").join("sub"));
        assert_eq!((sub.dest_state, sub.is_dir), (DestState::Created, true));
        assert_eq!(sub.dest_fingerprint, None, "las carpetas no llevan huella");
        let file = item(&summary, &dest.join("carpeta").join("a.txt"));
        assert_eq!((file.dest_state, file.is_dir), (DestState::Created, false));
        assert_eq!(
            file.dest_fingerprint,
            super::super::DestFingerprint::read(&dest.join("carpeta").join("a.txt")).unwrap()
        );
        assert!(file.dest_fingerprint.is_some());
    }

    #[test]
    fn move_por_pasos_distingue_carpetas_creadas_de_las_reutilizadas() {
        // En Move la carpeta va después de su contenido: sus hijos ya la crearon como carpeta
        // padre, y aun así es de esta op.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir_all(src.join("nueva").join("hondo")).unwrap();
        fs::create_dir_all(src.join("previa")).unwrap();
        fs::write(src.join("nueva").join("hondo").join("a.txt"), b"a").unwrap();
        fs::write(src.join("previa").join("b.txt"), b"b").unwrap();
        let dest = dir.path().join("dest");
        fs::create_dir_all(dest.join("previa")).unwrap();
        let req = OpRequest {
            kind: OpKind::Move,
            sources: vec![src.join("nueva"), src.join("previa")],
            dest_dir: Some(dest.clone()),
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        };
        let mut steps = plan(&req).unwrap();
        steps.allow_directory_rename = false;
        let summary = run_req(&req, &steps);
        assert_eq!(summary.count_failed(), 0, "{summary:?}");
        for created in [dest.join("nueva"), dest.join("nueva").join("hondo")] {
            assert_eq!(item(&summary, &created).dest_state, DestState::Created);
        }
        assert_eq!(
            item(&summary, &dest.join("previa")).dest_state,
            DestState::Reused
        );
        let moved = item(&summary, &dest.join("previa").join("b.txt"));
        assert!(moved.dest_fingerprint.is_some());
    }

    #[test]
    fn sobrescribir_marca_reemplazado_y_renombrar_el_nuevo_marca_creado() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"nuevo").unwrap();
        let dest = dir.path().join("dest");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("a.txt"), b"viejo").unwrap();
        for (conflict, state, target) in [
            (
                ConflictPolicy::Rename,
                DestState::Created,
                dest.join("a (2).txt"),
            ),
            (
                ConflictPolicy::Overwrite,
                DestState::Replaced,
                dest.join("a.txt"),
            ),
        ] {
            let req = OpRequest {
                kind: OpKind::Copy,
                sources: vec![src.clone()],
                dest_dir: Some(dest.clone()),
                conflict,
                guards: Vec::new(),
            };
            let summary = run_req(&req, &plan(&req).unwrap());
            let done = item(&summary, &target);
            assert_eq!(done.outcome, OpOutcome::Done);
            assert_eq!(done.dest_state, state, "{conflict:?}");
        }
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"nuevo");
    }

    #[test]
    fn crear_carpeta_existente_termina_bien_pero_reutilizada() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("x")).unwrap();
        for (name, state) in [("x", DestState::Reused), ("y/z", DestState::Created)] {
            let req = OpRequest {
                kind: OpKind::CreateDir { name: name.into() },
                sources: Vec::new(),
                dest_dir: Some(dir.path().to_path_buf()),
                conflict: ConflictPolicy::Ask,
                guards: Vec::new(),
            };
            let summary = run_req(&req, &plan(&req).unwrap());
            assert_eq!(summary.items[0].outcome, OpOutcome::Done);
            assert_eq!(summary.items[0].dest_state, state, "{name}");
            assert!(summary.items[0].is_dir);
        }
        assert!(dir.path().join("y").join("z").is_dir());
    }

    #[test]
    fn quitar_carpetas_vacias_solo_quita_las_vacias() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("a").join("vacia")).unwrap();
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("b").join("mio.txt"), b"del usuario").unwrap();
        fs::write(root.join("archivo"), b"no es carpeta").unwrap();
        let req = OpRequest {
            kind: OpKind::RemoveEmptyDirs,
            sources: vec![
                root.join("a").join("vacia"),
                root.join("a"),
                root.join("b"),
                root.join("archivo"),
                root.join("no-existe"),
            ],
            dest_dir: None,
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        };
        let summary = run_req(&req, &plan(&req).unwrap());
        let outcomes: Vec<_> = summary.items.iter().map(|i| i.outcome.clone()).collect();
        assert_eq!(
            outcomes,
            vec![
                OpOutcome::Done,
                OpOutcome::Done,
                OpOutcome::Skipped,
                OpOutcome::Skipped,
                OpOutcome::Skipped
            ]
        );
        assert!(!root.join("a").exists());
        assert_eq!(
            fs::read(root.join("b").join("mio.txt")).unwrap(),
            b"del usuario"
        );
        assert_eq!(fs::read(root.join("archivo")).unwrap(), b"no es carpeta");
    }

    #[test]
    fn quitar_carpetas_vacias_no_entra_ni_borra_un_enlace() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("objetivo");
        fs::create_dir(&target).unwrap();
        let link = dir.path().join("enlace");
        if !super::super::make_junction(&link, &target) {
            return;
        }
        let req = OpRequest {
            kind: OpKind::RemoveEmptyDirs,
            sources: vec![link.clone()],
            dest_dir: None,
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        };
        let summary = run_req(&req, &plan(&req).unwrap());
        assert_eq!(summary.items[0].outcome, OpOutcome::Skipped);
        assert!(fs::symlink_metadata(&link).is_ok() && target.is_dir());
        let _ = fs::remove_dir(&link);
    }

    #[test]
    fn quitar_carpetas_vacias_no_borra_una_carpeta_con_un_archivo_oculto() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("con_oculto");
        fs::create_dir(&folder).unwrap();
        let hidden = folder.join(".oculto");
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .attributes(FILE_ATTRIBUTE_HIDDEN)
                .open(&hidden)
                .unwrap();
        }
        #[cfg(not(windows))]
        fs::write(&hidden, b"").unwrap();
        let req = OpRequest {
            kind: OpKind::RemoveEmptyDirs,
            sources: vec![folder.clone()],
            dest_dir: None,
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        };
        let summary = run_req(&req, &plan(&req).unwrap());
        assert_eq!(summary.items[0].outcome, OpOutcome::Skipped);
        assert!(hidden.exists());
    }

    #[test]
    fn carpeta_padre_asegurada_no_se_vuelve_a_consultar_en_la_misma_ejecucion() {
        let dir = tempfile::tempdir().unwrap();
        let mut dirs = CreatedDirs::default();
        let parent = dir.path().join("nueva").join("sub");
        create_dir_all_tracked(&parent, &mut dirs).unwrap();
        assert_eq!(dirs.paths, vec![dir.path().join("nueva"), parent.clone()]);
        // Si se consultara de nuevo, vería que ya no existe y la recrearía.
        fs::remove_dir(&parent).unwrap();
        create_dir_all_tracked(&parent, &mut dirs).unwrap();
        assert!(!parent.exists(), "segunda llamada sin E/S");
        // Una carpeta que ya existía no se anota como creada.
        let mut fresh = CreatedDirs::default();
        create_dir_all_tracked(dir.path(), &mut fresh).unwrap();
        assert!(fresh.paths.is_empty());
    }

    #[test]
    fn fallar_si_ocupado_nunca_reemplaza_y_dice_por_que() {
        // La política de Deshacer: un destino ocupado no se pisa ni se omite en silencio.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"vuelve").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        fs::write(dst.join("a.txt"), b"ocupante").unwrap();
        let mut req = super::super::transfer(true, vec![src.clone()], dst.clone());
        req.conflict = ConflictPolicy::FailIfOccupied;
        let summary = run_req(&req, &plan(&req).unwrap());
        let OpOutcome::Failed(detail) = &summary.items[0].outcome else {
            panic!("{summary:?}");
        };
        assert!(
            matches!(
                super::super::parse_failure(detail),
                Some(super::super::OpFailure::DestinationOccupied { .. })
            ),
            "{detail}"
        );
        assert_eq!(fs::read(dst.join("a.txt")).unwrap(), b"ocupante");
        assert_eq!(fs::read(&src).unwrap(), b"vuelve");
    }

    #[test]
    fn una_carpeta_que_vuelve_no_se_mezcla_con_otra_que_ocupo_su_ruta() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("panel").join("fotos");
        fs::create_dir_all(from.join("viaje")).unwrap();
        fs::write(from.join("a.jpg"), b"a").unwrap();
        fs::write(from.join("viaje").join("b.jpg"), b"b").unwrap();
        let loose = dir.path().join("panel").join("suelto.txt");
        fs::write(&loose, b"s").unwrap();
        let mut req = super::super::transfer(
            true,
            vec![from.clone(), loose.clone()],
            dir.path().to_path_buf(),
        );
        req.conflict = ConflictPolicy::FailIfOccupied;
        // Con una huella en el pedido (el archivo suelto) y sin ella.
        for guarded in [true, false] {
            let expected = super::super::DestFingerprint::read(&loose)
                .unwrap()
                .unwrap();
            req.guards = if guarded {
                vec![(loose.clone(), expected)]
            } else {
                Vec::new()
            };
            let stale = plan(&req).unwrap();
            // Después de planificar, otra persona crea una carpeta en la ruta original.
            let occupied = dir.path().join("fotos");
            fs::create_dir_all(&occupied).unwrap();
            fs::write(occupied.join("ajeno.txt"), b"ajeno").unwrap();
            let summary = run_req(&req, &stale);
            assert_eq!(
                summary.items.len(),
                2,
                "un ítem por la carpeta: {summary:?}"
            );
            let folder = summary.items.iter().find(|item| item.is_dir).unwrap();
            assert_eq!(folder.src.as_deref(), Some(from.as_path()));
            assert!(
                matches!(&folder.outcome, OpOutcome::Failed(detail) if matches!(
                    super::super::parse_failure(detail),
                    Some(super::super::OpFailure::DestinationOccupied { .. })
                )),
                "{summary:?}"
            );
            assert_eq!(fs::read_dir(&occupied).unwrap().count(), 1, "sin mezclar");
            assert_eq!(fs::read(from.join("viaje").join("b.jpg")).unwrap(), b"b");
            // Lo demás del pedido vuelve igual.
            assert!(!loose.exists() && dir.path().join("suelto.txt").exists());
            fs::rename(dir.path().join("suelto.txt"), &loose).unwrap();
            // Con la ruta libre, vuelve entera.
            fs::remove_dir_all(&occupied).unwrap();
            let summary = run_req(&req, &plan(&req).unwrap());
            assert_eq!(summary.count_failed(), 0, "{summary:?}");
            assert_eq!(
                fs::read(occupied.join("viaje").join("b.jpg")).unwrap(),
                b"b"
            );
            fs::rename(&occupied, &from).unwrap();
            fs::rename(dir.path().join("suelto.txt"), &loose).unwrap();
        }
    }

    #[test]
    fn fallar_si_ocupado_cuenta_un_enlace_colgante_como_ocupado() {
        // Un junction cuyo destino ya no existe: `exists()` dice que no (sigue el enlace), pero la
        // ruta está tomada. No se pisa y el motivo es «ocupada».
        let dir = tempfile::tempdir().unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        let target = dir.path().join("objetivo");
        fs::create_dir(&target).unwrap();
        if !super::super::make_junction(&dst.join("a.txt"), &target) {
            return;
        }
        fs::remove_dir(&target).unwrap();
        for kind_move in [true, false] {
            let src = dir.path().join("a.txt");
            fs::write(&src, b"vuelve").unwrap();
            let mut req = super::super::transfer(kind_move, vec![src.clone()], dst.clone());
            req.conflict = ConflictPolicy::FailIfOccupied;
            let summary = run_req(&req, &plan(&req).unwrap());
            let OpOutcome::Failed(detail) = &summary.items[0].outcome else {
                panic!("{summary:?}");
            };
            assert!(
                matches!(
                    super::super::parse_failure(detail),
                    Some(super::super::OpFailure::DestinationOccupied { .. })
                ),
                "{detail}"
            );
            assert_eq!(fs::read(&src).unwrap(), b"vuelve");
            assert!(fs::symlink_metadata(dst.join("a.txt")).is_ok());
        }
        let _ = fs::remove_dir(dst.join("a.txt"));
    }

    #[test]
    fn renombrar_hacia_un_nombre_ocupado_falla_con_motivo_codificado() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("a (1).txt");
        fs::write(&from, b"apartado").unwrap();
        fs::write(dir.path().join("a.txt"), b"ocupante").unwrap();
        let req = OpRequest {
            kind: OpKind::Rename {
                new_name: "a.txt".into(),
            },
            sources: vec![from.clone()],
            dest_dir: None,
            conflict: ConflictPolicy::FailIfOccupied,
            guards: Vec::new(),
        };
        let summary = run_req(&req, &plan(&req).unwrap());
        let OpOutcome::Failed(detail) = &summary.items[0].outcome else {
            panic!("{summary:?}");
        };
        assert!(
            matches!(
                super::super::parse_failure(detail),
                Some(super::super::OpFailure::DestinationOccupied { .. })
            ),
            "{detail}"
        );
        assert_eq!(fs::read(&from).unwrap(), b"apartado");
    }

    #[test]
    fn origen_protegido_que_ya_no_existe_se_omite_como_ausente() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"original").unwrap();
        let expected = super::super::DestFingerprint::read(&src).unwrap().unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        let mut req = super::super::transfer(true, vec![src.clone()], dst.clone());
        req.guards = vec![(src.clone(), expected)];
        let plan = plan(&req).unwrap();
        fs::remove_file(&src).unwrap();
        let summary = run_req(&req, &plan);
        assert_eq!(summary.items[0].outcome, OpOutcome::Skipped, "{summary:?}");
        assert!(matches!(
            super::super::parse_failure(summary.items[0].skip_reason.as_deref().unwrap()),
            Some(super::super::OpFailure::GoneSinceOperation { .. })
        ));
    }

    #[test]
    fn publicado_sin_huella_de_archivo_queda_no_verificable() {
        // Un ARCHIVO normal cuya huella no se puede leer (aquí desapareció justo después de
        // publicarse) queda no verificable: deshacer no actúa sin poder comprobar (fail-closed).
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("ya-no-esta.txt");
        assert_eq!(
            published_state(&OpKind::Copy, &gone),
            (None, true, false),
            "sin huella legible: no verificable"
        );
        // Un enlace movido o una carpeta renombrada llevan su propia clase de huella.
        let target = dir.path().join("objetivo");
        fs::create_dir(&target).unwrap();
        let (renamed, unreadable, is_dir) = published_state(
            &OpKind::Rename {
                new_name: "x".into(),
            },
            &target,
        );
        assert_eq!(
            renamed.map(|fingerprint| fingerprint.kind),
            Some(super::super::FingerprintKind::Dir)
        );
        assert!(!unreadable && is_dir);
        let link = dir.path().join("enlace");
        if !super::super::make_junction(&link, &target) {
            return;
        }
        let (moved, unreadable, is_dir) = published_state(&OpKind::Move, &link);
        assert_eq!(
            moved.map(|fingerprint| fingerprint.kind),
            Some(super::super::FingerprintKind::Link)
        );
        assert!(!unreadable && !is_dir);
        // Una copia puede recrear enlaces: también llevan su huella.
        assert_eq!(
            published_state(&OpKind::Copy, &link),
            published_state(&OpKind::Move, &link)
        );
        let _ = fs::remove_dir(&link);
    }

    #[test]
    fn con_huellas_un_origen_protegido_que_ahora_es_carpeta_no_se_mueve() {
        // Deshacer espera devolver un ARCHIVO; si en su lugar hay una carpeta, ni la carpeta ni
        // nada de su contenido se mueve (tampoco por el camino rápido de carpeta como unidad).
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"original").unwrap();
        let expected = super::super::DestFingerprint::read(&src).unwrap().unwrap();
        fs::remove_file(&src).unwrap();
        fs::create_dir(&src).unwrap();
        fs::write(src.join("del_usuario.txt"), b"mio").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        let mut req = super::super::transfer(true, vec![src.clone()], dst.clone());
        req.guards = vec![(src.clone(), expected)];
        let summary = run_req(&req, &plan(&req).unwrap());
        assert!(
            summary
                .items
                .iter()
                .all(|item| item.outcome == OpOutcome::Skipped && item.skip_reason.is_some()),
            "{summary:?}"
        );
        assert_eq!(fs::read(src.join("del_usuario.txt")).unwrap(), b"mio");
        assert!(!dst.join("a.txt").exists());
    }

    #[test]
    fn move_con_huella_esperada_omite_el_origen_que_cambio() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"original").unwrap();
        let dst = dir.path().join("dst");
        fs::create_dir(&dst).unwrap();
        let expected = super::super::DestFingerprint::read(&src).unwrap().unwrap();
        fs::write(&src, b"cambiado, otro tamano").unwrap();
        let mut req = super::super::transfer(true, vec![src.clone()], dst.clone());
        req.guards = vec![(src.clone(), expected)];
        let summary = run_req(&req, &plan(&req).unwrap());
        assert_eq!(summary.items[0].outcome, OpOutcome::Skipped, "{summary:?}");
        assert!(summary.items[0].skip_reason.is_some());
        assert!(src.exists() && !dst.join("a.txt").exists());

        // Con la huella actual, se mueve normalmente.
        let current = super::super::DestFingerprint::read(&src).unwrap().unwrap();
        req.guards = vec![(src.clone(), current)];
        let summary = run_req(&req, &plan(&req).unwrap());
        assert_eq!(summary.items[0].outcome, OpOutcome::Done, "{summary:?}");
        assert!(dst.join("a.txt").exists());
    }
}
