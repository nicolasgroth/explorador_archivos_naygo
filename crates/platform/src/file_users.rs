// Naygo — qué programas tienen abierto un archivo (Restart Manager).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Consulta al Restart Manager de Windows quién tiene abierto un archivo, para poder nombrarlo
//! cuando una operación falla. Solo informa: nunca pide cerrar programas (`RmShutdown`).
//!
//! Hace I/O y puede tardar segundos: se llama desde un worker, nunca desde el hilo de UI.

use naygo_core::ops::in_use::{FileUser, UserTarget};
use naygo_core::CancellationToken;

/// Programas que tienen abiertas las rutas, cada uno una sola vez y los servicios al final. Vacío
/// si nadie las tiene, si no se pudo saber, si están en la red o si se canceló. No incluye a este
/// mismo ejecutable (su vista previa puede tener el archivo abierto sin ser la causa) ni a un
/// servicio que lo soltó enseguida, como el antivirus mientras lo revisa.
pub fn users_of(targets: &[UserTarget], token: &CancellationToken) -> Vec<FileUser> {
    #[cfg(windows)]
    {
        windows_impl::users_of(targets, token)
    }
    #[cfg(not(windows))]
    {
        let _ = (targets, token);
        Vec::new()
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use naygo_core::ops::in_use::MAX_QUERY_FILES;
    use naygo_core::path_locality::{drive_letter, is_unc_path};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR};
    use windows::Win32::System::RestartManager::{
        RmCancelCurrentTask, RmEndSession, RmGetList, RmRegisterResources, RmStartSession,
        CCH_RM_SESSION_KEY, RM_PROCESS_INFO,
    };

    /// Tope de entradas recorridas buscando archivos: un árbol enorme de carpetas vacías no debe
    /// dejar al worker dando vueltas.
    const MAX_VISITED_ENTRIES: usize = 20_000;

    /// Cada cuánto se revisa si se canceló una consulta en curso.
    const CANCEL_POLL: Duration = Duration::from_millis(50);

    /// Cuánto esperar antes de volver a preguntar si un servicio sigue con el archivo.
    const SERVICE_RECHECK: Duration = Duration::from_millis(500);

    pub(super) fn users_of(targets: &[UserTarget], token: &CancellationToken) -> Vec<FileUser> {
        let files = files_to_query(targets, token);
        if files.is_empty() {
            return Vec::new();
        }
        let users = without_passing_services(
            || query(&files, token),
            || {
                let started = std::time::Instant::now();
                while !token.is_cancelled() && started.elapsed() < SERVICE_RECHECK {
                    std::thread::sleep(CANCEL_POLL);
                }
            },
        );
        if token.is_cancelled() {
            return Vec::new();
        }
        users
    }

    /// Pregunta quién tiene los archivos y, si hay un servicio, vuelve a preguntar tras `wait`:
    /// queda solo quien siga ahí. Sin servicios basta una pregunta.
    fn without_passing_services(
        mut ask: impl FnMut() -> Vec<FileUser>,
        wait: impl FnOnce(),
    ) -> Vec<FileUser> {
        let mut users = ask();
        if users.iter().any(|user| user.service) {
            wait();
            let still = ask();
            users.retain(|user| still.contains(user));
        }
        users
    }

    fn query(files: &[PathBuf], token: &CancellationToken) -> Vec<FileUser> {
        if token.is_cancelled() {
            return Vec::new();
        }
        match processes_using(files, token) {
            Ok(processes) if !token.is_cancelled() => distinct_users(&processes),
            Ok(_) => Vec::new(),
            Err(error) => {
                tracing::debug!(code = error.0, "Restart Manager no respondió");
                Vec::new()
            }
        }
    }

    /// Archivos locales de los destinos. Restart Manager rechaza las carpetas, así que de ellas se
    /// toma el contenido.
    fn files_to_query(targets: &[UserTarget], token: &CancellationToken) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut visited = 0;
        for target in targets {
            if token.is_cancelled() || files.len() >= MAX_QUERY_FILES {
                break;
            }
            if !is_local(&target.path) {
                continue;
            }
            let Ok(metadata) = std::fs::symlink_metadata(&target.path) else {
                continue;
            };
            if metadata.is_file() {
                files.push(target.path.clone());
            } else if metadata.is_dir() && target.contents {
                add_contents(&target.path, token, &mut files, &mut visited);
            }
        }
        files
    }

    /// Agrega los archivos de `root`, sin seguir enlaces (podrían salir de la carpeta o ir a la
    /// red). Lo que no se puede leer se omite.
    fn add_contents(
        root: &Path,
        token: &CancellationToken,
        files: &mut Vec<PathBuf>,
        visited: &mut usize,
    ) {
        let mut pending = vec![root.to_path_buf()];
        while let Some(folder) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                *visited += 1;
                if token.is_cancelled()
                    || files.len() >= MAX_QUERY_FILES
                    || *visited > MAX_VISITED_ENTRIES
                {
                    return;
                }
                match entry.file_type() {
                    Ok(kind) if kind.is_file() => files.push(entry.path()),
                    Ok(kind) if kind.is_dir() => pending.push(entry.path()),
                    _ => {}
                }
            }
        }
    }

    /// `true` solo si se sabe que la ruta está en un disco de este equipo.
    fn is_local(path: &Path) -> bool {
        use windows::Win32::Storage::FileSystem::GetDriveTypeW;
        use windows::Win32::System::WindowsProgramming::{
            DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE,
        };
        if is_unc_path(path) {
            return false;
        }
        let Some(letter) = drive_letter(path) else {
            return false;
        };
        let root = wide(Path::new(&format!("{letter}:\\")));
        // SAFETY: `root` termina en cero y vive durante la llamada.
        let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
        if !matches!(
            kind,
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM | DRIVE_RAMDISK
        ) {
            return false;
        }
        // Una carpeta de la ruta puede ser un enlace a la red: vale adónde lleva de verdad.
        path.parent()
            .and_then(|parent| std::fs::canonicalize(parent).ok())
            .is_some_and(|parent| !is_unc_path(&parent))
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    /// Sesión de Restart Manager. Windows admite pocas a la vez: se cierra siempre.
    struct Session(u32);

    impl Session {
        fn start() -> Result<Self, WIN32_ERROR> {
            let mut handle = 0;
            let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
            // SAFETY: `key` tiene el largo que pide la API (la clave más el cero final).
            check(unsafe { RmStartSession(&mut handle, None, PWSTR(key.as_mut_ptr())) })?;
            Ok(Self(handle))
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            // SAFETY: la sesión se abrió en `start` y no se usa después.
            let _ = unsafe { RmEndSession(self.0) };
        }
    }

    fn check(result: WIN32_ERROR) -> Result<(), WIN32_ERROR> {
        if result == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(result)
        }
    }

    fn processes_using(
        files: &[PathBuf],
        token: &CancellationToken,
    ) -> Result<Vec<RM_PROCESS_INFO>, WIN32_ERROR> {
        let session = Session::start()?;
        let names: Vec<Vec<u16>> = files.iter().map(|file| wide(file)).collect();
        let pointers: Vec<PCWSTR> = names.iter().map(|name| PCWSTR(name.as_ptr())).collect();
        // SAFETY: cada puntero apunta a un nombre terminado en cero que vive en `names`.
        check(unsafe { RmRegisterResources(session.0, Some(&pointers), None, None) })?;
        // `RmGetList` bloquea hasta varios segundos: otro hilo la corta si se cancela.
        let finished = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let watcher = scope.spawn(|| {
                while !finished.load(Ordering::Acquire) {
                    if token.is_cancelled() {
                        // SAFETY: la sesión sigue abierta: se cierra después de este `scope`.
                        let _ = unsafe { RmCancelCurrentTask(session.0) };
                        return;
                    }
                    std::thread::park_timeout(CANCEL_POLL);
                }
            });
            let listed = list(&session);
            finished.store(true, Ordering::Release);
            watcher.thread().unpark();
            listed
        })
    }

    fn list(session: &Session) -> Result<Vec<RM_PROCESS_INFO>, WIN32_ERROR> {
        let mut processes: Vec<RM_PROCESS_INFO> = vec![Default::default(); 16];
        // Entre una llamada y otra pueden aparecer procesos nuevos; unas pocas vueltas bastan.
        for _ in 0..4 {
            let mut needed = 0;
            let mut count = processes.len() as u32;
            let mut reboot_reasons = 0;
            // SAFETY: `processes` tiene `count` elementos.
            let result = unsafe {
                RmGetList(
                    session.0,
                    &mut needed,
                    &mut count,
                    Some(processes.as_mut_ptr()),
                    &mut reboot_reasons,
                )
            };
            if result != ERROR_MORE_DATA {
                check(result)?;
                processes.truncate(count as usize);
                return Ok(processes);
            }
            processes.resize(needed as usize + 8, Default::default());
        }
        Err(ERROR_MORE_DATA)
    }

    fn distinct_users(processes: &[RM_PROCESS_INFO]) -> Vec<FileUser> {
        let own = std::env::current_exe().ok();
        let mut users: Vec<FileUser> = Vec::new();
        for process in processes {
            let program = program_of(process.Process.dwProcessId);
            if own.is_some() && program == own {
                continue;
            }
            let declared = text(&process.strAppName);
            let name = if declared.is_empty() {
                program
                    .as_deref()
                    .and_then(Path::file_name)
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                declared
            };
            let user = FileUser {
                name,
                // `ApplicationType` no sirve: a los servicios del sistema los marca «críticos».
                service: !text(&process.strServiceShortName).is_empty(),
            };
            if !user.name.is_empty() && !users.contains(&user) {
                users.push(user);
            }
        }
        users.sort_by_key(|user| user.service);
        users
    }

    fn text(buffer: &[u16]) -> String {
        let end = buffer
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end]).trim().to_string()
    }

    /// Ejecutable de un proceso; `None` si ya terminó o no se puede consultar.
    fn program_of(process_id: u32) -> Option<PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: el handle se cierra antes de salir y `buffer` tiene `length` unidades.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()?;
            let mut buffer = vec![0u16; 32_768];
            let mut length = buffer.len() as u32;
            let result = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut length,
            );
            let _ = CloseHandle(process);
            result.ok()?;
            Some(PathBuf::from(std::ffi::OsString::from_wide(
                &buffer[..length as usize],
            )))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn user(name: &str, service: bool) -> FileUser {
            FileUser {
                name: name.into(),
                service,
            }
        }

        #[test]
        fn un_servicio_de_paso_no_se_nombra() {
            let word = user("Word", false);
            let antivirus = user("Antivirus", true);
            let apache = user("Apache", true);
            let settle = |answers: &[Vec<FileUser>]| {
                let mut asked = 0;
                let users = without_passing_services(
                    || {
                        asked += 1;
                        answers[asked - 1].clone()
                    },
                    || {},
                );
                (users, asked)
            };
            let first = vec![word.clone(), antivirus.clone()];
            assert_eq!(
                settle(&[first, vec![word.clone()]]),
                (vec![word.clone()], 2)
            );
            assert_eq!(settle(&[vec![antivirus], Vec::new()]), (Vec::new(), 2));
            let stays = vec![apache];
            assert_eq!(settle(&[stays.clone(), stays.clone()]), (stays, 2));
            // Un programa no hace esperar.
            assert_eq!(settle(&[vec![word.clone()]]), (vec![word], 1));
        }
    }
}
