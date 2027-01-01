// Naygo — regresión del cableado real de Configuración: los cambios que esperan al tick lo despiertan.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use super::*;
use crate::preview::{ViewCache, PREVIEW_DEBOUNCE};
use naygo_core::{
    i18n::{I18n, LangId},
    workspace::layout::Rect,
};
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

struct Setup {
    dir: tempfile::TempDir,
    ctrl: Rc<RefCell<WorkspaceCtrl>>,
    ui: AppWindow,
    cfg_win: Rc<ConfigWindow>,
    pack_result: crate::packs::PackOutcomeCallback,
    /// Veces que se despertó al tick y que se rehicieron las pestañas.
    wakes: Rc<Cell<usize>>,
    layouts: Rc<Cell<usize>>,
    /// Veces que se repintaron las filas de los paneles.
    rows: Rc<Cell<usize>>,
}

impl Setup {
    fn new() -> Self {
        slint::platform::set_platform(Box::new(Headless)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let ctrl = Rc::new(RefCell::new(WorkspaceCtrl::new_in(
            dir.path().to_path_buf(),
            dir.path().join("settings"),
        )));
        let ui = AppWindow::new().unwrap();
        let cfg_win = Rc::new(ConfigWindow::new().unwrap());
        let count = |cell: &Rc<Cell<usize>>| -> Rc<dyn Fn()> {
            let cell = cell.clone();
            Rc::new(move || cell.set(cell.get() + 1))
        };
        let (wakes, layouts, rows) = Default::default();
        let ctx = WireCtx {
            ctrl: ctrl.clone(),
            sync_rows: count(&rows),
            sync_layout: count(&layouts),
            start_timer: count(&wakes),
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
        let pack_result = Default::default();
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
            &pack_result,
        );
        Self {
            dir,
            ctrl,
            ui,
            cfg_win,
            pack_result,
            wakes,
            layouts,
            rows,
        }
    }

    /// Exige que todo lo que muestra textos ya hable `language`.
    fn assert_speaks(&self, language: &str) {
        let mut ctrl = self.ctrl.borrow_mut();
        assert_eq!(ctrl.config.settings.language.as_str(), language);
        assert_eq!(ctrl.config.i18n.active_lang().as_str(), language);
        let dir = self.dir.path().join("otra");
        let expected = I18n::load(&dir, &LangId::new(language));
        let accept = expected.t("slint.dialog.accept");
        assert_eq!(self.ui.global::<Tr>().get_dlg_accept(), accept);
        assert_eq!(self.cfg_win.global::<Tr>().get_dlg_accept(), accept);

        let started = std::time::Instant::now();
        ctrl.preview
            .set_wanted(Some("a.desconocido".into()), started);
        while ctrl.preview.last_view().is_none() {
            assert!(started.elapsed().as_secs() < 20);
            if ctrl.preview.should_start(started + PREVIEW_DEBOUNCE) {
                ctrl.preview.start();
            }
            ctrl.preview.poll();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let Some(ViewCache::Message(shown)) = ctrl.preview.last_view() else {
            panic!("se esperaba un aviso");
        };
        assert_eq!(
            shown,
            preview_msgs_from_config(&ctrl.config)
                .not_previewable
                .as_str()
        );
        assert_eq!(self.layouts.get(), 1, "los rótulos de las pestañas");
    }

    fn other_language(&self) -> &'static str {
        match self.ctrl.borrow().config.settings.language.as_str() {
            "de" => "es",
            _ => "de",
        }
    }
}

#[test]
fn changing_the_language_wakes_the_tick() {
    let setup = Setup::new();
    let other = setup.other_language();
    setup
        .cfg_win
        .global::<Cfg>()
        .invoke_set_language(other.into());
    setup.assert_speaks(other);
    assert_eq!(setup.wakes.get(), 1);
}

/// Las filas guardan el ícono ya teñido y los textos ya formateados: hay que rehacerlas al momento.
#[test]
fn what_the_rows_show_changes_right_away() {
    let setup = Setup::new();
    let actions = setup.cfg_win.global::<Cfg>();
    actions.invoke_set_theme("isgroth-nieve".into());
    assert_eq!(setup.rows.get(), 1);
    actions.invoke_set_icon_set("fluent".into());
    assert_eq!(setup.rows.get(), 2);
    actions.invoke_set_date_format(1);
    assert_eq!(setup.rows.get(), 3);
    actions.invoke_set_size_format(1);
    assert_eq!(setup.rows.get(), 4);
}

/// Restaurar pone en uso los valores de fábrica de su sección, y deshacer los que había.
#[test]
fn restoring_a_section_applies_it_and_can_be_undone() {
    let setup = Setup::new();
    let actions = setup.cfg_win.global::<Cfg>();
    let in_use = || {
        let c = setup.ctrl.borrow();
        let row = setup.cfg_win.global::<Theme>().get_row_bg();
        (c.ops.verify_after_copy, c.ops.ops_mode, row)
    };
    actions.invoke_set_theme("dark-blue".into());
    let factory = in_use();
    actions.invoke_set_ops_mode(1);
    setup.ctrl.borrow_mut().config.set_verify_after_copy(true);
    setup.ctrl.borrow_mut().sync_ops_mode();
    actions.invoke_set_theme("isgroth-nieve".into());
    let changed = in_use();
    assert!(factory.0 != changed.0 && factory.1 != changed.1 && factory.2 != changed.2);

    let built = actions.get_built();
    actions.invoke_restore_section(1);
    assert_eq!(in_use(), (factory.0, factory.1, changed.2));
    assert_ne!(actions.get_built(), built, "la sección se arma de nuevo");
    actions.invoke_undo_restore();
    assert_eq!(in_use(), changed);

    actions.invoke_restore_section(3);
    assert_eq!(in_use(), (changed.0, changed.1, factory.2));
    actions.invoke_undo_restore();
    assert_eq!(in_use(), changed);

    // Cambiar de sección o cerrar la ventana lo olvida.
    actions.invoke_restore_section(3);
    hide_config(&setup.cfg_win);
    actions.invoke_undo_restore();
    assert_eq!(in_use(), (changed.0, changed.1, factory.2));
}

#[test]
fn a_factory_reset_also_changes_the_language() {
    let setup = Setup::new();
    let default = naygo_core::config::Settings::default().language;
    // Antes estaba en otro.
    setup
        .ctrl
        .borrow_mut()
        .config
        .set_language(LangId::new("de"));
    setup.cfg_win.global::<Cfg>().invoke_factory_reset();
    setup.assert_speaks(default.as_str());
    assert_eq!(setup.wakes.get(), 1);
}

#[test]
fn an_imported_configuration_also_changes_the_language() {
    let setup = Setup::new();
    let other = setup.other_language();
    let mut fresh = crate::config_ctrl::ConfigCtrl::new(setup.dir.path().join("importada"));
    assert!(fresh.set_language(LangId::new(other)));
    let imported = crate::packs::ImportedTopic {
        data: crate::packs::ImportedTopicData::Config(Box::new(fresh)),
        skipped_platform_settings: Default::default(),
    };
    let apply = setup.pack_result.borrow().clone().unwrap();
    apply(crate::packs::PackOutcome::ImportTopic(Ok(imported)));
    setup.assert_speaks(other);
}
