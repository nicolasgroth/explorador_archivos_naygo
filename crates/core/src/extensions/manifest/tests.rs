// Naygo — pruebas del manifiesto de extensiones.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use serde_json::json;

pub(in crate::extensions) fn valid() -> Value {
    json!({
        "schema": 1,
        "api": 1,
        "id": "cl.isgroth.visor-obj",
        "version": "1.0.0",
        "name": "Visor de archivos OBJ",
        "author": { "name": "ISGroth", "url": "https://example.com" },
        "license": "MIT",
        "permissions": ["selected-file"],
        "runs": "visible",
        "viewers": [{ "id": "obj", "extensions": ["obj"], "max_file_mb": 20 }],
        "panels": [],
        "privacy": { "collects_statistics": false, "servers": [], "statement": "No recopila datos." }
    })
}

/// El manifiesto válido con un valor cambiado, según su ruta JSON.
fn with(path: &str, value: Value) -> Result<Manifest, PackageError> {
    let mut manifest = valid();
    *manifest.pointer_mut(path).expect(path) = value;
    parse(manifest.to_string().as_bytes())
}

fn bad(field: &'static str) -> Result<Manifest, PackageError> {
    Err(PackageError::BadManifest(field))
}

#[test]
fn valid_manifest_is_read() {
    let manifest = parse(valid().to_string().as_bytes()).unwrap();
    assert_eq!(manifest.id, "cl.isgroth.visor-obj");
    assert_eq!(
        manifest.version,
        Version {
            major: 1,
            minor: 0,
            patch: 0
        }
    );
    assert_eq!(manifest.permissions, [Permission::SelectedFile]);
    assert_eq!(manifest.viewers[0].extensions, ["obj"]);
    assert_eq!(manifest.viewers[0].max_file_mb, 20);
    assert_eq!(serde_json::to_value(&manifest).unwrap(), valid());
}

#[test]
fn every_field_is_required_and_no_other_is_accepted() {
    for (section, name) in [
        ("", "manifest"),
        ("/author", "author"),
        ("/privacy", "privacy"),
        ("/viewers/0", "viewers"),
    ] {
        let original = valid();
        let fields: Vec<String> = original
            .pointer(section)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        for field in fields {
            let mut manifest = valid();
            manifest
                .pointer_mut(section)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(&field);
            let Err(PackageError::BadManifest(named)) = parse(manifest.to_string().as_bytes())
            else {
                panic!("se aceptó sin {section}/{field}");
            };
            assert!(named.ends_with(&field), "{named} no nombra {field}");
        }
        let mut manifest = valid();
        manifest.pointer_mut(section).unwrap()["extra"] = json!(1);
        assert_eq!(parse(manifest.to_string().as_bytes()), bad(name));
    }
}

#[test]
fn newer_formats_are_told_apart_from_bad_ones() {
    assert_eq!(with("/schema", json!(2)), Err(PackageError::NewerSchema));
    assert_eq!(with("/api", json!(2)), Err(PackageError::NewerApi));
    assert_eq!(
        with("/schema", json!(u64::MAX)),
        Err(PackageError::NewerSchema)
    );
    for value in [json!(0), json!(-1), json!(1.0), json!("1"), json!(null)] {
        assert_eq!(with("/schema", value.clone()), bad("schema"));
        assert_eq!(with("/api", value), bad("api"));
    }
    // Un formato más nuevo puede traer campos que aquí no existen.
    assert_eq!(
        parse(br#"{"schema":2,"nuevo":true}"#),
        Err(PackageError::NewerSchema)
    );
}

#[test]
fn id_follows_the_pattern() {
    let longest = format!("a.{}", "b".repeat(62));
    for id in ["cl.isgroth", "a.b", "a1.b-2.c", "a.-", longest.as_str()] {
        assert!(with("/id", json!(id)).is_ok(), "{id}");
    }
    let too_long = format!("a.{}", "b".repeat(63));
    for id in [
        "",
        "a",
        ".a",
        "a.",
        "a..b",
        "A.b",
        "a.B",
        "a-b.c",
        "a.b_c",
        "a.ñ",
        "a.b\n",
        "a/b.c",
        "..",
        "nul.visor",
        "com1.visor",
        too_long.as_str(),
    ] {
        assert_eq!(with("/id", json!(id)), bad("id"), "{id}");
    }
}

#[test]
fn version_has_three_plain_numbers() {
    for text in [
        "",
        "1",
        "1.0",
        "1.0.0.0",
        "1.0.x",
        "+1.0.0",
        "01.0.0",
        "1..0",
        " 1.0.0",
        "1.0.0-beta",
        "4294967296.0.0",
    ] {
        assert_eq!(with("/version", json!(text)), bad("version"), "{text}");
    }
    assert!(with("/version", json!("0.0.4294967295")).is_ok());
    let version = |text| Version::parse(text).unwrap();
    assert!(version("1.10.0") > version("1.9.9"));
    assert!(version("2.0.0") > version("1.99.99"));
}

#[test]
fn texts_have_limits_and_no_tricks() {
    for (path, field, min, max) in [
        ("/name", "name", 1, 60),
        ("/author/name", "author.name", 1, 60),
        ("/author/url", "author.url", 0, 200),
        ("/license", "license", 1, 60),
        ("/privacy/statement", "privacy.statement", 1, 400),
    ] {
        assert!(with(path, json!("ñ".repeat(max))).is_ok(), "{field}");
        assert_eq!(with(path, json!("ñ".repeat(max + 1))), bad(field));
        assert_eq!(with(path, json!("")).is_ok(), min == 0, "{field}");
        for text in ["a\nb", "a\u{202e}b", " a", "a ", "\u{200b}", "\u{2028}"] {
            let result = with(path, json!(text));
            if text == "\u{200b}" && min == 0 {
                continue;
            }
            assert_eq!(result, bad(field), "{field}: {text:?}");
        }
        assert_eq!(with(path, json!(3)), bad(field));
    }
}

#[test]
fn what_cannot_be_seen_is_refused() {
    // El primero se ve igual a «Naygo»; los de relleno hangul se ven en blanco y cuentan como letras.
    for hidden in [
        '\u{200b}',
        '\u{2060}',
        '\u{feff}',
        '\u{ad}',
        '\u{3164}',
        '\u{115f}',
        '\u{1160}',
        '\u{ffa0}',
        '\u{180e}',
        '\u{2800}',
        '\u{e0001}',
    ] {
        for text in [format!("Nay{hidden}go"), hidden.to_string()] {
            assert_eq!(with("/name", json!(text)), bad("name"), "{text:?}");
        }
    }
    // Estos hacen falta para escribir bien, pero por sí solos no se ven.
    for text in [
        "می\u{200c}خواهم",
        "👩\u{200d}🚀 a",
        "a ❤\u{fe0f}",
        "葛\u{e0100}城",
    ] {
        assert!(with("/name", json!(text)).is_ok(), "{text:?}");
    }
    for text in ["\u{200c}", "\u{200d}", "\u{fe0f}", "\u{e0100}"] {
        assert_eq!(with("/name", json!(text)), bad("name"), "{text:?}");
    }
}

#[test]
fn permissions_are_known_and_available() {
    assert_eq!(
        with("/permissions", json!(["selected-file", "internet\u{202e}"])),
        Err(PackageError::UnknownPermission("internet".into()))
    );
    assert_eq!(
        with(
            "/permissions",
            json!(["selected-file", "network-connections"])
        ),
        Err(PackageError::Unsupported("network-connections"))
    );
    // Sin `selected-file` un visor no tiene qué mostrar.
    assert_eq!(with("/permissions", json!([])), bad("permissions"));
    assert_eq!(
        with("/permissions", json!(["selected-file", "selected-file"])),
        bad("permissions")
    );
    assert_eq!(
        with("/permissions", json!("selected-file")),
        bad("permissions")
    );
}

#[test]
fn later_stages_are_unsupported() {
    assert_eq!(
        with("/panels", json!([{ "id": "main" }])),
        Err(PackageError::Unsupported("panels"))
    );
    assert_eq!(with("/panels", json!({})), bad("panels"));
    assert_eq!(
        with("/runs", json!("background")),
        Err(PackageError::Unsupported("runs"))
    );
    assert_eq!(with("/runs", json!(true)), bad("runs"));
    assert_eq!(
        with("/privacy/servers", json!(["example.com"])),
        bad("privacy.servers")
    );
    assert_eq!(
        with("/privacy/collects_statistics", json!(0)),
        bad("privacy.collects_statistics")
    );
}

#[test]
fn viewers_have_limits() {
    let viewer = |n: usize| json!({ "id": format!("v{n}"), "extensions": [format!("t{n}")], "max_file_mb": 1 });
    let viewers = |count| Value::Array((0..count).map(viewer).collect());
    assert!(with("/viewers", viewers(8)).is_ok());
    assert_eq!(with("/viewers", viewers(9)), bad("viewers"));
    assert_eq!(with("/viewers", viewers(0)), bad("viewers"));
    assert_eq!(with("/viewers", json!(["obj"])), bad("viewers"));

    for id in ["", "a b", "Ñ", "../a", &"a".repeat(33)] {
        assert_eq!(with("/viewers/0/id", json!(id)), bad("viewers.id"), "{id}");
    }
    let types = |count: usize| Value::Array((0..count).map(|n| json!(format!("t{n}"))).collect());
    assert!(with("/viewers/0/extensions", types(16)).is_ok());
    assert_eq!(
        with("/viewers/0/extensions", types(17)),
        bad("viewers.extensions")
    );
    assert_eq!(
        with("/viewers/0/extensions", types(0)),
        bad("viewers.extensions")
    );
    for kind in ["", ".obj", "OBJ", "tar.gz", "ñ", &"a".repeat(17)] {
        assert_eq!(
            with("/viewers/0/extensions", json!([kind])),
            bad("viewers.extensions"),
            "{kind}"
        );
    }
    for size in [json!(0), json!(65), json!(-1), json!(1.5)] {
        assert_eq!(
            with("/viewers/0/max_file_mb", size),
            bad("viewers.max_file_mb")
        );
    }
    assert!(with("/viewers/0/max_file_mb", json!(64)).is_ok());
}

#[test]
fn viewers_do_not_repeat_ids_or_types() {
    let two = |id: &str, kind: &str| {
        json!([
            { "id": "a", "extensions": ["obj"], "max_file_mb": 1 },
            { "id": id, "extensions": [kind], "max_file_mb": 1 }
        ])
    };
    assert!(with("/viewers", two("b", "ply")).is_ok());
    assert_eq!(with("/viewers", two("a", "ply")), bad("viewers.id"));
    assert_eq!(with("/viewers", two("b", "obj")), bad("viewers.extensions"));
    assert_eq!(
        with("/viewers/0/extensions", json!(["obj", "obj"])),
        bad("viewers.extensions")
    );
}

#[test]
fn repeated_keys_are_rejected_at_any_depth() {
    let text = valid().to_string();
    for (original, repeated) in [
        (r#""license":"MIT""#, r#""license":"GPL","license":"MIT""#),
        (
            r#""license":"MIT""#,
            r#""l\u0069cense":"GPL","license":"MIT""#,
        ),
        (r#""servers":[]"#, r#""servers":["a"],"servers":[]"#),
        (
            r#""max_file_mb":20"#,
            r#""max_file_mb":64,"max_file_mb":20"#,
        ),
    ] {
        assert!(text.contains(original), "{original}");
        assert_eq!(
            parse(text.replace(original, repeated).as_bytes()),
            bad("json"),
            "{repeated}"
        );
    }
}

#[test]
fn malformed_json_never_panics() {
    let deep = "[".repeat(60_000);
    let deep_field = valid().to_string().replace(
        r#""panels":[]"#,
        &format!(r#""panels":{}{}"#, "[".repeat(500), "]".repeat(500)),
    );
    let text = valid().to_string();
    for json in [
        "",
        "null",
        "[]",
        "1",
        "{",
        deep.as_str(),
        deep_field.as_str(),
        &format!("{text}x"),
        &format!("{text}{text}"),
    ] {
        assert_eq!(parse(json.as_bytes()), bad("json"));
    }
    assert_eq!(parse(b"{\"schema\":1,\"name\":\"\xff\"}"), bad("json"));
    // La forma de lista que serde acepta para una estructura no es un manifiesto.
    assert_eq!(with("/author", json!(["ISGroth", ""])), bad("author"));
}
