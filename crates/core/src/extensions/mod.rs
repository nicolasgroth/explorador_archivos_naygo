// Naygo — extensiones: paquete firmado, manifiesto, motor y textos de terceros.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Todo lo que entra por aquí es ajeno: se valida entero antes de entregarlo al resto de Naygo.

pub mod engine;
mod json;
pub mod manifest;
pub mod package;
pub mod signature;
pub mod store;
pub mod text;
pub mod view;
