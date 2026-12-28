// Naygo — escritura atómica de archivos (tmp + rename) para no corromper ante crash.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Escribe archivos de forma ATÓMICA: primero a `<nombre>.tmp` en el mismo
//! directorio (→ mismo volumen) y luego `rename` sobre el destino, que en el mismo
//! volumen es una operación atómica. Un crash a media escritura deja, a lo sumo, un
//! `.tmp` huérfano: el archivo real jamás queda truncado ni a medias. Crítico para
//! settings/workspace y para el journal de operaciones (que ES el mecanismo de
//! recuperación ante crashes).

use std::path::Path;

/// Esperas entre reintentos del rename cuando otro proceso (típicamente un antivirus) retiene
/// un instante el temporal o el destino. Total acotado: ~0,4 s antes de rendirse.
const RENAME_RETRY_DELAYS_MS: [u64; 5] = [10, 25, 50, 100, 200];

/// Escribe `contents` en `path` de forma atómica (tmp + rename) y DURABLE: el `.tmp` llega a
/// disco antes del rename, y el rename antes de volver (Unix: fsync de la carpeta; Windows:
/// `FlushFileBuffers` del archivo ya renombrado, que confirma también su entrada). Si la
/// escritura o el rename fallan, limpia el `.tmp` best-effort y devuelve el error. Un error al
/// asegurar el rename ya hecho también se devuelve: quien llama (p. ej. el journal de ops)
/// decide si es seguro seguir.
///
/// Tolerante a antivirus: un bloqueo pasajero del temporal o del destino durante el rename se
/// reintenta con esperas cortas y acotadas ([`RENAME_RETRY_DELAYS_MS`]), y la confirmación a
/// disco usa el MISMO handle con el que se escribió el temporal (sigue apuntando al archivo
/// tras el rename): no se vuelve a abrir el archivo publicado, que un antivirus puede estar
/// escaneando sin compartir escritura justo después del reemplazo.
///
/// Las esperas suman hasta ~0,4 s: NO llamar desde el hilo de UI (usar
/// [`write_atomic_no_wait`]).
pub fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    write_atomic_with(path, contents, RetryPolicy::Wait, &mut |from, to| {
        std::fs::rename(from, to)
    })
}

/// [`write_atomic`] para contenido binario.
#[cfg(feature = "extensions")]
pub(crate) fn write_atomic_bytes(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, contents, RetryPolicy::Wait, &mut |from, to| {
        std::fs::rename(from, to)
    })
}

/// Lee un archivo completo; si otro proceso lo retiene un instante, reintenta por ~0,4 s en total.
/// NO llamar desde el hilo de UI.
#[cfg(feature = "extensions")]
pub(crate) fn read_with_retry(path: &Path) -> std::io::Result<Vec<u8>> {
    retry_while_locked(&RENAME_RETRY_DELAYS_MS, || std::fs::read(path))
}

/// Como [`write_atomic`] (mismo tmp + rename durable, sin reabrir el archivo publicado), pero
/// sin esperas: un bloqueo pasajero en el rename falla al primer intento. Para el hilo de UI,
/// que nunca debe dormir.
pub fn write_atomic_no_wait(path: &Path, contents: &str) -> std::io::Result<()> {
    write_atomic_with(path, contents, RetryPolicy::NoWait, &mut |from, to| {
        std::fs::rename(from, to)
    })
}

/// ¿El rename espera y reintenta ante un bloqueo pasajero?
#[derive(Clone, Copy)]
enum RetryPolicy {
    Wait,
    NoWait,
}

/// [`write_atomic`] con el rename inyectado: las pruebas simulan bloqueos de un antivirus.
fn write_atomic_with(
    path: &Path,
    contents: impl AsRef<[u8]>,
    policy: RetryPolicy,
    rename: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    // `<nombre>.tmp` AL LADO del destino (mismo directorio = mismo volumen: el
    // rename es atómico). Se construye sobre el nombre completo, no con
    // `with_extension` (que reemplazaría el ".json").
    let mut tmp_name = path.as_os_str().to_owned();
    tmp_name.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp_name);
    // El handle queda abierto durante el rename: std abre compartiendo borrado, así que el
    // rename (y el reemplazo del destino) funcionan con él abierto.
    let file = match write_synced(&tmp, contents.as_ref()) {
        Ok(file) => file,
        Err(error) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(error);
        }
    };
    let delays: &[u64] = match policy {
        RetryPolicy::Wait => &RENAME_RETRY_DELAYS_MS,
        RetryPolicy::NoWait => &[],
    };
    if let Err(error) = rename_with_retry(&tmp, path, delays, rename) {
        // No dejar el .tmp huérfano si el rename no llegó a hacerse (best-effort).
        drop(file);
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    sync_renamed(path, &file)
}

/// Crea (o trunca) `path`, escribe `contents`, fuerza el contenido a disco y devuelve el handle
/// abierto para confirmar después el rename sin reabrir el archivo.
fn write_synced(path: &Path, contents: &[u8]) -> std::io::Result<std::fs::File> {
    use std::io::Write;
    let mut file = std::fs::File::create(path)?;
    file.write_all(contents)?;
    file.sync_all()?;
    Ok(file)
}

/// Renombra reintentando, con esperas cortas y un total acotado, sólo los errores que deja un
/// proceso que tiene el archivo abierto un instante (ver [`is_transient_lock`]).
fn rename_with_retry(
    from: &Path,
    to: &Path,
    delays: &[u64],
    rename: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    retry_while_locked(delays, || rename(from, to))
}

fn retry_while_locked<T>(
    delays: &[u64],
    mut operation: impl FnMut() -> std::io::Result<T>,
) -> std::io::Result<T> {
    let mut delays = delays.iter();
    loop {
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) if is_transient_lock(&error) => match delays.next() {
                Some(ms) => std::thread::sleep(std::time::Duration::from_millis(*ms)),
                None => return Err(error),
            },
            Err(error) => return Err(error),
        }
    }
}

/// ¿El error es el de un archivo retenido por otro proceso (antivirus, indexador, sync)?
/// Windows: `ERROR_ACCESS_DENIED` (5; el destino en proceso de borrado o abierto sin compartir
/// borrado), `ERROR_SHARING_VIOLATION` (32) y `ERROR_LOCK_VIOLATION` (33). Un acceso denegado
/// permanente (permisos) sólo cuesta la espera acotada antes de devolver el mismo error. En
/// POSIX el rename no choca con archivos abiertos: nada se reintenta.
fn is_transient_lock(error: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(5 | 32 | 33))
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

/// Asegura en disco el rename que dejó `path` en su lugar. `file` es el handle del temporal,
/// que tras el rename es el archivo publicado.
fn sync_renamed(path: &Path, file: &std::fs::File) -> std::io::Result<()> {
    // Unix: la entrada nueva vive en la carpeta; sincronizarla hace durable el rename (los datos
    // ya se sincronizaron con `file` antes del rename).
    #[cfg(unix)]
    {
        let _ = file;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        match std::fs::File::open(parent)?.sync_all() {
            // Algunos filesystems no sincronizan carpetas (EINVAL): no hay nada más que hacer.
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::InvalidInput | std::io::ErrorKind::Unsupported
                ) =>
            {
                Ok(())
            }
            other => other,
        }
    }
    // Windows: `FlushFileBuffers` sobre el handle de escritura que ya teníamos (apunta al archivo
    // renombrado). En NTFS confirma el journal del volumen hasta este punto, rename incluido.
    // No se reabre `path`: un antivirus que lo escanea sin compartir escritura haría fallar la
    // apertura con un error espurio aunque el reemplazo ya ocurrió.
    #[cfg(not(unix))]
    {
        let _ = path;
        file.sync_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escribe_contenido_y_no_deja_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_atomic(&path, "{\"version\":3}").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"version\":3}");
        assert!(
            !dir.path().join("settings.json.tmp").exists(),
            "el .tmp no debe quedar tras una escritura exitosa"
        );
    }

    #[test]
    fn sobrescribe_un_archivo_existente() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        std::fs::write(&path, b"viejo").unwrap();
        write_atomic(&path, "nuevo").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "nuevo");
        assert!(!dir.path().join("workspace.json.tmp").exists());
    }

    #[test]
    fn crea_el_directorio_padre_antes_de_escribir() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config").join("favorites.json");
        write_atomic(&path, "{}").unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{}");
    }

    #[test]
    fn si_falla_limpia_el_tmp() {
        let dir = tempfile::tempdir().unwrap();
        // Un archivo ocupa el lugar del directorio padre: no debe quedar un `.tmp`.
        let parent = dir.path().join("archivo");
        std::fs::write(&parent, b"bloqueo").unwrap();
        let path = parent.join("x.json");
        let r = write_atomic(&path, "contenido");
        assert!(r.is_err());
        assert!(!path.exists());
        assert!(!parent.join("x.json.tmp").exists());
    }

    /// Error del sistema que deja un antivirus que tiene abierto el archivo sin compartirlo.
    #[cfg(windows)]
    fn sharing_violation() -> std::io::Error {
        std::io::Error::from_raw_os_error(32)
    }

    #[cfg(windows)]
    #[test]
    fn antivirus_que_retiene_el_archivo_recien_reemplazado_no_da_error_espurio() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("journal.json");
        std::fs::write(&path, b"viejo").unwrap();
        // Justo después del reemplazo otro proceso abre el archivo compartiendo sólo lectura,
        // como hace un antivirus al escanear el archivo nuevo.
        let mut scanner = None;
        let result = write_atomic_with(&path, "nuevo", RetryPolicy::Wait, &mut |from, to| {
            std::fs::rename(from, to)?;
            scanner = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1) // FILE_SHARE_READ
                .open(to)
                .ok();
            Ok(())
        });
        drop(scanner);
        assert!(result.is_ok(), "el reemplazo ya ocurrió: {result:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "nuevo");
        assert!(!dir.path().join("journal.json.tmp").exists());
    }

    #[cfg(windows)]
    #[test]
    fn rename_bloqueado_un_momento_se_reintenta() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"viejo").unwrap();
        let mut attempts = 0;
        write_atomic_with(&path, "nuevo", RetryPolicy::Wait, &mut |from, to| {
            attempts += 1;
            if attempts <= 2 {
                return Err(sharing_violation());
            }
            std::fs::rename(from, to)
        })
        .expect("el bloqueo pasajero se reintenta");
        assert_eq!(attempts, 3);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "nuevo");
        assert!(!dir.path().join("settings.json.tmp").exists());
    }

    #[cfg(windows)]
    #[test]
    fn rename_bloqueado_siempre_falla_acotado_y_limpia_el_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"viejo").unwrap();
        let mut attempts = 0;
        let error = write_atomic_with(&path, "nuevo", RetryPolicy::Wait, &mut |_, _| {
            attempts += 1;
            Err(sharing_violation())
        })
        .unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32));
        assert_eq!(
            attempts,
            RENAME_RETRY_DELAYS_MS.len() + 1,
            "reintentos acotados"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "viejo");
        assert!(!dir.path().join("settings.json.tmp").exists());
    }

    #[cfg(windows)]
    #[test]
    fn sin_espera_un_bloqueo_falla_al_primer_intento_y_limpia_el_tmp() {
        // Variante para el hilo de UI: nunca duerme esperando a un antivirus.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("journal.json");
        std::fs::write(&path, b"viejo").unwrap();
        let mut attempts = 0;
        let error = write_atomic_with(&path, "nuevo", RetryPolicy::NoWait, &mut |_, _| {
            attempts += 1;
            Err(sharing_violation())
        })
        .unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32));
        assert_eq!(attempts, 1, "sin reintentos ni esperas");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "viejo");
        assert!(!dir.path().join("journal.json.tmp").exists());
    }

    #[test]
    fn error_no_transitorio_no_se_reintenta() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut attempts = 0;
        let result = write_atomic_with(&path, "nuevo", RetryPolicy::Wait, &mut |_, _| {
            attempts += 1;
            Err(std::io::Error::from(std::io::ErrorKind::NotFound))
        });
        assert!(result.is_err());
        assert_eq!(attempts, 1);
        assert!(!dir.path().join("settings.json.tmp").exists());
    }
}
