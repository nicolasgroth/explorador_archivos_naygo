// Naygo — formato `$I` de la Papelera de Windows (metadatos de un elemento reciclado).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Cada elemento de la Papelera de Windows (Vista en adelante) son dos archivos hermanos en
//! `X:\$Recycle.Bin\<SID>\`: `$R<id><ext>` con el contenido y `$I<id><ext>` con sus metadatos.
//! Este módulo interpreta el `$I` como bytes, sin tocar el disco ni Windows, para que `platform`
//! identifique la entrada EXACTA de un recibo aunque haya otras con el mismo nombre visible.
//!
//! Formato (enteros little-endian):
//!
//! | Desplazamiento | Tamaño | Campo |
//! |---|---|---|
//! | 0  | 8 | versión: 1 (Vista/7/8) o 2 (Windows 10 en adelante) |
//! | 8  | 8 | tamaño original en bytes |
//! | 16 | 8 | fecha de borrado (FILETIME: intervalos de 100 ns desde 1601-01-01 UTC) |
//! | 24 | … | v1: ruta original en 260 WCHAR fijos, terminada en NUL |
//! | 24 | 4 | v2: largo de la ruta en WCHAR, NUL incluido |
//! | 28 | … | v2: ruta original (ese largo en WCHAR) |

use std::path::{Path, PathBuf};

/// Versión del formato de Vista/7/8: ruta de largo fijo.
const VERSION_FIXED_PATH: u64 = 1;
/// Versión de Windows 10 en adelante: ruta con largo prefijado.
const VERSION_PREFIXED_PATH: u64 = 2;
/// WCHAR de la ruta fija de la versión 1 (`MAX_PATH`).
const FIXED_PATH_UNITS: usize = 260;
/// Cabecera común: versión + tamaño + fecha.
const HEADER_LEN: usize = 24;
/// Tope de la ruta de la versión 2: el máximo de una ruta extendida de Windows.
const MAX_PATH_UNITS: usize = 32_768;

/// Metadatos de un elemento de la Papelera leídos de su `$I`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecycleIndex {
    /// Versión del formato (1 o 2).
    pub version: u64,
    /// Tamaño del elemento antes de borrarlo, en bytes (en carpetas, lo que informó el Shell).
    pub original_size: u64,
    /// Momento del borrado como FILETIME (100 ns desde 1601-01-01 UTC).
    pub deleted_at: u64,
    /// Ruta original en unidades UTF-16 exactas (sin el NUL final). Se conserva sin convertir a
    /// texto para no perder nombres con UTF-16 no válido; `platform` la vuelve `OsString`.
    pub original_path: Vec<u16>,
}

fn read_u64(bytes: &[u8], at: usize) -> Option<u64> {
    let chunk = bytes.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(chunk.try_into().ok()?))
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let chunk = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(chunk.try_into().ok()?))
}

/// Unidades UTF-16 de `bytes` hasta el primer NUL (o hasta el final).
fn utf16_until_nul(bytes: &[u8]) -> Vec<u16> {
    bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect()
}

/// Interpreta el contenido de un `$I`. `None` si la versión es desconocida, el archivo está
/// truncado o la ruta viene vacía: quien llama lo trata como "metadatos no disponibles".
pub fn parse_recycle_index(bytes: &[u8]) -> Option<RecycleIndex> {
    let version = read_u64(bytes, 0)?;
    let original_size = read_u64(bytes, 8)?;
    let deleted_at = read_u64(bytes, 16)?;
    let original_path = match version {
        VERSION_FIXED_PATH => {
            let raw = bytes.get(HEADER_LEN..HEADER_LEN + FIXED_PATH_UNITS * 2)?;
            utf16_until_nul(raw)
        }
        VERSION_PREFIXED_PATH => {
            let units = read_u32(bytes, HEADER_LEN)? as usize;
            if units == 0 || units > MAX_PATH_UNITS {
                return None;
            }
            let start = HEADER_LEN + 4;
            let raw = bytes.get(start..start + units * 2)?;
            utf16_until_nul(raw)
        }
        _ => return None,
    };
    if original_path.is_empty() {
        return None;
    }
    Some(RecycleIndex {
        version,
        original_size,
        deleted_at,
        original_path,
    })
}

/// Ruta del `$I` que describe al contenido reciclado `recycled` (`…\$Rxxxxxx.ext` →
/// `…\$Ixxxxxx.ext`). `None` si el nombre no tiene la forma `$R…` de la Papelera.
pub fn recycle_index_path(recycled: &Path) -> Option<PathBuf> {
    let name = recycled.file_name()?.to_str()?;
    let rest = name.strip_prefix("$R")?;
    if rest.is_empty() {
        return None;
    }
    Some(recycled.with_file_name(format!("$I{rest}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn header(version: u64, size: u64, deleted_at: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&version.to_le_bytes());
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(&deleted_at.to_le_bytes());
        bytes
    }

    fn push_units(bytes: &mut Vec<u8>, units: &[u16]) {
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }

    /// `$I` de Windows 10+: largo prefijado (NUL incluido) y la ruta.
    fn v2(size: u64, deleted_at: u64, path: &str) -> Vec<u8> {
        let mut bytes = header(2, size, deleted_at);
        let mut units = wide(path);
        units.push(0);
        bytes.extend_from_slice(&(units.len() as u32).to_le_bytes());
        push_units(&mut bytes, &units);
        bytes
    }

    /// `$I` de Vista/7/8: ruta en 260 WCHAR fijos, rellenada con NUL.
    fn v1(size: u64, deleted_at: u64, path: &str) -> Vec<u8> {
        let mut bytes = header(1, size, deleted_at);
        let mut units = wide(path);
        units.resize(FIXED_PATH_UNITS, 0);
        push_units(&mut bytes, &units);
        bytes
    }

    #[test]
    fn lee_la_version_2_con_largo_prefijado() {
        let bytes = v2(
            1234,
            133_000_000_000_000_000,
            r"C:\Users\Ana\Documentos\informe.txt",
        );
        let index = parse_recycle_index(&bytes).expect("v2 válido");
        assert_eq!(index.version, 2);
        assert_eq!(index.original_size, 1234);
        assert_eq!(index.deleted_at, 133_000_000_000_000_000);
        assert_eq!(
            index.original_path,
            wide(r"C:\Users\Ana\Documentos\informe.txt")
        );
    }

    #[test]
    fn lee_la_version_1_con_ruta_fija_de_260_caracteres() {
        let bytes = v1(7, 42, r"D:\fotos\playa.jpg");
        assert_eq!(bytes.len(), HEADER_LEN + FIXED_PATH_UNITS * 2);
        let index = parse_recycle_index(&bytes).expect("v1 válido");
        assert_eq!(index.version, 1);
        assert_eq!(index.original_size, 7);
        assert_eq!(index.deleted_at, 42);
        assert_eq!(index.original_path, wide(r"D:\fotos\playa.jpg"));
    }

    #[test]
    fn distingue_nombres_que_con_extensiones_ocultas_se_ven_iguales() {
        // `informe.txt.txt` se muestra como `informe.txt` con extensiones ocultas; el `$I` guarda
        // la ruta real completa de cada uno.
        let doble = parse_recycle_index(&v2(1, 1, r"C:\x\informe.txt.txt")).unwrap();
        let simple = parse_recycle_index(&v2(1, 2, r"C:\x\informe.txt")).unwrap();
        assert_ne!(doble.original_path, simple.original_path);
    }

    #[test]
    fn conserva_utf16_no_valido_sin_convertirlo() {
        let mut bytes = header(2, 0, 0);
        let units = [
            b'C' as u16,
            b':' as u16,
            b'\\' as u16,
            0xD800,
            b'a' as u16,
            0,
        ];
        bytes.extend_from_slice(&(units.len() as u32).to_le_bytes());
        push_units(&mut bytes, &units);
        let index = parse_recycle_index(&bytes).unwrap();
        assert_eq!(index.original_path, units[..5].to_vec());
    }

    #[test]
    fn rechaza_versiones_desconocidas_truncados_y_rutas_vacias() {
        assert_eq!(parse_recycle_index(&[]), None);
        assert_eq!(parse_recycle_index(&header(2, 1, 1)), None, "sin largo");
        let mut otra = v2(1, 1, r"C:\a");
        otra[0] = 3;
        assert_eq!(parse_recycle_index(&otra), None, "versión desconocida");
        let completo = v2(1, 1, r"C:\carpeta\archivo.txt");
        assert_eq!(
            parse_recycle_index(&completo[..completo.len() - 4]),
            None,
            "ruta truncada"
        );
        let v1_completo = v1(1, 1, r"C:\a");
        assert_eq!(
            parse_recycle_index(&v1_completo[..v1_completo.len() - 1]),
            None,
            "v1 sin los 260 WCHAR"
        );
        assert_eq!(parse_recycle_index(&v2(1, 1, "")), None, "ruta vacía");
        let mut enorme = header(2, 1, 1);
        enorme.extend_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(parse_recycle_index(&enorme), None, "largo imposible");
        let mut cero = header(2, 1, 1);
        cero.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(parse_recycle_index(&cero), None, "largo cero");
    }

    #[test]
    fn deriva_el_i_desde_el_r_de_la_misma_entrada() {
        // Separadores `/`: válidos en Windows y en POSIX, así el test corre en ambos.
        assert_eq!(
            recycle_index_path(Path::new("C:/$Recycle.Bin/S-1-5-21/$RAB12CD.txt")),
            Some(PathBuf::from("C:/$Recycle.Bin/S-1-5-21/$IAB12CD.txt"))
        );
        assert_eq!(
            recycle_index_path(Path::new("C:/$Recycle.Bin/S-1-5-21/$RAB12CD")),
            Some(PathBuf::from("C:/$Recycle.Bin/S-1-5-21/$IAB12CD"))
        );
        assert_eq!(recycle_index_path(Path::new("C:/x/informe.txt")), None);
        assert_eq!(recycle_index_path(Path::new("C:/x/$R")), None);
    }
}
