// Naygo — planificación de operaciones: expandir a pasos + validar (recorre FS).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! `plan` toma una `OpRequest` y produce un `OpPlan` (lista de pasos + totales),
//! validando precondiciones (nombres, carpeta-dentro-de-sí-misma). Para Copy/Move
//! recorre el árbol de orígenes leyendo tamaños. Devuelve `Result<OpPlan, PlanError>`.

use super::names::{is_valid_name, relative_components};
use super::{LinkMode, LinkPlan, OpKind, OpPlan, OpRequest, OpStep};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Error de planificación (antes de empezar a ejecutar).
#[derive(Debug, Clone, PartialEq)]
pub enum PlanError {
    /// El destino está dentro de uno de los orígenes (copia recursiva infinita).
    DestInsideSource,
    /// Nombre inválido (al renombrar/crear).
    InvalidName(String),
    /// Falta el destino para una op que lo requiere.
    MissingDest,
    /// Un origen no existe / no se pudo leer.
    SourceUnreadable(PathBuf),
    /// Copiando el contenido de los enlaces aparecieron demasiados elementos: típico de carpetas
    /// cuyos enlaces apuntan unos a otros, donde el mismo contenido se repite sin control.
    LinkedContentTooLarge,
}

/// Tope de elementos alcanzados A TRAVÉS de enlaces en un solo plan.
const MAX_LINKED_STEPS: usize = 300_000;

/// Planifica una `OpRequest`: produce los pasos + totales, o un `PlanError`. Las huellas
/// esperadas del pedido ([`OpRequest::guards`]) pasan al plan para que el motor las recompruebe.
pub fn plan(req: &OpRequest) -> Result<OpPlan, PlanError> {
    plan_unguarded(req).map(|plan| with_guards(plan, req))
}

/// Copia al plan las huellas esperadas del pedido (Deshacer). Lo usan [`plan`] y el
/// planificador en segundo plano, que llama directo a las variantes `*_with`.
pub fn with_guards(mut plan: OpPlan, req: &OpRequest) -> OpPlan {
    plan.guards = req.guards.clone();
    plan
}

fn plan_unguarded(req: &OpRequest) -> Result<OpPlan, PlanError> {
    match &req.kind {
        OpKind::Copy | OpKind::Move | OpKind::MoveAs { .. } => plan_transfer(req),
        OpKind::Duplicate => plan_duplicate(req),
        OpKind::Delete { .. } => {
            let mut sink = |_files: usize, _bytes: u64| {};
            plan_delete_with(req, &mut sink, &|| false)
        }
        OpKind::Rename { new_name } => {
            if !is_valid_name(new_name) {
                return Err(PlanError::InvalidName(new_name.clone()));
            }
            let from = req.sources.first().cloned();
            // Sin `dest_dir`, renombra en su carpeta. Con `dest_dir`, un solo rename sin reemplazo
            // hacia esa carpeta (no cruza volúmenes; Deshacer usa `MoveAs` para eso).
            let to = match &req.dest_dir {
                Some(dir) => from.as_ref().map(|_| dir.join(new_name)),
                None => from
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(|parent| parent.join(new_name)),
            }
            .ok_or(PlanError::MissingDest)?;
            Ok(OpPlan {
                steps: vec![OpStep {
                    from,
                    to,
                    bytes: 0,
                    is_dir: false,
                    planned_failure: None,
                }],
                total_bytes: 0,
                total_files: 1,
                allow_directory_rename: false,
                verify_after_copy: false,
                links: Default::default(),
                pre_delete: Vec::new(),
                guards: Vec::new(),
            })
        }
        OpKind::BatchRename { .. } => plan_batch_rename_with(req, &|| false),
        OpKind::CreateDir { name } | OpKind::CreateFile { name, .. } => {
            let dest = req.dest_dir.clone().ok_or(PlanError::MissingDest)?;
            let is_dir = matches!(req.kind, OpKind::CreateDir { .. });
            // El nombre puede ser una RUTA RELATIVA anidada (`a\b\c` o `a/b/c`): validamos
            // CADA componente con `is_valid_name` y rechazamos `.`/`..`/vacío/absoluta, en vez
            // de pasar el string completo por `is_valid_name` (que prohíbe los separadores).
            // El destino se arma uniendo componente a componente sobre `dest`, así NUNCA
            // puede escapar de la carpeta destino (no hay `..` ni rutas absolutas).
            let to = match relative_components(name) {
                Some(parts) => {
                    let mut to = dest.clone();
                    for part in parts {
                        to.push(part);
                    }
                    to
                }
                None => return Err(PlanError::InvalidName(name.clone())),
            };
            Ok(OpPlan {
                steps: vec![OpStep {
                    from: None,
                    to,
                    bytes: 0,
                    is_dir,
                    planned_failure: None,
                }],
                total_bytes: 0,
                total_files: if is_dir { 0 } else { 1 },
                allow_directory_rename: false,
                verify_after_copy: false,
                links: Default::default(),
                pre_delete: Vec::new(),
                guards: Vec::new(),
            })
        }
        // Deshacer: una carpeta por paso, en el orden pedido (la más profunda primero). Sin I/O:
        // el motor comprueba cada carpeta justo antes de quitarla.
        // Papelera de Deshacer: un paso por elemento, sólo para mostrar y contar. No hay I/O aquí:
        // el worker de Papelera recomprueba cada huella justo antes de enviar.
        OpKind::TrashIfUnchanged { .. } => Ok(OpPlan {
            steps: req
                .sources
                .iter()
                .map(|path| OpStep {
                    from: Some(path.clone()),
                    to: path.clone(),
                    bytes: 0,
                    is_dir: false,
                    planned_failure: None,
                })
                .collect(),
            total_bytes: 0,
            total_files: req.sources.len(),
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        }),
        OpKind::RemoveEmptyDirs => Ok(OpPlan {
            steps: req
                .sources
                .iter()
                .map(|dir| OpStep {
                    from: None,
                    to: dir.clone(),
                    bytes: 0,
                    is_dir: true,
                    planned_failure: None,
                })
                .collect(),
            total_bytes: 0,
            total_files: 0,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        }),
        // Compress/Extract NO pasan por este planificador: las maneja el worker de zip
        // (ui-slint) con su propia lógica. Si llegaran aquí, devolvemos un plan vacío
        // (sin pasos) en vez de inventar semántica del motor de copia.
        OpKind::Compress { .. } | OpKind::Extract => Ok(OpPlan {
            steps: Vec::new(),
            total_bytes: 0,
            total_files: 0,
            allow_directory_rename: false,
            verify_after_copy: false,
            links: Default::default(),
            pre_delete: Vec::new(),
            guards: Vec::new(),
        }),
    }
}

/// Plan del renombrado en lote: un paso `from → parent(from)/new_name` por ítem,
/// ORDENADOS por dependencia — un paso cuyo destino está ocupado por el origen de
/// otro paso pendiente va después (shifts foto1→foto2, foto2→foto3 se resuelven
/// solos). Si no hay progreso (ciclo a↔b, no soportado en v1) → `InvalidName` del
/// destino atascado. El preview del diálogo ya bloquea estos casos; esto es la red
/// de seguridad para llamadas directas al motor.
///
/// `cancelled()` se consulta por archivo. Si devuelve `true`, el resultado no vale (puede ser un
/// error o un plan incompleto): el worker debe emitir `Cancelled`.
pub(super) fn plan_batch_rename_with(
    req: &OpRequest,
    cancelled: &dyn Fn() -> bool,
) -> Result<OpPlan, PlanError> {
    let OpKind::BatchRename { new_names } = &req.kind else {
        return Err(PlanError::MissingDest);
    };
    if new_names.len() != req.sources.len() {
        return Err(PlanError::MissingDest);
    }
    for name in new_names {
        if !is_valid_name(name) {
            return Err(PlanError::InvalidName(name.clone()));
        }
    }
    let mut pending: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(req.sources.len());
    for (src, name) in req.sources.iter().zip(new_names) {
        if cancelled() {
            break;
        }
        if !src.exists() {
            return Err(PlanError::SourceUnreadable(src.clone()));
        }
        let to = src
            .parent()
            .map(|p| p.join(name))
            .ok_or(PlanError::MissingDest)?;
        pending.push((src.clone(), to));
    }
    let keys: Vec<_> = pending
        .iter()
        .map(|(from, to)| {
            (
                crate::path_identity::key(from),
                crate::path_identity::key(to),
            )
        })
        .collect();
    // Al cancelar, el resto se da por ocupado sin tocar el disco: el worker descarta el resultado.
    let (order, stuck) =
        crate::batch_rename::rename_order(&keys, |i| cancelled() || pending[i].1.exists());
    if let Some(&stuck) = stuck.first() {
        return Err(PlanError::InvalidName(
            pending[stuck]
                .1
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        ));
    }
    let steps: Vec<OpStep> = order
        .into_iter()
        .map(|index| {
            let (from, to) = &pending[index];
            OpStep {
                from: Some(from.clone()),
                to: to.clone(),
                bytes: 0,
                is_dir: false,
                planned_failure: None,
            }
        })
        .collect();
    let n = steps.len();
    Ok(OpPlan {
        steps,
        total_bytes: 0,
        total_files: n,
        allow_directory_rename: false,
        verify_after_copy: false,
        links: Default::default(),
        pre_delete: Vec::new(),
        guards: Vec::new(),
    })
}

fn plan_transfer(req: &OpRequest) -> Result<OpPlan, PlanError> {
    // Sin sink de progreso ni cancelación: el camino síncrono clásico.
    plan_transfer_with(req, &mut |_, _| {}, &|| false)
}

/// Planifica duplicados en la carpeta de cada origen. La resolución de nombres ocurre en el
/// worker de planificación (nunca en UI): `foto.png` → `foto - copia.png` →
/// `foto - copia (2).png`. El set reservado evita colisiones entre varios ítems del mismo lote.
fn plan_duplicate(req: &OpRequest) -> Result<OpPlan, PlanError> {
    plan_duplicate_with(req, &mut |_, _| {}, &|| false)
}

pub(super) fn plan_duplicate_with(
    req: &OpRequest,
    sink: &mut dyn FnMut(usize, u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<OpPlan, PlanError> {
    plan_duplicate_linked(req, sink, cancelled, false)
}

fn plan_duplicate_linked(
    req: &OpRequest,
    sink: &mut dyn FnMut(usize, u64),
    cancelled: &dyn Fn() -> bool,
    follow_links: bool,
) -> Result<OpPlan, PlanError> {
    let mut expansion = Expansion::new(sink, cancelled, false, &FsDirReader);
    if follow_links {
        expansion.follow_links(req.sources.iter().filter_map(|src| src.parent()));
    }
    let mut reserved = std::collections::HashSet::<crate::path_identity::PathIdentityKey>::new();
    for src in &req.sources {
        if cancelled() {
            break;
        }
        let parent = src.parent().ok_or(PlanError::MissingDest)?;
        let name = src
            .file_name()
            .ok_or_else(|| PlanError::InvalidName(src.display().to_string()))?;
        let dest = unique_duplicate_path(parent, name, &reserved);
        reserved.insert(crate::path_identity::key(&dest));
        expansion.expand_root(src, &dest, true)?;
    }
    let links = expansion.link_plan()?;
    Ok(OpPlan {
        steps: expansion.steps,
        total_bytes: expansion.total_bytes,
        total_files: expansion.total_files,
        allow_directory_rename: false,
        verify_after_copy: false,
        links,
        pre_delete: Vec::new(),
        guards: Vec::new(),
    })
}

fn unique_duplicate_path(
    parent: &Path,
    name: &OsStr,
    reserved: &std::collections::HashSet<crate::path_identity::PathIdentityKey>,
) -> PathBuf {
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or(name);
    let ext = path.extension();
    let mut n = 1usize;
    loop {
        let suffix = if n == 1 {
            " - copia".to_string()
        } else {
            format!(" - copia ({n})")
        };
        let mut candidate_name = OsString::from(stem);
        candidate_name.push(suffix);
        if let Some(ext) = ext {
            candidate_name.push(".");
            candidate_name.push(ext);
        }
        let candidate = parent.join(candidate_name);
        if !candidate.exists() && !reserved.contains(&crate::path_identity::key(&candidate)) {
            return candidate;
        }
        n += 1;
    }
}

/// Núcleo de `plan_transfer` parametrizado por un `sink` de progreso y un predicado de
/// cancelación, para que el worker asíncrono (`plan_async::spawn_plan`) REUSE exactamente
/// este recorrido en vez de duplicarlo. El camino síncrono pasa un sink vacío y un
/// `cancelled` que siempre es `false`, así que se comporta igual que antes.
///
/// - `sink(total_files, total_bytes)`: se invoca tras expandir cada origen de primer nivel
///   con los acumulados hasta ese punto (el worker lo usa para emitir `Progress` con throttle).
/// - `cancelled()`: se consulta antes de expandir cada origen; si devuelve `true`, se corta y
///   se devuelve `Ok` con lo acumulado (el worker decide entonces emitir `Cancelled`).
pub(super) fn plan_transfer_with(
    req: &OpRequest,
    sink: &mut dyn FnMut(usize, u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<OpPlan, PlanError> {
    plan_transfer_with_reader(req, sink, cancelled, &FsDirReader)
}

/// Plan de una copia o un duplicado que reemplaza cada enlace anidado por lo que contiene. Un enlace
/// roto o que apunta a una carpeta que lo contiene queda como paso fallido
/// ([`super::LINK_NOT_FOLLOWED_FAILURE`]) y el resto se copia igual.
pub(super) fn plan_following_links_with(
    req: &OpRequest,
    sink: &mut dyn FnMut(usize, u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<OpPlan, PlanError> {
    match &req.kind {
        OpKind::Duplicate => plan_duplicate_linked(req, sink, cancelled, true),
        _ => plan_transfer_linked(req, sink, cancelled, &FsDirReader, true),
    }
}

/// `plan_transfer_with` con la lectura de directorios inyectada (las pruebas simulan una
/// subcarpeta ilegible sin depender de ACLs del sistema).
pub(super) fn plan_transfer_with_reader(
    req: &OpRequest,
    sink: &mut dyn FnMut(usize, u64),
    cancelled: &dyn Fn() -> bool,
    reader: &dyn PlanDirReader,
) -> Result<OpPlan, PlanError> {
    plan_transfer_linked(req, sink, cancelled, reader, false)
}

/// `follow_links` sólo vale para copias: mover a través de un enlace borraría lo enlazado.
fn plan_transfer_linked(
    req: &OpRequest,
    sink: &mut dyn FnMut(usize, u64),
    cancelled: &dyn Fn() -> bool,
    reader: &dyn PlanDirReader,
    follow_links: bool,
) -> Result<OpPlan, PlanError> {
    let dest = req.dest_dir.clone().ok_or(PlanError::MissingDest)?;
    if let OpKind::MoveAs { new_name } = &req.kind {
        // Un único origen con un nombre válido: varios orígenes irían al mismo nombre.
        if !is_valid_name(new_name) || req.sources.len() != 1 {
            return Err(PlanError::InvalidName(new_name.clone()));
        }
    }
    for src in &req.sources {
        // Igual que `follow_root_link`: en Copy un origen enlace se sigue una vez (cuenta como
        // carpeta); en Move se evalúa el enlace en sí (moverlo dentro de su destino es inocuo).
        let src_is_dir = if req.kind.is_move() {
            std::fs::symlink_metadata(src)
                .map(|m| m.is_dir() && !is_link_like(&m))
                .unwrap_or(false)
        } else {
            std::fs::metadata(src).map(|m| m.is_dir()).unwrap_or(false)
        };
        if src_is_dir && is_inside(&dest, src) {
            return Err(PlanError::DestInsideSource);
        }
    }
    let is_move = req.kind.is_move();
    let mut expansion = Expansion::new(sink, cancelled, is_move, reader);
    if follow_links && !is_move {
        expansion.follow_links(std::iter::once(dest.as_path()));
    }
    for src in &req.sources {
        if cancelled() {
            break;
        }
        let base_to = match &req.kind {
            OpKind::MoveAs { new_name } => dest.join(new_name),
            _ => dest.join(src.file_name().unwrap_or_default()),
        };
        // Copiar/mover un origen a SU PROPIO lugar (`dest.join(name) == src`) es un no-op: no
        // generamos pasos `from == to` (que serían ruidosos y, en el caso de carpeta, podrían
        // alimentar un `pre_delete` peligroso aguas arriba). Saltamos ese origen. Comparamos
        // según la plataforma: Windows ignora case; Unix distingue nombres y bytes nativos.
        if paths_eq_ci(&base_to, src) {
            continue;
        }
        // Misma identidad real con otra ortografía (hard link, prefijo `\?\`, unidad mapeada,
        // nombre 8.3): sobrescribir o mover borraría el único contenido. No-op.
        // Si no se puede determinar con el destino presente, la raíz queda como paso fallido
        // (fail-closed): no se expande para sobrescribir ni mover.
        if base_to.exists() {
            match super::same_identity(&base_to, src) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    expansion.push_identity_failure(src, &base_to, &error);
                    continue;
                }
            }
        }
        expansion.expand_root(src, &base_to, !is_move)?;
    }
    let mut links = expansion.link_plan()?;
    if is_move {
        // Mover no pregunta: entre unidades recrea el enlace y quita el original.
        links.mode = LinkMode::Recreate;
    }
    Ok(OpPlan {
        steps: expansion.steps,
        total_bytes: expansion.total_bytes,
        total_files: expansion.total_files,
        allow_directory_rename: is_move && !cancelled(),
        verify_after_copy: false,
        links,
        pre_delete: Vec::new(),
        guards: Vec::new(),
    })
}

/// Planifica un borrado recorriendo el árbol en postorden. Además de permitir progreso real,
/// evita que una carpeta grande sea un único paso opaco e incancelable. Los directorios se
/// agregan después de su contenido para que el motor solo tenga que quitar directorios vacíos.
pub fn plan_delete_with(
    req: &OpRequest,
    sink: &mut dyn FnMut(usize, u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<OpPlan, PlanError> {
    let mut steps = Vec::new();
    let mut total_bytes = 0u64;
    let mut total_items = 0usize;
    for src in &req.sources {
        expand_delete(
            src,
            &mut steps,
            &mut total_bytes,
            &mut total_items,
            sink,
            cancelled,
        )?;
    }
    Ok(OpPlan {
        steps,
        total_bytes,
        // Para borrado la unidad útil es "elementos": archivos + carpetas.
        total_files: total_items,
        allow_directory_rename: false,
        verify_after_copy: false,
        links: Default::default(),
        pre_delete: Vec::new(),
        guards: Vec::new(),
    })
}

fn expand_delete(
    path: &Path,
    steps: &mut Vec<OpStep>,
    total_bytes: &mut u64,
    total_items: &mut usize,
    sink: &mut dyn FnMut(usize, u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<(), PlanError> {
    if cancelled() {
        return Ok(());
    }
    let meta = std::fs::symlink_metadata(path)
        .map_err(|_| PlanError::SourceUnreadable(path.to_path_buf()))?;
    let is_real_dir = meta.is_dir() && !meta.file_type().is_symlink();
    if is_real_dir {
        let entries =
            std::fs::read_dir(path).map_err(|_| PlanError::SourceUnreadable(path.to_path_buf()))?;
        for entry in entries {
            let entry = map_directory_entry(entry, path)?;
            expand_delete(
                &entry.path(),
                steps,
                total_bytes,
                total_items,
                sink,
                cancelled,
            )?;
            if cancelled() {
                return Ok(());
            }
        }
    }
    let bytes = if is_real_dir { 0 } else { meta.len() };
    *total_bytes = total_bytes.saturating_add(bytes);
    *total_items += 1;
    steps.push(OpStep {
        from: Some(path.to_path_buf()),
        to: path.to_path_buf(),
        bytes,
        is_dir: is_real_dir,
        planned_failure: None,
    });
    sink(*total_items, *total_bytes);
    Ok(())
}

/// Convierte los errores que aparecen mientras se consume `ReadDir` en un error tipado con
/// la carpeta que no pudo enumerarse. Lo usa el plan de borrado: no se deben descartar con
/// `flatten()`, porque un borrado parcial silencioso dejaría al usuario creyendo que terminó.
/// Las transferencias no abortan: registran el fallo como paso (`Expansion::push_failure`).
fn map_directory_entry<T>(entry: std::io::Result<T>, directory: &Path) -> Result<T, PlanError> {
    entry.map_err(|_| PlanError::SourceUnreadable(directory.to_path_buf()))
}

/// `true` si los metadatos (sin seguir el enlace) describen un symlink o un junction. Es la única
/// definición de «enlace» del motor y del deshacer. `file_type().is_symlink()` basta: std en
/// Windows lo marca cuando hay atributo REPARSE_POINT y la etiqueta es «name surrogate» (bit
/// 0x20000000: symlink y mount point/junction; ver `FileType::new` en `sys/fs/windows.rs`). NO se debe mirar solo el atributo
/// REPARSE_POINT: los placeholders de nube (OneDrive/Dropbox) lo llevan y no son enlaces, así
/// que se rechazarían por error.
pub(super) fn is_link_like(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// Lectura de directorios durante la planificación de Copy/Move/Duplicate. El camino real usa
/// `std::fs::read_dir`; las pruebas inyectan un lector que falla en una subcarpeta concreta.
pub(super) trait PlanDirReader {
    /// Abre `dir` y entrega la ruta de cada entrada; un `Err` dentro del iterador es una entrada
    /// que no se pudo leer (la enumeración de esa carpeta queda incompleta).
    fn read_dir<'a>(
        &'a self,
        dir: &Path,
    ) -> std::io::Result<Box<dyn Iterator<Item = std::io::Result<PathBuf>> + 'a>>;
}

/// Lector real sobre el sistema de archivos.
pub(super) struct FsDirReader;

impl PlanDirReader for FsDirReader {
    fn read_dir<'a>(
        &'a self,
        dir: &Path,
    ) -> std::io::Result<Box<dyn Iterator<Item = std::io::Result<PathBuf>> + 'a>> {
        let entries = std::fs::read_dir(dir)?;
        Ok(Box::new(
            entries.map(|entry| entry.map(|entry| entry.path())),
        ))
    }
}

/// Recorrido de los orígenes de una transferencia: acumula pasos y totales.
///
/// Una subcarpeta (o una entrada) ilegible DENTRO de un origen no aborta el plan: queda como un
/// paso con `planned_failure`, que el motor reporta como `Failed` sin tocar el disco, y el resto
/// del árbol se sigue planificando. Si lo ilegible es el origen seleccionado mismo, el plan
/// falla con `PlanError::SourceUnreadable` como siempre: no hay nada que transferir de él.
struct Expansion<'a> {
    steps: Vec<OpStep>,
    total_bytes: u64,
    total_files: usize,
    sink: &'a mut dyn FnMut(usize, u64),
    cancelled: &'a dyn Fn() -> bool,
    /// Move agrega cada carpeta DESPUÉS de su contenido, para retirarla del origen sólo cuando
    /// quedó vacía; Copy la agrega antes, para crearla primero.
    directories_postorder: bool,
    reader: &'a dyn PlanDirReader,
    links: LinkPlan,
    follow: Option<FollowLinks>,
}

/// Estado de un recorrido que entra en los enlaces anidados.
#[derive(Default)]
struct FollowLinks {
    /// Rutas reales del destino: entrar en una carpeta que lo contiene copiaría la copia.
    destinations: Vec<PathBuf>,
    /// Ruta real de la carpeta donde está cada enlace abierto, del primero al actual. Un enlace que
    /// apunta a una de ellas (o a algo que las contiene) no terminaría nunca.
    open: Vec<PathBuf>,
    /// Pasos agregados a través de enlaces.
    steps: usize,
}

impl<'a> Expansion<'a> {
    fn new(
        sink: &'a mut dyn FnMut(usize, u64),
        cancelled: &'a dyn Fn() -> bool,
        directories_postorder: bool,
        reader: &'a dyn PlanDirReader,
    ) -> Self {
        Self {
            steps: Vec::new(),
            total_bytes: 0,
            total_files: 0,
            sink,
            cancelled,
            directories_postorder,
            reader,
            links: LinkPlan::default(),
            follow: None,
        }
    }

    /// Desde aquí, los enlaces anidados se reemplazan por su contenido.
    fn follow_links<'p>(&mut self, destinations: impl Iterator<Item = &'p Path>) {
        self.follow = Some(FollowLinks {
            destinations: destinations
                .filter_map(|path| std::fs::canonicalize(path).ok())
                .collect(),
            ..Default::default()
        });
    }

    /// Lo que el plan debe saber de sus enlaces, o el error si seguirlos se desbordó.
    fn link_plan(&mut self) -> Result<LinkPlan, PlanError> {
        if self.too_many_linked() {
            return Err(PlanError::LinkedContentTooLarge);
        }
        Ok(std::mem::take(&mut self.links))
    }

    fn too_many_linked(&self) -> bool {
        self.follow
            .as_ref()
            .is_some_and(|follow| follow.steps > MAX_LINKED_STEPS)
    }

    /// Intenta entrar en el enlace anidado `src`. `false`: está roto o su contenido lo incluye a él
    /// o al destino.
    fn enter_link(&mut self, src: &Path) -> bool {
        let Some(follow) = self.follow.as_mut() else {
            return false;
        };
        let (Ok(target), Some(Ok(container))) = (
            std::fs::canonicalize(src),
            src.parent().map(std::fs::canonicalize),
        ) else {
            return false;
        };
        let endless = follow
            .open
            .iter()
            .chain(&follow.destinations)
            .chain(std::iter::once(&container))
            .any(|path| path_starts_with_ci(path, &target));
        if !endless {
            follow.open.push(container);
        }
        !endless
    }

    /// Expande un origen seleccionado por el usuario. `follow_root_link`: en Copy/Duplicate un
    /// origen enlace se sigue una vez (el usuario lo eligió); lo anidado en él nunca.
    fn expand_root(
        &mut self,
        src: &Path,
        to: &Path,
        follow_root_link: bool,
    ) -> Result<(), PlanError> {
        self.links.roots.push((src.to_path_buf(), to.to_path_buf()));
        if follow_root_link && std::fs::symlink_metadata(src).is_ok_and(|m| is_link_like(&m)) {
            // Dentro de un origen que es un enlace, las rutas también se ven con su nombre real.
            if let Ok(real) = std::fs::canonicalize(src) {
                self.links.roots.push((real, to.to_path_buf()));
            }
        }
        self.expand(src, to, true, follow_root_link)
    }

    fn expand(
        &mut self,
        src: &Path,
        to: &Path,
        is_root: bool,
        follow_root_link: bool,
    ) -> Result<(), PlanError> {
        // Cortar limpio si se canceló a mitad del recorrido (el worker emitirá `Cancelled`).
        if (self.cancelled)() || self.too_many_linked() {
            return Ok(());
        }
        if let Some(follow) = self.follow.as_mut().filter(|f| !f.open.is_empty()) {
            follow.steps += 1;
        }
        // Nunca se atraviesan enlaces (symlink o junction): recorrerlos haría que un Move entre
        // volúmenes borrara archivos reales del destino del enlace. Solo el origen seleccionado
        // de un Copy se sigue (una vez), porque el usuario lo eligió; lo anidado en él no.
        let link_meta = match std::fs::symlink_metadata(src) {
            Ok(meta) => meta,
            Err(_) if is_root => return Err(PlanError::SourceUnreadable(src.to_path_buf())),
            // Un hijo que desapareció entre `read_dir` y el stat (temporales, cachés) ya no
            // existe: no hay nada que transferir ni que reintentar, así que no deja paso.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                self.push_failure(src, to, false, &error);
                return Ok(());
            }
        };
        let is_link = is_link_like(&link_meta);
        if is_link && !follow_root_link && self.follow.is_some() {
            if !self.enter_link(src) {
                self.steps.push(OpStep {
                    from: Some(src.to_path_buf()),
                    to: to.to_path_buf(),
                    bytes: 0,
                    is_dir: false,
                    planned_failure: Some(super::link_not_followed_failure(src)),
                });
                self.total_files += 1;
                (self.sink)(self.total_files, self.total_bytes);
                return Ok(());
            }
            let result = self.expand_contents(src, to, is_root, link_meta);
            if let Some(follow) = self.follow.as_mut() {
                follow.open.pop();
            }
            return result;
        }
        if is_link && !follow_root_link {
            if !self.directories_postorder {
                self.links.found.push(src.to_path_buf());
            }
            // El enlace viaja como un paso de archivo sin bytes; el motor decide qué hacer con él.
            self.steps.push(OpStep {
                from: Some(src.to_path_buf()),
                to: to.to_path_buf(),
                bytes: 0,
                is_dir: false,
                planned_failure: None,
            });
            self.total_files += 1;
            (self.sink)(self.total_files, self.total_bytes);
            return Ok(());
        }
        self.expand_contents(src, to, is_root, link_meta)
    }

    /// Agrega `src` como archivo o carpeta, leyendo a través de él si es un enlace que se sigue.
    fn expand_contents(
        &mut self,
        src: &Path,
        to: &Path,
        is_root: bool,
        link_meta: std::fs::Metadata,
    ) -> Result<(), PlanError> {
        let meta = if is_link_like(&link_meta) {
            // El origen raíz de un Copy (`follow_root_link`) o un enlace anidado que se sigue.
            match std::fs::metadata(src) {
                Ok(meta) => meta,
                Err(_) if is_root => return Err(PlanError::SourceUnreadable(src.to_path_buf())),
                Err(error) => {
                    self.push_failure(src, to, false, &error);
                    return Ok(());
                }
            }
        } else {
            link_meta
        };
        if !meta.is_dir() {
            let bytes = meta.len();
            self.steps.push(OpStep {
                from: Some(src.to_path_buf()),
                to: to.to_path_buf(),
                bytes,
                is_dir: false,
                planned_failure: None,
            });
            self.total_bytes += bytes;
            self.total_files += 1;
            // Avisar el avance tras CADA archivo: el worker lo aprovecha con throttle para no
            // inundar el canal. El recorrido síncrono pasa un sink vacío (sin costo real).
            (self.sink)(self.total_files, self.total_bytes);
            return Ok(());
        }

        let entries = match self.reader.read_dir(src) {
            Ok(entries) => entries,
            Err(_) if is_root => return Err(PlanError::SourceUnreadable(src.to_path_buf())),
            Err(error) => {
                // Ni la carpeta destino se crea ni (en Move) se retira nada de esta rama: el
                // único paso es el fallo. La carpeta padre conserva este hijo, así que el
                // motor tampoco puede retirarla del origen (sólo borra carpetas vacías).
                self.push_failure(src, to, true, &error);
                return Ok(());
            }
        };
        let preorder_step = (!self.directories_postorder).then(|| {
            self.push_directory(src, to);
            self.steps.len() - 1
        });
        let mut cut = None;
        for entry in entries {
            if (self.cancelled)() {
                return Ok(());
            }
            let child = match entry {
                Ok(child) => child,
                Err(error) => {
                    // No se sabe qué entradas quedaron sin enumerar: no se sigue leyendo. Lo no
                    // planificado queda intacto en el origen.
                    cut = Some(error);
                    break;
                }
            };
            let Some(name) = child.file_name() else {
                continue;
            };
            let child_to = to.join(name);
            self.expand(&child, &child_to, false, false)?;
        }
        // Una carpeta con la enumeración cortada tiene UN solo paso, el fallido, para que el
        // resumen no la muestre a la vez como hecha y como fallida. En Copy el paso de carpeta
        // (preorden) pasa a ser el fallo: los hijos ya planificados crean su carpeta padre al
        // copiarse. En Move no se agrega el paso de carpeta (postorden), así que el motor nunca
        // intenta retirarla del origen: conserva lo que no se llegó a enumerar.
        match (cut, preorder_step) {
            (Some(error), Some(index)) => {
                self.steps[index].planned_failure =
                    Some(super::unreadable_folder_failure(&error.to_string()));
            }
            (Some(error), None) => self.push_failure(src, to, true, &error),
            (None, Some(_)) => {}
            (None, None) => self.push_directory(src, to),
        }
        Ok(())
    }

    fn push_directory(&mut self, src: &Path, to: &Path) {
        self.steps.push(OpStep {
            from: Some(src.to_path_buf()),
            to: to.to_path_buf(),
            bytes: 0,
            is_dir: true,
            planned_failure: None,
        });
    }

    /// Raíz cuyo destino existe y cuya identidad frente al origen no se pudo comprobar: un solo
    /// paso fallido planificado (sin hijos), con el código estructurado de identidad.
    fn push_identity_failure(&mut self, src: &Path, to: &Path, error: &std::io::Error) {
        let is_dir = std::fs::symlink_metadata(src)
            .map(|m| m.is_dir() && !is_link_like(&m))
            .unwrap_or(false);
        self.steps.push(OpStep {
            from: Some(src.to_path_buf()),
            to: to.to_path_buf(),
            bytes: 0,
            is_dir,
            planned_failure: Some(super::identity_unknown_failure(&error.to_string())),
        });
        if !is_dir {
            self.total_files += 1;
        }
        (self.sink)(self.total_files, self.total_bytes);
    }

    /// Registra un paso que el motor reportará como fallido sin ejecutarlo. El motivo es el
    /// texto del error del sistema; para una carpeta va con el prefijo estructurado
    /// `UNREADABLE_FOLDER_FAILURE` (la UI lo traduce).
    fn push_failure(&mut self, src: &Path, to: &Path, is_dir: bool, error: &std::io::Error) {
        self.steps.push(OpStep {
            from: Some(src.to_path_buf()),
            to: to.to_path_buf(),
            bytes: 0,
            is_dir,
            // Una carpeta lleva el motivo estructurado para que la UI anteponga su contexto
            // traducido; un archivo conserva el texto pelado del sistema.
            planned_failure: Some(if is_dir {
                super::unreadable_folder_failure(&error.to_string())
            } else {
                error.to_string()
            }),
        });
        if !is_dir {
            self.total_files += 1;
        }
        (self.sink)(self.total_files, self.total_bytes);
    }
}

/// Comparación case-insensitive al estilo NTFS: cada char se pasa a mayúscula solo cuando
/// `to_uppercase` produce exactamente un char; si produce más (p. ej. `ß` → `SS`) se conserva
/// el original, porque NTFS no expande. Así `Árbol` == `ÁRBOL` pero `ß` != `SS`.
#[cfg(windows)]
fn eq_ignore_case_ntfs(a: &str, b: &str) -> bool {
    fn fold(c: char) -> char {
        let mut up = c.to_uppercase();
        match (up.next(), up.next()) {
            (Some(u), None) => u,
            _ => c,
        }
    }
    a.chars().map(fold).eq(b.chars().map(fold))
}

/// ¿`a` y `b` son la misma ruta según la identidad léxica de la plataforma?
/// Windows conserva su comparación case-insensitive histórica; Unix compara componentes
/// nativos con sensibilidad a mayúsculas y sin convertir bytes no UTF-8 a texto.
#[cfg(windows)]
pub(super) fn paths_eq_ci(a: &Path, b: &Path) -> bool {
    let ca: Vec<_> = a.components().collect();
    let cb: Vec<_> = b.components().collect();
    ca.len() == cb.len()
        && ca.iter().zip(&cb).all(|(x, y)| {
            eq_ignore_case_ntfs(
                &x.as_os_str().to_string_lossy(),
                &y.as_os_str().to_string_lossy(),
            )
        })
}

#[cfg(not(windows))]
pub(super) fn paths_eq_ci(a: &Path, b: &Path) -> bool {
    a == b
}

/// ¿`child` está dentro de (o es igual a) `ancestor` según la plataforma?
/// La comprobación usa límites de componentes; en Unix conserva case y bytes nativos.
#[cfg(windows)]
pub(super) fn path_starts_with_ci(child: &Path, ancestor: &Path) -> bool {
    let cc: Vec<_> = child.components().collect();
    let ca: Vec<_> = ancestor.components().collect();
    cc.len() >= ca.len()
        && ca.iter().zip(&cc).all(|(x, y)| {
            eq_ignore_case_ntfs(
                &x.as_os_str().to_string_lossy(),
                &y.as_os_str().to_string_lossy(),
            )
        })
}

#[cfg(not(windows))]
pub(super) fn path_starts_with_ci(child: &Path, ancestor: &Path) -> bool {
    child == ancestor || child.starts_with(ancestor)
}

/// `true` si `inner` está dentro de (o es igual a) `outer` según la plataforma.
fn is_inside(inner: &Path, outer: &Path) -> bool {
    path_starts_with_ci(inner, outer)
}

/// Lector de pruebas: lee el disco real salvo en `unreadable` (abrirla falla con permiso
/// denegado) y en `broken_listing` (la enumeración falla tras la primera entrada). Portable: no
/// depende de ACLs. Las entradas se ordenan para que el plan sea determinista.
#[cfg(test)]
#[derive(Default)]
pub(super) struct FakeDirReader {
    pub unreadable: Option<PathBuf>,
    pub broken_listing: Option<PathBuf>,
    /// Entrada que el listado de su carpeta padre entrega pero que ya no existe en disco (se
    /// borró entre `read_dir` y el stat).
    pub vanished_entry: Option<PathBuf>,
}

#[cfg(test)]
impl PlanDirReader for FakeDirReader {
    fn read_dir<'a>(
        &'a self,
        dir: &Path,
    ) -> std::io::Result<Box<dyn Iterator<Item = std::io::Result<PathBuf>> + 'a>> {
        if self.unreadable.as_deref() == Some(dir) {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        let mut entries = std::fs::read_dir(dir)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        entries.sort();
        if let Some(vanished) = &self.vanished_entry {
            if vanished.parent() == Some(dir) {
                entries.push(vanished.clone());
                entries.sort();
            }
        }
        let mut listed: Vec<std::io::Result<PathBuf>> = entries.into_iter().map(Ok).collect();
        if self.broken_listing.as_deref() == Some(dir) {
            let at = listed.len().min(1);
            listed.insert(
                at,
                Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset)),
            );
        }
        Ok(Box::new(listed.into_iter()))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ConflictPolicy, OpKind, OpRequest};
    use super::*;
    use std::fs;

    /// Raíz cuyo destino existe pero cuya identidad no se puede determinar: el plan la registra
    /// como paso fallido (sin hijos) en vez de expandirla para sobrescribir o mover.
    #[test]
    fn raiz_con_identidad_indeterminable_queda_como_fallo_planificado() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("carpeta");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("a.txt"), b"a").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir_all(dest.join("carpeta")).unwrap();
        let req = super::super::transfer(true, vec![src.clone()], dest.clone());

        let _forced = crate::ops::force_identity_error_for_tests();
        let plan = plan(&req).unwrap();

        assert_eq!(plan.steps.len(), 1, "{plan:?}");
        let step = &plan.steps[0];
        assert_eq!(step.from.as_deref(), Some(src.as_path()));
        assert!(step.is_dir);
        assert!(matches!(
            step.planned_failure
                .as_deref()
                .and_then(crate::ops::parse_failure),
            Some(crate::ops::OpFailure::IdentityUnknown { .. })
        ));
    }

    fn plan_with(
        kind: OpKind,
        source: &Path,
        dest: &Path,
        reader: &FakeDirReader,
    ) -> Result<OpPlan, PlanError> {
        plan_transfer_with_reader(
            &req(kind, vec![source.to_path_buf()], Some(dest.to_path_buf())),
            &mut |_, _| {},
            &|| false,
            reader,
        )
    }

    /// raiz/{a.txt, mid/{b.txt}, secreta/{s.txt}}
    fn unreadable_fixture(dir: &Path) -> (PathBuf, PathBuf) {
        let root = dir.join("raiz");
        fs::create_dir_all(root.join("mid")).unwrap();
        fs::create_dir_all(root.join("secreta")).unwrap();
        fs::write(root.join("a.txt"), b"a").unwrap();
        fs::write(root.join("mid").join("b.txt"), b"bb").unwrap();
        fs::write(root.join("secreta").join("s.txt"), b"s").unwrap();
        let secret = root.join("secreta");
        (root, secret)
    }

    #[test]
    fn subcarpeta_ilegible_queda_como_paso_fallido_y_el_resto_se_planifica() {
        let dir = tempfile::tempdir().unwrap();
        let (root, secret) = unreadable_fixture(dir.path());
        let dest = dir.path().join("dest");
        let reader = FakeDirReader {
            unreadable: Some(secret.clone()),
            broken_listing: None,
            ..Default::default()
        };
        for kind in [OpKind::Copy, OpKind::Move] {
            let plan = plan_with(kind.clone(), &root, &dest, &reader).unwrap();
            let failed: Vec<_> = plan
                .steps
                .iter()
                .filter(|step| step.planned_failure.is_some())
                .collect();
            assert_eq!(failed.len(), 1, "{kind:?}: {:?}", plan.steps);
            assert_eq!(failed[0].from.as_deref(), Some(secret.as_path()));
            assert_eq!(failed[0].to, dest.join("raiz").join("secreta"));
            assert!(failed[0].is_dir);
            assert_eq!(failed[0].bytes, 0);
            // Ni el contenido de la subcarpeta ni un paso normal de carpeta para ella.
            assert!(plan
                .steps
                .iter()
                .all(|step| step.from.as_deref() != Some(secret.join("s.txt").as_path())));
            assert_eq!(
                plan.steps
                    .iter()
                    .filter(|step| step.from.as_deref() == Some(secret.as_path()))
                    .count(),
                1
            );
            assert_eq!(plan.total_files, 2);
            assert_eq!(plan.total_bytes, 3);
            assert!(
                plan.steps
                    .iter()
                    .any(|step| step.from.as_deref()
                        == Some(root.join("mid").join("b.txt").as_path()))
            );
        }
    }

    #[test]
    fn raiz_ilegible_sigue_abortando_el_plan() {
        let dir = tempfile::tempdir().unwrap();
        let (root, _) = unreadable_fixture(dir.path());
        let reader = FakeDirReader {
            unreadable: Some(root.clone()),
            broken_listing: None,
            ..Default::default()
        };
        for kind in [OpKind::Copy, OpKind::Move] {
            assert_eq!(
                plan_with(kind, &root, &dir.path().join("dest"), &reader),
                Err(PlanError::SourceUnreadable(root.clone()))
            );
        }
        let missing = dir.path().join("no-existe");
        assert_eq!(
            plan_with(
                OpKind::Move,
                &missing,
                &dir.path().join("dest"),
                &FakeDirReader {
                    unreadable: None,
                    broken_listing: None,
                    ..Default::default()
                },
            ),
            Err(PlanError::SourceUnreadable(missing))
        );
    }

    #[test]
    fn enumeracion_cortada_reporta_la_carpeta_y_no_inventa_el_resto() {
        let dir = tempfile::tempdir().unwrap();
        let (root, _) = unreadable_fixture(dir.path());
        let mid = root.join("mid");
        fs::write(mid.join("c.txt"), b"ccc").unwrap();
        let reader = FakeDirReader {
            broken_listing: Some(mid.clone()),
            ..Default::default()
        };
        for kind in [OpKind::Copy, OpKind::Move] {
            let plan = plan_with(kind.clone(), &root, &dir.path().join("dest"), &reader).unwrap();
            // Un solo paso para la carpeta cortada, y es el fallido: el resumen no puede
            // mostrarla a la vez como hecha y como fallida.
            let mid_steps: Vec<_> = plan
                .steps
                .iter()
                .filter(|step| step.from.as_deref() == Some(mid.as_path()))
                .collect();
            assert_eq!(mid_steps.len(), 1, "{kind:?}: {:?}", plan.steps);
            assert!(mid_steps[0].is_dir && mid_steps[0].planned_failure.is_some());
            // El motivo de una carpeta cortada es estructurado: la UI le antepone su contexto.
            let reason = mid_steps[0].planned_failure.as_deref().unwrap();
            assert!(
                crate::ops::parse_unreadable_folder(reason).is_some(),
                "{kind:?}: {reason}"
            );
            assert_eq!(
                plan.steps
                    .iter()
                    .filter(|step| step.planned_failure.is_some())
                    .count(),
                1
            );
            let planned = |path: PathBuf| {
                plan.steps
                    .iter()
                    .any(|step| step.planned_failure.is_none() && step.from == Some(path.clone()))
            };
            assert!(planned(mid.join("b.txt")), "lo enumerado antes del fallo");
            assert!(
                !planned(mid.join("c.txt")),
                "lo posterior al fallo no se planifica"
            );
            assert!(planned(root.join("secreta").join("s.txt")));
            assert!(planned(root.clone()), "la raíz sí se enumeró completa");
        }
    }

    #[test]
    fn hijo_que_desaparece_antes_del_stat_no_deja_paso() {
        let dir = tempfile::tempdir().unwrap();
        let (root, _) = unreadable_fixture(dir.path());
        let vanished = root.join("mid").join("temporal.tmp");
        let reader = FakeDirReader {
            vanished_entry: Some(vanished.clone()),
            ..Default::default()
        };
        for kind in [OpKind::Copy, OpKind::Move] {
            let plan = plan_with(kind.clone(), &root, &dir.path().join("dest"), &reader).unwrap();
            assert!(
                plan.steps
                    .iter()
                    .all(|step| step.from.as_deref() != Some(vanished.as_path())
                        && step.planned_failure.is_none()),
                "{kind:?}: {:?}",
                plan.steps
            );
            assert_eq!(plan.total_files, 3);
        }
    }

    #[test]
    fn paso_fallido_planificado_viaja_en_el_journal_y_los_viejos_lo_leen_como_none() {
        let failed = OpStep {
            from: Some(PathBuf::from("origen")),
            to: PathBuf::from("destino"),
            bytes: 0,
            is_dir: true,
            planned_failure: Some("acceso denegado".into()),
        };
        let json = serde_json::to_string(&failed).unwrap();
        assert_eq!(serde_json::from_str::<OpStep>(&json).unwrap(), failed);
        let normal = OpStep {
            planned_failure: None,
            ..failed
        };
        assert!(!serde_json::to_string(&normal)
            .unwrap()
            .contains("planned_failure"));
        let previous = r#"{"from":"a","to":"b","bytes":1,"is_dir":false}"#;
        assert_eq!(
            serde_json::from_str::<OpStep>(previous)
                .unwrap()
                .planned_failure,
            None
        );
    }

    fn req(kind: OpKind, sources: Vec<PathBuf>, dest: Option<PathBuf>) -> OpRequest {
        OpRequest {
            kind,
            sources,
            dest_dir: dest,
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        }
    }

    #[test]
    fn error_de_entrada_read_dir_reporta_la_carpeta_y_no_se_omite() {
        let directory = Path::new("/fixture/inaccesible");
        let entry: std::io::Result<()> =
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));

        assert_eq!(
            map_directory_entry(entry, directory),
            Err(PlanError::SourceUnreadable(directory.to_path_buf()))
        );
    }

    #[test]
    fn copy_archivo_simple_un_paso_con_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"hola").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let plan = plan(&req(OpKind::Copy, vec![src.clone()], Some(dest.clone()))).unwrap();
        assert_eq!(plan.total_files, 1);
        assert_eq!(plan.total_bytes, 4);
        assert_eq!(plan.steps[0].to, dest.join("a.txt"));
        assert_eq!(plan.steps[0].bytes, 4);
        assert!(!plan.steps[0].is_dir);
    }

    #[test]
    fn duplicate_crea_nombre_unico_y_reserva_colisiones_del_lote() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("informe.txt");
        let second = dir.path().join("resumen.txt");
        fs::write(&first, b"uno").unwrap();
        fs::write(&second, b"dos").unwrap();
        fs::write(dir.path().join("informe - copia.txt"), b"previo").unwrap();

        let plan = plan(&req(
            OpKind::Duplicate,
            vec![first.clone(), first, second],
            None,
        ))
        .unwrap();

        assert_eq!(plan.total_files, 3);
        assert_eq!(plan.total_bytes, 9);
        assert_eq!(plan.steps[0].to, dir.path().join("informe - copia (2).txt"));
        assert_eq!(plan.steps[1].to, dir.path().join("informe - copia (3).txt"));
        assert_eq!(plan.steps[2].to, dir.path().join("resumen - copia.txt"));
        assert!(plan
            .steps
            .iter()
            .all(|step| step.from.as_ref() != Some(&step.to)));
    }

    #[cfg(unix)]
    #[test]
    fn duplicate_conserva_bytes_no_utf8_y_resuelve_colisiones() {
        use std::os::unix::ffi::OsStringExt;

        let dir = tempfile::tempdir().unwrap();
        let src = dir
            .path()
            .join(std::ffi::OsString::from_vec(b"archivo-\xff.txt".to_vec()));
        fs::write(&src, b"fixture").unwrap();
        let occupied = dir.path().join(std::ffi::OsString::from_vec(
            b"archivo-\xff - copia.txt".to_vec(),
        ));
        fs::write(&occupied, b"existing").unwrap();

        let plan = plan(&req(OpKind::Duplicate, vec![src.clone()], None)).unwrap();
        let expected = dir.path().join(std::ffi::OsString::from_vec(
            b"archivo-\xff - copia (2).txt".to_vec(),
        ));

        assert_eq!(plan.steps.len(), 1);
        assert_eq!(plan.steps[0].from, Some(src));
        assert_eq!(plan.steps[0].to, expected);
    }

    #[test]
    fn duplicate_carpeta_expande_el_arbol_en_la_misma_carpeta() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("proyecto");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("nota.txt"), b"hola").unwrap();

        let plan = plan(&req(OpKind::Duplicate, vec![source], None)).unwrap();

        assert_eq!(plan.total_files, 1);
        assert!(plan
            .steps
            .iter()
            .any(|step| step.is_dir && step.to == dir.path().join("proyecto - copia")));
        assert!(plan
            .steps
            .iter()
            .any(|step| step.to == dir.path().join("proyecto - copia").join("nota.txt")));
    }

    #[test]
    fn delete_expande_en_postorden_y_cuenta_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("arbol");
        let sub = root.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let a = root.join("a.txt");
        let b = sub.join("b.txt");
        fs::write(&a, b"12").unwrap();
        fs::write(&b, b"345").unwrap();

        let plan = plan(&req(
            OpKind::Delete { to_trash: false },
            vec![root.clone()],
            None,
        ))
        .unwrap();
        assert_eq!(plan.total_files, 4);
        assert_eq!(plan.total_bytes, 5);
        assert_eq!(plan.steps.len(), 4);
        assert_eq!(plan.steps.last().map(|s| &s.to), Some(&root));
        let sub_pos = plan.steps.iter().position(|s| s.to == sub).unwrap();
        let b_pos = plan.steps.iter().position(|s| s.to == b).unwrap();
        assert!(
            b_pos < sub_pos,
            "el contenido debe borrarse antes que su carpeta"
        );
    }

    #[test]
    fn delete_no_sigue_symlink_de_directorio() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("conservar.txt"), b"x").unwrap();
        let link = dir.path().join("link");
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&target, &link).is_err() {
            // Windows puede exigir Developer Mode o privilegio de creación de symlinks.
            return;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let plan = plan(&req(
            OpKind::Delete { to_trash: false },
            vec![link.clone()],
            None,
        ))
        .unwrap();
        assert_eq!(plan.steps.len(), 1);
        assert_eq!(plan.steps[0].to, link);
        assert!(!plan.steps[0].is_dir);
    }

    #[test]
    fn plan_copy_no_recorre_junction_anidado() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().join("T");
        fs::create_dir(&t).unwrap();
        fs::write(t.join("f.txt"), b"x").unwrap();
        let a = dir.path().join("A");
        fs::create_dir(&a).unwrap();
        let j = a.join("j");
        if !super::super::make_junction(&j, &t) {
            return;
        }
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let plan = plan(&req(OpKind::Copy, vec![a.clone()], Some(dest))).unwrap();
        let paso_j = plan
            .steps
            .iter()
            .find(|s| s.from.as_deref() == Some(j.as_path()))
            .expect("paso para el enlace");
        assert!(!paso_j.is_dir);
        assert!(plan.steps.iter().all(|s| {
            s.from
                .as_deref()
                .map(|f| !f.starts_with(&t) && !f.starts_with(&j) || f == j)
                .unwrap_or(true)
        }));
    }

    #[test]
    fn plan_copy_sigue_origen_enlace_seleccionado() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().join("T");
        fs::create_dir(&t).unwrap();
        fs::write(t.join("f.txt"), b"x").unwrap();
        let j = dir.path().join("j");
        if !super::super::make_junction(&j, &t) {
            return;
        }
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let plan = plan(&req(OpKind::Copy, vec![j.clone()], Some(dest))).unwrap();
        assert!(
            plan.steps
                .iter()
                .any(|s| s.from.as_deref() == Some(j.join("f.txt").as_path())),
            "{:?}",
            plan.steps
        );
    }

    #[test]
    fn copy_carpeta_recursiva_expande_pasos() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("carpeta");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("a.txt"), b"aa").unwrap();
        fs::create_dir(src.join("sub")).unwrap();
        fs::write(src.join("sub/b.txt"), b"bbb").unwrap();
        let dest = dir.path().join("dst");
        fs::create_dir(&dest).unwrap();
        let plan = plan(&req(OpKind::Copy, vec![src], Some(dest))).unwrap();
        assert_eq!(plan.total_bytes, 5);
        assert_eq!(plan.total_files, 2);
        assert!(plan.steps.iter().any(|s| s.is_dir));
    }

    #[test]
    fn copy_carpeta_dentro_de_si_misma_es_error() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("carpeta");
        fs::create_dir(&src).unwrap();
        let dest = src.join("sub");
        fs::create_dir(&dest).unwrap();
        let e = plan(&req(OpKind::Copy, vec![src], Some(dest))).unwrap_err();
        assert_eq!(e, PlanError::DestInsideSource);
    }

    #[test]
    fn copy_enlace_carpeta_seleccionado_dentro_de_si_mismo_es_error() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().join("T");
        fs::create_dir(&t).unwrap();
        let j = dir.path().join("j");
        if !super::super::make_junction(&j, &t) {
            return;
        }
        let dest = j.join("sub");
        fs::create_dir(&dest).unwrap();
        let e = plan(&req(OpKind::Copy, vec![j], Some(dest))).unwrap_err();
        assert_eq!(e, PlanError::DestInsideSource);
    }

    #[test]
    fn copy_carpeta_a_su_propio_lugar_no_genera_pasos() {
        // Copiar/mover una carpeta a SU PROPIO directorio padre (`dest.join(name) == src`) es un
        // no-op para ese origen: no debe producir pasos `from == to` raros. El plan queda vacío.
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("carpeta");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("a.txt"), b"datos").unwrap();
        // dest == padre del origen.
        let dest = dir.path().to_path_buf();
        let plan = plan(&req(OpKind::Copy, vec![src], Some(dest))).unwrap();
        assert!(
            plan.steps.is_empty(),
            "copiar a su propio lugar no genera pasos"
        );
        assert_eq!(plan.total_files, 0);
        assert_eq!(plan.total_bytes, 0);
    }

    #[test]
    fn copy_a_su_propio_lugar_no_descarta_los_otros_origenes() {
        // Si un origen es no-op (a su propio lugar) pero hay OTRO origen que vive en otra carpeta,
        // el plan sigue expandiendo el otro. dest = padre del primer origen (lo hace no-op), pero
        // el segundo origen está en una subcarpeta distinta, así que SÍ se copia.
        let dir = tempfile::tempdir().unwrap();
        // mismo/ se "copia" a su propio padre (dir) → no-op.
        let same = dir.path().join("mismo");
        fs::create_dir(&same).unwrap();
        fs::write(same.join("a.txt"), b"aa").unwrap();
        // otro.txt vive en una subcarpeta `fuente/`, no en `dir`, así que copiarlo a `dir` SÍ es real.
        let fuente = dir.path().join("fuente");
        fs::create_dir(&fuente).unwrap();
        let otro = fuente.join("otro.txt");
        fs::write(&otro, b"bbb").unwrap();
        let dest = dir.path().to_path_buf();
        let plan = plan(&req(OpKind::Copy, vec![same, otro], Some(dest.clone()))).unwrap();
        // Solo el archivo "otro.txt" produjo un paso.
        assert_eq!(plan.total_files, 1);
        assert_eq!(plan.total_bytes, 3);
        assert!(plan.steps.iter().any(|s| s.to == dest.join("otro.txt")));
    }

    #[test]
    fn rename_nombre_invalido_es_error() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"x").unwrap();
        let r = req(
            OpKind::Rename {
                new_name: "a/b.txt".into(),
            },
            vec![src],
            None,
        );
        let e = plan(&r).unwrap_err();
        assert!(matches!(e, PlanError::InvalidName(_)));
    }

    #[test]
    fn batch_rename_ordena_por_dependencia_y_detecta_ciclo() {
        let dir = tempfile::tempdir().unwrap();
        let f1 = dir.path().join("foto1.jpg");
        let f2 = dir.path().join("foto2.jpg");
        fs::write(&f1, b"1").unwrap();
        fs::write(&f2, b"2").unwrap();

        // Shift foto1→foto2, foto2→foto3: el paso de foto2 debe ir PRIMERO.
        let r = req(
            OpKind::BatchRename {
                new_names: vec!["foto2.jpg".into(), "foto3.jpg".into()],
            },
            vec![f1.clone(), f2.clone()],
            None,
        );
        let p = plan(&r).unwrap();
        assert_eq!(p.steps.len(), 2);
        assert_eq!(p.steps[0].from, Some(f2.clone()));
        assert_eq!(p.steps[0].to, dir.path().join("foto3.jpg"));
        assert_eq!(p.steps[1].from, Some(f1.clone()));
        assert_eq!(p.steps[1].to, dir.path().join("foto2.jpg"));

        // Swap foto1↔foto2 (ciclo): error de plan.
        let r = req(
            OpKind::BatchRename {
                new_names: vec!["foto2.jpg".into(), "foto1.jpg".into()],
            },
            vec![f1, f2],
            None,
        );
        assert!(matches!(plan(&r), Err(PlanError::InvalidName(_))));
    }

    #[test]
    fn batch_rename_un_nombre_liberado_lo_toma_un_solo_archivo() {
        // `b` queda libre cuando pasa a `c`, pero lo quieren `a` y `d`: el lote no es aplicable.
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        for name in ["a", "b", "d"] {
            std::fs::write(at(name), name).unwrap();
        }
        let req = crate::ops::batch_rename(
            vec![at("a"), at("b"), at("d")],
            vec!["b".into(), "c".into(), "b".into()],
        );
        assert!(matches!(plan(&req), Err(PlanError::InvalidName(name)) if name == "b"));
    }

    #[test]
    fn batch_rename_valida_nombres_y_cantidad() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        fs::write(&f, b"x").unwrap();
        let r = req(
            OpKind::BatchRename {
                new_names: vec!["a/b.txt".into()],
            },
            vec![f.clone()],
            None,
        );
        assert!(matches!(plan(&r), Err(PlanError::InvalidName(_))));
        let r = req(OpKind::BatchRename { new_names: vec![] }, vec![f], None);
        assert!(matches!(plan(&r), Err(PlanError::MissingDest)));
    }

    #[test]
    fn batch_rename_reserva_destinos_por_ruta_completa() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        let b = root.path().join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        let first = a.join("first.txt");
        let second = a.join("second.txt");
        let third = b.join("third.txt");
        for path in [&first, &second, &third] {
            fs::write(path, b"x").unwrap();
        }
        let same_parent = req(
            OpKind::BatchRename {
                new_names: vec!["igual.txt".into(), "igual.txt".into()],
            },
            vec![first.clone(), second],
            None,
        );
        assert!(matches!(plan(&same_parent), Err(PlanError::InvalidName(_))));
        let different_parents = req(
            OpKind::BatchRename {
                new_names: vec!["igual.txt".into(), "igual.txt".into()],
            },
            vec![first, third],
            None,
        );
        assert_eq!(plan(&different_parents).unwrap().steps.len(), 2);
    }

    #[test]
    fn create_dir_anidada_arma_la_ruta_completa() {
        // Un nombre con separadores produce UN paso cuyo destino es la jerarquía completa
        // colgando de `dest` (el motor lo crea con create_dir_all).
        let dest = PathBuf::from("C:/work");
        let r = req(
            OpKind::CreateDir {
                name: "a\\b\\c".into(),
            },
            vec![],
            Some(dest.clone()),
        );
        let p = plan(&r).unwrap();
        assert_eq!(p.steps.len(), 1);
        assert!(p.steps[0].is_dir);
        assert_eq!(p.steps[0].from, None);
        assert_eq!(p.steps[0].to, dest.join("a").join("b").join("c"));
    }

    #[test]
    fn create_dir_con_barra_normal_tambien() {
        // El separador `/` se trata igual que `\`.
        let dest = PathBuf::from("C:/work");
        let r = req(
            OpKind::CreateDir { name: "a/b".into() },
            vec![],
            Some(dest.clone()),
        );
        let p = plan(&r).unwrap();
        assert_eq!(p.steps[0].to, dest.join("a").join("b"));
    }

    #[test]
    fn create_dir_rechaza_traversal_y_absoluta() {
        // SEGURIDAD: una carpeta nueva siempre se crea DENTRO del destino; `..` y rutas
        // absolutas se rechazan en el plan (no se puede escapar de la carpeta destino).
        let dest = PathBuf::from("C:/work");
        for bad in ["a\\..\\b", "..\\fuera", "\\abs", "a\\\\b", "a\\b:c"] {
            let r = req(
                OpKind::CreateDir { name: bad.into() },
                vec![],
                Some(dest.clone()),
            );
            assert!(
                matches!(plan(&r), Err(PlanError::InvalidName(_))),
                "{bad} debería rechazarse en el plan"
            );
        }
    }

    #[test]
    fn create_file_anidado_arma_la_ruta_completa() {
        let dest = PathBuf::from("C:/work");
        let r = req(
            OpKind::CreateFile {
                name: "sub\\nota.txt".into(),
                content: Default::default(),
            },
            vec![],
            Some(dest.clone()),
        );
        let p = plan(&r).unwrap();
        assert_eq!(p.steps.len(), 1);
        assert!(!p.steps[0].is_dir);
        assert_eq!(p.total_files, 1);
        assert_eq!(p.steps[0].to, dest.join("sub").join("nota.txt"));
    }

    #[test]
    fn copy_sin_dest_es_error() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"x").unwrap();
        let e = plan(&req(OpKind::Copy, vec![src], None)).unwrap_err();
        assert_eq!(e, PlanError::MissingDest);
    }

    #[cfg(unix)]
    #[test]
    fn copy_entre_directorios_que_solo_difieren_en_case_es_valido_en_unix() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("A");
        let dest = dir.path().join("a");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dest).unwrap();
        fs::write(src.join("contenido.txt"), b"fixture").unwrap();

        let plan = plan(&req(OpKind::Copy, vec![src.clone()], Some(dest.clone())))
            .expect("Unix distingue los directorios A y a");

        assert_eq!(plan.steps.len(), 1);
        assert_eq!(
            plan.steps[0].from.as_deref(),
            Some(src.join("contenido.txt").as_path())
        );
        assert_eq!(plan.steps[0].to, dest.join("A").join("contenido.txt"));
    }

    #[cfg(windows)]
    #[test]
    fn paths_eq_ci_ignora_capitalizacion() {
        // Misma ruta con distinta capitalización → iguales (semántica de Windows).
        assert!(paths_eq_ci(Path::new("D:\\Proj"), Path::new("D:\\proj")));
        assert!(paths_eq_ci(
            Path::new("D:\\Foto\\Backup"),
            Path::new("d:\\foto\\backup")
        ));
        // Rutas realmente distintas → NO iguales.
        assert!(!paths_eq_ci(Path::new("D:\\Proj"), Path::new("D:\\Proj2")));
        // Mismo prefijo textual pero distinto número de componentes → NO iguales.
        assert!(!paths_eq_ci(
            Path::new("D:\\foto"),
            Path::new("D:\\foto\\backup")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn paths_eq_ci_ignora_mayusculas_unicode() {
        assert!(paths_eq_ci(Path::new("D:\\Árbol"), Path::new("D:\\ÁRBOL")));
        assert!(paths_eq_ci(Path::new("D:\\árbol"), Path::new("D:\\ÁRBOL")));
        // NTFS no expande ß a SS.
        assert!(!paths_eq_ci(Path::new("D:\\ß"), Path::new("D:\\SS")));
    }

    #[cfg(windows)]
    #[test]
    fn path_starts_with_ci_contiene_case_insensitive() {
        // Hijo bajo un ancestro con otra capitalización → contenido.
        assert!(path_starts_with_ci(
            Path::new("D:\\foto\\backup"),
            Path::new("D:\\Foto")
        ));
        // Igual a sí mismo (distinta capitalización) → contenido (es igual o dentro).
        assert!(path_starts_with_ci(
            Path::new("D:\\Foto"),
            Path::new("d:\\foto")
        ));
        // No es un prefijo de componentes → NO contenido (evita el falso positivo del
        // `starts_with` textual: `D:\fotos` NO está bajo `D:\foto`).
        assert!(!path_starts_with_ci(
            Path::new("D:\\fotos"),
            Path::new("D:\\foto")
        ));
        // Hermano, no descendiente.
        assert!(!path_starts_with_ci(
            Path::new("D:\\foto\\a"),
            Path::new("D:\\otra")
        ));
    }

    #[cfg(unix)]
    #[test]
    fn paths_eq_ci_en_unix_preserva_case_y_bytes_no_utf8() {
        use std::os::unix::ffi::OsStrExt;

        assert!(paths_eq_ci(
            Path::new("/tmp/archivo"),
            Path::new("/tmp/archivo")
        ));
        assert!(!paths_eq_ci(
            Path::new("/tmp/archivo"),
            Path::new("/tmp/Archivo")
        ));
        assert!(!paths_eq_ci(
            Path::new(std::ffi::OsStr::from_bytes(b"/tmp/name-\xff")),
            Path::new(std::ffi::OsStr::from_bytes(b"/tmp/name-\xfe")),
        ));
    }

    #[cfg(unix)]
    #[test]
    fn path_starts_with_ci_en_unix_respeta_componentes_y_case() {
        assert!(path_starts_with_ci(
            Path::new("/tmp/parent/child"),
            Path::new("/tmp/parent")
        ));
        assert!(path_starts_with_ci(
            Path::new("/tmp/parent"),
            Path::new("/tmp/parent")
        ));
        assert!(!path_starts_with_ci(
            Path::new("/tmp/Parent/child"),
            Path::new("/tmp/parent")
        ));
        assert!(!path_starts_with_ci(
            Path::new("/tmp/parentish"),
            Path::new("/tmp/parent")
        ));
    }
}
