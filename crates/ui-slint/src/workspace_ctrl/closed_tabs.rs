// Naygo — pila de pestañas de archivos cerradas, para «Reabrir pestaña cerrada».
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use naygo_core::workspace::file_pane::{FilePanePersist, FilePaneState};

/// Cuántas pestañas cerradas se recuerdan (las más antiguas se descartan).
pub(crate) const CLOSED_TABS_MAX: usize = 10;

/// Lo necesario para volver a abrir una pestaña igual que estaba: la misma representación que
/// el layout persistido (carpeta, vista, orden, columnas y filtros) y un compañero de grupo
/// donde reapilarla. Solo vive en memoria durante la sesión.
#[derive(Clone, Debug)]
pub(crate) struct ClosedTab {
    pub state: FilePanePersist,
    /// Otro miembro del grupo de pestañas al que pertenecía (si sigue existiendo, se reapila ahí).
    pub sibling: Option<PaneId>,
}

impl WorkspaceCtrl {
    /// Anota en la pila los paneles de archivos que están a punto de cerrarse y que eran
    /// pestañas de un grupo. Se llama ANTES de quitarlos del layout. Sin I/O.
    pub(super) fn remember_closed_tabs(&mut self, targets: &[PaneId]) {
        for &target in targets {
            let Some(files) = self.ws.pane(target).and_then(|p| p.files.as_ref()) else {
                continue;
            };
            let Some((members, _)) = self.ws.layout.tab_group_of(target) else {
                continue;
            };
            let sibling = members
                .into_iter()
                .find(|m| *m != target && !targets.contains(m));
            self.closed_tabs.push(ClosedTab {
                state: files.to_persist(),
                sibling,
            });
        }
        let excess = self.closed_tabs.len().saturating_sub(CLOSED_TABS_MAX);
        self.closed_tabs.drain(..excess);
    }

    /// `true` si hay alguna pestaña cerrada que reabrir (habilita el menú de la pestaña).
    pub fn can_reopen_closed_tab(&self) -> bool {
        !self.closed_tabs.is_empty()
    }

    /// Reabre la última pestaña cerrada (orden LIFO). Vuelve a apilarse con su compañero de
    /// grupo si este sigue en el layout; si no, sobre el panel activo. La ruta se lista en un
    /// worker como cualquier navegación: si ya no existe se ve el aviso normal de carpeta caída.
    /// Devuelve `true` si reabrió algo.
    pub fn reopen_closed_tab(&mut self) -> bool {
        let Some(tab) = self.closed_tabs.pop() else {
            return false;
        };
        let layout_ids = self.ws.layout.pane_ids();
        let anchor = tab
            .sibling
            .filter(|s| layout_ids.contains(s))
            .or_else(|| self.ws.active_id().filter(|a| layout_ids.contains(a)))
            .or_else(|| layout_ids.first().copied());
        let Some(anchor) = anchor else {
            return false;
        };
        self.maximized_pane = None;
        let dir = tab.state.current_dir.clone();
        let id = self.ws.add_pane(PanePurpose::Files, dir.clone());
        if let Some(node) = self.ws.pane_mut(id) {
            node.files = Some(FilePaneState::from_persist(tab.state));
        }
        self.ws.layout.stack_onto(anchor, id);
        self.set_active(id);
        self.start_listing(id, dir);
        true
    }
}
