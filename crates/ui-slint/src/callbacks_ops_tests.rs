// Naygo — regresión del cableado real de los diálogos de operaciones.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use super::*;
use crate::ops_ctrl::OpDialog;
use crate::workspace_ctrl::WorkspaceCtrl;
use naygo_core::ops::{self, JournalWriter, OpJournal};
use naygo_core::workspace::layout::Rect;
use slint::platform::{
    software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    Platform, WindowAdapter,
};
use std::{cell::RefCell, time::Duration};

struct Headless;
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

/// Los botones del diálogo de Retomar refrescan la ventana al final: el refresco vuelve a pedir el
/// controlador, así que el callback no puede tenerlo tomado.
#[test]
fn retomar_y_descartar_sueltan_el_controlador_antes_de_refrescar() {
    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let (base, settings) = (tmp.path().join("base"), tmp.path().join("settings"));
    let destination = tmp.path().join("destino");
    for dir in [&base, &settings, &destination] {
        std::fs::create_dir_all(dir).unwrap();
    }
    for name in ["descartada", "retomada"] {
        let source = base.join(format!("{name}.txt"));
        std::fs::write(&source, name).unwrap();
        let req = ops::transfer(false, vec![source], destination.clone());
        let plan = ops::plan(&req).unwrap();
        let journal = OpJournal::new(name.into(), req.kind, req.conflict, plan);
        drop(JournalWriter::new(&settings, journal));
    }
    let ctrl = Rc::new(RefCell::new(WorkspaceCtrl::new_in(base, settings.clone())));
    ctrl.borrow_mut().ops.scan_resume();
    for _ in 0..4000 {
        ctrl.borrow_mut().ops.pump_ops();
        if ctrl.borrow().ops.pending_dialog.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(matches!(
        ctrl.borrow().ops.pending_dialog,
        Some(OpDialog::Resume { .. })
    ));
    let ui = AppWindow::new().unwrap();
    let refresh: Rc<dyn Fn()> = {
        let ctrl = ctrl.clone();
        Rc::new(move || drop(ctrl.borrow()))
    };
    let ctx = WireCtx {
        ctrl: ctrl.clone(),
        sync_rows: refresh.clone(),
        sync_layout: refresh.clone(),
        start_timer: refresh,
        area_of: Rc::new(|| Rect {
            x: 0.,
            y: 0.,
            w: 1000.,
            h: 700.,
        }),
        palette_cmds: Default::default(),
        palette_cmd_indices: Default::default(),
        pending_eject: Default::default(),
        pending_eject_panes: Default::default(),
        pending_undo: Default::default(),
    };
    wire_ops(&ui, &ctx);

    ui.invoke_resume_decide("descartada".into(), 1);
    let left = ops::scan(&settings);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, "retomada");

    ui.invoke_resume_decide("no existe".into(), 0);
    ui.invoke_resume_decide("retomada".into(), 0);
    assert!(ctrl.borrow().ops.pending_dialog.is_none());
    for _ in 0..4000 {
        ctrl.borrow_mut().ops.pump_ops();
        if ctrl.borrow().ops.active_ops[0].summary.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(destination.join("retomada.txt").exists());
    assert!(!destination.join("descartada.txt").exists());
    assert!(ops::scan(&settings).is_empty());
}
