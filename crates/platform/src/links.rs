// Naygo — enlaces de NTFS: recrear junctions y symlinks, y saber cuáles no se podrán crear.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Una junction se puede crear sin permisos especiales; un symlink exige ser administrador o tener el
//! Modo de desarrollador. Por eso la copia conserva el TIPO de cada enlace, y la UI puede avisar antes
//! de copiar cuántos quedarían fuera ([`count_uncreatable`]).

use naygo_core::cancel::CancellationToken;
use std::io;
use std::path::{Path, PathBuf};

/// Crea en `to` un enlace del mismo tipo que `from`, apuntando a `target`. Falla si `to` existe.
pub fn recreate(from: &Path, target: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemServices::{
            IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK,
        };
        match win::reparse_tag(from)? {
            IO_REPARSE_TAG_MOUNT_POINT => win::create_junction(target, to),
            IO_REPARSE_TAG_SYMLINK => naygo_core::ops::links::symlink_like(from, target, to),
            // Otros tipos (enlaces de WSL, por ejemplo) no tienen un equivalente que crear.
            _ => Err(unsupported()),
        }
    }
    #[cfg(not(windows))]
    {
        naygo_core::ops::links::symlink_like(from, target, to)
    }
}

/// ERROR_NOT_SUPPORTED: el motivo sale en el idioma de Windows.
#[cfg(windows)]
fn unsupported() -> io::Error {
    io::Error::from_raw_os_error(50)
}

/// Cuántos de estos enlaces no se podrían recrear en `dest_dir` desde esta cuenta. Hace E/S (y crea un
/// symlink de prueba en la carpeta temporal): se llama desde un worker. `None` si se canceló.
pub fn count_uncreatable(
    links: &[PathBuf],
    dest_dir: &Path,
    token: &CancellationToken,
) -> Option<usize> {
    #[cfg(windows)]
    {
        // FAT32 y exFAT, lo habitual en un pendrive, no admiten ningún tipo de enlace. Si no se pudo
        // consultar no se anticipa nada: la copia informará lo que pase.
        if win::volume_supports_links(dest_dir).is_ok_and(|supported| !supported) {
            return Some(links.len());
        }
        use windows::Win32::System::SystemServices::{
            IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK,
        };
        let mut symlinks = 0;
        let mut unsupported = 0;
        for link in links {
            // Son miles de aperturas, quizá por red: cerrar el cuadro las corta.
            if token.is_cancelled() {
                return None;
            }
            match win::reparse_tag(link) {
                Ok(IO_REPARSE_TAG_MOUNT_POINT) => {}
                Ok(IO_REPARSE_TAG_SYMLINK) => symlinks += 1,
                _ => unsupported += 1,
            }
        }
        if symlinks > 0 && !win::can_create_symlinks() {
            unsupported += symlinks;
        }
        Some(unsupported)
    }
    #[cfg(not(windows))]
    {
        let _ = (links, dest_dir, token);
        Some(0)
    }
}

#[cfg(windows)]
mod win {
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Component, Path, Prefix};
    use windows::Win32::Foundation::{GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        FileAttributeTagInfo, GetFileInformationByHandleEx, GetVolumeInformationByHandleW,
        FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES,
    };
    use windows::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;
    use windows::Win32::System::SystemServices::{
        FILE_SUPPORTS_REPARSE_POINTS, IO_REPARSE_TAG_MOUNT_POINT,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    /// Abre el enlace mismo, no aquello a lo que apunta.
    fn open_link(path: &Path, access: u32) -> io::Result<File> {
        OpenOptions::new()
            .access_mode(access)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(crate::long_path::to_verbatim(path))
    }

    pub(super) fn reparse_tag(path: &Path) -> io::Result<u32> {
        let file = open_link(path, FILE_READ_ATTRIBUTES.0)?;
        let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
        // SAFETY: el handle está abierto y `info` es del tipo y tamaño que pide esta clase.
        unsafe {
            GetFileInformationByHandleEx(
                HANDLE(file.as_raw_handle()),
                FileAttributeTagInfo,
                std::ptr::from_mut(&mut info).cast(),
                std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        }
        .map_err(crate::move_rename::windows_error_to_io)?;
        Ok(info.ReparseTag)
    }

    /// ¿El disco de `dir` admite enlaces? Se consulta por la carpeta abierta: vale igual para letras,
    /// recursos de red y volúmenes montados en una carpeta.
    pub(super) fn volume_supports_links(dir: &Path) -> io::Result<bool> {
        let folder = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(crate::long_path::to_verbatim(dir))?;
        let mut flags = 0u32;
        // SAFETY: el handle está abierto y `flags` vive durante la llamada; los nombres no se piden.
        unsafe {
            GetVolumeInformationByHandleW(
                HANDLE(folder.as_raw_handle()),
                None,
                None,
                None,
                Some(&mut flags),
                None,
            )
        }
        .map_err(crate::move_rename::windows_error_to_io)?;
        Ok(flags & FILE_SUPPORTS_REPARSE_POINTS != 0)
    }

    /// Crea y quita un symlink de prueba en la carpeta temporal: es la única respuesta fiable, porque el
    /// permiso depende de la cuenta, de la elevación y del Modo de desarrollador.
    pub(super) fn can_create_symlinks() -> bool {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let probe =
            std::env::temp_dir().join(format!("naygo-enlace-{}-{unique}", std::process::id()));
        let created = std::os::windows::fs::symlink_file("naygo-sin-destino", &probe).is_ok();
        if created {
            let _ = std::fs::remove_file(&probe);
        }
        created
    }

    /// Junction en `link` hacia `target`, que debe ser una ruta absoluta de un disco local: Windows no
    /// admite junctions a la red.
    pub(super) fn create_junction(target: &Path, link: &Path) -> io::Result<()> {
        let data = junction_data(target)?;
        std::fs::create_dir(crate::long_path::to_verbatim(link))?;
        let written = open_link(link, GENERIC_WRITE.0).and_then(|file| {
            let mut returned = 0u32;
            // SAFETY: el handle está abierto con escritura; `data` vive durante la llamada y su largo
            // es el que se informa. Esta orden no usa buffer de salida.
            unsafe {
                DeviceIoControl(
                    HANDLE(file.as_raw_handle()),
                    FSCTL_SET_REPARSE_POINT,
                    Some(data.as_ptr().cast()),
                    data.len() as u32,
                    None,
                    0,
                    Some(&mut returned),
                    None,
                )
            }
            .map_err(crate::move_rename::windows_error_to_io)
        });
        if written.is_err() {
            // La carpeta recién creada sigue vacía: no dejarla en lugar del enlace.
            let _ = std::fs::remove_dir(crate::long_path::to_verbatim(link));
        }
        written
    }

    /// `REPARSE_DATA_BUFFER` de una junction (MOUNT_POINT): encabezado, posiciones de los dos nombres y
    /// los nombres en UTF-16, cada uno terminado en NUL.
    fn junction_data(target: &Path) -> io::Result<Vec<u8>> {
        let Some(Component::Prefix(prefix)) = target.components().next() else {
            return Err(super::unsupported());
        };
        if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
            return Err(super::unsupported());
        }
        let verbatim: Vec<u16> = crate::long_path::to_verbatim(target)
            .as_os_str()
            .encode_wide()
            .collect();
        // `\\?\C:\x`: el nombre que resuelve el núcleo es `\??\C:\x` y el visible, `C:\x`.
        let visible = &verbatim[4..];
        let resolved: Vec<u16> = r"\??\"
            .encode_utf16()
            .chain(visible.iter().copied())
            .collect();
        let bytes = |text: &[u16]| text.len() * 2;
        // 8 bytes de posiciones + los dos nombres con su NUL.
        let length = 8 + bytes(&resolved) + 2 + bytes(visible) + 2;
        // El tope de Windows para todo el buffer es 16 KiB.
        if length + 8 > 16 * 1024 {
            return Err(io::ErrorKind::InvalidFilename.into());
        }
        let mut data = Vec::with_capacity(length + 8);
        data.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
        for field in [
            length,
            0, // reservado
            0,
            bytes(&resolved),
            bytes(&resolved) + 2,
            bytes(visible),
        ] {
            data.extend_from_slice(&(field as u16).to_le_bytes());
        }
        for text in [resolved.as_slice(), visible] {
            for unit in text.iter().copied().chain(Some(0)) {
                data.extend_from_slice(&unit.to_le_bytes());
            }
        }
        Ok(data)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn una_junction_se_recrea_como_junction_y_se_puede_atravesar() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::create_dir(at("real")).unwrap();
        std::fs::write(at("real").join("año.txt"), b"hola").unwrap();
        std::fs::create_dir(at("otra carpeta")).unwrap();
        win::create_junction(&at("real"), &at("primera")).unwrap();
        assert_eq!(
            std::fs::read(at("primera").join("año.txt")).unwrap(),
            b"hola"
        );

        recreate(&at("primera"), &at("otra carpeta"), &at("segunda")).unwrap();
        assert_eq!(
            win::reparse_tag(&at("segunda")).unwrap(),
            win::reparse_tag(&at("primera")).unwrap()
        );
        assert_eq!(
            std::fs::read_link(at("segunda")).unwrap(),
            at("otra carpeta")
        );
        let both = [at("primera"), at("segunda")];
        let token = CancellationToken::new();
        assert_eq!(count_uncreatable(&both, dir.path(), &token), Some(0));
        token.cancel();
        assert_eq!(count_uncreatable(&both, dir.path(), &token), None);
    }

    #[test]
    fn un_destino_ocupado_o_de_red_no_deja_nada_a_medias() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::create_dir(at("real")).unwrap();
        win::create_junction(&at("real"), &at("enlace")).unwrap();
        std::fs::create_dir(at("ocupado")).unwrap();
        let error = recreate(&at("enlace"), &at("real"), &at("ocupado")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(at("ocupado").is_dir());

        let network = Path::new(r"\\servidor\recurso");
        assert!(recreate(&at("enlace"), network, &at("red")).is_err());
        assert!(!at("red").exists());
        // Una carpeta normal no es un enlace.
        assert!(recreate(&at("real"), &at("real"), &at("nuevo")).is_err());
    }
}
