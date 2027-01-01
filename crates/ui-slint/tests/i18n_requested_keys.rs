// Naygo — todo texto que la interfaz pide por clave existe en el catálogo.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Una clave que no existe se muestra tal cual en pantalla: la operación de borrar se llamó
// «ops.file_kind_delete» en vez de «Eliminar». Se revisan las claves escritas completas en el código;
// las que se arman por partes quedan fuera.
use std::{collections::BTreeSet, path::Path};

const CATALOG: &str = include_str!("../../core/src/i18n/es.json");

/// Las claves de `config.t("…")` y `c.t("…")` de un archivo, con o sin salto de línea al medio.
fn requested_keys(source: &str) -> impl Iterator<Item = &str> {
    source.match_indices(".t(").filter_map(|(at, call)| {
        let caller = source[..at].trim_end();
        if !caller.ends_with("config") && !caller.ends_with(" c") && !caller.ends_with("(c") {
            return None;
        }
        let argument = source[at + call.len()..].trim_start();
        argument.strip_prefix('"')?.split('"').next()
    })
}

fn visit(dir: &Path, found: &mut BTreeSet<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            visit(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let source = std::fs::read_to_string(&path).unwrap();
            let file = path.file_name().unwrap().to_string_lossy();
            found.extend(requested_keys(&source).map(|key| (key.into(), file.to_string())));
        }
    }
}

#[test]
fn cada_clave_pedida_existe_en_el_catalogo() {
    let catalog: std::collections::HashMap<String, String> = serde_json::from_str(CATALOG).unwrap();
    let mut found = BTreeSet::new();
    visit(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(found.len() > 100, "la búsqueda dejó de encontrar claves");
    found.retain(|(key, _)| !catalog.contains_key(key));
    assert!(found.is_empty(), "claves que no existen: {found:?}");
}
