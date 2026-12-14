// Naygo — recuperación de operaciones interrumpidas dentro del controlador.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// El journal se consulta y procesa fuera de la UI. Este módulo conserva el
// diálogo de reanudación como única frontera con el controlador principal.

use super::*;

impl OpsCtrl {
    /// Al arrancar la app: si hay journals pendientes, abre el modal de retomar.
    pub fn scan_resume(&mut self) {
        if !self.journal_resume_enabled {
            return;
        }
        let pend = journal::scan(&self.config_dir);
        if !pend.is_empty() {
            self.pending_dialog = Some(OpDialog::Resume { items: pend });
        }
    }

    /// Retoma la operación journaleada `id`: replanifica los pasos pendientes y la lanza
    /// con un journal nuevo que reusa el id. Devuelve true si arrancó algo o si dejó en el
    /// historial el aviso de lo omitido (para que la UI muestre el panel de Operaciones).
    pub fn resume(&mut self, id: &str) -> bool {
        if !self.journal_resume_enabled {
            return false;
        }
        // Tomar el journal del modal (si está ahí) o del disco.
        let journal = match &self.pending_dialog {
            Some(OpDialog::Resume { items }) => items.iter().find(|j| j.id == id).cloned(),
            _ => None,
        }
        .or_else(|| {
            journal::scan(&self.config_dir)
                .into_iter()
                .find(|j| j.id == id)
        });
        let Some(journal) = journal else {
            return false;
        };
        let resume = journal::resume_plan(&journal);
        // Cuántos orígenes se omiten por haber cambiado/desaparecido o por pertenecer a un
        // reemplazo de carpeta que ya no se puede publicar completo (se reporta al usuario).
        let resume_skipped = resume.skipped_changed.len();
        if resume.plan.steps.is_empty() {
            // Nada que ejecutar: limpiar el journal.
            journal::remove(&self.config_dir, id);
            self.drop_resume_item(id);
            if resume_skipped == 0 {
                return false;
            }
            // Todo quedó omitido (p. ej. un reemplazo bloqueado): no lanzar nada, pero dejar en
            // el historial cuántos elementos no se procesaron en vez de descartarlos en silencio.
            self.push_resume_notice(journal.label(), resume_skipped);
            return true;
        }
        let label = journal.label();
        let token = CancellationToken::new();
        let (conflict_tx, conflict_rx) = std::sync::mpsc::channel::<ConflictDecision>();
        let writer = JournalWriter::new_without_wait(
            &self.config_dir,
            OpJournal::new(
                journal.id.clone(),
                journal.kind.clone(),
                journal.conflict,
                resume.plan.clone(),
            ),
        );
        let size_map = size_map_of(&resume.plan);
        let directory_sources = directory_sources_of(&resume.plan);
        let (rx, _h) = engine::spawn_with_no_replace_rename(
            resume.plan,
            journal.kind.clone(),
            journal.conflict,
            token.clone(),
            conflict_rx,
            Some(writer),
            std::sync::Arc::new(naygo_platform::move_rename::PlatformNoReplaceRename),
        );
        let op_id = self.alloc_op_id();
        self.active_ops.push(ActiveOp {
            id: op_id,
            rx: Some(rx),
            conflict_tx,
            token,
            label,
            progress: None,
            summary: None,
            started: true,
            pending: None,
            journal_id: Some(journal.id.clone()),
            request: None,
            awaiting_conflict: None,
            awaiting_folders: None,
            resume_skipped,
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
            size_map,
            directory_sources,
            type_count_cursor: 0,
            type_counts: (0, 0, 0),
            staging_guards: Vec::new(),
            finished: Default::default(),
        });
        self.drop_resume_item(id);
        true
    }

    /// Agrega al historial de Operaciones una op ya terminada, sin pasos, que solo informa los
    /// `skipped` elementos omitidos al retomar.
    fn push_resume_notice(&mut self, label: String, skipped: usize) {
        let (conflict_tx, _conflict_rx) = std::sync::mpsc::channel::<ConflictDecision>();
        let op_id = self.alloc_op_id();
        self.active_ops.push(ActiveOp {
            id: op_id,
            rx: None,
            conflict_tx,
            token: CancellationToken::new(),
            label,
            progress: None,
            summary: Some(OpSummary::default()),
            started: true,
            pending: None,
            journal_id: None,
            request: None,
            awaiting_conflict: None,
            awaiting_folders: None,
            resume_skipped: skipped,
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
            finished_epoch_secs: Some(now_epoch_secs()),
            size_map: HashMap::new(),
            directory_sources: Default::default(),
            type_count_cursor: 0,
            type_counts: (0, 0, 0),
            staging_guards: Vec::new(),
            finished: Default::default(),
        });
    }

    /// Descarta la operación journaleada `id` (borra el journal sin retomar).
    pub fn discard(&mut self, id: &str) {
        journal::remove(&self.config_dir, id);
        self.drop_resume_item(id);
    }

    /// Quita un ítem del modal Resume; si queda vacío, cierra el modal.
    fn drop_resume_item(&mut self, id: &str) {
        if let Some(OpDialog::Resume { items }) = &mut self.pending_dialog {
            items.retain(|j| j.id != id);
            if items.is_empty() {
                self.pending_dialog = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naygo_core::ops::{apply_folder_decision, FolderDecision};

    #[test]
    fn retomar_un_reemplazo_bloqueado_no_toca_el_destino_y_lo_informa() {
        // Copia con «Reemplazar» la carpeta `items` interrumpida antes de publicar; luego cambia
        // un origen. Retomar no debe publicar un árbol incompleto: el destino queda intacto y el
        // historial cuenta los elementos omitidos.
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("cfg");
        let source = tmp.path().join("source").join("items");
        let destination = tmp.path().join("destination");
        let existing = destination.join("items");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&existing).unwrap();
        std::fs::write(source.join("new.txt"), b"new").unwrap();
        std::fs::write(source.join("version.txt"), b"v1").unwrap();
        std::fs::write(existing.join("version.txt"), b"old destination").unwrap();
        let req = naygo_core::ops::transfer(false, vec![source.clone()], destination.clone());
        let mut plan = naygo_core::ops::plan(&req).unwrap();
        apply_folder_decision(&mut plan, &existing, FolderDecision::Replace);
        let j = OpJournal::new("op-bloq".into(), req.kind.clone(), req.conflict, plan);
        let _w = JournalWriter::new(&cfg, j);
        std::fs::write(source.join("version.txt"), b"different size").unwrap();

        let mut c = OpsCtrl::new(cfg.clone());
        c.scan_resume();
        assert!(c.resume("op-bloq"), "la UI muestra el panel con el aviso");
        assert_eq!(c.active_ops.len(), 1);
        let op = &c.active_ops[0];
        assert!(op.rx.is_none(), "no se lanzó el motor");
        assert!(op.summary.is_some(), "queda como terminada en el historial");
        assert_eq!(op.resume_skipped, 3, "items, new.txt y version.txt");
        assert!(naygo_core::ops::scan(&cfg).is_empty(), "journal consumido");
        assert!(c.pending_dialog.is_none());
        assert_eq!(
            std::fs::read(existing.join("version.txt")).unwrap(),
            b"old destination"
        );
        assert!(!existing.join("new.txt").exists());
    }
}
