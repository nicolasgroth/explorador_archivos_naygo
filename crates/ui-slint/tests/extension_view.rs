// Naygo — extensiones de punta a punta: el `naygo.exe` real, aislado, con el paquete compilado.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Antes hay que correr `bash scripts/build-extensions.sh`.
#![cfg(windows)]

use extension_view::{view_with, Outcome};
use naygo_core::{
    extensions::{engine::MODULE_MEMORY, manifest::Permission, package, view::*},
    preview_wire::Response,
    CancellationToken,
};
use naygo_platform::{
    extension_process::{self, Launch},
    preview_process::{Output, MEMORY_LIMIT},
};
use std::{
    fmt::Write as _,
    fs::File,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

// La crate de la aplicación no tiene biblioteca: se incluye el mismo archivo.
#[allow(dead_code)]
#[path = "../src/extension_view.rs"]
mod extension_view;

/// En vez del log real, guarda las líneas de cada prueba.
mod logging {
    use std::cell::RefCell;

    thread_local! {
        static LINES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    pub fn log_line(line: &str) {
        LINES.with_borrow_mut(|lines| lines.push(line.to_owned()));
    }

    pub fn take() -> Vec<String> {
        LINES.take()
    }
}

const CUBE: &str = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\n\
                    f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";

fn executable() -> PathBuf {
    // Para probar el ejecutable `release`.
    std::env::var_os("NAYGO_PREVIEW_EXE").map_or(env!("CARGO_BIN_EXE_naygo").into(), Into::into)
}

fn visor() -> package::Package {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions/dist/visor-obj.naygoext");
    let bytes = std::fs::read(path).expect("falta correr `bash scripts/build-extensions.sh`");
    package::read(&bytes).unwrap()
}

/// El mismo paquete con otro módulo.
fn hostile(module: impl Into<Vec<u8>>) -> package::Package {
    package::Package {
        module: module.into(),
        ..visor()
    }
}

/// Módulo que ignora lo que recibe: `run` ejecuta `body`.
fn module(pages: u32, body: &str) -> Vec<u8> {
    let text = format!(
        r#"(module (memory (export "memory") {pages})
            (func (export "alloc") (param i32) (result i32) i32.const 1025)
            (func (export "run") (param $ptr i32) (param $len i32) (result i64) {body}))"#
    );
    wat::parse_str(text).unwrap()
}

/// Módulo cuya salida son esos bytes.
fn answers(bytes: &[u8]) -> Vec<u8> {
    let data: String = bytes.iter().map(|byte| format!("\\{byte:02x}")).collect();
    let text = format!(
        r#"(module (memory (export "memory") 1) (data (i32.const 4096) "{data}")
            (func (export "alloc") (param i32) (result i32) i32.const 0)
            (func (export "run") (param i32 i32) (result i64) i64.const {}))"#,
        (4096u64 << 32) | bytes.len() as u64
    );
    wat::parse_str(text).unwrap()
}

/// Una carpeta propia, con un nombre que delata si la ruta se filtra.
struct Scratch(tempfile::TempDir);

impl Scratch {
    fn new() -> Self {
        Self(
            tempfile::Builder::new()
                .prefix("carpeta-secreta-")
                .tempdir()
                .unwrap(),
        )
    }

    fn file(&self, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.path().join("ñandú.obj");
        std::fs::write(&path, contents).unwrap();
        path
    }
}

fn show(package: &package::Package, path: &Path) -> Outcome {
    show_in(&executable(), package, path, "es")
}

fn show_in(executable: &Path, package: &package::Package, path: &Path, language: &str) -> Outcome {
    show_timed(executable, package, path, language).0
}

/// De a uno: abrir más archivos a la vez que los que Naygo permite daría `Unreadable`. La duración no
/// cuenta la espera del turno.
fn show_timed(
    executable: &Path,
    package: &package::Package,
    path: &Path,
    language: &str,
) -> (Outcome, Duration) {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let viewer = &package.manifest.viewers[0];
    let token = CancellationToken::new();
    let started = Instant::now();
    let outcome = view_with(executable, package, viewer, path, language, &token);
    (outcome, started.elapsed())
}

fn failure(package: &package::Package) -> String {
    let scratch = Scratch::new();
    match show(package, &scratch.file(CUBE)) {
        Outcome::Failed(reason) => reason,
        other => panic!("{other:?}"),
    }
}

fn measure(module: Vec<u8>, path: &Path) -> (Response, usize, Duration) {
    let (result, elapsed) = try_measure(module, path);
    let output = result.unwrap();
    (output.response, output.peak_committed_bytes, elapsed)
}

/// Lo mismo que `view`, pero entrega también la memoria máxima del proceso aislado.
fn try_measure(
    module: Vec<u8>,
    path: &Path,
) -> (Result<Output, extension_process::Error>, Duration) {
    let file = File::open(path).unwrap();
    let request = ViewRequest {
        api: 1,
        viewer: "obj".into(),
        language: "es".into(),
        file: FileFacts {
            name: "a.obj".into(),
            size: file.metadata().unwrap().len(),
            modified: None,
        },
        permissions: vec![Permission::SelectedFile],
    };
    let started = Instant::now();
    let launch = Launch {
        executable: &executable(),
        request: serde_json::to_vec(&request).unwrap(),
        module,
        file,
    };
    let result = extension_process::run(launch, &CancellationToken::new());
    (result, started.elapsed())
}

#[test]
fn obj_file_becomes_a_scene() {
    let scratch = Scratch::new();
    let outcome = show(&visor(), &scratch.file(CUBE));
    let Outcome::Response(Response::Scene(scene)) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(scene.info.triangle_count, 12);
    assert_eq!(scene.info.dimensions, [1.0, 1.0, 1.0]);
    // Cabecera, ocho vértices y doce triángulos.
    assert_eq!(scene.wire_len().unwrap(), 12 + 12 * (8 + 12));
    assert_eq!(logging::take(), [""; 0]);
}

#[test]
fn author_message_reaches_the_parent() {
    let scratch = Scratch::new();
    for (contents, language, expected) in [
        ("v 0 0 0\n", "es", "El archivo no tiene caras que mostrar."),
        ("v 0 0 0\n", "fr", "The file has no faces to show."),
        ("", "es-CL", "El archivo no tiene caras que mostrar."),
        (
            "v 0 0 0\nf 1 1 9\n",
            "es",
            "Una cara usa un vértice que no existe.",
        ),
    ] {
        let path = scratch.file(contents);
        let outcome = show_in(&executable(), &visor(), &path, language);
        assert!(
            matches!(&outcome, Outcome::Response(Response::Message(text)) if text == expected),
            "{contents:?} {language}: {outcome:?}"
        );
    }
}

#[test]
fn file_over_the_limit_never_starts_a_process() {
    let scratch = Scratch::new();
    let path = scratch.file("");
    // Si intentara lanzarlo, este ejecutable daría `NotContained`.
    let missing = scratch.0.path().join("no-existe.exe");
    let limit = 20 * 1024 * 1024;
    let file = File::options().write(true).open(&path).unwrap();
    file.set_len(limit + 1).unwrap();
    let outcome = show_in(&missing, &visor(), &path, "es");
    assert!(
        matches!(outcome, Outcome::TooBig { max_mb: 20 }),
        "{outcome:?}"
    );
    file.set_len(limit).unwrap();
    let outcome = show_in(&missing, &visor(), &path, "es");
    assert!(matches!(outcome, Outcome::NotContained), "{outcome:?}");
    let [line] = &logging::take()[..] else {
        panic!("una sola línea");
    };
    assert!(line.contains("no se pudo lanzar"), "{line}");
}

#[test]
fn infinite_loop_ends_as_timeout() {
    let scratch = Scratch::new();
    let package = hostile(module(1, "loop br 0 end i64.const 0"));
    let path = scratch.file(CUBE);
    let (outcome, elapsed) = show_timed(&executable(), &package, &path, "es");
    assert!(
        matches!(outcome, Outcome::Timeout { in_cloud: false }),
        "{outcome:?}"
    );
    assert!(elapsed < Duration::from_secs(7), "{elapsed:?}");
    assert_eq!(
        logging::take(),
        ["[extensión] cl.isgroth.visor-obj 1.0.0: se le acabó el tiempo"]
    );
}

#[test]
fn garbage_output_is_a_failure() {
    let truncated_image = [
        &[2][..],
        &100u32.to_le_bytes(),
        &100u32.to_le_bytes(),
        &[7; 40],
    ]
    .concat();
    let truncated_scene = [&[3][..], &3u32.to_le_bytes(), &1u32.to_le_bytes(), &[0; 4]].concat();
    let protocol = "invalid preview protocol";
    for (output, cause) in [
        (&b""[..], protocol),
        (&[9, 1], protocol),
        (&[1, 0xff], protocol),
        (&truncated_image, protocol),
        (&truncated_scene, "invalid preview geometry"),
    ] {
        let reason = failure(&hostile(answers(output)));
        assert_eq!(
            reason,
            format!("el módulo respondió algo inválido: {cause}"),
            "{output:?}"
        );
    }
    let out_of_range = "la salida del módulo no es un rango válido";
    for (pages, len, expected) in [
        // Más de lo que se acepta de texto.
        (
            32,
            2 << 20,
            "el módulo respondió algo inválido: invalid preview protocol",
        ),
        // Más de lo que se copia.
        (1024, 49 << 20, out_of_range),
        // Fuera de la memoria del módulo.
        (1, 1 << 20, out_of_range),
        (1, u32::MAX, out_of_range),
    ] {
        let body = format!("(i32.store8 (i32.const 0) (i32.const 1)) i64.const {len}");
        assert_eq!(failure(&hostile(module(pages, &body))), expected, "{len}");
    }
}

#[test]
fn missing_file_is_unreadable() {
    let scratch = Scratch::new();
    let path = scratch.file(CUBE);
    std::fs::remove_file(&path).unwrap();
    for path in [path.as_path(), scratch.0.path()] {
        let outcome = show(&visor(), path);
        assert!(matches!(outcome, Outcome::Unreadable), "{outcome:?}");
        let lines = logging::take();
        assert!(
            lines.len() == 1 && lines[0].contains("no se pudo abrir el archivo"),
            "{lines:?}"
        );
        assert!(
            !lines[0].contains("ñandú") && !lines[0].contains("secreta"),
            "{lines:?}"
        );
    }
}

/// Otro programa bloquea el archivo después de que Naygo lo abre, como haría una red que se cae.
#[test]
fn read_error_is_unreadable_and_not_a_failure() {
    let scratch = Scratch::new();
    let path = scratch.file(CUBE);
    let other = File::open(&path).unwrap();
    // En Windows es `LockFileEx`: abrir y consultar el archivo sigue funcionando, leerlo no.
    other.lock().unwrap();
    let outcome = show(&visor(), &path);
    assert!(matches!(outcome, Outcome::Unreadable), "{outcome:?}");
    let line = logging::take().concat();
    assert!(line.contains("no se pudo leer el archivo"), "{line}");
    assert!(
        !line.contains("ñandú") && !line.contains("secreta"),
        "{line}"
    );

    // Las fallas propias del módulo lo siguen siendo, con el mismo archivo bloqueado.
    let reads = |offset: i64, ptr: u32, len: u32| {
        let text = format!(
            r#"(module (import "naygo" "file_read" (func $read (param i64 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "alloc") (param i32) (result i32) i32.const 0)
                (func (export "run") (param i32 i32) (result i64)
                    (drop (call $read (i64.const {offset}) (i32.const {ptr}) (i32.const {len})))
                    unreachable))"#
        );
        hostile(wat::parse_str(text).unwrap())
    };
    for (offset, ptr, len) in [(-1, 0, 16), (CUBE.len() as i64, 0, 16), (0, 65_530, 16)] {
        let outcome = show(&reads(offset, ptr, len), &path);
        assert!(
            matches!(&outcome, Outcome::Failed(reason) if reason.starts_with("el módulo se detuvo")),
            "{offset} {ptr} {len}: {outcome:?}"
        );
    }

    other.unlock().unwrap();
    let outcome = show(&visor(), &path);
    assert!(matches!(outcome, Outcome::Response(_)), "{outcome:?}");
}

#[test]
fn cancelled_view_does_not_run() {
    let scratch = Scratch::new();
    let token = CancellationToken::new();
    token.cancel();
    let package = visor();
    let viewer = &package.manifest.viewers[0];
    let path = scratch.file(CUBE);
    let outcome = view_with(&executable(), &package, viewer, &path, "es", &token);
    assert!(matches!(outcome, Outcome::Cancelled), "{outcome:?}");
}

#[test]
fn manual_launch_is_refused() {
    // La entrada queda abierta: si intentara leer el pedido o abrir la aplicación, no saldría.
    let mut child = Command::new(executable())
        .arg(extension_process::ARGUMENT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > Duration::from_secs(10) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no terminó");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
}

#[test]
fn request_has_no_path() {
    let scratch = Scratch::new();
    let path = scratch.file(CUBE);
    // Devuelve como texto el pedido tal como le llegó: `alloc` deja libre el byte del tipo.
    let echo = module(
        1,
        "(i32.store8 (i32.const 1024) (i32.const 1))
         (i64.or (i64.const 4398046511104)
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 1))))",
    );
    let outcome = show(&hostile(echo), &path);
    let Outcome::Response(Response::Text { text, .. }) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(!text.contains("carpeta-secreta"), "{text}");
    // El módulo no ve todo lo que recibe el proceso aislado.
    let package = visor();
    let metadata = path.metadata().unwrap();
    let viewer = &package.manifest.viewers[0];
    let full = extension_view::view_request(&package, viewer, &path, &metadata, "es");
    let full = serde_json::to_string(&full).unwrap();
    assert!(
        full.contains("ñandú.obj") && full.contains("selected-file"),
        "{full}"
    );
    assert!(!full.contains("carpeta-secreta"), "{full}");
    let request: serde_json::Value = serde_json::from_str(&text).unwrap();
    let modified = path.metadata().unwrap().modified().unwrap();
    let modified = modified.duration_since(std::time::UNIX_EPOCH).unwrap();
    assert_eq!(
        request,
        serde_json::json!({
            "api": 1,
            "viewer": "obj",
            "language": "es",
            "file": { "name": "ñandú.obj", "size": CUBE.len(), "modified": modified.as_secs() }
        })
    );
}

#[test]
fn invalid_module_reaches_the_log_with_its_reason() {
    let reason = failure(&hostile(*b"no soy wasm"));
    assert!(reason.starts_with("módulo inválido: "), "{reason}");
    assert!(reason.contains("magic"), "{reason}");
    let line = format!("[extensión] cl.isgroth.visor-obj 1.0.0: {reason}");
    assert_eq!(logging::take(), [line]);

    let trap = failure(&hostile(module(1, "unreachable")));
    assert!(trap.starts_with("el módulo se detuvo: "), "{trap}");
}

#[test]
fn reason_with_hostile_text_is_clean_and_short() {
    let name = format!("a\\n\\r\\e2\\80\\ae{}", "x".repeat(50_000));
    let text = format!(r#"(module (import "naygo" "{name}" (func)))"#);
    let reason = failure(&hostile(wat::parse_str(text).unwrap()));
    assert!(
        reason.ends_with(&format!("a{}", "x".repeat(79))),
        "{reason}"
    );
    assert_eq!(logging::take().len(), 1);
}

#[test]
fn module_cannot_forge_a_reason() {
    let imitation = b"NGXF\x04\0\0\0hola";
    let scratch = Scratch::new();
    let path = scratch.file(CUBE);
    // Como salida completa no es de ningún tipo; como mensaje, sigue siendo un mensaje.
    let reason = failure(&hostile(answers(imitation)));
    assert!(
        reason.starts_with("el módulo respondió algo inválido"),
        "{reason}"
    );
    logging::take();
    let message = [&[4], &imitation[..]].concat();
    let outcome = show(&hostile(answers(&message)), &path);
    assert!(
        matches!(&outcome, Outcome::Response(Response::Message(text)) if text == "NGXFhola"),
        "{outcome:?}"
    );
    assert_eq!(logging::take(), [""; 0]);
}

/// Módulo con `count` bloques anidados: tres bytes cada uno, y muchos más al compilarlo. Responde un
/// texto vacío. Se arma a mano porque escrito como texto tarda demasiado.
fn nested_blocks(count: usize) -> Vec<u8> {
    fn sized(content: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut left = content.len();
        while left > 0x7f {
            bytes.push(left as u8 | 0x80);
            left >>= 7;
        }
        bytes.push(left as u8);
        bytes.extend(content);
        bytes
    }
    let mut run = vec![0];
    run.extend([0x02, 0x40].repeat(count));
    run.extend([0x0b].repeat(count));
    // Escribe el tipo de la respuesta en la dirección 0 y devuelve ese byte.
    run.extend([0x41, 0, 0x41, 1, 0x3a, 0, 0, 0x42, 1, 0x0b]);
    let alloc = [0, 0x41, 0x80, 0x08, 0x0b];
    let sections = [
        // Tipos: (i32) -> i32 y (i32, i32) -> i64.
        (
            1,
            b"\x02\x60\x01\x7f\x01\x7f\x60\x02\x7f\x7f\x01\x7e".to_vec(),
        ),
        (3, b"\x02\x00\x01".to_vec()),
        (5, b"\x01\x00\x01".to_vec()),
        (
            7,
            b"\x03\x06memory\x02\x00\x05alloc\x00\x00\x03run\x00\x01".to_vec(),
        ),
        (10, [&[2], &sized(&alloc)[..], &sized(&run)].concat()),
    ];
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();
    for (id, content) in sections {
        wasm.push(id);
        wasm.extend(sized(&content));
    }
    wasm
}

#[test]
fn compile_bomb_is_a_failure() {
    let scratch = Scratch::new();
    let path = scratch.file("");
    // Con menos bloques el mismo módulo es válido: lo que falla después es la cantidad.
    for count in [1_000, 200_000, 400_000] {
        let (response, peak, _) = measure(nested_blocks(count), &path);
        assert!(matches!(&response, Response::Text { text, .. } if text.is_empty()));
        println!("{count} bloques: máximo del proceso {} KiB", peak >> 10);
    }

    let bomb = hostile(nested_blocks(2_500_000));
    let (outcome, elapsed) = show_timed(&executable(), &bomb, &path, "es");
    println!("2.500.000 bloques: {} ms", elapsed.as_millis());
    match outcome {
        // El aborto por falta de memoria, no un rechazo del motor.
        Outcome::Failed(reason) => assert_eq!(
            reason,
            "sin respuesta; el proceso terminó con código 0xc0000409"
        ),
        // En un equipo lento el plazo llega antes que el límite de memoria.
        Outcome::Timeout { .. } => {}
        other => panic!("{other:?}"),
    }
}

/// Hasta dónde crece la memoria del módulo dentro del límite real del proceso.
#[test]
fn memory_near_the_limit() {
    let scratch = Scratch::new();
    let path = scratch.file("");
    // La respuesta es una imagen de un píxel cuyo color son las páginas que alcanzó a tener.
    let grow = |step: u32| {
        let body = format!(
            "(block (loop (br_if 1 (i32.eq (memory.grow (i32.const {step})) (i32.const -1))) (br 0)))
             (i32.store8 (i32.const 0) (i32.const 2))
             (i32.store (i32.const 1) (i32.const 1))
             (i32.store (i32.const 5) (i32.const 1))
             (i32.store (i32.const 9) (memory.size))
             (i64.const 13)"
        );
        let (response, peak, elapsed) = measure(module(1, &body), &path);
        let Response::Image { rgba, .. } = response else {
            panic!("{response:?}");
        };
        let pages = u32::from_le_bytes(rgba.try_into().unwrap());
        println!(
            "de a {step} páginas: {} KiB, máximo del proceso {} KiB, {} ms",
            pages * 64,
            peak >> 10,
            elapsed.as_millis()
        );
        assert!(peak <= MEMORY_LIMIT);
        pages as usize * 65536
    };
    let reached = [1, 16, 256, 1024, 2047].map(grow);
    assert_eq!(reached[4], MODULE_MEMORY, "de una sola vez");
    // De a poco, el motor pide al crecer la memoria vieja más el doble, y no caben en el proceso.
    assert!(reached.iter().all(|&bytes| bytes >= MODULE_MEMORY / 2));
}

/// Medición, no prueba: depende del equipo. Se corre a mano con `--ignored --nocapture`.
#[test]
#[ignore = "medición"]
fn heaviest_obj_files() {
    const LIMIT: usize = 20 * 1024 * 1024;
    let scratch = Scratch::new();

    // La escena más grande: dos millones de triángulos en pocos bytes y el resto, vértices.
    let mut largest = "f 1 1 1".to_owned() + &" 1".repeat(99_999) + "\n";
    largest = "v 0 0 0\n".to_owned() + &largest.repeat(20);
    let vertices = (LIMIT - largest.len()) / 8;
    largest.push_str(&"v 1 2 3\n".repeat(vertices));

    // Como los que exporta un programa: muchos decimales y caras con textura y normal.
    let typical = |limit: usize, side: usize| {
        let mut text = String::new();
        for y in 0..side {
            for x in 0..side {
                let z = ((x * y) as f32 * 0.001).sin();
                let (x, y) = (x as f32 * 0.123_457, y as f32 * 0.234_567);
                writeln!(text, "v {x:.6} {y:.6} {z:.6}").unwrap();
            }
        }
        let mut at = 0;
        while text.len() < limit - 100 {
            let (row, column) = (at / (side - 1) % (side - 1), at % (side - 1));
            let corner = row * side + column + 1;
            let [a, b, c, d] = [corner, corner + 1, corner + side + 1, corner + side];
            writeln!(text, "f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c} {d}/{d}/{d}").unwrap();
            at += 1;
        }
        text
    };

    // Solo vértices, y largos: lo más lento de leer por byte.
    let mut digits = "v -1.2345678e-1 9.8765432e-2 -5.5555555e-3\n".repeat(LIMIT / 43 - 1);
    digits.push_str("f 1 2 3\n");

    for (name, contents) in [
        ("escena más grande", largest),
        ("típico de 1 MB", typical(1 << 20, 75)),
        ("típico de 5 MB", typical(5 << 20, 165)),
        ("típico de 20 MB", typical(LIMIT, 330)),
        ("vértices", digits),
    ] {
        assert!(contents.len() <= LIMIT);
        let path = scratch.file(&contents);
        for _ in 0..4 {
            let (result, elapsed) = try_measure(visor().module, &path);
            let output = match result {
                Ok(output) => output,
                Err(error) => {
                    println!("{name}: {error:?}, {} ms", elapsed.as_millis());
                    continue;
                }
            };
            let Response::Scene(scene) = output.response else {
                panic!("{name}: {:?}", output.response);
            };
            println!(
                "{name}: {} bytes, {} triángulos, escena de {} KiB; {} ms, máximo {} KiB",
                contents.len(),
                scene.info.triangle_count,
                scene.wire_len().unwrap() >> 10,
                elapsed.as_millis(),
                output.peak_committed_bytes >> 10
            );
        }
    }
}
