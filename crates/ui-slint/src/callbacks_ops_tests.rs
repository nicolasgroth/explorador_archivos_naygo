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
    let ui = wired_window(&ctrl);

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

/// Ventana con los callbacks de operaciones conectados a `ctrl`.
fn wired_window(ctrl: &Rc<RefCell<WorkspaceCtrl>>) -> AppWindow {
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
    ui
}

/// El nombre del programa puede llegar con «Elementos de la operación» ya abierto: cambia esa fila
/// en la misma lista (reemplazarla perdería la posición), y solo si es la operación que se muestra.
#[cfg(windows)]
#[test]
fn el_nombre_que_llega_tarde_actualiza_la_lista_abierta() {
    use naygo_core::ops::{in_use::FileUser, OpItem, OpOutcome, OpSummary};
    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ctrl = Rc::new(RefCell::new(WorkspaceCtrl::new_in(
        tmp.path().join("base"),
        tmp.path().join("settings"),
    )));
    let in_use = std::io::Error::from_raw_os_error(32).to_string();
    for id in [7, 8] {
        let mut op = crate::ops_ctrl::test_active_op(id);
        op.rx = None;
        op.summary = Some(OpSummary {
            items: ["a.docx", "b.docx"]
                .map(|name| OpItem::new(name.into(), OpOutcome::Failed(in_use.clone()), None))
                .to_vec(),
            ..Default::default()
        });
        ctrl.borrow_mut().ops.active_ops.push(op);
    }
    let ui = wired_window(&ctrl);
    let detail = |row: usize| ui.get_op_file_list().row_data(row).unwrap().detail;
    let arrives = |op: u64| {
        let word = FileUser {
            name: "Word".into(),
            service: false,
        };
        ctrl.borrow_mut().ops.answer_file_users(op, 1, vec![word]);
        let updated = ctrl.borrow_mut().ops.take_file_users_updated();
        assert_eq!(updated, [op]);
        refresh_open_file_list(&ui, &ctrl.borrow(), &updated);
    };
    ui.invoke_op_show_files(7);
    let shown = ui.get_op_file_list();
    arrives(8);
    assert_eq!(detail(1), in_use, "la lista abierta es de otra operación");
    arrives(7);
    assert_eq!(detail(0), in_use);
    let expected = ctrl.borrow().config.t("ops.in_use.close");
    assert_eq!(detail(1), expected.replace("{names}", "Word"));
    assert_eq!(ui.get_op_file_list(), shown, "es la misma lista");
}
