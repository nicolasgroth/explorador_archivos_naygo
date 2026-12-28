// Naygo — pruebas del motor de extensiones frente a módulos hostiles.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::io;
use std::rc::Rc;

use super::*;

const FILE_DATA: &[u8] = b"0123456789abcdef";

#[derive(Default)]
struct FakeHost {
    calls: Rc<Cell<u32>>,
    fail_read: bool,
}

impl Host for FakeHost {
    fn file_size(&mut self) -> u64 {
        self.calls.set(self.calls.get() + 1);
        FILE_DATA.len() as u64
    }
    fn file_read(&mut self, offset: u64, out: &mut [u8]) -> io::Result<usize> {
        self.calls.set(self.calls.get() + 1);
        if self.fail_read {
            return Err(io::Error::other("disco desconectado"));
        }
        let rest = FILE_DATA.get(offset as usize..).unwrap_or_default();
        let read = rest.len().min(out.len());
        out[..read].copy_from_slice(&rest[..read]);
        Ok(read)
    }
}

fn wasm(text: &str) -> Vec<u8> {
    wat::parse_str(text).expect("wat de prueba")
}

/// Módulo mínimo válido: `alloc` entrega siempre 1024 y `run` ejecuta `body`.
fn module(imports: &str, pages: u32, body: &str) -> Vec<u8> {
    wasm(&format!(
        r#"(module {imports}
            (memory (export "memory") {pages})
            (func (export "alloc") (param i32) (result i32) i32.const 1024)
            (func (export "run") (param $ptr i32) (param $len i32) (result i64) {body}))"#
    ))
}

/// Cuerpo de `run` que devuelve el rango indicado.
fn returns(ptr: u32, len: u32) -> String {
    format!("i64.const {}", (u64::from(ptr) << 32) | u64::from(len))
}

const ECHO: &str = "local.get $ptr i64.extend_i32_u i64.const 32 i64.shl
    local.get $len i64.extend_i32_u i64.or";

const FILE_IMPORTS: &str = r#"
    (import "naygo" "file_size" (func $size (result i64)))
    (import "naygo" "file_read" (func $read (param i64 i32 i32) (result i32)))"#;

fn limits() -> Limits {
    Limits {
        memory: MODULE_MEMORY,
    }
}

fn run_with(wasm: &[u8], granted: &[Permission], host: FakeHost) -> Result<Vec<u8>, EngineError> {
    run(wasm, granted, Box::new(host), b"hola", limits())
}

fn run_plain(wasm: &[u8]) -> Result<Vec<u8>, EngineError> {
    run_with(wasm, &[], FakeHost::default())
}

fn run_file(body: &str, host: FakeHost) -> Result<Vec<u8>, EngineError> {
    let wasm = module(FILE_IMPORTS, 1, body);
    run_with(&wasm, &[Permission::SelectedFile], host)
}

#[test]
fn echo_returns_the_input() {
    assert_eq!(run_plain(&module("", 1, ECHO)).unwrap(), b"hola");
}

#[test]
fn module_memory_is_128_mib() {
    assert_eq!(MODULE_MEMORY, 128 * 1024 * 1024);
}

#[test]
fn invalid_module_says_why() {
    let out = run_plain(b"no soy wasm");
    let Err(EngineError::Invalid(reason)) = out else {
        panic!("{out:?}");
    };
    assert!(reason.contains("magic"), "{reason}");
    // El nombre que se repite lo elige el autor.
    let name = format!("a\\n{}", "x".repeat(5_000));
    let twice = format!(r#"(module (func (export "{name}")) (func (export "{name}")))"#);
    let out = run_plain(&wasm(&twice));
    let Err(EngineError::Invalid(reason)) = out else {
        panic!("{out:?}");
    };
    assert!(
        reason.chars().count() <= 80 && !reason.contains('\n'),
        "{reason}"
    );
}

#[test]
fn missing_exports_are_invalid() {
    let no_memory = r#"(module
        (func (export "alloc") (param i32) (result i32) i32.const 0)
        (func (export "run") (param i32 i32) (result i64) i64.const 0))"#;
    let no_alloc = r#"(module (memory (export "memory") 1)
        (func (export "run") (param i32 i32) (result i64) i64.const 0))"#;
    let no_run = r#"(module (memory (export "memory") 1)
        (func (export "alloc") (param i32) (result i32) i32.const 0))"#;
    let wrong_type = r#"(module (memory (export "memory") 1)
        (func (export "alloc") (param i32) (result i32) i32.const 0)
        (func (export "run") (param i32) (result i32) i32.const 0))"#;
    for text in ["(module)", no_memory, no_alloc, no_run, wrong_type] {
        let out = run_plain(&wasm(text));
        assert!(
            matches!(out, Err(EngineError::Invalid(_))),
            "{text}: {out:?}"
        );
    }
}

/// `check` acepta lo que `run` puede partir y rechaza lo demás, sin ejecutar nada.
#[test]
fn check_agrees_with_run_without_running() {
    let memory = r#"(memory (export "memory") 1)"#;
    let alloc = r#"(func (export "alloc") (param i32) (result i32) i32.const 0)"#;
    let entry = r#"(func (export "run") (param i32 i32) (result i64) i64.const 0)"#;
    let wasi = r#"(import "wasi_snapshot_preview1" "fd_write"
        (func (param i32 i32 i32 i32) (result i32)))"#;
    let other_size = r#"(import "naygo" "file_size" (func))"#;
    let other_entry = r#"(func (export "run"))"#;
    let as_function = r#"(func (export "memory"))"#;
    for (parts, fault) in [
        ([FILE_IMPORTS, memory, alloc, entry], None),
        (["", memory, alloc, entry], None),
        ([wasi, memory, alloc, entry], Some("fd_write")),
        ([other_size, memory, alloc, entry], Some("file_size")),
        (["", "", alloc, entry], Some("memory")),
        (["", as_function, alloc, entry], Some("memory")),
        (["", memory, "", entry], Some("alloc")),
        (["", memory, alloc, ""], Some("run")),
        (["", memory, alloc, other_entry], Some("run")),
    ] {
        let wasm = wasm(&format!("(module {})", parts.concat()));
        let granted = [Permission::SelectedFile];
        let checked = check(&wasm, &granted);
        let ran = run_with(&wasm, &granted, FakeHost::default());
        assert_eq!(
            checked.is_ok(),
            ran.is_ok(),
            "{parts:?}: {checked:?} {ran:?}"
        );
        match (checked, fault) {
            (Ok(()), None) => {}
            (Err(error), Some(name)) => assert!(error.to_string().contains(name), "{error}"),
            (checked, _) => panic!("{parts:?}: {checked:?}"),
        }
    }
    // Lo que no se concede tampoco pasa, y `start` no llega a correr.
    let with_file = module(FILE_IMPORTS, 1, ECHO);
    assert!(matches!(
        check(&with_file, &[]),
        Err(EngineError::MissingImport(_))
    ));
    let start = module("(func $boom unreachable) (start $boom)", 1, ECHO);
    assert!(check(&start, &[]).is_ok());
}

#[test]
fn initial_memory_over_the_limit_is_rejected() {
    let pages = (MODULE_MEMORY >> 16) as u32 + 1;
    let out = run_plain(&module("", pages, ECHO));
    assert!(matches!(out, Err(EngineError::Invalid(_))), "{out:?}");
}

#[test]
fn growth_stops_at_the_limit() {
    // Devuelve un byte solo si crecer justo hasta el tope funciona y una página más falla.
    let spare = (MODULE_MEMORY >> 16) - 1;
    let body = format!(
        "i32.const {spare} memory.grow i32.const -1 i32.eq if unreachable end
         i32.const 1 memory.grow i32.const -1 i32.ne if unreachable end
         {}",
        returns(1024, 1)
    );
    assert_eq!(run_plain(&module("", 1, &body)).unwrap(), b"h");
}

#[test]
fn huge_table_is_rejected() {
    let text = r#"(module (table 10001 funcref) (memory (export "memory") 1)
        (func (export "alloc") (param i32) (result i32) i32.const 0)
        (func (export "run") (param i32 i32) (result i64) i64.const 0))"#;
    let out = run_plain(&wasm(text));
    assert!(matches!(out, Err(EngineError::Invalid(_))), "{out:?}");
}

#[test]
fn trap_in_run_or_in_start() {
    let out = run_plain(&module("", 1, "unreachable"));
    assert!(matches!(out, Err(EngineError::Trap(_))), "{out:?}");
    let start = r#"(module (memory (export "memory") 1)
        (func $boom unreachable) (start $boom))"#;
    let out = run_plain(&wasm(start));
    assert!(matches!(out, Err(EngineError::Trap(_))), "{out:?}");
}

#[test]
fn output_range_outside_memory() {
    for (ptr, len) in [(65_535, 2), (65_537, 0), (u32::MAX, u32::MAX)] {
        let out = run_plain(&module("", 1, &returns(ptr, len)));
        assert!(matches!(out, Err(EngineError::BadOutput)), "{out:?}");
    }
}

#[test]
fn input_that_does_not_fit_is_bad_output() {
    let text = r#"(module (memory (export "memory") 1)
        (func (export "alloc") (param i32) (result i32) i32.const 65535)
        (func (export "run") (param i32 i32) (result i64) i64.const 0))"#;
    let out = run_plain(&wasm(text));
    assert!(matches!(out, Err(EngineError::BadOutput)), "{out:?}");
}

#[test]
fn oversized_output_is_rejected_even_inside_memory() {
    let pages = (OUTPUT_MAX >> 16) as u32 + 2;
    let largest = run_plain(&module("", pages, &returns(0, OUTPUT_MAX as u32)));
    assert_eq!(largest.unwrap().len(), OUTPUT_MAX);
    let over = run_plain(&module("", pages, &returns(0, OUTPUT_MAX as u32 + 1)));
    assert!(matches!(over, Err(EngineError::BadOutput)));
}

#[test]
fn file_is_read_from_a_position() {
    // Lee 6 bytes desde la posición 4 en la dirección 0.
    let body = format!(
        "i64.const 4 i32.const 0 i32.const 6 call $read drop {}",
        returns(0, 6)
    );
    assert_eq!(run_file(&body, FakeHost::default()).unwrap(), b"456789");
    let size = "i32.const 0 call $size i64.store i64.const 8";
    assert_eq!(
        run_file(size, FakeHost::default()).unwrap(),
        16u64.to_le_bytes()
    );
}

#[test]
fn short_read_reports_the_count() {
    let body = format!(
        "i32.const 0 i64.const 12 i32.const 8 i32.const 100 call $read i32.store {}",
        returns(0, 4)
    );
    let out = run_file(&body, FakeHost::default());
    assert_eq!(out.unwrap(), 4u32.to_le_bytes());
}

#[test]
fn read_outside_memory_never_reaches_the_host() {
    for (ptr, len) in [("65535", "2"), ("-1", "-1"), ("0", "65537")] {
        let body =
            format!("i64.const 0 i32.const {ptr} i32.const {len} call $read drop i64.const 0");
        let host = FakeHost::default();
        let calls = host.calls.clone();
        let out = run_file(&body, host);
        assert!(matches!(out, Err(EngineError::Trap(_))), "{out:?}");
        assert_eq!(calls.get(), 0);
    }
}

#[test]
fn host_read_error_is_not_a_trap() {
    let host = FakeHost {
        fail_read: true,
        ..FakeHost::default()
    };
    // Lo que venga después no corre: el módulo no puede seguir ni cambiar el resultado.
    let out = run_file(
        "i64.const 0 i32.const 0 i32.const 4 call $read drop unreachable",
        host,
    );
    let Err(EngineError::Unreadable(reason)) = out else {
        panic!("{out:?}");
    };
    assert_eq!(reason, "disco desconectado");

    let imports = format!(
        "{FILE_IMPORTS} (func $start i64.const 0 i32.const 0 i32.const 4 call $read drop)
         (start $start)"
    );
    let host = FakeHost {
        fail_read: true,
        ..FakeHost::default()
    };
    let out = run_with(
        &module(&imports, 1, ECHO),
        &[Permission::SelectedFile],
        host,
    );
    assert!(matches!(out, Err(EngineError::Unreadable(_))), "{out:?}");
}

#[test]
fn file_import_needs_the_permission() {
    let wasm = module(
        r#"(import "naygo" "file_read" (func (param i64 i32 i32) (result i32)))"#,
        1,
        ECHO,
    );
    for granted in [&[][..], &[Permission::NetworkConnections]] {
        let out = run_with(&wasm, granted, FakeHost::default());
        assert!(
            matches!(&out, Err(EngineError::MissingImport(n)) if n == "file_read"),
            "{out:?}"
        );
    }
}

#[test]
fn unknown_imports_are_missing() {
    let granted = [Permission::SelectedFile, Permission::NetworkConnections];
    for (from, name, reported) in [
        ("naygo", "connections", "connections"),
        ("env", "file_read", "env.file_read"),
        ("wasi", "exit", "wasi.exit"),
    ] {
        let wasm = module(&format!(r#"(import "{from}" "{name}" (func))"#), 1, ECHO);
        let out = run_with(&wasm, &granted, FakeHost::default());
        assert!(
            matches!(&out, Err(EngineError::MissingImport(n)) if n == reported),
            "{out:?}"
        );
    }
}

#[test]
fn import_with_another_signature_is_invalid() {
    let wasm = module(r#"(import "naygo" "file_size" (func))"#, 1, ECHO);
    let out = run_with(&wasm, &[Permission::SelectedFile], FakeHost::default());
    assert!(matches!(out, Err(EngineError::Invalid(_))), "{out:?}");
}

#[test]
fn missing_import_name_is_short_and_clean() {
    let name = format!("a\\n{}", "b".repeat(5_000));
    let wasm = module(&format!(r#"(import "naygo" "{name}" (func))"#), 1, ECHO);
    let Err(EngineError::MissingImport(found)) = run_plain(&wasm) else {
        panic!("se esperaba una importación que falta");
    };
    assert_eq!(found, format!("a{}", "b".repeat(79)));
}

#[test]
fn global_with_a_function_name_is_rejected() {
    let wasm = module(r#"(import "naygo" "file_size" (global i64))"#, 1, ECHO);
    let out = run_with(&wasm, &[Permission::SelectedFile], FakeHost::default());
    assert!(matches!(out, Err(EngineError::Invalid(_))), "{out:?}");
}

#[test]
fn host_error_during_start_is_a_trap() {
    let wasm = wasm(&format!(
        r#"(module {FILE_IMPORTS}
            (memory (export "memory") 1)
            (func $early i64.const 0 i32.const 65535 i32.const 2 call $read drop)
            (start $early))"#
    ));
    let out = run_with(&wasm, &[Permission::SelectedFile], FakeHost::default());
    assert!(matches!(out, Err(EngineError::Trap(_))), "{out:?}");
}

#[test]
fn endless_recursion_is_a_trap() {
    let out = run_plain(&module(
        "(func $again call $again)",
        1,
        "call $again i64.const 0",
    ));
    assert!(matches!(out, Err(EngineError::Trap(_))), "{out:?}");
}

/// Módulo que además declara un tipo de función con esas cantidades.
fn with_signature(params: usize, results: usize) -> Vec<u8> {
    let ty = format!(
        "(type (func (param{}) (result{})))",
        " i32".repeat(params),
        " i32".repeat(results)
    );
    module(&ty, 1, ECHO)
}

#[test]
fn oversized_signatures_are_rejected_before_compiling() {
    assert!(run_plain(&with_signature(32, 32)).is_ok());
    for (params, results) in [(33, 0), (0, 33)] {
        let out = run_plain(&with_signature(params, results));
        assert!(matches!(out, Err(EngineError::Invalid(_))), "{out:?}");
    }
}

#[test]
fn swarm_of_tiny_functions_is_rejected_before_compiling() {
    let out = run_plain(&module(&"(func)".repeat(500), 1, ECHO));
    assert!(matches!(out, Err(EngineError::Invalid(_))), "{out:?}");
}
