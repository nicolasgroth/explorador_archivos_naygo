// Naygo — reconocer las fallas por archivo en uso y decidir qué rutas consultar.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Cuando una operación falla porque otro programa tiene el archivo, la UI averigua cuál es y lo
//! dice. Este módulo no toca el disco ni Windows: reconoce la falla por su detalle y arma la lista
//! de rutas; la consulta la hace `naygo-platform` en un worker.

use super::{parse_failure, OpFailure, OpItem, OpKind, OpOutcome, OpSummary};
use std::path::PathBuf;

/// Con más fallas que estas se hace una sola consulta por todas: una por archivo tardaría
/// demasiado, y una consulta conjunta no dice qué programa tiene cada archivo.
pub const MAX_SEPARATE_QUERIES: usize = 10;

/// Tope de archivos en una consulta.
pub const MAX_QUERY_FILES: usize = 1000;

/// Un programa que tiene abierto un archivo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileUser {
    /// Nombre legible («Microsoft Word») o, si el programa no declara uno, el de su `.exe`.
    pub name: String,
    /// Es un servicio de Windows, no un programa con ventana.
    pub service: bool,
}

/// Qué tan seguro es que la falla se deba a otro programa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockKind {
    /// Windows dijo que el archivo está en uso.
    InUse,
    /// Acceso denegado: puede ser otro programa o un permiso.
    Denied,
}

/// Falla que podría deberse a otro programa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockFailure<'a> {
    pub kind: LockKind,
    /// Parte del detalle que solo repite el error del sistema. Lo que la rodea («copiado pero no se
    /// borró el origen: ») dice otra cosa y se conserva.
    pub reason: &'a str,
}

/// Ruta por consultar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserTarget {
    pub path: PathBuf,
    /// Si es una carpeta, consultar los archivos que contiene. Con `false` una carpeta se ignora.
    pub contents: bool,
}

/// Consultas que corresponden a una operación terminada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserQueries {
    /// Una por falla, con la posición de su ítem en el resumen.
    PerItem(Vec<(usize, Vec<UserTarget>)>),
    /// Una sola por todas las fallas.
    Together(Vec<UserTarget>),
}

/// Reconoce en el detalle de un ítem fallido un error que otro programa puede causar.
pub fn lock_failure(detail: &str) -> Option<LockFailure<'_>> {
    // Los códigos son de Windows: en otros sistemas los mismos números significan otra cosa.
    if !cfg!(windows) {
        return None;
    }
    // Que no se haya podido listar una carpeta es un permiso, no un archivo en uso.
    if matches!(
        parse_failure(detail),
        Some(OpFailure::UnreadableFolder { .. })
    ) {
        return None;
    }
    let code = detail.strip_suffix(')')?.rsplit_once('(')?.1;
    if let Some(hresult) = code.strip_prefix("0x") {
        return Some(LockFailure {
            kind: hresult_kind(u32::from_str_radix(hresult, 16).ok()?)?,
            reason: detail,
        });
    }
    let code: i32 = code.strip_prefix("os error ")?.parse().ok()?;
    let kind = win32_kind(code as u32)?;
    let message = std::io::Error::from_raw_os_error(code).to_string();
    let start = detail.len().checked_sub(message.len())?;
    Some(LockFailure {
        kind,
        reason: detail
            .get(start..)
            .filter(|end| *end == message.as_str())?,
    })
}

/// `ERROR_ACCESS_DENIED`, `ERROR_SHARING_VIOLATION` y `ERROR_LOCK_VIOLATION`.
fn win32_kind(code: u32) -> Option<LockKind> {
    match code {
        5 => Some(LockKind::Denied),
        32 | 33 => Some(LockKind::InUse),
        _ => None,
    }
}

/// Códigos de la Papelera: los propios del Shell (`COPYENGINE_E_*`) o un error Win32 envuelto.
fn hresult_kind(hresult: u32) -> Option<LockKind> {
    match hresult {
        // ACCESS_DENIED_SRC y ACCESS_DENIED_DEST.
        0x8027_0021 | 0x8027_0022 => Some(LockKind::Denied),
        // SHARING_VIOLATION_SRC y SHARING_VIOLATION_DEST.
        0x8027_0027 | 0x8027_0028 => Some(LockKind::InUse),
        _ if hresult >> 16 == 0x8007 => win32_kind(hresult & 0xFFFF),
        _ => None,
    }
}

/// Rutas por consultar de una operación terminada; `None` si ninguna falla lo amerita.
pub fn user_queries(summary: &OpSummary, kind: &OpKind) -> Option<UserQueries> {
    let failed: Vec<(usize, &OpItem)> = summary
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            matches!(&item.outcome, OpOutcome::Failed(detail) if lock_failure(detail).is_some())
        })
        .collect();
    if failed.is_empty() {
        return None;
    }
    if failed.len() <= MAX_SEPARATE_QUERIES {
        return Some(UserQueries::PerItem(
            failed
                .into_iter()
                .map(|(index, item)| (index, targets_of(item, kind)))
                .collect(),
        ));
    }
    Some(UserQueries::Together(
        failed
            .into_iter()
            .flat_map(|(_, item)| targets_of(item, kind))
            .take(MAX_QUERY_FILES)
            .collect(),
    ))
}

/// El origen y el destino: la falla no dice cuál de los dos está tomado.
fn targets_of(item: &OpItem, kind: &OpKind) -> Vec<UserTarget> {
    // Estas no quitan el origen: si fallan con una carpeta, el problema es crear la del destino.
    let keeps_source = matches!(
        kind,
        OpKind::Copy | OpKind::Duplicate | OpKind::Compress { .. } | OpKind::Extract
    );
    let removes_dest = matches!(kind, OpKind::Delete { .. }) && item.src.is_none();
    let mut targets = Vec::with_capacity(2);
    if let Some(source) = &item.src {
        targets.push(UserTarget {
            path: source.clone(),
            contents: !keeps_source,
        });
    }
    if item.src.as_ref() != Some(&item.dest) {
        targets.push(UserTarget {
            path: item.dest.clone(),
            contents: removes_dest,
        });
    }
    targets
}

// Los códigos son de Windows: en otros sistemas los mismos números significan otra cosa.
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::ops::{
        dir_source_kept_failure, publish_failed_failure, unreadable_folder_failure,
        COPIED_SOURCE_KEPT,
    };

    fn os_error(code: i32) -> String {
        std::io::Error::from_raw_os_error(code).to_string()
    }

    fn lock(kind: LockKind, reason: &str) -> Option<LockFailure<'_>> {
        Some(LockFailure { kind, reason })
    }

    fn failed(src: Option<&str>, dest: &str, detail: String) -> OpItem {
        OpItem::new(
            PathBuf::from(dest),
            OpOutcome::Failed(detail),
            src.map(PathBuf::from),
        )
    }

    fn summary(items: Vec<OpItem>) -> OpSummary {
        OpSummary {
            items,
            ..Default::default()
        }
    }

    fn target(path: &str, contents: bool) -> UserTarget {
        UserTarget {
            path: PathBuf::from(path),
            contents,
        }
    }

    #[test]
    fn reconoce_los_errores_que_puede_causar_otro_programa() {
        for (code, kind) in [
            (32, LockKind::InUse),
            (33, LockKind::InUse),
            (5, LockKind::Denied),
        ] {
            let detail = os_error(code);
            assert_eq!(lock_failure(&detail), lock(kind, &detail), "{code}");
        }
        for (hresult, kind) in [
            ("0x80270027", LockKind::InUse),
            ("0x80270028", LockKind::InUse),
            ("0x80070020", LockKind::InUse),
            ("0x80070021", LockKind::InUse),
            ("0x80270021", LockKind::Denied),
            ("0x80270022", LockKind::Denied),
            ("0x80070005", LockKind::Denied),
        ] {
            let detail = format!("{}({hresult})", crate::ops::TRASH_DELETE_FAILED);
            assert_eq!(lock_failure(&detail), lock(kind, &detail), "{hresult}");
        }
    }

    #[test]
    fn otros_errores_no_se_consultan() {
        for detail in [
            os_error(2),
            os_error(145),
            format!("{}(0x80270003)", crate::ops::TRASH_DELETE_FAILED),
            "el destino dejó de ser una carpeta".to_string(),
            "archivo (os error 32) y algo más".to_string(),
            String::new(),
            "()".to_string(),
        ] {
            assert_eq!(lock_failure(&detail), None, "{detail}");
        }
    }

    #[test]
    fn separa_el_error_de_lo_demas_que_dice_el_detalle() {
        for detail in [
            format!("{COPIED_SOURCE_KEPT}{}", os_error(32)),
            dir_source_kept_failure(&os_error(32)),
            publish_failed_failure(&os_error(32)),
        ] {
            assert_eq!(
                lock_failure(&detail),
                lock(LockKind::InUse, &os_error(32)),
                "{detail}"
            );
        }
    }

    #[test]
    fn una_carpeta_que_no_se_pudo_leer_es_un_permiso() {
        assert_eq!(
            lock_failure(&unreadable_folder_failure(&os_error(5))),
            None
        );
    }

    #[test]
    fn borrar_y_mover_consultan_el_contenido_de_la_carpeta() {
        let items = || summary(vec![failed(Some(r"C:\a"), r"C:\a", os_error(5))]);
        assert_eq!(
            user_queries(&items(), &OpKind::Delete { to_trash: true }),
            Some(UserQueries::PerItem(vec![(0, vec![target(r"C:\a", true)])]))
        );
        let moved = summary(vec![failed(Some(r"C:\a"), r"D:\a", os_error(5))]);
        assert_eq!(
            user_queries(&moved, &OpKind::Move),
            Some(UserQueries::PerItem(vec![(
                0,
                vec![target(r"C:\a", true), target(r"D:\a", false)]
            )]))
        );
    }

    #[test]
    fn copiar_no_recorre_la_carpeta_de_origen() {
        // Lo que falla ahí es crear la carpeta en el destino.
        let copied = summary(vec![failed(Some(r"C:\a"), r"D:\a", os_error(5))]);
        assert_eq!(
            user_queries(&copied, &OpKind::Copy),
            Some(UserQueries::PerItem(vec![(
                0,
                vec![target(r"C:\a", false), target(r"D:\a", false)]
            )]))
        );
    }

    #[test]
    fn un_borrado_sin_origen_consulta_el_destino() {
        let deleted = summary(vec![failed(None, r"C:\a", os_error(32))]);
        assert_eq!(
            user_queries(&deleted, &OpKind::Delete { to_trash: false }),
            Some(UserQueries::PerItem(vec![(0, vec![target(r"C:\a", true)])]))
        );
    }

    #[test]
    fn solo_se_consultan_las_fallas_por_uso() {
        let done = OpItem::new(PathBuf::from("x"), OpOutcome::Done, None);
        let kind = OpKind::Delete { to_trash: false };
        let mixed = summary(vec![
            done.clone(),
            failed(Some("y"), "y", os_error(2)),
            failed(Some("z"), "z", os_error(32)),
        ]);
        assert_eq!(
            user_queries(&mixed, &kind),
            Some(UserQueries::PerItem(vec![(2, vec![target("z", true)])]))
        );
        assert_eq!(user_queries(&summary(vec![done]), &kind), None);
    }

    #[test]
    fn con_mas_de_diez_fallas_se_pregunta_una_sola_vez() {
        let kind = OpKind::Delete { to_trash: false };
        let many = |n: usize| {
            summary(
                (0..n)
                    .map(|i| {
                        let path = format!("{i}.txt");
                        failed(Some(&path), &path, os_error(32))
                    })
                    .collect(),
            )
        };
        assert!(matches!(
            user_queries(&many(10), &kind),
            Some(UserQueries::PerItem(queries)) if queries.len() == 10
        ));
        assert!(matches!(
            user_queries(&many(11), &kind),
            Some(UserQueries::Together(targets)) if targets.len() == 11
        ));
        assert!(matches!(
            user_queries(&many(MAX_QUERY_FILES + 5), &kind),
            Some(UserQueries::Together(targets)) if targets.len() == MAX_QUERY_FILES
        ));
    }
}
