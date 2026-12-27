// Naygo — operaciones encadenadas: lanzar una op solo si otra terminó bien.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Lo usa la sincronización: los envíos a la Papelera de «Eliminar sobrantes» esperan a que la
// copia de esa misma sincronización termine sin fallos ni cancelación. Si la copia no termina
// bien, la op encadenada no se lanza y queda retenida para que la UI avise.

use super::*;

/// Operación que se lanza cuando otra termina sin fallos ni cancelación.
#[derive(Clone, Debug)]
pub struct ChainedOp {
    pub req: OpRequest,
    pub label: String,
    pub record_undo: bool,
}

impl OpsCtrl {
    /// Encadena `next` a la op `op_id`: se lanzará con `start_op` solo si `op_id` termina sin
    /// fallos ni cancelación. Si termina mal (o desaparece sin terminar), `next` NO se lanza y
    /// queda en `take_held_chained` para avisar al usuario.
    pub fn run_after_success(&mut self, op_id: u64, next: ChainedOp) {
        self.chained_after.insert(op_id, next);
    }

    /// Operaciones encadenadas que no se lanzaron porque la previa falló o se canceló. Se
    /// consumen una sola vez (para el aviso).
    pub fn take_held_chained(&mut self) -> Vec<ChainedOp> {
        std::mem::take(&mut self.held_chained)
    }

    /// Llamado por `pump_ops` al recibir el terminal de `op_id`. `clean` = terminó con `Done` y
    /// sin ningún ítem fallido. La op encadenada se deja lista para lanzar fuera del recorrido de
    /// `active_ops` (lanzar adentro alteraría los índices que se están recorriendo).
    pub(super) fn settle_chained(&mut self, op_id: u64, clean: bool) {
        // Las fases de Deshacer esperan este mismo terminal (ver `undo_run.rs`).
        self.undo.note_terminal(op_id, clean);
        if let Some(next) = self.chained_after.remove(&op_id) {
            if clean {
                self.ready_chained.push(next);
            } else {
                crate::logging::log_line(&format!(
                    "operación encadenada retenida: la op {op_id} no terminó bien ({})",
                    next.label
                ));
                self.held_chained.push(next);
            }
        }
    }

    /// Lanza las encadenadas listas y retiene las huérfanas (su op previa ya no existe sin haber
    /// pasado por un terminal: nunca se sabrá si terminó bien, así que no se lanzan).
    pub(super) fn launch_ready_chained(&mut self) {
        for next in std::mem::take(&mut self.ready_chained) {
            self.start_op(next.req, next.label, next.record_undo);
        }
        if self.chained_after.is_empty() {
            return;
        }
        let orphans: Vec<u64> = self
            .chained_after
            .keys()
            .copied()
            .filter(|id| !self.active_ops.iter().any(|op| op.id == *id))
            .collect();
        for id in orphans {
            self.settle_chained(id, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Carpeta `src` con `files` archivos, carpeta `dst` vacía y un sobrante `extra.txt` que la
    /// op encadenada borraría (borrado PERMANENTE dentro del TempDir: nunca la Papelera real).
    fn fixture(files: usize) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        for n in 0..files {
            std::fs::write(src.join(format!("f{n}.txt")), vec![b'x'; 4096]).unwrap();
        }
        let extra = tmp.path().join("extra.txt");
        std::fs::write(&extra, b"sobrante").unwrap();
        (tmp, src, dst, extra)
    }

    fn copy_plan(src: &Path, dst: &Path) -> OpPlan {
        let req = naygo_core::ops::transfer(false, vec![src.to_path_buf()], dst.to_path_buf());
        naygo_core::ops::plan(&req).unwrap()
    }

    fn chained_delete(extra: &Path) -> ChainedOp {
        ChainedOp {
            req: naygo_core::ops::delete(vec![extra.to_path_buf()], false),
            label: "Borrar".into(),
            record_undo: false,
        }
    }

    /// Bombea hasta que todas las ops terminaron y no queda nada encadenado en vuelo.
    fn pump_until_settled(c: &mut OpsCtrl) {
        // Plazo por reloj: un antivirus puede demorar varios segundos en 300 archivos.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
        while std::time::Instant::now() < deadline {
            c.pump_ops();
            let all_done = c.active_ops.iter().all(|o| o.summary.is_some());
            if all_done && c.chained_after.is_empty() && c.ready_chained.is_empty() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("las operaciones no terminaron");
    }

    #[test]
    fn copia_ok_lanza_los_borrados_encadenados() {
        let (tmp, src, dst, extra) = fixture(3);
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        let id = c
            .start_preplanned(copy_plan(&src, &dst), OpKind::Copy, "Sync".into())
            .expect("plan con pasos");
        c.run_after_success(id, chained_delete(&extra));
        assert!(extra.exists(), "el borrado espera a la copia");
        pump_until_settled(&mut c);
        assert!(dst.join("src").join("f0.txt").exists());
        assert!(!extra.exists(), "copia OK → el borrado encadenado corrió");
        assert!(c.take_held_chained().is_empty());
    }

    #[test]
    fn copia_con_fallo_no_lanza_los_borrados() {
        let (tmp, src, dst, extra) = fixture(2);
        let plan = copy_plan(&src, &dst);
        // El origen desaparece tras planificar: ese paso falla.
        std::fs::remove_file(src.join("f1.txt")).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        let id = c
            .start_preplanned(plan, OpKind::Copy, "Sync".into())
            .unwrap();
        c.run_after_success(id, chained_delete(&extra));
        pump_until_settled(&mut c);
        assert!(
            c.active_ops[0]
                .summary
                .as_ref()
                .is_some_and(|s| s.count_failed() > 0),
            "la copia registró el fallo"
        );
        assert!(extra.exists(), "copia con fallo → no se borra nada");
        let held = c.take_held_chained();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].req.sources, vec![extra.clone()]);
        assert!(c.take_held_chained().is_empty(), "se consume una sola vez");
        assert_eq!(c.active_ops.len(), 1, "no se lanzó ninguna op de borrado");
    }

    #[test]
    fn copia_cancelada_no_lanza_los_borrados() {
        let (tmp, src, dst, extra) = fixture(300);
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        let id = c
            .start_preplanned(copy_plan(&src, &dst), OpKind::Copy, "Sync".into())
            .unwrap();
        c.run_after_success(id, chained_delete(&extra));
        c.cancel_op(id as i32);
        pump_until_settled(&mut c);
        assert!(extra.exists(), "copia cancelada → no se borra nada");
        assert_eq!(c.take_held_chained().len(), 1);
        assert_eq!(c.active_ops.len(), 1, "no se lanzó ninguna op de borrado");
    }

    #[test]
    fn en_modo_cola_el_id_devuelto_es_el_de_la_op_encolada() {
        let (tmp, src, dst, extra) = fixture(3);
        let other_dst = tmp.path().join("otro");
        std::fs::create_dir_all(&other_dst).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.ops_mode = OpsMode::Queue;
        c.start_preplanned(copy_plan(&src, &other_dst), OpKind::Copy, "Primera".into())
            .unwrap();
        let id = c
            .start_preplanned(copy_plan(&src, &dst), OpKind::Copy, "Sync".into())
            .unwrap();
        assert!(
            c.active_ops.iter().any(|o| o.id == id && !o.started),
            "la segunda quedó en cola con ese id"
        );
        c.run_after_success(id, chained_delete(&extra));
        pump_until_settled(&mut c);
        assert!(dst.join("src").join("f2.txt").exists());
        assert!(
            !extra.exists(),
            "al terminar la encolada se lanzó el borrado"
        );
    }

    #[test]
    fn en_modo_cola_cancelar_la_encolada_retiene_los_borrados() {
        let (tmp, src, dst, extra) = fixture(300);
        let other_dst = tmp.path().join("otro");
        std::fs::create_dir_all(&other_dst).unwrap();
        let mut c = OpsCtrl::new(tmp.path().to_path_buf());
        c.ops_mode = OpsMode::Queue;
        c.start_preplanned(copy_plan(&src, &other_dst), OpKind::Copy, "Primera".into())
            .unwrap();
        let id = c
            .start_preplanned(copy_plan(&src, &dst), OpKind::Copy, "Sync".into())
            .unwrap();
        c.run_after_success(id, chained_delete(&extra));
        // Cancelar la encolada ANTES de que le toque el turno.
        c.cancel_op(id as i32);
        pump_until_settled(&mut c);
        assert!(
            !dst.join("src").exists(),
            "la copia encolada y cancelada no corrió"
        );
        assert!(extra.exists(), "no se lanzó el borrado encadenado");
        assert_eq!(c.take_held_chained().len(), 1);
    }
}
