// Naygo — deshacer operaciones: inversos, validación y re-emisión como OpRequests.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! R2: a partir de una operación TERMINADA (`OpRequest` original + `OpSummary` con
//! los destinos reales por ítem) se construye su INVERSO como `Vec<UndoAction>`.
//! Deshacer = validar que el inverso aún aplica (las rutas existen, nada ocupado) y
//! re-emitirlo como `OpRequest`s normales: corre por el mismo motor de ops (progreso,
//! cancelación, panel). Deshacer una copia/creación manda a PAPELERA sólo los archivos que la
//! operación creó (nunca borra permanente); las carpetas se quitan únicamente si quedaron vacías,
//! y lo que ya existía (carpetas reutilizadas, archivos sobrescritos) se deja. Una huella tomada al
//! publicar cada archivo impide tocar otro archivo que después ocupó la misma ruta. Los elementos
//! enviados a Papelera se restauran por su ubicación y nombre originales mediante el namespace
//! Shell de Windows.

use super::{ConflictPolicy, DestFingerprint, DestState, OpKind, OpOutcome, OpRequest, OpSummary};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Una acción inversa concreta.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UndoAction {
    /// Devolver `now` a `back_to` (inverso de mover Y de renombrar). `expected` es la huella del
    /// archivo tal como quedó en `now` tras la operación: si ya no coincide, `now` es otro archivo
    /// y no se devuelve. `None` en carpetas y en historiales previos (sólo se exige que exista).
    MoveBack {
        now: PathBuf,
        back_to: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected: Option<DestFingerprint>,
    },
    /// Recrear VACÍA la carpeta `back_to` que un Move por pasos retiró del origen. La carpeta del
    /// destino nunca se mueve como unidad: pudo existir antes (fusión, con contenido del usuario)
    /// o contener lo que el usuario agregó después. Su contenido movido vuelve con sus propios
    /// `MoveBack`.
    RestoreDir { back_to: PathBuf },
    /// Carpeta movida como unidad que después recibió contenido de otro origen de la misma
    /// operación: su contenido propio no quedó registrado, así que no hay un inverso seguro.
    /// `validate` siempre la rechaza con el motivo.
    Incomplete { path: PathBuf },
    /// Mandar a la papelera algo que la op creó (inverso de copiar/crear). `expected` es la
    /// huella del archivo publicado: si la ruta tiene ahora otro archivo, no se toca. `None` en lo
    /// que no es archivo y en historiales previos (sólo se exige que exista).
    TrashCreated {
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected: Option<DestFingerprint>,
    },
    /// Archivo que la op escribió SOBRE otro que ya existía: el anterior ya no existe y no se
    /// puede devolver, y mandar a la Papelera el nuevo dejaría la ruta vacía. Se deja como está;
    /// sólo informa (`validate` lo acepta y `to_requests` no pide nada).
    KeptReplaced { path: PathBuf },
    /// Carpeta que la op creó: se quita sólo si quedó vacía, después de deshacer su contenido y
    /// de la más profunda a la menos profunda. Con contenido (p. ej. algo que el usuario agregó
    /// después) se deja sin error.
    RemoveDirIfEmpty { path: PathBuf },
    /// Restaurar desde Papelera a la ruta original.
    RestoreTrash {
        original: PathBuf,
        /// Ubicación interna de la entrada en Papelera (Linux: `Trash/files`; Windows: el `$R…`
        /// físico) para restaurar sin ambigüedad aunque haya otras con el mismo nombre.
        #[serde(default)]
        trashed_path: Option<PathBuf>,
    },
}

/// Una operación deshecha-ble del historial.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UndoEntry {
    pub id: u64,
    /// Etiqueta humana de la op original (p. ej. "Mover → D:\\x").
    pub label: String,
    /// Momento de término (epoch secs; la UI lo formatea).
    pub when_epoch_secs: u64,
    pub actions: Vec<UndoAction>,
    /// Ya se deshizo (no se ofrece de nuevo; v1 sin redo).
    pub undone: bool,
}

/// ¿La acción hace algo al deshacer? `KeptReplaced` sólo informa.
fn is_actionable(action: &UndoAction) -> bool {
    !matches!(action, UndoAction::KeptReplaced { .. })
}

/// `RemoveDirIfEmpty` de las carpetas dadas, de la más profunda a la menos profunda (a igual
/// profundidad, en orden inverso de ejecución), sin repetir rutas.
fn remove_dirs_deepest_first(dirs: Vec<PathBuf>) -> Vec<UndoAction> {
    let mut seen = HashSet::new();
    let mut dirs: Vec<PathBuf> = dirs
        .into_iter()
        .rev()
        .filter(|dir| seen.insert(crate::path_identity::key(dir)))
        .collect();
    // Orden estable: dentro de la misma profundidad se conserva el orden inverso de ejecución.
    dirs.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
    dirs.into_iter()
        .map(|path| UndoAction::RemoveDirIfEmpty { path })
        .collect()
}

/// Construye el inverso de una op terminada. `None` = esa op no es deshacible
/// (Delete, nada terminó `Done`, o lo hecho no se puede deshacer: sólo carpetas que ya
/// existían o archivos que sobrescribieron a otros).
pub fn build_undo(req: &OpRequest, summary: &OpSummary) -> Option<Vec<UndoAction>> {
    // Ítems que efectivamente se concretaron, en orden de proceso (con destino REAL y
    // origen explícito).
    let done: Vec<&super::OpItem> = summary
        .items
        .iter()
        .filter(|i| matches!(i.outcome, OpOutcome::Done))
        .collect();
    if done.is_empty() {
        return None;
    }
    let actions: Vec<UndoAction> = match &req.kind {
        OpKind::Rename { .. } => {
            let from = req.sources.first()?;
            let to = &done.first()?.dest;
            vec![UndoAction::MoveBack {
                now: to.clone(),
                back_to: from.clone(),
                expected: done.first()?.dest_fingerprint,
            }]
        }
        OpKind::Move => {
            // Provenance EXPLÍCITA: cada `OpItem` Done trae su destino REAL (`dest`) y su origen
            // REAL (`src`). Deshacer = devolver cada archivo movido de su `dest` a su `src`. No se
            // re-deriva el origen por nombre+orden (heurística que fallaba con carpetas: una
            // carpeta produce un paso por descendiente, así que hay muchos más ítems que `sources`
            // y el índice se desincronizaba, emitiendo MoveBack a rutas cruzadas).
            //
            // Carpetas de un Move POR PASOS (`summary.stepwise_dirs`, por par origen/destino):
            // `RestoreDir`, nunca `MoveBack`. Sólo una carpeta movida con un único rename vuelve
            // como unidad. Si una de ésas tiene ítems de la misma operación dentro (otro origen
            // se fusionó en ella), su contenido propio no está registrado y no se puede separar:
            // `Incomplete` bloquea el deshacer con el motivo, en vez de dejarlo a medias.
            //
            // Orden INVERSO al de ejecución: para árboles anidados, devolver primero los
            // descendientes y al final la carpeta contenedora es lo más seguro.
            let key = |p: &Path| crate::path_identity::key(p);
            let stepwise: HashSet<_> = summary
                .stepwise_dirs
                .iter()
                .map(|(from, to)| (key(from), key(to)))
                .collect();
            let mut ancestors = HashSet::new();
            for item in done.iter().filter(|item| item.src.is_some()) {
                for ancestor in item.dest.ancestors().skip(1) {
                    // Si ya estaba, toda su cadena superior también: cortar evita O(n·prof²).
                    if !ancestors.insert(key(ancestor)) {
                        break;
                    }
                }
            }
            // La carpeta del destino que el paso creó (no la reutilizada de una fusión) se quita
            // al final si quedó vacía: así deshacer no deja carpetas vacías en el destino.
            let mut created_dirs = Vec::new();
            let mut acts: Vec<UndoAction> = done
                .iter()
                .filter_map(|item| {
                    let back_to = item.src.clone()?;
                    let dest_key = key(&item.dest);
                    Some(if stepwise.contains(&(key(&back_to), dest_key.clone())) {
                        if item.dest_state == DestState::Created {
                            created_dirs.push(item.dest.clone());
                        }
                        UndoAction::RestoreDir { back_to }
                    } else if ancestors.contains(&dest_key) {
                        UndoAction::Incomplete {
                            path: item.dest.clone(),
                        }
                    } else {
                        UndoAction::MoveBack {
                            now: item.dest.clone(),
                            back_to,
                            expected: item.dest_fingerprint,
                        }
                    })
                })
                .collect();
            acts.reverse();
            acts.extend(remove_dirs_deepest_first(created_dirs));
            acts
        }
        OpKind::BatchRename { new_names } => {
            // El plan pudo REORDENAR los pasos (dependencias de un shift), así que
            // el summary no sigue el orden de `sources`. Cada destino se reconoce
            // por su ruta esperada `parent(source)/new_name`; el inverso se emite
            // en ORDEN INVERSO de ejecución (deshacer un shift exige desandar al
            // revés: el último renombrado vuelve primero).
            let expected: Vec<(PathBuf, &PathBuf)> = req
                .sources
                .iter()
                .zip(new_names)
                .filter_map(|(src, name)| src.parent().map(|p| (p.join(name), src)))
                .collect();
            let mut acts: Vec<UndoAction> = done
                .iter()
                .filter_map(|item| {
                    let dest = &item.dest;
                    let back = expected.iter().find(|(d, _)| d == dest).map(|(_, s)| *s)?;
                    Some(UndoAction::MoveBack {
                        now: dest.clone(),
                        back_to: back.clone(),
                        expected: item.dest_fingerprint,
                    })
                })
                .collect();
            acts.reverse();
            acts
        }
        OpKind::Copy | OpKind::Duplicate | OpKind::CreateDir { .. } | OpKind::CreateFile { .. } => {
            // Archivos creados → Papelera (con su huella); sobrescritos → se dejan (no hay cómo
            // devolver el anterior). Carpetas creadas → se quitan al final sólo si quedaron
            // vacías; las que ya existían (fusión, «Nueva carpeta» sobre una existente) no son de
            // esta op y no se tocan, ni siquiera si quedan vacías.
            let mut acts = Vec::new();
            let mut created_dirs = Vec::new();
            for item in done {
                match (item.is_dir, item.dest_state) {
                    (true, DestState::Created) => created_dirs.push(item.dest.clone()),
                    (true, DestState::Reused | DestState::Replaced) => {}
                    (false, DestState::Created) => acts.push(UndoAction::TrashCreated {
                        path: item.dest.clone(),
                        expected: item.dest_fingerprint,
                    }),
                    (false, DestState::Replaced) => acts.push(UndoAction::KeptReplaced {
                        path: item.dest.clone(),
                    }),
                    (false, DestState::Reused) => {}
                }
            }
            acts.extend(remove_dirs_deepest_first(created_dirs));
            acts
        }
        OpKind::Delete { .. } | OpKind::RemoveEmptyDirs => return None,
        // El deshacer de comprimir/extraer lo arma el worker de zip (ui-slint), NO build_undo.
        OpKind::Compress { .. } | OpKind::Extract => return None,
    };
    // Sin nada que hacer (sólo avisos de lo que se deja): no se ofrece un deshacer vacío.
    if actions.iter().any(is_actionable) {
        Some(actions)
    } else {
        None
    }
}

/// Motivo por el que un deshacer no se puede aplicar (la PRIMERA traba que encontró
/// [`validate`]). El core no conoce el idioma de la interfaz: la UI arma el texto con
/// [`UndoBlock::i18n_key`], que lleva los marcadores `{path}` (y `{error}` en
/// `CheckFailed`). `Display` da una versión en español sólo para logs y tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoBlock {
    /// Una carpeta movida como unidad recibió contenido de otro origen de la misma operación.
    Incomplete { path: PathBuf },
    /// La ruta a la que algo debe volver ya está ocupada.
    Occupied { path: PathBuf },
    /// Lo que había que devolver (o mandar a Papelera) ya no existe.
    Gone { path: PathBuf },
    /// En la ruta hay ahora otro archivo (su huella no es la que dejó la operación).
    Changed { path: PathBuf },
    /// No se pudo consultar la ruta (fail-closed). `detail` es el error del sistema.
    CheckFailed { path: PathBuf, detail: String },
    /// La carpeta que debe recibir lo que vuelve ya no existe (`path` es esa carpeta).
    MissingParent { path: PathBuf },
    /// Un nombre a recrear no es Unicode válido (UTF-16 con sustitutos sueltos en Windows,
    /// bytes no UTF-8 en Unix). Los pedidos del motor llevan los nombres nuevos como texto:
    /// recrearlo daría OTRO nombre (con U+FFFD) y un deshacer que dice haber funcionado.
    UnrepresentableName { path: PathBuf },
}

impl UndoBlock {
    /// Clave i18n del texto para el usuario.
    pub fn i18n_key(&self) -> &'static str {
        match self {
            Self::Incomplete { .. } => "undo.block.incomplete",
            Self::Occupied { .. } => "undo.block.occupied",
            Self::Gone { .. } => "undo.block.gone",
            Self::Changed { .. } => "undo.block.changed",
            Self::CheckFailed { .. } => "undo.block.check_failed",
            Self::MissingParent { .. } => "undo.block.missing_parent",
            Self::UnrepresentableName { .. } => "undo.block.unrepresentable_name",
        }
    }

    /// Ruta a la que se refiere el motivo (el `{path}` del texto).
    pub fn path(&self) -> &Path {
        match self {
            Self::Incomplete { path }
            | Self::Occupied { path }
            | Self::Gone { path }
            | Self::Changed { path }
            | Self::CheckFailed { path, .. }
            | Self::MissingParent { path }
            | Self::UnrepresentableName { path } => path,
        }
    }

    /// Error del sistema (el `{error}` del texto), sólo en `CheckFailed`.
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::CheckFailed { detail, .. } => Some(detail),
            _ => None,
        }
    }
}

impl std::fmt::Display for UndoBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let path = self.path().display();
        match self {
            Self::Incomplete { .. } => write!(
                f,
                "no se puede deshacer con seguridad: {path} recibió contenido de otro origen de \
                 la misma operación"
            ),
            Self::Occupied { .. } => write!(f, "el destino está ocupado: {path}"),
            Self::Gone { .. } => write!(f, "ya no existe: {path}"),
            Self::Changed { .. } => write!(f, "cambió desde la operación: {path}"),
            Self::CheckFailed { detail, .. } => {
                write!(f, "no se pudo comprobar el destino {path}: {detail}")
            }
            Self::MissingParent { .. } => {
                write!(f, "la carpeta de destino ya no existe: {path}")
            }
            Self::UnrepresentableName { .. } => {
                write!(f, "el nombre no se puede recrear sin cambiarlo: {path}")
            }
        }
    }
}

/// Traba estándar de "la carpeta de destino ya no existe" para `back_to`.
fn missing_parent(back_to: &Path) -> UndoBlock {
    UndoBlock::MissingParent {
        path: back_to.parent().map(Path::to_path_buf).unwrap_or_default(),
    }
}

/// ¿`path` sigue siendo lo que dejó la operación? Con huella, la ruta debe existir (sin seguir
/// enlaces) y tener exactamente esa huella; si no se puede leer, se bloquea (fail-closed). Sin
/// huella (carpetas, historiales previos) basta con que exista, como antes.
fn check_identity(path: &Path, expected: Option<&DestFingerprint>) -> Result<(), UndoBlock> {
    let Some(expected) = expected else {
        return if path.exists() {
            Ok(())
        } else {
            Err(UndoBlock::Gone {
                path: path.to_path_buf(),
            })
        };
    };
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if DestFingerprint::from_metadata(&metadata).as_ref() == Some(expected) => {
            Ok(())
        }
        Ok(_) => Err(UndoBlock::Changed {
            path: path.to_path_buf(),
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(UndoBlock::Gone {
            path: path.to_path_buf(),
        }),
        Err(error) => Err(UndoBlock::CheckFailed {
            path: path.to_path_buf(),
            detail: error.to_string(),
        }),
    }
}

/// Carpetas que este deshacer recrea en el origen (las `back_to` de sus `RestoreDir`).
fn recreated_dirs(actions: &[UndoAction]) -> HashSet<crate::path_identity::PathIdentityKey> {
    actions
        .iter()
        .filter_map(|action| match action {
            UndoAction::RestoreDir { back_to } => Some(crate::path_identity::key(back_to)),
            _ => None,
        })
        .collect()
}

/// ¿El inverso aún aplica? Devuelve `Err(motivo)` con la PRIMERA traba encontrada
/// (ver [`UndoBlock`]).
/// Es la guarda que hace seguro deshacer fuera de orden: si un paso intermedio dejó
/// las rutas en otro estado, acá se detecta y el deshacer se bloquea con explicación.
/// Es consciente de la SECUENCIA:
/// - un destino ocupado se acepta si una acción anterior de la misma lista lo libera
///   (deshacer un shift de batch-rename);
/// - una carpeta origen que ya no existe se acepta si la recrea el propio deshacer (un
///   `RestoreDir` de la misma lista).
///
/// Nunca acepta pisar nada: cada elemento que vuelve exige su ruta original libre, y una
/// carpeta a recrear exige que su ruta esté libre o sea ya una carpeta real (no un archivo ni un
/// enlace). Lo que se devuelve o se manda a Papelera con huella debe seguir siendo el mismo
/// archivo (`Changed` si no). Si no se puede consultar la ruta, se bloquea (fail-closed).
///
/// `KeptReplaced` y `RemoveDirIfEmpty` no bloquean: el primero sólo informa y el segundo se
/// comprueba al ejecutarse (una carpeta con contenido o ausente se deja sin error).
pub fn validate(actions: &[UndoAction]) -> Result<(), UndoBlock> {
    // Sin inverso seguro: el motivo va primero, antes que cualquier traba de rutas.
    if let Some(UndoAction::Incomplete { path }) = actions
        .iter()
        .find(|action| matches!(action, UndoAction::Incomplete { .. }))
    {
        return Err(UndoBlock::Incomplete { path: path.clone() });
    }
    // Un nombre que el motor no puede recibir sin perderlo: se bloquea en vez de recrear otro.
    if let Some(path) = unrepresentable_name(actions) {
        return Err(UndoBlock::UnrepresentableName { path });
    }
    let key = |p: &Path| crate::path_identity::key(p);
    let recreated = recreated_dirs(actions);
    let parent_ready = |back_to: &Path| {
        back_to
            .parent()
            .is_some_and(|p| p.exists() || recreated.contains(&key(p)))
    };
    let mut freed = HashSet::new();
    for a in actions {
        match a {
            UndoAction::RestoreDir { back_to } => {
                match std::fs::symlink_metadata(back_to) {
                    // Ya hay una carpeta real: el contenido vuelve dentro de ella.
                    Ok(meta) if meta.is_dir() && !super::plan::is_link_like(&meta) => {}
                    Ok(_) => {
                        return Err(UndoBlock::Occupied {
                            path: back_to.clone(),
                        });
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(UndoBlock::CheckFailed {
                            path: back_to.clone(),
                            detail: error.to_string(),
                        });
                    }
                }
                if !parent_ready(back_to) {
                    return Err(missing_parent(back_to));
                }
            }
            UndoAction::MoveBack {
                now,
                back_to,
                expected,
            } => {
                check_identity(now, expected.as_ref())?;
                // Ocupado de verdad: existe Y no lo libera un paso previo de esta
                // misma secuencia Y no es el propio archivo (cambio de mayúsculas).
                if back_to.exists() && !freed.contains(&key(back_to)) && key(now) != key(back_to) {
                    return Err(UndoBlock::Occupied {
                        path: back_to.clone(),
                    });
                }
                freed.insert(key(now));
                if !parent_ready(back_to) {
                    return Err(missing_parent(back_to));
                }
            }
            UndoAction::TrashCreated { path, expected } => {
                check_identity(path, expected.as_ref())?;
            }
            // Ya se rechazó antes de recorrer la secuencia.
            UndoAction::Incomplete { .. } => {}
            UndoAction::KeptReplaced { .. } | UndoAction::RemoveDirIfEmpty { .. } => {}
            UndoAction::RestoreTrash { original, .. } => {
                if original.exists() {
                    return Err(UndoBlock::Occupied {
                        path: original.clone(),
                    });
                }
                if !original.parent().is_some_and(|p| p.exists()) {
                    return Err(missing_parent(original));
                }
            }
        }
    }
    Ok(())
}

/// Carpetas a recrear que nada más del deshacer crea por su cuenta (las que no contienen el
/// destino de otra acción: esas las crea el `Move` de su contenido). Cada una se crea desde su
/// ancestro más alto que NO se recrea (ya existe: lo comprobó `validate`), con el tramo faltante
/// como componentes nativos; así los pedidos no dependen del orden en que corran.
///
/// Devuelve `(base, componentes)`. `validate` y [`restore_dir_requests`] usan este mismo cálculo,
/// así lo que se valida es exactamente lo que se pide.
fn restore_dir_plans(actions: &[UndoAction]) -> Vec<(PathBuf, Vec<std::ffi::OsString>)> {
    let key = |p: &Path| crate::path_identity::key(p);
    let recreated = recreated_dirs(actions);
    let mut has_inner = HashSet::new();
    for action in actions {
        let target = match action {
            UndoAction::MoveBack { back_to, .. } | UndoAction::RestoreDir { back_to } => back_to,
            _ => continue,
        };
        for ancestor in target.ancestors().skip(1) {
            if !has_inner.insert(key(ancestor)) {
                break;
            }
        }
    }
    let mut plans = Vec::new();
    for action in actions {
        let UndoAction::RestoreDir { back_to } = action else {
            continue;
        };
        if has_inner.contains(&key(back_to)) {
            continue;
        }
        let mut base = back_to.as_path();
        let mut parts = Vec::new();
        while let (Some(parent), Some(name)) = (base.parent(), base.file_name()) {
            parts.push(name.to_os_string());
            base = parent;
            if !recreated.contains(&key(base)) {
                break;
            }
        }
        if parts.is_empty() {
            continue;
        }
        parts.reverse();
        plans.push((base.to_path_buf(), parts));
    }
    plans
}

/// Nombre nuevo de un `MoveBack` que vuelve con OTRO nombre (deshacer un rename): el motor lo
/// recibe como texto. `None` si conserva el nombre (viaja como ruta nativa en un `Move`).
fn renamed_back_name(now: &Path, back_to: &Path) -> Option<std::ffi::OsString> {
    if now.file_name() == back_to.file_name() {
        None
    } else {
        back_to.file_name().map(std::ffi::OsStr::to_os_string)
    }
}

/// Primera ruta cuyo nombre el deshacer tendría que pasar como texto al motor y no es Unicode
/// válido. Las rutas que viajan nativas (orígenes y carpetas de un `Move`, Papelera) no cuentan.
fn unrepresentable_name(actions: &[UndoAction]) -> Option<PathBuf> {
    for (base, parts) in restore_dir_plans(actions) {
        if parts.iter().any(|part| part.to_str().is_none()) {
            return Some(parts.iter().fold(base, |path, part| path.join(part)));
        }
    }
    actions.iter().find_map(|action| match action {
        UndoAction::MoveBack { now, back_to, .. } => renamed_back_name(now, back_to)
            .filter(|name| name.to_str().is_none())
            .map(|_| back_to.clone()),
        _ => None,
    })
}

/// `CreateDir` para cada plan de [`restore_dir_plans`]. Un plan con un nombre que no es Unicode
/// válido no se pide: crearía otra carpeta (`validate` ya bloquea ese deshacer).
fn restore_dir_requests(actions: &[UndoAction]) -> Vec<OpRequest> {
    restore_dir_plans(actions)
        .into_iter()
        .filter_map(|(base, parts)| {
            let names: Option<Vec<&str>> = parts.iter().map(|part| part.to_str()).collect();
            Some(OpRequest {
                kind: OpKind::CreateDir {
                    name: names?.join("/"),
                },
                sources: Vec::new(),
                dest_dir: Some(base),
                conflict: ConflictPolicy::Skip,
            })
        })
        .collect()
}

/// Re-emite el inverso como `OpRequest`s normales para el motor de ops (nada si
/// [`validate`] lo bloquearía por un nombre que no es Unicode válido):
/// - `MoveBack` con el MISMO nombre → Move agrupado por carpeta de destino.
/// - `MoveBack` con nombre distinto en la misma carpeta (deshacer renames) → UN `BatchRename`
///   con todos los pares EN ORDEN (build_undo ya los emitió en orden seguro; con uno solo,
///   un Rename simple).
/// - `MoveBack` con nombre distinto en OTRA carpeta → un `Rename` con `dest_dir` por ítem: un
///   rename sin reemplazo directo a `back_to` (entre volúmenes falla sin tocar nada).
/// - `TrashCreated` → un único Delete a papelera.
/// - `RemoveDirIfEmpty` → un único `RemoveEmptyDirs`, el ÚLTIMO pedido (de la carpeta más
///   profunda a la menos profunda): debe correr cuando ya terminaron los demás, o encontrará las
///   carpetas con contenido y las dejará.
/// - `KeptReplaced` → nada (sólo informa).
///
/// - `RestoreDir` → `CreateDir` sólo para las carpetas que ninguna otra acción recrea (ver
///   [`restore_dir_requests`]). La carpeta del destino queda en su lugar, así nunca se arrastra
///   contenido ajeno a la operación.
///
/// Conflictos: `Skip` (deshacer jamás pisa nada; `validate` ya chequeó).
pub fn to_requests(actions: &[UndoAction]) -> Vec<OpRequest> {
    // Todo o nada: si un nombre no se puede pedir sin cambiarlo, no se pide ninguna parte (un
    // deshacer a medias es peor que uno bloqueado). `validate` ya lo rechaza con el motivo.
    if unrepresentable_name(actions).is_some() {
        return Vec::new();
    }
    let mut moves: std::collections::BTreeMap<PathBuf, Vec<PathBuf>> =
        std::collections::BTreeMap::new();
    let mut rename_pairs: Vec<(PathBuf, String)> = Vec::new();
    let mut cross_renames: Vec<OpRequest> = Vec::new();
    let mut trash: Vec<PathBuf> = Vec::new();
    let mut empty_dirs: Vec<PathBuf> = Vec::new();
    for a in actions {
        match a {
            UndoAction::RestoreDir { .. }
            | UndoAction::Incomplete { .. }
            | UndoAction::KeptReplaced { .. } => {}
            UndoAction::RemoveDirIfEmpty { path } => empty_dirs.push(path.clone()),
            UndoAction::MoveBack { now, back_to, .. } => {
                let new_name = renamed_back_name(now, back_to);
                if new_name.is_none() {
                    if let Some(parent) = back_to.parent() {
                        moves
                            .entry(parent.to_path_buf())
                            .or_default()
                            .push(now.clone());
                    }
                } else if let (Some(name), Some(parent)) = (
                    // Un nombre que no es Unicode válido no se pide (renombraría a otro nombre;
                    // `validate` ya bloquea ese deshacer).
                    new_name.as_deref().and_then(std::ffi::OsStr::to_str),
                    back_to.parent(),
                ) {
                    let name = name.to_string();
                    if now.parent().map(crate::path_identity::key)
                        == Some(crate::path_identity::key(parent))
                    {
                        // Deshacer un Rename: misma carpeta, nombre original.
                        rename_pairs.push((now.clone(), name));
                    } else {
                        // Cambia de carpeta Y de nombre (deshacer un Move cuyo conflicto se
                        // resolvió renombrando): un Rename hacia la carpeta original, que llega
                        // exactamente a `back_to` (lo que `validate` comprobó).
                        cross_renames.push(OpRequest {
                            kind: OpKind::Rename { new_name: name },
                            sources: vec![now.clone()],
                            dest_dir: Some(parent.to_path_buf()),
                            conflict: ConflictPolicy::Skip,
                        });
                    }
                }
            }
            UndoAction::TrashCreated { path, .. } => trash.push(path.clone()),
            // La restauración la ejecuta el Shell: no se puede reexpresar como
            // `OpRequest` sin perder la identidad del ítem dentro de Papelera.
            UndoAction::RestoreTrash { .. } => {}
        }
    }
    let mut reqs: Vec<OpRequest> = restore_dir_requests(actions);
    for (dest, sources) in moves {
        reqs.push(OpRequest {
            kind: OpKind::Move,
            sources,
            dest_dir: Some(dest),
            conflict: ConflictPolicy::Skip,
        });
    }
    reqs.extend(cross_renames);
    match rename_pairs.len() {
        0 => {}
        1 => {
            let (now, name) = rename_pairs.remove(0);
            reqs.push(OpRequest {
                kind: OpKind::Rename { new_name: name },
                sources: vec![now],
                dest_dir: None,
                conflict: ConflictPolicy::Skip,
            });
        }
        _ => {
            let (sources, new_names) = rename_pairs.into_iter().unzip();
            reqs.push(OpRequest {
                kind: OpKind::BatchRename { new_names },
                sources,
                dest_dir: None,
                conflict: ConflictPolicy::Skip,
            });
        }
    }
    if !trash.is_empty() {
        reqs.push(OpRequest {
            kind: OpKind::Delete { to_trash: true },
            sources: trash,
            dest_dir: None,
            conflict: ConflictPolicy::Skip,
        });
    }
    if !empty_dirs.is_empty() {
        // `build_undo` ya las ordenó; se reordena igual por si la lista viene de otro lado.
        empty_dirs.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
        reqs.push(OpRequest {
            kind: OpKind::RemoveEmptyDirs,
            sources: empty_dirs,
            dest_dir: None,
            conflict: ConflictPolicy::Skip,
        });
    }
    reqs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    /// Summary SIN origen explícito (`src: None`). Sirve a las ramas que no usan `src`
    /// (Rename, BatchRename, Copy): emparejan por destino/nombre esperado.
    fn summary(items: Vec<(&str, OpOutcome)>) -> OpSummary {
        OpSummary {
            items: items
                .into_iter()
                .map(|(dest, o)| super::super::OpItem::new(p(dest), o, None))
                .collect(),
            ..Default::default()
        }
    }

    /// Summary CON origen explícito por ítem `(dest, outcome, src)`. Es lo que produce el
    /// motor para un Move (cada paso registra su `step.from`); deshacer Move se apoya en
    /// este `src`.
    fn summary_move(items: Vec<(&str, OpOutcome, &str)>) -> OpSummary {
        OpSummary {
            items: items
                .into_iter()
                .map(|(dest, o, src)| super::super::OpItem::new(p(dest), o, Some(p(src))))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn rename_se_invierte_como_moveback() {
        let req = OpRequest {
            kind: OpKind::Rename {
                new_name: "b.txt".into(),
            },
            sources: vec![p("D:/x/a.txt")],
            dest_dir: None,
            conflict: ConflictPolicy::Overwrite,
        };
        let s = summary(vec![("D:/x/b.txt", OpOutcome::Done)]);
        let acts = build_undo(&req, &s).expect("deshacible");
        assert_eq!(
            acts,
            vec![UndoAction::MoveBack {
                now: p("D:/x/b.txt"),
                back_to: p("D:/x/a.txt"),
                expected: None,
            }]
        );
    }

    #[test]
    fn move_devuelve_solo_los_done_a_su_origen_explicito() {
        let req = OpRequest {
            kind: OpKind::Move,
            sources: vec![p("D:/a/uno.txt"), p("D:/a/dos.txt"), p("D:/a/tres.txt")],
            dest_dir: Some(p("D:/b")),
            conflict: ConflictPolicy::Skip,
        };
        // dos.txt quedó Skipped (conflicto); uno y tres se movieron. El motor registró el
        // ORIGEN de cada paso, así que deshacer no depende del orden de `sources`.
        let s = summary_move(vec![
            ("D:/b/uno.txt", OpOutcome::Done, "D:/a/uno.txt"),
            ("D:/b/dos.txt", OpOutcome::Skipped, "D:/a/dos.txt"),
            ("D:/b/tres.txt", OpOutcome::Done, "D:/a/tres.txt"),
        ]);
        let acts = build_undo(&req, &s).expect("deshacible");
        // Inverso en orden inverso de ejecución: tres (último Done) vuelve primero, luego uno.
        // El Skipped (dos) no genera ninguna acción.
        assert_eq!(
            acts,
            vec![
                UndoAction::MoveBack {
                    now: p("D:/b/tres.txt"),
                    back_to: p("D:/a/tres.txt"),
                    expected: None,
                },
                UndoAction::MoveBack {
                    now: p("D:/b/uno.txt"),
                    back_to: p("D:/a/uno.txt"),
                    expected: None,
                },
            ]
        );
    }

    #[test]
    fn undo_move_de_carpeta_devuelve_cada_archivo_a_su_origen() {
        // Mover una CARPETA `dir/` con 2 archivos dentro. El plan expande la carpeta en un paso por
        // el directorio + un paso por cada descendiente, así que el summary trae MÁS ítems que
        // `sources` (acá: 3 Done para 1 source). La heurística vieja (un Done por source, en orden)
        // se desincronizaba y emitía MoveBack a rutas cruzadas. Con provenance explícita, cada
        // archivo vuelve a SU origen real, sin importar la cantidad de ítems ni el orden.
        let req = OpRequest {
            kind: OpKind::Move,
            sources: vec![p("D:/origen/dir")],
            dest_dir: Some(p("D:/destino")),
            conflict: ConflictPolicy::Skip,
        };
        // Pasos tal como los emite el motor para una carpeta: el dir y luego sus archivos, cada uno
        // con su `src` real; la carpeta, anotada como recorrida por pasos.
        let mut s = summary_move(vec![
            ("D:/destino/dir", OpOutcome::Done, "D:/origen/dir"),
            (
                "D:/destino/dir/a.txt",
                OpOutcome::Done,
                "D:/origen/dir/a.txt",
            ),
            (
                "D:/destino/dir/b.txt",
                OpOutcome::Done,
                "D:/origen/dir/b.txt",
            ),
        ]);
        s.stepwise_dirs = vec![(p("D:/origen/dir"), p("D:/destino/dir"))];
        let acts = build_undo(&req, &s).expect("deshacible");
        // Cada archivo (y la carpeta) vuelve EXACTAMENTE a su origen; en orden inverso de ejecución
        // (los archivos antes que el contenedor). La carpeta que el Move creó en el destino se
        // quita al final, sólo si quedó vacía.
        assert_eq!(
            acts,
            vec![
                UndoAction::MoveBack {
                    now: p("D:/destino/dir/b.txt"),
                    back_to: p("D:/origen/dir/b.txt"),
                    expected: None,
                },
                UndoAction::MoveBack {
                    now: p("D:/destino/dir/a.txt"),
                    back_to: p("D:/origen/dir/a.txt"),
                    expected: None,
                },
                UndoAction::RestoreDir {
                    back_to: p("D:/origen/dir"),
                },
                UndoAction::RemoveDirIfEmpty {
                    path: p("D:/destino/dir"),
                },
            ]
        );
        // Y NINGÚN MoveBack apunta a una ruta cruzada (cada now y su back_to comparten file_name).
        for a in &acts {
            if let UndoAction::MoveBack { now, back_to, .. } = a {
                assert_eq!(
                    now.file_name(),
                    back_to.file_name(),
                    "el archivo debe volver a un origen con su mismo nombre, no a uno cruzado"
                );
            }
        }
    }

    #[test]
    fn undo_move_con_archivos_homonimos_de_carpetas_distintas() {
        // Dos sources con el MISMO file_name (`data.txt`) pero distinto padre (`x/` e `y/`), movidos
        // a un único destino donde el motor desambiguó el segundo a "data (2).txt" (conflict-rename).
        // La heurística vieja por file_name los confundía: ambos "data.txt" matcheaban contra
        // cualquier source. Con provenance explícita, cada uno vuelve a SU carpeta correcta.
        let req = OpRequest {
            kind: OpKind::Move,
            sources: vec![p("D:/x/data.txt"), p("D:/y/data.txt")],
            dest_dir: Some(p("D:/dst")),
            conflict: ConflictPolicy::Rename,
        };
        let s = summary_move(vec![
            ("D:/dst/data.txt", OpOutcome::Done, "D:/x/data.txt"),
            // El segundo chocó y el motor lo desambiguó: dest distinto, pero su src es el real.
            ("D:/dst/data (2).txt", OpOutcome::Done, "D:/y/data.txt"),
        ]);
        let acts = build_undo(&req, &s).expect("deshacible");
        // Orden inverso de ejecución: el de `y/` (último) primero. Cada uno a su PADRE correcto.
        assert_eq!(
            acts,
            vec![
                UndoAction::MoveBack {
                    now: p("D:/dst/data (2).txt"),
                    back_to: p("D:/y/data.txt"),
                    expected: None,
                },
                UndoAction::MoveBack {
                    now: p("D:/dst/data.txt"),
                    back_to: p("D:/x/data.txt"),
                    expected: None,
                },
            ]
        );
    }

    #[test]
    fn copy_se_invierte_a_papelera_y_delete_no_es_deshacible() {
        let req = OpRequest {
            kind: OpKind::Copy,
            sources: vec![p("D:/a/f.txt")],
            dest_dir: Some(p("D:/b")),
            conflict: ConflictPolicy::Skip,
        };
        let s = summary(vec![("D:/b/f.txt", OpOutcome::Done)]);
        assert_eq!(
            build_undo(&req, &s).expect("deshacible"),
            vec![UndoAction::TrashCreated {
                path: p("D:/b/f.txt"),
                expected: None,
            }]
        );

        let del = OpRequest {
            kind: OpKind::Delete { to_trash: true },
            sources: vec![p("D:/a/f.txt")],
            dest_dir: None,
            conflict: ConflictPolicy::Skip,
        };
        assert!(build_undo(&del, &summary(vec![("D:/a/f.txt", OpOutcome::Done)])).is_none());
    }

    #[test]
    fn sin_done_no_hay_deshacer() {
        let req = OpRequest {
            kind: OpKind::Copy,
            sources: vec![p("D:/a/f.txt")],
            dest_dir: Some(p("D:/b")),
            conflict: ConflictPolicy::Skip,
        };
        let s = summary(vec![("D:/b/f.txt", OpOutcome::Skipped)]);
        assert!(build_undo(&req, &s).is_none());
    }

    #[test]
    fn validate_detecta_origen_ausente_y_destino_ocupado() {
        let dir = tempfile::tempdir().unwrap();
        let now = dir.path().join("now.txt");
        let back = dir.path().join("back.txt");

        // `now` no existe aún → inválido.
        let acts = vec![UndoAction::MoveBack {
            now: now.clone(),
            back_to: back.clone(),
            expected: None,
        }];
        assert!(validate(&acts).is_err());

        // `now` existe y `back` libre → válido.
        std::fs::write(&now, "x").unwrap();
        assert!(validate(&acts).is_ok());

        // `back` ocupado → inválido.
        std::fs::write(&back, "y").unwrap();
        assert!(validate(&acts).is_err());
    }

    /// Inverso de un Move de carpeta por pasos tal como lo arma `build_undo`: la carpeta primero
    /// (orden inverso del postorden del motor, como `RestoreDir`) y después cada descendiente.
    fn stepwise_folder_undo(root: &Path) -> Vec<UndoAction> {
        let back = |rel: &str| root.join("origen").join(rel);
        let now = |rel: &str| root.join("destino").join(rel);
        ["dir", "dir/sub", "dir/sub/b.txt", "dir/a.txt"]
            .into_iter()
            .map(|rel| {
                if rel.ends_with(".txt") {
                    UndoAction::MoveBack {
                        now: now(rel),
                        back_to: back(rel),
                        expected: None,
                    }
                } else {
                    UndoAction::RestoreDir { back_to: back(rel) }
                }
            })
            .collect()
    }

    #[test]
    fn validate_acepta_la_carpeta_origen_que_recrea_el_propio_deshacer() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("destino");
        std::fs::create_dir_all(dest.join("dir/sub")).unwrap();
        std::fs::write(dest.join("dir/a.txt"), b"a").unwrap();
        std::fs::write(dest.join("dir/sub/b.txt"), b"b").unwrap();
        std::fs::create_dir(dir.path().join("origen")).unwrap();
        let acts = stepwise_folder_undo(dir.path());
        assert_eq!(validate(&acts), Ok(()));

        // Sólo vuelven los archivos; las carpetas contenedoras no se mueven como unidad.
        let reqs = to_requests(&acts);
        let mut moved: Vec<(PathBuf, Vec<PathBuf>)> = reqs
            .iter()
            .map(|r| {
                assert!(matches!(r.kind, OpKind::Move));
                (r.dest_dir.clone().unwrap(), r.sources.clone())
            })
            .collect();
        moved.sort();
        assert_eq!(
            moved,
            vec![
                (dir.path().join("origen/dir"), vec![dest.join("dir/a.txt")]),
                (
                    dir.path().join("origen/dir/sub"),
                    vec![dest.join("dir/sub/b.txt")]
                ),
            ]
        );
    }

    #[test]
    fn validate_por_pasos_sigue_rechazando_lo_que_pisaria_datos() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("destino");
        let origin = dir.path().join("origen");
        std::fs::create_dir_all(dest.join("dir/sub")).unwrap();
        std::fs::write(dest.join("dir/a.txt"), b"a").unwrap();
        std::fs::write(dest.join("dir/sub/b.txt"), b"b").unwrap();
        let acts = stepwise_folder_undo(dir.path());

        // Sin la carpeta padre del origen (nadie la recrea) → bloqueado.
        assert!(matches!(
            validate(&acts),
            Err(UndoBlock::MissingParent { .. })
        ));

        // Un ARCHIVO ocupa la ruta de la carpeta contenedora → bloqueado.
        std::fs::create_dir(&origin).unwrap();
        std::fs::write(origin.join("dir"), b"archivo ajeno").unwrap();
        assert!(matches!(validate(&acts), Err(UndoBlock::Occupied { .. })));

        // La carpeta origen existe y ya tiene un archivo con el nombre de uno que vuelve → bloqueado.
        std::fs::remove_file(origin.join("dir")).unwrap();
        std::fs::create_dir(origin.join("dir")).unwrap();
        std::fs::write(origin.join("dir/a.txt"), b"nuevo del usuario").unwrap();
        assert!(matches!(validate(&acts), Err(UndoBlock::Occupied { .. })));

        // Sin ese choque, volver dentro de la carpeta existente es válido.
        std::fs::remove_file(origin.join("dir/a.txt")).unwrap();
        assert_eq!(validate(&acts), Ok(()));

        // La carpeta del destino desapareció → bloqueado.
        std::fs::remove_dir_all(dest.join("dir")).unwrap();
        assert!(matches!(validate(&acts), Err(UndoBlock::Gone { .. })));
    }

    #[test]
    fn carpeta_movida_como_unidad_que_recibio_otra_fusion_bloquea_el_deshacer() {
        // Defensa: el motor ya no usa el rename único en este caso, pero si un resumen lo trajera,
        // el contenido propio de `D:/a/fotos` no está registrado y no se puede separar.
        let req = OpRequest {
            kind: OpKind::Move,
            sources: vec![p("D:/a/fotos"), p("D:/a/sub/fotos")],
            dest_dir: Some(p("D:/y")),
            conflict: ConflictPolicy::Skip,
        };
        let mut s = summary_move(vec![
            ("D:/y/fotos", OpOutcome::Done, "D:/a/fotos"),
            ("D:/y/fotos/z.jpg", OpOutcome::Done, "D:/a/sub/fotos/z.jpg"),
            ("D:/y/fotos", OpOutcome::Done, "D:/a/sub/fotos"),
        ]);
        s.stepwise_dirs = vec![(p("D:/a/sub/fotos"), p("D:/y/fotos"))];
        let acts = build_undo(&req, &s).expect("deshacible");
        assert!(acts.contains(&UndoAction::Incomplete {
            path: p("D:/y/fotos")
        }));
        assert!(acts.contains(&UndoAction::RestoreDir {
            back_to: p("D:/a/sub/fotos")
        }));
        assert_eq!(
            validate(&acts),
            Err(UndoBlock::Incomplete {
                path: p("D:/y/fotos")
            })
        );
        // Ningún pedido la mueve (sólo podría quitarla si quedara vacía).
        assert!(to_requests(&acts)
            .iter()
            .filter(|r| r.kind != OpKind::RemoveEmptyDirs)
            .all(|r| !r.sources.contains(&p("D:/y/fotos"))));
    }

    #[test]
    fn restore_dir_sin_contenido_se_recrea_desde_el_ancestro_que_existe() {
        // `a` y `a/b` se recrean; sólo `a/b` no contiene otro destino: un único CreateDir anidado
        // desde `origen` (que existe), así no depende del orden de los pedidos.
        let acts = vec![
            UndoAction::RestoreDir {
                back_to: p("D:/origen/a/b"),
            },
            UndoAction::RestoreDir {
                back_to: p("D:/origen/a"),
            },
        ];
        let reqs = to_requests(&acts);
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].kind, OpKind::CreateDir { name: "a/b".into() });
        assert_eq!(reqs[0].dest_dir, Some(p("D:/origen")));
    }

    #[test]
    fn moveback_que_cambia_carpeta_y_nombre_va_directo_a_su_ruta_original() {
        let acts = vec![UndoAction::MoveBack {
            now: p("D:/archivo/fotos/a (2).txt"),
            back_to: p("D:/fotos/a.txt"),
            expected: None,
        }];
        let reqs = to_requests(&acts);
        assert_eq!(reqs.len(), 1);
        assert_eq!(
            reqs[0].kind,
            OpKind::Rename {
                new_name: "a.txt".into()
            }
        );
        assert_eq!(reqs[0].dest_dir, Some(p("D:/fotos")));
        let plan = super::super::plan::plan(&reqs[0]).unwrap();
        assert_eq!(plan.steps[0].to, p("D:/fotos/a.txt"));
    }

    #[test]
    fn restore_trash_se_valida_sin_reemitir_un_request_de_archivo() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("restaurar.txt");
        let action = UndoAction::RestoreTrash {
            original: original.clone(),
            trashed_path: None,
        };
        assert!(validate(std::slice::from_ref(&action)).is_ok());
        assert!(to_requests(std::slice::from_ref(&action)).is_empty());
        std::fs::write(&original, b"ocupado").unwrap();
        assert!(validate(&[action]).is_err());
    }

    #[test]
    fn recibos_de_papelera_nuevos_se_persisten_y_el_historial_antiguo_sigue_leyendose() {
        let legacy = r#"{"RestoreTrash":{"original":"C:\\old\\item.txt"}}"#;
        let old_action: UndoAction =
            serde_json::from_str(legacy).expect("historial anterior válido");
        assert_eq!(
            old_action,
            UndoAction::RestoreTrash {
                original: PathBuf::from(r"C:\old\item.txt"),
                trashed_path: None,
            }
        );

        let action = UndoAction::RestoreTrash {
            original: PathBuf::from(r"C:\old\item.txt"),
            trashed_path: Some(PathBuf::from(
                r"/home/test/.local/share/Trash/files/item.txt",
            )),
        };
        let encoded = serde_json::to_string(&action).expect("serializa recibo");
        let decoded: UndoAction =
            serde_json::from_str(&encoded).expect("recibo serializado válido");
        assert_eq!(decoded, action);
    }

    #[test]
    fn batch_rename_se_invierte_en_orden_inverso_y_valida_secuencia() {
        // Shift ejecutado: foto2→foto3 primero, foto1→foto2 después (orden del plan).
        let req = OpRequest {
            kind: OpKind::BatchRename {
                new_names: vec!["foto2.jpg".into(), "foto3.jpg".into()],
            },
            sources: vec![p("D:/x/foto1.jpg"), p("D:/x/foto2.jpg")],
            dest_dir: None,
            conflict: ConflictPolicy::Skip,
        };
        let s = summary(vec![
            ("D:/x/foto3.jpg", OpOutcome::Done),
            ("D:/x/foto2.jpg", OpOutcome::Done),
        ]);
        let acts = build_undo(&req, &s).expect("deshacible");
        // Inverso en orden inverso de ejecución: primero foto2→foto1 (libera foto2),
        // después foto3→foto2.
        assert_eq!(
            acts,
            vec![
                UndoAction::MoveBack {
                    now: p("D:/x/foto2.jpg"),
                    back_to: p("D:/x/foto1.jpg"),
                    expected: None,
                },
                UndoAction::MoveBack {
                    now: p("D:/x/foto3.jpg"),
                    back_to: p("D:/x/foto2.jpg"),
                    expected: None,
                },
            ]
        );

        // validate consciente de secuencia: con los archivos REALES del estado
        // post-op (foto2 y foto3), el inverso es válido aunque foto2 "esté ocupado"
        // (lo libera la primera acción).
        let dir = tempfile::tempdir().unwrap();
        let f2 = dir.path().join("foto2.jpg");
        let f3 = dir.path().join("foto3.jpg");
        std::fs::write(&f2, b"1").unwrap();
        std::fs::write(&f3, b"2").unwrap();
        let acts = vec![
            UndoAction::MoveBack {
                now: f2.clone(),
                back_to: dir.path().join("foto1.jpg"),
                expected: None,
            },
            UndoAction::MoveBack {
                now: f3,
                back_to: f2,
                expected: None,
            },
        ];
        assert!(validate(&acts).is_ok());

        // Y los pares se re-emiten como UN BatchRename en el mismo orden.
        let reqs = to_requests(&acts);
        assert_eq!(reqs.len(), 1);
        match &reqs[0].kind {
            OpKind::BatchRename { new_names } => {
                assert_eq!(
                    new_names,
                    &vec!["foto1.jpg".to_string(), "foto2.jpg".into()]
                );
            }
            otro => panic!("se esperaba BatchRename, vino {otro:?}"),
        }
    }

    #[test]
    fn to_requests_agrupa_moves_y_separa_renames_y_papelera() {
        let acts = vec![
            UndoAction::MoveBack {
                now: p("D:/b/uno.txt"),
                back_to: p("D:/a/uno.txt"),
                expected: None,
            },
            UndoAction::MoveBack {
                now: p("D:/b/dos.txt"),
                back_to: p("D:/a/dos.txt"),
                expected: None,
            },
            UndoAction::MoveBack {
                now: p("D:/x/nuevo.txt"),
                back_to: p("D:/x/viejo.txt"),
                expected: None,
            },
            UndoAction::TrashCreated {
                path: p("D:/c/copia.txt"),
                expected: None,
            },
        ];
        let reqs = to_requests(&acts);
        assert_eq!(reqs.len(), 3);
        // Move agrupado a D:/a con ambos sources.
        assert!(matches!(reqs[0].kind, OpKind::Move));
        assert_eq!(reqs[0].sources.len(), 2);
        assert_eq!(reqs[0].dest_dir, Some(p("D:/a")));
        // Rename individual.
        assert!(matches!(reqs[1].kind, OpKind::Rename { .. }));
        // Papelera al final.
        assert!(matches!(reqs[2].kind, OpKind::Delete { to_trash: true }));
        assert_eq!(reqs[2].sources, vec![p("D:/c/copia.txt")]);
    }

    /// Nombre con una unidad que no es Unicode válido: un sustituto UTF-16 suelto en Windows,
    /// un byte no UTF-8 en Unix.
    fn non_unicode_name() -> std::ffi::OsString {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            std::ffi::OsString::from_wide(&[0x61, 0xD800, 0x62])
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(vec![b'a', 0xff, b'b'])
        }
    }

    #[test]
    fn carpeta_vacia_con_nombre_no_unicode_bloquea_en_vez_de_recrear_otra() {
        let bad = p("D:/a").join(non_unicode_name());
        let acts = vec![UndoAction::RestoreDir {
            back_to: bad.clone(),
        }];
        assert_eq!(
            validate(&acts),
            Err(UndoBlock::UnrepresentableName { path: bad })
        );
        assert!(
            to_requests(&acts).is_empty(),
            "no se pide un CreateDir con un nombre cambiado"
        );
    }

    #[test]
    fn subcarpeta_recreada_bajo_un_nombre_no_unicode_tambien_bloquea() {
        // `sub` se crea desde `D:/a` con el tramo `<raro>/sub`: el nombre raro va en el pedido.
        let bad = p("D:/a").join(non_unicode_name());
        let acts = vec![
            UndoAction::RestoreDir {
                back_to: bad.clone(),
            },
            UndoAction::RestoreDir {
                back_to: bad.join("sub"),
            },
        ];
        assert_eq!(
            validate(&acts),
            Err(UndoBlock::UnrepresentableName {
                path: bad.join("sub")
            })
        );
        assert!(to_requests(&acts).is_empty());
    }

    #[test]
    fn contenido_con_nombre_no_unicode_vuelve_nativo_por_move() {
        // La carpeta la recrea el Move de su contenido (rutas nativas): no hay nombre de texto.
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("destino");
        std::fs::create_dir(&dest).unwrap();
        std::fs::write(dest.join("a.txt"), b"a").unwrap();
        let bad = dir.path().join(non_unicode_name());
        let acts = vec![
            UndoAction::RestoreDir {
                back_to: bad.clone(),
            },
            UndoAction::MoveBack {
                now: dest.join("a.txt"),
                back_to: bad.join("a.txt"),
                expected: None,
            },
        ];
        assert_eq!(validate(&acts), Ok(()));
        let reqs = to_requests(&acts);
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].kind, OpKind::Move);
        assert_eq!(reqs[0].dest_dir.as_deref(), Some(bad.as_path()));
    }

    #[test]
    fn renombre_de_vuelta_a_un_nombre_no_unicode_bloquea() {
        let back_to = p("D:/x").join(non_unicode_name());
        let acts = vec![UndoAction::MoveBack {
            now: p("D:/x/nuevo.txt"),
            back_to: back_to.clone(),
            expected: None,
        }];
        assert_eq!(
            validate(&acts),
            Err(UndoBlock::UnrepresentableName { path: back_to })
        );
        assert!(to_requests(&acts).is_empty());
    }

    #[test]
    fn nombre_no_unicode_no_deja_un_deshacer_a_medias() {
        // Junto al renombre imposible va un Move normal: tampoco se pide.
        let acts = vec![
            UndoAction::MoveBack {
                now: p("D:/x/nuevo.txt"),
                back_to: p("D:/x").join(non_unicode_name()),
                expected: None,
            },
            UndoAction::MoveBack {
                now: p("D:/y/a.txt"),
                back_to: p("D:/z/a.txt"),
                expected: None,
            },
        ];
        assert!(to_requests(&acts).is_empty());
    }

    #[test]
    fn claves_de_los_motivos_existen_en_todos_los_idiomas() {
        let blocks = [
            UndoBlock::Incomplete { path: p("D:/a") },
            UndoBlock::Occupied { path: p("D:/a") },
            UndoBlock::Gone { path: p("D:/a") },
            UndoBlock::Changed { path: p("D:/a") },
            UndoBlock::CheckFailed {
                path: p("D:/a"),
                detail: String::new(),
            },
            UndoBlock::MissingParent { path: p("D:/a") },
            UndoBlock::UnrepresentableName { path: p("D:/a") },
        ];
        let catalogs = [
            ("es", include_str!("../i18n/es.json")),
            ("en", include_str!("../i18n/en.json")),
            ("pt", include_str!("../i18n/pt.json")),
            ("fr", include_str!("../i18n/fr.json")),
            ("de", include_str!("../i18n/de.json")),
            ("it", include_str!("../i18n/it.json")),
            ("zh", include_str!("../i18n/zh.json")),
            ("ja", include_str!("../i18n/ja.json")),
            ("ko", include_str!("../i18n/ko.json")),
            ("hi", include_str!("../i18n/hi.json")),
        ];
        for (lang, json) in catalogs {
            let catalog = crate::i18n::Catalog::from_json(lang, json);
            for block in &blocks {
                let text = catalog
                    .get(block.i18n_key())
                    .unwrap_or_else(|| panic!("falta {} en {lang}", block.i18n_key()));
                assert!(text.contains("{path}"), "{lang}: {text}");
                assert_eq!(
                    text.contains("{error}"),
                    block.detail().is_some(),
                    "{lang}: {text}"
                );
            }
        }
    }

    #[test]
    fn motivo_expone_clave_ruta_y_detalle_para_traducir() {
        let block = UndoBlock::CheckFailed {
            path: p("D:/a"),
            detail: "acceso denegado".into(),
        };
        assert_eq!(block.i18n_key(), "undo.block.check_failed");
        assert_eq!(block.path(), Path::new("D:/a"));
        assert_eq!(block.detail(), Some("acceso denegado"));
        let gone = UndoBlock::Gone { path: p("D:/b") };
        assert_eq!(gone.i18n_key(), "undo.block.gone");
        assert_eq!(gone.detail(), None);
    }

    // ── Lote B: deshacer sólo lo que la operación creó ─────────────────────────────────────

    /// Corre un pedido real por el motor (planificar + ejecutar) dentro de un TempDir.
    fn run(req: &OpRequest) -> OpSummary {
        let plan = super::super::plan::plan(req).expect("plan válido");
        let (tx, _rx) = std::sync::mpsc::channel();
        let (_decisions, conflicts) = std::sync::mpsc::channel();
        super::super::engine::run_plan(
            &plan,
            &req.kind,
            req.conflict,
            &crate::cancel::CancellationToken::new(),
            &tx,
            &conflicts,
            None,
        )
    }

    fn copy_req(sources: Vec<PathBuf>, dest: &Path, conflict: ConflictPolicy) -> OpRequest {
        OpRequest {
            kind: OpKind::Copy,
            sources,
            dest_dir: Some(dest.to_path_buf()),
            conflict,
        }
    }

    /// Lo que deshacer mandaría a la Papelera (sin ejecutarlo nunca) y las carpetas que pediría
    /// quitar si están vacías, en el orden de los pedidos.
    fn trash_and_empty_dirs(actions: &[UndoAction]) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let reqs = to_requests(actions);
        let trash = reqs
            .iter()
            .filter(|r| matches!(r.kind, OpKind::Delete { to_trash: true }))
            .flat_map(|r| r.sources.clone())
            .collect();
        let dirs = reqs
            .iter()
            .filter(|r| r.kind == OpKind::RemoveEmptyDirs)
            .flat_map(|r| r.sources.clone())
            .collect();
        (trash, dirs)
    }

    /// Simula la Papelera borrando los archivos pedidos dentro del TempDir y corre por el motor
    /// los pedidos de quitar carpetas vacías (en orden, como el último paso del deshacer).
    fn apply_undo_in_fixture(actions: &[UndoAction]) {
        let (trash, _) = trash_and_empty_dirs(actions);
        for path in trash {
            std::fs::remove_file(&path).expect("sólo se mandan archivos a la Papelera");
        }
        for req in to_requests(actions)
            .into_iter()
            .filter(|r| r.kind == OpKind::RemoveEmptyDirs)
        {
            run(&req);
        }
    }

    /// Árbol de origen `src/carpeta/{a.txt, sub/b.txt}` y una carpeta destino vacía.
    fn folder_fixture(root: &Path) -> (PathBuf, PathBuf) {
        let folder = root.join("src").join("carpeta");
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("a.txt"), b"a").unwrap();
        std::fs::write(folder.join("sub").join("b.txt"), b"b").unwrap();
        let dest = root.join("dest");
        std::fs::create_dir(&dest).unwrap();
        (folder, dest)
    }

    #[test]
    fn deshacer_una_fusion_deja_la_carpeta_existente_y_su_contenido() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, dest) = folder_fixture(dir.path());
        let existing = dest.join("carpeta");
        std::fs::create_dir(&existing).unwrap();
        std::fs::write(existing.join("previo.txt"), b"del usuario").unwrap();
        let req = copy_req(vec![folder], &dest, ConflictPolicy::Overwrite);
        let summary = run(&req);
        assert_eq!(summary.count_failed(), 0, "{summary:?}");
        let root_item = summary.items.iter().find(|i| i.dest == existing).unwrap();
        assert_eq!(root_item.dest_state, DestState::Reused);
        assert!(root_item.is_dir);

        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()));
        let (trash, dirs) = trash_and_empty_dirs(&actions);
        let mut trash_sorted = trash.clone();
        trash_sorted.sort();
        assert_eq!(
            trash_sorted,
            vec![existing.join("a.txt"), existing.join("sub").join("b.txt")]
        );
        // Sólo la subcarpeta nueva se quita (si queda vacía); la existente no es de la op.
        assert_eq!(dirs, vec![existing.join("sub")]);

        apply_undo_in_fixture(&actions);
        assert_eq!(
            std::fs::read(existing.join("previo.txt")).unwrap(),
            b"del usuario"
        );
        let mut left: Vec<_> = std::fs::read_dir(&existing)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, vec![std::ffi::OsString::from("previo.txt")]);
    }

    #[test]
    fn deshacer_una_copia_nueva_de_carpeta_deja_el_destino_como_antes() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, dest) = folder_fixture(dir.path());
        let req = copy_req(vec![folder.clone()], &dest, ConflictPolicy::Skip);
        let summary = run(&req);
        assert_eq!(summary.count_done(), 4, "{summary:?}");
        let copied = dest.join("carpeta");

        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()));
        let (trash, dirs) = trash_and_empty_dirs(&actions);
        // Archivos a la Papelera (con su huella), nunca la carpeta entera.
        assert!(!trash.contains(&copied));
        assert_eq!(trash.len(), 2);
        assert!(actions.iter().all(|a| match a {
            UndoAction::TrashCreated { expected, .. } => expected.is_some(),
            _ => true,
        }));
        // Carpetas de la más profunda a la menos profunda, al final.
        assert_eq!(dirs, vec![copied.join("sub"), copied.clone()]);
        assert_eq!(
            to_requests(&actions).last().map(|r| r.kind.clone()),
            Some(OpKind::RemoveEmptyDirs)
        );

        apply_undo_in_fixture(&actions);
        assert!(std::fs::read_dir(&dest).unwrap().next().is_none());
        // El origen sigue intacto.
        assert_eq!(std::fs::read(folder.join("a.txt")).unwrap(), b"a");
    }

    #[test]
    fn lo_que_el_usuario_agrega_a_una_carpeta_creada_se_queda_con_ella() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, dest) = folder_fixture(dir.path());
        let req = copy_req(vec![folder], &dest, ConflictPolicy::Skip);
        let summary = run(&req);
        let copied = dest.join("carpeta");
        std::fs::write(copied.join("mio.txt"), b"agregado despues").unwrap();

        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()));
        let (trash, _) = trash_and_empty_dirs(&actions);
        assert!(!trash.contains(&copied.join("mio.txt")));
        apply_undo_in_fixture(&actions);
        // La subcarpeta vacía se fue; la carpeta con el archivo del usuario se queda con él.
        assert!(!copied.join("sub").exists());
        assert_eq!(
            std::fs::read(copied.join("mio.txt")).unwrap(),
            b"agregado despues"
        );
        assert!(!copied.join("a.txt").exists());
    }

    #[test]
    fn sobrescribir_un_archivo_lo_deja_como_kept_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let dest = dir.path().join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("pisa.txt"), b"nuevo").unwrap();
        std::fs::write(src.join("nuevo.txt"), b"nuevo").unwrap();
        std::fs::write(dest.join("pisa.txt"), b"anterior").unwrap();
        let req = copy_req(
            vec![src.join("pisa.txt"), src.join("nuevo.txt")],
            &dest,
            ConflictPolicy::Overwrite,
        );
        let summary = run(&req);
        assert_eq!(summary.count_done(), 2, "{summary:?}");
        let replaced = summary
            .items
            .iter()
            .find(|i| i.dest == dest.join("pisa.txt"))
            .unwrap();
        assert_eq!(replaced.dest_state, DestState::Replaced);

        let actions = build_undo(&req, &summary).expect("deshacible");
        assert!(actions.contains(&UndoAction::KeptReplaced {
            path: dest.join("pisa.txt")
        }));
        assert_eq!(validate(&actions), Ok(()));
        let (trash, dirs) = trash_and_empty_dirs(&actions);
        assert_eq!(trash, vec![dest.join("nuevo.txt")]);
        assert!(dirs.is_empty());

        // Sólo un archivo sobrescrito: no queda nada que deshacer, no se registra.
        let only = copy_req(vec![src.join("pisa.txt")], &dest, ConflictPolicy::Overwrite);
        let summary = run(&only);
        assert_eq!(summary.count_done(), 1);
        assert_eq!(build_undo(&only, &summary), None);
    }

    #[test]
    fn crear_carpeta_existente_no_registra_deshacer_y_la_nueva_solo_se_quita_vacia() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("existe")).unwrap();
        let mkdir = |name: &str| OpRequest {
            kind: OpKind::CreateDir { name: name.into() },
            sources: Vec::new(),
            dest_dir: Some(dir.path().to_path_buf()),
            conflict: ConflictPolicy::Ask,
        };
        let req = mkdir("existe");
        let summary = run(&req);
        assert_eq!(summary.count_done(), 1);
        assert_eq!(summary.items[0].dest_state, DestState::Reused);
        assert_eq!(build_undo(&req, &summary), None);

        let req = mkdir("nueva");
        let summary = run(&req);
        assert_eq!(summary.items[0].dest_state, DestState::Created);
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(
            actions,
            vec![UndoAction::RemoveDirIfEmpty {
                path: dir.path().join("nueva")
            }]
        );
        assert!(trash_and_empty_dirs(&actions).0.is_empty());
    }

    #[test]
    fn archivo_reemplazado_despues_de_la_copia_bloquea_con_changed() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        let dest = dir.path().join("dest");
        std::fs::create_dir(&dest).unwrap();
        std::fs::write(&src, b"original").unwrap();
        let req = copy_req(vec![src], &dest, ConflictPolicy::Skip);
        let summary = run(&req);
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()));

        // Otro archivo ocupa la ruta (mismo tamaño): ya no es el que creó la operación.
        let target = dest.join("a.txt");
        std::fs::rename(&target, dir.path().join("guardado.txt")).unwrap();
        std::fs::write(&target, b"otro-otr").unwrap();
        assert_eq!(
            validate(&actions),
            Err(UndoBlock::Changed {
                path: target.clone()
            })
        );
        // Sin el archivo: el motivo es que ya no existe.
        std::fs::remove_file(&target).unwrap();
        assert_eq!(validate(&actions), Err(UndoBlock::Gone { path: target }));
    }

    #[test]
    fn move_con_archivo_reemplazado_en_destino_bloquea_con_changed() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        let dest = dir.path().join("dest");
        std::fs::create_dir(&dest).unwrap();
        std::fs::write(&src, b"original").unwrap();
        let req = super::super::transfer(true, vec![src.clone()], dest.clone());
        let summary = run(&req);
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert!(matches!(
            actions.as_slice(),
            [UndoAction::MoveBack {
                expected: Some(_),
                ..
            }]
        ));
        assert_eq!(validate(&actions), Ok(()));

        let moved = dest.join("a.txt");
        std::fs::remove_file(&moved).unwrap();
        std::fs::write(&moved, b"un archivo ajeno con otro largo").unwrap();
        assert_eq!(validate(&actions), Err(UndoBlock::Changed { path: moved }));
        assert!(!src.exists(), "nada se devolvió");
    }

    #[test]
    fn move_de_carpeta_nueva_quita_la_carpeta_vacia_del_destino() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, dest) = folder_fixture(dir.path());
        let req = super::super::transfer(true, vec![folder.clone()], dest.clone());
        // Forzar el recorrido por pasos (sin rename único de la carpeta): otro árbol de origen
        // con el mismo nombre de carpeta se fusiona en el mismo destino.
        let plan = super::super::plan::plan(&req).unwrap();
        let (tx, _rx) = std::sync::mpsc::channel();
        let (_d, conflicts) = std::sync::mpsc::channel();
        let mut stepwise = plan.clone();
        stepwise.allow_directory_rename = false;
        let summary = super::super::engine::run_plan(
            &stepwise,
            &req.kind,
            req.conflict,
            &crate::cancel::CancellationToken::new(),
            &tx,
            &conflicts,
            None,
        );
        assert!(!folder.exists(), "{summary:?}");
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(
            actions.last(),
            Some(&UndoAction::RemoveDirIfEmpty {
                path: dest.join("carpeta")
            })
        );
        assert_eq!(validate(&actions), Ok(()));
        for req in to_requests(&actions) {
            run(&req);
        }
        assert_eq!(std::fs::read(folder.join("a.txt")).unwrap(), b"a");
        assert_eq!(
            std::fs::read(folder.join("sub").join("b.txt")).unwrap(),
            b"b"
        );
        assert!(
            !dest.join("carpeta").exists(),
            "la carpeta que creó el Move ya no queda vacía en el destino"
        );
    }

    #[test]
    fn resumenes_y_acciones_previos_al_lote_b_se_siguen_leyendo() {
        // OpItem de un journal/resumen viejo: sin dest_state, is_dir ni huella.
        let item: super::super::OpItem =
            serde_json::from_str(r#"{"dest":"C:\\b\\f.txt","outcome":"Done","src":null}"#)
                .expect("OpItem viejo válido");
        assert_eq!(item.dest_state, DestState::Created);
        assert!(!item.is_dir);
        assert_eq!(item.dest_fingerprint, None);
        let summary: OpSummary = serde_json::from_str(
            r#"{"items":[{"dest":"C:\\b\\f.txt","outcome":"Done","src":"C:\\a\\f.txt"}],
                "bytes_done":1,"elapsed_secs":0.1}"#,
        )
        .expect("resumen viejo válido");
        assert_eq!(summary.items[0].dest_state, DestState::Created);

        // Acciones de un historial viejo: sin huella esperada (comportamiento de antes).
        let trash: UndoAction =
            serde_json::from_str(r#"{"TrashCreated":{"path":"C:\\b\\f.txt"}}"#).unwrap();
        assert_eq!(
            trash,
            UndoAction::TrashCreated {
                path: PathBuf::from(r"C:\b\f.txt"),
                expected: None,
            }
        );
        let back: UndoAction =
            serde_json::from_str(r#"{"MoveBack":{"now":"C:\\b\\f.txt","back_to":"C:\\a\\f.txt"}}"#)
                .unwrap();
        assert!(matches!(back, UndoAction::MoveBack { expected: None, .. }));

        // Las nuevas van y vuelven.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f.txt");
        std::fs::write(&file, b"x").unwrap();
        let actions = vec![
            UndoAction::TrashCreated {
                path: file.clone(),
                expected: DestFingerprint::read(&file).unwrap(),
            },
            UndoAction::KeptReplaced { path: file.clone() },
            UndoAction::RemoveDirIfEmpty {
                path: dir.path().to_path_buf(),
            },
        ];
        let json = serde_json::to_string(&actions).unwrap();
        let decoded: Vec<UndoAction> = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, actions);
        assert_eq!(validate(&decoded), Ok(()));
    }

    #[test]
    fn sin_huella_se_mantiene_el_comportamiento_anterior() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f.txt");
        std::fs::write(&file, b"x").unwrap();
        let old = [UndoAction::TrashCreated {
            path: file.clone(),
            expected: None,
        }];
        assert_eq!(validate(&old), Ok(()));
        std::fs::write(&file, b"otro contenido distinto").unwrap();
        assert_eq!(validate(&old), Ok(()), "sin huella no se compara identidad");
    }
}
