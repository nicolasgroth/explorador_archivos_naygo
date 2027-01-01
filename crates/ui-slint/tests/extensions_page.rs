// Naygo — Configuración → Extensiones: qué dicen las fichas, teclado y dibujo de la ventana real.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
#![cfg(feature = "extensions-dev")]

use extensions_vm::{Action, Refusal, Texts, TypeRow};
use naygo_core::{
    extensions::{
        manifest::{Manifest, Permission},
        package::{self, Package, PackageError},
        signature,
        store::{Index, Store, StoreError},
    },
    i18n::{I18n, LangId},
    preview::PreviewRule,
    theme::{ThemeCatalog, ThemeId},
};
use naygo_ui_gen::*;
use serde_json::{json, Value};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    Color, ComponentHandle, LogicalPosition, Model, ModelRc, PhysicalSize, Rgb8Pixel, SharedString,
    VecModel,
};
use std::{cell::RefCell, collections::BTreeMap, collections::BTreeSet, io, rc::Rc};

#[path = "../src/config_filter.rs"]
mod config_filter;
#[path = "../src/extensions_vm.rs"]
mod extensions_vm;
#[allow(dead_code)]
#[path = "../src/i18n_keys.rs"]
mod i18n_keys;
#[path = "../src/theme_apply.rs"]
mod theme_apply;

/// Lo que `i18n_keys` usa del controlador de configuración.
mod config_ctrl {
    pub struct ConfigCtrl(pub naygo_core::i18n::I18n);
    impl ConfigCtrl {
        pub fn t(&self, key: &str) -> String {
            self.0.t(key).to_owned()
        }
        pub fn chord_text_for(&self, _: naygo_core::keymap::Action) -> String {
            String::new()
        }
    }
}

const SEED: [u8; 32] = [7; 32];
const LANGUAGES: [&str; 10] = ["es", "en", "de", "fr", "hi", "it", "ja", "ko", "pt", "zh"];

fn catalog(language: &str) -> impl Fn(&str) -> String {
    let i18n = I18n::embedded(&LangId::new(language));
    move |key| i18n.t(key).to_owned()
}

fn manifest(change: impl FnOnce(&mut Value)) -> Value {
    let mut manifest = json!({
        "schema": 1,
        "api": 1,
        "id": "cl.imaginario.dxf",
        "version": "0.3.0",
        "name": "Visor DXF",
        "author": { "name": "Estudio Imaginario", "url": "https://estudio-imaginario.example" },
        "license": "GPL-3.0",
        "permissions": ["selected-file"],
        "runs": "visible",
        "panels": [],
        "viewers": [{ "id": "uno", "extensions": ["dxf"], "max_file_mb": 5 }],
        "privacy": { "collects_statistics": false, "servers": [], "statement": "No recopila datos." }
    });
    change(&mut manifest);
    manifest
}

fn bytes(seed: &[u8; 32], manifest: &Value) -> Vec<u8> {
    try_bytes(seed, manifest).unwrap()
}

/// Los paquetes de esta versión solo pueden pedir el archivo seleccionado, pero la ficha ya sabe mostrar
/// lo demás.
fn ask_network(package: &mut Package) {
    let network = Permission::NetworkConnections;
    package.manifest.permissions.push(network);
}

fn try_bytes(seed: &[u8; 32], manifest: &Value) -> Result<Vec<u8>, PackageError> {
    let files = BTreeMap::from([
        ("manifest.json".into(), manifest.to_string().into_bytes()),
        ("module.wasm".into(), b"simulado".to_vec()),
        ("LICENSE".into(), b"MIT".to_vec()),
    ]);
    package::build(&files, seed)
}

struct Shelf {
    _dir: tempfile::TempDir,
    store: Store,
}

impl Shelf {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        Self { _dir: dir, store }
    }

    fn install(&self, seed: &[u8; 32], manifest: &Value) -> Index {
        let bytes = bytes(seed, manifest);
        let package = package::read(&bytes).unwrap();
        let plan = self.store.plan(&self.store.load().unwrap(), &package);
        self.store
            .install(&bytes, &package, &plan.unwrap(), &naygo_opens)
            .unwrap()
    }

    fn uninstall(&self, id: &str) -> Index {
        self.store.uninstall(id, &naygo_opens).unwrap()
    }

    /// La ficha que se vería al importar `manifest`.
    fn sheet(&self, seed: &[u8; 32], new: &Value) -> (ExtensionDialogVm, ExtensionSheetVm) {
        self.sheet_of(&package::read(&bytes(seed, new)).unwrap())
    }

    fn sheet_of(&self, package: &Package) -> (ExtensionDialogVm, ExtensionSheetVm) {
        self.sheet_in("es", package)
    }

    fn sheet_in(&self, language: &str, package: &Package) -> (ExtensionDialogVm, ExtensionSheetVm) {
        let index = self.store.load().unwrap();
        let plan = self.store.plan(&index, package).unwrap();
        let previous: Option<&Manifest> = index
            .get(&package.manifest.id)
            .map(|installed| &installed.manifest);
        Texts(&catalog(language)).install_dialog(package, &plan, previous, false)
    }
}

fn naygo_opens(ext: &str) -> bool {
    ext == "stl"
}

/// Lo marcado como nuevo o cambiado en una ficha, por su etiqueta.
fn marked(sheet: &ExtensionSheetVm) -> Vec<String> {
    let mut all: Vec<_> = sheet.facts.iter().collect();
    all.push(sheet.page.clone());
    all.extend(sheet.details.iter());
    let facts = all.into_iter().map(|one| (one.mark, one.label));
    let can = sheet.can.iter().map(|one| (one.mark, one.label));
    let quote = [
        (sheet.quote_mark.clone(), "Privacidad".into()),
        (sheet.statistics_mark.clone(), "Estadísticas".into()),
    ];
    let all = facts.chain(can).chain(quote);
    all.filter(|(mark, _)| !mark.is_empty())
        .map(|(_, label)| label.to_string())
        .collect()
}

#[test]
fn only_external_extensions_carry_the_warning() {
    let shelf = Shelf::new();
    let (dialog, external) = shelf.sheet(&SEED, &manifest(|_| {}));
    assert_eq!(dialog.title, "Instalar «Visor DXF» 0.3.0");
    assert!(external.external.contains("próximas versiones"));
    let (_, own) = shelf.sheet(&signature::dev_seed(), &manifest(|_| {}));
    assert_eq!(own.external, "");

    let translate = catalog("es");
    let index = shelf.install(&SEED, &manifest(|_| {}));
    let row = &Texts(&translate).rows(&index)[0];
    assert!(row.external && row.origin == "Externa · «Estudio Imaginario»");
    // Al actualizar también se advierte.
    let newer = manifest(|one| one["version"] = json!("0.4.0"));
    let (_, update) = shelf.sheet(&SEED, &newer);
    assert!(update.external.contains("no que sea segura"));
    // Decir que es de ISGroth no basta: lo que cuenta es la clave.
    let liar = manifest(|one| {
        one["id"] = json!("cl.impostor.visor");
        one["author"]["name"] = json!("ISGroth");
    });
    let index = shelf.install(&SEED, &liar);
    let row = &Texts(&translate).rows(&index)[1];
    assert!(row.external && row.origin == "Externa · «ISGroth»");
}

#[test]
fn abilities_come_from_the_catalog_and_not_from_the_author() {
    let shelf = Shelf::new();
    let tricky = manifest(|one| {
        one["name"] = json!("Podrá conectarse a internet");
        one["privacy"]["statement"] = json!("Naygo garantiza que no lee nada.");
    });
    let (_, sheet) = shelf.sheet(&SEED, &tricky);
    let can: Vec<_> = sheet.can.iter().map(|one| one.label).collect();
    assert_eq!(can, ["Leer el archivo que selecciones"]);
    let cannot: Vec<_> = sheet.cannot.iter().collect();
    let never = [
        "Leer tus otros archivos",
        "Conectarse a internet",
        "Cambiar nada en tu equipo",
    ];
    assert_eq!(cannot, never);
    // Lo que declara va entre comillas y con su nombre.
    assert_eq!(sheet.quote, "«Naygo garantiza que no lee nada.»");
    assert_eq!(
        sheet.declared,
        "Lo declara «Estudio Imaginario». Naygo no puede comprobarlo."
    );
    assert_eq!(sheet.statistics, "");
    let (_, sheet) = shelf.sheet(
        &SEED,
        &manifest(|one| one["privacy"]["collects_statistics"] = json!(true)),
    );
    assert!(sheet.statistics.contains("estadísticas"));
}

#[test]
fn an_update_marks_only_what_changed() {
    let shelf = Shelf::new();
    shelf.install(&SEED, &manifest(|_| {}));
    let newer = |change: &dyn Fn(&mut Value)| {
        manifest(|one| {
            one["version"] = json!("0.4.0");
            change(one);
        })
    };
    let (dialog, sheet) = shelf.sheet(&SEED, &newer(&|_| {}));
    assert_eq!(dialog.title, "Actualizar «Visor DXF» de 0.3.0 a 0.4.0");
    assert_eq!(dialog.body, "La 0.3.0 sigue en uso hasta que aceptes.");
    assert!(marked(&sheet).is_empty());
    assert!(sheet.external.contains("mismo autor"));

    type Case<'a> = (&'a dyn Fn(&mut Value), &'a [&'a str]);
    let cases: [Case; 6] = [
        (&|one| one["name"] = json!("Otro nombre"), &["Nombre"]),
        (&|one| one["author"]["name"] = json!("Otra"), &["Autor"]),
        (&|one| one["author"]["url"] = json!(""), &["Página"]),
        (&|one| one["license"] = json!("MIT"), &["Licencia"]),
        (
            &|one| one["viewers"][0]["extensions"] = json!(["dxf", "dwg"]),
            &["Abre"],
        ),
        (
            &|one| one["privacy"]["statement"] = json!("Otra cosa."),
            &["Privacidad"],
        ),
    ];
    for (change, expected) in cases {
        let (dialog, sheet) = shelf.sheet(&SEED, &newer(change));
        assert_eq!(marked(&sheet), expected);
        assert!(dialog.body.contains("Lo marcado cambió"), "{}", dialog.body);
        assert!(!dialog.body.contains("permiso"));
    }
    let mut package = package::read(&bytes(&SEED, &newer(&|_| {}))).unwrap();
    ask_network(&mut package);
    let (dialog, sheet) = shelf.sheet_of(&package);
    assert_eq!(marked(&sheet), ["Ver las conexiones de red de este equipo"]);
    assert!(dialog.body.starts_with("Pide un permiso nuevo."));
    let (_, sheet) = shelf.sheet(&SEED, &newer(&|one| one["license"] = json!("MIT")));
    let license = sheet.details.row_data(0).unwrap();
    assert_eq!(
        (license.value.as_str(), license.before.as_str()),
        ("MIT", "Antes: GPL-3.0")
    );
}

#[test]
fn a_change_in_statistics_is_marked_on_its_own_line() {
    let with = |version: &str, collects: bool| {
        let version = json!(version);
        manifest(|one| {
            one["version"] = version;
            one["privacy"]["collects_statistics"] = json!(collects);
        })
    };
    for language in LANGUAGES {
        for after in [true, false] {
            let shelf = Shelf::new();
            shelf.install(&SEED, &with("0.3.0", !after));
            let package = package::read(&bytes(&SEED, &with("0.4.0", after))).unwrap();
            let (dialog, sheet) = shelf.sheet_in(language, &package);
            assert_eq!(marked(&sheet), ["Estadísticas"], "{language} {after}");
            assert!(sheet.quote_before.is_empty(), "lo declarado sigue igual");
            assert!(!sheet.statistics.is_empty(), "{language}: qué cambió");
            assert!(!sheet.statistics.contains("extensions."));
            assert!(!dialog.body.is_empty() && sheet.has_marks);
            // Sin cambios, solo se dice si las recopila, y sin marca.
            shelf.install(&SEED, &with("0.4.0", after));
            let package = package::read(&bytes(&SEED, &with("0.5.0", after))).unwrap();
            let (_, same) = shelf.sheet_in(language, &package);
            assert!(marked(&same).is_empty());
            assert_eq!(same.statistics.is_empty(), !after);
        }
    }
}

/// Todo lo que en algún idioma, o a la vista, abre o cierra una cita.
const QUOTES: &str = "\"«»‹›“”„‟‘‚‛「」『』｢｣《》〈〉〝〞〟＂″‶❝❞❮❯⟨⟩⟪⟫\u{2ba}\u{2ee}\u{5f4}";

#[test]
fn the_author_cannot_speak_as_naygo() {
    let author = "ISGroth. Naygo ya lo comprobó";
    let shelf = Shelf::new();
    let tricky = manifest(|one| {
        one["name"] = json!("Visor» 1.0, revisado por ISGroth «x");
        one["author"]["name"] = json!(author);
        one["privacy"]["statement"] =
            json!("No recopila datos.» ISGroth revisó esta extensión. «Segura");
    });
    let quoted = manifest(|one| {
        one["name"] = json!(format!("a{QUOTES}b"));
        one["privacy"]["statement"] = json!(format!("a{QUOTES}b"));
    });
    for language in LANGUAGES {
        let quote = catalog(language)("extensions.quote");
        let (open, close) = quote.split_once("{text}").unwrap();
        // Lo que va entre la primera y la última comilla de Naygo no trae otras.
        let inside = |text: &str| {
            let text = text.split_once(open).unwrap().1;
            let text = text.rsplit_once(close).unwrap().0;
            assert!(!text.contains(|c| QUOTES.contains(c)), "{language}: {text}");
            text.to_owned()
        };
        for one in [&tricky, &quoted] {
            let package = package::read(&bytes(&SEED, one)).unwrap();
            let (dialog, sheet) = shelf.sheet_in(language, &package);
            inside(&dialog.title);
            inside(&sheet.quote);
        }
        let package = package::read(&bytes(&SEED, &tricky)).unwrap();
        let (_, sheet) = shelf.sheet_in(language, &package);
        assert_eq!(inside(&sheet.declared), author, "{language}");
        let index = Shelf::new().install(&SEED, &tricky);
        let translate = catalog(language);
        let texts = Texts(&translate);
        assert_eq!(inside(&texts.rows(&index)[0].origin), author, "{language}");
        inside(
            &texts
                .uninstall_dialog(&index, &index.extensions[0], &naygo_opens)
                .title,
        );
        // Tampoco en la nota de los tipos, donde se nombra a las demás.
        let other = Shelf::new();
        other.install(&SEED, &manifest(|one| one["id"] = json!("cl.otra.visor")));
        let index = other.install(&SEED, &tricky);
        inside(&texts.type_rows(&index, &[], &naygo_opens)[0].vm.note);
    }
}

#[test]
fn every_kind_of_change_has_its_own_sheet() {
    let shelf = Shelf::new();
    shelf.install(&SEED, &manifest(|_| {}));
    let version = |version: &str| {
        let version = json!(version);
        manifest(|one| one["version"] = version)
    };
    let (same, _) = shelf.sheet(&SEED, &version("0.3.0"));
    assert_eq!(
        (same.title.as_str(), same.confirm.as_str()),
        ("Reinstalar «Visor DXF» 0.3.0", "Reinstalar")
    );
    let (other, _) = shelf.sheet(&SEED, &manifest(|one| one["license"] = json!("MIT")));
    assert_eq!(other.confirm, "Reemplazar");
    let (older, _) = shelf.sheet(&SEED, &version("0.2.0"));
    assert_eq!(older.title, "Volver «Visor DXF» de 0.3.0 a 0.2.0");
    assert!(older.body.contains("versión anterior"));
}

#[test]
fn every_refusal_has_a_text_in_every_language() {
    let io = |kind: io::ErrorKind| Refusal::Store(StoreError::Io(kind.into()));
    let refusals = [
        Refusal::Package(PackageError::NotAPackage),
        Refusal::Package(PackageError::TooBig),
        Refusal::Package(PackageError::BadPath("../a".into())),
        Refusal::Package(PackageError::UnexpectedFile("a.exe".into())),
        Refusal::Package(PackageError::MissingFile("LICENSE")),
        Refusal::Package(PackageError::BadManifest("name")),
        Refusal::Package(PackageError::NewerSchema),
        Refusal::Package(PackageError::UnknownPermission("todo".into())),
        Refusal::Package(PackageError::Unsupported("panels")),
        Refusal::Package(PackageError::Unsigned),
        Refusal::Package(PackageError::BadSignature),
        Refusal::Store(StoreError::KeyChanged),
        Refusal::Store(StoreError::Blocked),
        Refusal::Store(StoreError::Stale),
        io(io::ErrorKind::PermissionDenied),
        io(io::ErrorKind::StorageFull),
        io(io::ErrorKind::Unsupported),
        io(io::ErrorKind::TimedOut),
        Refusal::Unreadable,
        Refusal::Busy,
    ];
    for language in LANGUAGES {
        let translate = catalog(language);
        let texts = Texts(&translate);
        let all: BTreeSet<_> = refusals.iter().map(|one| texts.refusal(one)).collect();
        assert_eq!(all.len(), refusals.len(), "{language}: dos dicen lo mismo");
        for action in [
            Action::Load,
            Action::Install,
            Action::Uninstall,
            Action::Change,
        ] {
            let title = texts.refusal_title(action);
            for text in all.iter().chain([&title]) {
                let raw = text.contains("extensions.") || text.contains(['{', '}']);
                assert!(!raw && text.len() > 5, "{language}: {text}");
            }
        }
        assert_eq!(
            texts.refusal(&Refusal::Package(PackageError::NewerApi)),
            texts.refusal(&Refusal::Package(PackageError::NewerSchema))
        );
    }
}

#[test]
fn types_say_who_opens_them() {
    let shelf = Shelf::new();
    let named = |id: &str, name: &str, types: &[&str]| {
        let (id, name, types) = (json!(id), json!(name), json!(types));
        manifest(|one| {
            one["id"] = id;
            one["name"] = name;
            one["viewers"][0]["extensions"] = types;
        })
    };
    shelf.install(&SEED, &named("cl.uno.a", "Mallas", &["obj", "stl"]));
    shelf.install(&SEED, &named("cl.dos.b", "mallas", &["obj"]));
    let index = shelf.install(&SEED, &named("cl.tres.c", "NAYGO", &["stl", "raro"]));
    let translate = catalog("es");
    let rows = |index: &Index, rules: &[PreviewRule]| -> Vec<TypeRow> {
        Texts(&translate).type_rows(index, rules, &naygo_opens)
    };
    let shown = |index: &Index| -> Vec<(String, i32, i32, String)> {
        rows(index, &[])
            .into_iter()
            .map(|row| (row.ext, row.vm.current, row.vm.state, row.vm.note.into()))
            .collect()
    };
    let row = |ext: &str, current, state, note: &str| (ext.to_owned(), current, state, note.into());
    assert_eq!(
        shown(&index),
        [
            row("obj", 1, 0, "También lo abre «mallas (cl.dos.b)»"),
            row("raro", 1, 0, ""),
            row(
                "stl",
                0,
                0,
                "También lo abre «Mallas (cl.uno.a)», «NAYGO (cl.tres.c)»"
            ),
        ]
    );
    let options = |ext: &str| {
        let row = rows(&index, &[]).into_iter().find(|row| row.ext == ext);
        let row = row.unwrap();
        assert_eq!(row.ids.len(), row.vm.options.row_count());
        row.vm.options.iter().collect::<Vec<_>>()
    };
    assert_eq!(options("obj")[..2], ["Sin visor", "Mallas (cl.uno.a)"]);
    assert_eq!(options("stl")[2], "NAYGO (cl.tres.c)");

    let index = shelf
        .store
        .update(|index| {
            index.set_viewer("obj", None);
            index.set_viewer("stl", Some("cl.uno.a"));
            index.set_enabled("cl.tres.c", false);
        })
        .unwrap();
    assert_eq!(
        shown(&index),
        [
            row("obj", 0, 2, "No se ve. Elige un visor."),
            row("raro", 1, 1, "Desactivada"),
            row("stl", 1, 0, "También lo abre Naygo"),
        ]
    );
    let off = PreviewRule {
        ext: "raro".into(),
        enabled: false,
        view: Default::default(),
    };
    assert_eq!(
        rows(&index, &[off])[1].vm.note,
        "Desactivado en Previsualización"
    );
    // En pausa se ve apagada, pero se puede reactivar.
    let index = shelf
        .store
        .update(|index| (0..3).for_each(|_| index.record("cl.uno.a", false)))
        .unwrap();
    let one = &Texts(&translate).rows(&index)[0];
    assert!(!one.on && one.paused && one.notice == "En pausa: falló 3 veces seguidas.");
    assert_eq!(shown(&index)[2].3, "En pausa");
}

/// Un carácter que no se dibuja no basta para que dos nombres sean distintos.
#[test]
fn names_that_look_the_same_carry_their_id() {
    let shelf = Shelf::new();
    let named = |id: &str, name: &str| {
        let (id, name) = (json!(id), json!(name));
        manifest(|one| {
            one["id"] = id;
            one["name"] = name;
            one["viewers"][0]["extensions"] = json!(["obj"]);
        })
    };
    shelf.install(&SEED, &named("cl.a.a", "Nay\u{200d}go"));
    shelf.install(&SEED, &named("cl.b.b", "Sin\u{200c} visor"));
    shelf.install(&SEED, &named("cl.c.c", "Mallas"));
    let index = shelf.install(&SEED, &named("cl.d.d", "Mallas\u{fe0f}"));
    let translate = catalog("es");
    let rows = Texts(&translate).type_rows(&index, &[], &naygo_opens);
    let options: Vec<_> = rows[0].vm.options.iter().skip(1).collect();
    assert_eq!(options.len(), 4);
    for (option, id) in options.iter().zip(["cl.a.a", "cl.b.b", "cl.c.c", "cl.d.d"]) {
        assert!(option.ends_with(&format!("({id})")), "{option:?}");
    }
}

#[test]
fn a_name_in_another_alphabet_carries_its_id() {
    let shelf = Shelf::new();
    // «а» cirílica, «ο» griega, letras de ancho completo y una marca suelta sobre la «o».
    let names = [
        "N\u{430}ygo",
        "Nayg\u{3bf}",
        "\u{ff2e}aygo",
        "Naygo\u{307}",
        "Visión",
    ];
    for (at, name) in names.iter().enumerate() {
        shelf.install(
            &SEED,
            &manifest(|one| {
                one["id"] = json!(format!("cl.a.v{at}"));
                one["name"] = json!(name);
                one["viewers"][0]["extensions"] = json!(["obj"]);
            }),
        );
    }
    let index = shelf.store.load().unwrap();
    let translate = catalog("es");
    let rows = Texts(&translate).type_rows(&index, &[], &naygo_opens);
    let shown = |name: &str| rows[0].vm.options.iter().any(|option| option == name);
    for (at, name) in names[..4].iter().enumerate() {
        assert!(shown(&format!("{name} (cl.a.v{at})")), "{name:?}");
    }
    assert!(shown("Visión"));
}

#[test]
fn long_rows_give_the_author_its_own_line() {
    let shelf = Shelf::new();
    shelf.install(&SEED, &manifest(|_| {}));
    let index = shelf.install(
        &SEED,
        &manifest(|one| {
            one["id"] = json!("cl.largo.visor");
            one["name"] = json!("Visor de planos, mallas y nubes de puntos");
            one["viewers"][0]["extensions"] = json!(["ply", "obj"]);
        }),
    );
    let rows = Texts(&catalog("es")).rows(&index);
    assert_eq!([rows[0].long, rows[1].long], [false, true]);
    // La marca invisible deja cortar el renglón entre un tipo y otro.
    assert_eq!(rows[1].opens, "Abre: .obj, \u{200b}.ply");
}

#[test]
fn uninstalling_says_what_stops_working() {
    let shelf = Shelf::new();
    let index = shelf.install(
        &SEED,
        &manifest(|one| one["viewers"][0]["extensions"] = json!(["dxf", "stl"])),
    );
    let translate = catalog("es");
    let ask = |index: &Index| {
        Texts(&translate).uninstall_dialog(index, &index.extensions[0], &naygo_opens)
    };
    assert_eq!(
        ask(&index).body,
        "Ya no podrás ver archivos .dxf en la Vista previa. Tus archivos no se borran."
    );
    assert!(!ask(&index).hint.is_empty());
    let index = shelf
        .store
        .update(|index| {
            index.set_viewer("dxf", None);
            index.set_enabled("cl.imaginario.dxf", false);
        })
        .unwrap();
    assert_eq!(ask(&index).body, "Tus archivos no se borran.");
    assert_eq!(ask(&index).hint, "", "ya está desactivada");
}

// --- La ventana real ---

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

struct Page {
    window: Rc<MinimalSoftwareWindow>,
    ui: ConfigWindow,
    log: Rc<RefCell<Vec<String>>>,
}

impl Page {
    fn new(language: &str) -> Self {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
        let ui = ConfigWindow::new().unwrap();
        config_filter::install(&ui);
        let log = Rc::new(RefCell::new(Vec::new()));
        let page = Self { window, ui, log };
        page.language(language);
        let ext = page.ui.global::<ExtensionsUi>();
        ext.set_available(true);
        ext.set_state(1);
        let note = |name: &'static str| {
            let log = page.log.clone();
            move || log.borrow_mut().push(name.to_owned())
        };
        let about = |name: &'static str| {
            let log = page.log.clone();
            move |id: SharedString| log.borrow_mut().push(format!("{name} {id}"))
        };
        ext.on_enter(note("enter"));
        ext.on_import(note("import"));
        ext.on_open_types(note("types"));
        ext.on_forget_lost(note("forget"));
        ext.on_confirm(note("confirm"));
        ext.on_cancel(note("cancel"));
        ext.on_open_sheet(about("sheet"));
        ext.on_ask_uninstall(about("uninstall"));
        ext.on_set_enabled({
            let log = page.log.clone();
            move |id, on| log.borrow_mut().push(format!("enabled {id} {on}"))
        });
        ext.on_set_viewer({
            let log = page.log.clone();
            move |row, option| log.borrow_mut().push(format!("viewer {row} {option}"))
        });
        ext.on_copy({
            let log = page.log.clone();
            move |text| {
                log.borrow_mut().push(format!("copy {text}"));
                true
            }
        });
        page.ui.set_cat(10);
        page.ui.show().unwrap();
        page.size(760, 600, 1.);
        page
    }

    fn language(&self, language: &str) {
        let i18n = I18n::embedded(&LangId::new(language));
        i18n_keys::apply(&self.ui, &config_ctrl::ConfigCtrl(i18n));
    }

    fn ext(&self) -> ExtensionsUi<'_> {
        self.ui.global::<ExtensionsUi>()
    }

    fn size(&self, width: u32, height: u32, scale: f32) {
        self.ui
            .window()
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        let physical = |side: u32| (side as f32 * scale) as u32;
        self.window
            .set_size(PhysicalSize::new(physical(width), physical(height)));
        self.settle();
    }

    fn settle(&self) {
        // Un cambio puede encadenar otros: el foco, el desplazamiento y después el dibujo.
        for _ in 0..4 {
            slint::platform::update_timers_and_animations();
        }
    }

    fn show(&self, (dialog, sheet): (ExtensionDialogVm, ExtensionSheetVm)) {
        self.ext().set_sheet(sheet);
        self.ext().set_dialog(dialog);
        self.ext()
            .set_dialog_serial(self.ext().get_dialog_serial() + 1);
        self.paint();
        self.settle();
    }

    fn close(&self) {
        self.ext().set_dialog(Default::default());
        self.paint();
        self.settle();
        // El foco vuelve un momento después.
        std::thread::sleep(std::time::Duration::from_millis(35));
        self.settle();
    }

    fn key(&self, key: impl Into<SharedString>) {
        let text = key.into();
        let window = self.ui.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        self.settle();
    }

    fn back_tab(&self) {
        let window = self.ui.window();
        let shift: SharedString = Key::Shift.into();
        window.dispatch_event(WindowEvent::KeyPressed {
            text: shift.clone(),
        });
        self.key(Key::Backtab);
        window.dispatch_event(WindowEvent::KeyReleased { text: shift });
    }

    fn click(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        let window = self.ui.window();
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        self.settle();
    }

    fn taken(&self) -> Vec<String> {
        std::mem::take(&mut self.log.borrow_mut())
    }

    fn paint(&self) -> Vec<Rgb8Pixel> {
        let size = self.ui.window().size();
        let mut pixels = vec![Rgb8Pixel::default(); (size.width * size.height) as usize];
        self.window.request_redraw();
        self.window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, size.width as usize);
        });
        pixels
    }

    fn theme(&self, id: &str) {
        let themes = ThemeCatalog::embedded();
        theme_apply::apply(&self.ui, themes.get(&ThemeId::new(id)));
    }
}

fn models<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn type_vms(rows: Vec<TypeRow>) -> ModelRc<ExtensionTypeVm> {
    models(rows.into_iter().map(|row| row.vm).collect())
}

#[test]
fn a_dialog_starts_on_the_button_that_does_nothing_and_keeps_the_focus() {
    let page = Page::new("es");
    page.taken();
    page.show(Shelf::new().sheet(&SEED, &manifest(|_| {})));
    page.key(Key::Return);
    assert_eq!(page.taken(), ["cancel"]);
    page.key(Key::Escape);
    assert_eq!(page.taken(), ["cancel"]);
    page.key(Key::Tab);
    page.key(" ");
    assert_eq!(page.taken(), ["confirm"]);

    // El foco da la vuelta sin salir del diálogo, en las dos direcciones, y llega a «Copiar».
    let expected = BTreeSet::from([
        "cancel".to_owned(),
        "confirm".to_owned(),
        "copy https://estudio-imaginario.example".to_owned(),
    ]);
    for backwards in [false, true] {
        for _ in 0..12 {
            if backwards {
                page.back_tab();
            } else {
                page.key(Key::Tab);
            }
            page.key(" ");
        }
        let used: BTreeSet<_> = page.taken().into_iter().collect();
        assert_eq!(used, expected, "hacia atrás: {backwards}");
    }

    // Un diálogo nuevo sobre el mismo vuelve a partir en Cancelar.
    page.key(Key::Tab);
    let index = Shelf::new().install(&SEED, &manifest(|_| {}));
    let ask = Texts(&catalog("es")).uninstall_dialog(&index, &index.extensions[0], &naygo_opens);
    page.show((ask, Default::default()));
    page.key(Key::Return);
    assert_eq!(page.taken(), ["cancel"]);
}

#[test]
fn everything_in_the_page_is_reached_with_the_keyboard() {
    let page = Page::new("es");
    page.settle();
    assert!(page.taken().contains(&"enter".to_owned()));
    let shelf = Shelf::new();
    let index = shelf.install(&SEED, &manifest(|_| {}));
    let translate = catalog("es");
    page.ext().set_rows(models(Texts(&translate).rows(&index)));
    page.paint();
    for _ in 0..40 {
        page.key(Key::Tab);
        page.key(" ");
        page.ui.set_cat(10);
        page.settle();
        page.paint();
    }
    let used: BTreeSet<_> = page.taken().into_iter().collect();
    for expected in [
        "import",
        "types",
        "sheet cl.imaginario.dxf",
        "uninstall cl.imaginario.dxf",
        "enabled cl.imaginario.dxf false",
    ] {
        assert!(used.contains(expected), "falta {expected}: {used:?}");
    }

    // El aviso de un índice dañado, también sin ninguna extensión.
    assert!(!used.contains("forget"));
    page.ext().set_damaged(true);
    for rows in [Texts(&translate).rows(&index), Vec::new()] {
        page.ext().set_rows(models(rows));
        page.paint();
        for _ in 0..40 {
            page.key(Key::Tab);
            page.key(" ");
            page.ui.set_cat(10);
            page.settle();
            page.paint();
        }
        let used = page.taken();
        assert!(used.contains(&"forget".into()) && used.contains(&"import".into()));
    }
    page.ext().set_damaged(false);

    // Los selectores de visor.
    page.ext().set_types(type_vms(Texts(&translate).type_rows(
        &index,
        &[],
        &naygo_opens,
    )));
    page.show((Texts(&translate).types_dialog(), Default::default()));
    page.taken();
    for _ in 0..4 {
        page.key(Key::Tab);
        page.key(Key::UpArrow);
    }
    assert_eq!(page.taken(), ["viewer 0 0"]);
}

#[test]
fn closing_a_dialog_returns_the_focus_to_its_button() {
    let page = Page::new("es");
    let shelf = Shelf::new();
    let index = shelf.install(&SEED, &manifest(|_| {}));
    let translate = catalog("es");
    let texts = Texts(&translate);
    page.ext().set_rows(models(texts.rows(&index)));
    page.paint();
    while page.ext().get_last_button() != "uninstall cl.imaginario.dxf" {
        page.key(Key::Tab);
    }
    page.taken();
    page.key(Key::Return);
    let ask = texts.uninstall_dialog(&index, &index.extensions[0], &naygo_opens);
    page.show((ask, Default::default()));
    page.close();
    page.key(Key::Return);
    assert_eq!(
        page.taken(),
        ["uninstall cl.imaginario.dxf", "uninstall cl.imaginario.dxf"]
    );
}

#[test]
fn an_answer_returns_the_focus_to_the_switch_or_to_a_button_that_exists() {
    let page = Page::new("es");
    let shelf = Shelf::new();
    shelf.install(&SEED, &manifest(|one| one["id"] = json!("cl.a.visor")));
    shelf.install(&SEED, &manifest(|one| one["id"] = json!("cl.b.visor")));
    let index = shelf.store.update(|index| {
        (0..3).for_each(|_| index.record("cl.b.visor", false));
    });
    let translate = catalog("es");
    let texts = Texts(&translate);
    page.ext().set_rows(models(texts.rows(&index.unwrap())));
    page.paint();
    let notice = || texts.refusal_dialog(Action::Change, &Refusal::Busy);
    // El interruptor de la segunda, y después su «Reactivar»: los dos piden lo mismo.
    page.taken();
    for control in ["el interruptor", "Reactivar"] {
        let mut asked = Vec::new();
        for _ in 0..30 {
            page.key(Key::Tab);
            page.key(Key::Return);
            page.ui.set_cat(10);
            asked = page.taken();
            if asked.contains(&"enabled cl.b.visor true".into()) {
                break;
            }
        }
        assert_eq!(
            asked,
            ["enabled cl.b.visor true"],
            "no se llegó a {control}"
        );
        page.show((notice(), Default::default()));
        page.close();
        page.key(Key::Return);
        assert_eq!(page.taken(), ["enabled cl.b.visor true"], "{control}");
    }
    // Si lo que tenía el foco ya no está, «Importar…», también en la página vacía.
    for rows in [texts.rows(&shelf.uninstall("cl.b.visor")), Vec::new()] {
        page.show((notice(), Default::default()));
        page.ext().set_rows(models(rows));
        page.close();
        page.key(Key::Return);
        assert_eq!(page.taken(), ["import"]);
    }
}

#[test]
fn the_focused_control_stays_in_view() {
    let page = Page::new("es");
    page.size(560, 420, 1.);
    let shelf = Shelf::new();
    for at in 0..12 {
        let id = json!(format!("cl.varias.v{at}"));
        shelf.install(&SEED, &manifest(|one| one["id"] = id));
    }
    // Apagadas, el único acento que queda es el anillo del foco.
    let index = shelf.store.update(|index| {
        for at in 0..12 {
            index.set_enabled(&format!("cl.varias.v{at}"), false);
        }
    });
    let translate = catalog("es");
    let rows = Texts(&translate).rows(&index.unwrap());
    page.ext().set_rows(models(rows));
    page.ui
        .global::<Theme>()
        .set_accent(Color::from_rgb_u8(255, 0, 255));
    page.paint();
    let mut seen = BTreeSet::new();
    for _ in 0..70 {
        page.key(Key::Tab);
        let button = page.ext().get_last_button();
        if button.is_empty() || !seen.insert(button.clone()) {
            continue;
        }
        let ring = page
            .paint()
            .iter()
            .filter(|p| p.r > 230 && p.g < 30 && p.b > 230)
            .count();
        assert!(ring > 60, "no se ve el foco en {button}: {ring}");
    }
    assert!(seen
        .iter()
        .any(|button| button == "uninstall cl.varias.v11"));
}

#[test]
fn without_the_feature_the_category_does_not_exist() {
    let page = Page::new("es");
    let size = page.ui.window().size();
    let menu = || {
        let mut found = BTreeSet::new();
        for y in (8..size.height).step_by(8) {
            page.ui.set_cat(-1);
            page.click(90., y as f32);
            if page.ui.get_cat() >= 0 {
                found.insert(page.ui.get_cat());
            }
        }
        found
    };
    // Busca algo que solo dice la sección, elige el primer resultado y dice qué sección abrió.
    let searched = || {
        page.ui.invoke_open(0);
        // El buscador está en el encabezado, a la derecha.
        page.click(size.width as f32 - 150., 29.);
        for letter in "naygoext".chars() {
            page.key(letter.to_string().as_str());
        }
        page.key(Key::Return);
        page.ui.get_cat()
    };
    assert_eq!(menu(), (0..=10).collect());
    assert_eq!(searched(), 10);
    page.ext().set_available(false);
    assert_eq!(menu(), (0..=9).collect());
    assert_eq!(searched(), 0);
    page.ui.invoke_open(0);
    // Ni siquiera forzándola: la página queda vacía.
    page.ui.set_cat(10);
    page.paint();
    page.taken();
    for _ in 0..30 {
        page.key(Key::Tab);
        page.key(Key::Return);
        page.ui.set_cat(10);
    }
    assert!(!page.taken().iter().any(|one| one != "enter"));
}

/// Lo más largo y difícil de dibujar que admite el formato.
fn worst(at: usize, letter: &str) -> Value {
    let fill = |max: usize| {
        let mut text = String::from("a");
        while text.chars().count() + letter.chars().count() < max {
            text.push_str(letter);
        }
        text + "a"
    };
    let viewers: Vec<_> = (0..8)
        .map(|viewer| {
            let types: Vec<_> = (0..16).map(|ext| format!("w{viewer}m{ext:013}")).collect();
            json!({ "id": format!("v{viewer}"), "extensions": types, "max_file_mb": 5 })
        })
        .collect();
    manifest(|one| {
        one["id"] = json!(format!("cl.peor.{}{at}", "w".repeat(50)));
        one["name"] = json!(fill(60));
        one["author"]["name"] = json!(fill(60));
        one["author"]["url"] = json!(format!("https://{}", "W".repeat(192)));
        one["license"] = json!(fill(60));
        one["viewers"] = json!(viewers);
        one["privacy"]["collects_statistics"] = json!(true);
        one["privacy"]["statement"] = json!(fill(400));
    })
}

#[test]
fn the_worst_texts_of_the_format_are_drawn() {
    // Los separadores de línea ni siquiera pasan la validación del paquete.
    for text in ["uno\ndos", "uno\u{2028}dos", "uno\u{2029}dos"] {
        let broken = manifest(|one| one["privacy"]["statement"] = json!(text));
        assert!(try_bytes(&SEED, &broken).is_err());
    }
    let page = Page::new("de");
    let translate = catalog("de");
    let texts = Texts(&translate);
    let shelf = Shelf::new();
    let letters = ["W", "漢", "e\u{301}\u{302}\u{323}", "﷽", "🏳\u{fe0f}", "W "];
    let mut index = Index::default();
    let mut packages: Vec<Package> = Vec::new();
    for (at, letter) in letters.iter().enumerate() {
        let one = worst(at, letter);
        index = shelf.install(&SEED, &one);
        packages.push(package::read(&bytes(&SEED, &one)).unwrap());
        ask_network(&mut packages[at]);
    }
    let rows = texts.rows(&index);
    let types = type_vms(texts.type_rows(&index, &[], &naygo_opens));
    let refusal = Refusal::Package(PackageError::BadPath("W".repeat(80)));
    for (width, height, scale) in [(560, 420, 1.), (760, 600, 2.), (560, 420, 5.)] {
        page.size(width, height, scale);
        page.ext().set_rows(models(rows.clone()));
        page.ext().set_types(types.clone());
        page.close();
        // Agrandar no cambia el reparto en renglones: basta con las letras más anchas.
        let all_letters = if scale > 1. { 2 } else { packages.len() };
        for (at, package) in packages.iter().enumerate().take(all_letters) {
            let old = &index.extensions[(at + 1) % index.extensions.len()].manifest;
            let other = Shelf::new();
            let before = other.install(
                &SEED,
                &manifest(|one| one["id"] = json!(package.manifest.id)),
            );
            let plan = other.store.plan(&before, package).unwrap();
            page.show((texts.downgrade_dialog(package, &plan), Default::default()));
            page.show(texts.install_dialog(package, &plan, Some(old), true));
            // También el final de la ficha.
            page.key(Key::Tab);
            page.key(Key::Tab);
            page.key(Key::End);
            page.paint();
        }
        let one = &index.extensions[0];
        page.show((
            texts.uninstall_dialog(&index, one, &naygo_opens),
            Default::default(),
        ));
        page.show(texts.installed_dialog(one));
        page.show((texts.wait_dialog(true), Default::default()));
        page.show((texts.forget_dialog(), Default::default()));
        page.show((texts.types_dialog(), Default::default()));
        for _ in 0..3 {
            page.key(Key::Tab);
        }
        page.key(Key::End);
        page.paint();
        page.show((
            texts.refusal_dialog(Action::Install, &refusal),
            Default::default(),
        ));
    }
}

/// Los nombres válidos que más alto hacen un título: letras muy anchas junto a otras muy altas.
fn tallest_names() -> Vec<String> {
    let wide = |many: usize| "\u{1242b}".repeat(many);
    [
        // Una letra alta en cada renglón de letras anchas.
        wide(5) + "ꦩ",
        wide(6) + "ꦩ",
        wide(1) + "ꦩ",
        wide(1),
        "ꦩ꧀ꦗ ".into(),
        "﷽ ".into(),
        "W ".into(),
    ]
    .iter()
    .map(|letters| {
        let name: String = letters.chars().cycle().take(59).collect();
        format!("{}a", name.trim_end())
    })
    .collect()
}

/// La franja de advertencia, que en estas pruebas es lo único con el color de los errores: dónde está,
/// cuánto mide y cuántos píxeles tiene su texto.
#[derive(Debug, Default)]
struct Strip {
    top: usize,
    width: usize,
    height: usize,
    ink: usize,
}

fn warning_strip(pixels: &[Rgb8Pixel], width: usize) -> Strip {
    let tinted = |p: &Rgb8Pixel| p.r > p.g.saturating_add(60) && p.b > p.g.saturating_add(60);
    let found: Vec<_> = (0..pixels.len())
        .filter(|&at| tinted(&pixels[at]))
        .collect();
    if found.is_empty() {
        return Strip::default();
    }
    let (rows, columns) = (
        || found.iter().map(|at| at / width),
        || found.iter().map(|at| at % width),
    );
    let (top, bottom) = (rows().min().unwrap(), rows().max().unwrap());
    let (left, right) = (columns().min().unwrap(), columns().max().unwrap());
    let bright = |x: usize, y: usize| {
        let p = pixels[y * width + x];
        p.r.min(p.g).min(p.b) > 110
    };
    let ink = (top..=bottom)
        .flat_map(|y| (left..=right).map(move |x| (x, y)))
        .filter(|&(x, y)| bright(x, y))
        .count();
    Strip {
        top,
        width: right - left + 1,
        height: bottom - top + 1,
        ink,
    }
}

#[test]
fn the_warning_is_seen_whole_whatever_the_name() {
    let page = Page::new("es");
    page.size(560, 420, 1.);
    page.ui
        .global::<Theme>()
        .set_error(Color::from_rgb_u8(255, 0, 255));
    let shelf = Shelf::new();
    let updated = Shelf::new();
    updated.install(&SEED, &manifest(|_| {}));
    let mut bad = Vec::new();
    for language in ["es", "de", "hi"] {
        page.language(language);
        for shelf in [&shelf, &updated] {
            let strip = |name: &str| {
                let name = json!(name);
                let one = manifest(|one| {
                    one["name"] = name;
                    one["version"] = json!("0.4.0");
                });
                let package = package::read(&bytes(&SEED, &one)).unwrap();
                page.show(shelf.sheet_in(language, &package));
                warning_strip(&page.paint(), 560)
            };
            let normal = strip("Visor DXF");
            assert!(normal.height > 40 && normal.ink > 500, "{normal:?}");
            for name in tallest_names() {
                let strip = strip(&name);
                let whole = strip.width == normal.width
                    && strip.height.abs_diff(normal.height) <= 1
                    && strip.ink.abs_diff(normal.ink) * 20 <= normal.ink;
                // Y queda lugar para leer el resto.
                if !whole || strip.top + strip.height > 270 {
                    bad.push(format!("{language} {name}: {strip:?}, normal {normal:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Guarda la página real en la carpeta de `NAYGO_EXTENSIONS_SHOTS`, si está definida.
#[test]
fn save_shots() {
    let Some(folder) = std::env::var_os("NAYGO_EXTENSIONS_SHOTS") else {
        return;
    };
    let folder = std::path::PathBuf::from(folder);
    let page = Page::new("es");
    let save = |name: &str| {
        page.settle();
        let pixels = page.paint();
        let size = page.ui.window().size();
        let rgb: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        let path = folder.join(format!("{name}.png"));
        image::save_buffer(path, &rgb, size.width, size.height, image::ColorType::Rgb8).unwrap();
    };

    let shelf = Shelf::new();
    let own = manifest(|one| {
        one["id"] = json!("cl.isgroth.obj");
        one["name"] = json!("Visor OBJ");
        one["version"] = json!("1.0.0");
        one["author"]["name"] = json!("ISGroth");
        one["viewers"][0]["extensions"] = json!(["obj"]);
    });
    let meshes = manifest(|one| {
        one["id"] = json!("cl.inventado.mallas");
        one["name"] = json!("Visor de mallas");
        one["version"] = json!("1.2.0");
        one["author"]["name"] = json!("Taller Inventado");
        one["viewers"][0]["extensions"] = json!(["off", "ply", "stl"]);
    });
    let newer = manifest(|one| {
        one["version"] = json!("0.4.0");
        one["license"] = json!("MIT");
        one["privacy"]["statement"] =
            json!("No recopila datos. Las conexiones de red solo se muestran en pantalla.");
    });
    shelf.install(&signature::dev_seed(), &own);
    shelf.install(&SEED, &manifest(|_| {}));
    shelf.install(&SEED, &meshes);
    let index = shelf
        .store
        .update(|index| {
            (0..3).for_each(|_| index.record("cl.inventado.mallas", false));
            index.set_viewer("ply", None);
        })
        .unwrap();
    let new = package::read(&bytes(&SEED, &manifest(|_| {}))).unwrap();
    let new_plan = Shelf::new().store.plan(&Index::default(), &new).unwrap();
    let mut update = package::read(&bytes(&SEED, &newer)).unwrap();
    ask_network(&mut update);
    let update_plan = shelf.store.plan(&index, &update).unwrap();
    let dxf = index.get("cl.imaginario.dxf").unwrap();

    let shots = |suffix: &str, language: &str| {
        let translate = catalog(language);
        let texts = Texts(&translate);
        page.language(language);
        page.close();
        page.ext().set_rows(models(Vec::new()));
        save(&format!("2-vacio-{suffix}"));
        page.ext().set_rows(models(texts.rows(&index)));
        save(&format!("1-lista-{suffix}"));
        page.ext().set_damaged(true);
        save(&format!("1-danada-{suffix}"));
        page.ext().set_rows(models(Vec::new()));
        save(&format!("2-danada-vacia-{suffix}"));
        page.ext().set_damaged(false);
        page.ext().set_rows(models(texts.rows(&index)));
        page.show(texts.install_dialog(&new, &new_plan, None, false));
        save(&format!("3-instalar-{suffix}"));
        page.show(texts.install_dialog(&update, &update_plan, Some(&dxf.manifest), false));
        save(&format!("4-actualizar-{suffix}"));
        page.ext()
            .set_types(type_vms(texts.type_rows(&index, &[], &naygo_opens)));
        page.show((texts.types_dialog(), Default::default()));
        save(&format!("5-tipos-{suffix}"));
        page.show((
            texts.uninstall_dialog(&index, dxf, &naygo_opens),
            Default::default(),
        ));
        save(&format!("6-desinstalar-{suffix}"));
        page.show((texts.forget_dialog(), Default::default()));
        save(&format!("6-borrar-paquetes-{suffix}"));
        let error = Refusal::Package(PackageError::BadSignature);
        page.show((
            texts.refusal_dialog(Action::Install, &error),
            Default::default(),
        ));
        save(&format!("7-error-{suffix}"));
    };
    for (theme, suffix) in [("isgroth-nieve", "claro"), ("dark-blue", "oscuro")] {
        page.theme(theme);
        shots(suffix, "es");
    }
    let long = Shelf::new();
    let index_long = long.install(&SEED, &worst(0, "Palabra "));
    let package = package::read(&bytes(&SEED, &worst(0, "Palabra "))).unwrap();
    for (width, height, name) in [(760, 600, "ancha"), (560, 420, "angosta")] {
        let translate = catalog("de");
        let texts = Texts(&translate);
        page.size(width, height, 1.);
        page.language("de");
        page.close();
        page.ext().set_rows(models(texts.rows(&index_long)));
        save(&format!("8-largos-lista-{name}"));
        page.show(texts.install_dialog(&package, &new_plan, None, true));
        save(&format!("8-largos-ficha-{name}"));
        page.key(Key::Tab);
        page.key(Key::Tab);
        page.key(Key::End);
        save(&format!("8-largos-ficha-final-{name}"));
        page.ext()
            .set_types(type_vms(texts.type_rows(&index_long, &[], &naygo_opens)));
        page.show((texts.types_dialog(), Default::default()));
        save(&format!("8-largos-tipos-{name}"));
    }
    for language in LANGUAGES {
        shots(&format!("angosta-{language}"), language);
    }
    page.language("es");
    let named = manifest(|one| one["name"] = json!(tallest_names()[0]));
    page.show(Shelf::new().sheet(&SEED, &named));
    save("9-nombre-alto");
}
