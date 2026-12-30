// Naygo — tipos de archivo del menú «Nuevo archivo»: contenido inicial y nombre propuesto.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Lógica pura del menú «Nuevo archivo». `naygo-platform` lee del registro los tipos que los
//! programas instalados ofrecen para crear (claves `ShellNew`); aquí se decide cuáles sirven, con
//! qué contenido parte el archivo y qué nombre se propone. Sin I/O.

use crate::ops::NewFileContent;
use std::path::PathBuf;

/// Tipo de archivo que se puede crear desde el menú.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewFileType {
    /// Extensión en minúsculas, sin punto.
    pub ext: String,
    /// Nombre del tipo según Windows; vacío si no declara uno.
    pub type_name: String,
    pub content: NewFileContent,
}

/// Valores de una clave `ShellNew`, tal como los declara el programa instalado.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellNewValues {
    /// Declara `Handler` o `Command`: crear ese tipo abre un asistente o un programa.
    pub runs_program: bool,
    /// `FileName`: plantilla (ruta completa o nombre dentro de las carpetas de plantillas).
    pub file_name: Option<String>,
    /// `Data`: contenido literal.
    pub data: Option<Vec<u8>>,
    /// `NullFile`: archivo vacío.
    pub null_file: bool,
}

impl ShellNewValues {
    /// Contenido con el que parte el archivo, o `None` si el tipo no se ofrece: ejecuta un
    /// programa, no declara nada o su plantilla ya no existe. `resolve` ubica la plantilla.
    pub fn content(self, resolve: impl FnOnce(&str) -> Option<PathBuf>) -> Option<NewFileContent> {
        if self.runs_program {
            return None;
        }
        if let Some(template) = self.file_name.as_deref().and_then(resolve) {
            return Some(NewFileContent::Template(template));
        }
        match self.data {
            Some(data) if !data.is_empty() => Some(NewFileContent::Bytes(data)),
            _ => self.null_file.then_some(NewFileContent::Empty),
        }
    }
}

/// Extensiones con nombre propio en los catálogos de idioma, en el orden en que se muestran.
const KNOWN: [&str; 7] = ["txt", "docx", "xlsx", "pptx", "rtf", "bmp", "zip"];

/// `true` si la extensión tiene nombre traducido (`newfile.<ext>.type` y `newfile.<ext>.new`).
pub fn is_known(ext: &str) -> bool {
    KNOWN.contains(&ext)
}

/// Orden del menú: primero los conocidos, después el resto por nombre. Quita repetidos.
pub fn sort_types(types: &mut Vec<NewFileType>) {
    let rank = |ext: &str| KNOWN.iter().position(|k| *k == ext).unwrap_or(KNOWN.len());
    types.sort_by_cached_key(|t| (rank(&t.ext), t.type_name.to_lowercase(), t.ext.clone()));
    let mut seen = std::collections::HashSet::new();
    types.retain(|t| seen.insert(t.ext.clone()));
}

/// Nombre propuesto: `base.ext`, o `base (2).ext`, `base (3).ext`… si `taken` lo da por ocupado.
/// Es solo una sugerencia: al crear, el motor nunca reemplaza un archivo existente.
pub fn suggested_name(base: &str, ext: &str, taken: impl Fn(&str) -> bool) -> String {
    let first = format!("{base}.{ext}");
    if !taken(&first) {
        return first;
    }
    (2..=9999)
        .map(|n| format!("{base} ({n}).{ext}"))
        .find(|name| !taken(name))
        .unwrap_or(first)
}

/// Si el usuario borró la extensión («informe»), la repone. Si escribió otra («notas.md»), manda
/// la suya.
pub fn with_extension(name: String, ext: &str) -> String {
    if name.contains('.') {
        name
    } else {
        format!("{name}.{ext}")
    }
}

/// Largo en bytes de la parte que se deja seleccionada al pedir el nombre: todo menos la extensión.
pub fn stem_len(name: &str, ext: &str) -> usize {
    name.len()
        .checked_sub(ext.len() + 1)
        .filter(|&cut| name.is_char_boundary(cut) && name[cut..].starts_with('.'))
        .unwrap_or(name.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str) -> Option<PathBuf> {
        Some(PathBuf::from("C:/plantillas").join(name))
    }

    #[test]
    fn plantilla_manda_sobre_datos_y_vacio() {
        let values = ShellNewValues {
            file_name: Some("word.docx".into()),
            data: Some(b"x".to_vec()),
            null_file: true,
            ..Default::default()
        };
        assert_eq!(
            values.content(found),
            Some(NewFileContent::Template("C:/plantillas/word.docx".into()))
        );
    }

    #[test]
    fn plantilla_perdida_usa_lo_siguiente_o_no_se_ofrece() {
        let lost = |_: &str| None;
        let values = ShellNewValues {
            file_name: Some("word.docx".into()),
            ..Default::default()
        };
        assert_eq!(values.clone().content(lost), None);
        let with_null = ShellNewValues {
            null_file: true,
            ..values.clone()
        };
        assert_eq!(with_null.content(lost), Some(NewFileContent::Empty));
        let with_data = ShellNewValues {
            data: Some(b"{\\rtf1}".to_vec()),
            ..values
        };
        assert_eq!(
            with_data.content(lost),
            Some(NewFileContent::Bytes(b"{\\rtf1}".to_vec()))
        );
    }

    #[test]
    fn lo_que_ejecuta_un_programa_y_lo_no_declarado_quedan_fuera() {
        let shortcut = ShellNewValues {
            runs_program: true,
            null_file: true,
            ..Default::default()
        };
        assert_eq!(shortcut.content(found), None);
        assert_eq!(ShellNewValues::default().content(found), None);
    }

    #[test]
    fn orden_conocidos_primero_y_sin_repetidos() {
        let t = |ext: &str, name: &str| NewFileType {
            ext: ext.into(),
            type_name: name.into(),
            content: NewFileContent::Empty,
        };
        let mut types = vec![
            t("pub", "Publisher"),
            t("zip", "ZIP"),
            t("accdb", "access"),
            t("txt", "Texto"),
            t("txt", "Texto"),
        ];
        sort_types(&mut types);
        let exts: Vec<_> = types.iter().map(|t| t.ext.as_str()).collect();
        assert_eq!(exts, ["txt", "zip", "accdb", "pub"]);
    }

    #[test]
    fn nombre_propuesto_evita_los_ocupados() {
        assert_eq!(suggested_name("Nuevo", "txt", |_| false), "Nuevo.txt");
        let used = ["Nuevo.txt", "Nuevo (2).txt"];
        assert_eq!(
            suggested_name("Nuevo", "txt", |n| used.contains(&n)),
            "Nuevo (3).txt"
        );
    }

    #[test]
    fn extension_se_repone_solo_si_falta() {
        assert_eq!(with_extension("informe".into(), "docx"), "informe.docx");
        assert_eq!(
            with_extension("informe.docx".into(), "docx"),
            "informe.docx"
        );
        assert_eq!(with_extension("notas.md".into(), "txt"), "notas.md");
    }

    #[test]
    fn seleccion_deja_fuera_la_extension() {
        assert_eq!(stem_len("Año nuevo.txt", "txt"), "Año nuevo".len());
        assert_eq!(stem_len("sin", "txt"), 3);
        assert_eq!(stem_len("日本", "txt"), "日本".len());
    }
}
