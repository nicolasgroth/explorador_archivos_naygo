// Naygo — estado de un panel de archivos (puro).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! `FilePaneState` es el estado de un panel de archivos: dónde está parado, qué
//! lista, su historial de navegación, su filtro de carpetas. No toca disco: la UI
//! le inyecta las entradas (vía el motor de `listing`) y le pide navegar.

use crate::columns::{ColumnKind, TableState};
use crate::filter::matches as filter_matches;
use crate::filter::ColumnFilter;
use crate::filter::VisibilityFlags;
use crate::fs_model::{Entry, SortSpec, ViewMode};
use crate::workspace::nav_history::{NavContext, NavHistory};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

fn new_navigation_revision() -> u64 {
    // Una disposición restaurada puede volver a usar el mismo PaneId y la misma carpeta.
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Estado de un panel de archivos. Lo serializable se persiste; `entries` no
/// (se re-lista al abrir) y `history` tampoco (arranca limpio cada sesión).
#[derive(Debug)]
pub struct FilePaneState {
    pub current_dir: PathBuf,
    /// Identidad de la visita. Un refresco conserva la visita, Atrás o Adelante inicia otra.
    pub navigation_revision: u64,
    pub entries: Vec<Entry>,
    pub sort: SortSpec,
    pub view: ViewMode,
    pub focused: Option<usize>,
    pub selected: Vec<usize>,
    /// Ancla de la selección por rango (Shift). Efímero, NO se persiste.
    pub anchor: Option<usize>,
    pub history: NavHistory,
    /// Contexto recuperado al mover el cursor del historial; se aplica cuando termina el listado.
    pending_nav_context: Option<NavContext>,
    /// Primera fila visible aproximada, reportada por Slint como ruta estable.
    pub scroll_anchor_path: Option<PathBuf>,
    /// Fila de vista que Slint debe colocar arriba tras restaurar; se consume desde la UI.
    pub restored_scroll_row: Option<usize>,
    /// Si es `false`, el panel oculta las carpetas (muestra solo archivos).
    pub show_dirs: bool,
    /// Estado de tabla: columnas (orden/visibilidad/ancho) + filtros por columna.
    pub table: TableState,
    /// Rutas resaltadas como "recién aparecidas" (estado de presentación efímero; NO se
    /// persiste). El render las tiñe; la interacción/refresh las limpia.
    pub highlighted: std::collections::HashSet<std::path::PathBuf>,
    /// Espejo runtime del setting "archivos nuevos al final" (lo setea la UI). NO se
    /// persiste (vive en settings.json); existe para que `view_indices` agrupe IGUAL
    /// que el render y los índices nunca se desalineen.
    pub group_new_at_end: bool,
    /// Original sort keys for renamed rows and arrival order, scoped to this visit and sort.
    renamed_sort_keys: HashMap<PathBuf, Entry>,
    arrival_order: HashMap<PathBuf, usize>,
    next_arrival: usize,
    /// Espejo runtime de los flags de visibilidad globales (ocultos/sistema/dotfiles). Lo
    /// setea la UI cuando cambia el menú "ojo". NO se persiste (vive en settings.json).
    /// `compute_view_indices` lo aplica junto a los filtros de columna, así la VISTA (y por
    /// tanto selección/foco/teclado) comparte EXACTAMENTE el conjunto filtrado que se pinta.
    pub visibility: VisibilityFlags,
    /// Filtro efímero del typeahead cuando la UI pide ocultar las no-coincidencias. Ya viene
    /// plegado para comparación case/acento-insensible; no se persiste ni reemplaza los filtros
    /// configurables por columna.
    pub visual_filter: Option<String>,
    /// Rutas ocultas temporalmente por una comparación entre paneles. No se persiste ni afecta
    /// los filtros configurables; vive aquí para que vista, foco y selección sigan alineados.
    pub hidden_paths: std::collections::HashSet<std::path::PathBuf>,
    /// Caché de los índices de vista (filtrados+ordenados). Recompute PEREZOSO bajo
    /// `&self` vía `RefCell`; se invalida comparando una firma O(1) de los inputs. NO se
    /// clona (cada panel reconstruye el suyo) ni se persiste. Efímero de presentación.
    view_cache: std::cell::RefCell<Option<ViewCache>>,
    /// Revisión monotónica del contenido de `entries`. Permite a la UI invalidar modelos en
    /// O(1), incluso cuando un watcher modifica metadata sin cambiar la cantidad de filas.
    entries_revision: std::cell::Cell<u64>,
    /// Último delta de rutas que solo modificó contenido visible sin cambiar identidad/orden.
    /// Si hubo más de una revisión desde que la UI lo leyó, el delta se descarta y se reconstruye.
    entries_rows_delta: std::cell::RefCell<Option<EntriesRowsDelta>>,
    /// Último tramo añadido físicamente al listado. Permite que la UI pruebe si puede
    /// extender el modelo visible sin reconstruir filas previas; cualquier mutación que no
    /// sea append invalida esta pista.
    entries_append_delta: std::cell::RefCell<Option<EntriesAppendDelta>>,
    /// Revisión de selección/foco para evitar hashear selecciones masivas en cada frame.
    presentation_revision: std::cell::Cell<u64>,
    /// Cantidad de carpetas en `entries`, calculada para una revisión (la pide el footer en
    /// cada tick; recorrer 100k entries por tick no aporta nada si no cambiaron).
    dir_count_cache: std::cell::Cell<Option<(u64, usize, usize)>>,
    /// Contador de recomputes de la vista (solo para tests; mide aciertos del caché).
    #[cfg(test)]
    view_recomputes: std::cell::Cell<u32>,
}

/// Caché de la vista: la firma de los inputs con que se calculó + los índices resultantes.
#[derive(Debug)]
struct ViewCache {
    signature: u64,
    indices: Arc<[usize]>,
}

#[derive(Clone, Debug)]
struct EntriesRowsDelta {
    from_revision: u64,
    to_revision: u64,
    paths: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
struct EntriesAppendDelta {
    from_revision: u64,
    to_revision: u64,
    start: usize,
    end: usize,
}

impl Clone for FilePaneState {
    fn clone(&self) -> Self {
        FilePaneState {
            current_dir: self.current_dir.clone(),
            navigation_revision: self.navigation_revision,
            entries: self.entries.clone(),
            sort: self.sort,
            view: self.view,
            focused: self.focused,
            selected: self.selected.clone(),
            anchor: self.anchor,
            history: self.history.clone(),
            pending_nav_context: self.pending_nav_context.clone(),
            scroll_anchor_path: self.scroll_anchor_path.clone(),
            restored_scroll_row: self.restored_scroll_row,
            show_dirs: self.show_dirs,
            table: self.table.clone(),
            highlighted: self.highlighted.clone(),
            group_new_at_end: self.group_new_at_end,
            renamed_sort_keys: self.renamed_sort_keys.clone(),
            arrival_order: self.arrival_order.clone(),
            next_arrival: self.next_arrival,
            visibility: self.visibility,
            visual_filter: self.visual_filter.clone(),
            hidden_paths: self.hidden_paths.clone(),
            // El caché NO se arrastra: el clon lo reconstruye a demanda.
            view_cache: std::cell::RefCell::new(None),
            entries_revision: std::cell::Cell::new(self.entries_revision.get()),
            entries_rows_delta: std::cell::RefCell::new(self.entries_rows_delta.borrow().clone()),
            entries_append_delta: std::cell::RefCell::new(
                self.entries_append_delta.borrow().clone(),
            ),
            presentation_revision: std::cell::Cell::new(self.presentation_revision.get()),
            dir_count_cache: std::cell::Cell::new(None),
            #[cfg(test)]
            view_recomputes: std::cell::Cell::new(0),
        }
    }
}

/// Lo que se persiste de un panel de archivos (sin entries ni history).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FilePanePersist {
    /// Las rutas UTF-8 conservan el string histórico. En Unix, rutas con bytes inválidos usan
    /// un objeto etiquetado/versionado para que guardar una sesión no las convierta en `�`.
    #[serde(with = "crate::path_wire")]
    pub current_dir: PathBuf,
    pub sort: SortSpec,
    pub view: ViewMode,
    pub show_dirs: bool,
    /// DEPRECADO: filtro de texto plano (fases previas). Solo se LEE para migrar a
    /// `table`. Ya no se escribe.
    #[serde(default)]
    pub text_filter: Option<String>,
    /// Estado de tabla. `None` en persists viejos → se migra desde `text_filter`.
    #[serde(default)]
    pub table: Option<TableState>,
}

impl FilePaneState {
    /// Crea un panel parado en `dir`, con su historial ya apuntando a `dir`.
    pub fn new(dir: PathBuf) -> Self {
        let mut history = NavHistory::new();
        history.push(dir.clone());
        FilePaneState {
            current_dir: dir,
            navigation_revision: new_navigation_revision(),
            entries: Vec::new(),
            sort: SortSpec::default(),
            view: ViewMode::default(),
            focused: None,
            selected: Vec::new(),
            anchor: None,
            history,
            pending_nav_context: None,
            scroll_anchor_path: None,
            restored_scroll_row: None,
            show_dirs: true,
            table: TableState::default(),
            highlighted: std::collections::HashSet::new(),
            group_new_at_end: false,
            renamed_sort_keys: HashMap::new(),
            arrival_order: HashMap::new(),
            next_arrival: 0,
            visibility: VisibilityFlags::default(),
            visual_filter: None,
            hidden_paths: std::collections::HashSet::new(),
            view_cache: std::cell::RefCell::new(None),
            entries_revision: std::cell::Cell::new(1),
            entries_rows_delta: std::cell::RefCell::new(None),
            entries_append_delta: std::cell::RefCell::new(None),
            presentation_revision: std::cell::Cell::new(1),
            dir_count_cache: std::cell::Cell::new(None),
            #[cfg(test)]
            view_recomputes: std::cell::Cell::new(0),
        }
    }

    /// ¿Está esta ruta resaltada como nueva?
    pub fn is_highlighted(&self, path: &Path) -> bool {
        self.highlighted.contains(path)
    }

    /// Notifica que `entries` fue reemplazado o mutado. El vector sigue siendo público por
    /// compatibilidad, pero los productores runtime deben llamar esto tras cada lote/evento.
    pub fn entries_changed(&self) {
        self.advance_entries_revision(None);
        *self.entries_append_delta.borrow_mut() = None;
        *self.view_cache.borrow_mut() = None;
    }

    /// Notifica un lote que se añadió al final de `entries`. Varios lotes consecutivos
    /// conservan el mismo inicio para que un tick atrasado pueda recuperar el rango agregado.
    /// La UI aún valida contexto y orden antes de aplicar el append visible.
    pub fn entries_appended(&self, start: usize) {
        // Vista vigente para las `start` entradas previas, si la hay: se extiende insertando solo
        // las nuevas (ver `merge_appended_view`) en vez de reordenar todo el listado.
        let previous_view = self
            .view_cache
            .borrow()
            .as_ref()
            .filter(|cache| {
                start <= self.entries.len() && cache.signature == self.view_signature_for_len(start)
            })
            .map(|cache| Arc::clone(&cache.indices));
        let from_revision = self.entries_revision.get();
        let to_revision = from_revision.wrapping_add(1);
        self.entries_revision.set(to_revision);
        *self.entries_rows_delta.borrow_mut() = None;
        let end = self.entries.len();
        let mut delta = self.entries_append_delta.borrow_mut();
        let continuous = delta
            .as_ref()
            .is_some_and(|old| old.to_revision == from_revision && old.end == start);
        if continuous {
            if let Some(old) = delta.as_mut() {
                old.to_revision = to_revision;
                old.end = end;
            }
        } else {
            *delta = Some(EntriesAppendDelta {
                from_revision,
                to_revision,
                start,
                end,
            });
        }
        drop(delta);
        let merged = previous_view.and_then(|old| self.merge_appended_view(&old, start));
        *self.view_cache.borrow_mut() = merged.map(|indices| ViewCache {
            signature: self.view_signature(),
            indices: indices.into(),
        });
    }

    /// Vista tras agregar `entries[start..]`, a partir de la vista `old` de las entradas previas.
    /// Equivale a `compute_view_indices` (orden estable: ante empate, el índice menor primero, y
    /// las nuevas tienen índices mayores que todas las previas): filtra y ordena solo las nuevas
    /// y las intercala por búsqueda binaria. Con 100k filas y un alta, O(n) en copia de enteros en
    /// vez de O(n log n) comparaciones de nombres. `None` si el orden depende de estado que no
    /// cubre la búsqueda binaria (renombres pendientes o "nuevos al final" con llegadas).
    fn merge_appended_view(&self, old: &[usize], start: usize) -> Option<Vec<usize>> {
        if !self.renamed_sort_keys.is_empty()
            || (self.group_new_at_end && !self.arrival_order.is_empty())
        {
            return None;
        }
        let sort = self.sort;
        let mut added: Vec<usize> = (start..self.entries.len())
            .filter(|&i| self.view_allows(&self.entries[i]))
            .collect();
        added.sort_by(|&a, &b| crate::sort::cmp_entries(&self.entries[a], &self.entries[b], &sort));
        let mut merged = Vec::with_capacity(old.len() + added.len());
        let mut rest = old;
        for &index in &added {
            let entry = &self.entries[index];
            let cut = rest.partition_point(|&previous| {
                crate::sort::cmp_entries(&self.entries[previous], entry, &sort)
                    != std::cmp::Ordering::Greater
            });
            merged.extend_from_slice(&rest[..cut]);
            rest = &rest[cut..];
            merged.push(index);
        }
        merged.extend_from_slice(rest);
        #[cfg(test)]
        self.view_recomputes.set(self.view_recomputes.get() + 1);
        Some(merged)
    }

    /// Notifica modificaciones de contenido en entradas con identidad, visibilidad y orden
    /// estables. Conserva los índices de vista porque no cambió ningún campo que los determina.
    /// Inserciones, borrados, renombres, visibilidad, cambios de orden o varios lotes se
    /// notifican con `entries_changed`, que invalida la vista completa/incremental.
    pub fn entries_rows_changed(&self, paths: impl IntoIterator<Item = PathBuf>) {
        let paths: Vec<PathBuf> = paths.into_iter().collect();
        self.advance_entries_revision((!paths.is_empty()).then_some(paths));
        *self.entries_append_delta.borrow_mut() = None;
    }

    fn advance_entries_revision(&self, paths: Option<Vec<PathBuf>>) {
        let from_revision = self.entries_revision.get();
        let to_revision = from_revision.wrapping_add(1);
        self.entries_revision.set(to_revision);
        *self.entries_rows_delta.borrow_mut() = paths.map(|paths| EntriesRowsDelta {
            from_revision,
            to_revision,
            paths,
        });
    }

    /// Oculta exactamente las rutas indicadas de la vista actual. Reubica foco/selección con el
    /// mismo mecanismo que el resto de filtros para no dejar índices de vista inválidos.
    pub fn set_hidden_paths(&mut self, paths: std::collections::HashSet<std::path::PathBuf>) {
        if self.hidden_paths == paths {
            return;
        }
        self.hidden_paths = paths;
        self.entries_changed();
        self.clamp_selection_to_view();
    }

    /// Revisión barata para cachés externos de presentación.
    pub fn entries_revision(&self) -> u64 {
        self.entries_revision.get()
    }

    /// Rutas modificadas desde `revision` si esta es la única actualización de entries posterior.
    pub fn entries_rows_changed_since(&self, revision: u64) -> Option<Vec<PathBuf>> {
        let current = self.entries_revision.get();
        self.entries_rows_delta
            .borrow()
            .as_ref()
            .filter(|delta| delta.from_revision == revision && delta.to_revision == current)
            .map(|delta| delta.paths.clone())
    }

    /// Rango físico añadido de forma contigua desde `revision`, si no hubo otra clase de
    /// mutación de entries. El consumidor verifica que la vista conserva su prefijo.
    pub fn entries_appended_since(&self, revision: u64, expected_start: usize) -> Option<usize> {
        let current = self.entries_revision.get();
        self.entries_append_delta
            .borrow()
            .as_ref()
            .filter(|delta| {
                delta.from_revision <= revision
                    && revision < delta.to_revision
                    && delta.to_revision == current
                    && delta.start <= expected_start
                    && expected_start < delta.end
            })
            .map(|delta| delta.end)
    }

    /// Cantidad de carpetas en `entries` (todas, no solo las visibles). Se recalcula solo si
    /// cambió la revisión o el largo de `entries`.
    pub fn dir_count(&self) -> usize {
        let key = (self.entries_revision.get(), self.entries.len());
        if let Some((revision, len, count)) = self.dir_count_cache.get() {
            if (revision, len) == key {
                return count;
            }
        }
        let count = self.entries.iter().filter(|e| e.is_dir()).count();
        self.dir_count_cache.set(Some((key.0, key.1, count)));
        count
    }

    pub fn presentation_changed(&self) {
        self.presentation_revision
            .set(self.presentation_revision.get().wrapping_add(1));
    }

    pub fn presentation_revision(&self) -> u64 {
        self.presentation_revision.get()
    }

    /// Limpia todo el resaltado (al interactuar o re-listar).
    pub fn clear_highlight(&mut self) {
        self.highlighted.clear();
    }

    /// Expira el resaltado del watcher sin tocar la posición de las filas.
    pub fn sync_highlighted<F>(&mut self, still_fresh: F)
    where
        F: Fn(&Path) -> bool,
    {
        self.highlighted.retain(|p| still_fresh(p));
    }

    /// Registra llegadas por orden de detección. La siguiente ordenación explícita las integra.
    pub fn record_arrivals(&mut self, paths: &[PathBuf]) {
        if !self.group_new_at_end {
            return;
        }
        for path in paths {
            self.arrival_order.entry(path.clone()).or_insert_with(|| {
                let rank = self.next_arrival;
                self.next_arrival += 1;
                rank
            });
        }
    }

    pub fn forget_display_path(&mut self, path: &Path) {
        self.renamed_sort_keys.remove(path);
        self.arrival_order.remove(path);
        self.highlighted.remove(path);
    }

    pub fn set_group_new_at_end(&mut self, enabled: bool) {
        if self.group_new_at_end == enabled {
            return;
        }
        self.preserve_context_for_listing();
        self.group_new_at_end = enabled;
        self.arrival_order.clear();
        self.next_arrival = 0;
        self.apply_pending_nav_context();
    }

    pub fn reset_display_order(&mut self) {
        self.renamed_sort_keys.clear();
        self.arrival_order.clear();
        self.next_arrival = 0;
        self.entries_changed();
    }

    pub fn reorder_by(&mut self, key: crate::fs_model::SortKey, ascending: bool) {
        self.preserve_context_for_listing();
        self.sort.key = key;
        self.sort.ascending = ascending;
        crate::sort::sort_entries(&mut self.entries, &self.sort);
        self.reset_display_order();
        self.apply_pending_nav_context();
    }

    /// Actualiza identidad y nombre a partir de un renombrado confirmado. Conserva la clave
    /// anterior para el sort y traslada el contexto que se capturó antes de mutar las entradas.
    pub fn rename_entry(&mut self, from: &Path, to: &Path) -> bool {
        if from == to {
            return false;
        }
        let Some(index) = self.entries.iter().position(|entry| entry.path == from) else {
            return false;
        };
        // Un Created adelantado o un reemplazo pueden haber publicado el destino primero.
        let mut index = index;
        if let Some(duplicate) = self.entries.iter().position(|entry| entry.path == to) {
            self.entries.remove(duplicate);
            if duplicate < index {
                index -= 1;
            }
        }
        self.rename_entry_at(index, from, to);
        if let Some(context) = self.pending_nav_context.as_mut() {
            for path in context
                .selected_paths
                .iter_mut()
                .chain(context.focused_path.iter_mut())
                .chain(context.selection_anchor_path.iter_mut())
                .chain(context.scroll_anchor_path.iter_mut())
            {
                if path == from {
                    *path = to.to_owned();
                }
            }
        }
        true
    }

    /// Mismo resultado que llamar a `rename_entry` por cada par, en orden, pero con un índice por
    /// ruta: con miles de archivos, buscar cada uno en el panel detenía la ventana.
    pub fn rename_entries(&mut self, moves: &[(PathBuf, PathBuf)]) {
        // Un solo archivo (F2) no justifica copiar todas las rutas del panel.
        if let [(from, to)] = moves {
            self.rename_entry(from, to);
            return;
        }
        let mut index_by_path = HashMap::with_capacity(self.entries.len());
        for (index, entry) in self.entries.iter().enumerate() {
            index_by_path.entry(entry.path.clone()).or_insert(index);
        }
        // Las filas reemplazadas se quitan al final, para que los índices sigan valiendo.
        let mut replaced = std::collections::HashSet::new();
        let mut steps_by_source: HashMap<&Path, Vec<usize>> = HashMap::new();
        for (step, (from, to)) in moves.iter().enumerate() {
            if from == to {
                continue;
            }
            let Some(index) = index_by_path.remove(from) else {
                continue;
            };
            if let Some(duplicate) = index_by_path.insert(to.clone(), index) {
                replaced.insert(duplicate);
            }
            self.rename_entry_at(index, from, to);
            steps_by_source.entry(from).or_default().push(step);
        }
        if !replaced.is_empty() {
            let mut index = 0;
            self.entries.retain(|_| {
                let keep = !replaced.contains(&index);
                index += 1;
                keep
            });
        }
        if let Some(context) = self.pending_nav_context.as_mut() {
            for path in context
                .selected_paths
                .iter_mut()
                .chain(context.focused_path.iter_mut())
                .chain(context.selection_anchor_path.iter_mut())
                .chain(context.scroll_anchor_path.iter_mut())
            {
                // En una cadena, el destino de un paso puede ser el origen de otro posterior.
                let mut next_step = 0;
                while let Some(step) = steps_by_source
                    .get(path.as_path())
                    .and_then(|steps| steps.iter().copied().find(|step| *step >= next_step))
                {
                    *path = moves[step].1.clone();
                    next_step = step + 1;
                }
            }
        }
    }

    /// Cambia la identidad de una fila y traslada su clave de orden y su lugar de llegada.
    fn rename_entry_at(&mut self, index: usize, from: &Path, to: &Path) {
        let sort_key = self
            .renamed_sort_keys
            .remove(from)
            .unwrap_or_else(|| self.entries[index].clone());
        self.forget_display_path(to);
        self.renamed_sort_keys.insert(to.to_owned(), sort_key);
        if let Some(rank) = self.arrival_order.remove(from) {
            self.arrival_order.insert(to.to_owned(), rank);
        }
        self.highlighted.remove(from);
        self.entries[index].path = to.to_owned();
        self.entries[index].name = to
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
    }

    /// Publica un snapshot automático en un paso. Retiene el orden de las llegadas conocidas
    /// y registra las que el watcher no vio. El llamador solo publica snapshots completos.
    /// Devuelve las rutas que el panel no tenía.
    pub fn reconcile_entries(&mut self, entries: Vec<Entry>) -> Vec<PathBuf> {
        let positions: HashMap<_, _> = self
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (&entry.path, index))
            .collect();
        let mut previous = Vec::with_capacity(self.entries.len());
        previous.resize_with(self.entries.len(), || None);
        let mut incoming = Vec::new();
        let mut arrivals = Vec::new();
        for entry in entries {
            if let Some(&index) = positions.get(&entry.path) {
                previous[index] = Some(entry);
            } else {
                arrivals.push(entry.path.clone());
                incoming.push(entry);
            }
        }
        for (entry, updated) in self.entries.iter().zip(&previous) {
            if updated.is_none() {
                self.renamed_sort_keys.remove(&entry.path);
                self.arrival_order.remove(&entry.path);
                self.highlighted.remove(&entry.path);
            }
        }
        self.record_arrivals(&arrivals);
        self.entries = previous.into_iter().flatten().chain(incoming).collect();
        self.entries_changed();
        arrivals
    }

    /// Marca un lote de rutas recién aparecidas (watcher: Created) como resaltadas Y las deja
    /// SELECCIONADAS para que el usuario vea cuáles llegaron (sobre todo tras copiar/mover dentro
    /// de Naygo). Reemplaza la selección anterior por las posiciones de VISTA de los nuevos.
    ///
    /// Las posiciones se calculan DESPUÉS de reordenar (`view_indices`), porque tras insertar y
    /// re-ordenar las posiciones cambian; y se filtran por la vista: una ruta nueva oculta por el
    /// filtro de columna o la visibilidad no entra a la vista, así que NO se selecciona. El foco
    /// va a la última posición seleccionada (la UI hace scroll a ella). Devuelve cuántas filas
    /// quedaron seleccionadas (las nuevas que sí están visibles).
    ///
    /// Debe llamarse DESPUÉS de haber actualizado `entries` y re-ordenado, y DESPUÉS de empujar
    /// `group_new_at_end` (para que la vista ya refleje el agrupamiento al final si está activo).
    pub fn select_arrivals(&mut self, new_paths: &[PathBuf]) -> usize {
        for p in new_paths {
            self.highlighted.insert(p.clone());
        }
        if new_paths.is_empty() {
            return 0;
        }
        // Calculamos las posiciones en la vista, con el orden de llegadas ya registrado.
        let new_set: std::collections::HashSet<&PathBuf> = new_paths.iter().collect();
        let positions: Vec<usize> = self
            .view_indices()
            .iter()
            .enumerate()
            .filter_map(|(pos, &real)| {
                let e = self.entries.get(real)?;
                if new_set.contains(&e.path) {
                    Some(pos)
                } else {
                    None
                }
            })
            .collect();
        if positions.is_empty() {
            // Todos los nuevos están ocultos por filtro/visibilidad: no tocar la selección.
            return 0;
        }
        let count = positions.len();
        if let Some(&last) = positions.last() {
            self.focused = Some(last);
            self.anchor = Some(last);
        }
        self.selected = positions;
        self.presentation_changed();
        count
    }

    /// Actualiza los flags de visibilidad (los setea la UI al cambiar el menú "ojo"). Cambia
    /// el conjunto de la vista; el caché se invalida solo (la firma incluye `visibility`). Si
    /// la selección/foco quedaran fuera de rango tras esconder filas, se reacomodan.
    pub fn set_visibility(&mut self, flags: VisibilityFlags) {
        if self.visibility == flags {
            return;
        }
        self.visibility = flags;
        self.clamp_selection_to_view();
    }

    /// Aplica o quita el filtro transitorio de typeahead a la VISTA real. Conserva por ruta las
    /// selecciones que aún siguen visibles; si el foco queda fuera, enfoca la primera fila. Así
    /// render, teclado y operaciones usan siempre índices de la misma vista.
    pub fn set_visual_filter(&mut self, filter: Option<String>) {
        if self.visual_filter == filter {
            return;
        }
        let old_view = self.view_indices_shared();
        let path_at = |pos: Option<usize>| {
            pos.and_then(|p| old_view.get(p))
                .and_then(|&real| self.entries.get(real))
                .map(|entry| entry.path.clone())
        };
        let focused_path = path_at(self.focused);
        let anchor_path = path_at(self.anchor);
        let selected_paths: std::collections::HashSet<PathBuf> = self
            .selected
            .iter()
            .filter_map(|&pos| path_at(Some(pos)))
            .collect();

        self.visual_filter = filter;
        let new_view = self.view_indices_shared();
        let position_of = |path: &PathBuf| {
            new_view.iter().position(|&real| {
                self.entries
                    .get(real)
                    .map(|entry| &entry.path == path)
                    .unwrap_or(false)
            })
        };
        self.selected = new_view
            .iter()
            .enumerate()
            .filter_map(|(pos, &real)| {
                self.entries
                    .get(real)
                    .filter(|entry| selected_paths.contains(&entry.path))
                    .map(|_| pos)
            })
            .collect();
        self.focused = focused_path
            .as_ref()
            .and_then(position_of)
            .or_else(|| (!new_view.is_empty()).then_some(0));
        self.anchor = anchor_path.as_ref().and_then(position_of).or(self.focused);
        self.presentation_changed();
    }

    /// Reacomoda foco/selección/ancla para que no apunten fuera de la vista actual (p.ej.
    /// tras esconder filas con el menú "ojo"). El foco se clampa al último válido; la
    /// selección descarta posiciones que ya no existen.
    fn clamp_selection_to_view(&mut self) {
        let len = self.view_indices_shared().len();
        if len == 0 {
            self.focused = None;
            self.selected.clear();
            self.anchor = None;
            self.presentation_changed();
            return;
        }
        if let Some(f) = self.focused {
            self.focused = Some(f.min(len - 1));
        }
        self.selected.retain(|&p| p < len);
        if let Some(a) = self.anchor {
            if a >= len {
                self.anchor = self.focused;
            }
        }
        self.presentation_changed();
    }

    /// Firma O(1) de los inputs que determinan la vista. Si no cambia entre llamadas, el
    /// caché es válido. Los cambios estructurales del orden por ruta invalidan entries por revisión.
    fn view_signature(&self) -> u64 {
        self.view_signature_for_len(self.entries.len())
    }

    /// Firma de la vista como si `entries` tuviera `len` elementos (para validar la vista previa
    /// a un append).
    fn view_signature_for_len(&self, len: usize) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        len.hash(&mut h);
        // SortSpec deriva Hash: cubre key, ascending y dirs_first.
        self.sort.hash(&mut h);
        // Filtros: el BTreeMap es ordenado, así que el recorrido (y el hash) es estable.
        for (k, v) in &self.table.filters {
            k.hash(&mut h);
            v.hash(&mut h);
        }
        self.group_new_at_end.hash(&mut h);
        // Los flags de visibilidad cambian qué entries entran a la vista: parte de la firma.
        self.visibility.hash(&mut h);
        self.visual_filter.hash(&mut h);
        h.finish()
    }

    /// Las entries VISIBLES (índices en `entries`): filtradas y ordenadas. CACHEADO: si la
    /// firma de los inputs no cambió desde el último cálculo, devuelve el caché (clon del
    /// Vec, barato). Antes se recalculaba en CADA llamada (cada frame desde el panel), lo
    /// que en carpetas grandes saturaba la CPU bajo render por software. Es el único
    /// espacio de índices que usan foco/selección/teclado/activación/render.
    pub fn view_indices(&self) -> Vec<usize> {
        self.view_indices_shared().as_ref().to_vec()
    }

    /// Acceso inmutable compartido: clonar el `Arc` no copia todos los índices y no mantiene
    /// préstamos de `RefCell` mientras otro método muta el panel.
    pub fn view_indices_shared(&self) -> Arc<[usize]> {
        let sig = self.view_signature();
        // ¿Caché válido? (misma firma). Si sí, servirlo.
        if let Some(c) = self.view_cache.borrow().as_ref() {
            if c.signature == sig {
                return Arc::clone(&c.indices);
            }
        }
        // Recalcular, guardar y devolver.
        let indices: Arc<[usize]> = self.compute_view_indices(self.group_new_at_end).into();
        #[cfg(test)]
        self.view_recomputes.set(self.view_recomputes.get() + 1);
        *self.view_cache.borrow_mut() = Some(ViewCache {
            signature: sig,
            indices: Arc::clone(&indices),
        });
        indices
    }

    /// Devuelve solo el caché vigente; nunca ordena ni filtra sincrónicamente.
    /// Permite que operaciones de UI cancelables rechacen una vista aún no materializada.
    pub fn cached_view_indices_shared(&self) -> Option<Arc<[usize]>> {
        let signature = self.view_signature();
        self.view_cache
            .borrow()
            .as_ref()
            .filter(|cache| cache.signature == signature)
            .map(|cache| Arc::clone(&cache.indices))
    }

    /// Acceso de TEST al contador de recomputes (cuántas veces se recalculó la vista).
    #[cfg(test)]
    pub fn view_recomputes_for_test(&self) -> u32 {
        self.view_recomputes.get()
    }

    /// Cálculo CRUDO de los índices de vista (filtrar → ordenar → agrupar-al-final).
    /// No cachea; lo invoca `view_indices`. Las llegadas quedan en orden de detección.
    ///
    /// Filtra por DOS criterios en AND: los flags de visibilidad (ocultos/sistema/dotfiles)
    /// y los filtros de columna activos. Aplicar la visibilidad AQUÍ (no solo al pintar) es
    /// clave: así la VISTA, y por tanto las posiciones de selección/foco/teclado, comparten
    /// EXACTAMENTE el conjunto que se pinta y nunca quedan desfasadas por filas ocultas.
    fn compute_view_indices(&self, new_items_at_end: bool) -> Vec<usize> {
        let mut idx: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.view_allows(e))
            .map(|(i, _)| i)
            .collect();
        let sort = self.sort;
        if self.renamed_sort_keys.is_empty() && (!new_items_at_end || self.arrival_order.is_empty())
        {
            idx.sort_by(|&a, &b| {
                crate::sort::cmp_entries(&self.entries[a], &self.entries[b], &sort)
            });
        } else {
            // Resolver las rutas una vez por entrada, fuera del comparador de ordenamiento.
            let keys: Vec<_> = self
                .entries
                .iter()
                .map(|entry| {
                    let arrival = if new_items_at_end {
                        self.arrival_order.get(&entry.path).copied()
                    } else {
                        None
                    };
                    let original = self.renamed_sort_keys.get(&entry.path).unwrap_or(entry);
                    (arrival, original)
                })
                .collect();
            idx.sort_by(|&a, &b| {
                let (arrival_a, entry_a) = keys[a];
                let (arrival_b, entry_b) = keys[b];
                arrival_a
                    .cmp(&arrival_b)
                    .then_with(|| crate::sort::cmp_entries(entry_a, entry_b, &sort))
            });
        }
        idx
    }

    /// ¿La entrada entra a la vista? Visibilidad, ocultas por comparación, filtros de columna y
    /// filtro visual por tipeo, en AND. Única definición para el cálculo completo y el append.
    fn view_allows(&self, e: &Entry) -> bool {
        self.visibility.allows(e)
            && !self.hidden_paths.contains(&e.path)
            && (self.table.filters.is_empty() || filter_matches(e, &self.table.filters))
            && self
                .visual_filter
                .as_deref()
                .map(|needle| crate::text_match::contains_folded(&e.name, needle))
                .unwrap_or(true)
    }

    /// La entrada con foco, donde `focused` es una posición en la VISTA (no en
    /// `entries`). Devuelve la entry real correspondiente.
    pub fn focused_view_entry(&self) -> Option<&Entry> {
        let view = self.view_indices_shared();
        let pos = self.focused?;
        view.get(pos).and_then(|&real| self.entries.get(real))
    }

    /// La entrada en la posición de VISTA `pos` (filtrada+ordenada). `None` si está fuera de
    /// rango. Reusado por el rename inline para resolver la fila a renombrar.
    pub fn view_entry_at(&self, pos: usize) -> Option<&Entry> {
        let view = self.view_indices_shared();
        view.get(pos).and_then(|&real| self.entries.get(real))
    }

    /// Cuántas filas tiene la vista actual (filtrada). Para acotar el avance del rename en cadena.
    pub fn view_len(&self) -> usize {
        self.view_indices_shared().len()
    }

    /// Navega a una carpeta nueva: registra en el historial y limpia entries/foco.
    /// (La UI lanzará el listado de `dir` tras llamar esto.)
    pub fn navigate_to(&mut self, dir: PathBuf) {
        self.capture_current_nav_context();
        self.pending_nav_context = None;
        self.history.push(dir.clone());
        self.enter(dir);
    }

    /// Va atrás en el historial. Devuelve la nueva carpeta si se movió.
    pub fn go_back(&mut self) -> Option<PathBuf> {
        self.capture_current_nav_context();
        let path = self.history.back().map(Path::to_path_buf)?;
        self.pending_nav_context = self.history.current_context().cloned();
        self.enter(path.clone());
        Some(path)
    }

    /// Va adelante en el historial. Devuelve la nueva carpeta si se movió.
    pub fn go_forward(&mut self) -> Option<PathBuf> {
        self.capture_current_nav_context();
        let path = self.history.forward().map(Path::to_path_buf)?;
        self.pending_nav_context = self.history.current_context().cloned();
        self.enter(path.clone());
        Some(path)
    }

    /// Salta directo a la posición `index` del historial (menú del botón atrás/
    /// adelante). Devuelve la nueva carpeta si se movió.
    pub fn go_to_history(&mut self, index: usize) -> Option<PathBuf> {
        self.capture_current_nav_context();
        let path = self.history.jump_to(index).map(Path::to_path_buf)?;
        self.pending_nav_context = self.history.current_context().cloned();
        self.enter(path.clone());
        Some(path)
    }

    /// ¿Hay una carpeta anterior en el historial? (para habilitar el botón Atrás).
    pub fn can_go_back(&self) -> bool {
        self.history.can_back()
    }

    /// ¿Hay una carpeta posterior en el historial? (para habilitar el botón Adelante).
    pub fn can_go_forward(&self) -> bool {
        self.history.can_forward()
    }

    /// Sube al directorio padre (entra al historial). Devuelve el padre si existe.
    pub fn go_up(&mut self) -> Option<PathBuf> {
        let child = self.current_dir.clone();
        let parent = self.current_dir.parent()?.to_path_buf();
        self.navigate_to(parent.clone());
        self.visual_filter = None;
        self.reveal_after_listing(vec![child]);
        Some(parent)
    }

    /// Re-listar conserva identidad, no índices que pueden apuntar a otra fila al ordenar.
    /// No pisa un reveal explícito ni el contexto de Atrás/Adelante pendiente.
    pub fn preserve_context_for_listing(&mut self) {
        if self.pending_nav_context.is_none() {
            self.capture_current_nav_context();
            self.pending_nav_context = self.history.current_context().cloned();
        }
    }

    /// Si el usuario cambia la selección durante un listado, esa elección sustituye el contexto
    /// anterior que iba a restaurarse al terminar. No realiza I/O ni altera el historial de rutas.
    pub fn update_pending_context_after_selection(&mut self) {
        if self.pending_nav_context.is_some() {
            self.capture_current_nav_context();
            self.pending_nav_context = self.history.current_context().cloned();
        }
    }

    /// Seleccionar y desplazar a rutas confirmadas cuando termine el listado incremental.
    pub fn reveal_after_listing(&mut self, paths: Vec<PathBuf>) {
        // Rearmar el observador Slint aunque dos reveals terminen en el mismo índice.
        self.restored_scroll_row = None;
        self.pending_nav_context = Some(NavContext {
            focused_path: paths.first().cloned(),
            selection_anchor_path: paths.first().cloned(),
            scroll_anchor_path: paths.first().cloned(),
            selected_paths: paths,
            table: None,
            visual_filter: self.visual_filter.clone(),
        });
    }

    /// Reemplaza la carpeta actual sin tocar el historial (uso interno).
    fn enter(&mut self, dir: PathBuf) {
        self.navigation_revision = new_navigation_revision();
        self.current_dir = dir;
        self.entries.clear();
        self.reset_display_order();
        self.focused = None;
        self.selected.clear();
        self.anchor = None;
        self.scroll_anchor_path = None;
        self.restored_scroll_row = None;
        self.presentation_changed();
    }

    fn capture_current_nav_context(&mut self) {
        let view = self.view_indices_shared();
        let path_at = |position: usize| {
            view.get(position)
                .and_then(|real| self.entries.get(*real))
                .map(|entry| entry.path.clone())
        };
        let context = NavContext {
            focused_path: self.focused.and_then(path_at),
            selection_anchor_path: self.anchor.and_then(path_at),
            selected_paths: self
                .selected
                .iter()
                .filter_map(|position| path_at(*position))
                .collect(),
            scroll_anchor_path: self.scroll_anchor_path.clone(),
            table: Some(self.table.clone()),
            visual_filter: self.visual_filter.clone(),
        };
        self.history.set_current_context(context);
    }

    /// Aplica el contexto pendiente después de ordenar el listado nuevo. Las rutas desaparecidas
    /// se descartan; si el foco ya no existe se usa la primera selección superviviente.
    pub fn apply_pending_nav_context(&mut self) -> bool {
        let Some(context) = self.pending_nav_context.take() else {
            return false;
        };
        if let Some(table) = context.table {
            self.table = table;
        }
        self.visual_filter = context.visual_filter;
        let view = self.view_indices_shared();
        let positions = (context.selected_paths.len() > 8).then(|| {
            view.iter()
                .enumerate()
                .map(|(position, &index)| (self.entries[index].path.as_path(), position))
                .collect::<HashMap<_, _>>()
        });
        let position_of = |path: &Path| {
            if let Some(positions) = &positions {
                return positions.get(path).copied();
            }
            view.iter().position(|real| {
                self.entries
                    .get(*real)
                    .is_some_and(|entry| entry.path == path)
            })
        };
        self.selected = context
            .selected_paths
            .iter()
            .filter_map(|path| position_of(path))
            .collect();
        self.focused = context
            .focused_path
            .as_deref()
            .and_then(position_of)
            .or_else(|| self.selected.first().copied())
            .or_else(|| (!view.is_empty()).then_some(0));
        self.anchor = context
            .selection_anchor_path
            .as_deref()
            .and_then(position_of)
            .or(self.focused);
        self.restored_scroll_row = context.scroll_anchor_path.as_deref().and_then(position_of);
        self.scroll_anchor_path = context.scroll_anchor_path;
        self.presentation_changed();
        true
    }

    pub fn set_scroll_top_position(&mut self, position: usize) {
        self.scroll_anchor_path = self.view_entry_at(position).map(|entry| entry.path.clone());
    }

    /// Posición válida en la vista (clamp a [0, len-1]); None si la vista está vacía.
    fn clamp_pos(&self, pos: usize) -> Option<usize> {
        let len = self.view_indices_shared().len();
        if len == 0 {
            None
        } else {
            Some(pos.min(len - 1))
        }
    }

    /// Selección simple (clic): solo `pos`; fija foco y ancla ahí.
    pub fn select_single(&mut self, pos: usize) {
        if let Some(p) = self.clamp_pos(pos) {
            self.selected = vec![p];
            self.focused = Some(p);
            self.anchor = Some(p);
            self.presentation_changed();
        }
    }

    /// Toggle (Ctrl+clic): agrega/quita `pos`; mueve foco y ancla a `pos`.
    pub fn select_toggle(&mut self, pos: usize) {
        if let Some(p) = self.clamp_pos(pos) {
            if let Some(idx) = self.selected.iter().position(|&x| x == p) {
                self.selected.remove(idx);
            } else {
                self.selected.push(p);
            }
            self.focused = Some(p);
            self.anchor = Some(p);
            self.presentation_changed();
        }
    }

    /// Rango (Shift+clic): selecciona desde el ancla hasta `pos` (el ancla NO cambia).
    /// Sin ancla previa equivale a `select_single`.
    pub fn select_range_to(&mut self, pos: usize) {
        let Some(p) = self.clamp_pos(pos) else {
            return;
        };
        let Some(anchor) = self.anchor else {
            self.select_single(p);
            return;
        };
        let anchor = anchor.min(self.view_indices_shared().len().saturating_sub(1));
        let (lo, hi) = if anchor <= p {
            (anchor, p)
        } else {
            (p, anchor)
        };
        self.selected = (lo..=hi).collect();
        self.focused = Some(p);
        self.presentation_changed();
        // anchor se mantiene
    }

    /// Rectángulo (rubber-band): reemplaza con `positions`, o suma si `additive`.
    pub fn select_rect(&mut self, positions: &[usize], additive: bool) {
        let len = self.view_indices_shared().len();
        let valid: Vec<usize> = positions.iter().copied().filter(|&p| p < len).collect();
        if additive {
            for p in &valid {
                if !self.selected.contains(p) {
                    self.selected.push(*p);
                }
            }
        } else {
            self.selected = valid.clone();
        }
        if let Some(&last) = valid.last() {
            self.focused = Some(last);
            self.anchor = Some(last);
        }
        self.presentation_changed();
    }

    /// Selecciona toda la vista.
    pub fn select_all(&mut self) {
        let len = self.view_indices_shared().len();
        self.selected = (0..len).collect();
        if len > 0 {
            self.focused = Some(len - 1);
        }
        self.presentation_changed();
    }

    /// Limpia la selección y el ancla (p. ej. al cambiar el filtro u orden: las
    /// posiciones de vista dejan de ser válidas). El foco se conserva si sigue en rango;
    /// si no, el clamp natural de la navegación por teclado lo corrige.
    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.presentation_changed();
    }

    /// Mueve el foco `delta` (teclado). Con `extend` (Shift) extiende el rango desde el
    /// ancla; sin extend es selección simple del nuevo foco.
    pub fn move_focus_extend(&mut self, delta: isize, extend: bool) {
        let len = self.view_indices_shared().len();
        if len == 0 {
            return;
        }
        let cur = self.focused.unwrap_or(0) as isize;
        let new = (cur + delta).clamp(0, len as isize - 1) as usize;
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(cur.max(0) as usize);
            }
            self.select_range_to(new);
        } else {
            self.select_single(new);
        }
    }

    /// Lleva el foco a la posición de vista `new` (ya en rango lógico; se clampa). Con
    /// `extend` (Shift) extiende el rango desde el ancla; sin extend, selección simple
    /// del nuevo foco. Helper común de la navegación por bloques (página/inicio/fin).
    fn focus_to(&mut self, new: usize, extend: bool) {
        let len = self.view_indices_shared().len();
        if len == 0 {
            return;
        }
        let new = new.min(len - 1);
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.focused.unwrap_or(0).min(len - 1));
            }
            self.select_range_to(new);
        } else {
            self.select_single(new);
        }
    }

    /// Mueve el foco `delta_pages` páginas (cada página = `rows_per_page` filas). Con
    /// `extend` (Shift+AvPag/RePag) extiende el rango desde el ancla. Clampa a la vista.
    pub fn focus_page(&mut self, delta_pages: isize, rows_per_page: usize, extend: bool) {
        let len = self.view_indices_shared().len();
        if len == 0 {
            return;
        }
        let step = (rows_per_page.max(1) as isize) * delta_pages;
        let cur = self.focused.unwrap_or(0) as isize;
        let new = (cur + step).clamp(0, len as isize - 1) as usize;
        self.focus_to(new, extend);
    }

    /// Foco al primer ítem de la vista (Inicio/Home). Con `extend`, extiende desde el ancla.
    pub fn focus_home(&mut self, extend: bool) {
        self.focus_to(0, extend);
    }

    /// Foco al último ítem de la vista (Fin/End). Con `extend`, extiende desde el ancla.
    pub fn focus_end(&mut self, extend: bool) {
        let len = self.view_indices_shared().len();
        if len > 0 {
            self.focus_to(len - 1, extend);
        }
    }

    /// Mueve el foco `delta` SIN tocar la selección ni el ancla (Ctrl+↑/↓, estilo
    /// Explorer): solo viaja el cursor punteado por la vista, clampado.
    pub fn move_focus_keep(&mut self, delta: isize) {
        let len = self.view_indices_shared().len();
        if len == 0 {
            return;
        }
        let cur = self.focused.unwrap_or(0) as isize;
        let new = (cur + delta).clamp(0, len as isize - 1) as usize;
        self.focused = Some(new);
        self.presentation_changed();
    }

    /// ¿La posición de vista `pos` está seleccionada?
    pub fn is_selected(&self, pos: usize) -> bool {
        self.selected.contains(&pos)
    }

    /// Cuántos ítems seleccionados.
    pub fn selection_count(&self) -> usize {
        self.selected.len()
    }

    /// Estado persistible (sin entries ni history).
    pub fn to_persist(&self) -> FilePanePersist {
        FilePanePersist {
            current_dir: self.current_dir.clone(),
            sort: self.sort,
            view: self.view,
            show_dirs: self.show_dirs,
            text_filter: None,
            table: Some(self.table.clone()),
        }
    }

    /// Reconstruye desde lo persistido (historial nuevo apuntando a la carpeta).
    pub fn from_persist(p: FilePanePersist) -> Self {
        let mut s = FilePaneState::new(p.current_dir);
        s.sort = p.sort;
        s.view = p.view;
        s.show_dirs = p.show_dirs;
        s.table = match p.table {
            Some(t) => t,
            None => {
                let mut t = TableState::default();
                if let Some(text) = p.text_filter {
                    if !text.is_empty() {
                        t.set_filter(
                            ColumnKind::Name,
                            ColumnFilter::Text {
                                contains: text,
                                case_sensitive: false,
                            },
                        );
                    }
                }
                t
            }
        };
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    /// Panel con todos los estados que un renombrado traslada: orden, llegada, marca y selección.
    fn pane_for_renames(names: &[String]) -> FilePaneState {
        let mut pane = FilePaneState::new(p("C:/a"));
        for (index, name) in names.iter().enumerate() {
            let path = p(&format!("C:/a/{name}"));
            pane.entries.push(Entry {
                name: name.clone(),
                path: path.clone(),
                kind: crate::fs_model::EntryKind::File,
                size: Some(index as u64),
                modified: None,
                created: None,
                hidden: false,
                system: false,
            });
            if index % 2 == 0 {
                pane.arrival_order.insert(path.clone(), index);
            }
            if index % 3 == 0 {
                pane.highlighted.insert(path);
            }
        }
        let paths: Vec<_> = pane.entries.iter().map(|e| e.path.clone()).collect();
        pane.pending_nav_context = Some(NavContext {
            focused_path: paths.first().cloned(),
            selection_anchor_path: paths.last().cloned(),
            scroll_anchor_path: paths.get(1).cloned(),
            selected_paths: paths,
            table: None,
            visual_filter: None,
        });
        pane
    }

    #[test]
    fn renombrar_un_lote_equivale_a_renombrar_uno_por_uno() {
        // Pocos nombres, para que abunden las cadenas, los intercambios y los reemplazos.
        let mut seed = 0x2545_F491_u32;
        let mut random = |limit: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % limit
        };
        for round in 0..3_000 {
            let names: Vec<_> = (0..6).map(|i| format!("{i}")).collect();
            let moves: Vec<_> = (0..random(14))
                .map(|_| {
                    let from = p(&format!("C:/a/{}", random(8)));
                    (from, p(&format!("C:/a/{}", random(8))))
                })
                .collect();
            let mut one_by_one = pane_for_renames(&names);
            for (from, to) in &moves {
                one_by_one.rename_entry(from, to);
            }
            // Dos lotes seguidos: el segundo parte con las claves de orden que dejó el primero.
            let mut batch = pane_for_renames(&names);
            let (first, second) = moves.split_at(moves.len() / 2);
            batch.rename_entries(first);
            batch.rename_entries(second);

            assert_eq!(batch.entries, one_by_one.entries, "{round}: {moves:?}");
            assert_eq!(batch.renamed_sort_keys, one_by_one.renamed_sort_keys);
            assert_eq!(batch.arrival_order, one_by_one.arrival_order);
            assert_eq!(batch.highlighted, one_by_one.highlighted);
            let batch = batch.pending_nav_context.unwrap();
            let one_by_one = one_by_one.pending_nav_context.unwrap();
            assert_eq!(batch.selected_paths, one_by_one.selected_paths);
            assert_eq!(batch.focused_path, one_by_one.focused_path);
            assert_eq!(batch.scroll_anchor_path, one_by_one.scroll_anchor_path);
            assert_eq!(
                batch.selection_anchor_path,
                one_by_one.selection_anchor_path
            );
        }
    }

    #[test]
    fn nuevo_apunta_su_historial_a_la_carpeta() {
        let s = FilePaneState::new(p("C:/a"));
        assert_eq!(s.current_dir, p("C:/a"));
        assert_eq!(s.history.current(), Some(p("C:/a").as_path()));
        assert!(s.show_dirs);
        assert!(s.table.filters.is_empty());
    }

    #[test]
    fn delta_de_filas_solo_cubre_una_revision_contigua() {
        let pane = FilePaneState::new(p("C:/a"));
        let initial = pane.entries_revision();
        pane.view_indices_shared();
        let view_recomputes = pane.view_recomputes_for_test();
        let changed = p("C:/a/file.txt");
        pane.entries_rows_changed([changed.clone()]);
        pane.view_indices_shared();
        assert_eq!(pane.view_recomputes_for_test(), view_recomputes);
        assert_eq!(
            pane.entries_rows_changed_since(initial),
            Some(vec![changed])
        );

        let after_delta = pane.entries_revision();
        pane.entries_changed();
        assert_eq!(pane.entries_rows_changed_since(initial), None);
        assert_eq!(pane.entries_rows_changed_since(after_delta), None);
    }

    #[test]
    fn delta_append_coalesce_lotes_y_se_invalida_con_mutaciones_no_append() {
        fn entry(name: &str) -> crate::fs_model::Entry {
            crate::fs_model::Entry {
                name: name.to_owned(),
                path: p(&format!("C:/a/{name}")),
                kind: crate::fs_model::EntryKind::File,
                size: Some(1),
                modified: None,
                created: None,
                hidden: false,
                system: false,
            }
        }

        let mut pane = FilePaneState::new(p("C:/a"));
        pane.entries.extend([entry("a.txt"), entry("b.txt")]);
        pane.entries_changed();
        let initial = pane.entries_revision();

        pane.entries.push(entry("c.txt"));
        pane.entries_appended(2);
        pane.entries.push(entry("d.txt"));
        pane.entries_appended(3);
        assert_eq!(pane.entries_appended_since(initial, 2), Some(4));
        assert_eq!(
            pane.entries_appended_since(pane.entries_revision() - 1, 3),
            Some(4)
        );

        let before_modified = pane.entries_revision();
        pane.entries_rows_changed([p("C:/a/c.txt")]);
        assert_eq!(pane.entries_appended_since(before_modified, 3), None);
    }

    #[test]
    fn navigate_y_back_actualizan_carpeta_e_historial() {
        let mut s = FilePaneState::new(p("C:/a"));
        s.navigate_to(p("C:/a/b"));
        assert_eq!(s.current_dir, p("C:/a/b"));
        let back = s.go_back();
        assert_eq!(back, Some(p("C:/a")));
        assert_eq!(s.current_dir, p("C:/a"));
        let fwd = s.go_forward();
        assert_eq!(fwd, Some(p("C:/a/b")));
    }

    #[test]
    fn navegar_limpia_entries_y_foco() {
        let mut s = FilePaneState::new(p("C:/a"));
        s.focused = Some(3);
        s.selected = vec![1, 2];
        s.navigate_to(p("C:/a/b"));
        assert!(s.entries.is_empty());
        assert!(s.focused.is_none());
        assert!(s.selected.is_empty());
    }

    #[test]
    fn migracion_text_filter_a_table_name_filter() {
        use crate::columns::ColumnKind;
        use crate::filter::ColumnFilter;
        let persist = FilePanePersist {
            current_dir: p("C:/a"),
            sort: SortSpec::default(),
            view: ViewMode::default(),
            show_dirs: true,
            text_filter: Some("informe".into()),
            table: None,
        };
        let s = FilePaneState::from_persist(persist);
        let f = s
            .table
            .filters
            .get(&ColumnKind::Name)
            .expect("filtro de nombre migrado");
        assert_eq!(
            *f,
            ColumnFilter::Text {
                contains: "informe".into(),
                case_sensitive: false
            }
        );
    }

    #[test]
    fn persist_nuevo_usa_table_directamente() {
        use crate::columns::{ColumnKind, TableState};
        let mut table = TableState::default();
        table.toggle_visible(ColumnKind::Created);
        let persist = FilePanePersist {
            current_dir: p("C:/a"),
            sort: SortSpec::default(),
            view: ViewMode::default(),
            show_dirs: true,
            text_filter: None,
            table: Some(table.clone()),
        };
        let s = FilePaneState::from_persist(persist);
        assert_eq!(s.table, table);
    }

    #[test]
    fn persist_path_utf8_keeps_the_legacy_json_string_shape() {
        let persist = FilePanePersist {
            current_dir: PathBuf::from("/home/nico/Documentos"),
            sort: SortSpec::default(),
            view: ViewMode::default(),
            show_dirs: true,
            text_filter: None,
            table: None,
        };

        let json = serde_json::to_value(&persist).unwrap();
        assert_eq!(json["current_dir"], "/home/nico/Documentos");
        let restored: FilePanePersist = serde_json::from_value(json).unwrap();
        assert_eq!(restored.current_dir, persist.current_dir);
    }

    #[cfg(unix)]
    #[test]
    fn persist_non_utf8_path_uses_versioned_native_bytes_without_loss() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        let native_bytes = b"/home/nico/archivos-\xff";
        let persist = FilePanePersist {
            current_dir: PathBuf::from(std::ffi::OsString::from_vec(native_bytes.to_vec())),
            sort: SortSpec::default(),
            view: ViewMode::default(),
            show_dirs: true,
            text_filter: None,
            table: None,
        };

        let json = serde_json::to_value(&persist).unwrap();
        assert_eq!(json["current_dir"]["encoding"], "unix-bytes-v1");
        assert_eq!(
            json["current_dir"]["bytes_hex"],
            "2f686f6d652f6e69636f2f6172636869766f732dff"
        );
        let restored: FilePanePersist = serde_json::from_value(json).unwrap();
        assert_eq!(restored.current_dir.as_os_str().as_bytes(), native_bytes);
    }

    #[cfg(unix)]
    #[test]
    fn persist_rejects_unknown_or_malformed_native_path_encodings() {
        let persist = FilePanePersist {
            current_dir: PathBuf::from("/home/nico"),
            sort: SortSpec::default(),
            view: ViewMode::default(),
            show_dirs: true,
            text_filter: None,
            table: None,
        };
        let mut json = serde_json::to_value(persist).unwrap();
        json["current_dir"] = serde_json::json!({
            "encoding": "unix-bytes-v1",
            "bytes_hex": "not-hex",
        });
        assert!(serde_json::from_value::<FilePanePersist>(json).is_err());
    }

    #[test]
    fn focused_view_entry_respeta_filtro() {
        use crate::columns::ColumnKind;
        use crate::filter::ColumnFilter;
        use crate::fs_model::{Entry, EntryKind};
        use std::collections::BTreeSet;
        let mut s = FilePaneState::new(p("C:/a"));
        let mk = |name: &str| Entry {
            name: name.into(),
            path: PathBuf::from(name),
            kind: EntryKind::File,
            size: Some(1),
            modified: None,
            created: None,
            hidden: false,
            system: false,
        };
        s.entries = vec![mk("a.txt"), mk("b.pdf"), mk("c.txt")];
        // Filtro: solo .txt → vista = [a.txt (idx0), c.txt (idx2)].
        let mut set = BTreeSet::new();
        set.insert("txt".to_string());
        s.table
            .set_filter(ColumnKind::Extension, ColumnFilter::Extensions(set));
        assert_eq!(s.view_indices(), vec![0, 2]);
        // focused = posición 1 en la VISTA → c.txt (no b.pdf).
        s.focused = Some(1);
        assert_eq!(
            s.focused_view_entry().map(|e| e.name.as_str()),
            Some("c.txt")
        );
        // foco fuera de la vista → None.
        s.focused = Some(5);
        assert!(s.focused_view_entry().is_none());
    }

    #[test]
    fn visibilidad_excluye_de_la_vista_y_no_desalinea_seleccion() {
        use crate::filter::VisibilityFlags;
        use crate::fs_model::{Entry, EntryKind};
        let mut s = FilePaneState::new(p("C:/x"));
        let mk = |name: &str, hidden: bool| Entry {
            name: name.into(),
            path: PathBuf::from(format!("C:/x/{name}")),
            kind: EntryKind::File,
            size: Some(1),
            modified: None,
            created: None,
            hidden,
            system: false,
        };
        // El ".oculto" ordena ALFABÉTICAMENTE PRIMERO (idx 0 en entries y, sin filtrar, en la
        // vista). Es justo el caso que disparaba el bug C-1: una fila oculta arriba desplazaba
        // todas las posiciones de selección/foco.
        s.entries = vec![mk(".oculto", true), mk("visible.txt", false)];

        // Con todo visible (default): la vista incluye ambos, ".oculto" en pos 0.
        assert_eq!(s.view_indices(), vec![0, 1]);

        // Esconder los ocultos: la vista YA NO contiene el índice de ".oculto".
        s.set_visibility(VisibilityFlags {
            show_hidden: false,
            show_system: false,
            hide_dotfiles: false,
        });
        let view = s.view_indices();
        assert_eq!(view, vec![1], "el oculto (idx 0) no entra a la vista");

        // Seleccionar la "posición 0" de la vista debe caer sobre la primera entry VISIBLE
        // ("visible.txt"), no sobre el oculto.
        s.select_single(0);
        assert_eq!(
            s.focused_view_entry().map(|e| e.name.as_str()),
            Some("visible.txt"),
            "pos 0 de la vista = primera fila visible, no la oculta"
        );
        assert_eq!(
            s.view_entry_at(0).map(|e| e.name.as_str()),
            Some("visible.txt")
        );
        assert_eq!(s.view_len(), 1);
    }

    #[test]
    fn set_visibility_reacomoda_foco_y_seleccion_fuera_de_rango() {
        use crate::filter::VisibilityFlags;
        use crate::fs_model::{Entry, EntryKind};
        let mut s = FilePaneState::new(p("C:/x"));
        let mk = |name: &str, hidden: bool| Entry {
            name: name.into(),
            path: PathBuf::from(format!("C:/x/{name}")),
            kind: EntryKind::File,
            size: Some(1),
            modified: None,
            created: None,
            hidden,
            system: false,
        };
        // Vista (todo visible): [a.txt(0), b_oculto.txt(1), c.txt(2)].
        s.entries = vec![
            mk("a.txt", false),
            mk("b_oculto.txt", true),
            mk("c.txt", false),
        ];
        s.select_single(2); // foco/selección en la última (c.txt)
        assert_eq!(s.focused, Some(2));

        // Esconder ocultos → vista pasa a [a.txt, c.txt] (len 2). La pos 2 ya no existe: el
        // foco se clampa a la última válida (1 = c.txt) y la selección descarta lo inválido.
        s.set_visibility(VisibilityFlags {
            show_hidden: false,
            show_system: false,
            hide_dotfiles: false,
        });
        assert_eq!(s.view_len(), 2);
        assert_eq!(s.focused, Some(1));
        assert!(s.selected.iter().all(|&p| p < 2));
        assert_eq!(
            s.focused_view_entry().map(|e| e.name.as_str()),
            Some("c.txt")
        );
    }

    #[test]
    fn highlighted_set_y_clear() {
        let mut s = FilePaneState::new(p("D:/x"));
        let path = p("D:/x/a.txt");
        s.highlighted.insert(path.clone());
        assert!(s.is_highlighted(&path));
        s.clear_highlight();
        assert!(!s.is_highlighted(&path));
    }

    #[test]
    fn view_al_final_conserva_llegadas_tras_expirar_resaltado() {
        use crate::fs_model::{Entry, EntryKind};
        let mut s = FilePaneState::new(p("D:/x"));
        let mk = |name: &str| Entry {
            name: name.into(),
            path: PathBuf::from(format!("D:/x/{name}")),
            kind: EntryKind::File,
            size: None,
            modified: None,
            created: None,
            hidden: false,
            system: false,
        };
        s.entries = vec![mk("a"), mk("b"), mk("c")];
        assert_eq!(s.view_indices(), vec![0, 1, 2]);
        s.group_new_at_end = true;
        s.record_arrivals(&[p("D:/x/c"), p("D:/x/b")]);
        s.select_arrivals(&[p("D:/x/c"), p("D:/x/b")]);
        assert_eq!(s.view_indices(), vec![0, 2, 1]);
        s.sync_highlighted(|_| false);
        assert_eq!(s.view_indices(), vec![0, 2, 1]);
        s.reset_display_order();
        assert_eq!(s.view_indices(), vec![0, 1, 2]);
    }

    #[test]
    fn select_arrivals_resalta_y_selecciona_por_posicion_de_vista() {
        use crate::fs_model::{Entry, EntryKind};
        let mut s = FilePaneState::new(p("D:/x"));
        let mk = |name: &str| Entry {
            name: name.into(),
            path: PathBuf::from(format!("D:/x/{name}")),
            kind: EntryKind::File,
            size: None,
            modified: None,
            created: None,
            hidden: false,
            system: false,
        };
        // Vista ordenada alfabéticamente: a(0), b(1), c(2).
        s.entries = vec![mk("a"), mk("b"), mk("c")];
        // Llegan "b" y "c" (Created). En orden alfabético caen en pos 1 y 2.
        let n = s.select_arrivals(&[p("D:/x/c"), p("D:/x/b")]);
        assert_eq!(n, 2);
        let mut sel = s.selected.clone();
        sel.sort_unstable();
        assert_eq!(sel, vec![1, 2], "posiciones de vista de b y c");
        assert!(s.is_highlighted(&p("D:/x/b")));
        assert!(s.is_highlighted(&p("D:/x/c")));
        // El foco quedó en la última posición seleccionada (para el scroll).
        assert_eq!(s.focused, s.selected.last().copied());
    }

    #[test]
    fn select_arrivals_al_final_selecciona_las_ultimas_posiciones() {
        use crate::fs_model::{Entry, EntryKind};
        let mut s = FilePaneState::new(p("D:/x"));
        let mk = |name: &str| Entry {
            name: name.into(),
            path: PathBuf::from(format!("D:/x/{name}")),
            kind: EntryKind::File,
            size: None,
            modified: None,
            created: None,
            hidden: false,
            system: false,
        };
        s.entries = vec![mk("a"), mk("b"), mk("c")];
        // Con "agrupar al final", el nuevo ("a", que ordenaría primero) cae al final de la vista.
        s.group_new_at_end = true;
        s.record_arrivals(&[p("D:/x/a")]);
        let n = s.select_arrivals(&[p("D:/x/a")]);
        assert_eq!(n, 1);
        // Vista con a al final: [b, c, a] → "a" en la última posición (2).
        assert_eq!(s.selected, vec![2]);
        assert_eq!(s.focused, Some(2));
    }

    #[test]
    fn select_arrivals_ignora_los_ocultos_por_filtro() {
        use crate::columns::ColumnKind;
        use crate::filter::ColumnFilter;
        use crate::fs_model::{Entry, EntryKind};
        use std::collections::BTreeSet;
        let mut s = FilePaneState::new(p("D:/x"));
        let mk = |name: &str| Entry {
            name: name.into(),
            path: PathBuf::from(format!("D:/x/{name}")),
            kind: EntryKind::File,
            size: None,
            modified: None,
            created: None,
            hidden: false,
            system: false,
        };
        s.entries = vec![mk("a.txt"), mk("b.pdf")];
        // Filtro: solo .txt → la vista es [a.txt].
        let mut set = BTreeSet::new();
        set.insert("txt".to_string());
        s.table
            .set_filter(ColumnKind::Extension, ColumnFilter::Extensions(set));
        // Llega "b.pdf" (oculto por el filtro): se resalta pero NO se selecciona (no está en vista).
        let n = s.select_arrivals(&[p("D:/x/b.pdf")]);
        assert_eq!(
            n, 0,
            "el nuevo oculto no entra a la vista, no se selecciona"
        );
        assert!(s.is_highlighted(&p("D:/x/b.pdf")));
        assert!(s.selected.is_empty(), "no se tocó la selección");
    }

    #[test]
    fn sync_highlighted_quita_las_que_ya_no_estan_frescas() {
        let mut s = FilePaneState::new(p("D:/x"));
        s.highlighted.insert(p("D:/x/a"));
        s.highlighted.insert(p("D:/x/b"));
        // El watcher dice: "a" sigue fresca, "b" ya venció.
        s.sync_highlighted(|path| path == p("D:/x/a").as_path());
        assert!(s.is_highlighted(&p("D:/x/a")));
        assert!(!s.is_highlighted(&p("D:/x/b")));
    }

    /// I-1: con 5.000 llegadas la pasada consulta el predicado UNA vez por ruta resaltada
    /// (O(|highlighted|)); el costo de cada consulta lo fija el índice del watcher (O(1)).
    #[test]
    fn sync_highlighted_consulta_una_vez_por_ruta() {
        let mut s = FilePaneState::new(p("D:/x"));
        for i in 0..5_000 {
            s.highlighted.insert(p(&format!("D:/x/f{i:05}")));
        }
        let calls = std::cell::Cell::new(0usize);
        s.sync_highlighted(|path| {
            calls.set(calls.get() + 1);
            !path.to_string_lossy().ends_with('7')
        });
        assert_eq!(calls.get(), 5_000);
        assert_eq!(s.highlighted.len(), 4_500);
    }

    #[test]
    fn view_indices_sin_filtro_es_identidad() {
        use crate::fs_model::{Entry, EntryKind};
        let mut s = FilePaneState::new(p("C:/a"));
        let mk = |name: &str| Entry {
            name: name.into(),
            path: PathBuf::from(name),
            kind: EntryKind::File,
            size: Some(1),
            modified: None,
            created: None,
            hidden: false,
            system: false,
        };
        s.entries = vec![mk("a"), mk("b")];
        assert_eq!(s.view_indices(), vec![0, 1]);
    }

    #[test]
    fn view_cache_reusa_y_se_invalida() {
        let mut p = pane_n(50);
        // 1ª llamada: calcula. 2ª sin mutar: mismo resultado y NO recalcula.
        let a = p.view_indices();
        assert_eq!(a.len(), 50);
        assert_eq!(p.view_recomputes_for_test(), 1, "una sola vez");
        let _b = p.view_indices();
        assert_eq!(
            p.view_recomputes_for_test(),
            1,
            "2ª llamada sirve del caché"
        );

        // Cambiar el sort invalida (la firma incluye el sort).
        p.sort = crate::fs_model::SortSpec {
            key: crate::fs_model::SortKey::Name,
            ascending: false,
            dirs_first: true,
        };
        let _c = p.view_indices();
        assert_eq!(
            p.view_recomputes_for_test(),
            2,
            "el cambio de sort recalcula"
        );

        // Agregar una entry (cambia el len) invalida.
        p.entries.push(crate::fs_model::Entry {
            name: "zzz.txt".into(),
            path: std::path::PathBuf::from("C:/zzz.txt"),
            kind: crate::fs_model::EntryKind::File,
            size: Some(1),
            modified: None,
            created: None,
            hidden: false,
            system: false,
        });
        let d = p.view_indices();
        assert_eq!(d.len(), 51);
        assert_eq!(p.view_recomputes_for_test(), 3, "agregar entry recalcula");
    }

    #[test]
    fn consulta_cache_de_vista_nunca_dispara_ordenamiento() {
        let mut pane = pane_n(20);
        assert!(pane.cached_view_indices_shared().is_none());
        assert_eq!(pane.view_recomputes_for_test(), 0);
        let view = pane.view_indices_shared();
        assert!(Arc::ptr_eq(
            &view,
            &pane.cached_view_indices_shared().unwrap()
        ));
        pane.sort.ascending = !pane.sort.ascending;
        assert!(pane.cached_view_indices_shared().is_none());
        assert_eq!(
            pane.view_recomputes_for_test(),
            1,
            "consultar no ordena de nuevo"
        );
    }

    #[test]
    fn vista_compartida_reutiliza_allocation_y_se_invalida_por_revision() {
        let mut pane = pane_n(20);
        let first = pane.view_indices_shared();
        let second = pane.view_indices_shared();
        assert!(
            Arc::ptr_eq(&first, &second),
            "cache hit comparte el mismo buffer"
        );
        assert_eq!(first.as_ref(), pane.view_indices().as_slice());

        pane.sort.ascending = !pane.sort.ascending;
        let after_sort = pane.view_indices_shared();
        assert!(
            !Arc::ptr_eq(&first, &after_sort),
            "cambio de orden invalida el buffer"
        );
        assert_eq!(after_sort.len(), 20);
        assert_eq!(pane.view_recomputes_for_test(), 2);
    }

    #[test]
    fn view_cache_invalida_por_filtro_y_group_flag() {
        use crate::columns::ColumnKind;
        use crate::filter::ColumnFilter;
        let mut p = pane_n(10);
        let _ = p.view_indices();
        let base = p.view_recomputes_for_test();
        // Cambiar un filtro invalida.
        p.table.set_filter(
            ColumnKind::Name,
            ColumnFilter::Text {
                contains: "f1".into(),
                case_sensitive: false,
            },
        );
        let _ = p.view_indices();
        assert_eq!(p.view_recomputes_for_test(), base + 1);
        // Toggle group_new_at_end invalida.
        p.group_new_at_end = !p.group_new_at_end;
        let _ = p.view_indices();
        assert_eq!(p.view_recomputes_for_test(), base + 2);
    }

    #[test]
    fn clone_no_arrastra_cache_viejo() {
        let p = pane_n(5);
        let _ = p.view_indices(); // llena el caché del original
        let mut c = p.clone();
        // Mutar el clon y pedir su vista: debe reflejar SU estado, no el caché del original.
        c.entries.clear();
        assert_eq!(c.view_indices().len(), 0);
        // El original sigue intacto.
        assert_eq!(p.view_indices().len(), 5);
    }

    fn pane_n(n: usize) -> FilePaneState {
        use crate::fs_model::{Entry, EntryKind};
        let mk = |name: &str| Entry {
            name: name.into(),
            path: PathBuf::from(name),
            kind: EntryKind::File,
            size: Some(1),
            modified: None,
            created: None,
            hidden: false,
            system: false,
        };
        let mut p = FilePaneState::new(PathBuf::from("C:/"));
        p.entries = (0..n).map(|i| mk(&format!("f{i}.txt"))).collect();
        p
    }

    /// El append extiende la vista vigente por búsqueda binaria; debe dar EXACTAMENTE lo mismo
    /// que recalcularla (orden, empates estables, carpetas primero, ocultos y orden inverso).
    #[test]
    fn append_intercala_la_vista_igual_que_recalcularla() {
        use crate::fs_model::{Entry, EntryKind, SortKey};
        let mk = |name: &str, kind: EntryKind, size: u64, hidden: bool| Entry {
            name: name.into(),
            path: PathBuf::from("C:/x").join(name),
            kind,
            size: Some(size),
            modified: None,
            created: None,
            hidden,
            system: false,
        };
        let names = [
            "b.txt", "A.txt", "c", "a.txt", "Zeta", "m.md", "B.TXT", "ñ.txt", "_x", "d", "k.bin",
        ];
        for (key, ascending, dirs_first) in [
            (SortKey::Name, true, true),
            (SortKey::Name, false, false),
            (SortKey::Size, true, true),
            (SortKey::Extension, false, true),
        ] {
            let mut pane = FilePaneState::new(PathBuf::from("C:/x"));
            pane.sort = SortSpec {
                key,
                ascending,
                dirs_first,
            };
            for (i, name) in names.iter().enumerate() {
                let start = pane.entries.len();
                // Tamaños repetidos fuerzan empates; algunas carpetas y una oculta.
                let kind = if i % 4 == 2 {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                };
                pane.entries.push(mk(name, kind, (i % 3) as u64, i == 5));
                if i % 3 == 0 {
                    pane.entries
                        .push(mk(&format!("extra{i}.txt"), EntryKind::File, 1, false));
                }
                // Materializar la vista previa para que el append la extienda.
                if i % 2 == 0 {
                    let _ = pane.view_indices_shared();
                }
                pane.entries_appended(start);
                let incremental = pane.view_indices();
                assert_eq!(
                    incremental,
                    pane.compute_view_indices(pane.group_new_at_end),
                    "{key:?} asc={ascending} dirs={dirs_first} tras {name}"
                );
            }
        }
    }

    #[test]
    fn append_no_reordena_si_hay_vista_valida() {
        let mut pane = pane_n(1000);
        pane.entries_changed();
        let _ = pane.view_indices_shared();
        let before = pane.view_recomputes_for_test();
        pane.entries.push(crate::fs_model::Entry {
            name: "f500a.txt".into(),
            path: PathBuf::from("f500a.txt"),
            kind: crate::fs_model::EntryKind::File,
            size: Some(1),
            modified: None,
            created: None,
            hidden: false,
            system: false,
        });
        pane.entries_appended(1000);
        // La vista quedó lista sin pasar por el ordenamiento completo.
        assert!(pane.cached_view_indices_shared().is_some());
        assert_eq!(pane.view_recomputes_for_test(), before + 1);
        let view = pane.view_indices();
        assert_eq!(view, pane.compute_view_indices(false));
    }

    #[test]
    fn historial_restaura_contexto_por_ruta_y_descarta_ausentes() {
        let mut pane = pane_n(4);
        pane.selected = vec![1, 2];
        pane.focused = Some(2);
        pane.anchor = Some(2);
        pane.set_scroll_top_position(3);
        pane.table.set_width(ColumnKind::Name, 377.0);
        pane.table.set_filter(
            ColumnKind::Name,
            ColumnFilter::Text {
                contains: "f".into(),
                case_sensitive: false,
            },
        );
        pane.set_visual_filter(Some("f".into()));

        pane.navigate_to(PathBuf::from("C:/b"));
        pane.entries = pane_n(2).entries;
        pane.entries_changed();

        assert_eq!(pane.go_back(), Some(PathBuf::from("C:/")));
        // f2 desapareció y el orden cambió mientras no estábamos en la carpeta.
        let old = pane_n(4).entries;
        pane.entries = vec![old[3].clone(), old[1].clone(), old[0].clone()];
        pane.entries_changed();
        assert!(pane.apply_pending_nav_context());

        assert_eq!(pane.selected, vec![1], "solo sobrevive f1 por su ruta");
        assert_eq!(pane.focused, Some(1), "el foco ausente cae en la selección");
        assert_eq!(
            pane.restored_scroll_row,
            Some(2),
            "f3 vuelve al borde superior"
        );
        assert_eq!(pane.visual_filter.as_deref(), Some("f"));
        assert_eq!(pane.table.columns[0].width, 377.0);
        assert!(pane.table.filters.contains_key(&ColumnKind::Name));
    }

    #[test]
    fn visual_filter_oculta_sin_desalinear_foco_ni_seleccion() {
        let mut p = pane_n(4);
        p.entries[0].name = "alpha.txt".into();
        p.entries[1].name = "beta.txt".into();
        p.entries[2].name = "beta-nota.txt".into();
        p.entries[3].name = "gamma.txt".into();
        // El foco queda en una coincidencia que cambia de posición al esconder filas.
        p.select_single(1);

        p.set_visual_filter(Some("beta".into()));
        assert_eq!(p.view_len(), 2);
        assert_eq!(p.focused_view_entry().unwrap().name, "beta-nota.txt");
        assert_eq!(
            p.selected,
            vec![0],
            "la selección se conserva por ruta visible"
        );
        assert_eq!(
            p.view_entry_at(p.selected[0]).unwrap().name,
            "beta-nota.txt"
        );

        p.set_visual_filter(None);
        assert_eq!(p.view_len(), 4);
        assert_eq!(p.focused_view_entry().unwrap().name, "beta-nota.txt");
    }

    #[test]
    fn sel_single_fija_ancla() {
        let mut p = pane_n(5);
        p.select_single(2);
        assert_eq!(p.selected, vec![2]);
        assert_eq!(p.focused, Some(2));
        assert_eq!(p.anchor, Some(2));
        p.select_single(4);
        assert_eq!(p.selected, vec![4]);
        assert_eq!(p.anchor, Some(4));
    }

    #[test]
    fn sel_toggle_agrega_y_quita() {
        let mut p = pane_n(5);
        p.select_single(1);
        p.select_toggle(3);
        let mut s = p.selected.clone();
        s.sort_unstable();
        assert_eq!(s, vec![1, 3]);
        assert_eq!(p.focused, Some(3));
        p.select_toggle(1);
        assert_eq!(p.selected, vec![3]);
    }

    #[test]
    fn sel_range_normaliza_y_no_mueve_ancla() {
        let mut p = pane_n(6);
        p.select_single(4);
        p.select_range_to(1);
        let mut s = p.selected.clone();
        s.sort_unstable();
        assert_eq!(s, vec![1, 2, 3, 4]);
        assert_eq!(p.anchor, Some(4));
        assert_eq!(p.focused, Some(1));
    }

    #[test]
    fn sel_range_sin_ancla_es_single() {
        let mut p = pane_n(5);
        // sin ancla previa
        p.select_range_to(2);
        assert_eq!(p.selected, vec![2]);
        assert_eq!(p.anchor, Some(2));
    }

    #[test]
    fn sel_rect_reemplaza_o_suma() {
        let mut p = pane_n(6);
        p.select_single(0);
        p.select_rect(&[2, 3], false);
        let mut s = p.selected.clone();
        s.sort_unstable();
        assert_eq!(s, vec![2, 3]);
        p.select_rect(&[5], true);
        let mut s = p.selected.clone();
        s.sort_unstable();
        assert_eq!(s, vec![2, 3, 5]);
    }

    #[test]
    fn sel_all_toma_la_vista() {
        let mut p = pane_n(4);
        p.select_all();
        let mut s = p.selected.clone();
        s.sort_unstable();
        assert_eq!(s, vec![0, 1, 2, 3]);
    }

    #[test]
    fn clear_selection_vacia_seleccion_y_ancla() {
        let mut p = pane_n(5);
        p.select_single(2);
        assert_eq!(p.selected, vec![2]);
        assert_eq!(p.anchor, Some(2));
        p.clear_selection();
        assert!(p.selected.is_empty());
        assert_eq!(p.anchor, None);
    }

    #[test]
    fn move_focus_extend_shift_extiende_desde_ancla() {
        let mut p = pane_n(6);
        p.select_single(2);
        p.move_focus_extend(1, true);
        let mut s = p.selected.clone();
        s.sort_unstable();
        assert_eq!(s, vec![2, 3]);
        p.move_focus_extend(1, true);
        let mut s = p.selected.clone();
        s.sort_unstable();
        assert_eq!(s, vec![2, 3, 4]);
        assert_eq!(p.anchor, Some(2));
    }

    #[test]
    fn move_focus_extend_sin_shift_es_single() {
        let mut p = pane_n(6);
        p.select_single(2);
        p.move_focus_extend(1, false);
        assert_eq!(p.selected, vec![3]);
        assert_eq!(p.anchor, Some(3));
    }

    #[test]
    fn focus_page_avanza_y_clampa() {
        let mut p = pane_n(100);
        p.select_single(0);
        // PageDown (1 página de 20) desde 0 → 20.
        p.focus_page(1, 20, false);
        assert_eq!(p.focused, Some(20));
        assert_eq!(p.selected, vec![20]);
        // Otra página → 40.
        p.focus_page(1, 20, false);
        assert_eq!(p.focused, Some(40));
        // PageUp dos páginas → 0.
        p.focus_page(-2, 20, false);
        assert_eq!(p.focused, Some(0));
        // PageUp más allá del inicio: clampa a 0.
        p.focus_page(-5, 20, false);
        assert_eq!(p.focused, Some(0));
        // PageDown enorme: clampa al último.
        p.focus_page(10, 20, false);
        assert_eq!(p.focused, Some(99));
    }

    #[test]
    fn focus_home_y_end() {
        let mut p = pane_n(100);
        p.select_single(40);
        p.focus_end(false);
        assert_eq!(p.focused, Some(99));
        assert_eq!(p.selected, vec![99]);
        p.focus_home(false);
        assert_eq!(p.focused, Some(0));
        assert_eq!(p.selected, vec![0]);
    }

    #[test]
    fn shift_end_extiende_desde_ancla() {
        let mut p = pane_n(100);
        // Ancla en 5.
        p.select_single(5);
        // Shift+End → selección 5..=99 (50 entradas… en realidad 95).
        p.focus_end(true);
        let mut s = p.selected.clone();
        s.sort_unstable();
        assert_eq!(s.first(), Some(&5));
        assert_eq!(s.last(), Some(&99));
        assert_eq!(s.len(), 95);
        assert_eq!(p.anchor, Some(5));
        assert_eq!(p.focused, Some(99));
    }

    #[test]
    fn shift_page_extiende_por_bloques() {
        let mut p = pane_n(100);
        p.select_single(10);
        // Shift+PageDown (página=20) → ancla 10, foco 30, selección 10..=30.
        p.focus_page(1, 20, true);
        let mut s = p.selected.clone();
        s.sort_unstable();
        assert_eq!(s.first(), Some(&10));
        assert_eq!(s.last(), Some(&30));
        assert_eq!(p.anchor, Some(10));
    }

    #[test]
    fn ctrl_flecha_mueve_foco_sin_tocar_seleccion() {
        let mut p = pane_n(100);
        p.select_single(40);
        assert_eq!(p.selected, vec![40]);
        // Ctrl+↓: el foco baja pero la selección NO cambia.
        p.move_focus_keep(1);
        assert_eq!(p.focused, Some(41));
        assert_eq!(p.selected, vec![40], "Ctrl+↓ no toca la selección");
        assert_eq!(p.anchor, Some(40), "ni el ancla");
        // Ctrl+↑ por debajo de 0 clampa.
        p.move_focus_keep(-100);
        assert_eq!(p.focused, Some(0));
        assert_eq!(p.selected, vec![40]);
    }

    #[test]
    fn ops_clampean_a_la_vista() {
        let mut p = pane_n(3);
        p.select_single(99);
        assert_eq!(p.focused, Some(2));
        assert_eq!(p.selected, vec![2]);
    }

    #[test]
    fn ancla_se_limpia_al_navegar() {
        let mut p = pane_n(3);
        p.select_single(1);
        assert_eq!(p.anchor, Some(1));
        p.navigate_to(PathBuf::from("C:/otra"));
        assert_eq!(p.anchor, None);
        assert!(p.selected.is_empty());
    }

    #[test]
    fn persist_round_trip_conserva_lo_serializable() {
        let mut s = FilePaneState::new(p("C:/a"));
        s.show_dirs = false;
        let restored = FilePaneState::from_persist(s.to_persist());
        assert_eq!(restored.current_dir, p("C:/a"));
        assert!(!restored.show_dirs);
        // El historial se reinicia apuntando a la carpeta.
        assert_eq!(restored.history.current(), Some(p("C:/a").as_path()));
    }
}
