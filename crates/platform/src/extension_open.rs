// Naygo — apertura cancelable del archivo que se entrega a una extensión.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::OpenError;
use naygo_core::CancellationToken;
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::mpsc::{sync_channel, RecvTimeoutError},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        GetFileType, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FILE_TYPE_DISK, SECURITY_IDENTIFICATION,
    },
    System::IO::CancelSynchronousIo,
};

const POLL: Duration = Duration::from_millis(25);
/// Lo que se espera a que el sistema suelte una apertura cancelada.
const CANCEL_WAIT: Duration = Duration::from_millis(250);

pub(super) fn open_within(
    path: &Path,
    token: &CancellationToken,
    limit: Duration,
) -> Result<File, OpenError> {
    if token.is_cancelled() {
        return Err(OpenError::Cancelled);
    }
    let started = Instant::now();
    let path = crate::long_path::to_verbatim(path);
    // Sin capacidad: si ya nadie recibe, el archivo vuelve al hilo auxiliar y se cierra ahí,
    // porque cerrar también puede esperar a la red.
    let (tx, rx) = sync_channel(0);
    let worker = std::thread::Builder::new()
        .name("naygo-extension-open".into())
        .spawn(move || {
            let _ = tx.send(open_regular(path));
        })
        .map_err(OpenError::Io)?;
    let reason = loop {
        if token.is_cancelled() {
            break OpenError::Cancelled;
        }
        if started.elapsed() >= limit {
            break OpenError::Timeout;
        }
        match rx.recv_timeout(POLL) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(OpenError::Io(io::Error::other("file open stopped")))
            }
        }
    };
    drop(rx);
    cancel_io(&worker);
    Err(reason)
}

/// Interrumpe la espera del hilo; si el sistema no la suelta, el hilo queda suelto y termina solo.
fn cancel_io(worker: &JoinHandle<()>) {
    let started = Instant::now();
    while !worker.is_finished() && started.elapsed() < CANCEL_WAIT {
        // Se repite porque no tiene efecto si el hilo todavía no entra a la llamada.
        // SAFETY: `worker` mantiene abierto el handle del hilo.
        unsafe {
            let _ = CancelSynchronousIo(HANDLE(worker.as_raw_handle()));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn open_regular(path: PathBuf) -> Result<File, OpenError> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        // Permite abrir una carpeta, para distinguirla de un acceso denegado.
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        // Si la ruta es una tubería, su servidor no puede actuar en nombre del usuario.
        .security_qos_flags(SECURITY_IDENTIFICATION.0)
        .open(path)
        .map_err(OpenError::Io)?;
    // SAFETY: `file` mantiene abierto el handle.
    let on_disk = unsafe { GetFileType(HANDLE(file.as_raw_handle())) } == FILE_TYPE_DISK;
    if !on_disk || !file.metadata().map_err(OpenError::Io)?.is_file() {
        return Err(OpenError::NotAFile);
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use windows::Win32::{
        Foundation::{CloseHandle, ERROR_IO_PENDING, WAIT_OBJECT_0},
        Storage::FileSystem::FILE_FLAG_OVERLAPPED,
        System::{
            Ioctl::FSCTL_REQUEST_BATCH_OPLOCK,
            Threading::{CreateEventW, WaitForSingleObject},
            IO::{DeviceIoControl, OVERLAPPED},
        },
    };

    const LIMIT: Duration = Duration::from_secs(5);

    /// Retiene a cualquiera que abra el archivo, como lo haría un servidor que no contesta.
    struct HeldFile {
        file: Option<File>,
        // En el heap: el sistema escribe aquí mientras el pedido esté pendiente.
        pending: Box<OVERLAPPED>,
    }

    impl HeldFile {
        fn new(path: &Path) -> Self {
            let file = OpenOptions::new()
                .read(true)
                .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .open(path)
                .unwrap();
            let mut pending = Box::new(OVERLAPPED::default());
            // SAFETY: `pending` vive hasta que el pedido termina, según `drop`.
            unsafe {
                pending.hEvent = CreateEventW(None, true, false, None).unwrap();
                let error = DeviceIoControl(
                    HANDLE(file.as_raw_handle()),
                    FSCTL_REQUEST_BATCH_OPLOCK,
                    None,
                    0,
                    None,
                    0,
                    None,
                    Some(&mut *pending),
                )
                .unwrap_err();
                assert_eq!(error.code(), ERROR_IO_PENDING.to_hresult());
            }
            Self {
                file: Some(file),
                pending,
            }
        }

        /// Espera a que alguien quede retenido al abrir.
        fn wait_blocked(&self) {
            // SAFETY: el evento sigue abierto.
            let status = unsafe { WaitForSingleObject(self.pending.hEvent, 10_000) };
            assert_eq!(status, WAIT_OBJECT_0);
        }
    }

    impl Drop for HeldFile {
        fn drop(&mut self) {
            drop(self.file.take());
            // SAFETY: al cerrar el archivo el pedido termina y avisa por el evento.
            unsafe {
                WaitForSingleObject(self.pending.hEvent, 10_000);
                let _ = CloseHandle(self.pending.hEvent);
            }
        }
    }

    #[test]
    fn open_is_cancellable() {
        let dir = tempfile::tempdir().unwrap();
        for cancel in [true, false] {
            let path = dir.path().join(format!("held-{cancel}.txt"));
            std::fs::write(&path, "x").unwrap();
            let held = HeldFile::new(&path);
            let token = CancellationToken::new();
            let limit = if cancel {
                LIMIT
            } else {
                Duration::from_millis(400)
            };
            let worker = std::thread::spawn({
                let (path, token) = (path.clone(), token.clone());
                move || (open_within(&path, &token, limit), Instant::now())
            });
            held.wait_blocked();
            let blocked = Instant::now();
            if cancel {
                std::thread::sleep(Duration::from_millis(100));
                assert!(!worker.is_finished(), "la apertura no quedó retenida");
                token.cancel();
            }
            let (result, ended) = worker.join().unwrap();
            let elapsed = ended.duration_since(blocked);
            eprintln!("open cancel={cancel}: {} ms", elapsed.as_millis());
            if cancel {
                assert!(matches!(result, Err(OpenError::Cancelled)), "{result:?}");
            } else {
                assert!(matches!(result, Err(OpenError::Timeout)), "{result:?}");
            }
            assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
        }
    }

    #[test]
    fn already_cancelled_does_not_open() {
        let token = CancellationToken::new();
        token.cancel();
        let result = open_within(&std::env::current_exe().unwrap(), &token, LIMIT);
        assert!(matches!(result, Err(OpenError::Cancelled)), "{result:?}");
    }

    #[test]
    fn opens_long_paths_and_shares_everything() {
        let dir = tempfile::tempdir().unwrap();
        let mut folder = dir.path().to_path_buf();
        while folder.as_os_str().len() < 300 {
            folder.push("segmento_de_ruta_larga");
        }
        std::fs::create_dir_all(crate::long_path::to_verbatim(&folder)).unwrap();
        let path = folder.join("ñandú.txt");
        let verbatim = crate::long_path::to_verbatim(&path);
        std::fs::write(&verbatim, "antes").unwrap();

        let mut file = open_within(&path, &CancellationToken::new(), LIMIT).unwrap();
        std::fs::write(&verbatim, "ahora").unwrap();
        let moved = verbatim.with_file_name("otro.txt");
        std::fs::rename(&verbatim, &moved).unwrap();
        std::fs::remove_file(&moved).unwrap();
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "ahora");
    }

    #[test]
    fn rejects_what_is_not_a_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        for path in [dir.path(), Path::new(r"\\.\NUL")] {
            let result = open_within(path, &CancellationToken::new(), LIMIT);
            assert!(matches!(result, Err(OpenError::NotAFile)), "{result:?}");
        }
        let missing = open_within(
            &dir.path().join("no-existe"),
            &CancellationToken::new(),
            LIMIT,
        );
        assert!(
            matches!(&missing, Err(OpenError::Io(e)) if e.kind() == io::ErrorKind::NotFound),
            "{missing:?}"
        );
    }
}
