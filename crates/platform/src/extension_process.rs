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
use std::{
    fs::{File, Metadata},
    io,
    path::Path,
};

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
    /// El módulo tuvo [`preview_process::WALL_LIMIT`] completos y no terminó. Lo que tarda en partir
    /// el proceso no se le descuenta.
    Timeout,
    /// Falló el hijo con el módulo ya en marcha, o el pedido no se le podía entregar. Con el motivo, para el log: el
    /// que dio él, ya limpio, o lo que se vio desde afuera.
    Failed(String),
    /// El sistema no pudo leer el archivo. Con el motivo, para el log.
    Unreadable(String),
    /// No se pudo lanzar al hijo, o no llegó al módulo a tiempo, así que no se ejecutó nada de la
    /// extensión. Con el motivo, para el log.
    NotContained(String),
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
/// igual, aunque el sistema siga esperando. Entrega también los metadatos de ese momento, que se piden
/// en la misma espera: después, la red ya puede haberse caído.
pub fn open_file(path: &Path, token: &CancellationToken) -> Result<(File, Metadata), OpenError> {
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
        Err(Error::NotContained("solo existe en Windows".into()))
    }
}

#[cfg(windows)]
fn run_contained(launch: Launch<'_>, token: &CancellationToken) -> Result<Output, Error> {
    use naygo_core::{
        extension_wire::{self, Answer, Failure, Frame, MODULE_MAX},
        preview_wire::{Response, REQUEST_MAX},
    };
    use preview_process::{Job, MEMORY_LIMIT, WALL_LIMIT};
    use std::{
        sync::{Arc, OnceLock},
        time::Instant,
    };

    /// Lo que se espera a que termine de morir un hijo que cortó su salida.
    const EXIT_WAIT_MS: u32 = 250;

    if token.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let fits = |bytes: &[u8], max| !bytes.is_empty() && bytes.len() <= max;
    if !fits(&launch.request, REQUEST_MAX) || !fits(&launch.module, MODULE_MAX) {
        return Err(Error::Failed("el pedido o el módulo no caben".into()));
    }
    let started = Instant::now();
    let job = Job::create(false, MEMORY_LIMIT).map_err(|error| {
        tracing::warn!(%error, "extensión: no se pudo crear el Job");
        Error::NotContained(format!("no se pudo crear el Job: {error}"))
    })?;
    let child = container::spawn(launch.executable, &job, launch.file)?;
    let frame = Frame {
        file_handle: child.file_handle,
        request: launch.request,
        module: launch.module,
    };
    let mut input = child.input;
    let mut output = io::BufReader::with_capacity(64 * 1024, child.output);
    let watch = || child.process.exit_watch().ok();
    let (exit, exit_after) = (watch(), watch());
    let (broken, reason) = std::sync::mpsc::channel();
    // Cuándo avisó el hijo que iba a ejecutar el módulo.
    let ready = Arc::new(OnceLock::new());
    let saw_ready = ready.clone();
    let exchange = move || {
        let sent = extension_wire::write(&mut input, &frame);
        drop((input, frame));
        // Se busca el aviso aunque el envío haya fallado: solo él dice si el módulo pudo ejecutarse.
        let result = extension_wire::read_ready(&mut output).and_then(|()| {
            let _ = saw_ready.set(Instant::now());
            sent?;
            let answer = extension_wire::read_answer(&mut output)?;
            preview_process::expect_end(&mut output)?;
            Ok(answer)
        });
        if let Err(error) = &result {
            // Antes de avisar: después el supervisor lo termina, y el código sería el suyo.
            let code = exit.and_then(|exit| exit.code(EXIT_WAIT_MS).ok()).flatten();
            let _ = broken.send(broken_answer(error, code));
        }
        result
    };
    // Un plazo para partir y otro igual para el módulo: un equipo ocupado o un antivirus que revisa el
    // ejecutable no le quitan tiempo a la extensión, y el total sigue teniendo un máximo.
    let module_started = ready.clone();
    let deadline = move || *module_started.get().unwrap_or(&started) + WALL_LIMIT;
    let supervised = preview_process::supervise(child.process, &job, exchange, token, deadline);
    match supervised {
        Ok((Answer::Failure(Failure::Extension(reason)), _)) => Err(Error::Failed(reason)),
        Ok((Answer::Failure(Failure::Unreadable(reason)), _)) => Err(Error::Unreadable(reason)),
        Ok((Answer::Response(Response::StyledText { .. }), _)) => {
            Err(Error::Failed("respuesta de un tipo no permitido".into()))
        }
        Ok((Answer::Response(response), peak_committed_bytes)) => Ok(Output {
            response,
            peak_committed_bytes,
        }),
        Err(preview_process::Error::Cancelled) => Err(Error::Cancelled),
        // Le faltó una DLL, un antivirus lo detuvo o `receive` se negó. Con el módulo en marcha no se
        // llega aquí, termine como termine.
        Err(_) if ready.get().is_none() => {
            let reason = reason.try_recv();
            let reason = reason.unwrap_or_else(|_| "no contestó a tiempo".into());
            Err(Error::NotContained(format!(
                "el proceso aislado no llegó al módulo: {reason}"
            )))
        }
        // Avisó justo cuando se vencía el plazo para partir.
        Err(preview_process::Error::Timeout)
            if ready.get().is_some_and(|at| at.elapsed() < WALL_LIMIT) =>
        {
            Err(Error::NotContained(
                "el proceso aislado partió muy tarde".into(),
            ))
        }
        Err(preview_process::Error::Timeout) => Err(Error::Timeout),
        // Con varios hilos, el tiempo de CPU se agota antes que el plazo.
        Err(preview_process::Error::Failed) if job.cpu_time_exhausted() => Err(Error::Timeout),
        Err(preview_process::Error::Failed) => {
            Err(Error::Failed(reason.try_recv().unwrap_or_else(|_| {
                match exit_after.map(|exit| exit.code(0)) {
                    Some(Ok(Some(code))) => format!("respondió, pero terminó con código {code:#x}"),
                    _ => "respondió, pero no terminó bien".into(),
                }
            })))
        }
    }
}

/// Motivo cuando el hijo no dijo nada que se pueda aceptar.
#[cfg(windows)]
fn broken_answer(error: &io::Error, exit_code: Option<u32>) -> String {
    let what = match error.kind() {
        io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe => "sin respuesta",
        _ => "respuesta inválida",
    };
    match exit_code {
        Some(code) => format!("{what}; el proceso terminó con código {code:#x}"),
        None => format!("{what}; el proceso seguía en marcha"),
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

/// Desde el hijo: recibe el pedido y avisa que lo tiene. Sin aislamiento falla antes de leerlo.
pub fn receive() -> io::Result<Received> {
    if !is_contained() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(windows)]
    {
        use naygo_core::extension_wire;
        let frame = extension_wire::read(&mut io::stdin().lock())?;
        let file = container::received_file(frame.file_handle)?;
        extension_wire::write_ready(&mut io::stdout().lock())?;
        Ok(Received {
            file,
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
            assert!(matches!(result, Err(Error::Failed(_))), "{result:?}");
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
