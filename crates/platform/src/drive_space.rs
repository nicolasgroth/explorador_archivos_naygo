// Naygo — espacio libre/total de una unidad, aislado por plataforma.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! `read_space` consulta el espacio TOTAL y LIBRE del volumen que contiene una ruta.
//! Puede tardar en discos de red/ópticos, así que se llama DESDE un worker (nunca en
//! el hilo de UI). Tolerante: `None` si la unidad no responde. El cálculo de % usado
//! vive en `naygo_core::disk::DiskUsage`.

use std::path::Path;

/// Devuelve `(total_bytes, free_bytes)` de la unidad que contiene `root`, o `None`
/// si la consulta falla (unidad caída, óptico vacío, ruta inválida).
#[cfg(windows)]
pub fn read_space(root: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let root_w: Vec<u16> = root
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free_to_caller: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    // SAFETY: PCWSTR a cadena NUL-terminada; los out-params son punteros a u64
    // válidos en la pila que la API rellena durante la llamada.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(root_w.as_ptr()),
            Some(&mut free_to_caller as *mut u64),
            Some(&mut total as *mut u64),
            Some(&mut total_free as *mut u64),
        )
    };
    match ok {
        Ok(()) => Some((total, total_free)),
        Err(_) => None,
    }
}

/// Linux: statvfs consulta directamente el sistema de archivos de la ruta dada.
/// Recibe la carpeta actual del panel, no la raíz `/`, para funcionar también en
/// volúmenes montados. Se ejecuta en el worker del footer; una ruta desmontada o
/// inaccesible devuelve `None` y no afecta la navegación.
#[cfg(target_os = "linux")]
pub fn read_space(root: &Path) -> Option<(u64, u64)> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};

    let path = CString::new(root.as_os_str().as_bytes()).ok()?;
    // SAFETY: `path` es NUL-terminada y `stats` apunta a memoria válida para que
    // statvfs escriba el resultado durante la llamada.
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    let result = unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    // SAFETY: statvfs devolvió 0, por lo que inicializó la estructura de salida.
    let stats = unsafe { stats.assume_init() };
    let block_size = if stats.f_frsize == 0 {
        c_ulong_to_u64(stats.f_bsize)
    } else {
        c_ulong_to_u64(stats.f_frsize)
    };
    let total = c_ulong_to_u64(stats.f_blocks).checked_mul(block_size)?;
    // bavail excluye los bloques reservados que no están disponibles para el usuario.
    let available = c_ulong_to_u64(stats.f_bavail).checked_mul(block_size)?;
    Some((total, available.min(total)))
}

/// `c_ulong` mide 32 o 64 bits según la ABI Unix; ambos caben en u64.
#[cfg(target_os = "linux")]
#[allow(clippy::unnecessary_cast)]
fn c_ulong_to_u64(value: libc::c_ulong) -> u64 {
    value as u64
}

/// Etiqueta y sistema de archivos de un volumen. Vacíos si Windows no los informa.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VolumeInfo {
    pub label: String,
    pub file_system: String,
}

/// Lee la etiqueta y el sistema de archivos de la unidad `root` (`C:\\`). `None` si la unidad no
/// responde. Como `read_space`, se llama siempre desde un worker.
#[cfg(windows)]
pub fn read_volume(root: &Path) -> Option<VolumeInfo> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetVolumeInformationW;

    let root_w: Vec<u16> = root
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // MAX_PATH + 1 es el máximo documentado para ambos nombres.
    let mut label = [0u16; 261];
    let mut file_system = [0u16; 261];
    // SAFETY: PCWSTR a cadena NUL-terminada viva durante la llamada; los buffers son propios y
    // la API recibe su largo real.
    unsafe {
        GetVolumeInformationW(
            PCWSTR(root_w.as_ptr()),
            Some(&mut label),
            None,
            None,
            None,
            Some(&mut file_system),
        )
    }
    .ok()?;
    let text = |buffer: &[u16]| {
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end])
    };
    Some(VolumeInfo {
        label: text(&label),
        file_system: text(&file_system),
    })
}

/// Stub: fuera de Windows no hay etiqueta de volumen por letra de unidad.
#[cfg(not(windows))]
pub fn read_volume(_root: &Path) -> Option<VolumeInfo> {
    None
}

/// Evita que Windows abra un diálogo («inserte un disco») cuando el hilo actual consulta una
/// lectora vacía. Afecta solo a este hilo: llamarla al empezar el worker.
pub fn silence_drive_dialogs() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Diagnostics::Debug::{
            SetThreadErrorMode, SEM_FAILCRITICALERRORS,
        };
        // SAFETY: sin punteros; solo cambia el modo de error del hilo actual.
        let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
    }
}

/// Stub para plataformas sin consulta de espacio implementada.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn read_space(_root: &Path) -> Option<(u64, u64)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // Smoke test manual: consulta el espacio real de C:\. Queda `#[ignore]` para no
    // depender del entorno en CI. Correr con:
    //   cargo test -p naygo-platform read_space_smoke -- --ignored --test-threads=1 --nocapture
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn read_space_smoke() {
        let res = read_space(Path::new("C:\\"));
        let (total, free) = res.expect("read_space devolvió None para C:\\");
        println!("read_space(C:\\) = total {total} bytes, free {free} bytes");
        assert!(total > 0, "el total debe ser > 0");
        assert!(free <= total, "el libre no puede superar el total");
    }

    // La unidad del sistema existe en cualquier Windows y siempre tiene sistema de archivos.
    #[cfg(windows)]
    #[test]
    fn read_volume_lee_la_unidad_del_sistema() {
        let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let info = read_volume(Path::new(&format!("{system}\\"))).expect("volumen del sistema");
        assert!(!info.file_system.is_empty());
        assert!(!info.label.contains('\0'));
    }

    #[cfg(windows)]
    #[test]
    fn read_volume_de_ruta_invalida_es_none() {
        assert_eq!(read_volume(Path::new("no-es-una-unidad")), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn read_space_linux_informa_espacio_del_volumen() {
        let (total, available) = read_space(Path::new("/")).expect("statvfs de / debe responder");
        assert!(total > 0, "el total debe ser > 0");
        assert!(
            available <= total,
            "el disponible no puede superar el total"
        );
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    #[test]
    fn stub_plataforma_no_implementada_no_informa_espacio() {
        assert_eq!(read_space(Path::new("/")), None);
    }
}
