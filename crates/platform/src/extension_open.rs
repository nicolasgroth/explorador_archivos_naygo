// Naygo — apertura cancelable del archivo que se entrega a una extensión.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::OpenError;
use naygo_core::CancellationToken;
use std::{
    fs::{File, Metadata, OpenOptions},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{sync_channel, RecvTimeoutError},
    },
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

/// Hilos auxiliares a la vez, contando las aperturas en curso y las abandonadas que el sistema
/// todavía no suelta.
const MAX_WORKERS: usize = 4;
pub(super) static WORKERS: AtomicUsize = AtomicUsize::new(0);

/// Un lugar entre los hilos auxiliares; al soltarlo queda libre.
struct Slot(&'static AtomicUsize);

impl Slot {
    fn reserve(workers: &'static AtomicUsize) -> Option<Self> {
        workers
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_WORKERS).then_some(count + 1)
            })
            .ok()
            .map(|_| Self(workers))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// `workers` cuenta los hilos auxiliares. Con todos ocupados responde `Timeout` sin esperar.
pub(super) fn open_within(
    path: &Path,
    token: &CancellationToken,
    limit: Duration,
    workers: &'static AtomicUsize,
) -> Result<(File, Metadata), OpenError> {
    if token.is_cancelled() {
        return Err(OpenError::Cancelled);
    }
    let slot = Slot::reserve(workers).ok_or(OpenError::Timeout)?;
    let started = Instant::now();
    let path = crate::long_path::to_verbatim(path);
    // Sin capacidad: si ya nadie recibe, el archivo vuelve al hilo auxiliar y se cierra ahí,
    // porque cerrar también puede esperar a la red. El lugar viaja detrás del archivo: se libera
    // después de cerrarlo, o apenas llega a quien lo pidió.
    let (tx, rx) = sync_channel(0);
    let worker = std::thread::Builder::new()
        .name("naygo-extension-open".into())
        .spawn(move || {
            let _ = tx.send((open_regular(path), slot));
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
            Ok((result, _slot)) => return result,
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

fn open_regular(path: PathBuf) -> Result<(File, Metadata), OpenError> {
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
    if !on_disk {
        return Err(OpenError::NotAFile);
    }
    let metadata = file.metadata().map_err(OpenError::Io)?;
    if !metadata.is_file() {
        return Err(OpenError::NotAFile);
    }
    Ok((file, metadata))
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
    /// Aparte del contador real: una prueba lo llena mientras corren las demás.
    static IDLE: AtomicUsize = AtomicUsize::new(0);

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
                move || (open_within(&path, &token, limit, &IDLE), Instant::now())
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
    fn blocked_opens_do_not_pile_up() {
        static WORKERS: AtomicUsize = AtomicUsize::new(0);
        let dir = tempfile::tempdir().unwrap();
        let (held_path, free_path) = (dir.path().join("held.txt"), dir.path().join("free.txt"));
        std::fs::write(&held_path, "x").unwrap();
        std::fs::write(&free_path, "x").unwrap();
        let held = HeldFile::new(&held_path);
        let token = CancellationToken::new();
        let open_free = || open_within(&free_path, &CancellationToken::new(), LIMIT, &WORKERS);
        std::thread::scope(|scope| {
            let blocked: Vec<_> = (0..MAX_WORKERS)
                .map(|_| scope.spawn(|| open_within(&held_path, &token, LIMIT, &WORKERS)))
                .collect();
            held.wait_blocked();
            let started = Instant::now();
            while WORKERS.load(Ordering::Acquire) < MAX_WORKERS {
                if started.elapsed() > LIMIT {
                    token.cancel();
                    panic!("no se ocuparon todos los lugares");
                }
                std::thread::sleep(Duration::from_millis(1));
            }

            let started = Instant::now();
            let rejected = open_free();
            let elapsed = started.elapsed();
            token.cancel();
            assert!(matches!(rejected, Err(OpenError::Timeout)), "{rejected:?}");
            assert!(elapsed < Duration::from_millis(500), "{elapsed:?}");
            for worker in blocked {
                let result = worker.join().unwrap();
                assert!(matches!(result, Err(OpenError::Cancelled)), "{result:?}");
            }
        });
        let started = Instant::now();
        while WORKERS.load(Ordering::Acquire) > 0 {
            assert!(started.elapsed() < LIMIT, "quedaron lugares tomados");
            std::thread::sleep(Duration::from_millis(1));
        }
        // Más veces que lugares: cada apertura devuelve el suyo.
        for _ in 0..MAX_WORKERS * 5 {
            open_free().unwrap();
        }
    }

    #[test]
    fn already_cancelled_does_not_open() {
        let token = CancellationToken::new();
        token.cancel();
        let result = open_within(&std::env::current_exe().unwrap(), &token, LIMIT, &IDLE);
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

        let (mut file, metadata) =
            open_within(&path, &CancellationToken::new(), LIMIT, &IDLE).unwrap();
        assert_eq!(metadata.len(), path.metadata().unwrap().len());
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
            let result = open_within(path, &CancellationToken::new(), LIMIT, &IDLE);
            assert!(matches!(result, Err(OpenError::NotAFile)), "{result:?}");
        }
        let missing = open_within(
            &dir.path().join("no-existe"),
            &CancellationToken::new(),
            LIMIT,
            &IDLE,
        );
        assert!(
            matches!(&missing, Err(OpenError::Io(e)) if e.kind() == io::ErrorKind::NotFound),
            "{missing:?}"
        );
    }
}
