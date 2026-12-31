// Naygo — quién usa un archivo, con procesos reales que lo toman a propósito.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
#![cfg(windows)]

use naygo_core::ops::in_use::{FileUser, UserTarget};
use naygo_core::CancellationToken;
use naygo_platform::file_users::users_of;
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Proceso ajeno que se cierra al salir de la prueba, pase lo que pase.
struct Helper(Child);

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn system_exe(relative: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32")
        .join(relative)
}

/// PowerShell con el archivo abierto en exclusiva. Vuelve cuando ya lo tiene.
fn holding(path: &Path) -> Helper {
    let mut child = Command::new(system_exe(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$f = [IO.File]::Open($env:NAYGO_TEST_HELD, 'Open', 'ReadWrite', 'None'); \
             [Console]::Out.WriteLine('listo'); Start-Sleep -Seconds 120",
        ])
        .env("NAYGO_TEST_HELD", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let helper = Helper(child);
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "listo", "el proceso no pudo tomar el archivo");
    helper
}

fn ask(path: &Path, contents: bool) -> Vec<FileUser> {
    let target = UserTarget {
        path: path.to_path_buf(),
        contents,
    };
    users_of(&[target], &CancellationToken::new())
}

/// Los programas que nombra, sin servicios: un antivirus lento puede seguir revisando el archivo.
fn programs(path: &Path, contents: bool) -> Vec<String> {
    ask(path, contents)
        .into_iter()
        .filter(|user| !user.service)
        .map(|user| user.name)
        .collect()
}

/// Según la versión de Windows el nombre es «Windows PowerShell» o «Windows PowerShell 5.1».
fn assert_only_powershell(names: &[String]) {
    assert!(
        matches!(names, [name] if name.starts_with("Windows PowerShell")),
        "{names:?}"
    );
}

#[test]
fn nombra_al_programa_que_tiene_el_archivo_o_algo_de_la_carpeta() {
    let tmp = tempfile::tempdir().unwrap();
    let nested = tmp.path().join("proyecto").join("sub");
    std::fs::create_dir_all(&nested).unwrap();
    let held = nested.join("informe ñandú.docx");
    std::fs::write(&held, b"x").unwrap();
    std::fs::write(nested.join("libre.txt"), b"x").unwrap();
    let helper = holding(&held);

    assert_eq!(
        std::fs::remove_file(&held).unwrap_err().raw_os_error(),
        Some(32)
    );
    assert_only_powershell(&programs(&held, true));
    let folder = tmp.path().join("proyecto");
    assert_only_powershell(&programs(&folder, true));
    // Sin pedir el contenido, una carpeta no se consulta.
    assert_eq!(ask(&folder, false), []);
    assert!(programs(&nested.join("libre.txt"), true).is_empty());

    // Cancelar antes de empezar no consulta nada.
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let target = UserTarget {
        path: held.clone(),
        contents: true,
    };
    assert_eq!(users_of(&[target], &cancelled), []);

    // Al cerrarse el programa ya no se nombra a nadie.
    drop(helper);
    assert!(programs(&held, true).is_empty());
    std::fs::remove_file(&held).unwrap();
}

#[test]
fn nombra_al_programa_cuyo_ejecutable_se_quiere_borrar() {
    let tmp = tempfile::tempdir().unwrap();
    let program = tmp.path().join("naygo-prueba-en-uso.exe");
    std::fs::copy(system_exe("ping.exe"), &program).unwrap();
    let helper = Helper(
        Command::new(&program)
            .args(["-n", "120", "127.0.0.1"])
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap(),
    );
    assert_eq!(
        std::fs::remove_file(&program).unwrap_err().raw_os_error(),
        Some(5)
    );
    // Un antivirus lento puede seguir revisando la copia: es un servicio y va después.
    let users = ask(&program, true);
    let programs = users.iter().filter(|user| !user.service).count();
    assert_eq!(programs, 1, "{users:?}");
    assert!(!users[0].name.is_empty() && !users[0].service, "{users:?}");
    drop(helper);
}

#[test]
fn no_se_nombra_a_si_mismo() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("propio.txt");
    std::fs::write(&path, b"x").unwrap();
    let _open = std::fs::File::open(&path).unwrap();
    assert_eq!(ask(&path, true), []);
}

#[test]
fn lo_que_no_existe_o_esta_en_la_red_no_se_consulta() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(ask(&tmp.path().join("no-existe.txt"), true), []);
    // El servidor no existe: consultarlo esperaría a la red antes de rendirse.
    let started = std::time::Instant::now();
    assert_eq!(
        ask(Path::new(r"\\naygo-no-existe.invalid\x\a.txt"), true),
        []
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(ask(Path::new("relativa.txt"), true), []);
}
