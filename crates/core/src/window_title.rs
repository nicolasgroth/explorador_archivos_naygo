// Naygo — composición del título de la ventana principal (modo, carpeta y porcentaje global).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Lógica pura del título de la ventana: no conoce Slint ni Windows. Trabaja sobre el texto de
//! la ruta (no sobre `Path`) para comportarse igual en cualquier sistema: las rutas de Windows
//! (`D:\`, `\\servidor\recurso`, `\\?\…`) se reconocen aunque el código corra en Linux.

use crate::config::WindowTitleMode;

/// Nombre de la app tal como aparece en el título.
pub const APP_NAME: &str = "Naygo";

/// Separador entre el porcentaje global y el resto del título: «8 % · Documentos — Naygo».
const PERCENT_SEPARATOR: &str = " · ";

fn is_separator(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Prefijo `\\?\UNC\` comparado sin distinguir mayúsculas (Windows acepta `unc`).
fn strip_verbatim_unc(path: &str) -> Option<&str> {
    let head = path.get(..8)?;
    head.eq_ignore_ascii_case(r"\\?\UNC\").then(|| &path[8..])
}

/// Ruta para mostrar: quita el prefijo de ruta extendida `\\?\` (y convierte `\\?\UNC\s\r` en
/// `\\s\r`). El resto se deja tal cual: es solo presentación, nunca se usa para operar.
pub fn display_path(path: &str) -> String {
    if let Some(rest) = strip_verbatim_unc(path) {
        return format!(r"\\{rest}");
    }
    match path.strip_prefix(r"\\?\") {
        Some(rest) => rest.to_string(),
        None => path.to_string(),
    }
}

/// `true` si `text` es una unidad sola: «D:».
fn is_drive(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(letter), Some(':'), None) if letter.is_ascii_alphabetic()
    )
}

/// Nombre visible de la carpeta `path` para el modo «Carpeta — Naygo». La raíz de una unidad se
/// muestra como «D:\»; la raíz de un recurso de red, como `\\servidor\recurso`; cualquier otra
/// carpeta, por su último componente. El prefijo `\\?\` se ignora. Vacío si la ruta está vacía.
pub fn folder_label(path: &str) -> String {
    let path = display_path(path);
    // UNC: \\servidor\recurso[\resto]. Los dos primeros componentes forman la raíz.
    if let Some(body) = path.strip_prefix(r"\\").or_else(|| path.strip_prefix("//")) {
        let parts: Vec<&str> = body.split(is_separator).filter(|p| !p.is_empty()).collect();
        return match parts.as_slice() {
            [] => r"\\".to_string(),
            [server] => format!(r"\\{server}"),
            [server, share] => format!(r"\\{server}\{share}"),
            [.., last] => (*last).to_string(),
        };
    }
    let trimmed = path.trim_end_matches(is_separator);
    if is_drive(trimmed) {
        return format!(r"{trimmed}\");
    }
    if trimmed.is_empty() {
        // Raíz Unix («/») o ruta vacía: se muestra tal cual.
        return path;
    }
    match trimmed.rfind(is_separator) {
        Some(index) => trimmed[index + 1..].to_string(),
        None => trimmed.to_string(),
    }
}

/// Título completo de la ventana. `active_dir` es la carpeta del panel Files activo (`None` si
/// el panel activo no es de archivos: entonces el título cae a «Naygo» en todos los modos).
/// `percent` es el porcentaje global de las operaciones en curso: si hay uno, va delante en
/// todos los modos («8 % · Documentos — Naygo»).
pub fn compose(mode: WindowTitleMode, active_dir: Option<&str>, percent: Option<u8>) -> String {
    let base = match (mode, active_dir) {
        (WindowTitleMode::AppOnly, _) | (_, None) => APP_NAME.to_string(),
        (WindowTitleMode::AppAndPath, Some(path)) => {
            format!("{APP_NAME} — {}", display_path(path))
        }
        (WindowTitleMode::PathOnly, Some(path)) => display_path(path),
        (WindowTitleMode::FolderAndApp, Some(path)) => {
            let folder = folder_label(path);
            if folder.is_empty() {
                APP_NAME.to_string()
            } else {
                format!("{folder} — {APP_NAME}")
            }
        }
    };
    match percent {
        Some(percent) => format!("{percent} %{PERCENT_SEPARATOR}{base}"),
        None => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carpeta_normal_muestra_su_nombre() {
        assert_eq!(folder_label(r"C:\Users\nico\Documentos"), "Documentos");
        assert_eq!(folder_label(r"C:\Users\nico\Documentos\"), "Documentos");
        assert_eq!(folder_label("/home/nico/docs"), "docs");
    }

    #[test]
    fn raiz_de_unidad_se_muestra_con_barra() {
        assert_eq!(folder_label(r"D:\"), r"D:\");
        assert_eq!(folder_label("D:"), r"D:\");
        assert_eq!(folder_label("d:/"), r"d:\");
    }

    #[test]
    fn raiz_unc_es_el_recurso_y_subcarpeta_su_nombre() {
        assert_eq!(folder_label(r"\\nas\fotos"), r"\\nas\fotos");
        assert_eq!(folder_label(r"\\nas\fotos\"), r"\\nas\fotos");
        assert_eq!(folder_label(r"\\nas\fotos\2026\viaje"), "viaje");
        assert_eq!(folder_label(r"\\nas"), r"\\nas");
    }

    #[test]
    fn prefijo_extendido_se_quita() {
        assert_eq!(folder_label(r"\\?\D:\"), r"D:\");
        assert_eq!(folder_label(r"\\?\D:\largo\carpeta"), "carpeta");
        assert_eq!(folder_label(r"\\?\UNC\nas\fotos"), r"\\nas\fotos");
        assert_eq!(folder_label(r"\\?\unc\nas\fotos\x"), "x");
        assert_eq!(display_path(r"\\?\D:\largo"), r"D:\largo");
        assert_eq!(display_path(r"\\?\UNC\nas\fotos\x"), r"\\nas\fotos\x");
        assert_eq!(display_path(r"C:\normal"), r"C:\normal");
    }

    #[test]
    fn raiz_unix_y_vacio() {
        assert_eq!(folder_label("/"), "/");
        assert_eq!(folder_label(""), "");
    }

    #[test]
    fn todos_los_modos_sin_porcentaje() {
        let dir = Some(r"C:\Users\nico\Documentos");
        assert_eq!(compose(WindowTitleMode::AppOnly, dir, None), "Naygo");
        assert_eq!(
            compose(WindowTitleMode::AppAndPath, dir, None),
            r"Naygo — C:\Users\nico\Documentos"
        );
        assert_eq!(
            compose(WindowTitleMode::PathOnly, dir, None),
            r"C:\Users\nico\Documentos"
        );
        assert_eq!(
            compose(WindowTitleMode::FolderAndApp, dir, None),
            "Documentos — Naygo"
        );
    }

    #[test]
    fn todos_los_modos_con_porcentaje() {
        let dir = Some(r"C:\Users\nico\Documentos");
        assert_eq!(
            compose(WindowTitleMode::AppOnly, dir, Some(8)),
            "8 % · Naygo"
        );
        assert_eq!(
            compose(WindowTitleMode::AppAndPath, dir, Some(8)),
            r"8 % · Naygo — C:\Users\nico\Documentos"
        );
        assert_eq!(
            compose(WindowTitleMode::PathOnly, dir, Some(100)),
            r"100 % · C:\Users\nico\Documentos"
        );
        assert_eq!(
            compose(WindowTitleMode::FolderAndApp, dir, Some(0)),
            "0 % · Documentos — Naygo"
        );
    }

    #[test]
    fn modos_con_raiz_unc_y_prefijo() {
        assert_eq!(
            compose(WindowTitleMode::FolderAndApp, Some(r"D:\"), None),
            r"D:\ — Naygo"
        );
        assert_eq!(
            compose(
                WindowTitleMode::FolderAndApp,
                Some(r"\\nas\fotos"),
                Some(42)
            ),
            r"42 % · \\nas\fotos — Naygo"
        );
        assert_eq!(
            compose(WindowTitleMode::PathOnly, Some(r"\\?\D:\largo"), None),
            r"D:\largo"
        );
        assert_eq!(
            compose(
                WindowTitleMode::AppAndPath,
                Some(r"\\?\UNC\nas\fotos"),
                None
            ),
            r"Naygo — \\nas\fotos"
        );
    }

    #[test]
    fn sin_panel_de_archivos_cae_a_naygo_en_todos_los_modos() {
        for mode in [
            WindowTitleMode::AppOnly,
            WindowTitleMode::AppAndPath,
            WindowTitleMode::PathOnly,
            WindowTitleMode::FolderAndApp,
        ] {
            assert_eq!(compose(mode, None, None), "Naygo");
            assert_eq!(compose(mode, None, Some(5)), "5 % · Naygo");
        }
        assert_eq!(
            compose(WindowTitleMode::FolderAndApp, Some(""), None),
            "Naygo"
        );
    }
}
