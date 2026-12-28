// Naygo — paquete .naygoext: armado y lectura.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Es un ZIP con cuatro archivos y nada más. Al leerlo, los topes se aplican antes de reservar y a
//! lo que de verdad sale al descomprimir, y la firma se verifica antes de interpretar el manifiesto.

use super::json::Fields;
use super::manifest::{self, Manifest};
use super::signature::{self, PublicKey};
use super::text::{clean_block, excerpt};
use crate::extension_wire::MODULE_MAX;
use flate2::{Crc, Decompress, FlushDecompress, Status};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Cursor, Write};

pub const PACKED_MAX: usize = 16 * 1024 * 1024;
const UNPACKED_MAX: usize = 32 * 1024 * 1024;
const MANIFEST_MAX: usize = 64 * 1024;
const LICENSE_MAX: usize = 1024 * 1024;
const SIGNATURE_MAX: usize = 4 * 1024;
// Con cada archivo bajo su tope, el total no puede pasar el del paquete.
const _: () = assert!(MODULE_MAX + MANIFEST_MAX + LICENSE_MAX + SIGNATURE_MAX <= UNPACKED_MAX);

const MANIFEST: &str = "manifest.json";
const MODULE: &str = "module.wasm";
const LICENSE: &str = "LICENSE";
const SIGNATURE: &str = "signature.json";
/// Lo que escribe el autor; `signature.json` se genera al armar.
const SOURCES: [&str; 3] = [MANIFEST, MODULE, LICENSE];

const SIGNED_PREFIX: &[u8] = b"naygo-extension-v1\0";
const ALGORITHM: &str = "ed25519";

#[derive(Debug)]
pub struct Package {
    pub manifest: Manifest,
    pub module: Vec<u8>,
    /// Ya limpio para mostrarse.
    pub license_text: String,
    pub public_key: PublicKey,
    /// Del paquete completo, tal como se leyó.
    pub sha256: [u8; 32],
}

/// Motivo del rechazo, como dato: la UI lo traduce. Los textos ajenos vienen recortados y limpios.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackageError {
    NotAPackage,
    TooBig,
    BadPath(String),
    UnexpectedFile(String),
    MissingFile(&'static str),
    /// Campo que no cumple; `json` si no se pudo leer como tal.
    BadManifest(&'static str),
    NewerSchema,
    NewerApi,
    UnknownPermission(String),
    /// Existe en el diseño, pero esta versión no lo ofrece.
    Unsupported(&'static str),
    Unsigned,
    BadSignature,
}

type Files = BTreeMap<String, Vec<u8>>;

pub fn read(bytes: &[u8]) -> Result<Package, PackageError> {
    if bytes.len() > PACKED_MAX {
        return Err(PackageError::TooBig);
    }
    let entries = zip_entries(bytes).ok_or(PackageError::NotAPackage)?;
    for (at, entry) in entries.iter().enumerate() {
        check_name(&entry.name)?;
        if entries[..at].iter().any(|other| other.name == entry.name) {
            return Err(PackageError::UnexpectedFile(entry.name.clone()));
        }
    }
    let mut files = Files::new();
    for entry in &entries {
        files.insert(entry.name.clone(), unpack(entry)?);
    }

    let signature = files.remove(SIGNATURE);
    check_sources(&files)?;
    let public_key = verify_files(&files, &signature.ok_or(PackageError::Unsigned)?)
        .ok_or(PackageError::BadSignature)?;

    Ok(Package {
        manifest: manifest::parse(&files[MANIFEST])?,
        license_text: clean_block(&String::from_utf8_lossy(&files[LICENSE])),
        module: files.remove(MODULE).unwrap_or_default(),
        public_key,
        sha256: Sha256::digest(bytes).into(),
    })
}

/// Arma y firma un paquete con `manifest.json`, `module.wasm` y `LICENSE`.
pub fn build(files: &BTreeMap<String, Vec<u8>>, seed: &[u8; 32]) -> Result<Vec<u8>, PackageError> {
    if let Some(name) = files.keys().find(|name| !SOURCES.contains(&name.as_str())) {
        return Err(PackageError::UnexpectedFile(excerpt(name)));
    }
    if files
        .iter()
        .any(|(name, content)| content.len() > max_size(name))
    {
        return Err(PackageError::TooBig);
    }
    check_sources(files)?;
    manifest::parse(&files[MANIFEST])?;
    let mut files = files.clone();
    let signature = sign_files(&files, seed).ok_or(PackageError::BadSignature)?;
    files.insert(SIGNATURE.into(), signature);
    let bytes = zip_files(&files).map_err(|_| PackageError::NotAPackage)?;
    if bytes.len() > PACKED_MAX {
        return Err(PackageError::TooBig);
    }
    Ok(bytes)
}

fn max_size(name: &str) -> usize {
    match name {
        MODULE => MODULE_MAX,
        LICENSE => LICENSE_MAX,
        MANIFEST => MANIFEST_MAX,
        _ => SIGNATURE_MAX,
    }
}

/// Están los tres, y ninguno vacío.
fn check_sources(files: &Files) -> Result<(), PackageError> {
    match SOURCES
        .into_iter()
        .find(|&name| files.get(name).is_none_or(Vec::is_empty))
    {
        Some(name) => Err(PackageError::MissingFile(name)),
        None => Ok(()),
    }
}

fn check_name(name: &str) -> Result<(), PackageError> {
    if SOURCES.contains(&name) || name == SIGNATURE {
        return Ok(());
    }
    let escapes = name.is_empty()
        || name.starts_with('/')
        || name.contains(['\\', ':'])
        || name.split('/').any(|part| matches!(part, "." | ".."));
    Err(if escapes {
        PackageError::BadPath(excerpt(name))
    } else {
        PackageError::UnexpectedFile(excerpt(name))
    })
}

/// Lo que cubre la firma: nombre, tamaño y SHA-256 de cada archivo, en orden de nombre.
fn signed_message(files: &Files) -> Vec<u8> {
    let mut message = SIGNED_PREFIX.to_vec();
    for (name, content) in files {
        message.extend((name.len() as u32).to_le_bytes());
        message.extend(name.as_bytes());
        message.extend((content.len() as u64).to_le_bytes());
        message.extend(Sha256::digest(content));
    }
    message
}

/// Contenido de `signature.json` para esos archivos.
fn sign_files(files: &Files, seed: &[u8; 32]) -> Option<Vec<u8>> {
    let (key, signature) = signature::sign(seed, &signed_message(files))?;
    let json = serde_json::json!({
        "algorithm": ALGORITHM,
        "public_key": signature::to_hex(&key),
        "signature": signature::to_hex(&signature),
    });
    Some(json.to_string().into_bytes())
}

/// Clave que firmó esos archivos, o `None` si la firma no vale.
fn verify_files(files: &Files, signature_json: &[u8]) -> Option<PublicKey> {
    let mut fields = Fields::parse(signature_json)?;
    let algorithm: String = fields.take("algorithm")?;
    let key = signature::from_hex(&fields.take::<String>("public_key")?)?;
    let signature = signature::from_hex(&fields.take::<String>("signature")?)?;
    let valid = algorithm == ALGORITHM
        && fields.is_empty()
        && signature::verify(&key, &signed_message(files), &signature);
    valid.then_some(key)
}

fn zip_files(files: &Files) -> zip::result::ZipResult<Vec<u8>> {
    // Fecha fija: el mismo contenido da siempre el mismo paquete.
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        writer.start_file(name.as_str(), options)?;
        writer.write_all(content)?;
    }
    Ok(writer.finish()?.into_inner())
}

struct ZipEntry<'a> {
    name: String,
    declared_size: usize,
    /// Opciones y método, tal como vienen en la cabecera.
    encoding: &'a [u8],
    crc: u32,
    data: &'a [u8],
}

const ENTRIES_MAX: usize = 64;

/// Recorre el directorio del ZIP sin descomprimir. Solo acepta la forma que produce `zip_files`:
/// entradas contiguas, iguales en el directorio y en su cabecera local, sin comentarios, campos
/// extra ni datos antes, entre medio o después.
///
/// No se usa `ZipArchive`: reserva según la cantidad de archivos que declara el paquete, junta los
/// nombres repetidos y, si el final no le calza, reintenta con cada posible final anterior.
fn zip_entries(bytes: &[u8]) -> Option<Vec<ZipEntry<'_>>> {
    let end_at = bytes.len().checked_sub(22)?;
    let mut end = Slice(&bytes[end_at..]);
    if end.take(8)? != b"PK\x05\x06\0\0\0\0" {
        return None;
    }
    let (count, total) = (end.u16()?, end.u16()?);
    let (directory_size, directory_at) = (end.u32()?, end.u32()?);
    if count != total
        || count > ENTRIES_MAX
        || directory_at.checked_add(directory_size)? != end_at
        || end.u16()? != 0
    {
        return None;
    }

    let mut directory = Slice(&bytes[directory_at..end_at]);
    let mut locals = Slice(&bytes[..directory_at]);
    let mut entries = Vec::new();
    for _ in 0..count {
        let start = directory_at - locals.0.len();
        if directory.take(4)? != b"PK\x01\x02" || locals.take(4)? != b"PK\x03\x04" {
            return None;
        }
        directory.take(2)?;
        // Versión, opciones, método, fecha, CRC, tamaños y largos: iguales en ambos lados.
        let header = directory.take(26)?;
        if header != locals.take(26)? {
            return None;
        }
        let mut sizes = Slice(&header[10..]);
        let crc = sizes.u32()? as u32;
        let (packed, declared_size) = (sizes.u32()?, sizes.u32()?);
        let (name_len, extra_len) = (sizes.u16()?, sizes.u16()?);
        let comment_len = directory.u16()?;
        directory.take(8)?;
        let offset = directory.u32()?;
        let name = directory.take(name_len)?;
        if extra_len != 0 || comment_len != 0 || offset != start || name != locals.take(name_len)? {
            return None;
        }
        entries.push(ZipEntry {
            name: String::from_utf8_lossy(name).into_owned(),
            declared_size,
            encoding: &header[2..6],
            crc,
            data: locals.take(packed)?,
        });
    }
    (locals.0.is_empty() && directory.0.is_empty()).then_some(entries)
}

/// Bytes que se van consumiendo, sin salirse nunca del final.
struct Slice<'a>(&'a [u8]);

impl<'a> Slice<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    fn u16(&mut self) -> Option<usize> {
        let bytes = self.take(2)?.try_into().ok()?;
        Some(u16::from_le_bytes(bytes).into())
    }

    fn u32(&mut self) -> Option<usize> {
        let bytes = self.take(4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(bytes)).ok()
    }
}

fn unpack(entry: &ZipEntry<'_>) -> Result<Vec<u8>, PackageError> {
    let max = max_size(&entry.name);
    if entry.declared_size > max {
        return Err(PackageError::TooBig);
    }
    // Sin opciones y con el método deflate, que es lo único que produce `zip_files`.
    if entry.encoding != [0, 0, 8, 0] {
        return Err(PackageError::NotAPackage);
    }
    // Un byte más que el tope, fijo por archivo: no depende de lo que declare el paquete.
    let mut content = Vec::with_capacity(max + 1);
    let mut stream = Decompress::new(false);
    let status = stream.decompress_vec(entry.data, &mut content, FlushDecompress::Finish);
    if content.len() > max {
        return Err(PackageError::TooBig);
    }
    let mut crc = Crc::new();
    crc.update(&content);
    // Lo que sobre después del final comprimido no lo cubre la firma.
    let complete = matches!(status, Ok(Status::StreamEnd))
        && stream.total_in() == entry.data.len() as u64
        && content.len() == entry.declared_size
        && crc.sum() == entry.crc;
    if !complete {
        return Err(PackageError::NotAPackage);
    }
    content.shrink_to_fit();
    Ok(content)
}

#[cfg(test)]
pub(super) mod tests;
