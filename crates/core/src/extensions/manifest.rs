// Naygo — manifiesto de una extensión: qué declara y qué se acepta.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Todos los campos son obligatorios y uno desconocido se rechaza. `BadManifest` nombra el campo.

use super::json::Fields;
use super::package::PackageError::{self, BadManifest};
use super::text::{excerpt, is_clean_line};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Permission {
    SelectedFile,
    NetworkConnections,
}

/// Cuándo puede correr.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Runs {
    Visible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Author {
    pub name: String,
    /// Se muestra como texto; puede ir vacía.
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ViewerDecl {
    pub id: String,
    /// Tipos de archivo, en minúscula y sin punto.
    pub extensions: Vec<String>,
    pub max_file_mb: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Privacy {
    pub collects_statistics: bool,
    pub servers: Vec<String>,
    pub statement: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Manifest {
    pub schema: u32,
    pub api: u32,
    pub id: String,
    pub version: Version,
    pub name: String,
    pub author: Author,
    pub license: String,
    pub permissions: Vec<Permission>,
    pub runs: Runs,
    pub viewers: Vec<ViewerDecl>,
    pub panels: Vec<Value>,
    pub privacy: Privacy,
}

impl Version {
    /// Exactamente `mayor.menor.parche`, sin signos ni ceros a la izquierda.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            let plain =
                part.bytes().all(|c| c.is_ascii_digit()) && (part == "0" || !part.starts_with('0'));
            part.parse().ok().filter(|_| plain)
        });
        let version = Self {
            major: parts.next()??,
            minor: parts.next()??,
            patch: parts.next()??,
        };
        parts.next().is_none().then_some(version)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl Serialize for Version {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

pub fn parse(json: &[u8]) -> Result<Manifest, PackageError> {
    let mut root = Fields::parse(json).ok_or(BadManifest("json"))?;
    // Primero: un formato más nuevo puede cambiar todo lo demás.
    let schema = format_version(&mut root, "schema", PackageError::NewerSchema)?;
    let api = format_version(&mut root, "api", PackageError::NewerApi)?;

    let id: String = take(&mut root, "id")?;
    check(is_id(&id), "id")?;
    let version: String = take(&mut root, "version")?;
    let version = Version::parse(&version).ok_or(BadManifest("version"))?;
    let name = line(&mut root, "name", 1, 60)?;

    let mut author = section(&mut root, "author")?;
    let author_name = line(&mut author, "author.name", 1, 60)?;
    let url = line(&mut author, "author.url", 0, 200)?;
    check(author.is_empty(), "author")?;

    let license = line(&mut root, "license", 1, 60)?;
    let permissions = permissions(&mut root)?;
    let runs: String = take(&mut root, "runs")?;
    if runs != "visible" {
        return Err(PackageError::Unsupported("runs"));
    }
    let panels: Vec<Value> = take(&mut root, "panels")?;
    if !panels.is_empty() {
        return Err(PackageError::Unsupported("panels"));
    }
    let viewers = viewers(&mut root)?;
    check(
        permissions.contains(&Permission::SelectedFile),
        "permissions",
    )?;

    let mut privacy = section(&mut root, "privacy")?;
    let collects_statistics = take(&mut privacy, "privacy.collects_statistics")?;
    let servers: Vec<String> = take(&mut privacy, "privacy.servers")?;
    // Ningún permiso da acceso a internet.
    check(servers.is_empty(), "privacy.servers")?;
    let statement = line(&mut privacy, "privacy.statement", 1, 400)?;
    check(privacy.is_empty(), "privacy")?;

    check(root.is_empty(), "manifest")?;
    Ok(Manifest {
        schema,
        api,
        id,
        version,
        name,
        author: Author {
            name: author_name,
            url,
        },
        license,
        permissions,
        runs: Runs::Visible,
        viewers,
        panels,
        privacy: Privacy {
            collects_statistics,
            servers,
            statement,
        },
    })
}

fn check(valid: bool, field: &'static str) -> Result<(), PackageError> {
    valid.then_some(()).ok_or(BadManifest(field))
}

/// `path` es el nombre que llevará el error; su última parte es la clave del campo.
fn take<T: DeserializeOwned>(fields: &mut Fields, path: &'static str) -> Result<T, PackageError> {
    let key = path.rsplit('.').next().unwrap_or(path);
    fields.take(key).ok_or(BadManifest(path))
}

fn section(fields: &mut Fields, path: &'static str) -> Result<Fields, PackageError> {
    Fields::new(take(fields, path)?).ok_or(BadManifest(path))
}

fn format_version(
    fields: &mut Fields,
    path: &'static str,
    newer: PackageError,
) -> Result<u32, PackageError> {
    match take::<u64>(fields, path)? {
        0 => Err(BadManifest(path)),
        1 => Ok(1),
        _ => Err(newer),
    }
}

fn line(
    fields: &mut Fields,
    path: &'static str,
    min: usize,
    max: usize,
) -> Result<String, PackageError> {
    let text: String = take(fields, path)?;
    // Un texto hecho solo de espacios o caracteres invisibles se vería vacío en la ficha.
    let visible = text.trim() == text && text.chars().any(char::is_alphanumeric);
    let valid = if text.is_empty() {
        min == 0
    } else {
        visible && text.chars().count() <= max && is_clean_line(&text)
    };
    check(valid, path)?;
    Ok(text)
}

/// `^[a-z0-9]+(\.[a-z0-9-]+)+$`, hasta 64. Nombra un archivo, así que tampoco puede partir con un
/// nombre reservado de Windows (`nul.algo`).
pub(super) fn is_id(id: &str) -> bool {
    let mut parts = id.split('.');
    let first = parts.next().unwrap_or_default();
    id.len() <= 64
        && id.contains('.')
        && is_word(first, "")
        && parts.all(|part| is_word(part, "-"))
        && !crate::task_space::reserved_name(id)
}

/// Uno o más de `[a-z0-9]` o de los caracteres de `extra`.
fn is_word(text: &str, extra: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| matches!(c, 'a'..='z' | '0'..='9') || extra.contains(c))
}

fn permissions(root: &mut Fields) -> Result<Vec<Permission>, PackageError> {
    let names: Vec<String> = take(root, "permissions")?;
    let mut permissions = Vec::new();
    for name in names {
        let permission = match name.as_str() {
            "selected-file" => Permission::SelectedFile,
            "network-connections" => {
                return Err(PackageError::Unsupported("network-connections"));
            }
            _ => return Err(PackageError::UnknownPermission(excerpt(&name))),
        };
        check(!permissions.contains(&permission), "permissions")?;
        permissions.push(permission);
    }
    Ok(permissions)
}

fn viewers(root: &mut Fields) -> Result<Vec<ViewerDecl>, PackageError> {
    let declared: Vec<Value> = take(root, "viewers")?;
    check((1..=8).contains(&declared.len()), "viewers")?;
    let mut viewers: Vec<ViewerDecl> = Vec::new();
    for value in declared {
        let mut fields = Fields::new(value).ok_or(BadManifest("viewers"))?;
        let id: String = take(&mut fields, "viewers.id")?;
        let repeated = viewers.iter().any(|viewer| viewer.id == id);
        check(
            is_word(&id, "-") && id.len() <= 32 && !repeated,
            "viewers.id",
        )?;

        let extensions: Vec<String> = take(&mut fields, "viewers.extensions")?;
        let valid = (1..=16).contains(&extensions.len())
            && extensions.iter().enumerate().all(|(at, kind)| {
                let taken = extensions[..at].contains(kind)
                    || viewers
                        .iter()
                        .any(|viewer| viewer.extensions.contains(kind));
                is_word(kind, "") && kind.len() <= 16 && !taken
            });
        check(valid, "viewers.extensions")?;

        let max_file_mb = take(&mut fields, "viewers.max_file_mb")?;
        check((1..=64).contains(&max_file_mb), "viewers.max_file_mb")?;
        check(fields.is_empty(), "viewers")?;
        viewers.push(ViewerDecl {
            id,
            extensions,
            max_file_mb,
        });
    }
    Ok(viewers)
}

#[cfg(test)]
pub(super) mod tests;
