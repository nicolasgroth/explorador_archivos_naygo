// Naygo — proceso aislado de una extensión: AppContainer, Job y un archivo ya abierto.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Dos barreras a la vez, y ambas rigen desde antes de la primera instrucción del hijo: el
//! AppContainer sin capacidades le quita los archivos del usuario y la red, y el Job le limita
//! memoria, CPU y subprocesos. Si alguna no se puede aplicar no se ejecuta nada.
//!
//! Al hijo no se le entrega la ruta del archivo, sino un handle de solo lectura. Su código nativo
//! podría pedirle a Windows el nombre de ese handle; el módulo de la extensión no tiene cómo.
//!
//! Todo lo de este módulo espera al disco o a otro proceso, así que se llama desde workers.

#[cfg(windows)]
use crate::preview_process;
use crate::preview_process::Output;
use naygo_core::CancellationToken;
use std::{fs::File, io, path::Path};

#[cfg(windows)]
#[path = "extension_container.rs"]
mod container;
#[cfg(windows)]
#[path = "extension_open.rs"]
mod open;

pub const ARGUMENT: &str = "--naygo-extension-view-v1";
pub const PROFILE_NAME: &str = "ISGroth.Naygo.Extensions";

#[derive(Debug)]
pub enum Error {
    Cancelled,
    Timeout,
    Failed,
    /// No se pudo aislar al hijo, así que no se ejecutó.
    NotContained,
}

#[derive(Debug)]
pub enum OpenError {
    Cancelled,
    Timeout,
    NotAFile,
    Io(io::Error),
}

pub struct Launch<'a> {
    pub executable: &'a Path,
    pub request: Vec<u8>,
    pub module: Vec<u8>,
    /// De [`open_file`]. El hijo solo podrá leerlo, aunque este handle permita más.
    pub file: File,
}

/// Lo que recibe el hijo.
#[derive(Debug)]
pub struct Received {
    pub request: Vec<u8>,
    pub module: Vec<u8>,
    pub file: File,
}

/// Abre un archivo normal sin impedir que otros lo lean, escriban, muevan o borren.
///
/// Una unidad de red caída puede retener la apertura: al cancelar o vencer el plazo se retorna
/// igual, aunque el sistema siga esperando.
pub fn open_file(path: &Path, token: &CancellationToken) -> Result<File, OpenError> {
    #[cfg(windows)]
    {
        open::open_within(path, token, preview_process::WALL_LIMIT, &open::WORKERS)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, token);
        Err(OpenError::Io(io::ErrorKind::Unsupported.into()))
    }
}

/// Lanza al hijo aislado, le entrega el pedido y espera su única respuesta.
pub fn run(launch: Launch<'_>, token: &CancellationToken) -> Result<Output, Error> {
    #[cfg(windows)]
    {
        run_contained(launch, token)
    }
    #[cfg(not(windows))]
    {
        let _ = (launch, token);
        Err(Error::NotContained)
    }
}

#[cfg(windows)]
fn run_contained(launch: Launch<'_>, token: &CancellationToken) -> Result<Output, Error> {
    use naygo_core::{
        extension_wire::{self, Frame, MODULE_MAX},
        preview_wire::{Response, REQUEST_MAX},
    };
    use preview_process::{Job, MEMORY_LIMIT, WALL_LIMIT};

    if token.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let fits = |bytes: &[u8], max| !bytes.is_empty() && bytes.len() <= max;
    if !fits(&launch.request, REQUEST_MAX) || !fits(&launch.module, MODULE_MAX) {
        return Err(Error::Failed);
    }
    let started = std::time::Instant::now();
    let job = Job::create(false, MEMORY_LIMIT).map_err(|error| {
        tracing::warn!(%error, "extensión: no se pudo crear el Job");
        Error::NotContained
    })?;
    let child = container::spawn(launch.executable, &job, launch.file)?;
    let frame = Frame {
        file_handle: child.file_handle,
        request: launch.request,
        module: launch.module,
    };
    let mut input = child.input;
    let send = move || extension_wire::write(&mut input, &frame);
    let output = io::BufReader::with_capacity(64 * 1024, child.output);
    match preview_process::supervise(
        child.process,
        &job,
        send,
        output,
        token,
        started,
        WALL_LIMIT,
    ) {
        Ok(output) => match output.response {
            Response::Text { .. }
            | Response::Image { .. }
            | Response::Scene(_)
            | Response::Message(_) => Ok(output),
            Response::StyledText { .. } => Err(Error::Failed),
        },
        Err(preview_process::Error::Cancelled) => Err(Error::Cancelled),
        Err(preview_process::Error::Timeout) => Err(Error::Timeout),
        // Con varios hilos, el tiempo de CPU se agota antes que el plazo.
        Err(preview_process::Error::Failed) if job.cpu_time_exhausted() => Err(Error::Timeout),
        Err(preview_process::Error::Failed) => Err(Error::Failed),
    }
}

/// Borra el perfil de AppContainer. No falla si no existe; el próximo uso lo vuelve a crear.
/// Se llama sin extensiones en uso.
pub fn remove_profile() -> io::Result<()> {
    #[cfg(windows)]
    {
        container::remove_profile()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Desde el hijo: si rigen las dos barreras.
pub fn is_contained() -> bool {
    #[cfg(windows)]
    {
        container::token_is_contained() && preview_process::reader_is_contained()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Desde el hijo: recibe el pedido. Sin aislamiento falla antes de leerlo.
pub fn receive() -> io::Result<Received> {
    if !is_contained() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(windows)]
    {
        let frame = naygo_core::extension_wire::read(&mut io::stdin().lock())?;
        Ok(Received {
            file: container::received_file(frame.file_handle)?,
            request: frame.request,
            module: frame.module,
        })
    }
    #[cfg(not(windows))]
    {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use naygo_core::{extension_wire::MODULE_MAX, preview_wire::REQUEST_MAX};

    #[test]
    fn rejects_cancelled_or_oversized_launches_without_spawning() {
        let file = || File::open(std::env::current_exe().unwrap()).unwrap();
        let launch = |request, module| Launch {
            executable: Path::new("missing.exe"),
            request: vec![0; request],
            module: vec![0; module],
            file: file(),
        };
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert!(matches!(
            run(launch(1, 1), &cancelled),
            Err(Error::Cancelled)
        ));
        for (request, module) in [(0, 1), (1, 0), (REQUEST_MAX + 1, 1), (1, MODULE_MAX + 1)] {
            let result = run(launch(request, module), &CancellationToken::new());
            assert!(matches!(result, Err(Error::Failed)), "{result:?}");
        }
    }

    #[test]
    fn this_process_is_not_contained() {
        assert!(!is_contained());
        assert_eq!(
            receive().unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
