// Naygo — pruebas del cableado real de Configuración → Extensiones, con la ventana y el almacén.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use crate::{
    callbacks_config::hide_config,
    extensions_io::tests::Gate,
    preview::extension_tests::{package, ID},
};
use slint::platform::{
    software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    Platform, WindowAdapter,
};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const SEED: [u8; 32] = [7; 32];

struct Headless;
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

struct Setup {
    dir: TempDir,
    ctrl: Rc<RefCell<WorkspaceCtrl>>,
    window: Rc<ConfigWindow>,
    refresh: DeferredCallback,
    /// Lo que la persona elige en el selector de archivos.
    picked: Rc<RefCell<Option<PathBuf>>>,
    wakes: Rc<Cell<usize>>,
}

impl Setup {
    fn new() -> Self {
        slint::platform::set_platform(Box::new(Headless)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut ctrl = WorkspaceCtrl::new_in(dir.path().into(), dir.path().join("config"));
        ctrl.keep_extension_profile_for_test();
        ctrl.config
            .set_language(naygo_core::i18n::LangId::new("es"));
        let ctrl = Rc::new(RefCell::new(ctrl));
        let wakes = Rc::new(Cell::new(0));
        let ctx = WireCtx {
            ctrl: ctrl.clone(),
            sync_rows: Rc::new(|| {}),
            sync_layout: Rc::new(|| {}),
            start_timer: Rc::new({
                let wakes = wakes.clone();
                move || wakes.set(wakes.get() + 1)
            }),
            area_of: Rc::new(|| naygo_core::workspace::layout::Rect {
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
        let window = Rc::new(ConfigWindow::new().unwrap());
        let refresh = DeferredCallback::default();
        let picked = Rc::new(RefCell::new(None));
        wire_extensions(&window, &ctx, &refresh, {
            let picked = picked.clone();
            move |_, texts| {
                assert!(!texts.title.is_empty() && !texts.filter.is_empty());
                picked.borrow().clone()
            }
        });
        Self {
            dir,
            ctrl,
            window,
            refresh,
            picked,
            wakes,
        }
    }

    fn ui(&self) -> ExtensionsUi<'_> {
        self.window.global::<ExtensionsUi>()
    }

    /// Lo que hace el tick hasta que el worker no debe nada.
    fn settle(&self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.ctrl.borrow().extensions_pending_for_test() {
            assert!(Instant::now() < deadline);
            if self.ctrl.borrow_mut().pump_extension_changes() {
                (self.refresh.borrow().as_ref().unwrap())();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn import(&self, bytes: &[u8]) {
        let path = self.dir.path().join("a.naygoext");
        std::fs::write(&path, bytes).unwrap();
        *self.picked.borrow_mut() = Some(path);
        self.ui().invoke_import();
        self.settle();
    }

    fn install(&self, id: &str, version: &str, types: &[&str]) {
        self.import(&package(id, SEED, version, types));
        self.ui().invoke_confirm();
        self.settle();
        let dialog = self.ui().get_dialog();
        assert_eq!(dialog.kind, 0, "{}", dialog.body);
    }

    fn versions(&self) -> Vec<String> {
        let rows = self.ui().get_rows();
        rows.iter().map(|row| row.version.to_string()).collect()
    }

    fn title(&self) -> String {
        self.ui().get_dialog().title.to_string()
    }
}

#[test]
fn entering_reads_what_is_installed() {
    let setup = Setup::new();
    assert_eq!(setup.ui().get_state(), 0);
    setup.ui().invoke_enter();
    assert!(setup.wakes.get() > 0, "el tick puede estar en reposo");
    setup.settle();
    assert_eq!(setup.ui().get_state(), 1);
    assert!(setup.versions().is_empty());

    // Lo guardó un Naygo más nuevo: no se sabe qué hay, y se dice.
    let extensions = setup.dir.path().join("config/extensions");
    std::fs::create_dir_all(&extensions).unwrap();
    let index = r#"{"schema":99,"extensions":[],"viewers":{}}"#;
    std::fs::write(extensions.join("index.json"), index).unwrap();
    setup.ui().invoke_enter();
    setup.settle();
    assert_eq!(setup.ui().get_state(), 2);
    assert!(setup.ui().get_failure().contains("más nueva"));
    std::fs::remove_file(extensions.join("index.json")).unwrap();
    setup.ui().invoke_enter();
    setup.settle();
    assert_eq!(setup.ui().get_state(), 1);
}

#[test]
fn importing_shows_the_sheet_and_installs_once() {
    let setup = Setup::new();
    setup.ui().invoke_import();
    assert_eq!(setup.ui().get_dialog().kind, 0, "no eligió ningún archivo");

    setup.import(&package(ID, SEED, "1.0.0", &["obj"]));
    let dialog = setup.ui().get_dialog();
    assert_eq!(dialog.kind, kind::SHEET, "{}", dialog.body);
    assert_eq!(dialog.title, "Instalar «Visor de prueba» 1.0.0");
    assert!(setup.versions().is_empty(), "todavía no se instala");

    setup.ui().invoke_confirm();
    assert_eq!(setup.ui().get_dialog().kind, kind::WAIT);
    setup.ui().invoke_confirm();
    assert_eq!(setup.ctrl.borrow().extension_jobs_for_test(), 1);
    setup.settle();
    assert_eq!(setup.ui().get_dialog().kind, 0);
    assert_eq!(setup.versions(), ["1.0.0"]);
}

#[test]
fn cancelling_installs_nothing() {
    let setup = Setup::new();
    setup.import(&package(ID, SEED, "1.0.0", &["obj"]));
    setup.ui().invoke_cancel();
    setup.ui().invoke_confirm();
    setup.settle();
    assert_eq!(setup.ui().get_dialog().kind, 0);
    assert!(setup.versions().is_empty());

    // Cancelar mientras se lee también descarta la ficha.
    setup.ui().invoke_import();
    assert_eq!(setup.ui().get_dialog().kind, kind::WAIT);
    setup.ui().invoke_cancel();
    setup.settle();
    assert_eq!(setup.ui().get_dialog().kind, 0);
}

#[test]
fn an_older_version_asks_twice() {
    let setup = Setup::new();
    setup.install(ID, "1.1.0", &["obj"]);
    setup.import(&package(ID, SEED, "1.0.0", &["obj"]));
    setup.ui().invoke_confirm();
    assert_eq!(setup.title(), "¿Volver a la versión 1.0.0?");
    assert!(setup.ui().get_dialog().danger);
    setup.settle();
    assert_eq!(setup.versions(), ["1.1.0"]);
    // Cancelar vuelve a la ficha.
    setup.ui().invoke_cancel();
    assert_eq!(setup.ui().get_dialog().kind, kind::SHEET);
    setup.ui().invoke_confirm();
    setup.ui().invoke_confirm();
    setup.settle();
    assert_eq!(setup.versions(), ["1.0.0"]);
}

#[test]
fn a_change_behind_the_sheet_asks_again() {
    let setup = Setup::new();
    setup.install(ID, "1.0.0", &["obj"]);
    setup.import(&package(ID, SEED, "1.1.0", &["obj"]));
    let store = naygo_core::extensions::store::Store::new(&setup.dir.path().join("config"));
    crate::preview::extension_tests::install(&store, SEED, "1.2.0", &["obj"]);
    setup.ui().invoke_confirm();
    setup.settle();
    let dialog = setup.ui().get_dialog();
    assert_eq!(dialog.kind, kind::SHEET);
    assert!(!dialog.alert.is_empty() && dialog.title.contains("de 1.2.0 a 1.1.0"));
    assert_eq!(
        store.load().unwrap().extensions[0]
            .manifest
            .version
            .to_string(),
        "1.2.0"
    );
}

#[test]
fn uninstalling_asks_first() {
    let setup = Setup::new();
    setup.install(ID, "1.0.0", &["raro"]);
    setup.ui().invoke_ask_uninstall(ID.into());
    let dialog = setup.ui().get_dialog();
    assert_eq!(dialog.title, "¿Desinstalar «Visor de prueba»?");
    assert!(dialog.danger && dialog.body.contains(".raro"));
    setup.ui().invoke_cancel();
    setup.settle();
    assert_eq!(setup.versions(), ["1.0.0"]);

    setup.ui().invoke_ask_uninstall(ID.into());
    setup.ui().invoke_confirm();
    setup.settle();
    assert!(setup.versions().is_empty());
    assert_eq!(setup.ui().get_state(), 1);
}

#[test]
fn the_switch_shows_what_was_saved() {
    let setup = Setup::new();
    setup.install(ID, "1.0.0", &["raro"]);
    let on = || setup.ui().get_rows().row_data(0).unwrap().on;
    setup.ui().invoke_set_enabled(ID.into(), false);
    assert!(on(), "todavía no se guarda");
    setup.settle();
    assert!(!on());
    setup.ui().invoke_set_enabled(ID.into(), true);
    setup.settle();
    assert!(on());
}

#[test]
fn each_type_can_change_its_viewer() {
    let setup = Setup::new();
    setup.install(ID, "1.0.0", &["raro"]);
    setup.install("cl.segunda.visor", "1.0.0", &["raro"]);
    setup.ui().invoke_open_types();
    let row = || setup.ui().get_types().row_data(0).unwrap();
    assert_eq!((row().ext.as_str(), row().current), (".raro", 1));
    setup.ui().invoke_set_viewer(0, 2);
    setup.settle();
    assert_eq!(row().current, 2);
    setup.ui().invoke_set_viewer(0, 0);
    setup.settle();
    assert_eq!((row().current, row().state), (0, 2));
    assert_eq!(setup.ui().get_dialog().kind, kind::TYPES, "sigue abierto");

    // Si no se puede guardar, se dice, y después el selector muestra lo que rige.
    let index = setup.dir.path().join("config/extensions/index.json");
    std::fs::write(&index, r#"{"schema":99}"#).unwrap();
    let before = setup.ui().get_types();
    setup.ui().invoke_set_viewer(0, 1);
    setup.settle();
    assert_eq!(setup.title(), "No se pudo guardar el cambio");
    setup.ui().invoke_cancel();
    assert_eq!(setup.ui().get_dialog().kind, kind::TYPES);
    assert_eq!(row().current, 0);
    assert!(
        setup.ui().get_types() != before,
        "un selector ya usado no sigue a su fila"
    );
}

#[test]
fn refused_packages_say_why() {
    let setup = Setup::new();
    setup.import(b"no es un paquete");
    let dialog = setup.ui().get_dialog();
    assert_eq!(
        (dialog.kind, dialog.title.as_str()),
        (kind::MESSAGE, "No se pudo instalar")
    );
    assert!(dialog.body.contains("no es una extensión de Naygo"));
    setup.ui().invoke_cancel();

    setup.install(ID, "1.0.0", &["obj"]);
    setup.import(&package(ID, [9; 32], "2.0.0", &["obj"]));
    assert!(setup
        .ui()
        .get_dialog()
        .body
        .contains("firmada por otro autor"));
}

#[test]
fn rows_keep_their_model() {
    let setup = Setup::new();
    let model = setup.ui().get_rows();
    setup.install(ID, "1.0.0", &["obj"]);
    setup.ui().invoke_set_enabled(ID.into(), false);
    setup.settle();
    assert!(setup.ui().get_rows() == model);
}

/// Deja el índice de una versión más nueva: ningún cambio se puede guardar.
fn break_index(setup: &Setup) {
    let index = setup.dir.path().join("config/extensions/index.json");
    std::fs::write(index, r#"{"schema":99}"#).unwrap();
}

#[test]
fn a_damaged_index_is_told_until_it_is_solved() {
    let setup = Setup::new();
    setup.install(ID, "1.0.0", &["obj"]);
    assert!(!setup.ui().get_damaged());
    let folder = setup.dir.path().join("config/extensions");
    let packages = || {
        let names = std::fs::read_dir(&folder).unwrap();
        names
            .filter(|one| one.as_ref().unwrap().path().extension() == Some("naygoext".as_ref()))
            .count()
    };
    let damage = || {
        std::fs::write(folder.join("index.json"), "{").unwrap();
        setup.ui().invoke_enter();
        setup.settle();
        assert!(setup.ui().get_damaged() && setup.versions().is_empty());
    };
    damage();
    // Otra extensión no borra la que se perdió ni apaga el aviso.
    setup.install("cl.otra.x", "1.0.0", &["raro"]);
    assert!(setup.ui().get_damaged() && packages() == 2);
    setup.install(ID, "1.0.0", &["obj"]);
    assert!(!setup.ui().get_damaged() && packages() == 2);
    // O se descartan, pero se pregunta antes.
    damage();
    setup.ui().invoke_forget_lost();
    let dialog = setup.ui().get_dialog();
    assert_eq!(dialog.confirm, "Borrar esos paquetes");
    assert!(dialog.danger && dialog.cancels);
    setup.ui().invoke_cancel();
    setup.settle();
    assert!(setup.ui().get_damaged() && packages() == 2);

    setup.ui().invoke_forget_lost();
    setup.ui().invoke_confirm();
    setup.settle();
    assert_eq!(setup.ui().get_dialog().kind, 0);
    assert!(!setup.ui().get_damaged() && packages() == 0);
}

#[test]
fn an_answer_only_closes_its_own_wait() {
    static GATE: Gate = Gate::new();
    let setup = Setup::new();
    setup.install(ID, "1.0.0", &["obj"]);
    break_index(&setup);
    let mut ctrl = setup.ctrl.borrow_mut();
    ctrl.restart_extension_io_for_test(|_, _| GATE.stuck());
    drop(ctrl);
    // Un cambio que va a fallar, y una lectura que sigue en curso.
    setup.ui().invoke_set_enabled(ID.into(), false);
    setup.ui().invoke_import();
    assert_eq!(setup.ui().get_dialog().kind, kind::WAIT);
    let deadline = Instant::now() + Duration::from_secs(20);
    while setup.ui().get_dialog().kind != kind::MESSAGE {
        assert!(Instant::now() < deadline);
        if setup.ctrl.borrow_mut().pump_extension_changes() {
            (setup.refresh.borrow().as_ref().unwrap())();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    setup.ui().invoke_cancel();
    let below = setup.ui().get_dialog().kind;
    GATE.release();
    setup.settle();
    assert_eq!(below, kind::WAIT, "la lectura sigue en curso");
    assert_eq!(setup.title(), "No se pudo instalar");
}

#[test]
fn an_install_that_no_one_waits_for_does_not_bring_back_its_sheet() {
    let setup = Setup::new();
    setup.install(ID, "1.0.0", &["obj"]);
    setup.import(&package(ID, SEED, "1.1.0", &["obj"]));
    let store = naygo_core::extensions::store::Store::new(&setup.dir.path().join("config"));
    crate::preview::extension_tests::install(&store, SEED, "1.2.0", &["obj"]);
    setup.ui().invoke_confirm();
    setup.ui().invoke_cancel();
    setup.settle();
    // No se instaló, y se dice por qué.
    let dialog = setup.ui().get_dialog();
    assert_eq!(
        (dialog.kind, dialog.title.as_str()),
        (kind::MESSAGE, "No se pudo instalar")
    );
    assert!(dialog.body.contains("no se instaló nada"));
}

#[test]
fn closing_the_window_discards_what_was_open() {
    let setup = Setup::new();
    setup.import(&package(ID, SEED, "1.0.0", &["obj"]));
    assert_eq!(setup.ui().get_dialog().kind, kind::SHEET);
    hide_config(&setup.window);
    assert_eq!(setup.ui().get_dialog().kind, 0);
    setup.ui().invoke_confirm();
    // También una lectura en curso.
    setup.ui().invoke_import();
    hide_config(&setup.window);
    setup.settle();
    assert_eq!(setup.ui().get_dialog().kind, 0);
    assert!(setup.versions().is_empty());
}
