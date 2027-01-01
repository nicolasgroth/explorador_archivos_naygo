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

use super::{
    ConflictPolicy, DestFingerprint, DestState, OpItem, OpKind, OpOutcome, OpRequest, OpSummary,
};
use crate::path_identity::PathIdentityKey;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Una acción inversa concreta.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UndoAction {
    /// Devolver `now` a `back_to` (inverso de mover Y de renombrar). `expected` es la huella del
    /// archivo tal como quedó en `now` tras la operación: si ya no coincide, `now` es otro archivo
    /// y no se devuelve. Una carpeta o un enlace llevan su propia clase de huella. `None` en
    /// historiales previos (sólo se exige que exista).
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
    /// Carpeta que la op creó entera (con todos sus archivos con huella): si al deshacer sigue
    /// conteniendo exactamente lo que dejó la op ([`tree_is_exclusively_ours`]), va a la
    /// Papelera como un solo elemento. Si no (el usuario agregó, editó o enlazó algo dentro),
    /// cada archivo va por separado con su huella y las carpetas (`dirs`, con la raíz) se quitan
    /// al final sólo si quedaron vacías: lo ajeno se queda.
    TrashCreatedTree {
        root: PathBuf,
        files: Vec<(PathBuf, DestFingerprint)>,
        dirs: Vec<PathBuf>,
    },
    /// Archivo que la op escribió SOBRE otro que ya existía: el anterior ya no existe y no se
    /// puede devolver, y mandar a la Papelera el nuevo dejaría la ruta vacía. Se deja como está;
    /// sólo informa (`to_requests` no pide nada). Si la entrada no tiene nada más que hacer,
    /// `validate` la bloquea con [`UndoBlock::NothingToUndo`].
    KeptReplaced { path: PathBuf },
    /// Carpeta que ya existía y la op sólo reutilizó (p. ej. «Nueva carpeta» sobre una
    /// existente). Sólo informa; sin nada más que hacer, bloquea con [`UndoBlock::AlreadyExisted`].
    KeptExisting { path: PathBuf },
    /// Archivo publicado cuya huella no se pudo leer al terminar la op: deshacer no puede
    /// comprobar que lo que encuentre sea lo que dejó. `validate` siempre la rechaza
    /// ([`UndoBlock::Unverifiable`]). Los historiales previos al lote B no la tienen.
    Unverifiable { path: PathBuf },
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

/// ¿La acción hace algo al deshacer? `KeptReplaced`/`KeptExisting` sólo informan y
/// `Unverifiable` sólo bloquea.
fn is_actionable(action: &UndoAction) -> bool {
    !matches!(
        action,
        UndoAction::KeptReplaced { .. }
            | UndoAction::KeptExisting { .. }
            | UndoAction::Unverifiable { .. }
    )
}

/// Elemento que el deshacer manda a la Papelera ([`OpKind::TrashIfUnchanged`]), con lo que
/// espera encontrar. El worker de Papelera lo recomprueba justo antes de enviar
/// ([`resolve_guarded_trash`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrashTarget {
    /// Un archivo con su huella (`None`: historial previo, sólo se exige que exista).
    File {
        path: PathBuf,
        expected: Option<DestFingerprint>,
    },
    /// Una carpeta creada entera por la op (ver [`UndoAction::TrashCreatedTree`]).
    Tree {
        root: PathBuf,
        files: Vec<(PathBuf, DestFingerprint)>,
        dirs: Vec<PathBuf>,
    },
}

impl TrashTarget {
    /// Ruta que se muestra (el archivo o la raíz de la carpeta).
    pub fn path(&self) -> &Path {
        match self {
            Self::File { path, .. } => path,
            Self::Tree { root, .. } => root,
        }
    }
}

/// Lo que el worker de Papelera debe enviar de verdad, tras recomprobar cada huella.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GuardedTrash {
    /// Rutas que siguen siendo lo que dejó la op (archivos, o la raíz de una carpeta intacta).
    pub paths: Vec<PathBuf>,
    /// Lo que cambió o ya no está: `Skipped` con [`super::CHANGED_SINCE_OPERATION_FAILURE`] en
    /// `skip_reason`. No se toca.
    pub skipped: Vec<OpItem>,
}

/// Recomprueba, justo antes de enviar a la Papelera, que cada elemento siga siendo lo que dejó
/// la operación (cierra la ventana entre validar el deshacer y ejecutarlo). Hace E/S: se llama
/// desde el worker, nunca desde el hilo de UI. Una carpeta intacta va como un solo elemento; si
/// no lo está, van sólo sus archivos que coinciden (las carpetas las quita después la fase de
/// `RemoveEmptyDirs`, si quedaron vacías).
pub fn resolve_guarded_trash(targets: &[TrashTarget]) -> GuardedTrash {
    let mut out = GuardedTrash::default();
    let skip = |out: &mut GuardedTrash, path: &Path, reason: String| {
        out.skipped.push(OpItem {
            skip_reason: Some(reason),
            ..OpItem::new(path.to_path_buf(), OpOutcome::Skipped, None)
        });
    };
    let file = |out: &mut GuardedTrash, path: &Path, expected: Option<&DestFingerprint>| {
        match check_identity(path, expected) {
            Ok(()) => out.paths.push(path.to_path_buf()),
            Err(UndoBlock::Gone { .. }) => {
                skip(out, path, super::gone_since_operation_failure(path))
            }
            Err(_) => skip(out, path, super::changed_since_operation_failure(path)),
        }
    };
    for target in targets {
        match target {
            TrashTarget::File { path, expected } => file(&mut out, path, expected.as_ref()),
            TrashTarget::Tree { root, files, dirs } => {
                if tree_is_exclusively_ours(root, &tree_expectation(files, dirs)) {
                    out.paths.push(root.clone());
                } else {
                    for (path, expected) in files {
                        // Archivo por archivo, nunca a través de un enlace puesto en lugar de una
                        // carpeta de la op (la raíz incluida): lo enlazado no es lo que dejó ahí.
                        if crosses_link(root, path) {
                            skip(&mut out, path, super::changed_since_operation_failure(path));
                        } else {
                            file(&mut out, path, Some(expected));
                        }
                    }
                }
            }
        }
    }
    out
}

/// ¿Entre `root` (incluida) y `path` (excluido) hay un enlace (symlink o junction) o una ruta que
/// no se pudo consultar? Fail-closed: ante la duda, sí. Un marcador de nube (OneDrive, Dropbox)
/// no es un enlace: ver [`super::plan::is_link_like`]. Hace E/S: sólo desde un worker.
fn crosses_link(root: &Path, path: &Path) -> bool {
    let root_key = crate::path_identity::key(root);
    for ancestor in path.ancestors().skip(1) {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) if !super::plan::is_link_like(&metadata) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return true,
        }
        if crate::path_identity::key(ancestor) == root_key {
            return false;
        }
    }
    // `path` no está dentro de `root`: no es de esta carpeta.
    true
}

/// Mapa de lo que la op dejó dentro de una carpeta: cada archivo con su huella y cada
/// subcarpeta sin huella (`None`).
pub fn tree_expectation(
    files: &[(PathBuf, DestFingerprint)],
    dirs: &[PathBuf],
) -> HashMap<PathIdentityKey, Option<DestFingerprint>> {
    let mut expected: HashMap<_, _> = dirs
        .iter()
        .map(|dir| (crate::path_identity::key(dir), None))
        .collect();
    for (path, fingerprint) in files {
        expected.insert(crate::path_identity::key(path), Some(*fingerprint));
    }
    expected
}

/// ¿`root` contiene sólo lo que dejó la operación? Recorre con `symlink_metadata` (nunca sigue
/// enlaces) y responde `false` ante cualquier duda: un enlace, symlink o junction, que no sea uno de
/// los que recreó la copia (la raíz nunca lo es; un marcador de nube no cuenta como enlace), una
/// entrada que no esté en `expected`, un archivo con otra huella, una carpeta donde se esperaba un
/// archivo (o al revés) o un error de lectura. Lo esperado que ya no está no impide (mandar a la
/// Papelera menos no daña nada). Hace E/S: sólo desde un worker.
pub fn tree_is_exclusively_ours(
    root: &Path,
    expected: &HashMap<PathIdentityKey, Option<DestFingerprint>>,
) -> bool {
    match std::fs::symlink_metadata(root) {
        Ok(metadata) if metadata.is_dir() && !super::plan::is_link_like(&metadata) => {}
        _ => return false,
    }
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return false;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return false;
            };
            let path = entry.path();
            let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                return false;
            };
            let is_link = super::plan::is_link_like(&metadata);
            match expected.get(&crate::path_identity::key(&path)) {
                Some(None) if metadata.is_dir() && !is_link => pending.push(path),
                // Un enlace sólo vale si es el mismo que recreó la copia; no se entra en él.
                Some(Some(fingerprint)) if fingerprint.matches(&metadata) => {}
                _ => return false,
            }
        }
    }
    true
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

/// Construye el inverso de una op terminada. `None` = no hay nada que registrar: Delete (borrar
/// no se deshace por historial; restaurar de la Papelera es otra cosa), las ops internas de
/// deshacer, o nada terminó `Done`.
///
/// Una op que terminó pero no se puede deshacer (sólo sobrescribió archivos, «Nueva carpeta»
/// sobre una existente, una huella que no se pudo leer) devuelve sus acciones informativas
/// (`KeptReplaced`, `KeptExisting`, `Unverifiable`): queda en el historial y [`validate`] la
/// bloquea con el motivo, en vez de dejar que Ctrl+Z deshaga una op anterior.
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
            let item = done.first()?;
            if item.fingerprint_unreadable {
                vec![UndoAction::Unverifiable {
                    path: item.dest.clone(),
                }]
            } else {
                vec![UndoAction::MoveBack {
                    now: item.dest.clone(),
                    back_to: from.clone(),
                    expected: item.dest_fingerprint,
                }]
            }
        }
        // MoveAs (interno de Deshacer) deja la misma procedencia explícita que un Move.
        OpKind::Move | OpKind::MoveAs { .. } => {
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
            // «Renombrar el existente»: el archivo que ocupaba el destino quedó apartado. Vuelve a
            // su nombre después de que lo movido salga de ahí (fase 2 de `to_requests`).
            let displaced_back: Vec<UndoAction> = done
                .iter()
                .filter(|item| item.src.is_some() && !item.fingerprint_unreadable)
                .filter_map(|item| {
                    let (apartado, fingerprint) = item.displaced.as_ref()?;
                    Some(UndoAction::MoveBack {
                        now: apartado.clone(),
                        back_to: item.dest.clone(),
                        expected: Some(*fingerprint),
                    })
                })
                .collect();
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
                    } else if item.fingerprint_unreadable {
                        UndoAction::Unverifiable {
                            path: item.dest.clone(),
                        }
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
            acts.extend(displaced_back);
            // También las carpetas que la op creó como carpeta padre (p. ej. un Move cancelado a
            // mitad, cuya carpeta no llegó a tener su propio paso).
            created_dirs.extend(summary.created_dirs.iter().cloned());
            acts.extend(remove_dirs_deepest_first(created_dirs));
            acts
        }
        OpKind::BatchRename { new_names } => {
            // El plan pudo REORDENAR los pasos (dependencias de un shift), así que
            // el summary no sigue el orden de `sources`. Cada destino se reconoce
            // por su ruta esperada `parent(source)/new_name`; el inverso se emite
            // en ORDEN INVERSO de ejecución (deshacer un shift exige desandar al
            // revés: el último renombrado vuelve primero).
            let expected: std::collections::HashMap<PathBuf, &PathBuf> = req
                .sources
                .iter()
                .zip(new_names)
                .filter_map(|(src, name)| src.parent().map(|p| (p.join(name), src)))
                .collect();
            let mut acts: Vec<UndoAction> = done
                .iter()
                .filter_map(|item| {
                    let dest = &item.dest;
                    let back = *expected.get(dest)?;
                    Some(if item.fingerprint_unreadable {
                        UndoAction::Unverifiable { path: dest.clone() }
                    } else {
                        UndoAction::MoveBack {
                            now: dest.clone(),
                            back_to: back.clone(),
                            expected: item.dest_fingerprint,
                        }
                    })
                })
                .collect();
            acts.reverse();
            acts
        }
        OpKind::Copy | OpKind::Duplicate | OpKind::CreateDir { .. } | OpKind::CreateFile { .. } => {
            let as_units = matches!(req.kind, OpKind::Copy | OpKind::Duplicate);
            created_undo(&done, &summary.created_dirs, as_units)
        }
        OpKind::Delete { .. } | OpKind::RemoveEmptyDirs | OpKind::TrashIfUnchanged { .. } => {
            return None
        }
        // El deshacer de comprimir/extraer lo arma el worker de zip (ui-slint), NO build_undo.
        OpKind::Compress { .. } | OpKind::Extract => return None,
    };
    // Sólo avisos (lo sobrescrito, lo que ya existía): igual se registra, bloqueado por
    // `validate` con el motivo. Vacío: no hay nada que decir.
    (!actions.is_empty()).then_some(actions)
}

/// Inverso de lo que dejó en disco una operación que no pasa por el motor (extraer un ZIP),
/// descrito como ítems de copia: los `Done` con su `dest_state`, `is_dir` y huella. Produce lo
/// mismo que deshacer una copia (carpeta intacta como unidad, archivos con huella, carpetas
/// creadas sólo si quedan vacías, lo sobrescrito se deja).
pub fn build_created_undo(items: &[OpItem]) -> Vec<UndoAction> {
    let done: Vec<&OpItem> = items
        .iter()
        .filter(|item| item.outcome == OpOutcome::Done)
        .collect();
    created_undo(&done, &[], true)
}

/// Inverso de lo que crea archivos y carpetas (Copy/Duplicate/CreateDir/CreateFile):
/// - archivo creado → Papelera con su huella; si además apartó al que ocupaba su nombre
///   («Renombrar el existente»), ése vuelve a su nombre después;
/// - archivo que sobrescribió a otro → se deja (`KeptReplaced`: el anterior no vuelve);
/// - archivo sin huella legible → `Unverifiable` (bloquea: no se actúa sin poder verificar);
/// - carpeta creada → se quita al final sólo si quedó vacía, igual que las que la op creó como
///   carpeta padre (`created_dirs`, también las de una op cancelada a mitad);
/// - carpeta que ya existía → no se toca (`KeptExisting` si no hay nada más que hacer).
///
/// Con `as_units` (copias), una carpeta creada entera cuyos archivos tienen todos huella va como
/// unidad ([`UndoAction::TrashCreatedTree`]): un solo elemento en la Papelera si sigue intacta.
fn created_undo(done: &[&OpItem], created_dirs: &[PathBuf], as_units: bool) -> Vec<UndoAction> {
    let key = |p: &Path| crate::path_identity::key(p);
    let (trees, in_tree) = if as_units {
        created_trees(done)
    } else {
        (Vec::new(), HashSet::new())
    };
    let under_tree =
        |path: &Path| !in_tree.is_empty() && path.ancestors().any(|a| in_tree.contains(&key(a)));
    let mut acts = trees;
    let mut displaced_back = Vec::new();
    let mut dirs = Vec::new();
    let mut first_reused = None;
    for item in done.iter().filter(|item| !under_tree(&item.dest)) {
        match (item.is_dir, item.dest_state) {
            (true, DestState::Created) => dirs.push(item.dest.clone()),
            (true, DestState::Reused) => {
                first_reused.get_or_insert_with(|| item.dest.clone());
            }
            (true, DestState::Replaced) => {}
            (false, _) if item.fingerprint_unreadable => acts.push(UndoAction::Unverifiable {
                path: item.dest.clone(),
            }),
            (false, DestState::Created) => {
                acts.push(UndoAction::TrashCreated {
                    path: item.dest.clone(),
                    expected: item.dest_fingerprint,
                });
                if let Some((apartado, fingerprint)) = &item.displaced {
                    displaced_back.push(UndoAction::MoveBack {
                        now: apartado.clone(),
                        back_to: item.dest.clone(),
                        expected: Some(*fingerprint),
                    });
                }
            }
            (false, DestState::Replaced) => acts.push(UndoAction::KeptReplaced {
                path: item.dest.clone(),
            }),
            (false, DestState::Reused) => {}
        }
    }
    acts.extend(displaced_back);
    dirs.extend(created_dirs.iter().filter(|dir| !under_tree(dir)).cloned());
    acts.extend(remove_dirs_deepest_first(dirs));
    if !acts.iter().any(is_actionable) {
        if let Some(path) = first_reused {
            acts.push(UndoAction::KeptExisting { path });
        }
    }
    acts
}

/// Carpetas creadas enteras por la op que pueden deshacerse como unidad: las `Created` de más
/// arriba cuyo contenido registrado es todo creado por la op, con huella legible y sin nada
/// apartado, y que tienen al menos un archivo (una carpeta sin archivos se quita vacía). Devuelve
/// las acciones y las raíces que cubren.
fn created_trees(done: &[&OpItem]) -> (Vec<UndoAction>, HashSet<PathIdentityKey>) {
    let key = |p: &Path| crate::path_identity::key(p);
    let created_dirs: HashSet<_> = done
        .iter()
        .filter(|item| item.is_dir && item.dest_state == DestState::Created)
        .map(|item| key(&item.dest))
        .collect();
    if created_dirs.is_empty() {
        return (Vec::new(), HashSet::new());
    }
    // Raíces: las carpetas creadas sin otra carpeta creada por encima (no se anidan entre sí).
    let roots_list: Vec<&&OpItem> = done
        .iter()
        .filter(|item| item.is_dir && item.dest_state == DestState::Created)
        .filter(|item| {
            !item
                .dest
                .ancestors()
                .skip(1)
                .any(|a| created_dirs.contains(&key(a)))
        })
        .collect();
    let root_index: HashMap<PathIdentityKey, usize> = roots_list
        .iter()
        .enumerate()
        .map(|(idx, root)| (key(&root.dest), idx))
        .collect();
    // Una sola pasada: cada ítem va a la raíz que encuentra entre sus ancestros (a lo sumo una,
    // porque las raíces no se anidan). O(ítems × profundidad), no O(raíces × ítems).
    let mut contents: Vec<Vec<&&OpItem>> = vec![Vec::new(); roots_list.len()];
    for item in done {
        if let Some(idx) = item
            .dest
            .ancestors()
            .skip(1)
            .find_map(|a| root_index.get(&key(a)))
        {
            contents[*idx].push(item);
        }
    }
    let mut acts = Vec::new();
    let mut roots = HashSet::new();
    for (root, inside) in roots_list.into_iter().zip(contents) {
        let all_ours = inside.iter().all(|item| {
            item.dest_state == DestState::Created
                && (item.is_dir
                    || (item.dest_fingerprint.is_some()
                        && !item.fingerprint_unreadable
                        && item.displaced.is_none()))
        });
        let files: Vec<(PathBuf, DestFingerprint)> = inside
            .iter()
            .filter(|item| !item.is_dir)
            .filter_map(|item| Some((item.dest.clone(), item.dest_fingerprint?)))
            .collect();
        if !all_ours || files.is_empty() {
            continue;
        }
        let mut dirs = vec![root.dest.clone()];
        dirs.extend(
            inside
                .iter()
                .filter(|item| item.is_dir)
                .map(|item| item.dest.clone()),
        );
        roots.insert(key(&root.dest));
        acts.push(UndoAction::TrashCreatedTree {
            root: root.dest.clone(),
            files,
            dirs,
        });
    }
    (acts, roots)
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
    /// La op sólo sobrescribió archivos (`overwritten`, el primero en `path`): los anteriores ya
    /// no existen y no hay cómo devolverlos.
    NothingToUndo { path: PathBuf, overwritten: usize },
    /// La op sólo reutilizó una carpeta que ya existía: no hay nada que deshacer.
    AlreadyExisted { path: PathBuf },
    /// No se pudo leer la huella de algo publicado: no se puede verificar qué hay ahora.
    Unverifiable { path: PathBuf },
    /// La comprobación de la entrada se detuvo sin resultado (el hilo que la hacía terminó): no
    /// se sabe si se puede deshacer. Se vuelve a comprobar al pedirlo de nuevo.
    CheckStopped { path: PathBuf },
    /// La comprobación lleva demasiado sin avanzar (p. ej. una unidad de red que no responde).
    CheckTimedOut { path: PathBuf },
    /// El sistema no admite el nombre que habría que recrear (p. ej. `informe.` en Windows).
    InvalidName { path: PathBuf },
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
            Self::NothingToUndo { .. } => "undo.block.nothing_to_undo",
            Self::AlreadyExisted { .. } => "undo.block.already_existed",
            Self::Unverifiable { .. } => "undo.block.unverifiable",
            Self::CheckStopped { .. } => "undo.block.check_stopped",
            Self::CheckTimedOut { .. } => "undo.block.check_timed_out",
            Self::InvalidName { .. } => "undo.block.invalid_name",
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
            | Self::UnrepresentableName { path }
            | Self::NothingToUndo { path, .. }
            | Self::AlreadyExisted { path }
            | Self::Unverifiable { path }
            | Self::CheckStopped { path }
            | Self::CheckTimedOut { path }
            | Self::InvalidName { path } => path,
        }
    }

    /// Cantidad del texto (el `{count}`), sólo en `NothingToUndo`.
    pub fn count(&self) -> Option<usize> {
        match self {
            Self::NothingToUndo { overwritten, .. } => Some(*overwritten),
            _ => None,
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
            Self::NothingToUndo { overwritten, .. } => write!(
                f,
                "sobrescribió {overwritten} archivo(s) y no hay cómo devolverlos: {path}"
            ),
            Self::AlreadyExisted { .. } => write!(f, "la carpeta ya existía: {path}"),
            Self::Unverifiable { .. } => {
                write!(f, "no se pudo verificar lo que dejó la operación: {path}")
            }
            Self::CheckStopped { .. } => {
                write!(f, "la comprobación se detuvo antes de terminar: {path}")
            }
            Self::CheckTimedOut { .. } => write!(f, "no respondió a tiempo: {path}"),
            Self::InvalidName { .. } => {
                write!(f, "el sistema no admite el nombre a recrear: {path}")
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
/// enlaces) y tener exactamente esa huella (de una carpeta, seguir siendo una carpeta); si no se
/// puede leer, se bloquea (fail-closed). Sin huella basta con que exista.
fn check_identity(path: &Path, expected: Option<&DestFingerprint>) -> Result<(), UndoBlock> {
    // Sin huella (historiales previos, lo pendiente de una carpeta que volvió a medias): basta con
    // que la ruta exista, sin seguir enlaces.
    let Some(expected) = expected else {
        return match std::fs::symlink_metadata(path) {
            Ok(_) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(UndoBlock::Gone {
                path: path.to_path_buf(),
            }),
            Err(error) => Err(UndoBlock::CheckFailed {
                path: path.to_path_buf(),
                detail: error.to_string(),
            }),
        };
    };
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if expected.matches(&metadata) => Ok(()),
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
/// `KeptReplaced`/`KeptExisting` sólo informan (pero una entrada que no tiene nada más se
/// bloquea con `NothingToUndo`/`AlreadyExisted`) y `RemoveDirIfEmpty` se comprueba al
/// ejecutarse (una carpeta con contenido o ausente se deja sin error). `Unverifiable` siempre
/// bloquea. Lo que va a la Papelera libera su ruta para un `MoveBack` posterior (devolver un
/// nombre desplazado).
pub fn validate(actions: &[UndoAction]) -> Result<(), UndoBlock> {
    validate_with_beat(actions, &|| {})
}

/// Carpeta con contenido que ya está en una ruta a la que vuelve otra: deshacer mezclaría lo que
/// vuelve con lo que tiene (sin reemplazar nada, eso lo impide [`validate`]). Devuelve la más
/// externa. Puede ser ajena o lo que ya volvió en un deshacer a medias: no se distinguen. Lee el
/// disco: se llama desde un worker, y `beat` avisa que avanza antes de mirar cada carpeta.
pub fn existing_folder(actions: &[UndoAction], beat: &dyn Fn()) -> Option<PathBuf> {
    let mut folders: Vec<&PathBuf> = actions
        .iter()
        .filter_map(|action| match action {
            UndoAction::RestoreDir { back_to } => Some(back_to),
            _ => None,
        })
        .collect();
    folders.sort_by_key(|path| path.components().count());
    folders
        .into_iter()
        .find(|path| {
            beat();
            std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_some())
        })
        .cloned()
}

/// Como [`validate`], llamando a `beat` antes de comprobar cada acción: quien espera distingue una
/// entrada larga que avanza de una unidad que no responde.
pub fn validate_with_beat(actions: &[UndoAction], beat: &dyn Fn()) -> Result<(), UndoBlock> {
    // Sin inverso seguro: el motivo va primero, antes que cualquier traba de rutas.
    if let Some(UndoAction::Incomplete { path }) = actions
        .iter()
        .find(|action| matches!(action, UndoAction::Incomplete { .. }))
    {
        return Err(UndoBlock::Incomplete { path: path.clone() });
    }
    // Fail-closed: algo publicado sin huella legible no se toca a ciegas.
    if let Some(UndoAction::Unverifiable { path }) = actions
        .iter()
        .find(|action| matches!(action, UndoAction::Unverifiable { .. }))
    {
        return Err(UndoBlock::Unverifiable { path: path.clone() });
    }
    // Sólo avisos: la op terminó, pero no dejó nada que se pueda deshacer.
    if !actions.is_empty() && !actions.iter().any(is_actionable) {
        let overwritten: Vec<&PathBuf> = actions
            .iter()
            .filter_map(|action| match action {
                UndoAction::KeptReplaced { path } => Some(path),
                _ => None,
            })
            .collect();
        if let Some(first) = overwritten.first() {
            return Err(UndoBlock::NothingToUndo {
                path: (*first).clone(),
                overwritten: overwritten.len(),
            });
        }
        if let Some(UndoAction::KeptExisting { path }) = actions.first() {
            return Err(UndoBlock::AlreadyExisted { path: path.clone() });
        }
    }
    // Un nombre que el motor no puede recibir sin perderlo: se bloquea en vez de recrear otro.
    if let Some(path) = unrepresentable_name(actions) {
        return Err(UndoBlock::UnrepresentableName { path });
    }
    if let Some(path) = invalid_name(actions) {
        return Err(UndoBlock::InvalidName { path });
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
        beat();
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
                // Sale de su ruta antes de que vuelva un nombre desplazado (fase 2).
                freed.insert(key(path));
            }
            UndoAction::TrashCreatedTree { root, .. } => {
                // Su contenido se recomprueba archivo por archivo al ejecutar; aquí basta con que
                // la carpeta siga siendo una carpeta real.
                match std::fs::symlink_metadata(root) {
                    Ok(meta) if meta.is_dir() && !super::plan::is_link_like(&meta) => {}
                    Ok(_) => {
                        return Err(UndoBlock::Changed { path: root.clone() });
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        return Err(UndoBlock::Gone { path: root.clone() });
                    }
                    Err(error) => {
                        return Err(UndoBlock::CheckFailed {
                            path: root.clone(),
                            detail: error.to_string(),
                        });
                    }
                }
                freed.insert(key(root));
            }
            // Ya se rechazaron antes de recorrer la secuencia.
            UndoAction::Incomplete { .. } | UndoAction::Unverifiable { .. } => {}
            UndoAction::KeptReplaced { .. }
            | UndoAction::KeptExisting { .. }
            | UndoAction::RemoveDirIfEmpty { .. } => {}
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
    recreated_name(actions, |name| name.to_str().is_none())
}

/// Primera ruta cuyo nombre el motor rechazaría al planificar ([`super::is_valid_name`]).
fn invalid_name(actions: &[UndoAction]) -> Option<PathBuf> {
    recreated_name(actions, |name| {
        name.to_str()
            .is_some_and(|name| !super::is_valid_name(name))
    })
}

/// Primera ruta con un nombre que viaja como texto al motor y cumple `rejected`.
fn recreated_name(
    actions: &[UndoAction],
    rejected: impl Fn(&std::ffi::OsStr) -> bool,
) -> Option<PathBuf> {
    for (base, parts) in restore_dir_plans(actions) {
        if parts.iter().any(|part| rejected(part)) {
            return Some(parts.iter().fold(base, |path, part| path.join(part)));
        }
    }
    actions.iter().find_map(|action| match action {
        UndoAction::MoveBack { now, back_to, .. } => renamed_back_name(now, back_to)
            .filter(|name| rejected(name))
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
                conflict: ConflictPolicy::FailIfOccupied,
                guards: Vec::new(),
            })
        })
        .collect()
}

/// Pedidos de un deshacer, en fases ordenadas (ver [`to_requests`]).
pub type UndoPhases = Vec<Vec<OpRequest>>;

/// Re-emite el inverso como `OpRequest`s para el motor de ops, en FASES ORDENADAS. Contrato:
/// dentro de una fase los pedidos son independientes y pueden correr en paralelo; una fase
/// empieza sólo cuando terminaron (bien, mal o cancelados) todos los pedidos de la anterior. Las
/// fases vacías no se incluyen. Nada si [`validate`] lo bloquearía por un nombre que no es
/// Unicode válido.
///
/// 1. Retirar lo creado y devolver lo movido:
///    - `TrashCreated`/`TrashCreatedTree` → un único [`OpKind::TrashIfUnchanged`] con la huella
///      de cada elemento (el worker de Papelera la recomprueba justo antes de enviar);
///    - `MoveBack` con el MISMO nombre → Move agrupado por carpeta de destino;
///    - `MoveBack` con nombre distinto en la misma carpeta (deshacer renames) → UN `BatchRename`
///      con todos los pares EN ORDEN (con uno solo, un Rename simple);
///    - `MoveBack` con nombre distinto en OTRA carpeta → un `Rename` con `dest_dir` por ítem;
///    - `RestoreDir` → `CreateDir` sólo para las carpetas que ninguna otra acción recrea (ver
///      [`restore_dir_requests`]).
///
///    Cada `MoveBack` con huella viaja en [`OpRequest::guards`]: el motor la recomprueba antes
///    de mover y, si no coincide, ese ítem queda `Skipped` con el motivo «cambió».
/// 2. Devolver los nombres desplazados: los `MoveBack` cuyo destino libera la Papelera de la fase
///    1 o el `now` de otro `MoveBack` (el archivo que «Renombrar el existente» apartó, al copiar
///    o al mover, vuelve a su nombre cuando ya no está el nuevo).
/// 3. Quitar carpetas vacías: un único `RemoveEmptyDirs` con las `RemoveDirIfEmpty` y las carpetas
///    de cada `TrashCreatedTree`, de la más profunda a la menos profunda. Debe correr al final o
///    encontrará las carpetas con contenido y las dejará.
///
/// `KeptReplaced`/`KeptExisting`/`Unverifiable`/`Incomplete` no piden nada. Conflictos:
/// [`ConflictPolicy::FailIfOccupied`] (deshacer jamás pisa nada: si algo ocupó la ruta después de
/// validar, ese ítem falla con «la ruta está ocupada» y queda pendiente en la entrada).
pub fn to_requests(actions: &[UndoAction]) -> UndoPhases {
    // Todo o nada: si un nombre no se puede pedir sin cambiarlo, no se pide ninguna parte (un
    // deshacer a medias es peor que uno bloqueado). `validate` ya lo rechaza con el motivo.
    if unrepresentable_name(actions).is_some() {
        return Vec::new();
    }
    let key = |p: &Path| crate::path_identity::key(p);
    let mut trash: Vec<TrashTarget> = Vec::new();
    let mut empty_dirs: Vec<PathBuf> = Vec::new();
    for a in actions {
        match a {
            UndoAction::TrashCreated { path, expected } => trash.push(TrashTarget::File {
                path: path.clone(),
                expected: *expected,
            }),
            UndoAction::TrashCreatedTree { root, files, dirs } => {
                trash.push(TrashTarget::Tree {
                    root: root.clone(),
                    files: files.clone(),
                    dirs: dirs.clone(),
                });
                empty_dirs.extend(dirs.iter().cloned());
            }
            UndoAction::RemoveDirIfEmpty { path } => empty_dirs.push(path.clone()),
            _ => {}
        }
    }
    let trashed: HashSet<_> = trash.iter().map(|target| key(target.path())).collect();
    let second = second_phase_moves(actions, &trashed);
    let mut displaced: Vec<&UndoAction> = Vec::new();
    let mut first: Vec<&UndoAction> = Vec::new();
    for (idx, action) in actions.iter().enumerate() {
        if matches!(action, UndoAction::MoveBack { .. }) {
            if second.contains(&idx) {
                displaced.push(action);
            } else {
                first.push(action);
            }
        }
    }

    let mut phase1: Vec<OpRequest> = restore_dir_requests(actions);
    phase1.extend(move_back_requests(&first));
    if !trash.is_empty() {
        phase1.push(OpRequest {
            kind: OpKind::TrashIfUnchanged {
                targets: trash.clone(),
            },
            sources: trash.iter().map(|t| t.path().to_path_buf()).collect(),
            dest_dir: None,
            conflict: ConflictPolicy::FailIfOccupied,
            guards: Vec::new(),
        });
    }
    let phase2 = move_back_requests(&displaced);
    let mut phase3 = Vec::new();
    if !empty_dirs.is_empty() {
        let mut seen = HashSet::new();
        empty_dirs.retain(|dir| seen.insert(key(dir)));
        empty_dirs.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
        phase3.push(OpRequest {
            kind: OpKind::RemoveEmptyDirs,
            sources: empty_dirs,
            dest_dir: None,
            conflict: ConflictPolicy::FailIfOccupied,
            guards: Vec::new(),
        });
    }
    [phase1, phase2, phase3]
        .into_iter()
        .filter(|phase| !phase.is_empty())
        .collect()
}

/// Índices de los `MoveBack` que van en la fase 2 de [`to_requests`]: los que vuelven a una ruta
/// que libera la Papelera de la fase 1 (`trashed`), o que deja libre otro `MoveBack` que no va
/// en su mismo pedido (el nombre que «Renombrar el existente» apartó vuelve cuando lo nuevo ya
/// salió). Dos renombres en la misma carpeta van en un único `BatchRename` cuyo plan los ordena:
/// entre ellos no hace falta separar fases. También va a la fase 2 todo lo que depende de algo
/// de la fase 2 (una cadena entera).
fn second_phase_moves(
    actions: &[UndoAction],
    trashed: &HashSet<PathIdentityKey>,
) -> HashSet<usize> {
    let key = |p: &Path| crate::path_identity::key(p);
    let same_folder_rename = |now: &Path, back_to: &Path| {
        renamed_back_name(now, back_to).is_some()
            && now.parent().map(key) == back_to.parent().map(key)
    };
    let moves: Vec<(usize, &PathBuf, &PathBuf)> = actions
        .iter()
        .enumerate()
        .filter_map(|(idx, a)| match a {
            UndoAction::MoveBack { now, back_to, .. } => Some((idx, now, back_to)),
            _ => None,
        })
        .collect();
    let leaving: HashMap<PathIdentityKey, (usize, bool)> = moves
        .iter()
        .map(|(idx, now, back_to)| (key(now), (*idx, same_folder_rename(now, back_to))))
        .collect();
    let mut arriving: HashMap<PathIdentityKey, Vec<usize>> = HashMap::new();
    for (idx, _, back_to) in &moves {
        arriving.entry(key(back_to)).or_default().push(*idx);
    }
    let mut second = HashSet::new();
    let mut pending = Vec::new();
    for (idx, now, back_to) in &moves {
        let target = key(back_to);
        let after_other = leaving.get(&target).is_some_and(|(other, other_rename)| {
            other != idx && !(*other_rename && same_folder_rename(now, back_to))
        });
        if (trashed.contains(&target) || after_other) && second.insert(*idx) {
            pending.push((*idx, *now));
        }
    }
    // Lo que vuelve a una ruta que libera algo de la fase 2 también es de la fase 2.
    while let Some((idx, now)) = pending.pop() {
        for dependent in arriving.get(&key(now)).into_iter().flatten() {
            if *dependent != idx && second.insert(*dependent) {
                if let UndoAction::MoveBack { now: dep_now, .. } = &actions[*dependent] {
                    pending.push((*dependent, dep_now));
                }
            }
        }
    }
    second
}

/// Huella esperada de cada `MoveBack` que la tiene, para [`OpRequest::guards`].
fn guards_of(
    moves: &[(&PathBuf, &PathBuf, &Option<DestFingerprint>)],
) -> Vec<(PathBuf, DestFingerprint)> {
    moves
        .iter()
        // El motor compara archivo por archivo: las de carpetas y enlaces las comprueba `validate`.
        .filter_map(|(now, _, expected)| {
            let expected = expected
                .as_ref()
                .filter(|expected| expected.kind == super::FingerprintKind::File)?;
            Some(((*now).clone(), *expected))
        })
        .collect()
}

/// Pedidos que devuelven los `MoveBack` dados (ver [`to_requests`], fase 1).
fn move_back_requests(actions: &[&UndoAction]) -> Vec<OpRequest> {
    type Move<'a> = (&'a PathBuf, &'a PathBuf, &'a Option<DestFingerprint>);
    let mut moves: std::collections::BTreeMap<PathBuf, Vec<Move>> =
        std::collections::BTreeMap::new();
    let mut rename_pairs: Vec<(Move, String)> = Vec::new();
    let mut reqs: Vec<OpRequest> = Vec::new();
    let mut cross_renames: Vec<OpRequest> = Vec::new();
    for action in actions {
        let UndoAction::MoveBack {
            now,
            back_to,
            expected,
        } = action
        else {
            continue;
        };
        let new_name = renamed_back_name(now, back_to);
        if new_name.is_none() {
            if let Some(parent) = back_to.parent() {
                moves
                    .entry(parent.to_path_buf())
                    .or_default()
                    .push((now, back_to, expected));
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
                rename_pairs.push(((now, back_to, expected), name));
            } else {
                // Cambia de carpeta Y de nombre (deshacer un Move cuyo conflicto se resolvió
                // renombrando): un Move con nombre explícito hacia la carpeta original, que llega
                // exactamente a `back_to` (lo que `validate` comprobó). Como Move, cruza volúmenes
                // copiando y borrando; nunca reemplaza (`FailIfOccupied`).
                cross_renames.push(OpRequest {
                    kind: OpKind::MoveAs { new_name: name },
                    sources: vec![now.clone()],
                    dest_dir: Some(parent.to_path_buf()),
                    conflict: ConflictPolicy::FailIfOccupied,
                    guards: guards_of(&[(now, back_to, expected)]),
                });
            }
        }
    }
    for (dest, items) in moves {
        reqs.push(OpRequest {
            kind: OpKind::Move,
            sources: items.iter().map(|(now, _, _)| (*now).clone()).collect(),
            dest_dir: Some(dest),
            conflict: ConflictPolicy::FailIfOccupied,
            guards: guards_of(&items),
        });
    }
    reqs.extend(cross_renames);
    match rename_pairs.len() {
        0 => {}
        1 => {
            let (item, name) = rename_pairs.remove(0);
            reqs.push(OpRequest {
                kind: OpKind::Rename { new_name: name },
                sources: vec![item.0.clone()],
                dest_dir: None,
                conflict: ConflictPolicy::FailIfOccupied,
                guards: guards_of(&[item]),
            });
        }
        _ => {
            let items: Vec<Move> = rename_pairs.iter().map(|(item, _)| *item).collect();
            reqs.push(OpRequest {
                kind: OpKind::BatchRename {
                    new_names: rename_pairs.iter().map(|(_, name)| name.clone()).collect(),
                },
                sources: items.iter().map(|(now, _, _)| (*now).clone()).collect(),
                dest_dir: None,
                conflict: ConflictPolicy::FailIfOccupied,
                guards: guards_of(&items),
            });
        }
    }
    reqs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn una_carpeta_movida_que_ahora_es_un_archivo_no_se_devuelve() {
        let dir = tempfile::tempdir().unwrap();
        let now = dir.path().join("panel").join("fotos");
        std::fs::create_dir_all(&now).unwrap();
        let actions = vec![UndoAction::MoveBack {
            now: now.clone(),
            back_to: dir.path().join("fotos"),
            expected: DestFingerprint::read_moved_node(&now),
        }];
        assert_eq!(validate(&actions), Ok(()));
        assert!(
            to_requests(&actions)[0][0].guards.is_empty(),
            "el pedido sólo lleva huellas de archivos"
        );
        std::fs::remove_dir(&now).unwrap();
        std::fs::write(&now, b"otro").unwrap();
        assert_eq!(validate(&actions), Err(UndoBlock::Changed { path: now }));
    }

    #[cfg(windows)]
    #[test]
    fn un_nombre_que_windows_no_admite_se_bloquea_antes_de_empezar() {
        let dir = tempfile::tempdir().unwrap();
        let now = dir.path().join("informe.txt");
        std::fs::write(&now, b"x").unwrap();
        let back_to = dir.path().join("informe.");
        let actions = vec![UndoAction::MoveBack {
            now,
            back_to: back_to.clone(),
            expected: None,
        }];
        assert_eq!(
            validate(&actions),
            Err(UndoBlock::InvalidName { path: back_to })
        );
    }

    #[test]
    fn la_validacion_da_un_latido_por_accion() {
        let dir = tempfile::tempdir().unwrap();
        let actions: Vec<UndoAction> = (0..5)
            .map(|n| {
                let path = dir.path().join(format!("{n}.txt"));
                std::fs::write(&path, b"x").unwrap();
                UndoAction::TrashCreated {
                    path,
                    expected: None,
                }
            })
            .collect();
        let beats = std::cell::Cell::new(0);
        assert_eq!(
            validate_with_beat(&actions, &|| beats.set(beats.get() + 1)),
            Ok(())
        );
        assert_eq!(beats.get(), 5);
    }

    /// Pedidos de todas las fases, en orden.
    fn flat(actions: &[UndoAction]) -> Vec<OpRequest> {
        to_requests(actions).concat()
    }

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
            guards: Vec::new(),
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
            guards: Vec::new(),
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
            guards: Vec::new(),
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
            guards: Vec::new(),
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
            guards: Vec::new(),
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
            guards: Vec::new(),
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
            guards: Vec::new(),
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
        let reqs = flat(&acts);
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

        // Sin ese choque, volver dentro de la carpeta existente es válido. Vacía no hay mezcla; con
        // algo adentro se informa cuál es, para preguntar antes.
        std::fs::remove_file(origin.join("dir/a.txt")).unwrap();
        assert_eq!(validate(&acts), Ok(()));
        let beats = std::cell::Cell::new(0);
        let beat = || beats.set(beats.get() + 1);
        assert_eq!(existing_folder(&acts, &beat), None);
        let folders = acts
            .iter()
            .filter(|a| matches!(a, UndoAction::RestoreDir { .. }))
            .count();
        assert!(folders > 0);
        assert_eq!(beats.get(), folders, "avisa por cada carpeta que mira");
        std::fs::create_dir(origin.join("dir/sub")).unwrap();
        std::fs::write(origin.join("dir/sub/ajeno.txt"), b"ajeno").unwrap();
        assert_eq!(validate(&acts), Ok(()));
        assert_eq!(existing_folder(&acts, &beat), Some(origin.join("dir")));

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
            guards: Vec::new(),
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
        assert!(flat(&acts)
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
        let reqs = flat(&acts);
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
        let reqs = flat(&acts);
        assert_eq!(reqs.len(), 1);
        assert_eq!(
            reqs[0].kind,
            OpKind::MoveAs {
                new_name: "a.txt".into()
            }
        );
        assert_eq!(reqs[0].dest_dir, Some(p("D:/fotos")));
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
        assert!(flat(std::slice::from_ref(&action)).is_empty());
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
            guards: Vec::new(),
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
        let reqs = flat(&acts);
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
        // Todo es de la primera fase: nada depende de otra cosa.
        assert_eq!(to_requests(&acts).len(), 1);
        let reqs = flat(&acts);
        assert_eq!(reqs.len(), 3);
        // Move agrupado a D:/a con ambos sources.
        assert!(matches!(reqs[0].kind, OpKind::Move));
        assert_eq!(reqs[0].sources.len(), 2);
        assert_eq!(reqs[0].dest_dir, Some(p("D:/a")));
        // Rename individual.
        assert!(matches!(reqs[1].kind, OpKind::Rename { .. }));
        // Papelera al final, con la recomprobación al ejecutar (nunca un `Delete` normal).
        assert_eq!(
            reqs[2].kind,
            OpKind::TrashIfUnchanged {
                targets: vec![TrashTarget::File {
                    path: p("D:/c/copia.txt"),
                    expected: None
                }]
            }
        );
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
            flat(&acts).is_empty(),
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
        assert!(flat(&acts).is_empty());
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
        let reqs = flat(&acts);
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
        assert!(flat(&acts).is_empty());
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
        assert!(flat(&acts).is_empty());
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
            UndoBlock::NothingToUndo {
                path: p("D:/a"),
                overwritten: 2,
            },
            UndoBlock::AlreadyExisted { path: p("D:/a") },
            UndoBlock::Unverifiable { path: p("D:/a") },
            UndoBlock::CheckStopped { path: p("D:/a") },
            UndoBlock::CheckTimedOut { path: p("D:/a") },
            UndoBlock::InvalidName { path: p("D:/a.") },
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
                assert_eq!(
                    text.contains("{count}"),
                    block.count().is_some(),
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
            guards: Vec::new(),
        }
    }

    /// Lo que deshacer mandaría a la Papelera (sin ejecutarlo nunca) y las carpetas que pediría
    /// quitar si están vacías, en el orden de los pedidos.
    /// La Papelera usa `trash_targets` con la recomprobación del worker (sólo lee el disco).
    fn trash_and_empty_dirs(actions: &[UndoAction]) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let reqs = flat(actions);
        let trash = reqs
            .iter()
            .filter_map(|r| match &r.kind {
                OpKind::TrashIfUnchanged { targets } => Some(resolve_guarded_trash(targets).paths),
                _ => None,
            })
            .flatten()
            .collect();
        let dirs = reqs
            .iter()
            .filter(|r| r.kind == OpKind::RemoveEmptyDirs)
            .flat_map(|r| r.sources.clone())
            .collect();
        (trash, dirs)
    }

    /// Ejecuta el deshacer fase por fase dentro del TempDir. La Papelera se simula borrando lo
    /// que el worker mandaría (tras su recomprobación); el resto corre por el motor.
    fn apply_undo_in_fixture(actions: &[UndoAction]) {
        for phase in to_requests(actions) {
            for req in phase {
                match &req.kind {
                    OpKind::TrashIfUnchanged { targets } => {
                        for path in resolve_guarded_trash(targets).paths {
                            if path.is_dir() {
                                std::fs::remove_dir_all(&path).unwrap();
                            } else {
                                std::fs::remove_file(&path).unwrap();
                            }
                        }
                    }
                    _ => {
                        run(&req);
                    }
                }
            }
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
        // La subcarpeta nueva, intacta, va como unidad; la existente no es de la op.
        assert_eq!(
            trash_sorted,
            vec![existing.join("a.txt"), existing.join("sub")]
        );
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
        // Intacta: un solo elemento a la Papelera, la carpeta entera.
        assert_eq!(trash, vec![copied.clone()]);
        let trash_requests: Vec<_> = flat(&actions)
            .into_iter()
            .filter(|r| matches!(r.kind, OpKind::TrashIfUnchanged { .. }))
            .collect();
        assert_eq!(trash_requests.len(), 1);
        assert_eq!(trash_requests[0].sources, vec![copied.clone()]);
        // Si hubiera tenido que ir por archivo, las carpetas se quitarían al final, de la más
        // profunda a la menos profunda.
        assert_eq!(dirs, vec![copied.join("sub"), copied.clone()]);
        assert_eq!(
            flat(&actions).last().map(|r| r.kind.clone()),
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

        // Sólo un archivo sobrescrito: queda en el historial, bloqueado con el motivo (así
        // Ctrl+Z se detiene ahí en vez de deshacer una op anterior).
        let only = copy_req(vec![src.join("pisa.txt")], &dest, ConflictPolicy::Overwrite);
        let summary = run(&only);
        assert_eq!(summary.count_done(), 1);
        let actions = build_undo(&only, &summary).expect("se registra bloqueada");
        assert_eq!(
            validate(&actions),
            Err(UndoBlock::NothingToUndo {
                path: dest.join("pisa.txt"),
                overwritten: 1
            })
        );
        assert!(to_requests(&actions).is_empty());
    }

    #[test]
    fn crear_carpeta_existente_queda_bloqueada_y_la_nueva_solo_se_quita_vacia() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("existe")).unwrap();
        let mkdir = |name: &str| OpRequest {
            kind: OpKind::CreateDir { name: name.into() },
            sources: Vec::new(),
            dest_dir: Some(dir.path().to_path_buf()),
            conflict: ConflictPolicy::Ask,
            guards: Vec::new(),
        };
        let req = mkdir("existe");
        let summary = run(&req);
        assert_eq!(summary.count_done(), 1);
        assert_eq!(summary.items[0].dest_state, DestState::Reused);
        let actions = build_undo(&req, &summary).expect("se registra bloqueada");
        assert_eq!(
            validate(&actions),
            Err(UndoBlock::AlreadyExisted {
                path: dir.path().join("existe")
            })
        );
        assert!(to_requests(&actions).is_empty());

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

        // Otro archivo ocupa la ruta (mismo tamaño): ya no es el que creó la operación. La copia
        // conserva la fecha del origen, escrito hace milisegundos: sin fijar otra fecha, el reloj
        // de Windows (~15 ms) puede darle la misma y la huella (tamaño + fecha) no lo distingue.
        let target = dest.join("a.txt");
        std::fs::rename(&target, dir.path().join("guardado.txt")).unwrap();
        std::fs::write(&target, b"otro-otr").unwrap();
        let other_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&target)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(other_time))
            .unwrap();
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
    fn solo_symlinks_y_junctions_cuentan_como_enlace() {
        // Un marcador de nube (OneDrive/Dropbox) no se puede construir aquí; lo que sí: una
        // carpeta y un archivo normales no son enlaces, un junction sí.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("raiz");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub").join("a.txt"), b"a").unwrap();
        assert!(!crosses_link(&root, &root.join("sub").join("a.txt")));
        let meta = std::fs::symlink_metadata(root.join("sub").join("a.txt")).unwrap();
        assert!(!super::super::plan::is_link_like(&meta));
        let link = root.join("enlace");
        if !super::super::make_junction(&link, &root.join("sub")) {
            return;
        }
        assert!(super::super::plan::is_link_like(
            &std::fs::symlink_metadata(&link).unwrap()
        ));
        assert!(crosses_link(&root, &link.join("a.txt")));
        let _ = std::fs::remove_dir(&link);
    }

    #[test]
    fn renombrar_una_carpeta_se_deshace() {
        let dir = tempfile::tempdir().unwrap();
        let fotos = dir.path().join("fotos");
        std::fs::create_dir(&fotos).unwrap();
        std::fs::write(fotos.join("a.jpg"), b"a").unwrap();
        let req = super::super::rename(fotos.clone(), "imagenes".into());
        let summary = run(&req);
        assert_eq!(summary.count_done(), 1, "{summary:?}");
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()), "{actions:?}");
        apply_undo_in_fixture(&actions);
        assert_eq!(std::fs::read(fotos.join("a.jpg")).unwrap(), b"a");
        assert!(!dir.path().join("imagenes").exists());
    }

    #[test]
    fn renombrar_en_lote_un_archivo_y_una_carpeta_se_deshacen_ambos() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("informe.txt");
        let folder = dir.path().join("fotos");
        std::fs::write(&file, b"i").unwrap();
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("a.jpg"), b"a").unwrap();
        let req = super::super::batch_rename(
            vec![file.clone(), folder.clone()],
            vec!["informe-2026.txt".into(), "fotos-2026".into()],
        );
        let summary = run(&req);
        assert_eq!(summary.count_done(), 2, "{summary:?}");
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()), "{actions:?}");
        apply_undo_in_fixture(&actions);
        assert_eq!(std::fs::read(&file).unwrap(), b"i");
        assert_eq!(std::fs::read(folder.join("a.jpg")).unwrap(), b"a");
        assert!(!dir.path().join("informe-2026.txt").exists());
        assert!(!dir.path().join("fotos-2026").exists());
    }

    #[test]
    fn mover_un_enlace_y_deshacer_lo_devuelve_sin_tocar_lo_enlazado() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("objetivo");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("dato.txt"), b"d").unwrap();
        let link = dir.path().join("enlace");
        if !super::super::make_junction(&link, &target) {
            return;
        }
        let dst = dir.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let req = super::super::transfer(true, vec![link.clone()], dst.clone());
        let summary = run(&req);
        assert_eq!(summary.count_done(), 1, "{summary:?}");
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()), "{actions:?}");
        apply_undo_in_fixture(&actions);
        assert!(std::fs::symlink_metadata(&link).is_ok(), "el enlace volvió");
        assert!(!dst.join("enlace").exists());
        assert_eq!(std::fs::read(target.join("dato.txt")).unwrap(), b"d");
        assert_eq!(std::fs::read(link.join("dato.txt")).unwrap(), b"d");
        let _ = std::fs::remove_dir(&link);
    }

    #[test]
    fn mover_un_enlace_colgante_y_deshacer_lo_devuelve() {
        // El destino del junction se borró después de moverlo: el enlace sigue ahí y vuelve.
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("objetivo");
        std::fs::create_dir(&target).unwrap();
        let link = dir.path().join("enlace");
        if !super::super::make_junction(&link, &target) {
            return;
        }
        let dst = dir.path().join("dst");
        std::fs::create_dir(&dst).unwrap();
        let req = super::super::transfer(true, vec![link.clone()], dst.clone());
        let summary = run(&req);
        assert_eq!(summary.count_done(), 1, "{summary:?}");
        std::fs::remove_dir(&target).unwrap();
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()), "{actions:?}");
        apply_undo_in_fixture(&actions);
        assert!(std::fs::symlink_metadata(&link).is_ok(), "el enlace volvió");
        assert!(std::fs::symlink_metadata(dst.join("enlace")).is_err());
        let _ = std::fs::remove_dir(&link);
    }

    #[test]
    fn move_por_pasos_con_un_enlace_adentro_se_deshace_completo() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, dest) = folder_fixture(dir.path());
        let target = dir.path().join("objetivo");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("dato.txt"), b"d").unwrap();
        if !super::super::make_junction(&folder.join("enlace"), &target) {
            return;
        }
        let req = super::super::transfer(true, vec![folder.clone()], dest.clone());
        let mut plan = super::super::plan::plan(&req).unwrap();
        plan.allow_directory_rename = false;
        let (tx, _rx) = std::sync::mpsc::channel();
        let (_d, conflicts) = std::sync::mpsc::channel();
        let summary = super::super::engine::run_plan(
            &plan,
            &req.kind,
            req.conflict,
            &crate::cancel::CancellationToken::new(),
            &tx,
            &conflicts,
            None,
        );
        assert!(!folder.exists(), "{summary:?}");
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()), "{actions:?}");
        apply_undo_in_fixture(&actions);
        assert_eq!(std::fs::read(folder.join("a.txt")).unwrap(), b"a");
        assert_eq!(
            std::fs::read(folder.join("sub").join("b.txt")).unwrap(),
            b"b"
        );
        assert!(std::fs::symlink_metadata(folder.join("enlace")).is_ok());
        assert_eq!(std::fs::read(target.join("dato.txt")).unwrap(), b"d");
        assert!(!dest.join("carpeta").exists(), "el destino quedó limpio");
        let _ = std::fs::remove_dir(folder.join("enlace"));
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
        for req in flat(&actions) {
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

    // ─────────────── Lote B, parte 2a: fases, recomprobación, carpeta como unidad ───────────────

    fn fp(size: u64) -> DestFingerprint {
        DestFingerprint {
            kind: Default::default(),
            size,
            modified_secs: 1_700_000_000,
            modified_nanos: 0,
            created: None,
            dev: None,
            ino: None,
        }
    }

    /// Corre el motor con `Ask` respondiendo cada conflicto con `decision`.
    fn run_answering(req: &OpRequest, decision: super::super::ConflictAction) -> OpSummary {
        let plan = super::super::plan::plan(req).expect("plan válido");
        let (tx, _rx) = std::sync::mpsc::channel();
        let (answers, conflicts) = std::sync::mpsc::channel();
        for _ in 0..8 {
            answers
                .send(super::super::ConflictDecision {
                    action: decision.clone(),
                    apply_all: false,
                })
                .unwrap();
        }
        super::super::engine::run_plan(
            &plan,
            &req.kind,
            ConflictPolicy::Ask,
            &crate::cancel::CancellationToken::new(),
            &tx,
            &conflicts,
            None,
        )
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn fases_papelera_luego_nombres_desplazados_luego_carpetas_vacias() {
        let acts = vec![
            UndoAction::TrashCreated {
                path: p("D:/d/a.txt"),
                expected: Some(fp(1)),
            },
            UndoAction::MoveBack {
                now: p("D:/d/a (2).txt"),
                back_to: p("D:/d/a.txt"),
                expected: Some(fp(2)),
            },
            UndoAction::MoveBack {
                now: p("D:/x/b.txt"),
                back_to: p("D:/y/b.txt"),
                expected: Some(fp(3)),
            },
            UndoAction::RemoveDirIfEmpty {
                path: p("D:/d/sub"),
            },
        ];
        let phases = to_requests(&acts);
        assert_eq!(phases.len(), 3, "{phases:?}");
        // 1: devolver lo movido y retirar lo creado (en paralelo entre sí).
        let kinds: Vec<_> = phases[0].iter().map(|r| r.kind.clone()).collect();
        assert!(matches!(kinds[0], OpKind::Move));
        assert!(matches!(kinds[1], OpKind::TrashIfUnchanged { .. }));
        assert_eq!(phases[0][0].guards, vec![(p("D:/x/b.txt"), fp(3))]);
        // 2: el desplazado vuelve a su nombre cuando el nuevo ya no está.
        assert_eq!(phases[1].len(), 1);
        assert_eq!(
            phases[1][0].kind,
            OpKind::Rename {
                new_name: "a.txt".into()
            }
        );
        assert_eq!(phases[1][0].sources, vec![p("D:/d/a (2).txt")]);
        assert_eq!(phases[1][0].guards, vec![(p("D:/d/a (2).txt"), fp(2))]);
        // 3: carpetas vacías, al final.
        assert_eq!(phases[2].len(), 1);
        assert_eq!(phases[2][0].kind, OpKind::RemoveEmptyDirs);
        // El desplazado no está «ocupado»: lo libera la Papelera de la fase 1 (`freed`).
        let dir = tempfile::tempdir().unwrap();
        let nuevo = dir.path().join("a.txt");
        let apartado = dir.path().join("a (2).txt");
        std::fs::write(&nuevo, b"nuevo").unwrap();
        std::fs::write(&apartado, b"original").unwrap();
        let freed_only = vec![
            UndoAction::TrashCreated {
                path: nuevo.clone(),
                expected: DestFingerprint::read(&nuevo).unwrap(),
            },
            UndoAction::MoveBack {
                now: apartado.clone(),
                back_to: nuevo.clone(),
                expected: DestFingerprint::read(&apartado).unwrap(),
            },
        ];
        assert_eq!(validate(&freed_only), Ok(()));
        // Sin la Papelera previa, la misma ruta está ocupada.
        assert_eq!(
            validate(&freed_only[1..]),
            Err(UndoBlock::Occupied { path: nuevo })
        );
    }

    /// Un Move entre volúmenes cuyo conflicto se resolvió renombrando («Mantener ambos») vuelve a
    /// su carpeta y a su nombre exactos aunque el rename atómico no cruce volúmenes: el deshacer
    /// copia y borra como cualquier Move, sin pisar lo que haya. Se simula el otro volumen con un
    /// rename que siempre falla con `CrossesDevices`.
    #[test]
    fn deshacer_un_move_renombrado_entre_volumenes_vuelve_con_su_nombre() {
        struct SiempreOtroVolumen;
        impl super::super::engine::NoReplaceRename for SiempreOtroVolumen {
            fn rename_noreplace(&self, _from: &Path, _to: &Path) -> std::io::Result<()> {
                Err(std::io::Error::from(std::io::ErrorKind::CrossesDevices))
            }
        }
        let run_other_volume = |req: &OpRequest| {
            let plan = super::super::plan::plan(req).expect("plan válido");
            let (tx, _rx) = std::sync::mpsc::channel();
            let (_decisions, conflicts) = std::sync::mpsc::channel();
            super::super::engine::run_plan_with_no_replace_rename(
                &plan,
                &req.kind,
                req.conflict,
                &crate::cancel::CancellationToken::new(),
                &tx,
                &conflicts,
                None,
                &SiempreOtroVolumen,
            )
        };
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("a.txt"), b"original").unwrap();
        std::fs::write(dst.join("a.txt"), b"del usuario").unwrap();
        let mut req = super::super::transfer(true, vec![src.join("a.txt")], dst.clone());
        req.conflict = ConflictPolicy::Rename;
        let summary = run_other_volume(&req);
        assert_eq!(summary.count_done(), 1, "{summary:?}");
        assert_eq!(std::fs::read(dst.join("a (2).txt")).unwrap(), b"original");
        let mut actions = build_undo(&req, &summary).expect("deshacible");
        // Una carpeta que quedó con otro nombre vuelve igual, con todo su contenido.
        std::fs::create_dir_all(dst.join("carpeta (2)").join("sub")).unwrap();
        std::fs::write(dst.join("carpeta (2)").join("sub").join("b.txt"), b"b").unwrap();
        actions.push(UndoAction::MoveBack {
            now: dst.join("carpeta (2)"),
            back_to: src.join("carpeta"),
            expected: None,
        });
        assert_eq!(validate(&actions), Ok(()), "{actions:?}");
        for phase in to_requests(&actions) {
            for undo_req in phase {
                let result = run_other_volume(&undo_req);
                assert!(
                    result
                        .items
                        .iter()
                        .all(|item| !matches!(item.outcome, OpOutcome::Failed(_))),
                    "{undo_req:?} → {result:?}"
                );
            }
        }
        assert_eq!(std::fs::read(src.join("a.txt")).unwrap(), b"original");
        assert!(!dst.join("a (2).txt").exists());
        assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"del usuario");
        assert_eq!(
            std::fs::read(src.join("carpeta").join("sub").join("b.txt")).unwrap(),
            b"b"
        );
        assert!(!dst.join("carpeta (2)").exists());
    }

    /// `MoveAs` conserva las defensas del deshacer: no pisa un destino ocupado ni devuelve un
    /// archivo que cambió desde la operación.
    #[test]
    fn move_as_no_pisa_lo_ocupado_ni_devuelve_lo_que_cambio() {
        let failure_of = |summary: &OpSummary| match &summary.items[0].outcome {
            OpOutcome::Failed(detail) => detail.clone(),
            other => panic!("debía fallar: {other:?}"),
        };
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let now = dst.join("a (2).txt");
        std::fs::write(&now, b"original").unwrap();
        let actions = vec![UndoAction::MoveBack {
            now: now.clone(),
            back_to: src.join("a.txt"),
            expected: DestFingerprint::read(&now).unwrap(),
        }];
        let reqs = flat(&actions);
        assert_eq!(reqs.len(), 1);
        assert!(matches!(reqs[0].kind, OpKind::MoveAs { .. }));
        // Alguien ocupó el nombre original después de validar.
        std::fs::write(src.join("a.txt"), b"nuevo del usuario").unwrap();
        let occupied = run(&reqs[0]);
        assert!(matches!(
            super::super::parse_failure(&failure_of(&occupied)),
            Some(super::super::OpFailure::DestinationOccupied { .. })
        ));
        assert_eq!(
            std::fs::read(src.join("a.txt")).unwrap(),
            b"nuevo del usuario"
        );
        std::fs::remove_file(src.join("a.txt")).unwrap();
        // El archivo cambió desde la operación: no vuelve.
        std::fs::write(&now, b"editado despues").unwrap();
        let changed = run(&reqs[0]);
        assert!(matches!(changed.items[0].outcome, OpOutcome::Skipped));
        assert!(matches!(
            changed.items[0]
                .skip_reason
                .as_deref()
                .and_then(super::super::parse_failure),
            Some(super::super::OpFailure::ChangedSinceOperation { .. })
        ));
        assert!(now.exists());
        assert!(!src.join("a.txt").exists());
    }

    #[test]
    fn deshacer_un_move_no_devuelve_lo_que_cambio_despues_de_validar() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("a.txt"), b"a").unwrap();
        std::fs::write(src.join("b.txt"), b"b").unwrap();
        let req = super::super::transfer(
            true,
            vec![src.join("a.txt"), src.join("b.txt")],
            dst.clone(),
        );
        let summary = run(&req);
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()));
        // Entre validar y ejecutar, el usuario reemplaza a.txt por otro contenido.
        std::fs::write(dst.join("a.txt"), b"otro contenido").unwrap();
        let mut results = Vec::new();
        for phase in to_requests(&actions) {
            for req in phase {
                results.push(run(&req));
            }
        }
        assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"otro contenido");
        assert!(!src.join("a.txt").exists());
        assert_eq!(std::fs::read(src.join("b.txt")).unwrap(), b"b");
        let skipped = results
            .iter()
            .flat_map(|s| s.items.iter())
            .find(|i| i.src.as_deref() == Some(dst.join("a.txt").as_path()))
            .expect("ítem de a.txt");
        assert_eq!(skipped.outcome, OpOutcome::Skipped);
        assert!(matches!(
            super::super::parse_failure(skipped.skip_reason.as_deref().unwrap()),
            Some(super::super::OpFailure::ChangedSinceOperation { .. })
        ));
    }

    #[test]
    fn papelera_del_deshacer_recomprueba_cada_huella_al_ejecutar() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("a.txt"), b"a").unwrap();
        std::fs::write(src.join("b.txt"), b"b").unwrap();
        let req = copy_req(
            vec![src.join("a.txt"), src.join("b.txt")],
            &dst,
            ConflictPolicy::Skip,
        );
        let summary = run(&req);
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()));
        std::fs::write(dst.join("a.txt"), b"editado tras validar").unwrap();
        let reqs = flat(&actions);
        let OpKind::TrashIfUnchanged { targets } = &reqs[0].kind else {
            panic!("{reqs:?}");
        };
        let resolved = resolve_guarded_trash(targets);
        assert_eq!(resolved.paths, vec![dst.join("b.txt")]);
        assert_eq!(resolved.skipped.len(), 1);
        assert_eq!(resolved.skipped[0].dest, dst.join("a.txt"));
        assert_eq!(resolved.skipped[0].outcome, OpOutcome::Skipped);
        assert!(matches!(
            super::super::parse_failure(resolved.skipped[0].skip_reason.as_deref().unwrap()),
            Some(super::super::OpFailure::ChangedSinceOperation { .. })
        ));
    }

    #[test]
    fn papelera_del_deshacer_informa_lo_que_ya_no_existe_como_ausente() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, b"a").unwrap();
        let expected = DestFingerprint::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let resolved = resolve_guarded_trash(&[TrashTarget::File {
            path: file.clone(),
            expected,
        }]);
        assert!(resolved.paths.is_empty());
        assert!(matches!(
            super::super::parse_failure(resolved.skipped[0].skip_reason.as_deref().unwrap()),
            Some(super::super::OpFailure::GoneSinceOperation { .. })
        ));
    }

    #[test]
    fn los_pedidos_del_deshacer_nunca_reemplazan() {
        let acts = vec![
            UndoAction::MoveBack {
                now: p("D:/x/b.txt"),
                back_to: p("D:/y/b.txt"),
                expected: Some(fp(3)),
            },
            UndoAction::MoveBack {
                now: p("D:/x/c.txt"),
                back_to: p("D:/x/c-original.txt"),
                expected: Some(fp(4)),
            },
            UndoAction::MoveBack {
                now: p("D:/x/d.txt"),
                back_to: p("D:/z/d-original.txt"),
                expected: Some(fp(5)),
            },
            UndoAction::RestoreDir {
                back_to: p("D:/w/vacia"),
            },
        ];
        for req in flat(&acts) {
            assert_eq!(req.conflict, ConflictPolicy::FailIfOccupied, "{req:?}");
        }
    }

    #[test]
    fn carpeta_con_un_archivo_editado_va_por_archivo_y_el_editado_se_queda() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, dest) = folder_fixture(dir.path());
        let req = copy_req(vec![folder], &dest, ConflictPolicy::Skip);
        let summary = run(&req);
        let copied = dest.join("carpeta");
        std::fs::write(copied.join("a.txt"), b"editado por el usuario").unwrap();

        let actions = build_undo(&req, &summary).expect("deshacible");
        assert!(matches!(actions[0], UndoAction::TrashCreatedTree { .. }));
        let (trash, _) = trash_and_empty_dirs(&actions);
        assert_eq!(trash, vec![copied.join("sub").join("b.txt")]);
        apply_undo_in_fixture(&actions);
        assert_eq!(names_in(&copied), vec!["a.txt".to_string()]);
        assert_eq!(
            std::fs::read(copied.join("a.txt")).unwrap(),
            b"editado por el usuario"
        );
    }

    #[test]
    fn carpeta_con_un_archivo_agregado_no_va_entera_a_la_papelera() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, dest) = folder_fixture(dir.path());
        let req = copy_req(vec![folder], &dest, ConflictPolicy::Skip);
        let summary = run(&req);
        let copied = dest.join("carpeta");
        std::fs::write(copied.join("sub").join("mio.txt"), b"mio").unwrap();
        let actions = build_undo(&req, &summary).expect("deshacible");
        let (trash, _) = trash_and_empty_dirs(&actions);
        assert!(!trash.contains(&copied));
        assert_eq!(trash.len(), 2);
        apply_undo_in_fixture(&actions);
        assert_eq!(names_in(&copied), vec!["sub".to_string()]);
        assert_eq!(names_in(&copied.join("sub")), vec!["mio.txt".to_string()]);
    }

    #[test]
    fn carpeta_con_un_enlace_dentro_va_por_archivo_y_no_toca_lo_enlazado() {
        // El usuario mueve la subcarpeta copiada `sub` a otra parte y deja en su lugar un enlace
        // llamado `sub` que apunta a ella: a través del enlace se ven los MISMOS archivos con las
        // MISMAS huellas. Deshacer no debe mandar a la Papelera nada a través del enlace.
        let dir = tempfile::tempdir().unwrap();
        let (folder, dest) = folder_fixture(dir.path());
        let req = copy_req(vec![folder], &dest, ConflictPolicy::Skip);
        let summary = run(&req);
        let copied = dest.join("carpeta");
        let moved_sub = dir.path().join("afuera");
        std::fs::rename(copied.join("sub"), &moved_sub).unwrap();
        if !super::super::make_junction(&copied.join("sub"), &moved_sub) {
            return;
        }
        let actions = build_undo(&req, &summary).expect("deshacible");
        let UndoAction::TrashCreatedTree { files, dirs, .. } = &actions[0] else {
            panic!("se esperaba la carpeta como unidad: {actions:?}");
        };
        assert!(!tree_is_exclusively_ours(
            &copied,
            &tree_expectation(files, dirs)
        ));
        let (trash, _) = trash_and_empty_dirs(&actions);
        assert!(!trash.contains(&copied));
        assert!(
            !trash
                .iter()
                .any(|path| path.starts_with(copied.join("sub"))),
            "nada a través del enlace: {trash:?}"
        );
        apply_undo_in_fixture(&actions);
        assert_eq!(names_in(&copied), vec!["sub".to_string()]);
        assert_eq!(std::fs::read(moved_sub.join("b.txt")).unwrap(), b"b");
        let _ = std::fs::remove_dir(copied.join("sub"));
    }

    #[test]
    fn la_raiz_enlazada_nunca_cuenta_como_carpeta_propia() {
        // El enlace apunta a una carpeta con EXACTAMENTE lo esperado: lo único que la distingue
        // es ser un enlace.
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("a.txt"), b"a").unwrap();
        let link = dir.path().join("enlace");
        if !super::super::make_junction(&link, &target) {
            return;
        }
        let fingerprint = DestFingerprint::read(&target.join("a.txt"))
            .unwrap()
            .unwrap();
        let through_link = tree_expectation(&[(link.join("a.txt"), fingerprint)], &[]);
        let real = tree_expectation(&[(target.join("a.txt"), fingerprint)], &[]);
        assert!(tree_is_exclusively_ours(&target, &real));
        assert!(!tree_is_exclusively_ours(&link, &through_link));
        // Tampoco va archivo por archivo a través del enlace.
        let resolved = resolve_guarded_trash(&[TrashTarget::Tree {
            root: link.clone(),
            files: vec![(link.join("a.txt"), fingerprint)],
            dirs: vec![link.clone()],
        }]);
        assert!(resolved.paths.is_empty(), "{resolved:?}");
        assert_eq!(resolved.skipped.len(), 1);
        let _ = std::fs::remove_dir(&link);
    }

    #[test]
    fn renombrar_el_existente_y_deshacer_deja_solo_el_original() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("a.txt"), b"NUEVO").unwrap();
        std::fs::write(dst.join("a.txt"), b"ORIGINAL").unwrap();
        let req = copy_req(vec![src.join("a.txt")], &dst, ConflictPolicy::Ask);
        let summary = run_answering(&req, super::super::ConflictAction::RenameExisting);
        assert_eq!(summary.count_done(), 1, "{summary:?}");
        let item = &summary.items[0];
        let (apartado, _) = item.displaced.clone().expect("registra el desplazado");
        assert_eq!(std::fs::read(&apartado).unwrap(), b"ORIGINAL");

        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()));
        assert_eq!(to_requests(&actions).len(), 2);
        apply_undo_in_fixture(&actions);
        assert_eq!(names_in(&dst), vec!["a.txt".to_string()]);
        assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"ORIGINAL");
    }

    #[test]
    fn carpetas_creadas_enteras_se_agrupan_en_tiempo_lineal() {
        // 500 carpetas × 200 archivos, sólo en memoria. Asignar cada ítem a su raíz recorriendo
        // sus ancestros es O(ítems × profundidad); compararlo con cada raíz (O(raíces × ítems),
        // 50 millones de comparaciones) tarda decenas de segundos en debug. El margen es amplio.
        let mut items = Vec::new();
        for folder in 0..500 {
            let root = p(&format!("D:/dst/carpeta{folder}"));
            items.push(OpItem {
                is_dir: true,
                ..OpItem::new(root.clone(), OpOutcome::Done, None)
            });
            for file in 0..200 {
                items.push(OpItem {
                    dest_fingerprint: Some(fp(file)),
                    ..OpItem::new(
                        root.join("sub").join(format!("f{file}.txt")),
                        OpOutcome::Done,
                        None,
                    )
                });
            }
        }
        let start = std::time::Instant::now();
        let actions = build_created_undo(&items);
        let elapsed = start.elapsed();
        assert_eq!(
            actions
                .iter()
                .filter(|a| matches!(a, UndoAction::TrashCreatedTree { files, .. } if files.len() == 200))
                .count(),
            500
        );
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "agrupar 100 500 ítems tardó {elapsed:?}"
        );
    }

    #[test]
    fn mover_con_renombrar_el_existente_y_deshacer_devuelve_ambos() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("a.txt"), b"NUEVO").unwrap();
        std::fs::write(dst.join("a.txt"), b"ORIGINAL").unwrap();
        let req = OpRequest {
            kind: OpKind::Move,
            sources: vec![src.join("a.txt")],
            dest_dir: Some(dst.clone()),
            conflict: ConflictPolicy::Ask,
            guards: Vec::new(),
        };
        let summary = run_answering(&req, super::super::ConflictAction::RenameExisting);
        assert_eq!(summary.count_done(), 1, "{summary:?}");
        let (apartado, _) = summary.items[0]
            .displaced
            .clone()
            .expect("registra el desplazado");

        let actions = build_undo(&req, &summary).expect("deshacible");
        assert!(
            actions.iter().any(|a| matches!(
                a,
                UndoAction::MoveBack { now, back_to, .. } if *now == apartado && *back_to == dst.join("a.txt")
            )),
            "el desplazado vuelve a su nombre: {actions:?}"
        );
        assert_eq!(validate(&actions), Ok(()));
        let phases = to_requests(&actions);
        assert_eq!(phases.len(), 2, "el desplazado va en la fase 2: {phases:?}");
        assert!(phases[1]
            .iter()
            .all(|r| r.sources == vec![apartado.clone()]));
        apply_undo_in_fixture(&actions);
        assert_eq!(names_in(&dst), vec!["a.txt".to_string()]);
        assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"ORIGINAL");
        assert_eq!(std::fs::read(src.join("a.txt")).unwrap(), b"NUEVO");
    }

    #[test]
    fn crear_carpetas_anidadas_registra_solo_las_que_faltaban() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("a")).unwrap();
        let req = OpRequest {
            kind: OpKind::CreateDir {
                name: "a/b/c".into(),
            },
            sources: Vec::new(),
            dest_dir: Some(dir.path().to_path_buf()),
            conflict: ConflictPolicy::Ask,
            guards: Vec::new(),
        };
        let summary = run(&req);
        assert_eq!(summary.count_done(), 1, "{summary:?}");
        let a = dir.path().join("a");
        assert_eq!(
            summary.created_dirs,
            vec![a.join("b"), a.join("b").join("c")]
        );
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(
            actions,
            vec![
                UndoAction::RemoveDirIfEmpty {
                    path: a.join("b").join("c")
                },
                UndoAction::RemoveDirIfEmpty { path: a.join("b") },
            ]
        );
        apply_undo_in_fixture(&actions);
        assert!(a.is_dir(), "la que ya existía se queda");
        assert!(!a.join("b").exists());
    }

    #[test]
    fn move_que_no_llego_a_la_carpeta_igual_la_quita_si_quedo_vacia() {
        // El paso de la carpeta (postorden) no se ejecutó: sólo `created_dirs` sabe que es nueva.
        let dir = tempfile::tempdir().unwrap();
        let (folder, dest) = folder_fixture(dir.path());
        let req = super::super::transfer(true, vec![folder.clone()], dest.clone());
        let mut plan = super::super::plan::plan(&req).unwrap();
        plan.allow_directory_rename = false;
        let root_step = plan
            .steps
            .iter_mut()
            .find(|s| s.is_dir && s.to == dest.join("carpeta"))
            .unwrap();
        root_step.planned_failure = Some("simulado".into());
        let (tx, _rx) = std::sync::mpsc::channel();
        let (_d, conflicts) = std::sync::mpsc::channel();
        let summary = super::super::engine::run_plan(
            &plan,
            &req.kind,
            req.conflict,
            &crate::cancel::CancellationToken::new(),
            &tx,
            &conflicts,
            None,
        );
        assert!(
            summary.created_dirs.contains(&dest.join("carpeta")),
            "{summary:?}"
        );
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()));
        apply_undo_in_fixture(&actions);
        assert_eq!(std::fs::read(folder.join("a.txt")).unwrap(), b"a");
        assert!(!dest.join("carpeta").exists());
    }

    #[test]
    fn copia_cancelada_a_mitad_deshace_solo_lo_creado() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let dest = dir.path().join("dest");
        std::fs::create_dir_all(src.join("nueva").join("vacia")).unwrap();
        std::fs::write(src.join("nueva").join("x.txt"), b"x").unwrap();
        std::fs::create_dir_all(src.join("existe")).unwrap();
        std::fs::write(src.join("existe").join("k.txt"), b"nuevo").unwrap();
        std::fs::write(src.join("existe").join("z.txt"), b"z").unwrap();
        std::fs::create_dir_all(dest.join("existe")).unwrap();
        std::fs::write(dest.join("existe").join("k.txt"), b"del usuario").unwrap();
        let req = copy_req(
            vec![src.join("nueva"), src.join("existe")],
            &dest,
            ConflictPolicy::Ask,
        );
        let plan = super::super::plan::plan(&req).unwrap();
        // En el primer conflicto (existe/k.txt) el usuario cancela la operación.
        let token = crate::cancel::CancellationToken::new();
        let (tx, rx) = std::sync::mpsc::channel();
        let (_answers, conflicts) = std::sync::mpsc::channel();
        let worker_token = token.clone();
        let kind = req.kind.clone();
        let worker = std::thread::spawn(move || {
            super::super::engine::run_plan(
                &plan,
                &kind,
                ConflictPolicy::Ask,
                &worker_token,
                &tx,
                &conflicts,
                None,
            )
        });
        for msg in rx {
            if matches!(msg, super::super::OpMsg::Conflict(_)) {
                token.cancel();
            }
        }
        let summary = worker.join().unwrap();
        assert!(!dest.join("existe").join("z.txt").exists(), "{summary:?}");

        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()));
        apply_undo_in_fixture(&actions);
        assert_eq!(names_in(&dest), vec!["existe".to_string()]);
        assert_eq!(names_in(&dest.join("existe")), vec!["k.txt".to_string()]);
        assert_eq!(
            std::fs::read(dest.join("existe").join("k.txt")).unwrap(),
            b"del usuario"
        );
    }

    #[test]
    fn deshacer_un_reemplazo_de_carpeta_queda_bloqueado_con_motivo() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, dest) = folder_fixture(dir.path());
        let existing = dest.join("carpeta");
        std::fs::create_dir(&existing).unwrap();
        std::fs::write(existing.join("previo.txt"), b"del usuario").unwrap();
        let req = copy_req(vec![folder], &dest, ConflictPolicy::Overwrite);
        let mut plan = super::super::plan::plan(&req).unwrap();
        super::super::apply_folder_decision(
            &mut plan,
            &existing,
            super::super::FolderDecision::Replace,
        );
        let (tx, _rx) = std::sync::mpsc::channel();
        let (_d, conflicts) = std::sync::mpsc::channel();
        let summary = super::super::engine::run_plan(
            &plan,
            &req.kind,
            req.conflict,
            &crate::cancel::CancellationToken::new(),
            &tx,
            &conflicts,
            None,
        );
        assert_eq!(summary.count_failed(), 0, "{summary:?}");
        assert!(!existing.join("previo.txt").exists());
        assert!(summary
            .items
            .iter()
            .filter(|i| i.outcome == OpOutcome::Done)
            .all(|i| i.dest_state == DestState::Replaced));
        let actions = build_undo(&req, &summary).expect("queda en el historial");
        assert!(matches!(
            validate(&actions),
            Err(UndoBlock::NothingToUndo { overwritten: 2, .. })
        ));
        assert!(to_requests(&actions).is_empty());
    }

    #[test]
    fn crear_archivo_editado_despues_bloquea_con_changed() {
        let dir = tempfile::tempdir().unwrap();
        let req = OpRequest {
            kind: OpKind::CreateFile {
                name: "nuevo.txt".into(),
                content: Default::default(),
            },
            sources: Vec::new(),
            dest_dir: Some(dir.path().to_path_buf()),
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        };
        let summary = run(&req);
        let path = dir.path().join("nuevo.txt");
        assert!(summary.items[0].dest_fingerprint.is_some(), "{summary:?}");
        std::fs::write(&path, b"el usuario escribio algo").unwrap();
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Err(UndoBlock::Changed { path }));
    }

    #[test]
    fn duplicar_y_renombrar_en_lote_registran_huella() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, b"a").unwrap();
        let req = OpRequest {
            kind: OpKind::Duplicate,
            sources: vec![file.clone()],
            dest_dir: Some(dir.path().to_path_buf()),
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        };
        let summary = run(&req);
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert!(
            matches!(
                &actions[0],
                UndoAction::TrashCreated {
                    expected: Some(_),
                    ..
                }
            ),
            "{actions:?}"
        );

        let req = super::super::batch_rename(vec![file.clone()], vec!["b.txt".into()]);
        let summary = run(&req);
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert!(
            matches!(
                &actions[0],
                UndoAction::MoveBack {
                    expected: Some(_),
                    ..
                }
            ),
            "{actions:?}"
        );
        let phases = to_requests(&actions);
        assert_eq!(phases[0][0].guards.len(), 1);
    }

    #[test]
    fn huella_ilegible_bloquea_en_vez_de_actuar_sin_verificar() {
        let mut fresh = OpItem::new(p("D:/d/a.txt"), OpOutcome::Done, Some(p("D:/s/a.txt")));
        fresh.fingerprint_unreadable = true;
        let req = OpRequest {
            kind: OpKind::Copy,
            sources: vec![p("D:/s/a.txt")],
            dest_dir: Some(p("D:/d")),
            conflict: ConflictPolicy::Skip,
            guards: Vec::new(),
        };
        let summary = OpSummary {
            items: vec![fresh],
            ..Default::default()
        };
        let actions = build_undo(&req, &summary).expect("queda en el historial");
        assert_eq!(
            validate(&actions),
            Err(UndoBlock::Unverifiable {
                path: p("D:/d/a.txt")
            })
        );
        assert!(to_requests(&actions).is_empty());
        // Una entrada previa al lote (sin huella ni marca) sigue el camino anterior.
        let old = OpSummary {
            items: vec![OpItem::new(p("D:/d/a.txt"), OpOutcome::Done, None)],
            ..Default::default()
        };
        assert_eq!(
            build_undo(&req, &old),
            Some(vec![UndoAction::TrashCreated {
                path: p("D:/d/a.txt"),
                expected: None
            }])
        );
    }

    #[test]
    fn move_por_pasos_con_fusion_deja_el_contenido_previo_del_usuario() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, dest) = folder_fixture(dir.path());
        let existing = dest.join("carpeta");
        std::fs::create_dir(&existing).unwrap();
        std::fs::write(existing.join("previo.txt"), b"del usuario").unwrap();
        let req = super::super::transfer(true, vec![folder.clone()], dest.clone());
        let summary = run(&req);
        assert_eq!(summary.count_failed(), 0, "{summary:?}");
        assert!(!folder.exists());
        let actions = build_undo(&req, &summary).expect("deshacible");
        assert_eq!(validate(&actions), Ok(()));
        apply_undo_in_fixture(&actions);
        assert_eq!(std::fs::read(folder.join("a.txt")).unwrap(), b"a");
        assert_eq!(
            std::fs::read(folder.join("sub").join("b.txt")).unwrap(),
            b"b"
        );
        assert_eq!(names_in(&existing), vec!["previo.txt".to_string()]);
        assert_eq!(
            std::fs::read(existing.join("previo.txt")).unwrap(),
            b"del usuario"
        );
    }
}
