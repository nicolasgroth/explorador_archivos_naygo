// Naygo — pruebas del lector .obj.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;

const TRIANGLE: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\n";

#[derive(Debug, PartialEq)]
struct Scene {
    vertices: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
}

fn parse(contents: impl AsRef<[u8]>) -> Result<Scene, Problem> {
    parse_in_steps(contents, usize::MAX)
}

/// Entrega a lo sumo `step` bytes por lectura.
fn parse_in_steps(contents: impl AsRef<[u8]>, step: usize) -> Result<Scene, Problem> {
    let contents = contents.as_ref();
    let mut rest = contents;
    read_geometry(contents.len() as u64, |buffer| {
        let count = rest.len().min(buffer.len()).min(step);
        buffer[..count].copy_from_slice(&rest[..count]);
        rest = &rest[count..];
        count
    })
    .and_then(Geometry::finish)
    .map(|output| decode(&output))
}

fn decode(output: &[u8]) -> Scene {
    assert_eq!(output[0], SCENE);
    let (words, rest) = output[1..].as_chunks::<4>();
    assert!(rest.is_empty());
    let count = |at: usize| u32::from_le_bytes(words[at]) as usize;
    assert_eq!(count(2), 0, "sin unidad");
    let (items, rest) = words[3..].as_chunks::<3>();
    assert!(rest.is_empty());
    assert_eq!(items.len(), count(0) + count(1));
    let (vertices, triangles) = items.split_at(count(0));
    Scene {
        vertices: vertices
            .iter()
            .map(|item| item.map(f32::from_le_bytes))
            .collect(),
        triangles: triangles
            .iter()
            .map(|item| item.map(u32::from_le_bytes))
            .collect(),
    }
}

fn triangles(contents: &str) -> Vec<[u32; 3]> {
    parse(contents).unwrap().triangles
}

#[test]
fn faces_become_triangles_in_order() {
    let contents = "v 1 0 0\nv 2 0 0\nv 3 1 0\nv 2 2 0\nv 1 2 0\n\
                    f 1 2 3\nf 1 2 3 4\nf 5 4 3 2 1\n";
    let scene = parse(contents).unwrap();
    assert_eq!(scene.vertices[3], [2.0, 2.0, 0.0]);
    assert_eq!(
        scene.triangles,
        [
            [0, 1, 2],
            [0, 1, 2],
            [0, 2, 3],
            [4, 3, 2],
            [4, 2, 1],
            [4, 1, 0]
        ]
    );
}

#[test]
fn negative_indices_count_back_from_the_last_vertex_read() {
    let contents = format!("{TRIANGLE}f -3 -2 -1\nv 9 9 9\nf -1 1 -4\n");
    assert_eq!(triangles(&contents), [[0, 1, 2], [3, 0, 0]]);
}

#[test]
fn texture_and_normal_references_are_ignored() {
    for face in [
        "f 1 2 3",
        "f 1/7 2/8 3/9",
        "f 1//7 2//8 3//9",
        "f 1/7/7 2/8/8 3/9/9",
        "f -3//-1 -2/5/1 3",
    ] {
        let contents = format!("{TRIANGLE}vt 0 0\nvn 0 0 1\n{face}\n");
        assert_eq!(triangles(&contents), [[0, 1, 2]], "{face}");
    }
}

#[test]
fn everyday_variations_of_the_format() {
    let expected = parse(format!("{TRIANGLE}f 1 2 3\n")).unwrap();
    for contents in [
        format!("{TRIANGLE}f 1 2 3"),
        format!("{TRIANGLE}f 1 2 3\n").replace('\n', "\r\n"),
        format!("\u{feff}{TRIANGLE}f 1 2 3\n"),
        format!("# pieza\nmtllib a.mtl\no uno\n{TRIANGLE}\n\nusemtl b\ns off\nf 1 2 3 # cara\n"),
        "v 0 0 0 1.0\nv 1e0 0 -0 0.5 0.5 0.5\n\t v  0\t+1. .0 # tercero\nf 1 2 3\n".into(),
    ] {
        assert_eq!(parse(&contents).unwrap(), expected, "{contents:?}");
    }
}

#[test]
fn lines_split_between_reads() {
    let contents = format!("{TRIANGLE}f 1 2 3\r\nv 12345 67.5 -8\nf 2 3 4");
    let expected = parse(&contents).unwrap();
    for step in 1..contents.len() {
        assert_eq!(parse_in_steps(&contents, step).unwrap(), expected, "{step}");
    }
}

#[test]
fn lines_split_between_blocks() {
    let mut contents = String::from("v 0 0 0\n");
    // Cada relleno deja la línea que sigue a caballo de un múltiplo del bloque.
    let pad = |contents: &mut String, end: usize| {
        let filler = end - contents.len() - 2;
        contents.push('#');
        contents.push_str(&"x".repeat(filler));
        contents.push('\n');
    };
    pad(&mut contents, CHUNK - 6);
    contents.push_str("v 12345 0 0\n");
    pad(&mut contents, 2 * CHUNK - 5);
    contents.push_str("v 0 67.5 0\r\n");
    // Una sola línea más larga que un bloque.
    pad(&mut contents, 4 * CHUNK - 4);
    contents.push_str("f 1 2 3\n");
    let scene = parse(&contents).unwrap();
    assert_eq!(scene.triangles, [[0, 1, 2]]);
    assert_eq!(scene.vertices[1..], [[12345.0, 0.0, 0.0], [0.0, 67.5, 0.0]]);
}

#[test]
fn lines_joined_with_a_backslash() {
    let expected = parse(format!("{TRIANGLE}f 1 2 3\n")).unwrap();
    for contents in [
        format!("{TRIANGLE}f 1 \\\n2 3\n"),
        format!("{TRIANGLE}f 1 2\\\n3\n"),
        format!("{TRIANGLE}f \\\n \\\n1/4/4\\\n2//4 \\\n  3\\\n\n"),
        format!("{TRIANGLE}f 1 2 3\\"),
        "v 0 0 0\nv 1 0\\\n0\nv 0 1 \\\n 0 0.5 \\\n0.5\nf 1 2 3\n".into(),
        // En un comentario no une: se perdería la línea que sigue.
        format!("# C:\\piezas\\\n{TRIANGLE}f 1 2 3 # cara \\\n"),
    ] {
        for contents in [contents.replace('\n', "\r\n"), contents] {
            for step in 1..contents.len() {
                let scene = parse_in_steps(&contents, step);
                assert_eq!(scene.as_ref(), Ok(&expected), "{contents:?} de a {step}");
            }
        }
    }
    for face in ["f 1 2 3\\4", "f 1 2 \\ 3", "f 1 2 \\\r3"] {
        let result = parse(format!("{TRIANGLE}{face}\n"));
        assert_eq!(result, Err(Problem::BadIndex), "{face:?}");
    }
}

#[test]
fn joined_lines_split_between_blocks() {
    // El bloque termina justo antes o después de cada byte de la unión.
    for end in [CHUNK - 3, CHUNK - 2, CHUNK - 1, CHUNK, CHUNK + 1] {
        let mut contents = format!("{TRIANGLE}#");
        contents.push_str(&"x".repeat(end - contents.len() - 8));
        contents.push_str("\nf 1 2 \\\r\n3\n");
        assert_eq!(triangles(&contents), [[0, 1, 2]], "{end}");
    }
}

#[test]
fn joined_lines_count_as_one_for_the_limit() {
    let joined = |length: usize| {
        let lines = " 1 2 3\\\n".repeat(length / 8);
        format!("{TRIANGLE}f{lines}\n")
    };
    assert!(parse(joined(LINE_MAX - 2 * CHUNK)).is_ok());
    assert_eq!(parse(joined(LINE_MAX + 2 * CHUNK)), Err(Problem::NotText));
}

#[test]
fn faces_can_come_before_their_vertices() {
    assert_eq!(triangles(&format!("f 1 2 3\n{TRIANGLE}")), [[0, 1, 2]]);
    let contents = "v 0 0 0\nf -1 2 3\nv 1 0 0\nv 0 1 0\nf 3 -2 -3\n";
    assert_eq!(triangles(contents), [[0, 1, 2], [2, 1, 0]]);
    for contents in [
        format!("f 1 2 4\n{TRIANGLE}"),
        // Los negativos cuentan desde lo leído hasta esa cara.
        format!("f -1 -2 -3\n{TRIANGLE}"),
        "f 1 2 3\n".into(),
        format!("f 1 2 4294967297\n{TRIANGLE}"),
    ] {
        assert_eq!(parse(&contents), Err(Problem::BadIndex), "{contents}");
    }
}

#[test]
fn utf16_is_not_text() {
    let contents = format!("{TRIANGLE}f 1 2 3\n");
    for bom in ["", "\u{feff}"] {
        let units: Vec<u16> = format!("{bom}{contents}").encode_utf16().collect();
        let little: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        let big: Vec<u8> = units.iter().flat_map(|unit| unit.to_be_bytes()).collect();
        assert_eq!(parse(little), Err(Problem::NotText), "{bom:?}");
        assert_eq!(parse(big), Err(Problem::NotText), "{bom:?}");
    }
    let late = format!("{contents}#{}\0\n", "x".repeat(CHUNK));
    assert_eq!(parse(late), Err(Problem::NotText));
}

#[test]
fn files_without_faces() {
    for contents in ["", "\n\n", "\u{feff}", "# nada", TRIANGLE, "vn 0 0 1\n"] {
        assert_eq!(parse(contents), Err(Problem::NoFaces), "{contents:?}");
    }
}

#[test]
fn bad_indices() {
    for face in [
        "f 0 1 2",
        "f 1 2 4",
        "f -4 -2 -1",
        "f 1 2 99999999999999999999",
        "f 1 2 -9223372036854775808",
        "f a b c",
        "f 1 2 /3",
        "f 1.5 2 3",
        "f 1 2 3x",
        "f - 2 3",
        // Su valor en 64 bits, dado vuelta, sería 1.
        "f 1 2 18446744073709551617",
    ] {
        let result = parse(format!("{TRIANGLE}{face}\n"));
        assert_eq!(result, Err(Problem::BadIndex), "{face}");
    }
}

#[test]
fn short_faces() {
    for face in ["f", "f 1", "f 1 2", "f 1 2 # 3"] {
        let result = parse(format!("{TRIANGLE}{face}\n"));
        assert_eq!(result, Err(Problem::ShortFace), "{face}");
    }
}

#[test]
fn bad_vertices() {
    for vertex in [
        "v NaN 0 0",
        "v 0 inf 0",
        "v 0 0 -infinity",
        "v 1e99 0 0",
        // Finito, pero el ancho del modelo ya no lo sería.
        "v 3e38 0 0",
        "v 1 2",
        "v",
        "v a b c",
        "v 1,5 0 0",
        "v . 0 0",
        "v - 0 0",
        "v 1.2.3 0 0",
        "v 1# 0 0",
    ] {
        let result = parse(format!("{vertex}\n{TRIANGLE}f 1 2 3\n"));
        assert_eq!(result, Err(Problem::BadVertex), "{vertex}");
    }
    let bytes = [b"v \xff\xfe 0 0\n", TRIANGLE.as_bytes()].concat();
    assert_eq!(parse(bytes), Err(Problem::BadVertex));
}

/// La lectura rápida da lo mismo que la de Rust, salvo el último bit.
#[test]
fn numbers_match_the_standard_parser() {
    for text in [
        "0",
        "-0",
        "7",
        "-12.5",
        "0.1",
        ".5",
        "5.",
        "-.25",
        "+3.5",
        "123456.789012",
        "0.000001",
        "16777217",
        "999999999999999",
        "1234567890.12345",
        "0.30000001192092896",
        "1e3",
        "-2.5E-3",
        "00012.50",
        "3.4028235e37",
    ] {
        let vertex = parse(format!("v {text} 0 0\nf 1 1 1")).unwrap().vertices[0][0];
        let expected: f32 = text.parse().unwrap();
        assert!(
            vertex.to_bits().abs_diff(expected.to_bits()) <= 1,
            "{text}: {vertex} y {expected}"
        );
    }
}

/// Caras de muchos vértices, para llegar a `count` triángulos con poco texto.
fn fans(count: usize) -> String {
    const PER_LINE: usize = 100_000;
    let mut contents = String::from(TRIANGLE);
    let mut left = count;
    while left > 0 {
        let here = left.min(PER_LINE);
        contents.push_str("f 1 2");
        contents.push_str(&" 3".repeat(here));
        contents.push('\n');
        left -= here;
    }
    contents
}

#[test]
fn triangle_limit() {
    let most = TRIANGLES_MAX as usize;
    assert_eq!(triangles(&fans(most)).len(), most);
    assert_eq!(parse(fans(most + 1)), Err(Problem::TooBig));
}

#[test]
fn scene_size_limit() {
    // Vértices que caben, menos el lugar de un triángulo.
    let most = SCENE_BYTES_MAX as usize / ITEM - 2;
    let mut contents = "v 0 0 0\n".repeat(most);
    contents.push_str("f 1 2 3\n");
    let scene = parse(&contents).unwrap();
    assert_eq!((scene.vertices.len(), scene.triangles.len()), (most, 1));
    assert_eq!(parse(contents.clone() + "f 1 2 3"), Err(Problem::TooBig));
    assert_eq!(parse(contents + "v 0 0 0"), Err(Problem::TooBig));
}

#[test]
fn a_binary_file_is_not_text() {
    let contents = vec![b'x'; LINE_MAX + 2 * CHUNK];
    assert_eq!(parse(contents), Err(Problem::NotText));
}

/// Lo reservado según el tamaño del archivo alcanza para el texto más compacto.
#[test]
fn the_most_compact_text_fits() {
    for contents in ["v 0 0 0\nf 1 1 1", "v 0 0 0\nf 1 1 1 1 1 1 1 1 1"] {
        assert!(parse(contents).is_ok(), "{contents}");
    }
}

#[test]
fn messages_follow_the_language() {
    for (input, expected) in [
        (r#"{"language":"es"}"#, "El archivo no tiene caras"),
        (r#"{"language":"es-CL"}"#, "El archivo no tiene caras"),
        (r#"{"language":"en"}"#, "The file has no faces"),
        (r#"{"language":"de"}"#, "The file has no faces"),
        (
            r#"{"file":{"name":"\"language\":\"es\""}}"#,
            "The file has no faces",
        ),
        ("no es json", "The file has no faces"),
    ] {
        let output = view(0, wants_spanish(input.as_bytes()), |_| 0);
        assert_eq!(output[0], MESSAGE);
        let text = std::str::from_utf8(&output[1..]).unwrap();
        assert!(text.starts_with(expected), "{input}: {text}");
    }
}
