// Naygo — naygo-ext: genera claves, empaqueta, firma e inspecciona extensiones.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Herramienta interna: sus textos van en español y sin traducir. Los errores del paquete se
//! muestran como dato (`BadManifest("license")`).

use naygo_core::extensions::engine;
use naygo_core::extensions::package::{self, Package, PACKED_MAX};
use naygo_core::extensions::signature::{self, Origin};
use std::collections::BTreeMap;
use std::fmt::Display;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "Uso:
  naygo-ext keygen <archivo>
  naygo-ext pack <carpeta> <salida.naygoext> --key <archivo>
  naygo-ext pack <carpeta> <salida.naygoext> --dev
  naygo-ext inspect <paquete>";

/// Lo que va en la carpeta de una extensión; `signature.json` lo genera `pack`.
const SOURCES: [&str; 3] = ["manifest.json", "module.wasm", "LICENSE"];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(text) => {
            eprintln!("{text}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["keygen", file] => keygen(Path::new(file)),
        ["pack", folder, output, "--dev"] => {
            pack(Path::new(folder), Path::new(output), &signature::dev_seed())
        }
        ["pack", folder, output, "--key", key] => {
            let seed = read_key(Path::new(key))?;
            pack(Path::new(folder), Path::new(output), &seed)
        }
        ["inspect", file] => {
            let bytes = read_limited(Path::new(file))?;
            let package = package::read(&bytes)
                .map_err(|error| format!("{file} no es un paquete válido: {error:?}"))?;
            Ok(describe(&package))
        }
        _ => Err(USAGE.into()),
    }
}

fn on<'a, E: Display>(path: &'a Path) -> impl Fn(E) -> String + 'a {
    move |error| format!("{}: {error}", path.display())
}

fn keygen(path: &Path) -> Result<String, String> {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).map_err(|error| format!("sin números aleatorios: {error}"))?;
    let public = signature::public_key(&seed).ok_or("clave inválida; intenta de nuevo")?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(on(path))?;
    file.write_all(signature::to_hex(&seed).as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(on(path))?;
    Ok(format!(
        "Clave privada guardada en {}\n\
         No debe entrar al repositorio ni compartirse. Guarda una copia: sin ella no puedes actualizar tu extensión.\n\
         Clave pública: {}",
        path.display(),
        signature::to_hex(&public)
    ))
}

fn read_key(path: &Path) -> Result<[u8; 32], String> {
    let text = fs::read_to_string(path).map_err(on(path))?;
    signature::from_hex(text.trim())
        .ok_or_else(|| format!("{}: no es una clave de naygo-ext", path.display()))
}

fn pack(folder: &Path, output: &Path, seed: &[u8; 32]) -> Result<String, String> {
    // Evita que un argumento cambiado de lugar pise la clave o un archivo de la extensión.
    if output.extension().is_none_or(|kind| kind != "naygoext") {
        return Err("la salida debe terminar en .naygoext".into());
    }
    let files = read_folder(folder)?;
    let bytes = package::build(&files, seed)
        .map_err(|error| format!("no se puede empaquetar: {error:?}"))?;
    let invalid = |error| format!("el paquete generado no es válido: {error:?}");
    let package = package::read(&bytes).map_err(invalid)?;
    engine::check(&package.module, &package.manifest.permissions).map_err(|error| {
        format!(
            "Naygo no podría usar module.wasm: {error}\n\
             El contrato y los máximos están en docs/EXTENSIONES.md."
        )
    })?;

    // Se publica recién después de releerlo del disco: si algo falla, sigue el paquete anterior.
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(on(parent))?;
    temporary
        .write_all(&bytes)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(on(output))?;
    let package = package::read(&read_limited(temporary.path())?).map_err(invalid)?;
    temporary.persist(output).map_err(on(output))?;
    Ok(describe(&package))
}

fn read_folder(folder: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    let mut unexpected = Vec::new();
    for entry in fs::read_dir(folder).map_err(on(folder))? {
        let entry = entry.map_err(on(folder))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_file = entry.file_type().map_err(on(&entry.path()))?.is_file();
        if is_file && SOURCES.contains(&name.as_str()) {
            files.insert(name, fs::read(entry.path()).map_err(on(&entry.path()))?);
        } else {
            unexpected.push(name);
        }
    }
    if unexpected.is_empty() {
        return Ok(files);
    }
    unexpected.sort();
    Err(format!(
        "la carpeta trae archivos que no van en el paquete: {}",
        unexpected.join(", ")
    ))
}

/// Un byte más que el tope basta para que `package::read` lo rechace por tamaño.
fn read_limited(path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(PACKED_MAX as u64 + 1).read_to_end(&mut bytes))
        .map_err(on(path))?;
    Ok(bytes)
}

fn describe(package: &Package) -> String {
    let origin = if signature::public_key(&signature::dev_seed()) == Some(package.public_key) {
        "clave de desarrollo"
    } else {
        match signature::origin(&package.public_key) {
            Origin::Isgroth => "ISGroth",
            Origin::External => "externa",
        }
    };
    format!(
        "{}\nMódulo: {} bytes\nOrigen: {origin}\nClave pública: {}\nSHA-256: {}",
        serde_json::to_string_pretty(&package.manifest).unwrap_or_default(),
        package.module.len(),
        signature::to_hex(&package.public_key),
        signature::to_hex(&package.sha256)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tempfile::TempDir;

    const MANIFEST: &str = r#"{
        "schema": 1, "api": 1, "id": "cl.ejemplo.visor", "version": "1.0.0", "name": "Visor",
        "author": { "name": "Ejemplo", "url": "" }, "license": "MIT",
        "permissions": ["selected-file"], "runs": "visible", "panels": [],
        "viewers": [{ "id": "main", "extensions": ["obj"], "max_file_mb": 20 }],
        "privacy": { "collects_statistics": false, "servers": [], "statement": "No recopila datos." }
    }"#;

    struct Setup {
        dir: TempDir,
    }

    impl Setup {
        fn new() -> Self {
            let setup = Self {
                dir: tempfile::tempdir().unwrap(),
            };
            fs::create_dir(setup.path("ext")).unwrap();
            setup.write("ext/manifest.json", MANIFEST);
            fs::write(setup.path("ext/module.wasm"), module(0)).unwrap();
            setup.write("ext/LICENSE", "MIT License");
            setup
        }

        fn path(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        fn write(&self, name: &str, text: &str) {
            fs::write(self.path(name), text).unwrap();
        }

        /// Los argumentos que parten con `@` son rutas dentro de la carpeta temporal.
        fn run(&self, args: &[&str]) -> Result<String, String> {
            let args: Vec<String> = args
                .iter()
                .map(|arg| match arg.strip_prefix('@') {
                    Some(name) => self.path(name).to_str().unwrap().to_owned(),
                    None => (*arg).to_owned(),
                })
                .collect();
            run(&args.iter().map(String::as_str).collect::<Vec<_>>())
        }
    }

    #[test]
    fn packs_with_a_new_key_and_inspects() {
        let setup = Setup::new();
        let generated = setup.run(&["keygen", "@key"]).unwrap();
        let seed = fs::read_to_string(setup.path("key")).unwrap();
        assert!(!generated.contains(&seed));
        assert!(generated.contains("repositorio"));
        let public = signature::public_key(&signature::from_hex(&seed).unwrap()).unwrap();
        assert!(generated.contains(&signature::to_hex(&public)));

        let packed = setup
            .run(&["pack", "@ext", "@a.naygoext", "--key", "@key"])
            .unwrap();
        assert!(packed.contains("cl.ejemplo.visor"));
        assert!(packed.contains("Origen: externa"));
        assert!(packed.contains(&signature::to_hex(&public)));
        assert_eq!(setup.run(&["inspect", "@a.naygoext"]).unwrap(), packed);
    }

    #[test]
    fn packs_with_the_development_key() {
        let setup = Setup::new();
        let packed = setup
            .run(&["pack", "@ext", "@a.naygoext", "--dev"])
            .unwrap();
        assert!(packed.contains("Origen: clave de desarrollo"));
    }

    #[test]
    fn keygen_does_not_overwrite() {
        let setup = Setup::new();
        setup.write("key", "importante");
        assert!(setup.run(&["keygen", "@key"]).is_err());
        assert_eq!(fs::read_to_string(setup.path("key")).unwrap(), "importante");
    }

    #[test]
    fn folder_with_other_files_is_refused_by_name() {
        let setup = Setup::new();
        setup.write("ext/notas.txt", "");
        setup.write("ext/signature.json", "{}");
        fs::create_dir(setup.path("ext/src")).unwrap();
        let error = setup
            .run(&["pack", "@ext", "@a.naygoext", "--dev"])
            .unwrap_err();
        assert!(error.contains("notas.txt, signature.json, src"), "{error}");
        assert!(!setup.path("a.naygoext").exists());
    }

    #[test]
    fn bad_extension_writes_nothing() {
        let setup = Setup::new();
        fs::remove_file(setup.path("ext/LICENSE")).unwrap();
        let error = setup
            .run(&["pack", "@ext", "@a.naygoext", "--dev"])
            .unwrap_err();
        assert!(error.contains("LICENSE"), "{error}");
        assert!(!setup.path("a.naygoext").exists());
    }

    /// Un módulo que cumple el contrato, con `extra` funciones vacías además de `alloc` y `run`.
    fn module(extra: u32) -> Vec<u8> {
        let leb = |mut value: u32| {
            let mut bytes = Vec::new();
            while value >= 0x80 {
                bytes.push(value as u8 | 0x80);
                value >>= 7;
            }
            bytes.push(value as u8);
            bytes
        };
        let section = |id, body: Vec<u8>| [vec![id], leb(body.len() as u32), body].concat();
        let functions = |own: &[u8], item: &[u8]| {
            let extra_items = item.repeat(extra as usize);
            [&leb(extra + 2), own, &extra_items].concat()
        };
        // Tipos: `(i32) -> i32`, `(i32, i32) -> i64` y `() -> ()`.
        let types = [
            3, 0x60, 1, 0x7f, 1, 0x7f, 0x60, 2, 0x7f, 0x7f, 1, 0x7e, 0x60, 0, 0,
        ];
        let exports = [
            b"\x03\x06memory\x02\0",
            &b"\x05alloc\0\0"[..],
            b"\x03run\0\x01",
        ];
        [
            b"\0asm\x01\0\0\0".to_vec(),
            section(1, types.to_vec()),
            section(3, functions(&[0, 1], &[2])),
            section(5, vec![1, 0, 1]),
            section(7, exports.concat()),
            section(
                10,
                functions(&[4, 0, 0x41, 0, 0x0b, 4, 0, 0x42, 0, 0x0b], &[2, 0, 0x0b]),
            ),
        ]
        .concat()
    }

    #[test]
    fn a_module_that_naygo_cannot_load_is_not_packed() {
        let setup = Setup::new();
        let pack = ["pack", "@ext", "@a.naygoext", "--dev"];
        fs::write(setup.path("ext/module.wasm"), module(100)).unwrap();
        setup.run(&pack).unwrap();
        fs::remove_file(setup.path("a.naygoext")).unwrap();

        // Más de las que acepta el motor.
        fs::write(setup.path("ext/module.wasm"), module(10_001)).unwrap();
        let error = setup.run(&pack).unwrap_err();
        assert!(error.contains("docs/EXTENSIONES.md"), "{error}");
        assert!(!setup.path("a.naygoext").exists());
    }

    #[test]
    fn a_module_that_naygo_would_not_run_is_not_packed() {
        let setup = Setup::new();
        // Válido, pero sin nada de lo que pide el contrato.
        setup.write("ext/module.wasm", "\0asm\x01\0\0\0");
        let result = setup.run(&["pack", "@ext", "@a.naygoext", "--dev"]);
        let error = result.unwrap_err();
        assert!(error.contains("`memory`"), "{error}");
        assert!(!setup.path("a.naygoext").exists());
    }

    #[test]
    fn failed_pack_keeps_the_previous_one_and_leaves_nothing() {
        let setup = Setup::new();
        let pack = ["pack", "@ext", "@out/a.naygoext", "--dev"];
        fs::create_dir(setup.path("out")).unwrap();
        setup.run(&pack).unwrap();
        let previous = fs::read(setup.path("out/a.naygoext")).unwrap();
        let names = || {
            let entries = fs::read_dir(setup.path("out")).unwrap();
            entries
                .map(|entry| entry.unwrap().file_name())
                .collect::<Vec<_>>()
        };

        setup.write("ext/manifest.json", "{}");
        assert!(setup.run(&pack).is_err());
        assert_eq!(fs::read(setup.path("out/a.naygoext")).unwrap(), previous);
        assert_eq!(names(), ["a.naygoext"]);

        setup.write("ext/manifest.json", &MANIFEST.replace("1.0.0", "1.0.1"));
        setup.run(&pack).unwrap();
        assert_ne!(fs::read(setup.path("out/a.naygoext")).unwrap(), previous);
        assert_eq!(names(), ["a.naygoext"]);

        // Un destino que no se puede reemplazar tampoco deja el temporal.
        fs::create_dir(setup.path("out/b.naygoext")).unwrap();
        assert!(setup
            .run(&["pack", "@ext", "@out/b.naygoext", "--dev"])
            .is_err());
        assert_eq!(names(), ["a.naygoext", "b.naygoext"]);
    }

    #[test]
    fn output_cannot_replace_the_key() {
        let setup = Setup::new();
        setup.run(&["keygen", "@key"]).unwrap();
        let seed = fs::read_to_string(setup.path("key")).unwrap();
        assert!(setup
            .run(&["pack", "@ext", "@key", "--key", "@key"])
            .is_err());
        assert_eq!(fs::read_to_string(setup.path("key")).unwrap(), seed);
    }

    #[test]
    fn unusable_input_is_an_error() {
        let setup = Setup::new();
        setup.write("key", "no es una clave");
        assert!(setup
            .run(&["pack", "@ext", "@a.naygoext", "--key", "@key"])
            .is_err());
        assert!(setup
            .run(&["inspect", "@key"])
            .unwrap_err()
            .contains("NotAPackage"));
        assert!(setup.run(&["inspect", "@nada"]).is_err());
        assert_eq!(setup.run(&["pack", "@ext"]), Err(USAGE.into()));
        assert_eq!(setup.run(&[]), Err(USAGE.into()));
    }
}
