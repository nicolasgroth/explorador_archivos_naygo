// Naygo — workers para enumerar unidades y expulsar dispositivos sin bloquear la UI.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::{EjectCompletion, EjectOutcome, WorkspaceCtrl};
use crate::drive_tip::DriveDetails;
use naygo_core::icon_kind::DriveKind;
use naygo_core::tree::DirTree;
use naygo_core::workspace::PaneId;
use naygo_platform::dir_watch::Waker;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

/// Lecturas simultáneas. En Windows alcanza para todas las letras; en Linux los montajes pueden ser
/// decenas.
const MAX_DETAILS_IN_FLIGHT: usize = if cfg!(target_os = "linux") { 8 } else { 26 };

/// Datos de cada unidad (espacio, etiqueta, sistema de archivos). Un worker por unidad: una de
/// red que no responde no atrasa a las demás. Nunca hay más de una lectura en vuelo por unidad.
pub(super) struct DetailsCache {
    known: HashMap<PathBuf, DriveDetails>,
    pending: HashSet<PathBuf>,
    /// Por leer: sin cupo, o pedidas de nuevo mientras se leían (para no quedar con el dato viejo).
    queued: HashSet<PathBuf>,
    due: bool,
    read_at: Option<Instant>,
    sender: Sender<(PathBuf, DriveDetails)>,
    results: Receiver<(PathBuf, DriveDetails)>,
}

impl Default for DetailsCache {
    fn default() -> Self {
        let (sender, results) = mpsc::channel();
        Self {
            known: HashMap::new(),
            pending: HashSet::new(),
            queued: HashSet::new(),
            due: false,
            read_at: None,
            sender,
            results,
        }
    }
}

impl DetailsCache {
    pub(super) fn get(&self, root: &Path) -> Option<&DriveDetails> {
        self.known.get(root)
    }

    /// Lanza lo que está en cola y cabe en el cupo.
    fn start_queued(&mut self, waker: &Waker) {
        let free = MAX_DETAILS_IN_FLIGHT.saturating_sub(self.pending.len());
        let ready: Vec<PathBuf> = self
            .queued
            .difference(&self.pending)
            .take(free)
            .cloned()
            .collect();
        for root in ready {
            self.queued.remove(&root);
            self.pending.insert(root.clone());
            let (sender, waker) = (self.sender.clone(), waker.clone());
            std::thread::spawn(move || {
                let details = DriveDetails::read(&root);
                let _ = sender.send((root, details));
                waker();
            });
        }
    }
}

impl WorkspaceCtrl {
    /// Pide un snapshot de dispositivos. Si ya hay uno en curso, coalesce el evento y ejecuta
    /// una sola enumeración adicional al completar el worker actual.
    pub fn request_drive_refresh(&mut self, waker: Waker) {
        if self.drive_refresh_rx.is_some() {
            self.drive_refresh_pending = true;
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.drive_refresh_rx = Some(rx);
        std::thread::spawn(move || {
            let drives = naygo_platform::drives::drives();
            let _ = tx.send(drives);
            waker();
        });
    }

    /// Aplica resultados ya completados, sin esperar al worker. `true` significa que la toolbar
    /// y los árboles deben repintarse.
    pub fn pump_drive_refresh(&mut self, waker: Waker) -> bool {
        let result = match self.drive_refresh_rx.as_ref() {
            Some(rx) => match rx.try_recv() {
                Ok(drives) => Some(Some(drives)),
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Some(None),
            },
            None => return false,
        };
        self.drive_refresh_rx = None;
        let mut changed = false;
        match result {
            Some(Some(drives)) => {
                self.drive_details.due = true;
                // Una respuesta vacía puede ser un error transitorio de Win32; nunca borra un
                // snapshot que ya permitía navegar y validar expulsiones de forma segura.
                if !drives.is_empty() && drives != self.drive_snapshot {
                    self.drive_snapshot = drives;
                    let roots = self.drive_roots();
                    for tree in self.trees.values_mut() {
                        tree.replace_drives(&roots);
                    }
                    changed = true;
                }
            }
            Some(None) => {
                crate::logging::log_line("worker de enumeración de unidades desconectado")
            }
            None => {}
        }
        if self.drive_refresh_pending {
            self.drive_refresh_pending = false;
            self.request_drive_refresh(waker);
        }
        changed
    }

    /// Pide releer los datos de las unidades si los últimos tienen más de `max_age`. No lee nada:
    /// el próximo tick lanza los workers.
    pub fn refresh_drive_details(&mut self, max_age: Duration) {
        let details = &mut self.drive_details;
        details.due |= details.read_at.map_or(true, |at| at.elapsed() >= max_age);
    }

    /// Recoge los datos leídos y lanza las lecturas pedidas. `true` si algún dato cambió.
    pub fn pump_drive_details(&mut self, waker: Waker) -> bool {
        let mut changed = false;
        while let Ok((root, details)) = self.drive_details.results.try_recv() {
            self.drive_details.pending.remove(&root);
            // El pie de los paneles muestra el mismo dato: se actualiza de paso.
            if let (Some(shown), Some(usage)) =
                (self.footer_disk_cache.get_mut(&root), details.usage)
            {
                *shown = usage;
            }
            if self.drive_details.known.get(&root) != Some(&details) {
                self.drive_details.known.insert(root, details);
                changed = true;
            }
        }
        // Mientras se expulsa una unidad no se abre ninguna: una lectura la dejaría «en uso».
        if self.eject_rx.is_some() {
            return changed;
        }
        if std::mem::take(&mut self.drive_details.due) {
            self.drive_details.read_at = Some(Instant::now());
            let roots: Vec<PathBuf> = self.drive_snapshot.iter().map(|d| d.path.clone()).collect();
            self.drive_details
                .known
                .retain(|root, _| roots.contains(root));
            self.drive_details.queued = roots.into_iter().collect();
        }
        self.drive_details.start_queued(&waker);
        changed
    }

    /// Cupo de listado (local o remoto) para `path`. Clasifica con la tabla de unidades que ya
    /// trajo el worker de enumeración: ninguna syscall en el hilo de UI. Mientras esa tabla no
    /// llega (arranque), las letras cuentan como remotas; un listado pendiente se reclasifica en
    /// cada reintento, así que pasa al cupo local en cuanto la tabla está disponible.
    pub(crate) fn listing_admission_for(
        &self,
        path: &std::path::Path,
    ) -> &naygo_core::listing::ListingAdmission {
        self.listing_admissions.for_path(
            path,
            &naygo_platform::drives::DriveTableLocality(&self.drive_snapshot),
        )
    }

    pub fn drive_roots(&self) -> Vec<(PathBuf, String, DriveKind)> {
        self.drive_snapshot
            .iter()
            .map(|drive| (drive.path.clone(), drive.label.clone(), drive.kind))
            .collect()
    }

    /// Construye raíces conocidas con el snapshot disponible; llamadas posteriores actualizan
    /// las unidades cuando responda el worker, preservando expansión y selección.
    pub fn build_tree(&self) -> DirTree {
        let folders: Vec<(PathBuf, String, String)> =
            naygo_platform::known_folders::known_folders()
                .into_iter()
                .map(|folder| (folder.path, folder.name, folder.icon.tree_tag().to_string()))
                .collect();
        DirTree::from_folders_and_drives(&folders, &self.drive_roots())
    }

    /// Revalida la raíz con una enumeración reciente y ejecuta el eject completo en worker. La
    /// comprobación no usa el snapshot de UI: una letra que se haya reasignado tras abrir el modal
    /// jamás debe validar contra la unidad anterior.
    pub fn start_eject_drive(&mut self, root: PathBuf, panes: Vec<PaneId>, waker: Waker) -> bool {
        if self.eject_rx.is_some() {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        self.eject_rx = Some(rx);
        std::thread::spawn(move || {
            let removable = root_is_removable(&root, &naygo_platform::drives::drives());
            let outcome = if removable {
                match naygo_platform::eject::eject_drive(&root) {
                    Ok(()) => EjectOutcome::Ok,
                    Err(naygo_platform::eject::EjectError::InUse) => EjectOutcome::InUse,
                    Err(error) => EjectOutcome::Failed(error.to_string()),
                }
            } else {
                EjectOutcome::Failed("not a removable drive".into())
            };
            let _ = tx.send(EjectCompletion {
                root,
                panes,
                outcome,
            });
            waker();
        });
        true
    }

    pub fn pump_eject_drive(&mut self) -> Option<EjectCompletion> {
        let rx = self.eject_rx.as_ref()?;
        match rx.try_recv() {
            Ok(completion) => {
                self.eject_rx = None;
                Some(completion)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.eject_rx = None;
                crate::logging::log_line("worker de expulsión desconectado");
                None
            }
        }
    }
}

fn root_is_removable(root: &std::path::Path, drives: &[naygo_platform::drives::DriveInfo]) -> bool {
    drives
        .iter()
        .any(|drive| drive.path == root && drive.kind == DriveKind::Removable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(path: &str, kind: DriveKind) -> naygo_platform::drives::DriveInfo {
        naygo_platform::drives::DriveInfo {
            path: PathBuf::from(path),
            label: path.into(),
            kind,
        }
    }

    #[test]
    fn eject_solo_acepta_raiz_removible_en_snapshot_fresco() {
        let drives = [
            drive("C:\\", DriveKind::Fixed),
            drive("E:\\", DriveKind::Removable),
            drive("Z:\\", DriveKind::Network),
        ];

        assert!(root_is_removable(std::path::Path::new("E:\\"), &drives));
        assert!(!root_is_removable(std::path::Path::new("C:\\"), &drives));
        assert!(!root_is_removable(std::path::Path::new("Z:\\"), &drives));
        assert!(!root_is_removable(std::path::Path::new("F:\\"), &drives));
        assert!(!root_is_removable(
            std::path::Path::new("E:\\folder"),
            &drives
        ));
    }
}
