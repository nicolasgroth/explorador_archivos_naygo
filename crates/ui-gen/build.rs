// Naygo — compila los .slint de ui/ a Rust (lo incluye src/lib.rs con `include_modules!`).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use std::{collections::HashMap, path::PathBuf};

fn main() {
    // Slint compila todo lo que se importa, se use o no. `@extensions` son las pantallas de las extensiones,
    // o un reemplazo vacío en las versiones que no las traen.
    let extensions = if cfg!(feature = "extensions") {
        "ui/extensions-page.slint"
    } else {
        "ui/extensions-off.slint"
    };
    let library = HashMap::from([("extensions".to_string(), PathBuf::from(extensions))]);
    // El compilador de la UI declarativa supera el stack principal de 1 MiB de MSVC.
    // Esta reserva sólo existe durante el build; no aumenta el stack/RAM de Naygo.
    std::thread::Builder::new()
        .name("slint-compiler".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let config = slint_build::CompilerConfiguration::new().with_library_paths(library);
            slint_build::compile_with_config("ui/app-window.slint", config)
                .expect("compilar app-window.slint")
        })
        .expect("iniciar compilador Slint")
        .join()
        .expect("compilador Slint");
    // Solo ui/ invalida este build script (slint-build además declara cada .slint que leyó).
    println!("cargo:rerun-if-changed=ui");
}
