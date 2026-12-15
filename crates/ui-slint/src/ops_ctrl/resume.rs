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
        let mut resume = journal::resume_plan(&journal);
        self.stamp_verify(&mut resume.plan);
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
            self.push_resume_notice(journal.label(), journal.kind.clone(), resume_skipped);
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
            plan_kind: journal.kind.clone(),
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
    fn push_resume_notice(&mut self, label: String, kind: OpKind, skipped: usize) {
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
            // El tipo real del journal: el panel muestra el verbo y el ícono (Mover, Copiar…).
            plan_kind: kind,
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

    /// Copia o mueve con «Reemplazar» la carpeta `items`, interrumpida antes de publicar; luego
    /// cambia un origen y retoma. Devuelve el TempDir, la carpeta de config, la carpeta destino
    /// preexistente y el controlador ya retomado.
    fn resume_blocked_replacement(is_move: bool) -> (tempfile::TempDir, PathBuf, PathBuf, OpsCtrl) {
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
        let req = naygo_core::ops::transfer(is_move, vec![source.clone()], destination.clone());
        let mut plan = naygo_core::ops::plan(&req).unwrap();
        apply_folder_decision(&mut plan, &existing, FolderDecision::Replace);
        let j = OpJournal::new("op-bloq".into(), req.kind.clone(), req.conflict, plan);
        let _w = JournalWriter::new(&cfg, j);
        std::fs::write(source.join("version.txt"), b"different size").unwrap();

        let mut c = OpsCtrl::new(cfg.clone());
        c.scan_resume();
        assert!(c.resume("op-bloq"), "la UI muestra el panel con el aviso");
        (tmp, cfg, existing, c)
    }

    #[test]
    fn retomar_un_reemplazo_bloqueado_no_toca_el_destino_y_lo_informa() {
        // Retomar no debe publicar un árbol incompleto: el destino queda intacto y el historial
        // cuenta los elementos omitidos.
        let (_tmp, cfg, existing, c) = resume_blocked_replacement(false);
        assert_eq!(c.active_ops.len(), 1);
        let op = &c.active_ops[0];
        assert!(op.rx.is_none(), "no se lanzó el motor");
        assert!(op.summary.is_some(), "queda como terminada en el historial");
        assert_eq!(op.resume_skipped, 3, "items, new.txt y version.txt");
        assert_eq!(op.plan_kind, OpKind::Copy);
        assert!(naygo_core::ops::scan(&cfg).is_empty(), "journal consumido");
        assert!(c.pending_dialog.is_none());
        assert_eq!(
            std::fs::read(existing.join("version.txt")).unwrap(),
            b"old destination"
        );
        assert!(!existing.join("new.txt").exists());
    }

    #[test]
    fn el_aviso_de_un_movimiento_bloqueado_se_muestra_como_mover() {
        let (_tmp, _cfg, existing, c) = resume_blocked_replacement(true);
        let op = &c.active_ops[0];
        assert_eq!(
            op.plan_kind,
            OpKind::Move,
            "el panel muestra el verbo del journal"
        );
        assert_eq!(op_kind_code(&op.plan_kind), op_kind_code(&OpKind::Move));
        assert!(!existing.join("new.txt").exists());
    }

    #[test]
    fn retomar_un_movimiento_lanza_la_op_como_mover() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("cfg");
        let src_dir = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let file = src_dir.join("a.txt");
        std::fs::write(&file, b"a").unwrap();
        let req = naygo_core::ops::transfer(true, vec![file.clone()], dst.clone());
        let plan = naygo_core::ops::plan(&req).unwrap();
        let j = OpJournal::new("op-mover".into(), req.kind.clone(), req.conflict, plan);
        let _w = JournalWriter::new(&cfg, j);

        let mut c = OpsCtrl::new(cfg.clone());
        c.scan_resume();
        assert!(c.resume("op-mover"));
        assert_eq!(c.active_ops[0].plan_kind, OpKind::Move);
        for _ in 0..4000 {
            if c.pump_ops() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(dst.join("a.txt").exists());
    }

    // --- «Verificar después de copiar»: cableado en lanzar, promover y retomar ---

    fn copy_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("a.txt"), b"hola").unwrap();
        (tmp, src, dst)
    }

    fn copy_plan_of(src: &Path, dst: &Path) -> OpPlan {
        let req = naygo_core::ops::transfer(false, vec![src.join("a.txt")], dst.to_path_buf());
        naygo_core::ops::plan(&req).unwrap()
    }

    fn drain_ops(c: &mut OpsCtrl) {
        for _ in 0..8000 {
            c.pump_ops();
            if c.active_ops.iter().all(|o| o.summary.is_some()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("las operaciones no terminaron");
    }

    #[test]
    fn lanzar_una_op_aplica_el_ajuste_de_verificar_al_plan() {
        let (tmp, src, dst) = copy_fixture();
        let mut c = OpsCtrl::new(tmp.path().join("cfg"));
        c.verify_after_copy = true;
        c.start_preplanned(copy_plan_of(&src, &dst), OpKind::Copy, "t".into())
            .unwrap();
        assert_eq!(c.last_stamped_verify, Some(true));
        drain_ops(&mut c);
        c.verify_after_copy = false;
        let dst2 = tmp.path().join("dst2");
        std::fs::create_dir_all(&dst2).unwrap();
        c.start_preplanned(copy_plan_of(&src, &dst2), OpKind::Copy, "t".into())
            .unwrap();
        assert_eq!(c.last_stamped_verify, Some(false));
        drain_ops(&mut c);
    }

    #[test]
    fn promover_una_op_planificada_aplica_el_ajuste_de_verificar() {
        let (tmp, src, dst) = copy_fixture();
        let mut c = OpsCtrl::new(tmp.path().join("cfg"));
        c.verify_after_copy = true;
        c.active_ops.push(test_active_op(9));
        c.promote_planning_to_copy(
            0,
            copy_plan_of(&src, &dst),
            OpKind::Copy,
            ConflictPolicy::Overwrite,
            None,
        );
        assert_eq!(c.last_stamped_verify, Some(true));
        drain_ops(&mut c);
        assert!(dst.join("a.txt").exists());
    }

    /// Escribe un journal pendiente con `verify` en su plan y lo retoma con el ajuste dado.
    fn retomar_con(plan_verify: bool, setting: bool) -> Option<bool> {
        let (tmp, src, dst) = copy_fixture();
        let cfg = tmp.path().join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        let mut plan = copy_plan_of(&src, &dst);
        plan.verify_after_copy = plan_verify;
        let j = OpJournal::new("op-v".into(), OpKind::Copy, ConflictPolicy::Overwrite, plan);
        let _w = JournalWriter::new(&cfg, j);
        let mut c = OpsCtrl::new(cfg);
        c.verify_after_copy = setting;
        c.scan_resume();
        assert!(c.resume("op-v"));
        drain_ops(&mut c);
        c.last_stamped_verify
    }

    #[test]
    fn retomar_verifica_si_el_plan_o_el_ajuste_lo_piden() {
        assert_eq!(retomar_con(false, false), Some(false));
        assert_eq!(retomar_con(false, true), Some(true));
        assert_eq!(retomar_con(true, false), Some(true));
    }
}
