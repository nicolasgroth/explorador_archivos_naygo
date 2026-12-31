// Naygo — pregunta por los enlaces que hay dentro de lo que se copia.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Al terminar el escaneo de una copia con enlaces (symlinks o junctions), la op queda en espera igual
// que en un conflicto de carpeta. Mientras el usuario decide, un worker mide cuánto pesaría copiar el
// contenido y otro lee a dónde apuntan los ejemplos. Aquí no se toca el disco.

use super::*;
use naygo_core::ops::LinkMode;

/// Ejemplos de enlaces que caben en el cuadro.
const SAMPLES: usize = 3;

/// Cuánto pesaría copiar lo que hay detrás de los enlaces.
enum LinkContent {
    Measuring {
        bytes: u64,
    },
    /// Plan listo para usarse y cuántos enlaces no se pueden seguir (rotos o circulares).
    Ready {
        plan: OpPlan,
        refused: usize,
    },
    TooLarge,
    Unavailable,
}

pub struct LinkQuestion {
    count: usize,
    samples: Vec<String>,
    /// Enlaces que no se pueden crear: symlinks sin permiso, o un destino que no admite enlaces.
    uncreatable: usize,
    details_rx: Option<Receiver<(Vec<String>, usize)>>,
    content: LinkContent,
    content_rx: Option<Receiver<PlanMsg>>,
    /// Corta la medición y la lectura de los enlaces al decidir o al cerrar.
    token: CancellationToken,
}

impl Drop for LinkQuestion {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

impl LinkQuestion {
    pub(super) fn start(request: &OpRequest, links: Vec<PathBuf>) -> Self {
        let shown: Vec<(PathBuf, String)> = links
            .iter()
            .take(SAMPLES)
            .map(|link| (link.clone(), label(request, link)))
            .collect();
        let samples = shown.iter().map(|(_, label)| label.clone()).collect();
        let count = links.len();
        // Un duplicado queda al lado del original.
        let dest_dir = request
            .dest_dir
            .clone()
            .or_else(|| Some(request.sources.first()?.parent()?.to_path_buf()))
            .unwrap_or_default();
        let token = CancellationToken::new();
        let details_token = token.clone();
        let (tx, details_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let samples = shown
                .into_iter()
                .take_while(|_| !details_token.is_cancelled())
                .map(|(link, label)| match std::fs::read_link(&link) {
                    Ok(target) => {
                        let target = target.display().to_string();
                        let target = target.strip_prefix(r"\\?\").unwrap_or(&target);
                        format!("{label}  →  {target}")
                    }
                    Err(_) => label,
                })
                .collect();
            if let Some(uncreatable) =
                naygo_platform::links::count_uncreatable(&links, &dest_dir, &details_token)
            {
                let _ = tx.send((samples, uncreatable));
            }
        });
        let (content_rx, _handle) =
            naygo_core::ops::spawn_plan_following_links(request.clone(), token.clone());
        Self {
            count,
            samples,
            uncreatable: 0,
            details_rx: Some(details_rx),
            content: LinkContent::Measuring { bytes: 0 },
            content_rx: Some(content_rx),
            token,
        }
    }

    fn pump(&mut self) {
        if let Some((samples, uncreatable)) =
            self.details_rx.as_ref().and_then(|rx| rx.try_recv().ok())
        {
            self.samples = samples;
            self.uncreatable = uncreatable;
            self.details_rx = None;
        }
        while let Some(rx) = &self.content_rx {
            self.content = match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Ok(PlanMsg::Progress { bytes, .. }) => {
                    self.content = LinkContent::Measuring { bytes };
                    continue;
                }
                Ok(PlanMsg::Done { plan, .. }) => {
                    let refused = plan
                        .steps
                        .iter()
                        .filter(|step| {
                            step.planned_failure
                                .as_deref()
                                .is_some_and(naygo_core::ops::is_link_failure)
                        })
                        .count();
                    LinkContent::Ready { plan, refused }
                }
                Ok(PlanMsg::Failed(PlanError::LinkedContentTooLarge)) => LinkContent::TooLarge,
                Ok(_) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    LinkContent::Unavailable
                }
            };
            self.content_rx = None;
        }
    }

    fn vm(&self, base_bytes: u64) -> LinkDialogData {
        let size =
            |bytes| naygo_core::format::format_size(bytes, naygo_core::format::SizeFormat::Auto);
        let (state, total, extra, refused) = match &self.content {
            LinkContent::Measuring { bytes } => (0, size(*bytes), String::new(), 0),
            LinkContent::Ready { plan, refused } => (
                1,
                size(plan.total_bytes),
                size(plan.total_bytes.saturating_sub(base_bytes)),
                *refused,
            ),
            LinkContent::TooLarge => (2, String::new(), String::new(), 0),
            LinkContent::Unavailable => (3, String::new(), String::new(), 0),
        };
        LinkDialogData {
            count: self.count as i32,
            samples: self.samples.clone(),
            more: self.count.saturating_sub(self.samples.len()) as i32,
            base_size: size(base_bytes),
            uncreatable: self.uncreatable as i32,
            content_state: state,
            content_size: total,
            content_extra: extra,
            content_refused: refused as i32,
        }
    }
}

/// Ruta corta de un enlace: desde el elemento que eligió el usuario.
fn label(request: &OpRequest, link: &Path) -> String {
    request
        .sources
        .iter()
        .filter_map(|source| link.strip_prefix(source.parent()?).ok())
        .next()
        .unwrap_or(link)
        .display()
        .to_string()
}

/// Datos planos de la pregunta por los enlaces (campos `links-*` de `OpDialogVm`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkDialogData {
    pub count: i32,
    pub samples: Vec<String>,
    /// Enlaces que no están en `samples`.
    pub more: i32,
    /// Lo que se copia sin contar los enlaces.
    pub base_size: String,
    pub uncreatable: i32,
    /// 0=midiendo 1=listo 2=demasiados elementos 3=no se pudo medir.
    pub content_state: i32,
    pub content_size: String,
    /// Cuánto más pesa que `base_size`.
    pub content_extra: String,
    pub content_refused: i32,
}

impl OpsCtrl {
    pub(super) fn pump_link_questions(&mut self) {
        for op in &mut self.active_ops {
            if let Some(question) = op
                .awaiting_folders
                .as_mut()
                .and_then(|pf| pf.links.as_mut())
            {
                question.pump();
            }
        }
    }

    pub(super) fn links_dialog_data(&self, op_id: u64) -> LinkDialogData {
        self.active_ops
            .iter()
            .find(|op| op.id == op_id)
            .and_then(|op| op.awaiting_folders.as_ref())
            .and_then(|pf| Some(pf.links.as_ref()?.vm(pf.plan.total_bytes)))
            .unwrap_or_default()
    }

    /// Aplica la decisión del cuadro: 0=recrear 1=omitir 2=copiar el contenido (sólo cuando ya se sabe
    /// cuánto pesa). Después siguen, si las hay, las preguntas por carpetas que ya existen.
    pub fn resolve_links(&mut self, op_id: u64, choice: i32) {
        let Some(idx) = self.active_ops.iter().position(|op| op.id == op_id) else {
            self.pending_dialog = None;
            return;
        };
        let Some(pf) = self.active_ops[idx].awaiting_folders.as_mut() else {
            self.pending_dialog = None;
            return;
        };
        match choice {
            0 => pf.plan.links.mode = LinkMode::Recreate,
            1 => pf.plan.links.mode = LinkMode::Skip,
            _ => {
                let Some(LinkContent::Ready { plan, .. }) =
                    pf.links.as_mut().map(|question| &mut question.content)
                else {
                    return;
                };
                std::mem::swap(&mut pf.plan, plan);
            }
        }
        pf.links = None;
        self.pending_dialog = None;
        if pf.conflicts.is_empty() {
            if let Some(pf) = self.active_ops[idx].awaiting_folders.take() {
                self.launch_resolved_folder_plan(idx, pf);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// `proyecto` con `a.txt` (1 byte) y `afuera` → carpeta externa con `c.txt` (3 bytes).
    fn fixture() -> Option<(tempfile::TempDir, PathBuf, PathBuf)> {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("proyecto");
        let outside = tmp.path().join("externa");
        let dest = tmp.path().join("dest");
        for dir in [&source, &outside, &dest] {
            std::fs::create_dir(dir).unwrap();
        }
        std::fs::write(source.join("a.txt"), b"a").unwrap();
        std::fs::write(outside.join("c.txt"), b"ccc").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(source.join("afuera"))
            .arg(&outside)
            .output()
            .is_ok_and(|output| output.status.success());
        made.then_some((tmp, source, dest))
    }

    fn copy(source: &Path, dest: &Path, config: &Path) -> OpsCtrl {
        let mut ctrl = OpsCtrl::new(config.to_path_buf());
        let request = naygo_core::ops::transfer(false, vec![source.into()], dest.into());
        ctrl.start_op(request, "Copiar".into(), true);
        ctrl
    }

    fn pump_until(ctrl: &mut OpsCtrl, mut ready: impl FnMut(&OpsCtrl) -> bool) {
        for _ in 0..10_000 {
            ctrl.pump_ops();
            if ready(ctrl) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("no llegó al estado esperado: {:?}", ctrl.dialog_vm());
    }

    fn asked(ctrl: &OpsCtrl) -> Option<u64> {
        match ctrl.pending_dialog {
            Some(OpDialog::Links { op_id }) => Some(op_id),
            _ => None,
        }
    }

    fn finished(ctrl: &OpsCtrl) -> bool {
        ctrl.active_ops.iter().all(|op| op.summary.is_some())
    }

    fn is_link(path: &Path) -> bool {
        std::fs::read_link(path).is_ok()
    }

    #[test]
    fn pregunta_con_el_tamano_recalculado_y_no_copia_nada_hasta_decidir() {
        let Some((tmp, source, dest)) = fixture() else {
            return;
        };
        let mut ctrl = copy(&source, &dest, tmp.path());
        pump_until(&mut ctrl, |c| {
            c.dialog_vm().links.content_state == 1
                && c.dialog_vm().links.samples[0].contains("externa")
        });
        let vm = ctrl.dialog_vm();
        assert_eq!(vm.kind, 8);
        assert_eq!((vm.links.count, vm.links.more), (1, 0));
        assert!(vm.links.samples[0].starts_with(r"proyecto\afuera"));
        assert_eq!(vm.links.uncreatable, 0, "una junction no pide permisos");
        let size =
            |bytes| naygo_core::format::format_size(bytes, naygo_core::format::SizeFormat::Auto);
        assert_eq!(
            [
                &vm.links.base_size,
                &vm.links.content_size,
                &vm.links.content_extra
            ],
            [&size(1), &size(4), &size(3)]
        );
        assert!(!dest.join("proyecto").exists());
        assert!(!ctrl.pump_ops(), "el timer sigue vivo mientras espera");
    }

    #[test]
    fn cada_opcion_hace_lo_que_dice() {
        for choice in 0..3 {
            let Some((tmp, source, dest)) = fixture() else {
                return;
            };
            let mut ctrl = copy(&source, &dest, tmp.path());
            pump_until(&mut ctrl, |c| c.dialog_vm().links.content_state == 1);
            let op_id = asked(&ctrl).unwrap();
            ctrl.resolve_links(op_id, choice);
            pump_until(&mut ctrl, finished);
            let summary = ctrl.active_ops[0].summary.as_ref().unwrap();
            assert_eq!(summary.count_failed(), 0, "{choice}: {summary:?}");
            let copied = dest.join("proyecto");
            assert!(copied.join("a.txt").exists());
            let link = copied.join("afuera");
            match choice {
                0 => assert!(is_link(&link) && link.join("c.txt").exists()),
                1 => assert!(!is_link(&link) && !link.exists()),
                _ => assert!(!is_link(&link) && link.join("c.txt").exists()),
            }
        }
    }

    #[test]
    fn el_contenido_no_se_puede_elegir_antes_de_medirlo() {
        let Some((tmp, source, dest)) = fixture() else {
            return;
        };
        let mut ctrl = copy(&source, &dest, tmp.path());
        pump_until(&mut ctrl, |c| asked(c).is_some());
        let op_id = asked(&ctrl).unwrap();
        let pf = ctrl.active_ops[0].awaiting_folders.as_mut().unwrap();
        let question = pf.links.as_mut().unwrap();
        question.content = LinkContent::TooLarge;
        question.content_rx = None;
        ctrl.resolve_links(op_id, 2);
        assert_eq!(asked(&ctrl), Some(op_id), "sigue preguntando");
    }

    #[test]
    fn despues_de_los_enlaces_pregunta_por_la_carpeta_que_ya_existe() {
        let Some((tmp, source, dest)) = fixture() else {
            return;
        };
        std::fs::create_dir(dest.join("proyecto")).unwrap();
        let mut ctrl = copy(&source, &dest, tmp.path());
        pump_until(&mut ctrl, |c| asked(c).is_some());
        let op_id = asked(&ctrl).unwrap();
        ctrl.resolve_links(op_id, 0);
        pump_until(&mut ctrl, |c| {
            matches!(c.pending_dialog, Some(OpDialog::FolderConflict { .. }))
        });
        ctrl.resolve_folder_conflict(op_id, 0, false);
        pump_until(&mut ctrl, finished);
        assert!(is_link(&dest.join("proyecto").join("afuera")));
    }

    #[test]
    fn cancelar_cierra_la_op_sin_copiar_y_mover_no_pregunta() {
        let Some((tmp, source, dest)) = fixture() else {
            return;
        };
        let mut ctrl = copy(&source, &dest, tmp.path());
        pump_until(&mut ctrl, |c| asked(c).is_some());
        let op_id = asked(&ctrl).unwrap();
        ctrl.cancel_folder_conflict(op_id);
        assert!(ctrl.pump_ops(), "nada queda pendiente");
        assert!(!dest.join("proyecto").exists());

        let request = naygo_core::ops::transfer(true, vec![source.clone()], dest.clone());
        ctrl.start_op(request, "Mover".into(), true);
        pump_until(&mut ctrl, |c| {
            assert_eq!(asked(c), None);
            finished(c)
        });
        assert!(is_link(&dest.join("proyecto").join("afuera")) && !source.exists());
    }
}
