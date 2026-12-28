// Naygo — regresión del cableado real de Configuración: los cambios que esperan al tick lo despiertan.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use super::*;
use naygo_core::workspace::layout::Rect;
use slint::platform::{
    software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    Platform, WindowAdapter,
};
use std::cell::Cell;

struct Headless;
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

#[test]
fn changing_the_language_wakes_the_tick() {
    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ctrl = Rc::new(RefCell::new(WorkspaceCtrl::new_in(
        tmp.path().to_path_buf(),
        tmp.path().join("settings"),
    )));
    let ui = AppWindow::new().unwrap();
    let cfg_win = Rc::new(ConfigWindow::new().unwrap());
    let wakes = Rc::new(Cell::new(0));
    let ctx = WireCtx {
        ctrl: ctrl.clone(),
        sync_rows: Rc::new(|| {}),
        sync_layout: Rc::new(|| {}),
        start_timer: Rc::new({
            let wakes = wakes.clone();
            move || wakes.set(wakes.get() + 1)
        }),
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
    let nothing: Rc<dyn Fn()> = Rc::new(|| {});
    let rearm: Rc<dyn Fn() -> Result<(), String>> = Rc::new(|| Ok(()));
    let pack_io = Rc::new(RefCell::new(crate::packs::PackIo::new(
        std::sync::Arc::new(|| {}),
    )));
    wire_config(
        &ui,
        &cfg_win,
        &ctx,
        ConfigRefreshCallbacks {
            refresh_config_vm: &nothing,
            refresh_toolbar_icons: &nothing,
            refresh_drives: &nothing,
            rearm_hotkey: &rearm,
        },
        &pack_io,
        &Default::default(),
    );
    let other = match ctrl.borrow().config.settings.language.as_str() {
        "en" => "es",
        _ => "en",
    };
    cfg_win.invoke_set_language(other.into());
    assert_eq!(ctrl.borrow().config.settings.language.as_str(), other);
    assert_eq!(wakes.get(), 1);
}
