// Naygo — errores tipados de los paquetes (idiomas, temas, íconos y configuración).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Un fallo de paquete viaja como código más sus datos: quien trabaja en segundo plano no conoce
//! el idioma activo. La UI lo traduce con [`PackError::key`] y [`PackError::params`]; el
//! `Display` es solo para el log (clave y datos, sin traducir).

use std::fmt;

/// Motivo por el que no se pudo importar, exportar o guardar un paquete. `error` lleva el detalle
/// técnico (E/S, zip o JSON) tal como lo entregó su origen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackError {
    /// No se pudo guardar un tema del usuario.
    SaveTheme { error: String },
    /// No se pudo eliminar un tema del usuario.
    DeleteTheme { error: String },
    /// No se pudo crear el archivo de salida.
    CreateZip { error: String },
    /// Falló la escritura o el cierre del archivo de salida.
    WriteZip { error: String },
    /// No se pudo abrir el paquete elegido.
    OpenZip { error: String },
    /// El archivo elegido no es un zip o está dañado.
    InvalidZip { error: String },
    /// Un elemento del paquete no se pudo leer.
    ReadEntry { name: String, error: String },
    /// Un elemento intenta salir de la carpeta de destino.
    SuspiciousPath { name: String },
    /// Un elemento no corresponde a ningún tipo de paquete conocido.
    UnknownEntry { name: String },
    /// Un ícono del paquete no es un PNG.
    InvalidPng { name: String },
    /// Un archivo del paquete no es JSON válido.
    InvalidJson { name: String, error: String },
    /// No se pudo crear una carpeta de destino.
    CreateFolder { path: String, error: String },
    /// No se pudo escribir un archivo importado.
    WriteFile { path: String, error: String },
    /// El paquete no trae nada que importar.
    Empty,
    /// No existe ningún archivo que exportar.
    NothingToExport,
    /// El tema viene incluido en Naygo: no tiene archivo que exportar.
    BuiltinTheme { id: String },
    /// Falta el manifiesto de un set de íconos.
    MissingManifest,
    /// El manifiesto de un set de íconos no se entiende.
    InvalidManifest { error: String },
    /// El set de íconos usa una versión de formato desconocida.
    UnsupportedSchema { schema: String },
    /// El nombre del set de íconos no sirve como nombre de carpeta.
    InvalidName { name: String },
    /// No se pudo comprobar si ya existe un ícono con ese nombre.
    CheckIconName { error: String },
    /// Se agotaron los nombres alternativos para un ícono propio.
    TooManyIcons,
    /// No se pudo copiar el PNG elegido.
    CopyPng { error: String },
    /// Hay demasiados trabajos de paquetes en espera.
    Busy,
    /// El hilo que procesa los paquetes no arrancó o terminó.
    Unavailable,
}

impl PackError {
    /// Clave i18n del mensaje.
    pub fn key(&self) -> &'static str {
        match self {
            Self::SaveTheme { .. } => "packs.err.save_theme",
            Self::DeleteTheme { .. } => "packs.err.delete_theme",
            Self::CreateZip { .. } => "packs.err.create_zip",
            Self::WriteZip { .. } => "packs.err.write_zip",
            Self::OpenZip { .. } => "packs.err.open_zip",
            Self::InvalidZip { .. } => "packs.err.invalid_zip",
            Self::ReadEntry { .. } => "packs.err.read_entry",
            Self::SuspiciousPath { .. } => "packs.err.suspicious_path",
            Self::UnknownEntry { .. } => "packs.err.unknown_entry",
            Self::InvalidPng { .. } => "packs.err.invalid_png",
            Self::InvalidJson { .. } => "packs.err.invalid_json",
            Self::CreateFolder { .. } => "packs.err.create_folder",
            Self::WriteFile { .. } => "packs.err.write_file",
            Self::Empty => "packs.err.empty",
            Self::NothingToExport => "packs.err.nothing_to_export",
            Self::BuiltinTheme { .. } => "packs.err.builtin_theme",
            Self::MissingManifest => "packs.err.missing_manifest",
            Self::InvalidManifest { .. } => "packs.err.invalid_manifest",
            Self::UnsupportedSchema { .. } => "packs.err.unsupported_schema",
            Self::InvalidName { .. } => "packs.err.invalid_name",
            Self::CheckIconName { .. } => "packs.err.check_icon_name",
            Self::TooManyIcons => "packs.err.too_many_icons",
            Self::CopyPng { .. } => "packs.err.copy_png",
            Self::Busy => "packs.err.busy",
            Self::Unavailable => "packs.err.unavailable",
        }
    }

    /// Datos del mensaje: (marcador de la plantilla, valor).
    pub fn params(&self) -> Vec<(&'static str, &str)> {
        match self {
            Self::SaveTheme { error }
            | Self::DeleteTheme { error }
            | Self::CreateZip { error }
            | Self::WriteZip { error }
            | Self::OpenZip { error }
            | Self::InvalidZip { error }
            | Self::InvalidManifest { error }
            | Self::CheckIconName { error }
            | Self::CopyPng { error } => vec![("error", error)],
            Self::ReadEntry { name, error } | Self::InvalidJson { name, error } => {
                vec![("name", name), ("error", error)]
            }
            Self::CreateFolder { path, error } | Self::WriteFile { path, error } => {
                vec![("path", path), ("error", error)]
            }
            Self::SuspiciousPath { name }
            | Self::UnknownEntry { name }
            | Self::InvalidPng { name }
            | Self::InvalidName { name } => vec![("name", name)],
            Self::BuiltinTheme { id } => vec![("id", id)],
            Self::UnsupportedSchema { schema } => vec![("schema", schema)],
            Self::Empty
            | Self::NothingToExport
            | Self::MissingManifest
            | Self::TooManyIcons
            | Self::Busy
            | Self::Unavailable => Vec::new(),
        }
    }
}

/// Forma para el log. Los valores van escapados: el nombre de una entrada lo elige quien armó el
/// paquete y no debe poder agregar líneas al log.
impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())?;
        for (name, value) in self.params() {
            write!(f, " {name}={value:?}")?;
        }
        Ok(())
    }
}

impl std::error::Error for PackError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{fill_placeholders, Catalog};

    const LANGUAGES: [(&str, &str); 10] = [
        ("es", include_str!("i18n/es.json")),
        ("en", include_str!("i18n/en.json")),
        ("pt", include_str!("i18n/pt.json")),
        ("fr", include_str!("i18n/fr.json")),
        ("de", include_str!("i18n/de.json")),
        ("it", include_str!("i18n/it.json")),
        ("zh", include_str!("i18n/zh.json")),
        ("ja", include_str!("i18n/ja.json")),
        ("ko", include_str!("i18n/ko.json")),
        ("hi", include_str!("i18n/hi.json")),
    ];

    /// Una muestra de cada variante. El `match` sin comodín obliga a volver aquí al agregar una:
    /// el número es su posición en la lista.
    fn every_error() -> Vec<PackError> {
        let error = || "E-DETAIL".to_string();
        let name = || "N-ENTRY".to_string();
        let path = || "P-PATH".to_string();
        let all = vec![
            PackError::SaveTheme { error: error() },
            PackError::DeleteTheme { error: error() },
            PackError::CreateZip { error: error() },
            PackError::WriteZip { error: error() },
            PackError::OpenZip { error: error() },
            PackError::InvalidZip { error: error() },
            PackError::ReadEntry {
                name: name(),
                error: error(),
            },
            PackError::SuspiciousPath { name: name() },
            PackError::UnknownEntry { name: name() },
            PackError::InvalidPng { name: name() },
            PackError::InvalidJson {
                name: name(),
                error: error(),
            },
            PackError::CreateFolder {
                path: path(),
                error: error(),
            },
            PackError::WriteFile {
                path: path(),
                error: error(),
            },
            PackError::Empty,
            PackError::NothingToExport,
            PackError::BuiltinTheme { id: name() },
            PackError::MissingManifest,
            PackError::InvalidManifest { error: error() },
            PackError::UnsupportedSchema { schema: name() },
            PackError::InvalidName { name: name() },
            PackError::CheckIconName { error: error() },
            PackError::TooManyIcons,
            PackError::CopyPng { error: error() },
            PackError::Busy,
            PackError::Unavailable,
        ];
        for (position, sample) in all.iter().enumerate() {
            let expected = match sample {
                PackError::SaveTheme { .. } => 0,
                PackError::DeleteTheme { .. } => 1,
                PackError::CreateZip { .. } => 2,
                PackError::WriteZip { .. } => 3,
                PackError::OpenZip { .. } => 4,
                PackError::InvalidZip { .. } => 5,
                PackError::ReadEntry { .. } => 6,
                PackError::SuspiciousPath { .. } => 7,
                PackError::UnknownEntry { .. } => 8,
                PackError::InvalidPng { .. } => 9,
                PackError::InvalidJson { .. } => 10,
                PackError::CreateFolder { .. } => 11,
                PackError::WriteFile { .. } => 12,
                PackError::Empty => 13,
                PackError::NothingToExport => 14,
                PackError::BuiltinTheme { .. } => 15,
                PackError::MissingManifest => 16,
                PackError::InvalidManifest { .. } => 17,
                PackError::UnsupportedSchema { .. } => 18,
                PackError::InvalidName { .. } => 19,
                PackError::CheckIconName { .. } => 20,
                PackError::TooManyIcons => 21,
                PackError::CopyPng { .. } => 22,
                PackError::Busy => 23,
                PackError::Unavailable => 24,
            };
            assert_eq!(position, expected, "muestra fuera de lugar: {sample:?}");
        }
        all
    }

    #[test]
    fn cada_error_tiene_clave_y_conserva_sus_datos_en_todos_los_idiomas() {
        for (code, json) in LANGUAGES {
            // `Catalog` a secas: `I18n` taparía una clave faltante con el español.
            let catalog = Catalog::from_json(code, json);
            for error in every_error() {
                let key = error.key();
                let template = catalog
                    .get(key)
                    .unwrap_or_else(|| panic!("{code}: falta la clave {key}"));
                let params = error.params();
                assert_eq!(
                    template.matches('{').count(),
                    params.len(),
                    "{code}: marcadores de {key}"
                );
                let text = fill_placeholders(template, &params);
                assert!(!text.contains('{'), "{code}: {key} sin rellenar: {text}");
                for (name, value) in params {
                    assert!(text.contains(value), "{code}: {key} pierde {name}");
                }
            }
        }
    }

    #[test]
    fn ningun_idioma_copia_el_texto_de_otro() {
        for error in every_error() {
            let texts: std::collections::BTreeSet<String> = LANGUAGES
                .iter()
                .map(|(code, json)| {
                    let catalog = Catalog::from_json(code, json);
                    catalog.get(error.key()).unwrap_or_default().to_string()
                })
                .collect();
            assert_eq!(texts.len(), LANGUAGES.len(), "{} repetida", error.key());
        }
    }

    #[test]
    fn el_texto_del_log_lleva_clave_y_datos_en_una_sola_linea() {
        let error = PackError::ReadEntry {
            name: "a\nb".into(),
            error: "crc".into(),
        };
        assert_eq!(
            error.to_string(),
            r#"packs.err.read_entry name="a\nb" error="crc""#
        );
        assert_eq!(PackError::Busy.to_string(), "packs.err.busy");
    }
}
