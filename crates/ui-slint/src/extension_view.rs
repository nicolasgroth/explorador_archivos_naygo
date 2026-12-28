// Naygo — visor de una extensión: el lado aislado, que la ejecuta, y el que le pide mostrar un archivo.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! El módulo ajeno solo se carga en el proceso aislado. De este lado se trabaja con el archivo ya
//! abierto, así que da lo mismo si después lo mueven, lo cambian o lo borran.

use naygo_core::{
    extension_wire::{self, Failure},
    extensions::{
        engine::{self, EngineError, Host, Limits, MODULE_MEMORY},
        manifest::ViewerDecl,
        package::Package,
        view::{self, FileFacts, ViewRequest},
    },
    listing::is_cloud_placeholder_offline,
    preview_wire::{self, Response},
    CancellationToken,
};
use naygo_platform::extension_process::{self, Error, Launch, OpenError, Received};
use std::{
    fs::{File, Metadata},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    time::UNIX_EPOCH,
};

/// El módulo que pide esta versión del contrato.
const API: u32 = 1;

#[derive(Debug)]
pub enum Outcome {
    Response(Response),
    /// El archivo supera lo que la extensión declara.
    TooBig {
        max_mb: u32,
    },
    /// No se pudo abrir, o el sistema falló al leerlo. No es culpa de la extensión.
    Unreadable,
    Timeout {
        /// El archivo todavía no estaba en el equipo al abrirlo: había que bajarlo de la nube.
        in_cloud: bool,
    },
    /// Con el motivo que ya quedó en el log. No es para mostrarlo: solo lo leen las pruebas.
    Failed(#[allow(dead_code)] String),
    /// El proceso aislado no se pudo lanzar, o terminó antes de llegar al módulo, así que la extensión
    /// no llegó a ejecutarse. No es culpa de ella.
    NotContained,
    Cancelled,
}

/// Le pide a la extensión que muestre `path`. Espera al disco y a otro proceso: solo desde workers.
pub fn view(
    package: &Package,
    viewer: &ViewerDecl,
    path: &Path,
    language: &str,
    token: &CancellationToken,
) -> Outcome {
    match std::env::current_exe() {
        Ok(executable) => view_with(&executable, package, viewer, path, language, token),
        Err(error) => {
            log(package, &format!("no se ubicó el ejecutable: {error}"));
            Outcome::NotContained
        }
    }
}

/// `executable` es el `naygo.exe` que corre como proceso aislado.
pub fn view_with(
    executable: &Path,
    package: &Package,
    viewer: &ViewerDecl,
    path: &Path,
    language: &str,
    token: &CancellationToken,
) -> Outcome {
    let (file, metadata) = match extension_process::open_file(path, token) {
        Ok(opened) => opened,
        Err(OpenError::Cancelled) => return Outcome::Cancelled,
        Err(error) => {
            log(package, &format!("no se pudo abrir el archivo: {error:?}"));
            return Outcome::Unreadable;
        }
    };
    // Al leerlo se baja, y deja de estar marcado.
    let in_cloud = is_cloud_placeholder_offline(&metadata);
    let size = metadata.len();
    if size > u64::from(viewer.max_file_mb) * 1024 * 1024 {
        return Outcome::TooBig {
            max_mb: viewer.max_file_mb,
        };
    }
    let request = view_request(package, viewer, path, &metadata, language);
    let request = match serde_json::to_vec(&request) {
        Ok(request) => request,
        Err(error) => return failed(package, format!("no se pudo armar el pedido: {error}")),
    };
    let launch = Launch {
        executable,
        request,
        module: package.module.clone(),
        file,
    };
    match extension_process::run(launch, token) {
        Ok(output) => {
            let mut response = output.response;
            view::clean(&mut response);
            Outcome::Response(response)
        }
        Err(Error::Cancelled) => Outcome::Cancelled,
        Err(Error::Timeout) => {
            log(package, "se le acabó el tiempo");
            Outcome::Timeout { in_cloud }
        }
        Err(Error::Unreadable(reason)) => {
            log(package, &reason);
            Outcome::Unreadable
        }
        Err(Error::NotContained(reason)) => {
            log(package, &reason);
            Outcome::NotContained
        }
        Err(Error::Failed(reason)) => failed(package, reason),
    }
}

/// Lo que se le entrega al proceso aislado.
pub fn view_request(
    package: &Package,
    viewer: &ViewerDecl,
    path: &Path,
    metadata: &Metadata,
    language: &str,
) -> ViewRequest {
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|since| i64::try_from(since.as_secs()).ok());
    ViewRequest {
        api: API,
        viewer: viewer.id.clone(),
        language: language.to_owned(),
        file: FileFacts {
            // Solo el nombre: la ruta no sale de este proceso.
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            size: metadata.len(),
            modified,
        },
        permissions: package.manifest.permissions.clone(),
    }
}

fn failed(package: &Package, reason: String) -> Outcome {
    log(package, &reason);
    Outcome::Failed(reason)
}

/// Sin el nombre ni la ruta del archivo: son datos del usuario.
fn log(package: &Package, reason: &str) {
    let manifest = &package.manifest;
    crate::logging::log_line(&format!(
        "[extensión] {} {}: {reason}",
        manifest.id, manifest.version
    ));
}

/// Lado aislado. Sin contención `receive` falla antes de leer el pedido.
pub fn serve() -> io::Result<()> {
    let received = extension_process::receive()?;
    let mut output = io::BufWriter::with_capacity(64 * 1024, io::stdout().lock());
    match answer(received) {
        Ok(response) => preview_wire::write_response(&mut output, &response),
        Err(failure) => extension_wire::write_failure(&mut output, &failure),
    }
}

fn answer(received: Received) -> Result<Response, Failure> {
    let bad_request = |error| Failure::Extension(format!("pedido inválido: {error}"));
    let request: ViewRequest = serde_json::from_slice(&received.request).map_err(bad_request)?;
    let input = request.module_input().map_err(bad_request)?;
    let host = SelectedFile {
        file: received.file,
        size: request.file.size,
    };
    let limits = Limits {
        memory: MODULE_MEMORY,
    };
    let output = engine::run(
        &received.module,
        &request.permissions,
        Box::new(host),
        &input,
        limits,
    )
    .map_err(|error| match error {
        EngineError::Unreadable(_) => Failure::Unreadable(error.to_string()),
        _ => Failure::Extension(error.to_string()),
    })?;
    // Ya sin el módulo ni su memoria: la respuesta decodificada ocupa hasta otro tanto que `output`.
    drop(received.module);
    view::decode(&output)
        .map_err(|error| Failure::Extension(format!("el módulo respondió algo inválido: {error}")))
}

/// El único archivo que ve el módulo, hasta el tamaño que se le anunció aunque después crezca.
struct SelectedFile {
    file: File,
    size: u64,
}

impl Host for SelectedFile {
    fn file_size(&mut self) -> u64 {
        self.size
    }

    fn file_read(&mut self, offset: u64, out: &mut [u8]) -> io::Result<usize> {
        let left = self.size.saturating_sub(offset);
        if left == 0 {
            return Ok(0);
        }
        self.file.seek(SeekFrom::Start(offset))?;
        (&mut self.file).take(left).read(out)
    }
}
