// Naygo — pruebas del paquete .naygoext, incluidos los hostiles.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use crate::extensions::{manifest, signature};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Write};

const SEED: [u8; 32] = [7; 32];
const MIB: usize = 1024 * 1024;

pub(in crate::extensions) fn source() -> Files {
    [
        (MANIFEST, manifest::tests::valid().to_string().into_bytes()),
        (MODULE, b"\0asm\x01\0\0\0".to_vec()),
        (LICENSE, b"MIT License\r\n\r\nTexto\x1b[31m".to_vec()),
    ]
    .map(|(name, bytes)| (name.to_owned(), bytes))
    .into()
}

/// Los cuatro archivos, firmados como corresponde pero sin las revisiones de `build`.
fn signed(mut files: Files) -> Files {
    let signature = sign_files(&files, &SEED).unwrap();
    files.insert(SIGNATURE.into(), signature);
    files
}

fn zipped(files: &Files) -> Vec<u8> {
    zip_files(files).unwrap()
}

/// Un paquete bien firmado al que después le cambian un archivo.
fn altered(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut files = signed(source());
    files.insert(name.into(), bytes.to_vec());
    zipped(&files)
}

fn replace_all(bytes: &mut [u8], from: &[u8], to: &[u8]) -> usize {
    assert_eq!(from.len(), to.len());
    let places: Vec<usize> = (0..=bytes.len() - from.len())
        .filter(|&at| bytes[at..].starts_with(from))
        .collect();
    for &at in &places {
        bytes[at..at + to.len()].copy_from_slice(to);
    }
    places.len()
}

fn error(bytes: &[u8]) -> PackageError {
    read(bytes).unwrap_err()
}

#[test]
fn built_package_is_read_back() {
    let files = source();
    let bytes = build(&files, &SEED).unwrap();
    let package = read(&bytes).unwrap();
    assert_eq!(package.manifest.id, "cl.isgroth.visor-obj");
    assert_eq!(package.module, files[MODULE]);
    assert_eq!(package.license_text, "MIT License\n\nTexto[31m");
    assert_eq!(Some(package.public_key), signature::public_key(&SEED));
    assert_eq!(package.sha256[..], Sha256::digest(&bytes)[..]);
    assert_eq!(
        build(&files, &SEED).unwrap(),
        bytes,
        "mismo contenido, mismo paquete"
    );
}

/// Fija el formato firmado: si cambia, los paquetes ya publicados dejan de valer.
#[test]
fn signed_message_has_the_documented_layout() {
    let files = source();
    let mut expected = b"naygo-extension-v1\0".to_vec();
    for name in [LICENSE, MANIFEST, MODULE] {
        let content = &files[name];
        expected.extend((name.len() as u32).to_le_bytes());
        expected.extend(name.as_bytes());
        expected.extend((content.len() as u64).to_le_bytes());
        expected.extend(Sha256::digest(content));
    }
    let (key, signature) = signature::sign(&SEED, &expected).unwrap();
    let written: serde_json::Value =
        serde_json::from_slice(&sign_files(&files, &SEED).unwrap()).unwrap();
    assert_eq!(
        written,
        serde_json::json!({
            "algorithm": "ed25519",
            "public_key": signature::to_hex(&key),
            "signature": signature::to_hex(&signature),
        })
    );
}

#[test]
fn any_altered_file_breaks_the_signature() {
    let manifest = String::from_utf8(source()[MANIFEST].clone()).unwrap();
    assert_eq!(
        error(&altered(MODULE, b"\0asm\x02\0\0\0")),
        PackageError::BadSignature
    );
    assert_eq!(
        error(&altered(MANIFEST, manifest.replace("20", "64").as_bytes())),
        PackageError::BadSignature
    );
    assert_eq!(
        error(&altered(LICENSE, b"Otra")),
        PackageError::BadSignature
    );
}

#[test]
fn signature_is_checked_before_reading_the_manifest() {
    assert_eq!(error(&altered(MANIFEST, b"{")), PackageError::BadSignature);
    let mut files = source();
    files.insert(MANIFEST.into(), b"{".to_vec());
    assert_eq!(
        error(&zipped(&signed(files))),
        PackageError::BadManifest("json")
    );
}

#[test]
fn signature_file_is_strict() {
    let good = String::from_utf8(signed(source())[SIGNATURE].clone()).unwrap();
    let key = signature::to_hex(&signature::public_key(&SEED).unwrap());
    let other = signature::to_hex(&signature::public_key(&[8; 32]).unwrap());
    for bad in [
        String::new(),
        "{}".into(),
        "[]".into(),
        good.replace("ed25519", "none"),
        good.replace(&key, &other),
        good.replace(&key, &key.to_uppercase()),
        good.replace(&key, &key[2..]),
        good.replacen('{', r#"{"extra":1,"#, 1),
        good.replacen('{', r#"{"algorithm":"ed25519","#, 1),
    ] {
        assert_ne!(bad, good);
        assert_eq!(
            error(&altered(SIGNATURE, bad.as_bytes())),
            PackageError::BadSignature,
            "{bad}"
        );
    }
}

#[test]
fn needs_the_four_files() {
    for name in [MANIFEST, MODULE, LICENSE] {
        let mut files = signed(source());
        files.remove(name);
        assert_eq!(error(&zipped(&files)), PackageError::MissingFile(name));
        files.insert(name.into(), Vec::new());
        assert_eq!(
            error(&zipped(&files)),
            PackageError::MissingFile(name),
            "{name} vacío"
        );
    }
    assert_eq!(error(&zipped(&source())), PackageError::Unsigned);
}

#[test]
fn unexpected_names_are_rejected() {
    for name in [
        "leeme.txt",
        "icons/a.png",
        "Manifest.json",
        "MODULE.WASM",
        "manifest.json ",
        "icons/",
    ] {
        let error = error(&altered(name, b"x"));
        assert!(
            matches!(error, PackageError::UnexpectedFile(_)),
            "{name}: {error:?}"
        );
    }
    for name in [
        "../a",
        "a/../b",
        "/a",
        "C:a",
        "C:/a",
        "a\\b",
        "..",
        "./manifest.json",
        "//s/a",
        "",
    ] {
        let error = error(&altered(name, b"x"));
        assert!(
            matches!(error, PackageError::BadPath(_)),
            "{name}: {error:?}"
        );
    }
    let hostile = format!("a\n\u{202e}{}", "b".repeat(60_000));
    let PackageError::UnexpectedFile(shown) = error(&altered(&hostile, b"x")) else {
        panic!("se aceptó un nombre hostil");
    };
    assert_eq!(shown, format!("a{}", "b".repeat(79)));
}

/// `ZipArchive` se queda con el último de dos nombres iguales, sin avisar.
#[test]
fn repeated_names_are_rejected() {
    let mut files = signed(source());
    files.insert("module.wasX".into(), b"otro".to_vec());
    let mut bytes = zipped(&files);
    assert_eq!(replace_all(&mut bytes, b"module.wasX", b"module.wasm"), 2);
    assert_eq!(zip::ZipArchive::new(Cursor::new(&bytes)).unwrap().len(), 4);
    assert_eq!(error(&bytes), PackageError::UnexpectedFile(MODULE.into()));
}

#[test]
fn sizes_are_measured_on_what_comes_out() {
    let forged = |name: &str, size: usize| {
        let mut files = signed(source());
        files.insert(name.into(), vec![0; size]);
        let mut bytes = zipped(&files);
        let (real, declared) = ((size as u32).to_le_bytes(), 100u32.to_le_bytes());
        assert_eq!(replace_all(&mut bytes, &real, &declared), 2);
        bytes
    };
    let bomb = forged(MODULE, 33 * MIB);
    assert!(bomb.len() < MIB);
    assert_eq!(error(&bomb), PackageError::TooBig);
    for name in [MANIFEST, LICENSE, SIGNATURE] {
        assert_eq!(
            error(&forged(name, 33 * MIB)),
            PackageError::TooBig,
            "{name}"
        );
    }
    // Bajo el tope, pero con otro tamaño del declarado.
    assert_eq!(error(&forged(MODULE, 70_000)), PackageError::NotAPackage);
}

/// Bytes sin firmar dentro de una entrada, con los tamaños y posiciones del ZIP ajustados.
#[test]
fn bytes_after_the_compressed_data_are_rejected() {
    const EXTRA: u32 = 5;
    let mut padded = zipped(&signed(source()));
    let u32_at =
        |bytes: &[u8], at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let data_end = 30 + LICENSE.len() + u32_at(&padded, 18) as usize;
    padded.splice(data_end..data_end, [0xaa; EXTRA as usize]);
    let end = padded.len() - 22;
    let entries: Vec<usize> = (0..end)
        .filter(|&at| padded[at..].starts_with(b"PK\x01\x02"))
        .collect();
    // Tamaño comprimido en ambos lados, posición de las demás entradas y del directorio.
    let mut fields = vec![18, entries[0] + 20, end + 16];
    fields.extend(entries[1..].iter().map(|entry| entry + 42));
    for at in fields {
        let value = u32_at(&padded, at) + EXTRA;
        padded[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    let mut others = zip::ZipArchive::new(Cursor::new(&padded)).unwrap();
    let mut text = Vec::new();
    std::io::copy(&mut others.by_name(LICENSE).unwrap(), &mut text).unwrap();
    assert_eq!(text, source()[LICENSE], "sigue siendo un ZIP legible");
    assert_eq!(error(&padded), PackageError::NotAPackage);
}

#[test]
fn flags_method_and_checksum_must_match() {
    let bytes = zipped(&signed(source()));
    let entry = (0..bytes.len())
        .find(|&at| bytes[at..].starts_with(b"PK\x01\x02"))
        .unwrap();
    for (local, central) in [(6, 8), (8, 10), (14, 16)] {
        let mut changed = bytes.clone();
        changed[local] ^= 2;
        changed[entry + central] ^= 2;
        assert_eq!(error(&changed), PackageError::NotAPackage, "{local}");
    }
}

#[test]
fn each_file_has_a_limit() {
    let mut files = source();
    files.insert(MODULE.into(), vec![0; 8 * MIB]);
    assert_eq!(
        read(&build(&files, &SEED).unwrap()).unwrap().module.len(),
        8 * MIB
    );
    files.insert(MODULE.into(), vec![0; 8 * MIB + 1]);
    assert_eq!(build(&files, &SEED), Err(PackageError::TooBig));
    assert_eq!(error(&zipped(&signed(files))), PackageError::TooBig);

    for (name, max) in [(MANIFEST, 64 * 1024), (LICENSE, MIB), (SIGNATURE, 4096)] {
        assert_eq!(
            error(&altered(name, &vec![b' '; max + 1])),
            PackageError::TooBig,
            "{name}"
        );
    }
    assert_eq!(error(&vec![0; PACKED_MAX + 1]), PackageError::TooBig);
}

#[test]
fn a_huge_declared_size_reserves_nothing() {
    let mut bytes = zipped(&signed(source()));
    let size = source()[LICENSE].len() as u32;
    assert_eq!(
        replace_all(&mut bytes, &size.to_le_bytes(), &u32::MAX.to_le_bytes()),
        2
    );
    assert_eq!(error(&bytes), PackageError::TooBig);
}

#[test]
fn only_a_plain_zip_is_a_package() {
    assert_eq!(error(b"no es un zip"), PackageError::NotAPackage);
    assert_eq!(error(b""), PackageError::NotAPackage);
    assert_eq!(error(&[0; 100]), PackageError::NotAPackage);
    assert_eq!(
        error(&zipped(&Files::new())),
        PackageError::MissingFile(MANIFEST)
    );

    let bytes = zipped(&signed(source()));
    let mut before = b"MZ".to_vec();
    before.extend(&bytes);
    assert_eq!(error(&before), PackageError::NotAPackage, "datos antes");
    let mut after = bytes.clone();
    after.push(0);
    assert_eq!(error(&after), PackageError::NotAPackage, "datos después");

    let mut commented = zip::ZipWriter::new(Cursor::new(Vec::new()));
    commented.set_comment("hola");
    for (name, content) in signed(source()) {
        commented
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        commented.write_all(&content).unwrap();
    }
    assert_eq!(
        error(&commented.finish().unwrap().into_inner()),
        PackageError::NotAPackage,
        "comentario"
    );
}

/// Archivos que `ZipArchive` recorrería enteros: aquí se cortan por la cantidad que declaran.
#[test]
fn too_many_entries_are_not_unpacked() {
    let many: Files = (0..65).map(|n| (format!("f{n}"), Vec::new())).collect();
    assert_eq!(error(&zipped(&many)), PackageError::NotAPackage);

    let mut bytes = zipped(&signed(source()));
    let end = bytes.len() - 22;
    for at in [end + 8, end + 10] {
        bytes[at..at + 2].copy_from_slice(&u16::MAX.to_le_bytes());
    }
    assert_eq!(error(&bytes), PackageError::NotAPackage);
}

/// El directorio y las cabeceras locales deben describir lo mismo.
#[test]
fn both_zip_listings_must_agree() {
    let bytes = zipped(&signed(source()));
    let names: Vec<usize> = (0..bytes.len())
        .filter(|&at| bytes[at..].starts_with(MODULE.as_bytes()))
        .collect();
    assert_eq!(names.len(), 2);
    for at in names {
        let mut one_side = bytes.clone();
        one_side[at] = b'M';
        assert_eq!(error(&one_side), PackageError::NotAPackage);
    }
    // Una entrada que el directorio no nombra.
    let mut files = signed(source());
    files.insert("zz-oculto".into(), b"x".to_vec());
    let hidden = zipped(&files);
    let start = |sig: &[u8]| {
        (0..hidden.len())
            .rev()
            .find(|&at| hidden[at..].starts_with(sig))
            .unwrap()
    };
    let (entry, end) = (start(b"PK\x01\x02"), start(b"PK\x05\x06"));
    let mut without = [&hidden[..entry], &hidden[end..]].concat();
    let new_end = without.len() - 22;
    for at in [new_end + 8, new_end + 10] {
        without[at..at + 2].copy_from_slice(&4u16.to_le_bytes());
    }
    let size = u32::from_le_bytes(without[new_end + 12..new_end + 16].try_into().unwrap())
        - (end - entry) as u32;
    without[new_end + 12..new_end + 16].copy_from_slice(&size.to_le_bytes());
    assert_eq!(
        zip::ZipArchive::new(Cursor::new(&without)).unwrap().len(),
        4
    );
    assert_eq!(error(&without), PackageError::NotAPackage);
}

/// Cambiar o cortar cualquier byte nunca hace caer la lectura ni entrega otro contenido.
#[test]
fn damaged_packages_never_panic_or_change_content() {
    let bytes = zipped(&signed(source()));
    let original = read(&bytes).unwrap();
    for at in 0..bytes.len() {
        assert!(read(&bytes[..at]).is_err());
        for mask in [0x01, 0x80, 0xff] {
            let mut damaged = bytes.clone();
            damaged[at] ^= mask;
            if let Ok(package) = read(&damaged) {
                assert_eq!(package.manifest, original.manifest);
                assert_eq!(package.module, original.module);
                assert_eq!(package.license_text, original.license_text);
                assert_eq!(package.public_key, original.public_key);
            }
        }
    }
}

#[test]
fn build_refuses_what_read_would_refuse() {
    let mut extra = source();
    extra.insert("leeme.txt".into(), Vec::new());
    assert_eq!(
        build(&extra, &SEED),
        Err(PackageError::UnexpectedFile("leeme.txt".into()))
    );
    assert_eq!(
        build(&signed(source()), &SEED),
        Err(PackageError::UnexpectedFile(SIGNATURE.into()))
    );

    let mut missing = source();
    missing.remove(LICENSE);
    assert_eq!(
        build(&missing, &SEED),
        Err(PackageError::MissingFile(LICENSE))
    );

    let mut bad = source();
    bad.insert(MANIFEST.into(), b"{}".to_vec());
    assert_eq!(build(&bad, &SEED), Err(PackageError::BadManifest("schema")));
    assert_eq!(build(&source(), &[0; 32]), Err(PackageError::BadSignature));
}
