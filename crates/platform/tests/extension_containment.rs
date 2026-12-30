// Naygo — el proceso aislado de extensiones, probado desde adentro y desde afuera.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Este ejecutable es también el hijo: `main` decide según los argumentos. El hijo recibe en el
//! pedido el nombre de lo que debe intentar y responde con texto.

#[cfg(windows)]
#[path = "extension_containment/cases.rs"]
mod cases;
#[cfg(windows)]
#[path = "extension_containment/child.rs"]
mod child;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match child::dispatch(&arguments) {
        Some(code) => code,
        None => cases::run_all(&arguments),
    }
}

#[cfg(not(windows))]
fn main() {}
