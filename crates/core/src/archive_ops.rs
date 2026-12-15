// Naygo — comprimir/extraer .zip: lógica pura (sin UI ni Windows), cancelable y testeable.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Crear y extraer archivos `.zip`. Puro: recibe rutas + un `CancellationToken` + callbacks de
//! progreso/conflicto; no conoce egui/Slint/Win32. El crate `zip` ya es dependencia (lo usa el
//! preview). Protección zip-slip al extraer (mismo criterio que `icon_pack::import`).

use crate::cancel::CancellationToken;
use crate::ops::NoReplaceRename;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

/// Resultado de UNA entrada procesada (para el resumen y el deshacer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveOpItem {
    /// Ruta de la entrada procesada. Al COMPRIMIR es el ORIGEN que se metió al .zip (NO el .zip:
    /// el .zip es la única ruta creada, pero su undo se arma aparte desde el destino). Al EXTRAER
    /// es el archivo/carpeta de destino escrito.
    pub path: PathBuf,
    pub outcome: ArchiveOutcome,
    /// `true` solo si la operación CREÓ esta ruta de cero (no existía antes). Es la única base
    /// segura para deshacer: trashear al deshacer SOLO lo que la op trajo a la existencia, nunca
    /// algo preexistente del usuario. Para comprimir, los `path` son los ORÍGENES (que ya existían):
    /// `created` es `false` en todos (el undo de comprimir trashea el .zip, no los items — ver
    /// `compress_zip`). Para extraer: `true` solo en dirs que NO existían, archivos nuevos y la
    /// ruta con sufijo "(2)" de KeepBoth; `false` en dirs/archivos preexistentes (Overwrite incluido)
    /// y en lo Saltado/Fallido.
    pub created: bool,
    /// Extraer: la entrada es una carpeta (deshacer la quita sólo si quedó vacía).
    pub is_dir: bool,
    /// Extraer: huella del archivo tomada justo después de publicarlo (`None` en carpetas, en lo
    /// que no terminó `Done`, en comprimir y si no se pudo leer). Deshacer no manda a la Papelera
    /// un archivo que ya no tenga esta huella.
    pub fingerprint: Option<crate::ops::DestFingerprint>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArchiveOutcome {
    Done,
    Skipped,
    Failed(String),
}

/// Decisión ante un conflicto al extraer (un archivo destino ya existe).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtractConflict {
    Overwrite,
    Skip,
    KeepBoth,
    Cancel,
}

/// Lado "entrante" de un conflicto al extraer: la ENTRADA del zip que choca con `target`.
/// Se arma desde la cabecera del zip, sin leer disco, para que el diálogo compare el archivo
/// existente con lo que realmente llega (antes comparaba el existente consigo mismo).
#[derive(Clone, Copy, Debug)]
pub struct ExtractConflictInfo<'a> {
    /// Ruta del disco que ya existe y que la entrada reemplazaría.
    pub target: &'a Path,
    /// Ruta relativa de la entrada dentro del zip (ya saneada contra zip-slip).
    pub entry_name: &'a Path,
    /// Tamaño descomprimido declarado por la entrada, en bytes.
    pub size: u64,
    /// Fecha de modificación de la entrada como "hora de pared" (ver `dos_wall_clock_secs`):
    /// segundos desde 1970-01-01 00:00 de la fecha/hora DOS tal cual, SIN zona. No es UTC: quien
    /// la muestre debe restar el desfase local para obtener un epoch UTC. `None` si la entrada
    /// trae una fecha DOS inválida.
    pub modified_wall_clock: Option<u64>,
    /// `true` si la entrada es una carpeta.
    pub is_dir: bool,
}

/// Convierte una fecha DOS del zip (hora local de quien lo creó, sin zona) a segundos desde
/// 1970-01-01 00:00 leyendo sus campos tal cual, como si fueran UTC. Es la única conversión
/// honesta sin conocer la zona de origen: la convención de ZIP es que la fecha se interpreta en la
/// zona local de quien extrae, así que la UI le resta su propio desfase y muestra la misma hora de
/// pared que verían el Explorador de Windows o 7-Zip. `None` si la fecha es inválida.
fn dos_wall_clock_secs(dt: zip::DateTime) -> Option<u64> {
    if !dt.is_valid() {
        return None;
    }
    // Días desde la época civil (algoritmo days_from_civil de H. Hinnant).
    let (y, m, d) = (dt.year() as i64, dt.month() as i64, dt.day() as i64);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs =
        days * 86_400 + dt.hour() as i64 * 3600 + dt.minute() as i64 * 60 + dt.second() as i64;
    u64::try_from(secs).ok()
}

/// Error tipado de las operaciones de archivo comprimido. Ningún panic.
#[derive(Debug)]
pub enum ArchiveError {
    Io(std::io::Error),
    Zip(String),
    Cancelled,
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArchiveError::Io(e) => write!(f, "io: {e}"),
            ArchiveError::Zip(s) => write!(f, "zip: {s}"),
            ArchiveError::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl From<std::io::Error> for ArchiveError {
    fn from(e: std::io::Error) -> Self {
        ArchiveError::Io(e)
    }
}

/// Nombre por defecto del `.zip` a crear desde `sources`:
/// - 1 ítem (archivo o carpeta) → su nombre base + ".zip".
/// - varios ítems → "archivos.zip".
///
/// El nombre base de un archivo CONSERVA su parte sin extensión: "informe.txt" → "informe.zip".
/// Una carpeta usa su nombre tal cual: "proyecto" → "proyecto.zip".
pub fn default_zip_name(sources: &[PathBuf]) -> String {
    if sources.len() == 1 {
        let p = &sources[0];
        // file_stem para archivos con extensión; para carpetas (sin "extensión") file_stem == nombre.
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            return format!("{stem}.zip");
        }
    }
    "archivos.zip".to_string()
}

/// Recorre `sources` (archivos y/o carpetas, recursivo) y los empaqueta en `dest_zip`.
/// Progreso por BYTES. Cancelar → aborta y borra el `.zip` parcial. Un source ilegible se
/// registra Failed y la op continúa. Un nombre interno no representable como UTF-8 falla durante
/// el inventario, antes de crear/truncar el destino; en POSIX, `\\` se conserva como carácter.
pub fn compress_zip(
    sources: &[PathBuf],
    dest_zip: &Path,
    on_progress: &mut dyn FnMut(u64, u64),
    token: &CancellationToken,
) -> Result<Vec<ArchiveOpItem>, ArchiveError> {
    let mut entries: Vec<(PathBuf, String)> = Vec::new();
    for src in sources {
        let base = src.parent().unwrap_or(Path::new(""));
        collect_entries(src, base, &mut entries, token, false)?;
    }
    compress_zip_entries(&entries, dest_zip, on_progress, token)
}

/// Comprime las fuentes conservando su ruta relativa a `base`. Se rechazan fuentes fuera de
/// esa raíz antes de crear el destino; el inventario se recorre en el worker y es cancelable.
/// Rechaza enlaces y errores de inventario en lugar de entregar silenciosamente un ZIP parcial.
pub fn compress_zip_relative(
    sources: &[PathBuf],
    base: &Path,
    dest_zip: &Path,
    on_progress: &mut dyn FnMut(u64, u64),
    token: &CancellationToken,
) -> Result<Vec<ArchiveOpItem>, ArchiveError> {
    let mut entries = Vec::new();
    for src in sources {
        token.wait_if_paused();
        if token.is_cancelled() {
            return Err(ArchiveError::Cancelled);
        }
        if src
            .strip_prefix(base)
            .ok()
            .filter(|p| !p.as_os_str().is_empty())
            .is_none()
        {
            return Err(ArchiveError::Zip("source outside archive root".into()));
        }
        let relative = src.strip_prefix(base).expect("source checked above");
        let mut ancestor = base.to_path_buf();
        for part in relative.components() {
            let std::path::Component::Normal(name) = part else {
                return Err(ArchiveError::Zip("invalid source path".into()));
            };
            ancestor.push(name);
            let meta = std::fs::symlink_metadata(&ancestor)?;
            if meta.file_type().is_symlink() {
                return Err(ArchiveError::Zip(
                    "symbolic links are not supported in multi-folder compression".into(),
                ));
            }
        }
        collect_entries(src, base, &mut entries, token, true)?;
    }
    let mut names = std::collections::HashSet::new();
    if entries.iter().any(|(_, name)| !names.insert(name.clone())) {
        return Err(ArchiveError::Zip("duplicate ZIP entry".into()));
    }
    compress_zip_entries(&entries, dest_zip, on_progress, token)
}

/// Comprime un inventario ya revisado, sin volver a recorrer directorios ni añadir entradas
/// descubiertas después. Útil para entregas congeladas; mantiene el mismo motor y resultados.
pub fn compress_zip_entries(
    entries: &[(PathBuf, String)],
    dest_zip: &Path,
    on_progress: &mut dyn FnMut(u64, u64),
    token: &CancellationToken,
) -> Result<Vec<ArchiveOpItem>, ArchiveError> {
    for (_, internal) in entries {
        token.wait_if_paused();
        if token.is_cancelled() {
            return Err(ArchiveError::Cancelled);
        }
        if internal.is_empty()
            || !Path::new(internal)
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return Err(ArchiveError::Zip("invalid relative entry name".into()));
        }
    }
    let total: u64 = entries
        .iter()
        .map(|(p, _)| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .sum();

    // Cierra la carrera entre la elección del nombre y el worker: nunca truncar otro ZIP.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest_zip)?;
    let mut zipw = zip::ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    let mut done: u64 = 0;
    let mut items: Vec<ArchiveOpItem> = Vec::new();
    for (disk, internal) in entries {
        if token.is_cancelled() {
            drop(zipw);
            let _ = std::fs::remove_file(dest_zip);
            return Err(ArchiveError::Cancelled);
        }
        token.wait_if_paused();
        if disk.is_dir() {
            let dir_name = format!("{}/", internal.trim_end_matches('/'));
            if let Err(e) = zipw.add_directory(dir_name, opts) {
                items.push(ArchiveOpItem {
                    path: disk.clone(),
                    outcome: ArchiveOutcome::Failed(e.to_string()),
                    // El `path` es un ORIGEN preexistente: comprimir NUNCA lo crea (la única ruta
                    // creada es el .zip). `created: false` siempre, para no trashear orígenes al
                    // deshacer.
                    created: false,
                    is_dir: false,
                    fingerprint: None,
                });
            }
            continue;
        }
        match std::fs::File::open(disk) {
            Ok(mut f) => {
                if let Err(e) = zipw.start_file(internal.clone(), opts) {
                    items.push(ArchiveOpItem {
                        path: disk.clone(),
                        outcome: ArchiveOutcome::Failed(e.to_string()),
                        created: false,
                        is_dir: false,
                        fingerprint: None,
                    });
                    continue;
                }
                let mut buf = [0u8; 64 * 1024];
                let mut failed = false;
                loop {
                    token.wait_if_paused();
                    if token.is_cancelled() {
                        drop(zipw);
                        let _ = std::fs::remove_file(dest_zip);
                        return Err(ArchiveError::Cancelled);
                    }
                    let n = match f.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(_) => {
                            failed = true;
                            break;
                        }
                    };
                    if zipw.write_all(&buf[..n]).is_err() {
                        failed = true;
                        break;
                    }
                    done += n as u64;
                    // Acota a `total`: si un archivo crece entre el escaneo de metadata y la
                    // lectura, `done` podría superar `total` (barra >100%).
                    on_progress(done.min(total), total);
                }
                items.push(ArchiveOpItem {
                    path: disk.clone(),
                    outcome: if failed {
                        ArchiveOutcome::Failed("read/write".into())
                    } else {
                        ArchiveOutcome::Done
                    },
                    created: false,
                    is_dir: false,
                    fingerprint: None,
                });
            }
            Err(e) => items.push(ArchiveOpItem {
                path: disk.clone(),
                outcome: ArchiveOutcome::Failed(e.to_string()),
                created: false,
                is_dir: false,
                fingerprint: None,
            }),
        }
    }
    zipw.finish()
        .map_err(|e| ArchiveError::Zip(e.to_string()))?;
    Ok(items)
}

/// Expande `path` a entradas (disk, internal). `base` es la carpeta padre del source de nivel
/// superior; la ruta interna en el zip es `path` relativa a `base`, con `/` entre componentes.
/// No aplica conversión lossy: ZIP requiere nombres UTF-8 en esta API y cualquier ruta distinta
/// se rechaza antes de abrir el destino.
fn collect_entries(
    path: &Path,
    base: &Path,
    out: &mut Vec<(PathBuf, String)>,
    token: &CancellationToken,
    strict: bool,
) -> Result<(), ArchiveError> {
    token.wait_if_paused();
    if token.is_cancelled() {
        return Err(ArchiveError::Cancelled);
    }
    if strict && std::fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(ArchiveError::Zip(
            "symbolic links are not supported in multi-folder compression".into(),
        ));
    }
    // Ruta interna en el zip = `path` relativa a `base`. Si `strip_prefix` falla (p. ej. un
    // source que es la raíz de un disco "C:\", sin parent → base ""), usamos el nombre del
    // archivo: nunca dejamos una ruta ABSOLUTA dentro del zip (quedaría malformado).
    let relative = path.strip_prefix(base).unwrap_or_else(|_| {
        // Fallback para sources que no tienen un padre útil, como la raíz de un volumen.
        path.file_name().map(Path::new).unwrap_or(Path::new(""))
    });
    let mut parts = Vec::new();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(ArchiveError::Zip(
                "source path cannot be represented as a relative ZIP entry".into(),
            ));
        };
        let Some(name) = name.to_str() else {
            return Err(ArchiveError::Zip(
                "ZIP entry names must be valid UTF-8; output was not created".into(),
            ));
        };
        parts.push(name);
    }
    let internal = parts.join("/");
    if path.is_dir() {
        out.push((path.to_path_buf(), internal));
        let listing = match std::fs::read_dir(path) {
            Ok(rd) => Some(rd),
            Err(e) if strict => return Err(ArchiveError::Io(e)),
            Err(_) => None,
        };
        if let Some(rd) = listing {
            let mut children = Vec::new();
            for entry in rd {
                token.wait_if_paused();
                if token.is_cancelled() {
                    return Err(ArchiveError::Cancelled);
                }
                match entry {
                    Ok(entry) => children.push(entry.path()),
                    Err(e) if strict => return Err(ArchiveError::Io(e)),
                    Err(_) => {}
                }
            }
            children.sort();
            for c in children {
                collect_entries(&c, base, out, token, strict)?;
            }
        }
    } else {
        out.push((path.to_path_buf(), internal));
    }
    Ok(())
}

/// Extrae `zip` dentro de `dest_dir`. Zip-slip: entradas con `..`/absolutas o que escapen de
/// `dest_dir` se RECHAZAN (Skipped). Progreso por bytes (total = suma de tamaños descomprimidos).
/// Conflicto (destino existe) → `on_conflict`. Cancelar → aborta; lo extraído PERMANECE.
/// Cada archivo se escribe en un temporal de la misma carpeta y se publica con `rename` solo
/// cuando está completo: cancelar o fallar a media entrada nunca toca el destino previo.
///
/// `no_replace_rename` publica las entradas que NO se eligió sobrescribir: si el destino
/// apareció entretanto, el rename falla con `AlreadyExists` (sin pisarlo) y se vuelve a
/// preguntar. La UI inyecta la implementación de `platform` (atómica en Windows).
pub fn extract_zip(
    zip: &Path,
    dest_dir: &Path,
    on_conflict: &mut dyn FnMut(&ExtractConflictInfo<'_>) -> ExtractConflict,
    on_progress: &mut dyn FnMut(u64, u64),
    token: &CancellationToken,
    no_replace_rename: &dyn NoReplaceRename,
) -> Result<Vec<ArchiveOpItem>, ArchiveError> {
    let mut items = Vec::new();
    extract_zip_into(
        zip,
        dest_dir,
        on_conflict,
        on_progress,
        token,
        no_replace_rename,
        &mut items,
    )?;
    Ok(items)
}

/// Igual que [`extract_zip`], pero cada entrada procesada se agrega a `items` a medida que
/// termina. Si la extracción se cancela o falla a mitad, `items` conserva lo que ya se publicó
/// (con su huella): el deshacer puede quitarlo aunque el resultado sea un `Err`.
pub fn extract_zip_into(
    zip: &Path,
    dest_dir: &Path,
    on_conflict: &mut dyn FnMut(&ExtractConflictInfo<'_>) -> ExtractConflict,
    on_progress: &mut dyn FnMut(u64, u64),
    token: &CancellationToken,
    no_replace_rename: &dyn NoReplaceRename,
    items: &mut Vec<ArchiveOpItem>,
) -> Result<(), ArchiveError> {
    let file = std::fs::File::open(zip)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| ArchiveError::Zip(e.to_string()))?;
    let total: u64 = (0..archive.len())
        .filter_map(|i| archive.by_index(i).ok().map(|e| e.size()))
        .sum();
    std::fs::create_dir_all(dest_dir)?;
    let dest_canon = std::fs::canonicalize(dest_dir).unwrap_or_else(|_| dest_dir.to_path_buf());

    let mut done: u64 = 0;
    for i in 0..archive.len() {
        if token.is_cancelled() {
            return Err(ArchiveError::Cancelled);
        }
        token.wait_if_paused();
        let mut entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(e) => {
                items.push(ArchiveOpItem {
                    path: PathBuf::new(),
                    outcome: ArchiveOutcome::Failed(e.to_string()),
                    created: false, // no se creó nada (no se pudo ni leer la entrada),
                    is_dir: false,
                    fingerprint: None,
                });
                continue;
            }
        };
        // `enclosed_name` ya neutraliza `..` y rutas absolutas; si es None, es una entrada hostil.
        let Some(rel) = entry.enclosed_name() else {
            items.push(ArchiveOpItem {
                path: PathBuf::from(entry.name()),
                outcome: ArchiveOutcome::Skipped,
                created: false, // entrada hostil rechazada: nada en disco,
                is_dir: false,
                fingerprint: None,
            });
            continue;
        };
        let target = dest_dir.join(&rel);
        let within = target.starts_with(dest_dir)
            || std::fs::canonicalize(target.parent().unwrap_or(dest_dir))
                .map(|p| p.starts_with(&dest_canon))
                .unwrap_or(false);
        if !within {
            items.push(ArchiveOpItem {
                path: target,
                outcome: ArchiveOutcome::Skipped,
                created: false, // zip-slip bloqueado: nada se escribió,
                is_dir: false,
                fingerprint: None,
            });
            continue;
        }
        if entry.is_dir() {
            // CRÍTICO para el undo (BUG 2): solo es una ruta CREADA por la op si la carpeta NO
            // existía antes. Si el usuario ya tenía esta carpeta (posiblemente poblada), `created`
            // queda en `false` para que deshacer NUNCA la mande a la papelera con su contenido.
            let existed = target.exists();
            let _ = std::fs::create_dir_all(&target);
            items.push(ArchiveOpItem {
                path: target,
                outcome: ArchiveOutcome::Done,
                created: !existed,
                is_dir: true,
                fingerprint: None,
            });
            continue;
        }
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut final_target = target.clone();
        // Metadatos del lado entrante, leídos de la cabecera ANTES de consumir la entrada.
        let incoming_size = entry.size();
        let incoming_modified = entry.last_modified().and_then(dos_wall_clock_secs);
        let incoming_is_dir = entry.is_dir();
        let mut conflict_info = |target: &Path| -> ExtractConflict {
            on_conflict(&ExtractConflictInfo {
                target,
                entry_name: &rel,
                size: incoming_size,
                modified_wall_clock: incoming_modified,
                is_dir: incoming_is_dir,
            })
        };
        // ¿La ruta destino del archivo CREADA por esta op es nueva? Arranca asumiendo que el
        // archivo no existía (extracción limpia → ruta nueva → trasheable al deshacer). El conflicto
        // la baja a `false` si vamos a PISAR un archivo preexistente (Overwrite): ese archivo ya
        // existía, así que deshacer NO debe trashearlo (su versión original se perdió al sobrescribir
        // — la sobrescritura no es deshacible de forma segura). KeepBoth escribe en una ruta "(2)"
        // que SÍ es nueva, así que vuelve a `true`.
        let mut created = true;
        // `true` solo si el usuario eligió Sobrescribir para ESTA entrada: es lo único que autoriza
        // reemplazar lo que haya en `final_target` al publicar.
        let mut overwrite = false;
        if final_target.exists() {
            match conflict_info(&final_target) {
                ExtractConflict::Skip => {
                    items.push(ArchiveOpItem {
                        path: final_target,
                        outcome: ArchiveOutcome::Skipped,
                        created: false, // no se pisó nada: el preexistente quedó intacto,
                        is_dir: false,
                        fingerprint: None,
                    });
                    continue;
                }
                ExtractConflict::Cancel => return Err(ArchiveError::Cancelled),
                // Overwrite: el archivo YA existía. No es una ruta creada por la op → no trasheable.
                ExtractConflict::Overwrite => {
                    created = false;
                    overwrite = true;
                }
                ExtractConflict::KeepBoth => {
                    // La ruta con sufijo "(2)" es nueva (creada por la op) → trasheable.
                    final_target = unique_path(&final_target);
                    created = true;
                }
            }
        }
        // INTEGRIDAD: nunca se escribe sobre la ruta definitiva. La entrada va a un temporal
        // exclusivo en la MISMA carpeta y solo al terminar completa se publica con `rename`. Así,
        // cancelar o fallar a media entrada borra SOLO el temporal y el archivo previo del usuario
        // queda byte a byte (antes, `File::create` lo truncaba y el borrado del parcial lo perdía).
        let (mut out, part) = match create_part_file(&final_target) {
            Ok(pair) => pair,
            Err(e) => {
                items.push(ArchiveOpItem {
                    path: final_target,
                    outcome: ArchiveOutcome::Failed(e.to_string()),
                    created: false, // no se pudo crear el temporal: nada en disco que deshacer,
                    is_dir: false,
                    fingerprint: None,
                });
                continue;
            }
        };
        let mut buf = [0u8; 64 * 1024];
        // Captura el error real del OS (lectura del zip o escritura del disco) para el resumen,
        // en vez de un genérico "write". `None` = se copió completo.
        let mut fail_msg: Option<String> = None;
        loop {
            if token.is_cancelled() {
                // Cancelado a media entrada: borrar SOLO el temporal. Se suelta el handle ANTES de
                // borrar (Windows no deja borrar un archivo abierto).
                drop(out);
                let _ = std::fs::remove_file(&part);
                return Err(ArchiveError::Cancelled);
            }
            let n = match entry.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => {
                    fail_msg = Some(e.to_string());
                    break;
                }
            };
            if let Err(e) = out.write_all(&buf[..n]) {
                fail_msg = Some(e.to_string());
                break;
            }
            done += n as u64;
            // Acota a `total`: un zip con `size` declarado menor al real haría done > total
            // (barra >100%). Nunca reportamos progreso por encima del total.
            on_progress(done.min(total), total);
        }
        // `flush` solo vacía búferes de usuario (un `File` no tiene): NO garantiza que los bytes
        // estén en disco. Esa durabilidad se fuerza con `sync_all` solo antes de reemplazar un
        // archivo existente (ver la publicación más abajo).
        if fail_msg.is_none() {
            if let Err(e) = out.flush() {
                fail_msg = Some(e.to_string());
            }
        }
        // Handle soltado antes de borrar o renombrar el temporal (Windows).
        drop(out);
        if let Some(m) = fail_msg {
            // Falló a media entrada: el temporal es inútil y el destino previo no se tocó.
            let _ = std::fs::remove_file(&part);
            items.push(ArchiveOpItem {
                path: final_target,
                outcome: ArchiveOutcome::Failed(m),
                created: false,
                is_dir: false,
                fingerprint: None,
            });
            continue;
        }
        // Publicar. Sin «Sobrescribir», el rename NO reemplaza: si el destino apareció MIENTRAS se
        // extraía (otro programa, otra op), falla con `AlreadyExists` sin tocarlo y se vuelve a
        // preguntar. Con «Sobrescribir», `std::fs::rename` reemplaza de una vez (MoveFileEx con
        // REPLACE_EXISTING en Windows): el archivo previo cambia por la versión completa, nunca
        // por un parcial.
        let mut durable = false;
        let mut attempts = 0u32;
        // Texto del sistema del último `AlreadyExists`, para el fallo si se agota el tope.
        let mut last_exists_error = String::new();
        let published = loop {
            // Cada vuelta puede venir de un «Mantener ambos» automático («aplicar a todos»): se
            // revisa la cancelación y se topa el número de intentos, para que un destino que el
            // rename siempre ve ocupado no deje el worker girando sin fin.
            if token.is_cancelled() {
                let _ = std::fs::remove_file(&part);
                return Err(ArchiveError::Cancelled);
            }
            attempts += 1;
            if attempts > MAX_PUBLISH_ATTEMPTS {
                break Publish::Failed(crate::ops::publish_failed_failure(&last_exists_error));
            }
            let result = if overwrite {
                // Se va a reemplazar un archivo del usuario: el contenido nuevo debe estar en
                // disco ANTES del rename, o un corte de luz justo después podría dejar el destino
                // vacío o truncado con el original ya perdido. (`flush` no basta: `File` no tiene
                // búfer propio y el SO puede tener los bytes solo en caché.)
                if !durable {
                    if let Err(e) = sync_part_file(&part) {
                        break Publish::Failed(e.to_string());
                    }
                    durable = true;
                }
                std::fs::rename(&part, &final_target)
            } else {
                no_replace_rename.rename_noreplace(&part, &final_target)
            };
            match result {
                Ok(()) => break Publish::Done,
                Err(e) if !overwrite && e.kind() == std::io::ErrorKind::AlreadyExists => {
                    last_exists_error = e.to_string();
                    match conflict_info(&final_target) {
                        ExtractConflict::Skip => break Publish::Skipped,
                        ExtractConflict::Cancel => {
                            let _ = std::fs::remove_file(&part);
                            return Err(ArchiveError::Cancelled);
                        }
                        ExtractConflict::Overwrite => {
                            // Lo que apareció no lo creó esta op: deshacer no debe trashearlo.
                            created = false;
                            overwrite = true;
                        }
                        ExtractConflict::KeepBoth => {
                            final_target = unique_path(&final_target);
                            created = true;
                        }
                    }
                }
                Err(e) => break Publish::Failed(e.to_string()),
            }
        };
        match published {
            Publish::Skipped => {
                let _ = std::fs::remove_file(&part);
                items.push(ArchiveOpItem {
                    path: final_target,
                    outcome: ArchiveOutcome::Skipped,
                    created: false,
                    is_dir: false,
                    fingerprint: None,
                });
            }
            Publish::Done => {
                // Huella en la ruta final, recién publicada: identifica ESTE archivo al deshacer.
                let fingerprint = crate::ops::DestFingerprint::read(&final_target)
                    .ok()
                    .flatten();
                items.push(ArchiveOpItem {
                    path: final_target,
                    outcome: ArchiveOutcome::Done,
                    // `created` solo importa para los Done (el undo solo trashea Done); un Overwrite
                    // sobre preexistente lo dejó en `false` para no trashear lo que ya existía.
                    created,
                    is_dir: false,
                    fingerprint,
                })
            }
            Publish::Failed(m) => {
                let _ = std::fs::remove_file(&part);
                items.push(ArchiveOpItem {
                    path: final_target,
                    outcome: ArchiveOutcome::Failed(m),
                    created: false,
                    is_dir: false,
                    fingerprint: None,
                });
            }
        }
    }
    Ok(())
}

/// Nombre de `.zip` LIBRE (que no pisa un archivo existente) dentro de `dir`. Si `dir/name` no
/// existe, devuelve `name` tal cual; si existe, desambigua con el primer sufijo "(N)" libre:
/// "proyecto.zip" ocupado → "proyecto (2).zip" → "proyecto (3).zip"…
///
/// CRÍTICO (pérdida de datos): al COMPRIMIR, el `.zip` se crea con `File::create`, que TRUNCA un
/// archivo del mismo nombre sin avisar y sin pasar por la papelera. El controlador desambigua el
/// nombre con este helper ANTES de armar la op, de modo que `compress_zip` nunca pise un `.zip`
/// preexistente del usuario. Devuelve solo el NOMBRE (no la ruta) porque la op de comprimir lleva
/// `dest_name` + `dest_dir` por separado; así el `dest_name` desambiguado fluye al worker y al undo
/// (el `TrashCreated` del deshacer apunta al `.zip` realmente creado, no al nombre original).
pub fn unique_zip_name(dir: &Path, name: &str) -> String {
    let unique = unique_path(&dir.join(name));
    unique
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string())
}

/// ¿Hay algo en `path`? Cuenta también un enlace simbólico roto: `exists()` lo sigue y dice
/// `false`, pero el nombre está ocupado y un rename sin reemplazo fallaría con `AlreadyExists`.
fn name_taken(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Devuelve una variante de `path` que no existe: "a.txt" → "a (2).txt" → "a (3).txt"…
fn unique_path(path: &Path) -> PathBuf {
    if !name_taken(path) {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or(Path::new(""));
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("archivo");
    let ext = path.extension().and_then(|s| s.to_str());
    for n in 2..10_000 {
        let name = match ext {
            Some(e) => format!("{stem} ({n}).{e}"),
            None => format!("{stem} ({n})"),
        };
        let cand = parent.join(name);
        if !name_taken(&cand) {
            return cand;
        }
    }
    path.to_path_buf()
}

/// Tope de intentos de publicar una entrada (cada «Mantener ambos» o «Sobrescribir» tras un
/// `AlreadyExists` es un intento). Superarlo deja la entrada como fallida.
const MAX_PUBLISH_ATTEMPTS: u32 = 32;

/// Resultado de publicar el temporal de una entrada en su destino.
enum Publish {
    Done,
    /// Al volver a preguntar, el usuario eligió Saltar: el temporal se descarta.
    Skipped,
    Failed(String),
}

/// Fuerza a disco el contenido del temporal antes de que reemplace un archivo existente.
/// Se reabre con escritura: en Windows `FlushFileBuffers` exige ese acceso.
fn sync_part_file(part: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .open(part)?
        .sync_all()
}

/// Sufijo de los temporales de extracción. Si un corte de luz deja uno, su nombre lo delata.
const PART_MARKER: &str = ".naygo-part-";

/// Largo máximo de un componente de ruta en NTFS (y en la mayoría de los sistemas de archivos
/// de Linux, en bytes): 255 unidades UTF-16.
const MAX_COMPONENT_UTF16: usize = 255;

/// Nombre del temporal `n` para la entrada `name`: `.<nombre>.naygo-part-<n>`. Si eso excede el
/// largo máximo de un componente (nombres de ~240 caracteres o más), usa el corto
/// `.naygo-part-<n>`: el nombre final sí cabe y no debe fallar por culpa del temporal.
fn part_file_name(name: &str, n: u32) -> String {
    let long = format!(".{name}{PART_MARKER}{n}");
    // UTF-16 para NTFS; bytes para Linux (ext4 limita a 255 bytes). Se exige que quepa en ambos.
    if long.encode_utf16().count() <= MAX_COMPONENT_UTF16 && long.len() <= MAX_COMPONENT_UTF16 {
        long
    } else {
        format!("{PART_MARKER}{n}")
    }
}

/// Crea, con `create_new` (nunca pisa nada), el temporal donde se escribe una entrada antes de
/// publicarla en `target`: `.<nombre>.naygo-part-<n>` en la MISMA carpeta (mismo volumen, así el
/// `rename` final es atómico y no copia). Prueba `n` creciente si el nombre está ocupado.
fn create_part_file(target: &Path) -> std::io::Result<(std::fs::File, PathBuf)> {
    let parent = target.parent().unwrap_or(Path::new(""));
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "entry".to_string());
    let mut last_err = None;
    for n in 1..1000u32 {
        let part = parent.join(part_file_name(&name, n));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
        {
            Ok(file) => return Ok((file, part)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last_err = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("no free temporary name")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_zip_name_un_archivo_usa_su_stem() {
        assert_eq!(
            default_zip_name(&[PathBuf::from("C:/x/informe.txt")]),
            "informe.zip"
        );
    }

    #[test]
    fn default_zip_name_una_carpeta_usa_su_nombre() {
        assert_eq!(
            default_zip_name(&[PathBuf::from("C:/x/proyecto")]),
            "proyecto.zip"
        );
    }

    #[test]
    fn default_zip_name_varios_es_generico() {
        let v = vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")];
        assert_eq!(default_zip_name(&v), "archivos.zip");
    }

    fn noop_progress() -> impl FnMut(u64, u64) {
        |_done, _total| {}
    }

    #[test]
    fn compress_relative_conserva_rutas_y_no_sobrescribe() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        let b = root.path().join("b");
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        std::fs::write(a.join("igual.txt"), b"uno").unwrap();
        std::fs::write(b.join("igual.txt"), b"dos").unwrap();
        let sources = vec![a.join("igual.txt"), b.join("igual.txt")];
        let zip = root.path().join("out.zip");
        let token = CancellationToken::new();
        compress_zip_relative(&sources, root.path(), &zip, &mut noop_progress(), &token).unwrap();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip).unwrap()).unwrap();
        let mut first = String::new();
        archive
            .by_name("a/igual.txt")
            .unwrap()
            .read_to_string(&mut first)
            .unwrap();
        let mut second = String::new();
        archive
            .by_name("b/igual.txt")
            .unwrap()
            .read_to_string(&mut second)
            .unwrap();
        assert_eq!((first.as_str(), second.as_str()), ("uno", "dos"));
        drop(archive);
        let original = std::fs::read(&zip).unwrap();
        assert!(
            compress_zip_relative(&sources, root.path(), &zip, &mut noop_progress(), &token)
                .is_err()
        );
        assert_eq!(std::fs::read(&zip).unwrap(), original);
        let outside = tempfile::tempdir().unwrap();
        let rejected = root.path().join("rejected.zip");
        assert!(compress_zip_relative(
            &[outside.path().join("x")],
            root.path(),
            &rejected,
            &mut noop_progress(),
            &token
        )
        .is_err());
        assert!(!rejected.exists());
        assert!(compress_zip_relative(
            &[sources[0].clone(), sources[0].clone()],
            root.path(),
            &rejected,
            &mut noop_progress(),
            &token
        )
        .is_err());
        assert!(!rejected.exists());
        assert!(compress_zip_relative(
            &[root.path().join("no-existe")],
            root.path(),
            &rejected,
            &mut noop_progress(),
            &token
        )
        .is_err());
        assert!(!rejected.exists());
        token.cancel();
        assert!(matches!(
            compress_zip_relative(
                &sources,
                root.path(),
                &rejected,
                &mut noop_progress(),
                &token
            ),
            Err(ArchiveError::Cancelled)
        ));
        assert!(!rejected.exists());
    }

    #[test]
    fn unique_zip_name_no_existe_devuelve_tal_cual() {
        let dir = tempfile::tempdir().unwrap();
        // No hay "foo.zip" en `dir`: el nombre se devuelve sin tocar.
        assert_eq!(unique_zip_name(dir.path(), "foo.zip"), "foo.zip");
    }

    #[test]
    fn unique_zip_name_existe_desambigua_con_sufijo() {
        let dir = tempfile::tempdir().unwrap();
        // Ya existe "foo.zip": debe saltar a "foo (2).zip".
        std::fs::write(dir.path().join("foo.zip"), b"viejo").unwrap();
        assert_eq!(unique_zip_name(dir.path(), "foo.zip"), "foo (2).zip");
        // Con "foo.zip" Y "foo (2).zip" ocupados, sube a "foo (3).zip".
        std::fs::write(dir.path().join("foo (2).zip"), b"viejo2").unwrap();
        assert_eq!(unique_zip_name(dir.path(), "foo.zip"), "foo (3).zip");
    }

    #[test]
    fn compress_no_pisa_un_zip_existente_desambiguando() {
        // Pérdida de datos: comprimir con un `dest_name` que YA existe NO debe truncar el .zip
        // preexistente. El flujo desambigua el nombre con `unique_zip_name` ANTES de comprimir,
        // así `compress_zip` escribe en "foo (2).zip" y el "foo.zip" original queda intacto.
        let dir = tempfile::tempdir().unwrap();
        // El usuario ya tiene un "foo.zip" propio (de una compresión anterior).
        let preexistente = dir.path().join("foo.zip");
        std::fs::write(&preexistente, b"contenido-original-irreemplazable").unwrap();
        // Fuente nueva a comprimir.
        let src = dir.path().join("nuevo.txt");
        std::fs::write(&src, b"datos nuevos").unwrap();

        // El controlador desambigua el nombre destino ANTES de comprimir.
        let dest_name = unique_zip_name(dir.path(), "foo.zip");
        assert_eq!(dest_name, "foo (2).zip");
        let dest_zip = dir.path().join(&dest_name);

        let token = CancellationToken::new();
        compress_zip(&[src], &dest_zip, &mut noop_progress(), &token).unwrap();

        // El "foo.zip" original NO fue tocado (mismo contenido byte a byte).
        assert_eq!(
            std::fs::read(&preexistente).unwrap(),
            b"contenido-original-irreemplazable",
            "el .zip preexistente NO debe ser pisado"
        );
        // El nuevo "foo (2).zip" existe y trae la fuente comprimida.
        assert!(dest_zip.exists(), "se creó el .zip desambiguado");
        let f = std::fs::File::open(&dest_zip).unwrap();
        let mut z = zip::ZipArchive::new(f).unwrap();
        assert!(
            z.by_name("nuevo.txt").is_ok(),
            "el .zip nuevo trae la fuente"
        );
    }

    #[test]
    fn compress_un_archivo_crea_zip_leible() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("hola.txt");
        std::fs::write(&src, b"contenido").unwrap();
        let zip_path = dir.path().join("out.zip");
        let token = CancellationToken::new();
        let items = compress_zip(
            std::slice::from_ref(&src),
            &zip_path,
            &mut noop_progress(),
            &token,
        )
        .unwrap();
        assert!(zip_path.exists());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].outcome, ArchiveOutcome::Done);
        let f = std::fs::File::open(&zip_path).unwrap();
        let mut z = zip::ZipArchive::new(f).unwrap();
        assert!(z.by_name("hola.txt").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn compress_preserva_backslash_literal_en_nombre_posix() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("literal\\nombre.txt");
        std::fs::write(&src, b"contenido").unwrap();
        let zip_path = dir.path().join("backslash.zip");
        let token = CancellationToken::new();

        compress_zip(&[src], &zip_path, &mut noop_progress(), &token).unwrap();

        let f = std::fs::File::open(&zip_path).unwrap();
        let mut z = zip::ZipArchive::new(f).unwrap();
        assert!(z.by_name("literal\\nombre.txt").is_ok());
        assert!(z.by_name("literal/nombre.txt").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn compress_rechaza_nombre_no_utf8_antes_de_tocar_el_zip_destino() {
        use std::os::unix::ffi::OsStringExt;

        let dir = tempfile::tempdir().unwrap();
        let src = dir
            .path()
            .join(std::ffi::OsString::from_vec(b"archivo-\xff.txt".to_vec()));
        std::fs::write(&src, b"contenido").unwrap();
        let zip_path = dir.path().join("existente.zip");
        std::fs::write(&zip_path, b"zip original").unwrap();
        let token = CancellationToken::new();

        let result = compress_zip(&[src], &zip_path, &mut noop_progress(), &token);

        assert!(matches!(
            result,
            Err(ArchiveError::Zip(message)) if message.contains("UTF-8")
        ));
        assert_eq!(std::fs::read(zip_path).unwrap(), b"zip original");
    }

    #[test]
    fn compress_carpeta_anidada_incluye_todo_recursivo() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("proyecto");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("README.md"), b"x").unwrap();
        std::fs::write(root.join("src/main.rs"), b"fn main(){}").unwrap();
        let zip_path = dir.path().join("p.zip");
        let token = CancellationToken::new();
        compress_zip(
            std::slice::from_ref(&root),
            &zip_path,
            &mut noop_progress(),
            &token,
        )
        .unwrap();
        let f = std::fs::File::open(&zip_path).unwrap();
        let mut z = zip::ZipArchive::new(f).unwrap();
        let names: Vec<String> = (0..z.len())
            .map(|i| z.by_index(i).unwrap().name().to_string())
            .collect();
        assert!(names.iter().any(|n| n.ends_with("proyecto/README.md")));
        assert!(names.iter().any(|n| n.ends_with("proyecto/src/main.rs")));
    }

    #[test]
    fn compress_cancelado_borra_el_parcial() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        std::fs::write(&src, vec![0u8; 1024]).unwrap();
        let zip_path = dir.path().join("c.zip");
        let token = CancellationToken::new();
        token.cancel();
        let r = compress_zip(&[src], &zip_path, &mut noop_progress(), &token);
        assert!(matches!(r, Err(ArchiveError::Cancelled)));
        assert!(!zip_path.exists(), "el .zip parcial se borra al cancelar");
    }

    #[test]
    fn compress_cancelado_a_media_copia_borra_el_parcial() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("grande.bin");
        std::fs::write(&src, vec![7u8; 4 * 1024 * 1024]).unwrap(); // 4 MB > 64KB
        let zip_path = dir.path().join("c.zip");
        let token = CancellationToken::new();
        // Cancelar tras un instante, desde otro hilo, para pegarle a media copia.
        let t2 = token.clone();
        let h = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1));
            t2.cancel();
        });
        let r = compress_zip(&[src], &zip_path, &mut noop_progress(), &token);
        h.join().unwrap();
        // Puede alcanzar a terminar antes de cancelar (archivo chico para el disco); si canceló,
        // el parcial NO debe quedar. Aceptamos ambos finales pero sin .zip a medias.
        if matches!(r, Err(ArchiveError::Cancelled)) {
            assert!(
                !zip_path.exists(),
                "cancelado a media copia: parcial borrado"
            );
        }
    }

    fn always_overwrite() -> impl FnMut(&ExtractConflictInfo<'_>) -> ExtractConflict {
        |_p| ExtractConflict::Overwrite
    }

    /// Crea un .zip de prueba con las entradas dadas (nombre interno → contenido). dir-entries
    /// terminan en '/'. Devuelve la ruta del zip.
    fn make_zip(dir: &Path, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
        let zip_path = dir.join(name);
        let f = std::fs::File::create(&zip_path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default();
        for (n, data) in entries {
            if n.ends_with('/') {
                z.add_directory(*n, opts).unwrap();
            } else {
                z.start_file(*n, opts).unwrap();
                z.write_all(data).unwrap();
            }
        }
        z.finish().unwrap();
        zip_path
    }

    #[test]
    fn extract_round_trip_restaura_los_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "in.zip", &[("a/b.txt", b"hola"), ("a/", b"")]);
        let dest = dir.path().join("salida");
        let token = CancellationToken::new();
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        assert!(items.iter().any(|i| i.outcome == ArchiveOutcome::Done));
        assert_eq!(std::fs::read(dest.join("a/b.txt")).unwrap(), b"hola");
    }

    #[test]
    fn extraer_registra_carpetas_y_la_huella_de_cada_archivo_publicado() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "in.zip", &[("a/", b""), ("a/b.txt", b"hola")]);
        let dest = dir.path().join("salida");
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &CancellationToken::new(),
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        let folder = items.iter().find(|i| i.path == dest.join("a")).unwrap();
        assert!(folder.is_dir && folder.created && folder.fingerprint.is_none());
        let file = items
            .iter()
            .find(|i| i.path == dest.join("a").join("b.txt"))
            .unwrap();
        assert!(!file.is_dir);
        assert_eq!(
            file.fingerprint,
            crate::ops::DestFingerprint::read(&file.path).unwrap()
        );
        assert!(file.fingerprint.is_some());
    }

    #[test]
    fn extract_rechaza_zip_slip() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(
            dir.path(),
            "evil.zip",
            &[("../escape.txt", b"pwn"), ("ok.txt", b"bien")],
        );
        let dest = dir.path().join("destino");
        let token = CancellationToken::new();
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        assert_eq!(std::fs::read(dest.join("ok.txt")).unwrap(), b"bien");
        assert!(
            !dir.path().join("escape.txt").exists(),
            "zip-slip bloqueado: nada fuera del destino"
        );
        assert!(items.iter().any(|i| i.outcome == ArchiveOutcome::Skipped));
    }

    #[test]
    fn extract_conflicto_skip_no_pisa() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "z.zip", &[("dato.txt", b"nuevo")]);
        let dest = dir.path().join("d");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("dato.txt"), b"viejo").unwrap();
        let token = CancellationToken::new();
        let mut skip = |_: &ExtractConflictInfo<'_>| ExtractConflict::Skip;
        extract_zip(
            &zip_path,
            &dest,
            &mut skip,
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        assert_eq!(
            std::fs::read(dest.join("dato.txt")).unwrap(),
            b"viejo",
            "Skip no pisa el existente"
        );
    }

    #[test]
    fn extract_conflicto_keepboth_renombra() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "z.zip", &[("dato.txt", b"nuevo")]);
        let dest = dir.path().join("d");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("dato.txt"), b"viejo").unwrap();
        let token = CancellationToken::new();
        let mut keep = |_: &ExtractConflictInfo<'_>| ExtractConflict::KeepBoth;
        extract_zip(
            &zip_path,
            &dest,
            &mut keep,
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        // El existente se conserva y el nuevo va con sufijo.
        assert_eq!(std::fs::read(dest.join("dato.txt")).unwrap(), b"viejo");
        assert_eq!(std::fs::read(dest.join("dato (2).txt")).unwrap(), b"nuevo");
    }

    #[test]
    fn extract_cancelado_deja_lo_ya_extraido() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "z.zip", &[("uno.txt", b"a")]);
        let dest = dir.path().join("d");
        let token = CancellationToken::new();
        token.cancel();
        let r = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        );
        assert!(matches!(r, Err(ArchiveError::Cancelled)));
    }

    /// Una entrada con datos comprimidos corruptos NO debe abortar la extracción: la entrada
    /// dañada queda Failed y las sanas siguen extrayéndose.
    ///
    /// Enfoque determinista: se crea un .zip deflated con dos entradas; la PRIMERA con contenido
    /// muy comprimible (su stream deflate es válido y verificable por CRC). Luego se corrompen
    /// unos bytes en la región de datos de esa primera entrada — justo después de su cabecera
    /// local (Local File Header) — dejando intactos el resto del archivo y el directorio central
    /// al final, para que `ZipArchive::new` abra bien pero `read()` falle (inflate/CRC) en la
    /// entrada dañada. La cabecera local mide 30 bytes + nombre (sin extra field por defecto).
    #[test]
    fn extract_entrada_corrupta_falla_sin_abortar() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("danado.zip");
        // Crear el zip deflated a mano para controlar el método de compresión.
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            // Contenido repetitivo → el stream deflate es no trivial y su CRC valida bien.
            z.start_file("malo.txt", opts).unwrap();
            z.write_all(&vec![b'A'; 4096]).unwrap();
            z.start_file("bueno.txt", opts).unwrap();
            z.write_all(&vec![b'B'; 4096]).unwrap();
            z.finish().unwrap();
        }
        // Corromper bytes en la región de datos de "malo.txt": tras su Local File Header.
        // LFH = 30 bytes fijos + longitud del nombre ("malo.txt" = 8) = 38 bytes de offset 0.
        let mut bytes = std::fs::read(&zip_path).unwrap();
        let data_off = 30 + "malo.txt".len();
        for b in bytes.iter_mut().skip(data_off).take(16) {
            *b ^= 0xFF;
        }
        std::fs::write(&zip_path, &bytes).unwrap();

        let dest = dir.path().join("out");
        let token = CancellationToken::new();
        // No debe entrar en pánico ni abortar: devuelve Ok con el detalle por entrada.
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .expect("entrada corrupta no aborta la operación");
        // La entrada sana se extrajo bien.
        assert!(
            items.iter().any(|i| i.outcome == ArchiveOutcome::Done),
            "la entrada sana debe extraerse (Done)"
        );
        assert_eq!(
            std::fs::read(dest.join("bueno.txt")).unwrap(),
            vec![b'B'; 4096]
        );
        // La entrada dañada quedó marcada Failed (no Done).
        assert!(
            items
                .iter()
                .any(|i| matches!(i.outcome, ArchiveOutcome::Failed(_))),
            "la entrada corrupta debe quedar Failed: {items:?}"
        );
        // El PARCIAL de la entrada fallida NO queda en disco (consistente con el motor
        // de copia, que borra sus parciales; el undo nunca limpiaría un Failed).
        assert!(
            !dest.join("malo.txt").exists(),
            "el parcial de la entrada fallida se borró"
        );
    }

    #[test]
    fn extract_cancelado_a_media_entrada_borra_el_parcial() {
        // Entrada grande (8 MB > 64KB de buffer) + cancelación desde otro hilo a ~1ms:
        // puede alcanzar a terminar (disco rápido) o cancelar a media entrada. Si
        // canceló, el parcial NO debe quedar en disco.
        let dir = tempfile::tempdir().unwrap();
        let big = vec![9u8; 8 * 1024 * 1024];
        let zip_path = make_zip(dir.path(), "in.zip", &[("big.bin", &big)]);
        let dest = dir.path().join("salida");
        let token = CancellationToken::new();
        let t2 = token.clone();
        let h = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1));
            t2.cancel();
        });
        let r = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        );
        h.join().unwrap();
        if matches!(r, Err(ArchiveError::Cancelled)) {
            assert!(
                !dest.join("big.bin").exists(),
                "cancelado a media entrada: el parcial se borró"
            );
        }
    }

    // --- Regresión: el flag `created` para el undo seguro (no perder datos) ---

    #[test]
    fn compress_items_apuntan_a_origenes_y_nunca_son_created() {
        // BUG 1 (pérdida de datos): comprimir reportaba cada ORIGEN como item Done; si el undo
        // trasheara esos items, borraría los archivos del usuario y dejaría el .zip. La defensa es
        // doble: (a) los `path` son los orígenes (no el .zip), (b) `created` es SIEMPRE false, así
        // que `zip_undo_actions` no trashea ninguno (el undo de comprimir apunta al .zip aparte).
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("hola.txt");
        std::fs::write(&src, b"contenido").unwrap();
        let zip_path = dir.path().join("out.zip");
        let token = CancellationToken::new();
        let items = compress_zip(
            std::slice::from_ref(&src),
            &zip_path,
            &mut noop_progress(),
            &token,
        )
        .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].path, src, "el item apunta al ORIGEN, no al .zip");
        assert_ne!(items[0].path, zip_path, "el .zip NO aparece como item");
        assert!(
            !items.iter().any(|i| i.created),
            "NINGÚN item de comprimir es 'created' (no trashear orígenes al deshacer)"
        );
    }

    #[test]
    fn extract_dir_preexistente_no_es_created() {
        // BUG 2 (pérdida de datos): extraer un zip que trae una entrada de carpeta cuyo nombre el
        // usuario YA tenía (poblada). Esa carpeta NO la creó la op → created=false, para que
        // deshacer no la mande a la papelera con el contenido previo del usuario.
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(
            dir.path(),
            "z.zip",
            &[("sub/", b""), ("sub/nuevo.txt", b"x")],
        );
        let dest = dir.path().join("d");
        // El usuario ya tenía `d/sub/` con un archivo propio.
        std::fs::create_dir_all(dest.join("sub")).unwrap();
        std::fs::write(dest.join("sub/previo.txt"), b"mio").unwrap();
        let token = CancellationToken::new();
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        // La entrada de carpeta `sub/` apunta a la carpeta preexistente: created=false.
        let sub_item = items
            .iter()
            .find(|i| i.path == dest.join("sub"))
            .expect("debe haber un item para la carpeta sub/");
        assert_eq!(sub_item.outcome, ArchiveOutcome::Done);
        assert!(
            !sub_item.created,
            "carpeta preexistente NO es created (no trashear el contenido del usuario)"
        );
        // El archivo previo del usuario sigue intacto.
        assert_eq!(std::fs::read(dest.join("sub/previo.txt")).unwrap(), b"mio");
    }

    #[test]
    fn extract_dir_nuevo_si_es_created() {
        // Una carpeta que NO existía antes SÍ la creó la op → created=true (trasheable al deshacer).
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(
            dir.path(),
            "z.zip",
            &[("nueva/", b""), ("nueva/a.txt", b"x")],
        );
        let dest = dir.path().join("d"); // d/ no tiene "nueva/" todavía
        let token = CancellationToken::new();
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        let nueva = items
            .iter()
            .find(|i| i.path == dest.join("nueva"))
            .expect("debe haber un item para la carpeta nueva/");
        assert!(
            nueva.created,
            "carpeta nueva creada por la op → created=true"
        );
        // El archivo dentro también es nuevo.
        let archivo = items
            .iter()
            .find(|i| i.path == dest.join("nueva/a.txt"))
            .unwrap();
        assert!(archivo.created, "archivo nuevo → created=true");
    }

    #[test]
    fn extract_archivo_nuevo_si_es_created() {
        // Un archivo extraído en una ruta que no existía → created=true (trasheable).
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "z.zip", &[("dato.txt", b"nuevo")]);
        let dest = dir.path().join("d");
        let token = CancellationToken::new();
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        let item = items
            .iter()
            .find(|i| i.path == dest.join("dato.txt"))
            .unwrap();
        assert_eq!(item.outcome, ArchiveOutcome::Done);
        assert!(item.created, "archivo nuevo → created=true");
    }

    #[test]
    fn extract_overwrite_de_preexistente_no_es_created() {
        // BUG 2 (parte archivo): Overwrite sobre un archivo que el usuario YA tenía. Ese archivo
        // existía antes; deshacer NO debe trashearlo (su versión original ya se perdió al pisar).
        // created=false lo deja fuera del undo.
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "z.zip", &[("dato.txt", b"nuevo")]);
        let dest = dir.path().join("d");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("dato.txt"), b"viejo").unwrap();
        let token = CancellationToken::new();
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        let item = items
            .iter()
            .find(|i| i.path == dest.join("dato.txt"))
            .unwrap();
        assert_eq!(item.outcome, ArchiveOutcome::Done, "se sobrescribió (Done)");
        assert!(
            !item.created,
            "Overwrite de preexistente NO es created (no trashear lo que ya existía)"
        );
    }

    #[test]
    fn extract_keepboth_ruta_con_sufijo_es_created() {
        // KeepBoth ante un preexistente: escribe en "dato (2).txt", una ruta NUEVA creada por la op
        // → created=true (trasheable). El preexistente "dato.txt" no aparece como item creado.
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "z.zip", &[("dato.txt", b"nuevo")]);
        let dest = dir.path().join("d");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("dato.txt"), b"viejo").unwrap();
        let token = CancellationToken::new();
        let mut keep = |_: &ExtractConflictInfo<'_>| ExtractConflict::KeepBoth;
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut keep,
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        // El item es la ruta con sufijo y es created=true.
        let item = items
            .iter()
            .find(|i| i.path == dest.join("dato (2).txt"))
            .expect("KeepBoth escribe en la ruta con sufijo");
        assert!(item.created, "la ruta '(2)' es nueva → created=true");
        // El preexistente intacto y NO aparece como ruta creada.
        assert_eq!(std::fs::read(dest.join("dato.txt")).unwrap(), b"viejo");
        assert!(!items
            .iter()
            .any(|i| i.path == dest.join("dato.txt") && i.created));
    }

    #[test]
    fn extract_skip_no_es_created() {
        // Skip ante un preexistente: no se escribe nada → created=false (no trashear el del usuario).
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "z.zip", &[("dato.txt", b"nuevo")]);
        let dest = dir.path().join("d");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("dato.txt"), b"viejo").unwrap();
        let token = CancellationToken::new();
        let mut skip = |_: &ExtractConflictInfo<'_>| ExtractConflict::Skip;
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut skip,
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        let item = items
            .iter()
            .find(|i| i.path == dest.join("dato.txt"))
            .unwrap();
        assert_eq!(item.outcome, ArchiveOutcome::Skipped);
        assert!(!item.created, "Skip no crea nada → created=false");
    }

    #[test]
    fn extract_zip_slip_no_es_created() {
        // Una entrada zip-slip rechazada nunca toca el disco → created=false.
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "evil.zip", &[("../escape.txt", b"pwn")]);
        let dest = dir.path().join("destino");
        let token = CancellationToken::new();
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        assert!(
            !items.iter().any(|i| i.created),
            "una entrada rechazada por zip-slip no es created"
        );
    }

    // --- Integridad: el destino previo nunca se trunca ni se pierde (lote A1) ---

    /// Ningún temporal `.naygo-part-` debe quedar en `dir` tras extraer (ok, fallo o cancelación).
    fn assert_no_part_files(dir: &Path) {
        let leftovers: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(PART_MARKER))
            .collect();
        assert!(leftovers.is_empty(), "quedaron temporales: {leftovers:?}");
    }

    #[test]
    fn extract_overwrite_cancelado_conserva_el_original() {
        let dir = tempfile::tempdir().unwrap();
        let big = vec![7u8; 512 * 1024];
        let zip_path = make_zip(dir.path(), "z.zip", &[("dato.bin", &big)]);
        let dest = dir.path().join("d");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("dato.bin"), b"original").unwrap();
        let token = CancellationToken::new();
        let t = token.clone();
        let mut progress = |done: u64, total: u64| {
            if done > 0 && done < total {
                t.cancel();
            }
        };
        let r = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut progress,
            &token,
            &crate::ops::NativeNoReplaceRename,
        );
        assert!(matches!(r, Err(ArchiveError::Cancelled)));
        assert_eq!(std::fs::read(dest.join("dato.bin")).unwrap(), b"original");
        assert_no_part_files(&dest);
    }

    #[test]
    fn extract_cancelado_informa_lo_ya_publicado() {
        // La primera entrada se publica; la segunda choca con un archivo del usuario y se cancela
        // en el diálogo. El resultado sigue siendo `Cancelled`, pero lo publicado queda informado
        // (con su huella) para que el deshacer lo pueda quitar.
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(
            dir.path(),
            "z.zip",
            &[("primero.txt", b"uno"), ("segundo.txt", b"dos")],
        );
        let dest = dir.path().join("d");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("segundo.txt"), b"del usuario").unwrap();
        let token = CancellationToken::new();
        let mut published = Vec::new();
        let r = extract_zip_into(
            &zip_path,
            &dest,
            &mut |_info| ExtractConflict::Cancel,
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
            &mut published,
        );
        assert!(matches!(r, Err(ArchiveError::Cancelled)));
        assert_eq!(published.len(), 1, "{published:?}");
        assert_eq!(published[0].path, dest.join("primero.txt"));
        assert_eq!(published[0].outcome, ArchiveOutcome::Done);
        assert!(published[0].created);
        assert!(published[0].fingerprint.is_some());
        assert_eq!(
            std::fs::read(dest.join("segundo.txt")).unwrap(),
            b"del usuario"
        );
    }

    #[test]
    fn extract_overwrite_con_entrada_corrupta_conserva_el_original() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("danado.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            z.start_file("malo.txt", opts).unwrap();
            z.write_all(&vec![b'A'; 4096]).unwrap();
            z.finish().unwrap();
        }
        let mut bytes = std::fs::read(&zip_path).unwrap();
        for b in bytes.iter_mut().skip(30 + "malo.txt".len()).take(16) {
            *b ^= 0xFF;
        }
        std::fs::write(&zip_path, &bytes).unwrap();
        let dest = dir.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("malo.txt"), b"mio").unwrap();
        let token = CancellationToken::new();
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        assert!(items
            .iter()
            .any(|i| matches!(i.outcome, ArchiveOutcome::Failed(_))));
        assert_eq!(std::fs::read(dest.join("malo.txt")).unwrap(), b"mio");
        assert_no_part_files(&dest);
    }

    #[test]
    fn extract_exito_no_deja_temporales() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "z.zip", &[("a.txt", b"uno"), ("b.txt", b"dos")]);
        let dest = dir.path().join("d");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("a.txt"), b"viejo").unwrap();
        let token = CancellationToken::new();
        extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        assert_eq!(std::fs::read(dest.join("a.txt")).unwrap(), b"uno");
        assert_eq!(std::fs::read(dest.join("b.txt")).unwrap(), b"dos");
        assert_no_part_files(&dest);
    }

    /// Extrae una entrada grande mientras, desde el progreso, "otro programa" crea el destino.
    /// Devuelve el resultado y cuántas veces se preguntó.
    fn extract_with_late_arrival(
        decision: ExtractConflict,
    ) -> (
        tempfile::TempDir,
        PathBuf,
        Result<Vec<ArchiveOpItem>, ArchiveError>,
        usize,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let big = vec![3u8; 512 * 1024];
        let zip_path = make_zip(dir.path(), "z.zip", &[("dato.bin", &big)]);
        let dest = dir.path().join("d");
        std::fs::create_dir_all(&dest).unwrap();
        let target = dest.join("dato.bin");
        let token = CancellationToken::new();
        let mut asked = 0usize;
        let mut on_conflict = |_: &ExtractConflictInfo<'_>| {
            asked += 1;
            decision
        };
        let arrival = target.clone();
        let mut progress = move |done: u64, _total: u64| {
            if done > 0 && !arrival.exists() {
                std::fs::write(&arrival, b"llego despues").unwrap();
            }
        };
        let r = extract_zip(
            &zip_path,
            &dest,
            &mut on_conflict,
            &mut progress,
            &token,
            &crate::ops::NativeNoReplaceRename,
        );
        (dir, dest, r, asked)
    }

    /// Rename sin reemplazo que simula la carrera: un archivo aparece en el destino JUSTO antes de
    /// publicar (después de cualquier comprobación previa) y luego delega en el nativo.
    struct AppearsJustBeforePublish {
        done: std::sync::atomic::AtomicBool,
    }
    impl NoReplaceRename for AppearsJustBeforePublish {
        fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            if !self.done.swap(true, std::sync::atomic::Ordering::SeqCst) {
                std::fs::write(to, b"concurrente").unwrap();
            }
            crate::ops::NativeNoReplaceRename.rename_noreplace(from, to)
        }
    }

    /// Rename sin reemplazo que siempre ve el destino ocupado (como un enlace roto que
    /// `exists()` no ve).
    struct AlwaysTaken;
    impl NoReplaceRename for AlwaysTaken {
        fn rename_noreplace(&self, _from: &Path, _to: &Path) -> std::io::Result<()> {
            Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "ocupado",
            ))
        }
    }

    #[test]
    fn extract_keepboth_contra_un_destino_siempre_ocupado_termina_en_fallo() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "in.zip", &[("dato.txt", b"del zip")]);
        let dest = dir.path().join("salida");
        let token = CancellationToken::new();
        let mut asked = 0u32;
        let mut keep = |_: &ExtractConflictInfo<'_>| {
            asked += 1;
            ExtractConflict::KeepBoth
        };
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut keep,
            &mut noop_progress(),
            &token,
            &AlwaysTaken,
        )
        .unwrap();
        assert!(
            matches!(&items[0].outcome, ArchiveOutcome::Failed(m)
                if crate::ops::parse_failure(m).is_some()),
            "{:?}",
            items[0]
        );
        assert!(!items[0].created);
        assert_eq!(
            asked, MAX_PUBLISH_ATTEMPTS,
            "una pregunta por intento, con tope"
        );
        assert_no_part_files(&dest);
    }

    #[test]
    fn extract_cancelar_durante_los_reintentos_de_publicacion_sale_limpio() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "in.zip", &[("dato.txt", b"del zip")]);
        let dest = dir.path().join("salida");
        let token = CancellationToken::new();
        let mut keep = |_: &ExtractConflictInfo<'_>| {
            token.cancel();
            ExtractConflict::KeepBoth
        };
        let r = extract_zip(
            &zip_path,
            &dest,
            &mut keep,
            &mut noop_progress(),
            &token,
            &AlwaysTaken,
        );
        assert!(matches!(r, Err(ArchiveError::Cancelled)));
        assert_no_part_files(&dest);
    }

    #[test]
    fn unique_path_trata_un_enlace_roto_como_ocupado() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("dato.txt");
        if !make_broken_symlink(dir.path(), &link) {
            return; // sin permiso para crear enlaces (Windows sin modo desarrollador)
        }
        assert!(!link.exists(), "exists() sigue el enlace roto");
        assert_eq!(unique_path(&link), dir.path().join("dato (2).txt"));
    }

    #[test]
    fn extract_keepboth_sobre_un_enlace_roto_publica_al_lado() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "in.zip", &[("dato.txt", b"del zip")]);
        let dest = dir.path().join("salida");
        std::fs::create_dir_all(&dest).unwrap();
        let link = dest.join("dato.txt");
        if !make_broken_symlink(&dest, &link) {
            return;
        }
        let token = CancellationToken::new();
        let mut keep = |_: &ExtractConflictInfo<'_>| ExtractConflict::KeepBoth;
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut keep,
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        assert_eq!(items[0].outcome, ArchiveOutcome::Done);
        assert_eq!(items[0].path, dest.join("dato (2).txt"));
        assert!(
            std::fs::symlink_metadata(&link).is_ok(),
            "el enlace sigue ahí"
        );
        assert_no_part_files(&dest);
    }

    /// Crea en `link` un enlace simbólico a un archivo inexistente de `dir`. `false` si el sistema
    /// no lo permite (en Windows exige modo desarrollador o privilegios): el test se salta.
    fn make_broken_symlink(dir: &Path, link: &Path) -> bool {
        let missing = dir.join("no-existe.txt");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&missing, link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&missing, link);
        match made {
            Ok(()) => true,
            Err(e) => {
                eprintln!("se salta: no se pudo crear el enlace ({e})");
                false
            }
        }
    }

    #[test]
    fn extract_no_pisa_un_destino_que_aparece_justo_antes_de_publicar() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "in.zip", &[("dato.txt", b"del zip")]);
        let dest = dir.path().join("salida");
        let token = CancellationToken::new();
        let mut asked = 0;
        let mut skip = |_: &ExtractConflictInfo<'_>| {
            asked += 1;
            ExtractConflict::Skip
        };
        let racer = AppearsJustBeforePublish {
            done: Default::default(),
        };
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut skip,
            &mut noop_progress(),
            &token,
            &racer,
        )
        .unwrap();
        assert_eq!(
            asked, 1,
            "el rename sin reemplazo lo detectó y se volvió a preguntar"
        );
        assert_eq!(items[0].outcome, ArchiveOutcome::Skipped);
        assert_eq!(
            std::fs::read(dest.join("dato.txt")).unwrap(),
            b"concurrente",
            "el archivo que apareció queda intacto"
        );
        assert_no_part_files(&dest);
    }

    #[test]
    fn extract_entrada_de_nombre_largo_usa_un_temporal_corto() {
        // 250 caracteres: `.<nombre>.naygo-part-1` pasaría de 255 y el temporal no se podría
        // crear, aunque el nombre final sí cabe.
        let name = format!("{}.txt", "n".repeat(246));
        assert_eq!(name.len(), 250);
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "in.zip", &[(name.as_str(), b"largo")]);
        let dest = dir.path().join("salida");
        let token = CancellationToken::new();
        let items = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        assert_eq!(items[0].outcome, ArchiveOutcome::Done, "{:?}", items[0]);
        assert_eq!(std::fs::read(dest.join(&name)).unwrap(), b"largo");
        assert_no_part_files(&dest);
    }

    #[test]
    fn extract_sobrescribir_con_nombre_largo_conserva_el_original_si_cancela() {
        let name = format!("{}.bin", "m".repeat(246));
        let dir = tempfile::tempdir().unwrap();
        let big = vec![7u8; 512 * 1024];
        let zip_path = make_zip(dir.path(), "in.zip", &[(name.as_str(), big.as_slice())]);
        let dest = dir.path().join("salida");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join(&name), b"original").unwrap();
        let token = CancellationToken::new();
        let mut progress = |done: u64, total: u64| {
            if done > 0 && done < total {
                token.cancel();
            }
        };
        let r = extract_zip(
            &zip_path,
            &dest,
            &mut always_overwrite(),
            &mut progress,
            &token,
            &crate::ops::NativeNoReplaceRename,
        );
        assert!(matches!(r, Err(ArchiveError::Cancelled)));
        assert_eq!(std::fs::read(dest.join(&name)).unwrap(), b"original");
        assert_no_part_files(&dest);
    }

    #[test]
    fn nombre_del_temporal_respeta_el_largo_maximo_de_componente() {
        assert_eq!(part_file_name("a.txt", 3), ".a.txt.naygo-part-3");
        let long = "x".repeat(250);
        assert_eq!(part_file_name(&long, 1), ".naygo-part-1");
        let fits = "y".repeat(255 - 1 - PART_MARKER.len() - 3);
        let part = part_file_name(&fits, 999);
        assert!(part.starts_with(".y"), "justo en el límite usa el largo");
        assert_eq!(part.encode_utf16().count(), 255);
    }

    #[test]
    fn el_temporal_se_puede_forzar_a_disco_antes_de_reemplazar() {
        // M-3: `sync_part_file` reabre con escritura (FlushFileBuffers en Windows lo exige).
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join(".x.naygo-part-1");
        std::fs::write(&part, b"datos").unwrap();
        sync_part_file(&part).unwrap();
        assert!(sync_part_file(&dir.path().join("no-existe")).is_err());
    }

    #[test]
    fn extract_destino_que_aparece_se_vuelve_a_preguntar_skip() {
        let (_dir, dest, r, asked) = extract_with_late_arrival(ExtractConflict::Skip);
        let items = r.unwrap();
        assert_eq!(asked, 1, "se pregunta antes de publicar");
        assert_eq!(items[0].outcome, ArchiveOutcome::Skipped);
        assert!(!items[0].created);
        assert_eq!(
            std::fs::read(dest.join("dato.bin")).unwrap(),
            b"llego despues"
        );
        assert_no_part_files(&dest);
    }

    #[test]
    fn extract_destino_que_aparece_se_vuelve_a_preguntar_keepboth() {
        let (_dir, dest, r, _) = extract_with_late_arrival(ExtractConflict::KeepBoth);
        let items = r.unwrap();
        assert_eq!(items[0].path, dest.join("dato (2).bin"));
        assert!(items[0].created);
        assert_eq!(
            std::fs::read(dest.join("dato.bin")).unwrap(),
            b"llego despues"
        );
        assert_eq!(
            std::fs::read(dest.join("dato (2).bin")).unwrap().len(),
            512 * 1024
        );
        assert_no_part_files(&dest);
    }

    #[test]
    fn extract_destino_que_aparece_se_vuelve_a_preguntar_cancel() {
        let (_dir, dest, r, _) = extract_with_late_arrival(ExtractConflict::Cancel);
        assert!(matches!(r, Err(ArchiveError::Cancelled)));
        assert_eq!(
            std::fs::read(dest.join("dato.bin")).unwrap(),
            b"llego despues"
        );
        assert_no_part_files(&dest);
    }

    #[test]
    fn extract_destino_que_aparece_se_vuelve_a_preguntar_overwrite() {
        let (_dir, dest, r, _) = extract_with_late_arrival(ExtractConflict::Overwrite);
        let items = r.unwrap();
        assert_eq!(items[0].outcome, ArchiveOutcome::Done);
        assert!(!items[0].created, "lo reemplazado no lo creó la op");
        assert_eq!(
            std::fs::read(dest.join("dato.bin")).unwrap().len(),
            512 * 1024
        );
        assert_no_part_files(&dest);
    }

    #[test]
    fn extract_overwrite_elegido_no_vuelve_a_preguntar() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = make_zip(dir.path(), "z.zip", &[("dato.txt", b"nuevo")]);
        let dest = dir.path().join("d");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("dato.txt"), b"viejo").unwrap();
        let token = CancellationToken::new();
        let mut asked = 0usize;
        let mut on_conflict = |_: &ExtractConflictInfo<'_>| {
            asked += 1;
            ExtractConflict::Overwrite
        };
        extract_zip(
            &zip_path,
            &dest,
            &mut on_conflict,
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        assert_eq!(asked, 1);
        assert_eq!(std::fs::read(dest.join("dato.txt")).unwrap(), b"nuevo");
    }

    #[test]
    fn extract_conflicto_informa_los_datos_de_la_entrada() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("z.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let when = zip::DateTime::from_date_and_time(2024, 3, 15, 10, 30, 20).unwrap();
            let opts = zip::write::SimpleFileOptions::default().last_modified_time(when);
            z.start_file("sub/dato.txt", opts).unwrap();
            z.write_all(b"contenido nuevo").unwrap();
            z.finish().unwrap();
        }
        let dest = dir.path().join("d");
        std::fs::create_dir_all(dest.join("sub")).unwrap();
        std::fs::write(dest.join("sub/dato.txt"), b"viejo").unwrap();
        let token = CancellationToken::new();
        let mut seen = Vec::new();
        let mut on_conflict = |info: &ExtractConflictInfo<'_>| {
            seen.push((
                info.target.to_path_buf(),
                info.entry_name.to_path_buf(),
                info.size,
                info.modified_wall_clock,
                info.is_dir,
            ));
            ExtractConflict::Skip
        };
        extract_zip(
            &zip_path,
            &dest,
            &mut on_conflict,
            &mut noop_progress(),
            &token,
            &crate::ops::NativeNoReplaceRename,
        )
        .unwrap();
        assert_eq!(
            seen,
            vec![(
                dest.join("sub/dato.txt"),
                PathBuf::from("sub/dato.txt"),
                "contenido nuevo".len() as u64,
                // 2024-03-15 10:30:20 leída tal cual (hora de pared, sin zona).
                Some(1_710_498_620),
                false,
            )]
        );
    }

    #[test]
    fn dos_wall_clock_lee_los_campos_tal_cual() {
        let epoch_dos = zip::DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0).unwrap();
        assert_eq!(dos_wall_clock_secs(epoch_dos), Some(315_532_800));
        let leap = zip::DateTime::from_date_and_time(2000, 2, 29, 23, 59, 58).unwrap();
        assert_eq!(dos_wall_clock_secs(leap), Some(951_868_798));
    }
}
