// Naygo — pruebas de las extensiones instaladas.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use crate::extensions::manifest::Permission;
use crate::extensions::package::tests::source;
use serde_json::json;
use tempfile::TempDir;

const ID: &str = "cl.isgroth.visor-obj";
const OTHER: &str = "cl.otro.visor";

/// Un paquete con valores del manifiesto cambiados, según su ruta JSON.
fn signed_by(seed: u8, changes: &[(&str, Value)]) -> (Vec<u8>, Package) {
    let mut files = source();
    let mut manifest: Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
    for (path, value) in changes {
        *manifest.pointer_mut(path).unwrap() = value.clone();
    }
    files.insert("manifest.json".into(), manifest.to_string().into_bytes());
    let bytes = package::build(&files, &[seed; 32]).unwrap();
    let package = package::read(&bytes).unwrap();
    (bytes, package)
}

fn package(id: &str, version: &str, types: &[&str]) -> (Vec<u8>, Package) {
    signed_by(
        7,
        &[
            ("/id", json!(id)),
            ("/version", json!(version)),
            ("/viewers/0/extensions", json!(types)),
        ],
    )
}

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

/// Los tipos que Naygo abre en estas pruebas.
fn naygo_opens(ext: &str) -> bool {
    ext == "stl"
}

struct Setup {
    config: TempDir,
    store: Store,
}

impl Setup {
    fn new() -> Self {
        let config = tempfile::tempdir().unwrap();
        let store = Store::new(config.path());
        Self { config, store }
    }

    fn install(&self, index: &Index, (bytes, package): &(Vec<u8>, Package)) -> Index {
        self.store
            .install(index, bytes, package, &naygo_opens)
            .unwrap()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.config.path().join("extensions").join(name)
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path(""))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Edita el índice guardado, como lo haría alguien a mano.
    fn edit_index(&self, edit: impl FnOnce(&mut Value)) {
        let path = self.path("index.json");
        let mut index = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        edit(&mut index);
        fs::write(path, index.to_string()).unwrap();
    }
}

#[test]
fn new_type_is_assigned_on_install() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    assert!(matches!(
        index.viewer_for("obj", false, false),
        Viewer::Extension(installed, viewer) if installed.manifest.id == ID && viewer.id == "obj"
    ));
    assert_eq!(
        index.viewer_for("OBJ", false, false),
        index.viewer_for("obj", false, false)
    );
    assert_eq!(index.viewer_for("ply", false, false), Viewer::Naygo);
    assert_eq!(setup.store.load(), index);

    let installed = &index.extensions[0];
    assert_eq!(
        installed.file,
        format!("{ID}-{}.naygoext", &installed.sha256[..16])
    );
    assert_eq!(setup.names(), [installed.file.as_str(), "index.json"]);
    assert_eq!(
        setup.store.load_package(installed).unwrap().manifest,
        installed.manifest
    );
}

#[test]
fn known_type_stays_with_naygo() {
    let setup = Setup::new();
    let mut index = setup.install(&Index::default(), &package(ID, "1.0.0", &["stl"]));
    assert_eq!(index.viewer_for("stl", false, true), Viewer::Naygo);
    index.set_viewer("STL", Some(ID));
    assert!(matches!(
        index.viewer_for("stl", false, true),
        Viewer::Extension(..)
    ));
    index.set_viewer("stl", None);
    assert_eq!(index.viewer_for("stl", false, true), Viewer::Naygo);
}

#[test]
fn viewer_must_be_installed_and_open_the_type() {
    let setup = Setup::new();
    let mut index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    let before = index.clone();
    index.set_viewer("stl", Some(ID));
    index.set_viewer("obj", Some("cl.no.instalada"));
    assert_eq!(index, before);
}

#[test]
fn second_extension_does_not_steal_a_type() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    let mut index = setup.install(&index, &package(OTHER, "1.0.0", &["obj", "ply"]));
    assert_eq!(index.viewers["obj"], ID);
    assert_eq!(index.viewers["ply"], OTHER);
    index.set_viewer("obj", Some(OTHER));
    assert_eq!(index.viewers["obj"], OTHER);
}

#[test]
fn disabled_rule_wins() {
    let setup = Setup::new();
    let mut index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    assert_eq!(index.viewer_for("obj", true, false), Viewer::Naygo);
    index.set_enabled(ID, false);
    assert_eq!(index.viewer_for("obj", true, false), Viewer::Naygo);
}

#[test]
fn disabled_or_paused_falls_back() {
    let setup = Setup::new();
    let mut index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    let reason = |index: &Index| match index.viewer_for("obj", false, false) {
        Viewer::Unavailable(_, reason) => Some(reason),
        _ => None,
    };
    index.set_enabled(ID, false);
    assert_eq!(reason(&index), Some(Unavailable::Disabled));
    assert_eq!(index.viewer_for("obj", false, true), Viewer::Naygo);
    index.set_enabled(ID, true);
    assert_eq!(reason(&index), None);

    (0..3).for_each(|_| index.record(ID, false));
    assert_eq!(reason(&index), Some(Unavailable::Paused));
    assert_eq!(index.viewer_for("obj", false, true), Viewer::Naygo);

    assert!(matches!(
        index.viewer_checked("obj", false, false, |_, _| true),
        Viewer::Unavailable(_, Unavailable::Blocked)
    ));
    assert_eq!(
        index.viewer_checked("obj", false, true, |_, _| true),
        Viewer::Naygo
    );
}

#[test]
fn three_failures_pause() {
    let setup = Setup::new();
    let mut index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    for ok in [false, false, true, false, false] {
        index.record(ID, ok);
        assert!(!index.extensions[0].paused);
    }
    index.record(ID, false);
    assert!(index.extensions[0].paused);
    // Un acierto que llega tarde no la reactiva; el usuario, sí.
    index.record(ID, true);
    assert!(index.extensions[0].paused);
    index.set_enabled(ID, true);
    assert!(!index.extensions[0].paused);
    index.record(ID, false);
    assert!(!index.extensions[0].paused, "la cuenta parte de cero");
}

#[test]
fn update_keeps_choices() {
    let setup = Setup::new();
    let mut index = setup.install(
        &Index::default(),
        &package(ID, "1.0.0", &["obj", "stl", "ply"]),
    );
    index.set_viewer("stl", Some(ID));
    index.set_viewer("ply", None);
    (0..3).for_each(|_| index.record(ID, false));
    index.set_enabled(ID, false);
    let update = package(ID, "1.1.0", &["obj", "stl", "ply", "off"]);
    let index = setup.install(&index, &update);

    let installed = &index.extensions[0];
    assert_eq!(index.extensions.len(), 1);
    assert_eq!(installed.manifest.version, version("1.1.0"));
    assert!(!installed.enabled);
    assert_eq!((installed.failures, installed.paused), (0, false));
    let types: Vec<&str> = index.viewers.keys().map(String::as_str).collect();
    assert_eq!(
        types,
        ["obj", "off", "stl"],
        "ply lo quitó el usuario; off es nuevo"
    );
    assert_eq!(
        setup.names(),
        [installed.file.as_str(), "index.json"],
        "sin la versión anterior"
    );
}

#[test]
fn update_drops_removed_types() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj", "ply"]));
    let index = setup.install(&index, &package(ID, "2.0.0", &["ply"]));
    assert_eq!(index.viewers, [("ply".to_owned(), ID.to_owned())].into());
}

#[test]
fn other_key_is_rejected() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    let (bytes, foreign) = signed_by(8, &[("/version", json!("2.0.0"))]);
    assert!(matches!(
        setup.store.plan(&index, &foreign),
        Err(StoreError::KeyChanged)
    ));
    let result = setup.store.install(&index, &bytes, &foreign, &naygo_opens);
    assert!(matches!(result, Err(StoreError::KeyChanged)));
    assert_eq!(setup.store.load(), index);

    let index = setup.store.uninstall(&index, ID).unwrap();
    assert_eq!(index, Index::default());
    assert_eq!(setup.names(), ["index.json"]);
    let index = setup.install(&index, &(bytes, foreign));
    assert_eq!(index.extensions[0].manifest.version, version("2.0.0"));
}

#[test]
fn older_version_is_a_downgrade() {
    let setup = Setup::new();
    let current = package(ID, "1.5.0", &["obj"]);
    let new = |package: &Package| setup.store.plan(&Index::default(), package).unwrap().change;
    assert_eq!(new(&current.1), Change::New);
    let index = setup.install(&Index::default(), &current);
    let change = |version, types: &[&str]| {
        let (_, package) = package(ID, version, types);
        setup.store.plan(&index, &package).unwrap().change
    };
    let from = version("1.5.0");
    assert_eq!(change("1.4.9", &["obj"]), Change::Downgrade { from });
    assert_eq!(change("1.10.0", &["obj"]), Change::Update { from });
    assert_eq!(change("1.5.0", &["ply"]), Change::SameVersion);
    assert_eq!(change("1.5.0", &["obj"]), Change::Identical);
}

#[test]
fn plan_shows_what_changed() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &signed_by(7, &[]));
    let differences = |path: &str, value: Value| {
        let (_, package) = signed_by(7, &[("/version", json!("1.0.1")), (path, value)]);
        setup.store.plan(&index, &package).unwrap().differences
    };
    let none = Differences::default();
    assert_eq!(differences("/name", json!("Otro")), none);
    assert_eq!(
        differences("/license", json!("GPL-3.0")),
        Differences {
            license: true,
            ..none
        }
    );
    assert_eq!(
        differences("/author/url", json!("https://a.cl")),
        Differences {
            author: true,
            ..none
        }
    );
    assert_eq!(
        differences("/privacy/collects_statistics", json!(true)),
        Differences {
            privacy: true,
            ..none
        }
    );

    let mut before = index.clone();
    before.extensions[0].manifest.permissions = vec![Permission::NetworkConnections];
    let (_, package) = signed_by(7, &[]);
    assert!(
        setup
            .store
            .plan(&before, &package)
            .unwrap()
            .differences
            .permissions
    );
}

#[test]
fn blocked_is_not_installed_or_loaded() {
    let mut setup = Setup::new();
    let current = package(ID, "1.0.0", &["obj"]);
    let index = setup.install(&Index::default(), &current);
    setup.store.is_blocked = |id, version| id == ID && *version < Version::parse("1.1.0").unwrap();
    let result = setup.store.load_package(&index.extensions[0]);
    assert!(matches!(result, Err(LoadError::Blocked)));
    assert!(matches!(
        setup.store.plan(&index, &current.1),
        Err(StoreError::Blocked)
    ));
    let result = setup
        .store
        .install(&index, &current.0, &current.1, &naygo_opens);
    assert!(matches!(result, Err(StoreError::Blocked)));
    // Sigue en el índice, y la versión corregida se puede instalar.
    assert_eq!(setup.store.load(), index);
    let index = setup.install(&index, &package(ID, "1.1.0", &["obj"]));
    assert!(setup.store.load_package(&index.extensions[0]).is_ok());
}

#[test]
fn changed_file_does_not_load() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    let installed = &index.extensions[0];
    let path = setup.path(&installed.file);
    let load = |installed| setup.store.load_package(installed);

    let original = fs::read(&path).unwrap();
    let mut changed = original.clone();
    changed[40] ^= 1;
    fs::write(&path, changed).unwrap();
    assert!(matches!(load(installed), Err(LoadError::Changed)));
    fs::write(&path, vec![0; PACKED_MAX + 1]).unwrap();
    assert!(matches!(load(installed), Err(LoadError::Changed)));
    fs::remove_file(&path).unwrap();
    assert!(matches!(load(installed), Err(LoadError::Missing)));
    fs::create_dir(&path).unwrap();
    assert!(load(installed).is_err());
}

/// Otro paquete válido en el lugar del instalado, con el índice ajustado a mano para que calce.
#[test]
fn index_and_package_must_describe_the_same() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    for (bytes, other) in [
        package(ID, "9.0.0", &["obj"]),
        package(OTHER, "1.0.0", &["obj"]),
        package(ID, "1.0.0", &["obj", "ply"]),
        signed_by(8, &[]),
    ] {
        let mut forged = index.extensions[0].clone();
        forged.sha256 = signature::to_hex(&other.sha256);
        forged.file = format!("{ID}-{}.naygoext", &forged.sha256[..16]);
        fs::write(setup.path(&forged.file), bytes).unwrap();
        assert!(matches!(
            setup.store.load_package(&forged),
            Err(LoadError::Changed)
        ));
    }
}

#[test]
fn file_name_is_never_a_path() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    let good = index.extensions[0].file.clone();
    let outside = setup.config.path().join(&good);
    fs::copy(setup.path(&good), &outside).unwrap();
    for file in [
        format!("../{good}"),
        outside.to_str().unwrap().into(),
        "index.json".into(),
        String::new(),
    ] {
        let mut forged = index.extensions[0].clone();
        forged.file = file.clone();
        assert!(
            matches!(setup.store.load_package(&forged), Err(LoadError::Changed)),
            "{file}"
        );
        setup.edit_index(|index| index["extensions"][0]["file"] = json!(file));
        assert_eq!(setup.store.load(), Index::default(), "{file}");
    }
}

#[test]
fn a_bad_entry_does_not_take_the_others() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    let index = setup.install(&index, &package(OTHER, "1.0.0", &["ply"]));
    let good = fs::read(setup.path("index.json")).unwrap();
    for (path, value) in [
        ("/extensions/0/manifest/api", json!(2)),
        ("/extensions/0/manifest/permissions", json!(["internet"])),
        ("/extensions/0/sha256", json!("abc")),
        ("/extensions/0/public_key", json!("../../x")),
        ("/extensions/0/enabled", json!("sí")),
        ("/extensions/0", json!(null)),
    ] {
        fs::write(setup.path("index.json"), &good).unwrap();
        setup.edit_index(|index| *index.pointer_mut(path).unwrap() = value);
        let loaded = setup.store.load();
        assert_eq!(loaded.extensions, index.extensions[1..], "{path}");
        assert_eq!(
            loaded.viewers,
            [("ply".to_owned(), OTHER.to_owned())].into()
        );
        assert_eq!(setup.names().len(), 3, "cargar no borra nada");
    }
    // Un `id` repetido deja solo el primero, y una asignación sin respaldo no cuenta.
    fs::write(setup.path("index.json"), &good).unwrap();
    setup.edit_index(|index| {
        let first = index["extensions"][0].clone();
        index["extensions"].as_array_mut().unwrap().push(first);
        index["viewers"] = json!({ "obj": ID, "stl": ID, "ply": "cl.no.instalada" });
    });
    let loaded = setup.store.load();
    assert_eq!(loaded.extensions, index.extensions);
    assert_eq!(loaded.viewers, [("obj".to_owned(), ID.to_owned())].into());
}

#[test]
fn unreadable_index_is_set_aside() {
    for text in [
        "{",
        "",
        "[]",
        "{}",
        r#"{"schema":0}"#,
        r#"{"schema":1,"extensions":{}}"#,
    ] {
        let setup = Setup::new();
        fs::create_dir(setup.path("")).unwrap();
        fs::write(setup.path("index.json"), text).unwrap();
        assert_eq!(setup.store.load(), Index::default(), "{text}");
        assert_eq!(setup.names(), ["index.json.bad"], "{text}");
        assert_eq!(
            fs::read_to_string(setup.path("index.json.bad")).unwrap(),
            text
        );
        setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    }
}

#[test]
fn index_from_a_newer_naygo_is_untouched() {
    let setup = Setup::new();
    let current = package(ID, "1.0.0", &["obj"]);
    let index = setup.install(&Index::default(), &current);
    setup.edit_index(|index| index["schema"] = json!(2));
    let (saved, names) = (fs::read(setup.path("index.json")).unwrap(), setup.names());

    assert_eq!(setup.store.load(), Index::default());
    let result = setup
        .store
        .install(&Index::default(), &current.0, &current.1, &naygo_opens);
    assert!(matches!(result, Err(StoreError::Io(_))));
    assert!(matches!(
        setup.store.uninstall(&index, ID),
        Err(StoreError::Io(_))
    ));
    assert!(setup.store.save(&Index::default()).is_err());
    assert_eq!(fs::read(setup.path("index.json")).unwrap(), saved);
    assert_eq!(setup.names(), names);
}

/// Si el índice existe pero no se pudo leer, escribir encima borraría lo instalado.
#[test]
fn index_that_cannot_be_read_is_not_replaced() {
    let setup = Setup::new();
    fs::create_dir_all(setup.path("index.json")).unwrap();
    assert_eq!(setup.store.load(), Index::default());
    let (bytes, package) = package(ID, "1.0.0", &["obj"]);
    let result = setup
        .store
        .install(&Index::default(), &bytes, &package, &naygo_opens);
    assert!(matches!(result, Err(StoreError::Io(_))));
    assert_eq!(setup.names(), ["index.json"]);
}

#[test]
fn interrupted_install_keeps_previous() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    let (bytes, new) = package(ID, "2.0.0", &["obj"]);
    let new_file = format!("{ID}-{}.naygoext", &signature::to_hex(&new.sha256)[..16]);
    fs::write(setup.path(&new_file), &bytes).unwrap();
    fs::write(setup.path(&format!("{new_file}.tmp")), &bytes[..50]).unwrap();

    let loaded = setup.store.load();
    assert_eq!(loaded, index);
    assert!(setup.store.load_package(&loaded.extensions[0]).is_ok());
    assert_eq!(setup.names().len(), 4, "cargar no borra nada");

    let index = setup.install(&loaded, &package(OTHER, "1.0.0", &["ply"]));
    let mut expected: Vec<&str> = index
        .extensions
        .iter()
        .map(|one| one.file.as_str())
        .collect();
    expected.push("index.json");
    assert_eq!(setup.names(), expected);
}

#[test]
fn cleanup_only_touches_its_own_files() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    let hex = "0123456789abcdef";
    let foreign = [
        "notas.txt".to_owned(),
        "mi-extension.naygoext".to_owned(),
        format!("Mayus.id-{hex}.naygoext"),
        format!("cl.uno-{}.naygoext", hex.to_uppercase()),
        format!("cl.uno-{hex}.naygoext.bak"),
        "index.json.bad".to_owned(),
    ];
    for name in &foreign {
        fs::write(setup.path(name), "x").unwrap();
    }
    fs::create_dir(setup.path(&format!("cl.carpeta-{hex}.naygoext"))).unwrap();
    fs::write(setup.path(&format!("cl.resto-{hex}.naygoext")), "x").unwrap();
    setup.store.uninstall(&index, ID).unwrap();
    let names = setup.names();
    assert_eq!(names.len(), foreign.len() + 2, "{names:?}");
    assert!(foreign.iter().all(|name| names.contains(name)));
    assert!(names.contains(&format!("cl.carpeta-{hex}.naygoext")));
}

#[test]
fn failed_write_reports_and_keeps_index() {
    let setup = Setup::new();
    // Un archivo ocupa el lugar de la carpeta.
    fs::write(setup.config.path().join("extensions"), "x").unwrap();
    let index = Index::default();
    let (bytes, package) = package(ID, "1.0.0", &["obj"]);
    let result = setup.store.install(&index, &bytes, &package, &naygo_opens);
    assert!(matches!(result, Err(StoreError::Io(_))));
    assert_eq!(index, Index::default());
}

/// El paquete ya se escribió, pero el índice no: sigue la versión anterior.
#[test]
fn failed_index_write_keeps_the_installed_version() {
    let setup = Setup::new();
    let index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    // Una carpeta donde va el temporal del índice hace fallar su escritura.
    fs::create_dir(setup.path("index.json.tmp")).unwrap();
    let (bytes, new) = package(ID, "2.0.0", &["obj"]);
    let result = setup.store.install(&index, &bytes, &new, &naygo_opens);
    assert!(matches!(result, Err(StoreError::Io(_))));
    let loaded = setup.store.load();
    assert_eq!(loaded, index);
    assert!(setup.store.load_package(&loaded.extensions[0]).is_ok());
}

#[test]
fn bytes_and_package_must_be_the_same() {
    let setup = Setup::new();
    let (_, shown) = package(ID, "1.0.0", &["obj"]);
    let (other, _) = package(ID, "2.0.0", &["obj"]);
    let result = setup
        .store
        .install(&Index::default(), &other, &shown, &naygo_opens);
    assert!(matches!(result, Err(StoreError::Io(_))));
    assert!(!setup.path("").exists());
}

#[test]
fn load_does_not_create_anything() {
    let setup = Setup::new();
    assert_eq!(setup.store.load(), Index::default());
    assert_eq!(fs::read_dir(setup.config.path()).unwrap().count(), 0);
}

#[test]
fn uninstalling_something_absent_writes_nothing() {
    let setup = Setup::new();
    let index = setup.store.uninstall(&Index::default(), ID).unwrap();
    assert_eq!(index, Index::default());
    assert!(!setup.path("").exists());
}

#[test]
fn saved_choices_survive() {
    let setup = Setup::new();
    let mut index = setup.install(&Index::default(), &package(ID, "1.0.0", &["obj"]));
    index.set_enabled(ID, false);
    index.set_viewer("obj", None);
    index.record(ID, false);
    setup.store.save(&index).unwrap();
    assert_eq!(setup.store.load(), index);
}
