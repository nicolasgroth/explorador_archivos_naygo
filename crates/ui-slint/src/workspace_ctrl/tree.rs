// Naygo — WorkspaceCtrl: panel árbol de carpetas.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use std::time::Instant;

impl WorkspaceCtrl {
    /// Filas del árbol del panel `id` (aplanadas con sangría). Vacío si el panel no tiene
    /// árbol (no es un Tree). El uso de disco sale de lo que ya leyó el worker: esto corre en
    /// cada repintado y una unidad de red caída congelaría la ventana si se consultara aquí.
    pub fn tree_rows(&mut self, id: PaneId) -> Vec<TreeRow> {
        // Préstamos disjuntos: `trees` (lectura del árbol) e `icons` (mutable para cachear).
        let WorkspaceCtrl {
            trees,
            icons,
            drive_details,
            config,
            ..
        } = self;
        let disk = |root: &Path| drive_details.get(root).and_then(|details| details.usage);
        let template = config.t("disk.usage");
        match trees.get(&id) {
            Some(t) => tree_rows(t, &disk, &template, &mut |key| icons.get(key)),
            None => Vec::new(),
        }
    }

    /// Índice de la carpeta activa dentro de las filas visibles. La UI lo consume para revelar
    /// el destino tras activar un panel Files; no expande ni hace I/O.
    pub fn tree_reveal_row(&self, id: PaneId) -> i32 {
        self.trees
            .get(&id)
            .and_then(|tree| {
                let active = tree.active_path.as_ref()?;
                tree.flat_paths().iter().position(|path| path == active)
            })
            .map(|row| row as i32)
            .unwrap_or(-1)
    }

    /// Clave de revelación que acompaña al índice. La UI necesita ambas: el índice posiciona el
    /// viewport y la ruta asegura una señal nueva aun si dos carpetas comparten ese índice.
    pub fn tree_reveal_key(&self, id: PaneId) -> String {
        self.trees
            .get(&id)
            .and_then(|tree| tree.active_path.as_ref())
            .map(|path| path.display().to_string())
            .unwrap_or_default()
    }

    // --- Acciones de los paneles especiales ---

    /// Navega el panel Files activo a `dir` (desde favoritos/recientes/árbol) y arranca su
    /// listado. Registra la visita en recientes. Devuelve true si navegó.
    pub fn navigate_active_to(&mut self, dir: PathBuf) -> bool {
        let Some(active_files_id) = self.active_files_id() else {
            return false;
        };
        self.navigate_files_to(active_files_id, dir)
    }

    /// Navega desde un árbol. Los árboles dedicados operan exclusivamente sobre su Files;
    /// los comunes conservan el comportamiento clásico sobre el último Files activo.
    pub fn navigate_tree_to(&mut self, tree: PaneId, dir: PathBuf) -> bool {
        let Some(files) = self.files_for_tree(tree) else {
            return false;
        };
        self.navigate_files_to(files, dir)
    }

    fn files_for_tree(&self, tree: PaneId) -> Option<PaneId> {
        self.ws.linked_files(tree).or(self.last_active_files)
    }

    fn navigate_files_to(&mut self, active_files_id: PaneId, dir: PathBuf) -> bool {
        // F-8: comparación y enlace son estados diferentes. Al relistar se invalidan las marcas,
        // pero un enlace que el usuario activó sigue intentando la misma subruta relativa.
        let linked = self
            .comparison_link_enabled
            .then_some(self.comparison_pair)
            .flatten()
            .and_then(|(left, right)| {
                let peer = if active_files_id == left {
                    right
                } else if active_files_id == right {
                    left
                } else {
                    return None;
                };
                let previous = self
                    .ws
                    .pane(active_files_id)
                    .and_then(|pane| pane.files.as_ref())
                    .map(|files| files.current_dir.clone())?;
                let peer_dir = self
                    .ws
                    .pane(peer)
                    .and_then(|pane| pane.files.as_ref())
                    .map(|files| files.current_dir.clone())?;
                dir.strip_prefix(&previous)
                    .ok()
                    .filter(|relative| !relative.as_os_str().is_empty())
                    .map(|relative| (peer, peer_dir.join(relative)))
            });
        crate::logging::breadcrumb(&format!(
            "navegar panel {} → {}",
            active_files_id.0,
            dir.display()
        ));
        // Navegar cancela la vista profunda del panel (no es pegajosa).
        self.cancel_deep_if_navigating(active_files_id);
        // Navegamos SIEMPRE, sin chequear antes si la carpeta es navegable: ese `read_dir`
        // síncrono en el hilo de UI congelaba la app contra un share de red caído. Si la
        // carpeta no existe/es ilegible (favorito viejo, red caída, ruta tipeada), el listado
        // async reporta el error y el panel muestra el aviso "carpeta no encontrada" IN-PLACE
        // con sus opciones (reintentar/subir/elegir/cerrar). El registro en recientes queda
        // DIFERIDO al resultado del listado (`pending_recents`, lo drena `pump_listings`):
        // solo entra si la carpeta se pudo listar, para no ensuciar la lista con rutas muertas.
        if let Some(f) = self
            .ws
            .pane_mut(active_files_id)
            .and_then(|p| p.files.as_mut())
        {
            f.navigate_to(dir.clone());
        }
        self.start_listing(active_files_id, dir.clone());
        self.pending_recents.insert(active_files_id, dir.clone());
        self.sync_trees_for_files(active_files_id, dir);
        if let Some((peer, peer_dir)) = linked {
            let _ = self.navigate_pane_to(peer, peer_dir);
        }
        true
    }

    /// Resalta `dir` solo en los árboles que corresponden al Files: todos los dedicados
    /// explícitamente a él y los comunes cuando él es el último Files activo.
    pub(super) fn sync_trees_for_files(&mut self, files: PaneId, dir: PathBuf) {
        let ids: Vec<PaneId> = self
            .trees
            .keys()
            .copied()
            .filter(|tree| self.files_for_tree(*tree) == Some(files))
            .collect();
        for id in &ids {
            if let Some(t) = self.trees.get_mut(id) {
                t.set_active(dir.clone());
            }
            // El cursor de teclado y la selección visual deben describir la MISMA carpeta.
            // Sin esto el árbol podía conservar el cursor de una navegación anterior: al volver
            // con flechas/Enter desde un panel Files, el árbol se veía desfasado respecto de la
            // carpeta realmente abierta.
            self.tree_cursor.insert(*id, dir.clone());
            self.reveal_targets.insert(*id, dir.clone());
        }
        self.pump_reveal();
    }

    /// Al reintentar una carpeta ausente, el árbol puede conservar un listado hecho durante
    /// la desconexión. Actualiza el ancestro cacheado más cercano en los árboles que siguen el panel
    /// antes de pedir el reveal habitual. El resto de las ramas sigue usando su caché.
    pub(super) fn retry_trees_for_files(&mut self, files: PaneId, dir: PathBuf) {
        let branches: Vec<_> = self
            .trees
            .iter()
            .filter(|(id, tree)| {
                self.files_for_tree(**id) == Some(files) && tree.node_at(&dir).is_none()
            })
            .filter_map(|(id, tree)| {
                tree.reveal_chain(&dir)
                    .into_iter()
                    .rev()
                    .find(|path| {
                        tree.node_at(path)
                            .is_some_and(|node| node.children.is_some())
                    })
                    .map(|path| (*id, path))
            })
            .collect();
        for (id, path) in branches {
            self.schedule_tree_branch_refresh(id, &path);
        }
        self.pump_tree_refresh();
        self.sync_trees_for_files(files, dir);
    }

    /// Alterna entre árbol común y dedicado. Al enlazar usa el último Files activo, que es
    /// exactamente el panel con el que el usuario venía trabajando antes de tocar el árbol.
    pub fn toggle_tree_link(&mut self, tree: PaneId) -> bool {
        if self.ws.pane(tree).map(|p| p.purpose) != Some(PanePurpose::Tree) {
            return false;
        }
        let target = if self.ws.linked_files(tree).is_some() {
            let _ = self.ws.unlink_tree(tree);
            self.last_active_files
        } else {
            let Some(files) = self
                .last_active_files
                .or_else(|| self.ws.files_panes().first().copied())
            else {
                return false;
            };
            if !self.ws.link_tree(tree, files) {
                return false;
            }
            Some(files)
        };
        if let Some(files) = target {
            if let Some(dir) = self
                .ws
                .pane(files)
                .and_then(|p| p.files.as_ref())
                .map(|f| f.current_dir.clone())
            {
                if let Some(t) = self.trees.get_mut(&tree) {
                    t.set_active(dir.clone());
                }
                self.tree_cursor.insert(tree, dir.clone());
                self.reveal_targets.insert(tree, dir);
                self.pump_reveal();
            }
        }
        true
    }

    pub fn tree_link_label(&self, tree: PaneId) -> String {
        match self.ws.linked_files(tree) {
            Some(files) => format!("↔ {}", self.pane_label(files)),
            None => self.config.t("tree.link.common"),
        }
    }

    /// Avanza el "reveal" de cada árbol: expande el ancestro más profundo del destino que ya
    /// exista como nodo y aún no esté expandido (los hijos de un nodo recién expandido aparecen
    /// cuando su worker termina, y el siguiente tick vuelve a llamar aquí). Cuando el padre del
    /// destino queda expandido (o el destino es una raíz), se limpia el target. Idempotente.
    pub fn pump_reveal(&mut self) {
        let targets: Vec<(PaneId, PathBuf)> = self
            .reveal_targets
            .iter()
            .map(|(id, p)| (*id, p.clone()))
            .collect();
        for (id, target) in targets {
            let Some(tree) = self.trees.get(&id) else {
                self.reveal_targets.remove(&id);
                continue;
            };
            // Cadena de ancestros root..parent(target). Si está vacía, el destino es una raíz
            // (o fuera del árbol): no hay nada que expandir.
            let chain = tree.reveal_chain(&target);
            if chain.is_empty() {
                self.reveal_targets.remove(&id);
                continue;
            }
            // ¿Ya están todos los ancestros expandidos? Entonces el destino ya es visible: listo.
            let all_expanded = chain.iter().all(|p| {
                tree.node_at(p)
                    .map(|n| n.expanded && n.children.is_some())
                    .unwrap_or(false)
            });
            if all_expanded {
                self.reveal_targets.remove(&id);
                continue;
            }
            // Expandir el PRIMER ancestro (de la raíz hacia abajo) que exista pero no esté
            // expandido/cargado. Los más profundos aún no existen como nodo hasta que su padre
            // cargue; el próximo tick los alcanzará.
            let next = chain.iter().find(|p| {
                tree.node_at(p)
                    .map(|n| !n.expanded || n.children.is_none())
                    .unwrap_or(false)
            });
            if let Some(p) = next.cloned() {
                self.tree_expand(id, p);
            } else if !self
                .tree_listings
                .keys()
                .chain(self.pending_tree_listings.iter())
                .any(|(pane, path)| *pane == id && chain.contains(path))
            {
                // Un ancestro que terminó sin ese hijo no podrá revelarlo. El panel de archivos
                // conserva su ruta y estado; el árbol deja de pedir ticks por esa rama.
                self.reveal_targets.remove(&id);
            }
        }
    }

    // --- Árbol: expandir / colapsar / drenar workers ---

    /// Expande la rama `path` del árbol del panel `id`: si ya tiene hijos, solo reabre
    /// (sin re-listar); si no, marca Loading y arranca un worker solo-directorios.
    pub fn tree_expand(&mut self, id: PaneId, path: PathBuf) {
        let key = (id, path.clone());
        if self.tree_listings.contains_key(&key) || self.pending_tree_listings.contains(&key) {
            return;
        }
        let already_loaded = self
            .trees
            .get(&id)
            .and_then(|t| t.node_at(&path))
            .map(|n| n.children.is_some())
            .unwrap_or(false);
        if let Some(t) = self.trees.get_mut(&id) {
            if already_loaded {
                t.expand_loaded(&path);
                return;
            }
            t.begin_loading(&path);
        }
        self.queue_tree_listing(id, path);
    }

    fn queue_tree_listing(&mut self, id: PaneId, path: PathBuf) {
        let key = (id, path.clone());
        if self.tree_listings.contains_key(&key) {
            self.pending_tree_listings.remove(&key);
            return;
        }
        match Listing::try_start(
            path.clone(),
            self.listing_admission_for(&path),
            naygo_core::listing::ListingFilter::DirsOnly,
        ) {
            Ok(listing) => {
                self.pending_tree_listings.remove(&key);
                self.tree_listings.insert(key, listing);
            }
            Err(naygo_core::listing::ListingStartError::Capacity) => {
                self.pending_tree_listings.insert(key);
            }
            Err(naygo_core::listing::ListingStartError::Spawn(error)) => {
                crate::logging::log_line(&format!("no se pudo iniciar listado del árbol: {error}"));
                if let Some(tree) = self.trees.get_mut(&id) {
                    tree.finish_loading(&path, naygo_core::tree::NodeOutcome::Error);
                }
            }
        }
    }

    fn start_pending_tree_listings(&mut self) {
        let mut keys: Vec<_> = self.pending_tree_listings.iter().cloned().collect();
        keys.sort_by(|a, b| a.0 .0.cmp(&b.0 .0).then_with(|| a.1.cmp(&b.1)));
        for (id, path) in keys {
            self.pending_tree_listings.remove(&(id, path.clone()));
            self.queue_tree_listing(id, path);
            // Con dos cupos, una rama remota sin plaza no frena a las locales que siguen.
            if !self.listing_admissions.any_capacity() {
                break;
            }
        }
    }

    /// Colapsa la rama `path` del panel `id`: cancela su worker si está en vuelo.
    pub fn tree_collapse(&mut self, id: PaneId, path: PathBuf) {
        self.pending_tree_listings.remove(&(id, path.clone()));
        // Un colapso explícito cancela también la restauración de sus descendientes.
        if let Some(pending) = self.tree_refresh_pending.get_mut(&id) {
            pending.retain(|p| !p.starts_with(&path));
        }
        self.pending_tree_listings
            .retain(|(pane, pending)| *pane != id || !pending.starts_with(&path));
        if let Some(l) = self.tree_listings.remove(&(id, path.clone())) {
            l.cancel();
        }
        if let Some(t) = self.trees.get_mut(&id) {
            t.collapse(&path);
        }
    }

    /// Alterna expand/collapse de una rama del árbol del panel `id`.
    pub fn tree_toggle(&mut self, id: PaneId, path: PathBuf) {
        let expanded = self
            .trees
            .get(&id)
            .and_then(|t| t.node_at(&path))
            .map(|n| n.expanded)
            .unwrap_or(false);
        if expanded {
            self.tree_collapse(id, path);
        } else {
            self.tree_expand(id, path);
        }
    }

    /// Propaga los flags de visibilidad actuales (de los settings) a TODOS los paneles Files y
    /// re-arma TODOS los árboles. Lo invocan los toggles del menú "ojo".
    ///
    /// Paneles Files: cada `FilePaneState` guarda su propio espejo de los flags y los aplica
    /// DENTRO de `compute_view_indices`, de modo que la VISTA, la selección, el foco y el
    /// teclado compartan el mismo conjunto filtrado. Por eso hay que empujar los flags aquí (no
    /// basta filtrar al pintar). Si la selección/foco quedan fuera de rango al esconder filas,
    /// `set_visibility` los reacomoda.
    ///
    /// Árboles: las subcarpetas se filtran al LISTARSE (en `pump_tree`), pero las ya cargadas
    /// conservan lo que se listó con los flags anteriores. Aquí re-listamos cada rama
    /// actualmente expandida (con hijos cargados): se cancela su worker si quedara alguno, se
    /// vacía y se vuelve a lanzar el listado solo-dirs. El reveal de la carpeta activa se mantiene.
    pub fn refresh_trees_visibility(&mut self) {
        // Empujar los flags a cada panel Files (el árbol filtra aparte en `pump_tree`).
        let vis = self.visibility_flags();
        for pane in self.ws.panes_mut() {
            if let Some(f) = pane.files.as_mut() {
                f.set_visibility(vis);
            }
        }
        let ids: Vec<PaneId> = self.trees.keys().copied().collect();
        for id in ids {
            // Ramas expandidas y ya cargadas (las que muestran hijos): hay que re-listarlas.
            let mut to_reload: Vec<PathBuf> = match self.trees.get(&id) {
                Some(t) => t
                    .expanded_paths()
                    .into_iter()
                    .filter(|p| {
                        t.node_at(p)
                            .map(|n| n.expanded && n.children.is_some())
                            .unwrap_or(false)
                    })
                    .collect(),
                None => continue,
            };
            to_reload.extend(self.tree_refresh_pending.remove(&id).unwrap_or_default());
            self.pending_tree_listings.retain(|(pane, _)| *pane != id);
            to_reload.sort();
            to_reload.dedup();
            to_reload.sort_by_key(|p| p.components().count());
            let jobs: Vec<_> = self
                .tree_listings
                .keys()
                .filter(|(pane, _)| *pane == id)
                .cloned()
                .collect();
            for key in jobs {
                if let Some(job) = self.tree_listings.remove(&key) {
                    job.cancel();
                }
            }
            self.tree_refresh_pending.insert(id, to_reload);
        }
        self.pump_tree_refresh();
    }

    /// Invalidar sólo la rama afectada y conservar sus descendientes expandidos.
    /// También recarga nodos cerrados ya cacheados para no reaparecer con hijos viejos.
    pub(super) fn refresh_tree_directory(&mut self, dir: &std::path::Path) {
        let ids: Vec<_> = self.trees.keys().copied().collect();
        for id in ids {
            self.schedule_tree_branch_refresh(id, dir);
        }
        self.pump_tree_refresh();
    }

    fn schedule_tree_branch_refresh(&mut self, id: PaneId, dir: &Path) {
        let Some(tree) = self.trees.get_mut(&id) else {
            return;
        };
        let Some(node) = tree.node_at_mut(dir) else {
            return;
        };
        if !node.expanded {
            node.children = None;
            return;
        }
        let mut paths: Vec<_> = tree
            .expanded_paths()
            .into_iter()
            .filter(|p| p.starts_with(dir) && tree.node_at(p).is_some_and(|n| n.expanded))
            .collect();
        paths.push(dir.to_path_buf());
        for path in &paths {
            self.pending_tree_listings.remove(&(id, path.clone()));
            if let Some(job) = self.tree_listings.remove(&(id, path.clone())) {
                job.cancel();
            }
        }
        let pending = self.tree_refresh_pending.entry(id).or_default();
        pending.extend(paths);
        pending.sort();
        pending.dedup();
        pending.sort_by_key(|p| p.components().count());
    }

    /// Restaurar de padre a hijo conforme llegan nodos. Recargar todos de golpe borraba
    /// los descendientes al vaciar al padre y sus resultados terminaban sin nodo receptor.
    fn pump_tree_refresh(&mut self) {
        let ids: Vec<_> = self.tree_refresh_pending.keys().copied().collect();
        for id in ids {
            let paths = self.tree_refresh_pending.remove(&id).unwrap_or_default();
            if !self.trees.contains_key(&id) {
                continue;
            }
            let mut waiting = Vec::new();
            for path in paths {
                if self
                    .trees
                    .get(&id)
                    .and_then(|tree| tree.node_at(&path))
                    .is_none()
                {
                    waiting.push(path);
                    continue;
                }
                let key = (id, path.clone());
                if !self.tree_listings.contains_key(&key) {
                    self.trees.get_mut(&id).unwrap().begin_loading(&path);
                    self.queue_tree_listing(id, path);
                }
            }
            // Si ya no hay workers capaces de traer esos nodos, desaparecieron, están
            // ocultos o son inaccesibles. No mantener el timer activo indefinidamente.
            if !waiting.is_empty()
                && (self.tree_listings.keys().any(|(pane, _)| *pane == id)
                    || self
                        .pending_tree_listings
                        .iter()
                        .any(|(pane, _)| *pane == id))
            {
                self.tree_refresh_pending.insert(id, waiting);
            }
        }
    }

    /// El cursor de teclado del árbol `id` (para resaltar la fila enfocada). Si no hay cursor
    /// fijado, cae a la carpeta activa del árbol, o a su primera raíz.
    pub fn tree_cursor_of(&self, id: PaneId) -> Option<PathBuf> {
        if let Some(p) = self.tree_cursor.get(&id) {
            return Some(p.clone());
        }
        let t = self.trees.get(&id)?;
        t.active_path
            .clone()
            .or_else(|| t.roots.first().map(|r| r.path.clone()))
    }

    /// Navegación por teclado dentro del árbol `id`. `key`: "up"/"down"/"left"/"right"/"enter".
    /// ↑/↓ mueven el cursor por las filas visibles; → expande (o baja al primer hijo si ya está
    /// expandido); ← colapsa (o sube al padre si ya está colapsado); Enter navega el panel Files
    /// activo a la carpeta del cursor. Devuelve true si navegó (para reactivar el timer).
    pub fn tree_key(&mut self, id: PaneId, key: &str) -> bool {
        // Asegurar que el panel del árbol quede activo (para que las teclas le lleguen).
        self.set_active(id);
        let Some(cursor) = self.tree_cursor_of(id) else {
            return false;
        };
        let Some(t) = self.trees.get(&id) else {
            return false;
        };
        let flat = t.flat_paths();
        let pos = flat.iter().position(|p| p == &cursor).unwrap_or(0);
        match key {
            "up" | "down" => {
                let next = if key == "down" {
                    (pos + 1).min(flat.len().saturating_sub(1))
                } else {
                    pos.saturating_sub(1)
                };
                if let Some(p) = flat.get(next).cloned() {
                    self.set_tree_cursor(id, p);
                }
                false
            }
            "right" => {
                let node_expanded = t.node_at(&cursor).map(|n| n.expanded).unwrap_or(false);
                let has_children = t
                    .node_at(&cursor)
                    .map(|n| {
                        !matches!(
                            n.state,
                            naygo_core::tree::NodeState::Empty | naygo_core::tree::NodeState::Error
                        )
                    })
                    .unwrap_or(false);
                if !node_expanded && has_children {
                    self.tree_expand(id, cursor); // expandir
                } else if node_expanded {
                    // Ya expandido: bajar al primer hijo (siguiente fila del flat).
                    if let Some(p) = flat.get(pos + 1).cloned() {
                        self.set_tree_cursor(id, p);
                    }
                }
                false
            }
            "left" => {
                let node_expanded = t.node_at(&cursor).map(|n| n.expanded).unwrap_or(false);
                if node_expanded {
                    self.tree_collapse(id, cursor); // colapsar
                } else if let Some(parent) = t.parent_of(&cursor) {
                    self.set_tree_cursor(id, parent); // subir al padre
                }
                false
            }
            "enter" => self.navigate_tree_to(id, cursor),
            _ => false,
        }
    }

    /// Fija el cursor del árbol y resalta esa fila (sin navegar el panel Files).
    fn set_tree_cursor(&mut self, id: PaneId, path: PathBuf) {
        self.tree_cursor.insert(id, path.clone());
        if let Some(t) = self.trees.get_mut(&id) {
            // Resaltar la fila del cursor (reusa `active_path` como pista visual) y revelarla.
            t.set_active(path);
        }
    }

    /// Drena los workers de árbol en vuelo (asocia hijos por path). Devuelve true si NO
    /// queda ninguno (para que el timer pueda apagarse). Quita los terminados.
    #[cfg(test)]
    pub fn pump_tree(&mut self) -> bool {
        let mut budget = crate::listing::PollBudget::new();
        let mut allowance = 1_024;
        self.pump_tree_with_budget(&mut budget, &mut allowance)
    }

    pub(crate) fn pump_tree_with_budget(
        &mut self,
        budget: &mut crate::listing::PollBudget,
        allowance: &mut usize,
    ) -> bool {
        self.start_pending_tree_listings();
        // Flags de visibilidad: el árbol esconde las subcarpetas ocultas/sistema/dotfile
        // igual que el panel. Se leen una vez (los `push_child` van detrás de `get_mut`).
        let vis = self.visibility_flags();
        let mut keys: Vec<(PaneId, PathBuf)> = self.tree_listings.keys().cloned().collect();
        if !keys.is_empty() {
            let start = self.tree_listing_cursor % keys.len();
            keys.rotate_left(start);
            self.tree_listing_cursor = (start + 1) % keys.len();
        }
        for key in keys {
            if *allowance == 0 || budget.remaining_entries == 0 || Instant::now() >= budget.deadline
            {
                break;
            }
            let (batch, done) = match self.tree_listings.get_mut(&key) {
                // El tercer valor del poll (éxito) no aplica al árbol: una rama ilegible
                // simplemente no muestra hijos.
                Some(l) => {
                    let (b, terminal) = l.poll_with_shared_budget(budget, allowance);
                    (b, terminal)
                }
                None => continue,
            };
            let (id, parent) = (key.0, &key.1);
            if let Some(t) = self.trees.get_mut(&id) {
                for e in batch {
                    // Filtro de visibilidad: una subcarpeta entra al árbol solo si pasa
                    // `is_visible` (oculta/sistema/dotfile según los flags). `TreeNode` no
                    // guarda esos atributos, así que el filtro va aquí, donde aún tenemos el
                    // `Entry` con `hidden`/`system`.
                    if !naygo_core::filter::is_visible(
                        &e,
                        vis.show_hidden,
                        vis.show_system,
                        vis.hide_dotfiles,
                    ) {
                        continue;
                    }
                    t.push_child(parent, e.path);
                }
                if let Some(outcome) = done.as_ref() {
                    let node_outcome =
                        if matches!(outcome, naygo_core::listing::ListingOutcome::Complete) {
                            naygo_core::tree::NodeOutcome::Done
                        } else {
                            naygo_core::tree::NodeOutcome::Error
                        };
                    t.finish_loading(parent, node_outcome);
                }
            }
            if done.is_some() {
                self.tree_listings.remove(&key);
            }
        }
        self.pump_tree_refresh();
        // Tras drenar, avanzar el reveal: una rama recién cargada habilita expandir la siguiente
        // hacia la carpeta objetivo.
        if !self.reveal_targets.is_empty() {
            self.pump_reveal();
        }
        // No dejar dormir el timer mientras haya workers en vuelo O un reveal pendiente (sus
        // ramas se cargan en ticks sucesivos).
        self.tree_listings.is_empty()
            && self.pending_tree_listings.is_empty()
            && self.reveal_targets.is_empty()
            && self.tree_refresh_pending.is_empty()
    }
}
