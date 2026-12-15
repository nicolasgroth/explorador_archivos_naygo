// Naygo — asistente cancelable de sincronización entre dos paneles Files.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use crate::ops_ctrl::ChainedOp;
use crate::{SyncRowVm, SyncVm};
use naygo_core::sync_plan::{SyncAction, SyncError, SyncMode, SyncOptions, SyncPlan};
use slint::{ModelRc, SharedString};

/// Máximo de acciones que el asistente muestra para revisar. Un plan más grande no se puede
/// aplicar: Aplicar ejecutaría acciones que el usuario nunca vio.
pub const SYNC_REVIEW_LIMIT: usize = 5000;

pub struct SyncAssistantState {
    /// Paneles de origen (izquierda) y destino (derecha) elegidos; el destino se cambia con el
    /// desplegable y ⇄ los intercambia.
    pub left_pane: PaneId,
    pub right_pane: PaneId,
    pub left: PathBuf,
    pub right: PathBuf,
    pub options: SyncOptions,
    pub plan: Option<SyncPlan>,
    pub selected: Vec<bool>,
    pub error: Option<String>,
    pub rx: Option<std::sync::mpsc::Receiver<Result<SyncPlan, SyncError>>>,
    pub token: naygo_core::CancellationToken,
    /// Número de planificación (único por worker lanzado): identifica el plan sin compararlo.
    pub generation: u64,
}

impl WorkspaceCtrl {
    pub fn sync_open(&mut self) -> bool {
        let Some(left_id) = self.active_files_id() else {
            return false;
        };
        let Some(right_id) = self.ws.other_files_panes(left_id).first().copied() else {
            self.pending_shell_error = Some(self.config.t("sync.need_two"));
            return false;
        };
        let Some(left) = self
            .ws
            .pane(left_id)
            .and_then(|pane| pane.files.as_ref())
            .map(|files| files.current_dir.clone())
        else {
            return false;
        };
        let Some(right) = self
            .ws
            .pane(right_id)
            .and_then(|pane| pane.files.as_ref())
            .map(|files| files.current_dir.clone())
        else {
            return false;
        };
        self.start_sync_worker((left_id, right_id), left, right, SyncOptions::default());
        true
    }

    /// Paneles de archivos que se pueden elegir como destino: todos menos el de origen, en el
    /// orden del workspace (el primero es el destino por defecto de siempre).
    fn sync_dest_candidates(&self, left_pane: PaneId) -> Vec<PaneId> {
        self.ws.other_files_panes(left_pane)
    }

    fn pane_dir(&self, id: PaneId) -> Option<PathBuf> {
        self.ws
            .pane(id)
            .and_then(|pane| pane.files.as_ref())
            .map(|files| files.current_dir.clone())
    }

    /// Elige como destino el panel en la posición `index` del desplegable y recalcula la
    /// comparación (cancelando la anterior). No-op si el índice no existe.
    pub fn sync_set_dest(&mut self, index: i32) {
        let Some(state) = self.sync_assistant.as_ref() else {
            return;
        };
        let (left_pane, left, options, current_right) = (
            state.left_pane,
            state.left.clone(),
            state.options,
            state.right_pane,
        );
        // El panel de origen se cerró: los índices del desplegable ya no significan lo mismo.
        if self.ws.pane(left_pane).is_none() {
            self.sync_close();
            return;
        }
        let Some(right_pane) = usize::try_from(index)
            .ok()
            .and_then(|i| self.sync_dest_candidates(left_pane).get(i).copied())
        else {
            return;
        };
        // Elegir el destino que ya está elegido no recalcula nada.
        if current_right == right_pane {
            return;
        }
        let Some(right) = self.pane_dir(right_pane) else {
            return;
        };
        self.start_sync_worker((left_pane, right_pane), left, right, options);
    }

    /// Invierte el sentido: el destino pasa a ser el origen y viceversa (modo y opciones se
    /// conservan), y recalcula la comparación.
    pub fn sync_swap(&mut self) {
        let Some(state) = self.sync_assistant.as_ref() else {
            return;
        };
        let (panes, left, right, options) = (
            (state.right_pane, state.left_pane),
            state.right.clone(),
            state.left.clone(),
            state.options,
        );
        self.start_sync_worker(panes, left, right, options);
    }

    fn start_sync_worker(
        &mut self,
        (left_pane, right_pane): (PaneId, PaneId),
        left: PathBuf,
        right: PathBuf,
        options: SyncOptions,
    ) {
        if let Some(old) = self.sync_assistant.take() {
            old.token.cancel();
        }
        let token = naygo_core::CancellationToken::new();
        let worker_token = token.clone();
        let worker_left = left.clone();
        let worker_right = right.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.sync_generation = self.sync_generation.wrapping_add(1);
        std::thread::spawn(move || {
            let result = naygo_core::sync_plan::plan_sync(
                &worker_left,
                &worker_right,
                options,
                &worker_token,
            );
            let _ = tx.send(result);
        });
        self.sync_assistant = Some(SyncAssistantState {
            left_pane,
            right_pane,
            left,
            right,
            options,
            plan: None,
            selected: Vec::new(),
            error: None,
            rx: Some(rx),
            token,
            generation: self.sync_generation,
        });
    }

    pub fn sync_set_mode(&mut self, mode: i32) {
        let Some(state) = self.sync_assistant.as_ref() else {
            return;
        };
        let mode = match mode {
            1 => SyncMode::RightToLeft,
            2 => SyncMode::Bidirectional,
            _ => SyncMode::LeftToRight,
        };
        let panes = (state.left_pane, state.right_pane);
        let left = state.left.clone();
        let right = state.right.clone();
        let delete_extras = state.options.delete_extras;
        self.start_sync_worker(
            panes,
            left,
            right,
            SyncOptions {
                mode,
                delete_extras,
            },
        );
    }

    pub fn sync_set_delete_extras(&mut self, delete_extras: bool) {
        let Some(state) = self.sync_assistant.as_ref() else {
            return;
        };
        let panes = (state.left_pane, state.right_pane);
        let left = state.left.clone();
        let right = state.right.clone();
        let mode = state.options.mode;
        self.start_sync_worker(
            panes,
            left,
            right,
            SyncOptions {
                mode,
                delete_extras,
            },
        );
    }

    pub fn sync_toggle_item(&mut self, index: usize) {
        let Some(state) = self.sync_assistant.as_mut() else {
            return;
        };
        let is_conflict = state.plan.as_ref().is_some_and(|plan| {
            plan.items
                .get(index)
                .is_some_and(|item| item.action == SyncAction::Conflict)
        });
        if !is_conflict {
            if let Some(selected) = state.selected.get_mut(index) {
                *selected = !*selected;
            }
        }
    }

    pub fn sync_close(&mut self) {
        if let Some(state) = self.sync_assistant.take() {
            state.token.cancel();
        }
    }

    /// Drena el worker. Devuelve true si no queda planificación en vuelo.
    pub fn pump_sync(&mut self) -> bool {
        let Some(state) = self.sync_assistant.as_mut() else {
            return true;
        };
        let Some(rx) = state.rx.as_ref() else {
            return true;
        };
        match rx.try_recv() {
            Ok(Ok(plan)) => {
                state.selected = plan
                    .items
                    .iter()
                    .map(|item| item.action != SyncAction::Conflict)
                    .collect();
                state.plan = Some(plan);
                state.rx = None;
            }
            Ok(Err(error)) => {
                state.error = Some(match error {
                    SyncError::SameFolder => self.config.t("sync.same_folder"),
                    SyncError::NestedFolders => self.config.t("sync.nested_folders"),
                    SyncError::Unreadable(path) => {
                        format!("{}: {}", self.config.t("sync.unreadable"), path.display())
                    }
                    SyncError::Cancelled => self.config.t("preview.err.cancelled"),
                });
                state.rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                state.error = Some(self.config.t("sync.unreadable"));
                state.rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
        }
        true
    }

    pub fn sync_apply(&mut self) -> bool {
        // INTEGRIDAD: nunca ejecutar acciones que no se mostraron. Con más acciones que filas
        // revisables, Aplicar se niega (el asistente queda abierto con su aviso).
        if self
            .sync_assistant
            .as_ref()
            .is_some_and(SyncAssistantState::exceeds_review_limit)
        {
            return false;
        }
        let Some(state) = self.sync_assistant.take() else {
            return false;
        };
        let Some(plan) = state.plan else {
            return false;
        };
        let copy_plan = plan.copy_op_plan(&state.selected);
        let delete_paths = plan.delete_paths(&state.selected);
        let mut copy_op = None;
        if !copy_plan.steps.is_empty() {
            self.ensure_ops_pane();
            copy_op = self.ops.start_preplanned(
                copy_plan,
                naygo_core::ops::OpKind::Copy,
                self.config.t("sync.operation"),
            );
        }
        let mut started = copy_op.is_some();
        if !delete_paths.is_empty() {
            self.ensure_ops_pane();
            let deletes = ChainedOp {
                req: naygo_core::ops::delete(delete_paths, true),
                label: self.config.t("ops.file_kind_delete"),
                record_undo: true,
            };
            // INTEGRIDAD: los envíos a la Papelera esperan a que la copia de ESTA sincronización
            // termine sin fallos ni cancelación. Si la copia falla o se cancela no se lanzan y
            // `take_sync_held_notice` avisa. Sin copias, se lanzan de inmediato.
            match copy_op {
                Some(copy_id) => self.ops.run_after_success(copy_id, deletes),
                None => self
                    .ops
                    .start_op(deletes.req, deletes.label, deletes.record_undo),
            }
            started = true;
        }
        started
    }

    /// Aviso para la UI si unos envíos a la Papelera de una sincronización se retuvieron porque
    /// su copia no terminó bien. Se consume una sola vez.
    pub fn take_sync_held_notice(&mut self) -> Option<String> {
        let held: usize = self
            .ops
            .take_held_chained()
            .iter()
            .map(|op| op.req.sources.len())
            .sum();
        (held > 0).then(|| {
            self.config
                .t("sync.deletes_held")
                .replace("{n}", &held.to_string())
        })
    }

    /// VM completo del asistente (cabecera + filas). En producción `sync_rows` arma las filas
    /// aparte, solo cuando cambia `sync_rows_fingerprint`.
    #[cfg(test)]
    pub fn sync_vm(&self) -> SyncVm {
        let mut vm = self.sync_vm_header();
        vm.rows = ModelRc::from(std::rc::Rc::new(slint::VecModel::from(self.sync_rows_vm())));
        vm
    }

    /// Huella de lo que determina las filas del asistente: planificación, plan recibido,
    /// marcas e idioma (las acciones se traducen). `sync_rows` arma las hasta
    /// `SYNC_REVIEW_LIMIT` filas solo
    /// cuando cambia, no en cada tick con el modal abierto. `None` con el asistente cerrado.
    pub fn sync_rows_fingerprint(&self) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let state = self.sync_assistant.as_ref()?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        state.generation.hash(&mut h);
        state
            .plan
            .as_ref()
            .map(|plan| plan.items.len())
            .hash(&mut h);
        state.selected.hash(&mut h);
        self.config.settings.language.0.hash(&mut h);
        Some(h.finish())
    }

    /// Filas del asistente (hasta `SYNC_REVIEW_LIMIT`).
    pub fn sync_rows_vm(&self) -> Vec<SyncRowVm> {
        let Some(state) = self.sync_assistant.as_ref() else {
            return Vec::new();
        };
        state
            .plan
            .as_ref()
            .map(|plan| {
                plan.items
                    .iter()
                    .enumerate()
                    .take(SYNC_REVIEW_LIMIT)
                    .map(|(index, item)| SyncRowVm {
                        path: SharedString::from(item.relative.to_string_lossy().as_ref()),
                        action: SharedString::from(match item.action {
                            SyncAction::CopyLeftToRight => self.config.t("sync.copy_lr"),
                            SyncAction::CopyRightToLeft => self.config.t("sync.copy_rl"),
                            SyncAction::DeleteLeft => self.config.t("sync.delete_left"),
                            SyncAction::DeleteRight => self.config.t("sync.delete_right"),
                            SyncAction::Conflict => self.config.t("sync.conflict"),
                        }),
                        selected: state.selected.get(index).copied().unwrap_or(false),
                        enabled: item.action != SyncAction::Conflict,
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    }

    /// VM del asistente sin filas (modelo vacío): lo barato que sí se refresca en cada tick.
    pub fn sync_vm_header(&self) -> SyncVm {
        let Some(state) = self.sync_assistant.as_ref() else {
            return SyncVm::default();
        };
        let mode = match state.options.mode {
            SyncMode::LeftToRight => 0,
            SyncMode::RightToLeft => 1,
            SyncMode::Bidirectional => 2,
        };
        let candidates = self.sync_dest_candidates(state.left_pane);
        let dest_options: Vec<SharedString> = candidates
            .iter()
            .map(|id| {
                let dir = self.pane_dir(*id).unwrap_or_default();
                SharedString::from(dir.to_string_lossy().as_ref())
            })
            .collect();
        let dest_index = candidates
            .iter()
            .position(|id| *id == state.right_pane)
            .map_or(-1, |i| i as i32);
        SyncVm {
            active: true,
            dest_options: ModelRc::from(std::rc::Rc::new(slint::VecModel::from(dest_options))),
            dest_index,
            left: SharedString::from(state.left.to_string_lossy().as_ref()),
            right: SharedString::from(state.right.to_string_lossy().as_ref()),
            mode,
            delete_extras: state.options.delete_extras,
            planning: state.rx.is_some(),
            error: SharedString::from(state.error.as_deref().unwrap_or_default()),
            limit_notice: SharedString::from(match &state.plan {
                Some(plan) if state.exceeds_review_limit() => self
                    .config
                    .t("sync.too_many_actions")
                    .replace("{n}", &plan.items.len().to_string())
                    .replace("{max}", &SYNC_REVIEW_LIMIT.to_string()),
                _ => String::new(),
            }),
            rows: ModelRc::default(),
            can_apply: state.plan.is_some()
                && !state.exceeds_review_limit()
                && state.selected.iter().any(|selected| *selected),
        }
    }
}

impl SyncAssistantState {
    /// `true` si el plan tiene más acciones de las que el asistente puede mostrar.
    pub fn exceeds_review_limit(&self) -> bool {
        self.plan
            .as_ref()
            .is_some_and(|plan| plan.items.len() > SYNC_REVIEW_LIMIT)
    }
}
