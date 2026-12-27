// Naygo — huella de identidad de un destino recién publicado (para deshacer con seguridad).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Huella de un ARCHIVO tomada por el worker justo después de publicarlo. Deshacer la compara con
//! lo que hay en la ruta antes de mandarlo a la Papelera o de devolverlo a su origen: si alguien
//! puso OTRO archivo con el mismo nombre después de la operación, la huella no coincide y el
//! deshacer se bloquea en vez de tocar un archivo ajeno.
//!
//! Es una comparación barata de metadatos (sin leer contenido): tamaño + fecha de modificación con
//! nanosegundos + un dato de identidad del sistema de archivos (Windows: fecha de creación; Unix:
//! dispositivo e inodo). Sólo se toma para archivos normales: una carpeta cambia su fecha cada vez
//! que cambia su contenido, así que su huella bloquearía deshacer sin motivo.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Qué clase de elemento describe una huella.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FingerprintKind {
    /// Archivo normal: tamaño, fecha de modificación e identidad.
    #[default]
    File,
    /// Carpeta: sólo que siga siendo una carpeta de verdad. Su fecha de modificación cambia con
    /// su contenido y algunos servidores (Samba) recalculan su fecha de creación: compararlas
    /// bloquearía deshacer sin motivo.
    Dir,
    /// Enlace (symlink o junction): la identidad del enlace mismo, no de lo que enlaza.
    Link,
}

impl FingerprintKind {
    fn is_file(&self) -> bool {
        *self == Self::File
    }
}

/// Huella de identidad de un archivo publicado por una operación.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DestFingerprint {
    /// Clase de elemento. Ausente (historiales previos) = archivo.
    #[serde(default, skip_serializing_if = "FingerprintKind::is_file")]
    pub kind: FingerprintKind,
    /// Tamaño en bytes.
    pub size: u64,
    /// Fecha de modificación: segundos desde el epoch Unix (negativos antes de 1970).
    pub modified_secs: i64,
    /// Fecha de modificación: fracción en nanosegundos (`0..1_000_000_000`).
    pub modified_nanos: u32,
    /// Windows: fecha de creación (FILETIME, intervalos de 100 ns). `None` fuera de Windows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<u64>,
    /// Unix: dispositivo del archivo. `None` fuera de Unix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dev: Option<u64>,
    /// Unix: inodo del archivo. `None` fuera de Unix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ino: Option<u64>,
}

impl DestFingerprint {
    /// Huella de la ruta, sin seguir enlaces. `Ok(None)` si la ruta no es un archivo normal
    /// (carpeta, enlace) o su fecha de modificación no se puede representar; `Err` si no se pudo
    /// leer la metadata.
    pub fn read(path: &Path) -> std::io::Result<Option<Self>> {
        let metadata = std::fs::symlink_metadata(path)?;
        Ok(Self::from_metadata(&metadata))
    }

    /// Huella de un ARCHIVO recién publicado, para el deshacer: `(huella, no_verificable)`. Si la
    /// metadata no se puede leer o lo publicado no es un archivo normal (un enlace, algo que pasó a
    /// ser carpeta), no hay huella y queda no verificable: deshacer no actuará a ciegas.
    pub fn read_published(path: &Path) -> (Option<Self>, bool) {
        match Self::read(path) {
            Ok(Some(fingerprint)) => (Some(fingerprint), false),
            Ok(None) | Err(_) => (None, true),
        }
    }

    /// Huella a partir de una metadata ya leída (sin seguir enlaces). `None` si no es un archivo
    /// normal o su fecha de modificación no se puede representar.
    pub fn from_metadata(metadata: &std::fs::Metadata) -> Option<Self> {
        if !metadata.is_file() || super::plan::is_link_like(metadata) {
            return None;
        }
        let (modified_secs, modified_nanos) = split_time(metadata.modified().ok()?)?;
        let (created, dev, ino) = node_identity(metadata);
        Some(Self {
            kind: FingerprintKind::File,
            size: metadata.len(),
            modified_secs,
            modified_nanos,
            created,
            dev,
            ino,
        })
    }

    /// Huella de una carpeta o un enlace trasladados enteros por Mover o Renombrar. `None` si la
    /// ruta no se puede leer o es un archivo normal (esos llevan la de [`Self::read_published`]).
    pub fn read_moved_node(path: &Path) -> Option<Self> {
        Self::node_from_metadata(&std::fs::symlink_metadata(path).ok()?)
    }

    fn node_from_metadata(metadata: &std::fs::Metadata) -> Option<Self> {
        let (kind, (created, dev, ino)) = if super::plan::is_link_like(metadata) {
            (FingerprintKind::Link, node_identity(metadata))
        } else if metadata.is_dir() {
            (FingerprintKind::Dir, (None, None, None))
        } else {
            return None;
        };
        Some(Self {
            kind,
            size: 0,
            modified_secs: 0,
            modified_nanos: 0,
            created,
            dev,
            ino,
        })
    }

    /// ¿Lo que describe `metadata` (sin seguir enlaces) sigue siendo lo de esta huella?
    pub fn matches(&self, metadata: &std::fs::Metadata) -> bool {
        let current = match self.kind {
            FingerprintKind::File => Self::from_metadata(metadata),
            FingerprintKind::Dir | FingerprintKind::Link => Self::node_from_metadata(metadata),
        };
        current.as_ref() == Some(self)
    }
}

/// Identidad que da el sistema de archivos: (creación en Windows, dispositivo e inodo en Unix).
fn node_identity(metadata: &std::fs::Metadata) -> (Option<u64>, Option<u64>, Option<u64>) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        (Some(metadata.creation_time()), None, None)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (None, Some(metadata.dev()), Some(metadata.ino()))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = metadata;
        (None, None, None)
    }
}

/// Separa un instante en (segundos, nanosegundos) respecto del epoch Unix. `None` si no cabe.
fn split_time(time: std::time::SystemTime) -> Option<(i64, u32)> {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => Some((i64::try_from(after.as_secs()).ok()?, after.subsec_nanos())),
        Err(error) => {
            // Antes de 1970: segundos negativos y fracción positiva (como `timespec`).
            let before = error.duration();
            let secs = i64::try_from(before.as_secs()).ok()?;
            if before.subsec_nanos() == 0 {
                Some((-secs, 0))
            } else {
                Some((-secs - 1, 1_000_000_000 - before.subsec_nanos()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_huella_de_un_archivo_es_estable_y_la_de_una_carpeta_no_existe() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, b"hola").unwrap();
        let first = DestFingerprint::read(&file).unwrap().expect("archivo");
        assert_eq!(first.size, 4);
        assert_eq!(DestFingerprint::read(&file).unwrap(), Some(first));
        assert_eq!(DestFingerprint::read(dir.path()).unwrap(), None);
        assert!(DestFingerprint::read(&dir.path().join("no.txt")).is_err());
    }

    #[test]
    fn lo_publicado_que_no_es_un_archivo_normal_queda_no_verificable() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, b"hola").unwrap();
        let (fingerprint, unreadable) = DestFingerprint::read_published(&file);
        assert!(fingerprint.is_some() && !unreadable);
        assert_eq!(DestFingerprint::read_published(dir.path()), (None, true));
        assert_eq!(
            DestFingerprint::read_published(&dir.path().join("no.txt")),
            (None, true)
        );
    }

    #[test]
    fn otro_archivo_en_la_misma_ruta_cambia_la_huella() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, b"hola").unwrap();
        let before = DestFingerprint::read(&file).unwrap().unwrap();
        // Mismo tamaño, otra fecha de modificación: no es el mismo archivo publicado.
        std::fs::remove_file(&file).unwrap();
        std::fs::write(&file, b"chao").unwrap();
        let handle = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
        handle
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000))
            .unwrap();
        drop(handle);
        assert_ne!(DestFingerprint::read(&file).unwrap().unwrap(), before);
    }

    #[test]
    fn la_huella_de_una_carpeta_movida_solo_exige_que_siga_siendo_carpeta() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("fotos");
        std::fs::create_dir(&folder).unwrap();
        let expected = DestFingerprint::read_moved_node(&folder).unwrap();
        let matches = |path: &Path| expected.matches(&std::fs::symlink_metadata(path).unwrap());
        std::fs::write(folder.join("nuevo.txt"), b"x").unwrap();
        assert!(matches(&folder), "agregar contenido no la cambia");
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, b"ahora es un archivo").unwrap();
        assert!(!matches(&folder));
        assert_eq!(DestFingerprint::read_moved_node(&folder), None);
    }

    #[test]
    fn un_historial_previo_sin_clase_es_de_archivo() {
        let old = r#"{"size":4,"modified_secs":1,"modified_nanos":2,"created":3}"#;
        let fingerprint: DestFingerprint = serde_json::from_str(old).unwrap();
        assert_eq!(fingerprint.kind, FingerprintKind::File);
        assert_eq!(serde_json::to_string(&fingerprint).unwrap(), old);
    }

    #[test]
    fn fechas_previas_a_1970_se_separan_como_timespec() {
        let t = std::time::UNIX_EPOCH - std::time::Duration::new(1, 250_000_000);
        assert_eq!(split_time(t), Some((-2, 750_000_000)));
        assert_eq!(
            split_time(std::time::UNIX_EPOCH - std::time::Duration::from_secs(3)),
            Some((-3, 0))
        );
    }
}
