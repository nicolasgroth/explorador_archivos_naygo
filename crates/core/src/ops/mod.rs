// Naygo — operaciones de archivo: modelo de tipos (puro, sin egui ni Windows).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Tipos que describen una operación de archivo (copiar/mover/eliminar/renombrar/
//! crear), su plan (pasos + bytes), los mensajes del motor (progreso/conflicto/fin)
//! y el resumen. La planificación (`plan`) y la ejecución (`engine`) viven en sus
//! propios submódulos. Todo el modelo es serializable (útil para el journal de ops-B).

pub mod actions;
pub mod engine;
#[cfg(test)]
mod failure_tests;
pub mod fingerprint;
pub mod in_use;
pub mod journal;
pub mod links;
#[cfg(test)]
mod links_tests;
pub mod names;
pub mod plan;
pub mod plan_async;
pub mod retry;
#[cfg(test)]
mod skip_tests;
pub mod undo;

pub use actions::{
    batch_rename, create, create_file_with, delete, parse_new_folders, rename, transfer,
    FolderSpec, NewFolderError,
};
pub use engine::{
    disable_tree_replacement_recovery, recover_tree_replacements_in_parent, run_plan,
    run_plan_with_no_replace_rename, spawn, spawn_with_no_replace_rename, NativeNoReplaceRename,
    NoReplaceRename,
};
pub use fingerprint::{DestFingerprint, FingerprintKind};
pub use journal::{
    journal_path, remove, resume_plan, scan, FileFingerprint, JournalSeed, JournalWriter,
    OpJournal, ResumePlan,
};
pub use links::{LinkMode, LinkPlan};
pub use names::{dedup_name, is_valid_name};
pub use plan::{plan, PlanError};
pub use plan_async::{spawn_plan, spawn_plan_following_links, spawn_resume_plan, PlanMsg};

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Contenido con el que nace un archivo nuevo.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NewFileContent {
    #[default]
    Empty,
    Bytes(Vec<u8>),
    /// Copia del contenido de esta plantilla (la leen los workers, nunca la UI).
    Template(PathBuf),
}

impl NewFileContent {
    pub fn is_empty(&self) -> bool {
        matches!(self, NewFileContent::Empty)
    }
}

/// Qué operación se pide.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpKind {
    Copy,
    /// Copia en la misma carpeta con un destino único generado por el planificador.
    /// Nunca pisa el original ni pregunta por conflicto: el nombre se desambigua antes de ejecutar.
    Duplicate,
    Move,
    /// Interno de Deshacer: mover el ÚNICO origen a `dest_dir` con el nombre `new_name` (deshacer
    /// un Move cuyo conflicto se resolvió renombrando). Se ejecuta exactamente como un Move
    /// (rename atómico o, entre volúmenes, copiar y borrar), con el nombre de destino explícito.
    MoveAs {
        new_name: String,
    },
    Delete {
        to_trash: bool,
    },
    Rename {
        new_name: String,
    },
    /// Renombrar en lote (R3): `new_names[i]` es el nombre nuevo de `sources[i]`.
    /// Cada paso renombra dentro de su propia carpeta. UNA sola op → UNA entrada
    /// en el journal/historial (deshacible como un paso).
    BatchRename {
        new_names: Vec<String>,
    },
    CreateDir {
        name: String,
    },
    CreateFile {
        name: String,
        #[serde(default, skip_serializing_if = "NewFileContent::is_empty")]
        content: NewFileContent,
    },
    /// Comprimir `sources` en un `.zip` llamado `dest_name`, dentro de `dest_dir` del OpRequest.
    Compress {
        dest_name: String,
    },
    /// Extraer el `.zip` (único source) dentro de `dest_dir` del OpRequest.
    Extract,
    /// Interno de Deshacer: quitar cada carpeta de `sources` SÓLO si está vacía, en el orden
    /// dado (de la más profunda a la menos profunda). Una carpeta con contenido, un enlace o una
    /// ruta que ya no existe se deja como está (`Skipped`): pudo recibir contenido del usuario.
    /// Nunca borra archivos ni recorre el árbol.
    RemoveEmptyDirs,
    /// Interno de Deshacer: mandar a la Papelera lo que la operación creó, sólo si sigue siendo
    /// lo que dejó (ver [`undo::TrashTarget`] y [`undo::resolve_guarded_trash`]). `sources` repite
    /// las rutas de `targets` (para mostrar). La ejecuta el worker de Papelera de la UI, que
    /// recomprueba cada huella justo antes de actuar; el motor de copia no la ejecuta.
    TrashIfUnchanged {
        targets: Vec<undo::TrashTarget>,
    },
}

impl OpKind {
    /// `true` si la op mueve sus orígenes (Move o su variante con nombre explícito).
    pub fn is_move(&self) -> bool {
        matches!(self, OpKind::Move | OpKind::MoveAs { .. })
    }
}

/// Qué hacer ante un nombre que ya existe en el destino.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictPolicy {
    /// Preguntar a la UI (emite `OpMsg::Conflict` y espera la decisión).
    Ask,
    Overwrite,
    Skip,
    Rename,
    /// Deshacer: nunca reemplaza ni omite en silencio. Un destino ocupado hace fallar ese ítem
    /// con [`DESTINATION_OCCUPIED_FAILURE`] (no se toca ni lo que vuelve ni lo que ocupa).
    FailIfOccupied,
}

/// Solicitud de operación, armada por la UI desde la selección.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpRequest {
    pub kind: OpKind,
    pub sources: Vec<PathBuf>,
    /// Carpeta destino (Copy/Move). `None` para Delete/Rename/Create.
    pub dest_dir: Option<PathBuf>,
    pub conflict: ConflictPolicy,
    /// Huellas esperadas por ORIGEN (Deshacer: lo que se devuelve debe seguir siendo el archivo
    /// que dejó la operación). El motor recomprueba cada una justo antes de mover ese origen; si
    /// no coincide, el paso falla con [`CHANGED_SINCE_OPERATION_FAILURE`] sin tocar nada. Vacío
    /// en las operaciones normales.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guards: Vec<(PathBuf, DestFingerprint)>,
}

/// Prefijo estable de un fallo planificado de CARPETA (no se pudo enumerar). Le sigue, tras
/// `PLANNED_FAILURE_SEPARATOR`, el texto del error del sistema. core no conoce i18n: la UI
/// reconoce el prefijo con [`parse_unreadable_folder`] y antepone el contexto traducido.
pub const UNREADABLE_FOLDER_FAILURE: &str = "naygo:unreadable-folder";

/// Separador (US, no imprimible) entre el prefijo y el motivo de un fallo planificado.
const PLANNED_FAILURE_SEPARATOR: char = '\u{1f}';

/// Motivo estructurado de una carpeta que no se pudo leer durante la planificación.
pub fn unreadable_folder_failure(reason: &str) -> String {
    format!("{UNREADABLE_FOLDER_FAILURE}{PLANNED_FAILURE_SEPARATOR}{reason}")
}

/// Un enlace (symlink/junction) que Copiar no recrea en el destino. Campo: ruta del origen.
pub const LINK_NOT_COPIED_FAILURE: &str = "naygo:link-not-copied";

/// Un enlace que Mover no pudo renombrar como enlace (p. ej. otro volumen); quedó en el origen.
/// Campos: ruta del origen y error del sistema.
pub const LINK_NOT_MOVED_FAILURE: &str = "naygo:link-not-moved";

/// Un enlace que no se pudo recrear en el destino (sin permiso, otro tipo de disco). Campos: ruta del
/// origen y error del sistema.
pub const LINK_NOT_RECREATED_FAILURE: &str = "naygo:link-not-recreated";

/// Un enlace cuyo contenido no se puede copiar: apunta a algo que ya no existe o a una carpeta que lo
/// contiene a él o al destino (la copia no terminaría nunca). Campo: ruta del origen.
pub const LINK_NOT_FOLLOWED_FAILURE: &str = "naygo:link-not-followed";

/// [`OpItem::skip_reason`] de un enlace que el usuario eligió no copiar. Campo: ruta del origen.
pub const LINK_SKIPPED: &str = "naygo:link-skipped";

/// La copia de un archivo terminó pero no se pudo publicar en su destino. Campo: error del sistema.
pub const PUBLISH_FAILED_FAILURE: &str = "naygo:publish-failed";

/// El destino existe pero no se pudo comprobar si es el mismo archivo que el origen (hard link,
/// alias de ruta): el paso falla sin sobrescribir ni mover. Campo: error del sistema.
pub const IDENTITY_UNKNOWN_FAILURE: &str = "naygo:identity-unknown";

/// Move con reemplazo de árbol: el árbol nuevo ya está publicado en el destino, pero la op se
/// canceló antes de retirar este origen, que se conserva. Campo: ruta del origen.
pub const SOURCE_KEPT_CANCELLED_FAILURE: &str = "naygo:source-kept-cancelled";

/// Move con reemplazo de árbol: el árbol nuevo ya está publicado, pero este origen no se pudo
/// retirar (cambió, siguió con contenido o se interrumpió el retiro) y se conserva. Campo: ruta.
pub const SOURCE_KEPT_INCOMPLETE_FAILURE: &str = "naygo:source-kept-incomplete";

/// Move con reemplazo de árbol: el árbol nuevo ya está publicado, pero no se pudo escribir el
/// registro para retomar; por seguridad el origen se conserva. Campos: ruta y error del sistema.
pub const SOURCE_KEPT_JOURNAL_FAILURE: &str = "naygo:source-kept-journal";

/// Deshacer: lo que había que devolver o mandar a la Papelera ya no es lo que dejó la operación
/// (se modificó, lo reemplazó otro archivo o ya no está). No se tocó. Campo: ruta.
pub const CHANGED_SINCE_OPERATION_FAILURE: &str = "naygo:changed-since-operation";

/// Deshacer: lo que había que devolver o mandar a la Papelera ya no existe. No se tocó nada.
/// Campo: ruta.
pub const GONE_SINCE_OPERATION_FAILURE: &str = "naygo:gone-since-operation";

/// La ruta a la que algo debía llegar ya está ocupada y la política no permite reemplazar
/// (Deshacer, renombrar). No se tocó nada. Campo: ruta ocupada.
pub const DESTINATION_OCCUPIED_FAILURE: &str = "naygo:destination-occupied";

/// «Verificar después de copiar»: la copia publicada no coincide byte a byte con el origen (o no
/// se pudo releer). El origen NO se tocó. Campo: ruta del destino.
pub const VERIFY_MISMATCH_FAILURE: &str = "naygo:verify-mismatch";

/// Como [`VERIFY_MISMATCH_FAILURE`], pero la copia había REEMPLAZADO un archivo existente: la
/// copia dudosa quedó publicada y el original reemplazado ya no está. Campo: ruta del destino.
pub const VERIFY_MISMATCH_REPLACED_FAILURE: &str = "naygo:verify-mismatch-replaced";

/// «Verificar después de copiar»: no se pudo releer origen o destino para compararlos. Campo:
/// error del sistema.
pub const VERIFY_UNREADABLE_FAILURE: &str = "naygo:verify-unreadable";

/// «Verificar después de copiar»: la copia no se pudo verificar o se canceló y la copia dudosa
/// que creó la op NO se pudo borrar (p. ej. bloqueada por otro programa). Campos: ruta del
/// destino y error del sistema.
pub const VERIFY_DISCARD_FAILED_FAILURE: &str = "naygo:verify-discard-failed";

/// Copia interrumpida (cancelar o «Saltar»): el archivo existente se había renombrado para hacerle
/// lugar a la nueva y no se le pudo devolver su nombre. No se perdió nada. Campos: ruta donde
/// quedó y error del sistema.
pub const DISPLACED_NOT_RESTORED_FAILURE: &str = "naygo:displaced-not-restored";

/// [`OpItem::skip_reason`] de un archivo que el usuario saltó con «Saltar» mientras se copiaba o
/// se movía. Sin campos.
pub const SKIPPED_BY_USER: &str = "naygo:skipped-by-user";

/// El hilo de trabajo de una operación terminó sin informar su resultado (p. ej. un panic). La
/// UI lo muestra como fallo: el estado del destino es incierto. Sin campos.
pub const WORKER_STOPPED_FAILURE: &str = "naygo:worker-stopped";

/// Comienzo del fallo de un elemento que la Papelera rechazó; le sigue el HRESULT entre
/// paréntesis. Lo arma `platform` y lo reconoce [`in_use`].
pub const TRASH_DELETE_FAILED: &str = "DeleteItem falló ";

/// Prefijos de los textos previos (journals y resúmenes 0.5.x sin código), que se siguen
/// reconociendo como fallos de enlace para excluirlos de "Reintentar".
const LEGACY_LINK_NOT_COPIED: &str = "enlace no copiado: ";
const LEGACY_LINK_NOT_MOVED: &str = "enlace no movido entre volúmenes: ";

/// Fallo estructurado del motor, ya separado en sus campos. La UI lo traduce; los consumidores
/// sin i18n usan [`plain_failure_text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpFailure<'a> {
    UnreadableFolder { reason: &'a str },
    LinkNotCopied { path: &'a str },
    LinkNotMoved { path: &'a str, reason: &'a str },
    LinkNotRecreated { path: &'a str, reason: &'a str },
    LinkNotFollowed { path: &'a str },
    LinkSkipped { path: &'a str },
    PublishFailed { reason: &'a str },
    IdentityUnknown { reason: &'a str },
    SourceKeptCancelled { path: &'a str },
    SourceKeptIncomplete { path: &'a str },
    SourceKeptJournal { path: &'a str, reason: &'a str },
    ChangedSinceOperation { path: &'a str },
    GoneSinceOperation { path: &'a str },
    DestinationOccupied { path: &'a str },
    VerifyMismatch { path: &'a str },
    VerifyMismatchReplaced { path: &'a str },
    VerifyUnreadable { reason: &'a str },
    VerifyDiscardFailed { path: &'a str, reason: &'a str },
    DisplacedNotRestored { path: &'a str, reason: &'a str },
}

impl OpFailure<'_> {
    /// `true` para los fallos de enlace: no se ofrecen en «Reintentar», que copia archivos y
    /// convertiría el enlace en su contenido.
    pub fn is_link(&self) -> bool {
        matches!(
            self,
            Self::LinkNotCopied { .. }
                | Self::LinkNotMoved { .. }
                | Self::LinkNotRecreated { .. }
                | Self::LinkNotFollowed { .. }
                | Self::LinkSkipped { .. }
        )
    }
}

fn coded_failure(code: &str, fields: &[&str]) -> String {
    let mut out = String::from(code);
    for field in fields {
        out.push(PLANNED_FAILURE_SEPARATOR);
        out.push_str(field);
    }
    out
}

/// Fallo estructurado de un enlace que Copiar no recrea.
pub fn link_not_copied_failure(path: &Path) -> String {
    coded_failure(LINK_NOT_COPIED_FAILURE, &[&path.display().to_string()])
}

/// Fallo estructurado de un enlace que Mover no pudo renombrar.
pub fn link_not_moved_failure(path: &Path, reason: &str) -> String {
    coded_failure(
        LINK_NOT_MOVED_FAILURE,
        &[&path.display().to_string(), reason],
    )
}

/// Fallo estructurado de un enlace que no se pudo recrear en el destino.
pub fn link_not_recreated_failure(path: &Path, reason: &str) -> String {
    coded_failure(
        LINK_NOT_RECREATED_FAILURE,
        &[&path.display().to_string(), reason],
    )
}

/// Fallo estructurado de un enlace cuyo contenido no se puede copiar.
pub fn link_not_followed_failure(path: &Path) -> String {
    coded_failure(LINK_NOT_FOLLOWED_FAILURE, &[&path.display().to_string()])
}

/// Motivo de omisión de un enlace que el usuario eligió no copiar.
pub fn link_skipped_reason(path: &Path) -> String {
    coded_failure(LINK_SKIPPED, &[&path.display().to_string()])
}

/// Fallo estructurado de una comprobación de mismo archivo que no se pudo hacer.
pub fn identity_unknown_failure(reason: &str) -> String {
    coded_failure(IDENTITY_UNKNOWN_FAILURE, &[reason])
}

/// Fallo estructurado de la publicación de una copia (el temporal se descarta).
pub fn publish_failed_failure(reason: &str) -> String {
    coded_failure(PUBLISH_FAILED_FAILURE, &[reason])
}

/// Fallo estructurado: árbol publicado, origen conservado porque la op se canceló.
pub fn source_kept_cancelled_failure(path: &Path) -> String {
    coded_failure(
        SOURCE_KEPT_CANCELLED_FAILURE,
        &[&path.display().to_string()],
    )
}

/// Fallo estructurado de Deshacer: la ruta ya no es lo que dejó la operación y no se tocó.
pub fn changed_since_operation_failure(path: &Path) -> String {
    coded_failure(
        CHANGED_SINCE_OPERATION_FAILURE,
        &[&path.display().to_string()],
    )
}

/// Fallo estructurado de Deshacer: la ruta ya no existe y no se tocó nada.
pub fn gone_since_operation_failure(path: &Path) -> String {
    coded_failure(GONE_SINCE_OPERATION_FAILURE, &[&path.display().to_string()])
}

/// Fallo estructurado: la ruta de llegada está ocupada y no se reemplazó.
pub fn destination_occupied_failure(path: &Path) -> String {
    coded_failure(DESTINATION_OCCUPIED_FAILURE, &[&path.display().to_string()])
}

/// Fallo estructurado: la verificación posterior a la copia no coincide con el origen.
pub fn verify_mismatch_failure(path: &Path) -> String {
    coded_failure(VERIFY_MISMATCH_FAILURE, &[&path.display().to_string()])
}

/// Fallo estructurado: la verificación falló sobre un destino que la copia había reemplazado.
pub fn verify_mismatch_replaced_failure(path: &Path) -> String {
    coded_failure(
        VERIFY_MISMATCH_REPLACED_FAILURE,
        &[&path.display().to_string()],
    )
}

/// Fallo estructurado: no se pudo releer origen o destino para verificar.
pub fn verify_unreadable_failure(reason: &str) -> String {
    coded_failure(VERIFY_UNREADABLE_FAILURE, &[reason])
}

/// Fallo estructurado: la copia dudosa que creó la op no se pudo borrar tras una verificación
/// fallida o cancelada; sigue en el destino.
pub fn verify_discard_failed_failure(path: &Path, reason: &str) -> String {
    coded_failure(
        VERIFY_DISCARD_FAILED_FAILURE,
        &[&path.display().to_string(), reason],
    )
}

/// Fallo estructurado: el archivo apartado para hacer lugar quedó con el nombre nuevo.
pub fn displaced_not_restored_failure(displaced: &Path, reason: &str) -> String {
    coded_failure(
        DISPLACED_NOT_RESTORED_FAILURE,
        &[&displaced.display().to_string(), reason],
    )
}

/// Fallo estructurado: árbol publicado, origen conservado porque no se pudo retirar.
pub fn source_kept_incomplete_failure(path: &Path) -> String {
    coded_failure(
        SOURCE_KEPT_INCOMPLETE_FAILURE,
        &[&path.display().to_string()],
    )
}

/// Fallo estructurado: árbol publicado, origen conservado porque el journal no se escribió.
pub fn source_kept_journal_failure(path: &Path, reason: &str) -> String {
    coded_failure(
        SOURCE_KEPT_JOURNAL_FAILURE,
        &[&path.display().to_string(), reason],
    )
}

/// ¿`a` y `b` son el mismo archivo (hard link, `\\?\`, unidad mapeada vs UNC, nombre 8.3)?
/// Un `Err` significa "no se pudo determinar": quien llama decide fail-closed.
pub(crate) fn same_identity(a: &Path, b: &Path) -> std::io::Result<bool> {
    #[cfg(test)]
    if FORCE_IDENTITY_ERROR.with(std::cell::Cell::get) {
        return Err(std::io::Error::other("identidad forzada a fallar (test)"));
    }
    same_file::is_same_file(a, b)
}

#[cfg(test)]
thread_local! {
    static FORCE_IDENTITY_ERROR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: mientras viva el guard, `same_identity` falla en ESTE hilo (el motor y el plan
/// síncronos corren en el hilo del test).
#[cfg(test)]
pub(crate) fn force_identity_error_for_tests() -> impl Drop {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            FORCE_IDENTITY_ERROR.with(|forced| forced.set(false));
        }
    }
    FORCE_IDENTITY_ERROR.with(|forced| forced.set(true));
    Guard
}

/// Reintento de una publicación con sobrescritura autorizada que falló (`error`, acceso
/// denegado) porque el destino es de solo lectura: quita el atributo de `to` y llama una vez
/// más a `publish`; si ese reintento falla, repone los atributos originales. Si el destino no es
/// un archivo normal de solo lectura (o es un enlace), devuelve `error` sin tocar nada. Solo se
/// usa cuando el usuario ya autorizó sobrescribir: sin esa autorización nunca se llama.
pub fn retry_over_readonly_destination(
    to: &Path,
    error: std::io::Error,
    mut publish: impl FnMut() -> std::io::Result<()>,
) -> std::io::Result<()> {
    let Ok(metadata) = std::fs::symlink_metadata(to) else {
        return Err(error);
    };
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || !metadata.permissions().readonly()
    {
        return Err(error);
    }
    let original = metadata.permissions();
    let mut writable = original.clone();
    // Windows: solo quita FILE_ATTRIBUTE_READONLY y conserva el resto de los atributos.
    #[allow(clippy::permissions_set_readonly_false)]
    writable.set_readonly(false);
    if std::fs::set_permissions(to, writable).is_err() {
        return Err(error);
    }
    match publish() {
        Ok(()) => Ok(()),
        Err(retry_error) => {
            let _ = std::fs::set_permissions(to, original);
            Err(retry_error)
        }
    }
}

/// Reconoce un fallo estructurado. Un texto sin código (texto del sistema o de un journal viejo)
/// devuelve `None` y se muestra tal cual.
pub fn parse_failure(detail: &str) -> Option<OpFailure<'_>> {
    let (code, rest) = detail.split_once(PLANNED_FAILURE_SEPARATOR)?;
    match code {
        UNREADABLE_FOLDER_FAILURE => Some(OpFailure::UnreadableFolder { reason: rest }),
        LINK_NOT_COPIED_FAILURE => Some(OpFailure::LinkNotCopied { path: rest }),
        LINK_NOT_MOVED_FAILURE => {
            let (path, reason) = rest.split_once(PLANNED_FAILURE_SEPARATOR)?;
            Some(OpFailure::LinkNotMoved { path, reason })
        }
        LINK_NOT_RECREATED_FAILURE => {
            let (path, reason) = rest.split_once(PLANNED_FAILURE_SEPARATOR)?;
            Some(OpFailure::LinkNotRecreated { path, reason })
        }
        LINK_NOT_FOLLOWED_FAILURE => Some(OpFailure::LinkNotFollowed { path: rest }),
        LINK_SKIPPED => Some(OpFailure::LinkSkipped { path: rest }),
        PUBLISH_FAILED_FAILURE => Some(OpFailure::PublishFailed { reason: rest }),
        IDENTITY_UNKNOWN_FAILURE => Some(OpFailure::IdentityUnknown { reason: rest }),
        SOURCE_KEPT_CANCELLED_FAILURE => Some(OpFailure::SourceKeptCancelled { path: rest }),
        SOURCE_KEPT_INCOMPLETE_FAILURE => Some(OpFailure::SourceKeptIncomplete { path: rest }),
        SOURCE_KEPT_JOURNAL_FAILURE => {
            let (path, reason) = rest.split_once(PLANNED_FAILURE_SEPARATOR)?;
            Some(OpFailure::SourceKeptJournal { path, reason })
        }
        CHANGED_SINCE_OPERATION_FAILURE => Some(OpFailure::ChangedSinceOperation { path: rest }),
        GONE_SINCE_OPERATION_FAILURE => Some(OpFailure::GoneSinceOperation { path: rest }),
        DESTINATION_OCCUPIED_FAILURE => Some(OpFailure::DestinationOccupied { path: rest }),
        VERIFY_MISMATCH_FAILURE => Some(OpFailure::VerifyMismatch { path: rest }),
        VERIFY_MISMATCH_REPLACED_FAILURE => Some(OpFailure::VerifyMismatchReplaced { path: rest }),
        VERIFY_UNREADABLE_FAILURE => Some(OpFailure::VerifyUnreadable { reason: rest }),
        VERIFY_DISCARD_FAILED_FAILURE => {
            let (path, reason) = rest.split_once(PLANNED_FAILURE_SEPARATOR)?;
            Some(OpFailure::VerifyDiscardFailed { path, reason })
        }
        DISPLACED_NOT_RESTORED_FAILURE => {
            let (path, reason) = rest.split_once(PLANNED_FAILURE_SEPARATOR)?;
            Some(OpFailure::DisplacedNotRestored { path, reason })
        }
        _ => None,
    }
}

/// `true` si el detalle es un fallo de enlace, con código o con el texto previo sin código.
pub fn is_link_failure(detail: &str) -> bool {
    parse_failure(detail).is_some_and(|failure| failure.is_link())
        || detail.starts_with(LEGACY_LINK_NOT_COPIED)
        || detail.starts_with(LEGACY_LINK_NOT_MOVED)
}

/// Prefijo de los fallos de un Move con reemplazo de árbol cuyo árbol nuevo YA se publicó en el
/// destino y cuyo origen se conservó (cambió, no se pudo revalidar o no se pudo retirar).
pub(crate) const PUBLISHED_TREE_SOURCE_KEPT: &str = "árbol publicado; ";

/// Prefijo del fallo de un Move por copia cuyo archivo YA se publicó en el destino pero cuyo
/// origen no se pudo borrar (se conserva).
pub(crate) const COPIED_SOURCE_KEPT: &str = "copiado pero no se borró el origen: ";

/// Prefijo del fallo de un paso de CARPETA de un Move que sí dejó la carpeta en el destino pero no
/// pudo retirar la de origen (en uso, acceso denegado). Lo de adentro se puede reintentar.
const DIR_SOURCE_KEPT: &str = "destino creado pero no se retiró el directorio origen: ";

/// Fallo de un paso de carpeta de un Move que creó la carpeta del destino pero conservó la de
/// origen (ver [`is_dir_source_kept_failure`]).
pub fn dir_source_kept_failure(reason: &str) -> String {
    format!("{DIR_SOURCE_KEPT}{reason}")
}

/// ¿El fallo de un paso de carpeta dejó igual la carpeta en el destino? (sólo no pudo retirar la
/// de origen). Si no, la carpeta del destino no se pudo crear y nada de adentro puede llegar.
pub fn is_dir_source_kept_failure(detail: &str) -> bool {
    detail.starts_with(DIR_SOURCE_KEPT)
}

/// ¿Tiene sentido ofrecer «Reintentar» (volver a copiar/mover el archivo) para este fallo?
///
/// No se ofrecen:
/// - Los enlaces no copiados/movidos: el reintento copia archivos, no enlaces.
/// - Lo ya publicado en el destino con el origen conservado (`SourceKept*` y sus equivalentes sin
///   código): el destino ya tiene esa copia, así que reintentar sólo chocaría con ella. Lo que
///   falta ahí es retirar el origen, no transferirlo de nuevo.
/// - Las carpetas ilegibles: son carpetas, y la revisión de reintento sólo acepta archivos.
///
/// El resto (errores del sistema, publicación fallida, identidad no comprobable) puede ser
/// transitorio: se ofrece, y el motor vuelve a aplicar sus guardas al reintentar.
pub fn is_retryable_failure(detail: &str) -> bool {
    if is_link_failure(detail)
        || detail.starts_with(PUBLISHED_TREE_SOURCE_KEPT)
        || detail.starts_with(COPIED_SOURCE_KEPT)
    {
        return false;
    }
    !matches!(
        parse_failure(detail),
        Some(
            OpFailure::SourceKeptCancelled { .. }
                | OpFailure::SourceKeptIncomplete { .. }
                | OpFailure::SourceKeptJournal { .. }
                | OpFailure::UnreadableFolder { .. }
                | OpFailure::ChangedSinceOperation { .. }
                | OpFailure::GoneSinceOperation { .. }
        )
    )
}

/// Texto de un fallo del motor apto para consumidores SIN traducción (errores de dominio,
/// logs): quita los códigos estructurados internos y deja el texto del sistema, con el mismo
/// contexto en español que tenía antes de los códigos. La UI que sí traduce usa
/// [`parse_failure`] y su propio catálogo.
pub fn plain_failure_text(detail: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    match parse_failure(detail) {
        Some(OpFailure::UnreadableFolder { reason }) => Cow::Borrowed(reason),
        Some(OpFailure::LinkNotCopied { path }) => Cow::Owned(format!("enlace no copiado: {path}")),
        Some(OpFailure::LinkNotMoved { path, reason }) => {
            Cow::Owned(format!("enlace no movido: {path}: {reason}"))
        }
        Some(OpFailure::LinkNotRecreated { path, reason }) => {
            Cow::Owned(format!("enlace no recreado: {path}: {reason}"))
        }
        Some(OpFailure::LinkNotFollowed { path }) => Cow::Owned(format!(
            "no se copió el contenido del enlace (no existe o lo contiene): {path}"
        )),
        Some(OpFailure::LinkSkipped { path }) => Cow::Owned(format!("enlace omitido: {path}")),
        Some(OpFailure::PublishFailed { reason }) => {
            Cow::Owned(format!("no se pudo publicar la copia: {reason}"))
        }
        Some(OpFailure::IdentityUnknown { reason }) => Cow::Owned(format!(
            "no se pudo comprobar si origen y destino son el mismo archivo: {reason}"
        )),
        Some(OpFailure::SourceKeptCancelled { path }) => Cow::Owned(format!(
            "árbol publicado en el destino; se canceló antes de retirar el origen, que se conserva: {path}"
        )),
        Some(OpFailure::SourceKeptIncomplete { path }) => Cow::Owned(format!(
            "árbol publicado en el destino; no se pudo retirar el origen, que se conserva: {path}"
        )),
        Some(OpFailure::SourceKeptJournal { path, reason }) => Cow::Owned(format!(
            "árbol publicado en el destino; no se pudo guardar el registro para retomar y el origen se conserva: {path} ({reason})"
        )),
        Some(OpFailure::ChangedSinceOperation { path }) => Cow::Owned(format!(
            "no se tocó porque cambió desde la operación: {path}"
        )),
        Some(OpFailure::GoneSinceOperation { path }) => {
            Cow::Owned(format!("no se tocó porque ya no existe: {path}"))
        }
        Some(OpFailure::DestinationOccupied { path }) => Cow::Owned(format!(
            "no se reemplazó nada: la ruta está ocupada: {path}"
        )),
        Some(OpFailure::VerifyMismatch { path }) => {
            Cow::Owned(format!("la copia no coincide con el original: {path}"))
        }
        Some(OpFailure::VerifyMismatchReplaced { path }) => Cow::Owned(format!(
            "la copia no coincide con el original y quedó publicada sobre el destino: {path}"
        )),
        Some(OpFailure::VerifyUnreadable { reason }) => {
            Cow::Owned(format!("no se pudo verificar la copia: {reason}"))
        }
        Some(OpFailure::VerifyDiscardFailed { path, reason }) => Cow::Owned(format!(
            "la copia no se verificó y no se pudo borrar; sigue en el destino: {path} ({reason})"
        )),
        Some(OpFailure::DisplacedNotRestored { path, reason }) => Cow::Owned(format!(
            "la copia se interrumpió y el archivo que ya existía no recuperó su nombre; quedó como: {path} ({})",
            plain_failure_text(reason)
        )),
        None => Cow::Borrowed(detail),
    }
}

/// Si `detail` es un fallo planificado de carpeta ilegible, devuelve el texto del error del
/// sistema (sin el prefijo) para que la UI lo componga con su traducción.
pub fn parse_unreadable_folder(detail: &str) -> Option<&str> {
    match parse_failure(detail)? {
        OpFailure::UnreadableFolder { reason } => Some(reason),
        _ => None,
    }
}

/// Un paso concreto del plan: copiar/mover un archivo, o crear una carpeta.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpStep {
    /// Origen (None para crear carpeta vacía en el destino).
    pub from: Option<PathBuf>,
    pub to: PathBuf,
    pub bytes: u64,
    pub is_dir: bool,
    /// Motivo por el que la planificación ya sabe que este paso falla (p. ej. una subcarpeta
    /// que no se pudo enumerar). El motor lo reporta como `Failed(motivo)` sin tocar el disco:
    /// no crea el destino ni retira el origen. Se persiste en el journal para que un retomar no
    /// lo convierta en un paso normal; los journals previos lo leen como `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_failure: Option<String>,
}

/// Plan completo de una operación: pasos + totales.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpPlan {
    pub steps: Vec<OpStep>,
    pub total_bytes: u64,
    pub total_files: usize,
    /// Qué hacer con los enlaces (symlinks y junctions) y a dónde deben apuntar los recreados.
    #[serde(default)]
    pub links: LinkPlan,
    /// Raíces destino elegidas para "Reemplazar" en un conflicto de carpeta. El motor prepara
    /// cada árbol completo en staging junto al destino y sólo entonces publica con rollback del
    /// destino anterior si falla el rename final. El campo mantiene su nombre serializado para
    /// compatibilidad con journals 0.5.x; `#[serde(default)]` permite leer planes anteriores.
    #[serde(default)]
    pub pre_delete: Vec<PathBuf>,
    /// Sólo los planes completos de Move pueden publicar un directorio como unidad.
    /// Los planes de reintento y reanudación pueden contener sólo algunos descendientes.
    #[serde(default)]
    pub allow_directory_rename: bool,
    /// Huellas esperadas por origen, copiadas de [`OpRequest::guards`] al planificar (viajan con
    /// el plan también en el journal, para un retomar).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guards: Vec<(PathBuf, DestFingerprint)>,
    /// «Verificar después de copiar»: tras publicar cada archivo (Copy, y Move entre volúmenes
    /// ANTES de borrar el origen) el motor relee origen y destino y los compara byte a byte.
    /// Lo fija la UI según el ajuste; viaja con el plan para que un retomar lo respete.
    #[serde(default)]
    pub verify_after_copy: bool,
}

/// Progreso emitido por el motor mientras trabaja.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OpProgress {
    pub bytes_done: u64,
    /// Lo que queda por procesar más lo hecho: los archivos saltados y los fallidos se descuentan.
    pub bytes_total: u64,
    /// Archivos hechos.
    pub files_done: usize,
    /// Archivos terminados con cualquier resultado: hechos, saltados y fallidos.
    #[serde(default)]
    pub files_ended: usize,
    pub files_total: usize,
    pub current: PathBuf,
    /// `true` mientras el motor relee origen y destino para verificar la copia de `current`
    /// (los bytes de esta fase no suman a `bytes_done`: la UI muestra «Verificando…»).
    #[serde(default)]
    pub verifying: bool,
    /// Archivos que el usuario saltó con «Saltar» hasta ahora.
    #[serde(default)]
    pub files_skipped: usize,
    /// Número con que la UI pide saltar `current`
    /// ([`CancellationToken::request_skip`](crate::cancel::CancellationToken::request_skip)); `0`
    /// si no se puede saltar.
    #[serde(default)]
    pub skip_id: u64,
}

impl OpProgress {
    /// Archivos ya terminados. Quien no cuenta los saltados ni los fallidos solo llena `files_done`.
    pub fn finished_files(&self) -> usize {
        self.files_done.max(self.files_ended)
    }
}

/// Petición de decisión de conflicto que el motor manda a la UI.
///
/// Además de las dos rutas (el archivo que YA existe en el destino y el que llega), trae los
/// METADATOS de ambos lados (tamaño, fecha de modificación, si es carpeta) para que la UI los
/// muestre LADO A LADO ("Existente" | "Nuevo") sin volver a tocar el disco. Los metadatos se leen
/// con `fs::metadata` al armar el prompt (`from_paths`): si una ruta no se puede leer, su tamaño
/// queda en 0 y su fecha en `None` (la UI muestra "—"). Los campos de metadatos llevan
/// `#[serde(default)]` para que un journal/serialización vieja (solo con las rutas) siga
/// deserializando.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConflictPrompt {
    pub existing: PathBuf,
    pub incoming: PathBuf,
    /// Tamaño del archivo EXISTENTE en bytes (0 si no se pudo leer o es carpeta).
    #[serde(default)]
    pub existing_size: u64,
    /// Fecha de modificación del EXISTENTE en segundos epoch UTC (`None` si no se pudo leer).
    #[serde(default)]
    pub existing_modified: Option<u64>,
    /// `true` si el EXISTENTE es una carpeta.
    #[serde(default)]
    pub existing_is_dir: bool,
    /// Tamaño del archivo NUEVO (entrante) en bytes (0 si no se pudo leer o es carpeta).
    #[serde(default)]
    pub incoming_size: u64,
    /// Fecha de modificación del NUEVO en segundos epoch UTC (`None` si no se pudo leer).
    #[serde(default)]
    pub incoming_modified: Option<u64>,
    /// `true` si el NUEVO es una carpeta.
    #[serde(default)]
    pub incoming_is_dir: bool,
}

impl ConflictPrompt {
    /// Arma un prompt leyendo los metadatos de ambas rutas con `fs::metadata`. Tolerante a fallos:
    /// si una ruta no se puede leer (permiso, desaparecida, disco caído), su tamaño queda en 0 y su
    /// fecha en `None` en vez de fallar; el conflicto se sigue pudiendo resolver con las rutas.
    pub fn from_paths(existing: PathBuf, incoming: PathBuf) -> ConflictPrompt {
        let (existing_size, existing_modified, existing_is_dir) = read_meta(&existing);
        let (incoming_size, incoming_modified, incoming_is_dir) = read_meta(&incoming);
        ConflictPrompt {
            existing,
            incoming,
            existing_size,
            existing_modified,
            existing_is_dir,
            incoming_size,
            incoming_modified,
            incoming_is_dir,
        }
    }

    /// Arma un prompt cuyo lado ENTRANTE no está en disco (p. ej. una entrada de un `.zip`): lee
    /// con `fs::metadata` solo `existing` y toma los metadatos del entrante tal como llegan.
    /// `incoming` es solo para mostrar (nombre y carpeta de origen); nunca se lee.
    /// `incoming_modified` debe venir ya en segundos epoch UTC, igual que los de `from_paths`.
    pub fn with_incoming_meta(
        existing: PathBuf,
        incoming: PathBuf,
        incoming_size: u64,
        incoming_modified: Option<u64>,
        incoming_is_dir: bool,
    ) -> ConflictPrompt {
        let (existing_size, existing_modified, existing_is_dir) = read_meta(&existing);
        ConflictPrompt {
            existing,
            incoming,
            existing_size,
            existing_modified,
            existing_is_dir,
            // Una carpeta no muestra tamaño (mismo criterio que `read_meta`).
            incoming_size: if incoming_is_dir { 0 } else { incoming_size },
            incoming_modified,
            incoming_is_dir,
        }
    }
}

/// Lee (tamaño, modificado epoch UTC, es_carpeta) de una ruta. Tolerante a fallos: ante cualquier
/// error de I/O devuelve `(0, None, false)`.
fn read_meta(p: &Path) -> (u64, Option<u64>, bool) {
    match std::fs::metadata(p) {
        Ok(m) => {
            let modified = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs());
            // Un directorio reporta `len()` del nodo, no del contenido: lo dejamos en 0 para no
            // mostrar un tamaño engañoso (la UI distingue carpeta de archivo por `is_dir`).
            let size = if m.is_dir() { 0 } else { m.len() };
            (size, modified, m.is_dir())
        }
        Err(_) => (0, None, false),
    }
}

/// `true` si dos archivos se consideran IDÉNTICOS por una comparación BARATA de metadatos: mismo
/// tamaño Y misma fecha de modificación (con tolerancia de 2 segundos para los sistemas de archivos
/// tipo FAT, que guardan la hora con resolución de 2s). NO compara contenido byte a byte ni hash:
/// es la heurística que usa "saltar idénticos" para no recopiar lo que ya está igual en el destino.
/// Si alguna fecha no se puede leer, NO se consideran idénticos (mejor preguntar que asumir).
pub fn are_identical(a: &Path, b: &Path) -> bool {
    let (size_a, mod_a, dir_a) = read_meta(a);
    let (size_b, mod_b, dir_b) = read_meta(b);
    // Carpetas: nunca "idénticas" por este criterio (no tienen tamaño/contenido comparable así).
    if dir_a || dir_b {
        return false;
    }
    if size_a != size_b {
        return false;
    }
    match (mod_a, mod_b) {
        (Some(ta), Some(tb)) => ta.abs_diff(tb) <= 2,
        // Sin fecha de un lado: no asumimos identidad.
        _ => false,
    }
}

/// Decisión que la UI devuelve al motor ante un conflicto.
///
/// No es `Copy` porque `ConflictAction::RenameTo` lleva un `String` (el nombre elegido por el
/// usuario). Se clona donde haga falta.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictDecision {
    pub action: ConflictAction,
    /// Aplicar esta decisión a todos los conflictos siguientes de la op.
    pub apply_all: bool,
}

/// Acción concreta de un conflicto resuelto.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictAction {
    Overwrite,
    Skip,
    /// Renombrar con sufijo automático " (N)" (`dedup_name`). Es la red de seguridad y el
    /// comportamiento "rápido": no pide nada al usuario.
    Rename,
    /// Renombrar con un nombre ELEGIDO por el usuario (el que escribió en el modal de nombre).
    /// El destino pasa a ser `step.to.with_file_name(nombre)`. Si ese nombre TAMBIÉN choca, el
    /// motor aplica `dedup_name` sobre él como salvaguarda (nunca falla ni pisa). No tiene
    /// sentido con "aplicar a todos" (cada archivo necesita su propio nombre); la UI lo
    /// deshabilita en ese caso.
    RenameTo(String),
    /// Renombrar el archivo EXISTENTE (el del destino) con un sufijo automático " (N)" libre, y
    /// dejar entrar el NUEVO con su nombre original. Es la inversa de `Rename`: en vez de
    /// desambiguar el entrante, desambigua el que ya estaba. Útil cuando se quiere conservar AMBOS
    /// pero que el nuevo se quede con el nombre "bueno". Si el rename del existente falla
    /// (permiso/archivo en uso), el motor reporta el paso como fallido y NO pisa el existente.
    RenameExisting,
    /// POLÍTICA "saltar idénticos": al elegirla (típicamente con "aplicar a todos"), el motor
    /// salta automáticamente los conflictos donde el existente y el entrante son IDÉNTICOS por
    /// metadatos (`are_identical`: mismo tamaño y fecha, tolerancia 2s) y, para los que DIFIEREN,
    /// vuelve a preguntar a la UI. Como acción por-ítem suelta (sin aplicar a todos) se comporta
    /// como `Skip` si son idénticos o `Overwrite` si difieren — pero su uso natural es como
    /// política, así que la UI la ofrece con "aplicar a todos".
    SkipIdentical,
}

/// Qué hacer cuando una CARPETA de origen ya existe (como carpeta) en el destino. A
/// diferencia de `ConflictAction` (que es por ARCHIVO), esto se decide UNA vez por carpeta,
/// antes de copiar, sobre el árbol completo de ese origen. `Cancel` no es una variante: se
/// modela cancelando la op (igual que cancelar un conflicto por archivo).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FolderDecision {
    /// Copiar dentro de la carpeta existente; los archivos que choquen disparan el conflicto
    /// por archivo (Ask). Es el comportamiento por defecto: no toca el plan.
    Merge,
    /// Borrar la carpeta destino entera (`remove_dir_all`) y copiar limpio. DESTRUCTIVO.
    Replace,
    /// No copiar esa carpeta: se excluyen del plan todos los pasos bajo su destino.
    Skip,
}

/// Un conflicto de carpeta detectado en el pre-check: una carpeta de origen cuyo destino
/// `dest.join(nombre)` YA existe como carpeta. `name` es para mostrar en el diálogo;
/// `dest_root` es la ruta destino exacta a borrar (Replace) o filtrar (Skip).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderConflict {
    /// Nombre de la carpeta (para el texto del diálogo).
    pub name: String,
    /// Origen (la carpeta que se está copiando/moviendo).
    pub source: PathBuf,
    /// Destino exacto que ya existe: `dest_dir.join(name)`.
    pub dest_root: PathBuf,
}

/// Detecta los conflictos de CARPETA de un `OpRequest`: orígenes que son directorios cuyo
/// destino `dest_dir.join(nombre)` ya existe como directorio. Un origen archivo cuyo destino
/// existe NO es un conflicto de carpeta (lo maneja el conflicto por archivo). Solo aplica a
/// Copy/Move; para otros tipos devuelve vacío. Es puro salvo por consultar el FS (igual que
/// `first_collision` en la UI). La UI recibe este resultado junto con el plan ([`PlanMsg::Done`]).
pub fn folder_conflicts(req: &OpRequest) -> Vec<FolderConflict> {
    folder_conflicts_with(req, &|| false)
}

/// Como [`folder_conflicts`], cancelable: con un destino en red, cada origen es una consulta lenta.
/// Al cancelar devuelve lo encontrado hasta ahí; el llamador descarta el resultado.
fn folder_conflicts_with(req: &OpRequest, cancelled: &dyn Fn() -> bool) -> Vec<FolderConflict> {
    let Some(dest) = req.dest_dir.as_ref() else {
        return Vec::new();
    };
    if !matches!(req.kind, OpKind::Copy | OpKind::Move) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for src in &req.sources {
        if cancelled() {
            break;
        }
        if !src.is_dir() {
            continue;
        }
        let Some(name) = src.file_name() else {
            continue;
        };
        let dest_root = dest.join(name);
        // GUARDA CRÍTICA: copiar/mover una carpeta a SU PROPIO directorio padre hace que
        // `dest_root == src` (la carpeta de origen MISMA). Eso NO es un conflicto: reportarlo
        // permitiría que el usuario eligiera "Reemplazar" y el motor borrara el origen entero
        // (pérdida total de datos). Lo descartamos antes de siquiera tocar el FS. La comparación
        // es case-insensitive: en Windows `D:\Foto` y `D:\foto` son el MISMO directorio.
        if plan::paths_eq_ci(&dest_root, src) {
            continue;
        }
        if dest_root.is_dir() {
            out.push(FolderConflict {
                name: name.to_string_lossy().into_owned(),
                source: src.clone(),
                dest_root,
            });
        }
    }
    out
}

/// Aplica una `FolderDecision` sobre el conflicto de carpeta cuyo destino es `dest_root`,
/// MUTANDO el plan en su lugar:
/// - `Merge`: no toca nada (el plan ya copia dentro de la existente).
/// - `Skip`: excluye todos los pasos cuyo destino cae bajo `dest_root` (no se copia ese
///   subárbol) y recalcula los totales del plan.
/// - `Replace`: agrega `dest_root` a `plan.pre_delete`. El motor escribe los pasos en un staging
///   hermano del destino y lo publica al terminar; cancelar/fallar durante la preparación deja
///   intacto el destino anterior. No quita pasos: el árbol nuevo contiene sólo el origen.
///
/// `dest_root` es la ruta destino exacta (`dest_dir.join(nombre)`): solo se filtra/borra ESE
/// destino, nunca el origen ni otra carpeta.
pub fn apply_folder_decision(plan: &mut OpPlan, dest_root: &Path, decision: FolderDecision) {
    match decision {
        FolderDecision::Merge => {}
        FolderDecision::Skip => {
            plan.steps.retain(|s| !s.to.starts_with(dest_root));
            recompute_totals(plan);
        }
        FolderDecision::Replace => {
            if !plan.pre_delete.iter().any(|p| p.as_path() == dest_root) {
                plan.pre_delete.push(dest_root.to_path_buf());
            }
        }
    }
}

/// Recalcula `total_bytes`/`total_files` de un plan a partir de sus pasos (tras filtrar).
fn recompute_totals(plan: &mut OpPlan) {
    plan.total_bytes = plan.steps.iter().map(|s| s.bytes).sum();
    plan.total_files = plan.steps.iter().filter(|s| !s.is_dir).count();
}

/// Resultado por archivo, para el resumen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum OpOutcome {
    Done,
    Skipped,
    Failed(String),
}

/// Qué hizo el motor con la ruta destino de un paso terminado. Deshacer lo usa para no mandar a
/// la Papelera algo que la operación no creó.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DestState {
    /// La ruta no existía: la creó la operación. Es el valor de los journals y resúmenes previos
    /// a este campo (que sólo registraban lo creado).
    #[default]
    Created,
    /// Carpeta que ya existía y se reutilizó (fusión, «Nueva carpeta» sobre una existente).
    Reused,
    /// Archivo que sobrescribió a otro que ya existía en esa ruta (el anterior ya no existe).
    Replaced,
}

/// Un ítem procesado por la operación: a dónde fue (`dest`), con qué resultado
/// (`outcome`), y de dónde vino (`src`, `None` para "crear carpeta/archivo vacío"). El
/// `src` permite deshacer un Move emparejando por provenance EXPLÍCITA (no re-derivando
/// el origen por nombre, heurística que falla con carpetas: una carpeta produce un paso
/// por descendiente, así que hay muchos más ítems que `sources`).
///
/// `dest_state`, `is_dir` y `dest_fingerprint` dicen qué se hizo con el destino y cómo
/// reconocerlo después; los journals y resúmenes previos los leen con sus valores por defecto
/// (creado, archivo, sin huella), que reproducen el deshacer de antes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpItem {
    /// Ruta destino REAL del paso (puede diferir de `step.to` por conflict-rename).
    pub dest: PathBuf,
    pub outcome: OpOutcome,
    /// Origen del paso que se ejecutó (`step.from`). `None` para crear vacío.
    pub src: Option<PathBuf>,
    /// Qué se hizo con `dest` (sólo tiene sentido en los ítems `Done`).
    #[serde(default)]
    pub dest_state: DestState,
    /// El paso era de carpeta según el plan (`OpStep::is_dir`).
    #[serde(default)]
    pub is_dir: bool,
    /// Huella del archivo publicado en `dest`, tomada justo después de publicarlo. `None` en
    /// carpetas, en pasos no terminados y si no se pudo leer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dest_fingerprint: Option<DestFingerprint>,
    /// El motor intentó leer la huella de este archivo publicado y no pudo (metadata ilegible).
    /// Deshacer bloquea en vez de actuar sin poder verificar. `false` en lo que no es archivo, en
    /// los ítems armados fuera del motor y en los resúmenes previos (que no tenían huella).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fingerprint_unreadable: bool,
    /// «Renombrar el existente»: el archivo que ocupaba `dest` quedó apartado en esta ruta, con
    /// esta huella. Deshacer lo devuelve a `dest` después de retirar lo nuevo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub displaced: Option<(PathBuf, DestFingerprint)>,
    /// Motivo codificado de un `Skipped`: [`CHANGED_SINCE_OPERATION_FAILURE`] (Deshacer no tocó
    /// algo que cambió) o [`SKIPPED_BY_USER`]. `None` en el resto (p. ej. un conflicto).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_reason: Option<String>,
}

impl OpItem {
    /// Ítem de un archivo con destino creado y sin huella: lo que registran los pasos que no
    /// publican nada (fallidos, omitidos) y los resúmenes armados fuera del motor.
    pub fn new(dest: PathBuf, outcome: OpOutcome, src: Option<PathBuf>) -> Self {
        Self {
            dest,
            outcome,
            src,
            dest_state: DestState::Created,
            is_dir: false,
            dest_fingerprint: None,
            fingerprint_unreadable: false,
            displaced: None,
            skip_reason: None,
        }
    }
}

/// Resumen de una operación terminada (o cancelada).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OpSummary {
    /// Un `OpItem` (destino + resultado + origen) por archivo procesado.
    pub items: Vec<OpItem>,
    pub bytes_done: u64,
    pub elapsed_secs: f64,
    /// Move: carpetas que el motor recorrió POR PASOS, como pares `(origen, destino)` (uno por
    /// ítem). El paso sólo crea la carpeta destino o reutiliza la que ya estaba (fusión), y su
    /// contenido movido tiene ítems propios. Deshacer nunca las devuelve como unidad: recrea la
    /// carpeta en el origen y deja la del destino, que pudo tener o recibir contenido ajeno. Las
    /// carpetas movidas con un único rename no figuran aquí: vuelven como unidad.
    #[serde(default)]
    pub stepwise_dirs: Vec<(PathBuf, PathBuf)>,
    /// Carpetas que creó esta ejecución en el destino, como paso propio o como carpeta padre de
    /// otro paso (en Move, o en una op cancelada a mitad, puede no haber un ítem por ellas).
    /// Deshacer las quita al final si quedaron vacías.
    #[serde(default)]
    pub created_dirs: Vec<PathBuf>,
}

impl OpSummary {
    pub fn count_done(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.outcome, OpOutcome::Done))
            .count()
    }
    pub fn count_skipped(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.outcome, OpOutcome::Skipped))
            .count()
    }
    /// Archivos que el usuario saltó con «Saltar», en orden: su origen, que es el nombre que se
    /// veía al saltarlo (el destino pudo resolverse como «b (2).zip», que nunca existió).
    pub fn skipped_by_user(&self) -> impl Iterator<Item = &std::path::Path> {
        self.items
            .iter()
            .filter(|i| i.skip_reason.as_deref() == Some(SKIPPED_BY_USER))
            .map(|i| i.src.as_deref().unwrap_or(&i.dest))
    }
    pub fn count_failed(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.outcome, OpOutcome::Failed(_)))
            .count()
    }
}

/// Mensajes que el motor emite hacia la UI por el canal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum OpMsg {
    Progress(OpProgress),
    Conflict(ConflictPrompt),
    Done(OpSummary),
    Cancelled(OpSummary),
    /// Error fatal que impide siquiera empezar (p. ej. plan inválido).
    Failed(String),
}

/// Helper de tests: crea un enlace de directorio (junction en Windows, symlink en Unix).
/// Devuelve `false` si no se pudo crear; el test debe retornar temprano.
#[cfg(test)]
pub(crate) fn make_junction(link: &std::path::Path, target: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        // `mklink /J` no exige privilegios ni Developer Mode.
        std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

#[cfg(test)]
mod folder_conflict_tests {
    use super::plan::plan;
    use super::*;
    use std::fs;

    /// Árbol de origen `carpeta/` con un archivo, y un destino que YA tiene una `carpeta/`
    /// (poblada con un archivo extra que NO está en el origen). Devuelve (tempdir, req, dest_root).
    fn escenario_conflicto_carpeta() -> (tempfile::TempDir, OpRequest, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        // Origen: carpeta/ con a.txt.
        let src = dir.path().join("carpeta");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("a.txt"), b"origen").unwrap();
        // Destino: dst/ que ya contiene carpeta/ con un archivo EXTRA (solo del destino).
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let dest_root = dest.join("carpeta");
        fs::create_dir(&dest_root).unwrap();
        fs::write(dest_root.join("extra.txt"), b"solo-en-destino").unwrap();
        let req = transfer(false, vec![src], dest);
        (dir, req, dest_root)
    }

    #[test]
    fn folder_conflicts_detecta_carpeta_existente() {
        let (_d, req, dest_root) = escenario_conflicto_carpeta();
        let conflicts = folder_conflicts(&req);
        assert_eq!(conflicts.len(), 1, "una carpeta en conflicto");
        assert_eq!(conflicts[0].name, "carpeta");
        assert_eq!(conflicts[0].dest_root, dest_root);
    }

    #[test]
    fn folder_conflicts_ignora_archivo_que_choca() {
        // Un ARCHIVO de origen cuyo destino existe NO es conflicto de carpeta (lo maneja el
        // conflicto por archivo). folder_conflicts debe devolver vacío.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"nuevo").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("a.txt"), b"viejo").unwrap();
        let req = transfer(false, vec![src], dest);
        assert!(folder_conflicts(&req).is_empty());
    }

    #[test]
    fn folder_conflicts_ignora_carpeta_nueva() {
        // El destino no tiene la carpeta → no hay conflicto.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("carpeta");
        fs::create_dir(&src).unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let req = transfer(false, vec![src], dest);
        assert!(folder_conflicts(&req).is_empty());
    }

    #[test]
    fn folder_conflicts_ignora_carpeta_a_su_propio_lugar() {
        // BUG CRÍTICO: copiar/mover una carpeta a SU PROPIO directorio padre hace que
        // `dest.join(nombre) == src` (el origen MISMO). Eso NO es un conflicto: si se reportara,
        // el usuario podría elegir Reemplazar y el motor borraría el origen. folder_conflicts
        // DEBE descartar ese caso.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("carpeta");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("a.txt"), b"origen").unwrap();
        // dest == padre del origen → dest.join("carpeta") == src.
        let dest = dir.path().to_path_buf();
        let req = transfer(false, vec![src], dest);
        assert!(
            folder_conflicts(&req).is_empty(),
            "copiar una carpeta a su propio lugar no es un conflicto"
        );
    }

    #[test]
    fn folder_conflicts_ignora_su_propio_lugar_aunque_cambie_la_capitalizacion() {
        // BUG DE PÉRDIDA DE DATOS (case-sensitivity): copiar una carpeta a su propio lugar pero
        // con el directorio padre escrito con OTRA capitalización (`sub` vs `SUB`) producía
        // `dest_root != src` con `==` crudo, así que se reportaba como conflicto. El usuario
        // podía elegir Reemplazar y el motor borraba el ORIGEN. En Windows `sub` y `SUB` son el
        // MISMO directorio: la guarda case-insensitive DEBE descartar este caso.
        let dir = tempfile::tempdir().unwrap();
        // El directorio real se llama "sub"; dentro vive la carpeta a copiar.
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        let src = sub.join("carpeta");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("a.txt"), b"origen").unwrap();
        // El destino apunta al MISMO padre pero con otra capitalización: dest.join("carpeta")
        // será ".../SUB/carpeta", que en un FS case-insensitive es la carpeta de origen MISMA.
        let dest = dir.path().join("SUB");
        let req = transfer(false, vec![src], dest);
        assert!(
            folder_conflicts(&req).is_empty(),
            "con distinta capitalización del padre sigue siendo el propio lugar: no es conflicto"
        );
    }

    #[test]
    fn merge_no_toca_el_plan() {
        let (_d, req, dest_root) = escenario_conflicto_carpeta();
        let mut p = plan(&req).unwrap();
        let antes = p.clone();
        apply_folder_decision(&mut p, &dest_root, FolderDecision::Merge);
        assert_eq!(p, antes, "Merge deja el plan idéntico");
        assert!(p.pre_delete.is_empty());
    }

    #[test]
    fn skip_excluye_los_pasos_bajo_la_carpeta() {
        let (_d, req, dest_root) = escenario_conflicto_carpeta();
        let mut p = plan(&req).unwrap();
        // Antes: hay pasos cuyo destino cae bajo dest_root (la carpeta y su a.txt).
        assert!(p.steps.iter().any(|s| s.to.starts_with(&dest_root)));
        let bytes_archivo = p.total_bytes; // "origen" = 6 bytes
        assert!(bytes_archivo > 0);

        apply_folder_decision(&mut p, &dest_root, FolderDecision::Skip);

        // Después: NINGÚN paso cae bajo dest_root y los totales se recalcularon a cero.
        assert!(
            !p.steps.iter().any(|s| s.to.starts_with(&dest_root)),
            "Skip excluye todo el subárbol de la carpeta"
        );
        assert_eq!(p.total_bytes, 0);
        assert_eq!(p.total_files, 0);
        assert!(p.pre_delete.is_empty(), "Skip no borra nada");
    }

    #[test]
    fn skip_no_toca_otros_origenes() {
        // Dos carpetas a copiar; solo una choca. Skip de la que choca NO debe quitar los pasos
        // de la otra.
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(a.join("x.txt"), b"xx").unwrap();
        fs::write(b.join("y.txt"), b"yyy").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        // Solo "a" existe en el destino.
        fs::create_dir(dest.join("a")).unwrap();
        let dest_root_a = dest.join("a");
        let req = transfer(false, vec![a, b], dest.clone());
        let mut p = plan(&req).unwrap();

        apply_folder_decision(&mut p, &dest_root_a, FolderDecision::Skip);

        // Los pasos de "b" siguen; los de "a" se fueron.
        assert!(!p.steps.iter().any(|s| s.to.starts_with(&dest_root_a)));
        assert!(p
            .steps
            .iter()
            .any(|s| s.to.starts_with(dest.join("b").as_path())));
        // total_files quedó en 1 (solo y.txt).
        assert_eq!(p.total_files, 1);
        assert_eq!(p.total_bytes, 3);
    }

    #[test]
    fn replace_agrega_el_borrado_del_destino() {
        let (_d, req, dest_root) = escenario_conflicto_carpeta();
        let mut p = plan(&req).unwrap();
        let pasos_antes = p.steps.clone();

        apply_folder_decision(&mut p, &dest_root, FolderDecision::Replace);

        // Replace agrega EXACTAMENTE dest_root al pre_delete; NO quita pasos de copia.
        assert_eq!(p.pre_delete, vec![dest_root]);
        assert_eq!(p.steps, pasos_antes, "Replace no filtra pasos");
    }

    #[test]
    fn replace_idempotente_no_duplica() {
        let (_d, req, dest_root) = escenario_conflicto_carpeta();
        let mut p = plan(&req).unwrap();
        apply_folder_decision(&mut p, &dest_root, FolderDecision::Replace);
        apply_folder_decision(&mut p, &dest_root, FolderDecision::Replace);
        assert_eq!(p.pre_delete, vec![dest_root], "no se duplica el destino");
    }
}

#[cfg(test)]
mod conflict_prompt_tests {
    use super::*;
    use std::fs;

    #[test]
    fn from_paths_trae_los_metadatos_de_ambos_lados() {
        // Dos archivos con TAMAÑOS distintos: el prompt debe traer cada tamaño en su lado y una
        // fecha de modificación presente (Some) para ambos.
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("dst.txt");
        let incoming = dir.path().join("src.txt");
        fs::write(&existing, b"viejo").unwrap(); // 5 bytes
        fs::write(&incoming, b"contenido-nuevo").unwrap(); // 15 bytes

        let p = ConflictPrompt::from_paths(existing.clone(), incoming.clone());
        assert_eq!(p.existing, existing);
        assert_eq!(p.incoming, incoming);
        assert_eq!(p.existing_size, 5, "tamaño del existente");
        assert_eq!(p.incoming_size, 15, "tamaño del entrante");
        assert!(
            !p.existing_is_dir && !p.incoming_is_dir,
            "ambos son archivos"
        );
        assert!(p.existing_modified.is_some(), "fecha del existente leída");
        assert!(p.incoming_modified.is_some(), "fecha del entrante leída");
    }

    #[test]
    fn fallos_estructurados_de_enlace_y_publicacion_se_reconocen() {
        let source = Path::new("C:/src/node_modules");
        let link = link_not_copied_failure(source);
        let shown = source.display().to_string();
        assert_eq!(
            parse_failure(&link),
            Some(OpFailure::LinkNotCopied { path: &shown })
        );
        assert!(is_link_failure(&link));
        let moved = link_not_moved_failure(Path::new("C:/src/l"), "otro volumen");
        assert!(matches!(
            parse_failure(&moved),
            Some(OpFailure::LinkNotMoved {
                reason: "otro volumen",
                ..
            })
        ));
        assert!(is_link_failure(&moved));
        let publish = publish_failed_failure("Acceso denegado");
        assert_eq!(
            parse_failure(&publish),
            Some(OpFailure::PublishFailed {
                reason: "Acceso denegado"
            })
        );
        assert!(!is_link_failure(&publish));
        for coded in [&link, &moved, &publish] {
            let plain = plain_failure_text(coded);
            assert!(
                !plain.contains("naygo:") && !plain.contains('\u{1f}'),
                "{plain}"
            );
        }
        assert_eq!(
            plain_failure_text(&publish),
            "no se pudo publicar la copia: Acceso denegado"
        );
    }

    #[test]
    fn reintento_sobre_solo_lectura_restaura_el_atributo_si_vuelve_a_fallar() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("destino.txt");
        fs::write(&to, b"viejo").unwrap();
        let mut permissions = fs::metadata(&to).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&to, permissions).unwrap();
        let mut calls = 0;

        let result = retry_over_readonly_destination(
            &to,
            std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            || {
                calls += 1;
                Err(std::io::Error::other("sigue fallando"))
            },
        );

        let readonly = fs::metadata(&to).unwrap().permissions().readonly();
        let mut permissions = fs::metadata(&to).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&to, permissions).unwrap();
        assert_eq!(calls, 1, "un solo reintento");
        assert_eq!(result.unwrap_err().to_string(), "sigue fallando");
        assert!(readonly, "el solo lectura se restauró");
        assert_eq!(fs::read(&to).unwrap(), b"viejo");
    }

    #[test]
    fn reintento_sobre_destino_escribible_no_reintenta() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("destino.txt");
        fs::write(&to, b"viejo").unwrap();
        let mut calls = 0;
        let result = retry_over_readonly_destination(
            &to,
            std::io::Error::other("acceso denegado por otra causa"),
            || {
                calls += 1;
                Ok(())
            },
        );
        assert_eq!(calls, 0);
        assert_eq!(
            result.unwrap_err().to_string(),
            "acceso denegado por otra causa"
        );
    }

    /// Los textos previos (sin código) siguen leyéndose igual: se muestran tal cual y los de
    /// enlace se siguen reconociendo como tales.
    #[test]
    fn textos_de_fallo_previos_sin_codigo_se_aceptan_sin_cambios() {
        let old_copy = "enlace no copiado: C:\\src\\l";
        let old_move = "enlace no movido entre volúmenes: C:\\src\\l: error";
        for old in [old_copy, old_move, "Acceso denegado. (os error 5)"] {
            assert_eq!(parse_failure(old), None);
            assert_eq!(plain_failure_text(old), old);
        }
        assert!(is_link_failure(old_copy) && is_link_failure(old_move));
        assert!(!is_link_failure("Acceso denegado. (os error 5)"));
    }

    /// «Reintentar» sólo ofrece fallos que un nuevo intento de copiar/mover puede resolver. Lo
    /// ya publicado en el destino con el origen conservado chocaría con su propia copia.
    #[test]
    fn reintentar_excluye_lo_ya_publicado_los_enlaces_y_las_carpetas() {
        let src = Path::new(r"C:\src\a.txt");
        let not_retryable = [
            source_kept_cancelled_failure(src),
            source_kept_incomplete_failure(src),
            source_kept_journal_failure(src, "disco lleno"),
            link_not_copied_failure(src),
            link_not_moved_failure(src, "otro volumen"),
            unreadable_folder_failure("Acceso denegado. (os error 5)"),
            format!("{PUBLISHED_TREE_SOURCE_KEPT}el origen cambió durante el movimiento"),
            format!("{COPIED_SOURCE_KEPT}Acceso denegado. (os error 5)"),
            "enlace no copiado: C:\\src\\l".to_string(),
        ];
        for detail in &not_retryable {
            assert!(!is_retryable_failure(detail), "no reintentable: {detail}");
        }
        let retryable = [
            "Acceso denegado. (os error 5)".to_string(),
            publish_failed_failure("El proceso no tiene acceso al archivo."),
            identity_unknown_failure("handle ocupado"),
        ];
        for detail in &retryable {
            assert!(is_retryable_failure(detail), "reintentable: {detail}");
        }
    }

    #[test]
    fn from_paths_tolerante_a_ruta_inexistente() {
        // Si una ruta no existe, su tamaño es 0 y su fecha None; no falla.
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("existe.txt");
        fs::write(&existing, b"hola").unwrap();
        let incoming = dir.path().join("no_existe.txt"); // nunca creado

        let p = ConflictPrompt::from_paths(existing, incoming);
        assert_eq!(p.existing_size, 4);
        assert!(p.existing_modified.is_some());
        assert_eq!(p.incoming_size, 0, "ruta inexistente → tamaño 0");
        assert!(
            p.incoming_modified.is_none(),
            "ruta inexistente → sin fecha"
        );
    }

    #[test]
    fn from_paths_marca_carpeta_y_tamano_cero() {
        let dir = tempfile::tempdir().unwrap();
        let carpeta = dir.path().join("una_carpeta");
        fs::create_dir(&carpeta).unwrap();
        let archivo = dir.path().join("a.txt");
        fs::write(&archivo, b"xyz").unwrap();

        let p = ConflictPrompt::from_paths(carpeta, archivo);
        assert!(p.existing_is_dir, "el existente es carpeta");
        assert_eq!(p.existing_size, 0, "carpeta → tamaño 0");
        assert!(!p.incoming_is_dir);
    }

    #[test]
    fn with_incoming_meta_no_lee_el_entrante_del_disco() {
        // El entrante es una entrada de zip: su ruta no existe en disco y sus datos vienen dados.
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("a.txt");
        fs::write(&existing, b"hola").unwrap();
        let incoming = dir.path().join("paquete.zip").join("a.txt");

        let p = ConflictPrompt::with_incoming_meta(
            existing.clone(),
            incoming.clone(),
            1234,
            Some(1_700_000_000),
            false,
        );
        assert_eq!(p.existing, existing);
        assert_eq!(p.existing_size, 4);
        assert!(p.existing_modified.is_some());
        assert_eq!(p.incoming, incoming);
        assert_eq!(p.incoming_size, 1234);
        assert_eq!(p.incoming_modified, Some(1_700_000_000));
        assert!(!p.incoming_is_dir);

        let carpeta = ConflictPrompt::with_incoming_meta(existing, incoming, 99, None, true);
        assert!(carpeta.incoming_is_dir);
        assert_eq!(carpeta.incoming_size, 0, "carpeta → tamaño 0");
    }

    #[test]
    fn are_identical_mismo_tamano_y_fecha_es_true() {
        // Copiar un archivo con std::fs::copy preserva el contenido; igualamos el mtime a mano para
        // un escenario determinista de "idénticos".
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, b"mismo-contenido").unwrap();
        fs::write(&b, b"mismo-contenido").unwrap();
        // Forzar el MISMO mtime exacto en ambos.
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        filetime_set(&a, t);
        filetime_set(&b, t);
        assert!(are_identical(&a, &b), "mismo tamaño y fecha → idénticos");
    }

    #[test]
    fn are_identical_tamano_distinto_es_false() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, b"corto").unwrap();
        fs::write(&b, b"mucho-mas-largo-que-el-otro").unwrap();
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        filetime_set(&a, t);
        filetime_set(&b, t);
        assert!(!are_identical(&a, &b), "tamaños distintos → no idénticos");
    }

    #[test]
    fn are_identical_fecha_lejana_es_false() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, b"igual").unwrap();
        fs::write(&b, b"igual").unwrap();
        let ta = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let tb = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_100);
        filetime_set(&a, ta);
        filetime_set(&b, tb);
        assert!(
            !are_identical(&a, &b),
            "fechas separadas >2s → no idénticos"
        );
    }

    #[test]
    fn are_identical_tolera_2s_de_diferencia() {
        // FAT guarda mtime con resolución de 2s: una diferencia de hasta 2s sigue siendo idéntico.
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, b"igual").unwrap();
        fs::write(&b, b"igual").unwrap();
        let ta = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let tb = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_002);
        filetime_set(&a, ta);
        filetime_set(&b, tb);
        assert!(
            are_identical(&a, &b),
            "diferencia de 2s entra en tolerancia"
        );
    }

    #[test]
    fn are_identical_carpeta_es_false() {
        let dir = tempfile::tempdir().unwrap();
        let carpeta = dir.path().join("c");
        fs::create_dir(&carpeta).unwrap();
        let archivo = dir.path().join("a.txt");
        fs::write(&archivo, b"").unwrap();
        assert!(
            !are_identical(&carpeta, &archivo),
            "una carpeta nunca es idéntica por este criterio"
        );
    }

    /// Ajusta el mtime de un archivo SIN depender del crate `filetime` (que no es dependencia de
    /// core): reabre el archivo y usa la API de la plataforma vía `std`. En la práctica, en Windows
    /// y Unix `std` no expone set_mtime; usamos un truco portable: escribir y luego tocar con
    /// `File::set_modified` (estable desde Rust 1.75).
    fn filetime_set(path: &Path, t: std::time::SystemTime) {
        let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(t).unwrap();
    }
}
