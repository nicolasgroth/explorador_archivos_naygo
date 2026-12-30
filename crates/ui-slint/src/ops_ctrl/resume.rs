// Naygo — recuperación de operaciones interrumpidas dentro del controlador.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// El journal y los orígenes se consultan en workers, nunca en la UI. Este módulo conserva el
// diálogo de reanudación como única frontera con el controlador principal.

use super::*;

/// Journal del que viene una op que todavía revalida sus orígenes.
pub(super) struct ResumeTicket {
    journal_id: String,
    conflict: ConflictPolicy,
}

impl OpsCtrl {
    /// Al arrancar la app: busca en un worker las operaciones interrumpidas. `pump_ops` recoge el
    /// resultado y abre el modal de retomar; mientras tanto no está en reposo.
    pub fn scan_resume(&mut self) {
        if !self.journal_resume_enabled {
            return;
        }
        let config_dir = self.config_dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(journal::scan(&config_dir));
        });
        self.resume_scan_rx = Some(rx);
    }

    /// Recoge la búsqueda de interrumpidas y ofrece retomarlas cuando no hay otro diálogo.
    pub(super) fn pump_resume_scan(&mut self) {
        if let Some(rx) = &self.resume_scan_rx {
            match rx.try_recv() {
                Ok(found) => {
                    // Una operación lanzada mientras se buscaba ya pudo escribir su journal: está
                    // en curso, no interrumpida.
                    let own = format!("op-{}-", self.journal_session);
                    self.resume_found = found;
                    self.resume_found.retain(|j| !j.id.starts_with(&own));
                    self.resume_scan_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    crate::logging::log_line(
                        "no se pudieron leer las operaciones interrumpidas: el hilo se detuvo",
                    );
                    self.resume_scan_rx = None;
                }
            }
        }
        if self.pending_dialog.is_none() && !self.resume_found.is_empty() {
            self.pending_dialog = Some(OpDialog::Resume {
                items: std::mem::take(&mut self.resume_found),
            });
        }
    }

    /// Retoma la operación `id` del modal: queda en «Calculando…» mientras un worker revalida sus
    /// orígenes y `pump_ops` la lanza al terminar (ver `launch_resumed`). Cancelar en esa fase
    /// conserva el journal. Devuelve `false` si el modal no la ofrece.
    pub fn resume(&mut self, id: &str) -> bool {
        if !self.journal_resume_enabled {
            return false;
        }
        let Some(journal) = self.take_resume_item(id) else {
            return false;
        };
        let op_id = self.alloc_op_id();
        self.resuming.insert(
            op_id,
            ResumeTicket {
                journal_id: journal.id.clone(),
                conflict: journal.conflict,
            },
        );
        let token = CancellationToken::new();
        let label = journal.label();
        let plan_kind = journal.kind.clone();
        let (plan_rx, _h) = naygo_core::ops::spawn_resume_plan(journal, token.clone());
        let (conflict_tx, _conflict_rx) = std::sync::mpsc::channel::<ConflictDecision>();
        self.active_ops.push(ActiveOp {
            id: op_id,
            rx: None,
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
            plan_rx: Some(plan_rx),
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
            staging_guards: Vec::new(),
            current_file: Default::default(),
        });
        true
    }

    /// La op `idx` terminó de revalidar: arranca el motor en su mismo lugar, con un journal que
    /// reusa el id.
    pub(super) fn launch_resumed(&mut self, idx: usize, mut resume: ResumePlan) {
        let op_id = self.active_ops[idx].id;
        let Some(ticket) = self.resuming.remove(&op_id) else {
            debug_assert!(false, "solo una op de Retomar recibe este mensaje");
            return;
        };
        self.stamp_verify(&mut resume.plan);
        let op = &mut self.active_ops[idx];
        op.plan_rx = None;
        op.scan_files = 0;
        op.scan_bytes = 0;
        // Cuántos orígenes se omiten por haber cambiado/desaparecido o por pertenecer a un
        // reemplazo de carpeta que ya no se puede publicar completo (se reporta al usuario).
        op.resume_skipped = resume.skipped_changed.len();
        if resume.plan.steps.is_empty() {
            // Nada que ejecutar. Si algo quedó omitido (p. ej. un reemplazo bloqueado), la fila
            // informa cuánto en vez de descartarlo en silencio; si no, no aporta y se retira.
            op.summary = Some(OpSummary::default());
            op.finished_epoch_secs = Some(now_epoch_secs());
            if op.resume_skipped == 0 {
                self.drop_preparations.insert(op_id);
            }
            journal::remove(&self.config_dir, &ticket.journal_id);
            return;
        }
        let (conflict_tx, conflict_rx) = std::sync::mpsc::channel::<ConflictDecision>();
        op.size_map = size_map_of(&resume.plan);
        op.directory_sources = directory_sources_of(&resume.plan);
        op.conflict_tx = conflict_tx;
        op.journal_id = Some(ticket.journal_id.clone());
        let (kind, token) = (op.plan_kind.clone(), op.token.clone());
        let seed = self.journal_seed(ticket.journal_id);
        let (rx, _h) = engine::spawn_with_no_replace_rename(
            resume.plan,
            kind,
            ticket.conflict,
            token,
            conflict_rx,
            Some(seed),
            std::sync::Arc::new(naygo_platform::move_rename::PlatformNoReplaceRename),
        );
        self.active_ops[idx].rx = Some(rx);
    }

    /// La op `op_id` no llegó a retomarse (cancelada o sin resultado): su journal sigue en disco y
    /// el próximo arranque la ofrece otra vez.
    pub(super) fn keep_resume_journal(&mut self, op_id: u64) {
        if let Some(ticket) = self.resuming.remove(&op_id) {
            crate::logging::log_line(&format!(
                "journal {} conservado: no se llegó a retomar",
                ticket.journal_id
            ));
        }
    }

    /// Descarta la operación journaleada `id` (borra el journal sin retomar).
    pub fn discard(&mut self, id: &str) {
        journal::remove(&self.config_dir, id);
        self.take_resume_item(id);
    }

    /// Saca un ítem del modal Resume; si queda vacío, cierra el modal.
    fn take_resume_item(&mut self, id: &str) -> Option<OpJournal> {
        let Some(OpDialog::Resume { items }) = &mut self.pending_dialog else {
            return None;
        };
        let index = items.iter().position(|j| j.id == id)?;
        let journal = items.remove(index);
        if items.is_empty() {
            self.pending_dialog = None;
        }
        Some(journal)
    }
}

/// Tests: espera el resultado de `scan_resume`.
#[cfg(test)]
pub(super) fn wait_resume_scan(c: &mut OpsCtrl) {
    for _ in 0..8000 {
        c.pump_ops();
        if c.resume_scan_rx.is_none() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("la búsqueda de interrumpidas no terminó");
}

#[cfg(test)]
mod tests {
    use super::*;
    use naygo_core::ops::{apply_folder_decision, FolderDecision, JournalWriter};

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
        wait_resume_scan(&mut c);
        assert!(c.resume("op-bloq"), "la UI muestra el panel con el aviso");
        drain_ops(&mut c);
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
        wait_resume_scan(&mut c);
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

    /// Un journal pendiente que copia `src/a.txt` a `dst`, y su controlador recién arrancado.
    fn pending_copy(id: &str) -> (tempfile::TempDir, PathBuf, PathBuf, OpsCtrl) {
        let (tmp, src, dst) = copy_fixture();
        let cfg = tmp.path().join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        let plan = copy_plan_of(&src, &dst);
        let j = OpJournal::new(id.into(), OpKind::Copy, ConflictPolicy::Ask, plan);
        drop(JournalWriter::new(&cfg, j));
        let c = OpsCtrl::new(cfg.clone());
        (tmp, cfg, dst, c)
    }

    #[test]
    fn cancelar_mientras_revalida_conserva_la_operacion_para_retomarla_despues() {
        // También si la revisión ya terminó y su resultado esperaba en el canal.
        for finished in [false, true] {
            let (_tmp, cfg, dst, mut c) = pending_copy("op-pendiente");
            c.scan_resume();
            wait_resume_scan(&mut c);
            assert!(c.resume("op-pendiente"));
            assert!(c.pending_dialog.is_none());
            assert!(c.active_ops[0].is_planning(), "se ve «Calculando…»");
            let result = c.active_ops[0].plan_rx.take().unwrap().iter().last();
            assert!(matches!(result, Some(PlanMsg::Resumed(_))));
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(match finished {
                true => result.unwrap(),
                false => PlanMsg::Cancelled,
            })
            .unwrap();
            c.active_ops[0].plan_rx = Some(rx);
            c.cancel_op(c.active_ops[0].id as i32);
            drain_ops(&mut c);
            assert!(c.resuming.is_empty());
            assert!(!dst.join("a.txt").exists());
            assert_eq!(journal::scan(&cfg).len(), 1, "se ofrece otra vez");
        }
    }

    #[test]
    fn la_busqueda_espera_a_que_se_cierre_otro_dialogo_e_ignora_las_ops_en_curso() {
        let (tmp, cfg, _dst, mut c) = pending_copy("op-pendiente");
        // Journal de una operación de esta misma sesión, lanzada mientras se buscaba.
        let own = c.alloc_journal_id();
        let plan = copy_plan_of(&tmp.path().join("src"), &tmp.path().join("dst"));
        let j = OpJournal::new(own, OpKind::Copy, ConflictPolicy::Ask, plan);
        drop(JournalWriter::new(&cfg, j));
        c.pending_dialog = Some(OpDialog::ClipboardHistory);
        c.scan_resume();
        wait_resume_scan(&mut c);
        assert!(matches!(c.pending_dialog, Some(OpDialog::ClipboardHistory)));
        assert!(!c.pump_ops(), "queda pendiente ofrecerla");
        c.pending_dialog = None;
        c.pump_ops();
        let rows = c.resume_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "op-pendiente");
    }

    #[test]
    fn retomar_algo_ya_terminado_limpia_su_journal_sin_dejar_una_fila() {
        let (tmp, src, dst) = copy_fixture();
        let cfg = tmp.path().join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        let plan = copy_plan_of(&src, &dst);
        let mut j = OpJournal::new("op-hecha".into(), OpKind::Copy, ConflictPolicy::Ask, plan);
        j.done_through = j.plan.steps.len();
        drop(JournalWriter::new(&cfg, j));
        let mut c = OpsCtrl::new(cfg.clone());
        c.scan_resume();
        wait_resume_scan(&mut c);
        assert!(c.resume("op-hecha"));
        drain_ops(&mut c);
        assert!(c.active_ops.is_empty());
        assert!(journal::scan(&cfg).is_empty());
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
        wait_resume_scan(&mut c);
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
