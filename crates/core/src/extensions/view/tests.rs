// Naygo — pruebas del contrato de datos del visor.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use crate::preview_wire::{Response, TEXT_MAX};

fn output(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(body);
    out
}

fn image(width: u32, height: u32, pixels: usize) -> Vec<u8> {
    let mut body = width.to_le_bytes().to_vec();
    body.extend(height.to_le_bytes());
    body.resize(8 + pixels, 7);
    output(2, &body)
}

/// Un triángulo, con `unit` como unidad y `last` como último índice.
fn scene(unit: &str, last: u32) -> Vec<u8> {
    let mut body = Vec::new();
    for n in [3, 1, unit.len() as u32] {
        body.extend(n.to_le_bytes());
    }
    for value in [0f32, 0., 0., 1., 0., 0., 0., 1., 0.] {
        body.extend(value.to_le_bytes());
    }
    for n in [0, 1, last] {
        body.extend(u32::to_le_bytes(n));
    }
    body.extend(unit.as_bytes());
    output(3, &body)
}

fn rejected(bytes: &[u8]) {
    let kind = decode(bytes).map_err(|e| e.kind());
    assert_eq!(kind.err(), Some(std::io::ErrorKind::InvalidData));
}

#[test]
fn text_and_message() {
    assert_eq!(
        decode(&output(1, "hola\n\tñ".as_bytes())).unwrap(),
        Response::Text {
            text: "hola\n\tñ".into(),
            truncated: false,
            bytes_read: None
        }
    );
    assert_eq!(
        decode(&output(4, b"no pude")).unwrap(),
        Response::Message("no pude".into())
    );
}

#[test]
fn text_and_message_are_cleaned() {
    let dirty = "a\u{202e}b\u{0}".as_bytes();
    let Response::Text { text, .. } = decode(&output(1, dirty)).unwrap() else {
        panic!("se esperaba texto");
    };
    assert_eq!(text, "ab");
    assert_eq!(
        decode(&output(4, dirty)).unwrap(),
        Response::Message("ab".into())
    );
}

#[test]
fn image_up_to_the_side_limit() {
    assert_eq!(
        decode(&image(2, 1, 8)).unwrap(),
        Response::Image {
            width: 2,
            height: 1,
            rgba: vec![7; 8]
        }
    );
    assert!(decode(&image(2048, 1, 8192)).is_ok());
}

#[test]
fn image_with_wrong_size_is_rejected() {
    rejected(&image(2, 1, 7));
    rejected(&image(2, 1, 9));
    rejected(&image(0, 1, 0));
    rejected(&image(2049, 1, 2049 * 4));
    rejected(&image(1, 2049, 2049 * 4));
    rejected(&image(u32::MAX, u32::MAX, 4));
}

#[test]
fn scene_is_read_and_its_unit_cleaned() {
    for unit in ["mm", "m\u{202e}\nm"] {
        let Response::Scene(read) = decode(&scene(unit, 2)).unwrap() else {
            panic!("se esperaba una escena");
        };
        assert_eq!(read.info.triangle_count, 1);
        assert_eq!(read.info.dimensions, [1., 1., 0.]);
        assert_eq!(read.info.unit, "mm");
        // La geometría y la unidad que se guardan junto a ella también salen limpias.
        let mut written = Vec::new();
        read.write_wire(&mut written).unwrap();
        assert_eq!(written, scene("mm", 2)[1..]);
    }
}

#[test]
fn broken_scene_is_rejected() {
    rejected(&scene("mm", 3));
    let mut trailing = scene("mm", 2);
    trailing.push(0);
    rejected(&trailing);
    let mut huge = scene("mm", 2);
    huge[1..5].copy_from_slice(&u32::MAX.to_le_bytes());
    rejected(&huge);
}

#[test]
fn unknown_empty_and_non_utf8_are_rejected() {
    for bytes in [
        &[][..],
        &[0],
        &[5, 0],
        &[99],
        &[1, 0xff],
        &[4, 0xc3],
        &[2, 1, 0, 0, 0, 1, 0, 0],
    ] {
        assert!(decode(bytes).is_err(), "{bytes:?}");
    }
}

#[test]
fn text_over_the_limit_is_rejected() {
    for kind in [1, 4] {
        assert!(decode(&output(kind, &vec![b'a'; TEXT_MAX])).is_ok());
        rejected(&output(kind, &vec![b'a'; TEXT_MAX + 1]));
    }
}

fn request() -> ViewRequest {
    ViewRequest {
        api: 1,
        viewer: "obj".into(),
        language: "es".into(),
        file: FileFacts {
            name: "pieza.obj".into(),
            size: 12,
            modified: Some(1_700_000_000),
        },
        permissions: vec![Permission::SelectedFile],
    }
}

#[test]
fn request_travels_complete_but_the_module_gets_no_permissions() {
    let full = serde_json::to_value(request()).unwrap();
    assert_eq!(full["permissions"], serde_json::json!(["selected-file"]));
    let back: ViewRequest = serde_json::from_value(full).unwrap();
    assert_eq!(back, request());

    let input: serde_json::Value =
        serde_json::from_slice(&request().module_input().unwrap()).unwrap();
    assert_eq!(
        input,
        serde_json::json!({
            "api": 1,
            "viewer": "obj",
            "language": "es",
            "file": { "name": "pieza.obj", "size": 12, "modified": 1_700_000_000 }
        })
    );
}

#[test]
fn request_rejects_unknown_fields() {
    let full = serde_json::to_value(request()).unwrap();
    for pointer in ["", "/file"] {
        let mut changed = full.clone();
        changed.pointer_mut(pointer).unwrap()["path"] = "x".into();
        assert!(serde_json::from_value::<ViewRequest>(changed).is_err());
    }
}
