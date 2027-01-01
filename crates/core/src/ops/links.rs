// Naygo — enlaces (symlinks y junctions) al copiar y mover: qué hacer con ellos y a dónde apuntan.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Un enlace ANIDADO en lo que se copia no se sigue solo: la UI pregunta si se recrea, se omite o se
//! copia su contenido. Aquí vive la decisión que viaja con el plan ([`LinkPlan`]) y el cálculo de a
//! dónde debe apuntar un enlace recreado ([`target_for_copy`]). Crear el enlace en disco es cosa de
//! [`super::NoReplaceRename::recreate_link`], que `platform` implementa en Windows.

use super::plan::path_starts_with_ci;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Component, Path, PathBuf};

/// Qué hace el motor con los enlaces anidados de una copia. «Copiar su contenido» no está aquí: ese
/// plan ya trae los archivos reales (ver [`super::spawn_plan_following_links`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkMode {
    /// Nadie decidió (planes de otros asistentes y journals previos): un enlace a archivo se copia
    /// por contenido y uno a carpeta falla con [`super::LINK_NOT_COPIED_FAILURE`].
    #[default]
    Unasked,
    /// Crear en el destino un enlace equivalente. Es lo que hace siempre Mover entre unidades.
    Recreate,
    /// No copiarlos: cada uno queda omitido con [`super::LINK_SKIPPED`].
    Skip,
}

/// Lo que el plan sabe de sus enlaces.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LinkPlan {
    #[serde(default)]
    pub mode: LinkMode,
    /// Pares (origen seleccionado, destino final): un enlace que apunta dentro de lo copiado se
    /// recrea apuntando a la copia.
    #[serde(default)]
    pub roots: Vec<(PathBuf, PathBuf)>,
    /// Enlaces anidados encontrados al planificar una copia. Sólo sirven para preguntar.
    #[serde(skip)]
    pub found: Vec<PathBuf>,
}

impl LinkPlan {
    /// ¿`path` es uno de los orígenes que eligió el usuario? Un enlace elegido se copia por contenido.
    pub(super) fn is_selected(&self, path: &Path) -> bool {
        self.roots.iter().any(|(source, _)| source == path)
    }
}

/// A dónde debe apuntar la copia de `link`:
/// - dentro de lo que se copia → al lugar equivalente de la copia (un enlace relativo que no sale de
///   su propio origen queda tal cual: ya apunta bien);
/// - fuera → al mismo lugar que el original, con ruta absoluta.
pub(super) fn target_for_copy(link: &Path, roots: &[(PathBuf, PathBuf)]) -> io::Result<PathBuf> {
    let raw = std::fs::read_link(link)?;
    let plain = strip_verbatim(&raw);
    if is_volume_guid(&plain) {
        // Punto de montaje de un volumen: no es un enlace a una carpeta. ERROR_NOT_SUPPORTED, para que
        // el motivo salga en el idioma de Windows.
        return Err(io::Error::from_raw_os_error(50));
    }
    if plain.is_absolute() {
        // Sin resolver los `..`, `origen\..\otra` parecería estar dentro del origen.
        return Ok(rebase(&normalize(&plain), roots).unwrap_or(raw));
    }
    let parent = link.parent().unwrap_or(Path::new(""));
    if !plain.has_root() {
        let own = root_of(&strip_verbatim(link), roots);
        let resolved = normalize(&strip_verbatim(parent).join(&plain));
        if own.is_some() && own == root_of(&resolved, roots) {
            return Ok(raw);
        }
    }
    // Sale de su origen. `..` se resuelve desde la carpeta real: si el origen es a su vez un enlace,
    // subir por su nombre llevaría a otro lado.
    let real_parent = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    let resolved = normalize(&strip_verbatim(&real_parent).join(&plain));
    Ok(rebase(&resolved, roots).unwrap_or(resolved))
}

/// ¿`link` sigue apuntando a lo mismo que cuando se creó su copia, que apunta a `copied`? Se mira justo
/// antes de quitar el original: otro programa pudo cambiarlo mientras se movía el resto.
pub(super) fn still_matches(link: &Path, copied: &Path, roots: &[(PathBuf, PathBuf)]) -> bool {
    let plain = |path: &Path| normalize(&strip_verbatim(path));
    target_for_copy(link, roots).is_ok_and(|now| plain(&now) == plain(copied))
}

/// Origen más específico que contiene `path`, por índice.
fn root_of(path: &Path, roots: &[(PathBuf, PathBuf)]) -> Option<usize> {
    roots
        .iter()
        .enumerate()
        .filter(|(_, (source, _))| path_starts_with_ci(path, &strip_verbatim(source)))
        .max_by_key(|(_, (source, _))| strip_verbatim(source).components().count())
        .map(|(index, _)| index)
}

fn rebase(path: &Path, roots: &[(PathBuf, PathBuf)]) -> Option<PathBuf> {
    let (source, destination) = &roots[root_of(path, roots)?];
    let inside = path
        .components()
        .skip(strip_verbatim(source).components().count());
    // `join` de una ruta vacía agregaría un separador final.
    Some(inside.fold(destination.clone(), |mut out, part| {
        out.push(part);
        out
    }))
}

/// Quita `.` y resuelve `..` sin tocar el disco.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// `\\?\C:\x` → `C:\x` y `\\?\UNC\srv\sh` → `\\srv\sh`, para comparar rutas escritas distinto.
fn strip_verbatim(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text))
}

fn is_volume_guid(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|text| text.trim_start_matches('\\').starts_with("Volume{"))
}

/// Crea en `to` un symlink del mismo tipo (carpeta o archivo) que `from`, apuntando a `target`.
pub fn symlink_like(from: &Path, target: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::{symlink_dir, symlink_file, FileTypeExt};
        if std::fs::symlink_metadata(from)?
            .file_type()
            .is_symlink_dir()
        {
            symlink_dir(target, to)
        } else {
            symlink_file(target, to)
        }
    }
    #[cfg(unix)]
    {
        let _ = from;
        std::os::unix::fs::symlink(target, to)
    }
}

/// Quita el enlace `path` sin tocar aquello a lo que apunta. Falla si no es un enlace.
pub(super) fn remove_link(path: &Path) -> io::Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    if !super::plan::is_link_like(&metadata) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if metadata.file_type().is_symlink_dir() {
            return std::fs::remove_dir(path);
        }
    }
    std::fs::remove_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn rebase_apunta_a_la_copia_solo_lo_que_esta_dentro_del_origen() {
        let roots = [
            (PathBuf::from(r"C:\Src"), PathBuf::from(r"D:\Copia\Src")),
            (PathBuf::from(r"C:\Src\sub"), PathBuf::from(r"E:\sub")),
        ];
        let at = |path: &str| rebase(&strip_verbatim(Path::new(path)), &roots);
        assert_eq!(at(r"C:\src\a\b"), Some(r"D:\Copia\Src\a\b".into()));
        assert_eq!(at(r"\\?\C:\Src"), Some(r"D:\Copia\Src".into()));
        // El origen más específico manda.
        assert_eq!(at(r"C:\Src\sub\x"), Some(r"E:\sub\x".into()));
        // Un nombre que sólo empieza igual no está dentro.
        assert_eq!(at(r"C:\Src2\a"), None);
        assert!(is_volume_guid(&strip_verbatim(Path::new(
            r"\\?\Volume{01234567-0000-0000-0000-100000000000}\"
        ))));
    }

    #[cfg(windows)]
    #[test]
    fn un_destino_absoluto_que_sale_con_puntos_no_se_apunta_a_la_copia() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src");
        std::fs::create_dir(&source).unwrap();
        let link = source.join("enlace");
        // `symlink_dir` pide permisos; una junction guarda la ruta ya resuelta y no sirve de caso.
        let target = source.join("..").join("otra");
        if std::os::windows::fs::symlink_dir(&target, &link).is_ok() {
            let roots = [(source.clone(), dir.path().join("dest"))];
            // Windows puede guardar el destino ya sin los puntos.
            let result = normalize(&target_for_copy(&link, &roots).unwrap());
            assert_eq!(result, dir.path().join("otra"));
        }
        let roots = [(PathBuf::from(r"C:\Src"), PathBuf::from(r"D:\Src"))];
        assert_eq!(
            rebase(&normalize(Path::new(r"C:\Src\..\otra")), &roots),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn un_destino_absoluto_que_sale_con_puntos_no_se_apunta_a_la_copia() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src");
        std::fs::create_dir(&source).unwrap();
        let link = source.join("enlace");
        let target = source.join("..").join("otra");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let roots = [(source, dir.path().join("dest"))];
        assert_eq!(target_for_copy(&link, &roots).unwrap(), target);
    }

    #[test]
    fn normalizar_resuelve_los_puntos_sin_tocar_el_disco() {
        assert_eq!(normalize(Path::new("a/./b/../c")), Path::new("a/c"));
    }

    #[test]
    fn quitar_un_enlace_no_toca_lo_enlazado_ni_borra_una_carpeta_de_verdad() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        assert!(remove_link(&real).is_err());
        assert!(real.is_dir());
        std::fs::write(real.join("f.txt"), b"x").unwrap();
        let link = dir.path().join("enlace");
        if !super::super::make_junction(&link, &real) {
            return;
        }
        remove_link(&link).unwrap();
        assert!(std::fs::symlink_metadata(&link).is_err());
        assert_eq!(std::fs::read(real.join("f.txt")).unwrap(), b"x");
    }
}
