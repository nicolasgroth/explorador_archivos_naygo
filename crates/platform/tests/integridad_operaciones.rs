// Naygo — regresiones de copia, recuperación y sincronización en Windows
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Regresiones de integridad propuestas en la revisión externa de 2026-12-13.
//! Cada caso usa un TempDir independiente. Solo se ejecutan creaciones y
//! copias dentro de ese árbol. Nunca se ejecutan órdenes de Papelera.
//! Las aserciones expresan el comportamiento deseado al proteger datos ajenos.
//!
//! Los casos de Deshacer se apoyan en lo que registra el motor desde el lote B: qué rutas se
//! crearon, reutilizaron o reemplazaron, y la huella de cada archivo publicado.

#![cfg(windows)]

use naygo_core::ops::{
    apply_folder_decision, engine,
    journal::{self, JournalWriter, OpJournal},
    plan, undo, ConflictPolicy, FolderDecision, OpKind, OpPlan, OpRequest, OpSummary,
};
use naygo_core::sync_plan::{plan_sync, SyncAction, SyncMode, SyncOptions};
use naygo_core::CancellationToken;
use naygo_platform::move_rename::PlatformNoReplaceRename;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
};

fn copy_request(source: &Path, destination: &Path) -> OpRequest {
    OpRequest {
        kind: OpKind::Copy,
        sources: vec![source.to_path_buf()],
        dest_dir: Some(destination.to_path_buf()),
        conflict: ConflictPolicy::Overwrite,
        guards: Vec::new(),
    }
}

fn execute_in_fixture(
    req: &OpRequest,
    plan: &OpPlan,
    journal: Option<&mut JournalWriter>,
) -> OpSummary {
    assert!(matches!(req.kind, OpKind::Copy | OpKind::CreateDir { .. }));
    let (progress, _messages) = mpsc::channel();
    let (sender, conflicts) = mpsc::channel();
    drop(sender);
    engine::run_plan_with_no_replace_rename(
        plan,
        &req.kind,
        req.conflict,
        &CancellationToken::new(),
        &progress,
        &conflicts,
        journal,
        &PlatformNoReplaceRename,
    )
}

// Observamos lo que Ctrl+Z podría enviar a la Papelera. Nunca lo ejecutamos: de los pedidos de
// Papelera del deshacer se toma lo que el worker mandaría tras recomprobar cada huella (sólo
// lee el disco). Un `Delete` normal también cuenta, por si un deshacer volviera a pedirlo.
fn trash_targets(req: &OpRequest, result: &OpSummary) -> Vec<PathBuf> {
    let actions = undo::build_undo(req, result).unwrap_or_default();
    if undo::validate(&actions).is_err() {
        return Vec::new();
    }
    undo::to_requests(&actions)
        .into_iter()
        .flatten()
        .flat_map(|item| match &item.kind {
            OpKind::TrashIfUnchanged { targets } => undo::resolve_guarded_trash(targets).paths,
            OpKind::Delete { .. } => item.sources.clone(),
            _ => Vec::new(),
        })
        .collect()
}

// Objetivos CRUDOS que el deshacer pediría a la Papelera, antes de cualquier recomprobación
// contra el disco: lo protegido debe estarlo ya en el pedido (por no figurar o por llevar huella).
fn raw_trash_targets(req: &OpRequest, result: &OpSummary) -> Vec<undo::TrashTarget> {
    let actions = undo::build_undo(req, result).unwrap_or_default();
    undo::to_requests(&actions)
        .into_iter()
        .flatten()
        .flat_map(|item| match item.kind {
            OpKind::TrashIfUnchanged { targets } => targets,
            _ => Vec::new(),
        })
        .collect()
}

fn prepare_folders(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let source = root.join("source").join("items");
    let destination = root.join("destination");
    let existing = destination.join("items");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&existing).unwrap();
    fs::write(source.join("new.txt"), b"new").unwrap();
    fs::write(existing.join("previous.txt"), b"previous").unwrap();
    (source, destination, existing)
}

#[test]
fn fresh_file_can_be_undone() {
    let dir = tempfile::tempdir().unwrap();
    let (source, destination, _) = prepare_folders(dir.path());
    let req = copy_request(&source.join("new.txt"), &destination);
    let result = execute_in_fixture(&req, &plan(&req).unwrap(), None);
    assert_eq!(result.count_done(), 1);
    assert_eq!(
        trash_targets(&req, &result),
        vec![destination.join("new.txt")]
    );
}

#[test]
fn undo_merge_keeps_existing_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (source, destination, existing) = prepare_folders(dir.path());
    let req = copy_request(&source, &destination);
    let mut steps = plan(&req).unwrap();
    apply_folder_decision(&mut steps, &existing, FolderDecision::Merge);
    let result = execute_in_fixture(&req, &steps, None);
    assert_eq!(result.count_failed(), 0);
    assert_eq!(fs::read(existing.join("new.txt")).unwrap(), b"new");
    let targets = trash_targets(&req, &result);
    assert!(
        !targets.contains(&existing),
        "Existing folder selected for trash"
    );
    assert!(!targets.contains(&existing.join("previous.txt")));
    let raw = raw_trash_targets(&req, &result);
    assert_eq!(
        raw.iter()
            .map(|t| t.path().to_path_buf())
            .collect::<Vec<_>>(),
        vec![existing.join("new.txt")],
        "sólo lo copiado, nunca la carpeta reutilizada: {raw:?}"
    );
    assert!(matches!(
        &raw[0],
        undo::TrashTarget::File {
            expected: Some(_),
            ..
        }
    ));
}

#[test]
fn undo_mkdir_does_not_trash_existing_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (_, destination, existing) = prepare_folders(dir.path());
    let req = OpRequest {
        kind: OpKind::CreateDir {
            name: "items".into(),
        },
        sources: Vec::new(),
        dest_dir: Some(destination),
        conflict: ConflictPolicy::Ask,
        guards: Vec::new(),
    };
    let Ok(steps) = plan(&req) else { return };
    let result = execute_in_fixture(&req, &steps, None);
    assert!(!trash_targets(&req, &result).contains(&existing));
    assert!(
        raw_trash_targets(&req, &result).is_empty(),
        "una carpeta que ya existía no se pide a la Papelera"
    );
}

#[test]
fn undo_preserves_replacement_at_same_path() {
    let dir = tempfile::tempdir().unwrap();
    let (source, destination, _) = prepare_folders(dir.path());
    let req = copy_request(&source.join("new.txt"), &destination);
    let result = execute_in_fixture(&req, &plan(&req).unwrap(), None);
    assert_eq!(result.count_done(), 1);
    let target = destination.join("new.txt");
    fs::rename(&target, dir.path().join("saved.txt")).unwrap();
    fs::write(&target, b"another file").unwrap();
    assert!(!trash_targets(&req, &result).contains(&target));
    // El pedido crudo sí lo nombra, pero con la huella de lo publicado: lo protege la
    // recomprobación del worker, no la suerte.
    let raw = raw_trash_targets(&req, &result);
    assert_eq!(raw.len(), 1);
    assert!(matches!(
        &raw[0],
        undo::TrashTarget::File { path, expected: Some(_) } if *path == target
    ));
}

#[test]
fn resume_never_publishes_incomplete_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let (source, destination, existing) = prepare_folders(dir.path());
    let changed = source.join("version.txt");
    let previous = existing.join("version.txt");
    fs::write(&changed, b"v1").unwrap();
    fs::write(&previous, b"old destination").unwrap();
    let req = copy_request(&source, &destination);
    let mut steps = plan(&req).unwrap();
    apply_folder_decision(&mut steps, &existing, FolderDecision::Replace);
    let state = OpJournal::new("op-1".into(), req.kind.clone(), req.conflict, steps);
    let _writer = JournalWriter::new(dir.path(), state);
    fs::write(&changed, b"different size").unwrap();
    let saved = journal::scan(dir.path()).pop().unwrap();
    let pending = journal::resume_plan(&saved);
    if !pending.plan.steps.is_empty() {
        let next = OpJournal::new(saved.id, saved.kind, saved.conflict, pending.plan.clone());
        let mut writer = JournalWriter::new_without_wait(dir.path(), next);
        execute_in_fixture(&req, &pending.plan, Some(&mut writer));
    }
    assert_eq!(fs::read(&changed).unwrap(), b"different size");
    assert_eq!(
        fs::read(&previous).ok().as_deref(),
        Some(&b"old destination"[..])
    );
    assert!(!existing.join("new.txt").exists());
}

fn check_sync(mode: SyncMode, delete_extras: bool) {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("parent");
    let source = parent.join("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("a.txt"), b"content").unwrap();
    let (left, right) = match mode {
        SyncMode::LeftToRight => (&source, &parent),
        SyncMode::RightToLeft => (&parent, &source),
        SyncMode::Bidirectional => unreachable!(),
    };
    let options = SyncOptions {
        mode,
        delete_extras,
    };
    let Ok(plan) = plan_sync(left, right, options, &CancellationToken::new()) else {
        // Rechazar raíces solapadas antes de proponer acciones también es seguro.
        return;
    };
    let selected: Vec<_> = plan
        .items
        .iter()
        .map(|i| i.action != SyncAction::Conflict)
        .collect();
    let deleted = plan.delete_paths(&selected);
    assert!(
        !deleted
            .iter()
            .any(|path| source.starts_with(path) || path.starts_with(&source)),
        "Selected the source tree for deletion"
    );
}

#[test]
fn sync_without_delete_extras_preserves_source() {
    check_sync(SyncMode::LeftToRight, false);
}

#[test]
fn sync_left_to_right_preserves_nested_source() {
    check_sync(SyncMode::LeftToRight, true);
}

#[test]
fn sync_right_to_left_preserves_nested_source() {
    check_sync(SyncMode::RightToLeft, true);
}

// Cancelar desde el primer aviso de progreso evita carreras con temporizadores.
// Los archivos son nuestros y solo existen en la carpeta temporal de la prueba.
fn check_extraction_cancel(preexisting: bool) {
    use naygo_core::archive_ops::{compress_zip, extract_zip, ArchiveError, ExtractConflict};

    let root = tempfile::tempdir().unwrap();
    let zip = root.path().join("example.zip");
    let input = root.path().join("document.bin");
    let output = root.path().join("output");
    fs::create_dir(&output).unwrap();
    let target = output.join("document.bin");
    fs::write(&input, vec![0x41; 256 * 1024]).unwrap();
    if preexisting {
        fs::write(&target, b"original").unwrap();
    }
    let token = CancellationToken::new();
    compress_zip(&[input], &zip, &mut |_, _| {}, &token).unwrap();
    let mut interrupted = false;
    let result = extract_zip(
        &zip,
        &output,
        &mut |_| ExtractConflict::Overwrite,
        &mut |done, total| {
            if done > 0 && done < total {
                interrupted = true;
                token.cancel();
            }
        },
        &token,
        &PlatformNoReplaceRename,
    );
    assert!(interrupted && matches!(result, Err(ArchiveError::Cancelled)));
    if preexisting {
        assert_eq!(fs::read(&target).ok().as_deref(), Some(&b"original"[..]));
    } else {
        assert!(!target.exists());
    }
}

#[test]
fn cancel_extract_new_file_removes_partial() {
    check_extraction_cancel(false);
}

#[test]
fn cancel_extract_overwrite_keeps_previous_bytes() {
    check_extraction_cancel(true);
}
