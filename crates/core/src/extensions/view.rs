// Naygo — contrato de datos del visor: qué recibe el módulo y qué se le acepta de vuelta.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Contrato `api: 1`, provisorio. La respuesta del módulo parte con un byte de tipo:
//! `1` texto UTF-8, `2` imagen (ancho y alto u32 LE y RGBA), `3` escena en el formato de
//! `mesh_scene_wire` y `4` mensaje del autor en UTF-8.

use std::io::{self, Read};

use serde::{Deserialize, Serialize};

use super::manifest::Permission;
use super::text::{clean_block, excerpt};
use crate::preview_wire::{self, Response};

/// Pedido al proceso aislado. No lleva la ruta del archivo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewRequest {
    pub api: u32,
    pub viewer: String,
    pub language: String,
    pub file: FileFacts,
    pub permissions: Vec<Permission>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileFacts {
    pub name: String,
    pub size: u64,
    /// Segundos Unix.
    pub modified: Option<i64>,
}

impl ViewRequest {
    /// JSON que recibe el módulo: el pedido sin los permisos, que solo le sirven al anfitrión.
    pub fn module_input(&self) -> serde_json::Result<Vec<u8>> {
        #[derive(Serialize)]
        struct ModuleInput<'a> {
            api: u32,
            viewer: &'a str,
            language: &'a str,
            file: &'a FileFacts,
        }
        serde_json::to_vec(&ModuleInput {
            api: self.api,
            viewer: &self.viewer,
            language: &self.language,
            file: &self.file,
        })
    }
}

/// Valida la respuesta del módulo. Todo tamaño se revisa antes de reservar.
pub fn decode(output: &[u8]) -> io::Result<Response> {
    let (&kind, mut body) = output.split_first().ok_or_else(preview_wire::invalid)?;
    let (mut width, mut height) = (0, 0);
    let wire_kind: u8 = match kind {
        1 => 2,
        2 => {
            width = preview_wire::read_u32(&mut body)?;
            height = preview_wire::read_u32(&mut body)?;
            1
        }
        3 => 5,
        4 => 4,
        _ => return Err(preview_wire::invalid()),
    };
    // Con su encabezado, el cuerpo pasa por el mismo lector y los mismos topes que el resto
    // de la Vista previa.
    let length = u32::try_from(body.len()).map_err(|_| preview_wire::invalid())?;
    let mut header = *b"NGP1\0\0\0\0\0\0\0\0\0\0\0\0\0";
    header[4] = wire_kind;
    header[5..9].copy_from_slice(&width.to_le_bytes());
    header[9..13].copy_from_slice(&height.to_le_bytes());
    header[13..].copy_from_slice(&length.to_le_bytes());
    let mut wire = header.as_slice().chain(body);
    let mut response = preview_wire::read_response(&mut wire)?;
    // El lector de escenas se detiene donde terminan sus datos: no puede sobrar nada.
    if wire.read(&mut [0])? != 0 {
        return Err(preview_wire::invalid());
    }
    clean(&mut response);
    Ok(response)
}

/// Limpia los textos del autor. Lo repite quien recibe del proceso aislado: esa barrera no debe
/// depender de que el proceso esté sano.
pub fn clean(response: &mut Response) {
    match response {
        Response::Text { text, .. } | Response::Message(text) => *text = clean_block(text),
        Response::Scene(scene) => {
            let unit = excerpt(&scene.info.unit);
            scene.set_unit(unit);
        }
        Response::Image { .. } | Response::StyledText { .. } => {}
    }
}

#[cfg(test)]
mod tests;
