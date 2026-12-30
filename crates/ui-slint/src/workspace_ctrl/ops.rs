// Naygo — WorkspaceCtrl: operaciones de archivo (copiar/mover/pegar/borrar/renombrar/deshacer).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;

/// Decide un pegado fuera de UI. Conserva el error real de `try_exists`: un destino inaccesible
/// nunca se interpreta como libre para crear un archivo con otro nombre.
fn decide_paste_worker(
    content: &naygo_core::clipboard::ClipboardContent,
    dir: &Path,
    settings: &naygo_core::config::Settings,
    now_secs: u64,
) -> Result<naygo_core::clipboard::PastePlan, String> {
    let probe_error = std::cell::RefCell::new(None);
    let plan =
        naygo_core::clipboard::decide_paste(content, dir, settings, now_secs, &|candidate| {
            match candidate.try_exists() {
                Ok(exists) => exists,
                Err(error) => {
                    let mut stored_error = probe_error.borrow_mut();
                    if stored_error.is_none() {
                        *stored_error = Some(format!("{}: {error}", candidate.display()));
                    }
                    false
                }
            }
        });
    probe_error.into_inner().map_or(Ok(plan), Err)
}

/// Lee el portapapeles y decide el pegado en un único worker; el propietario externo del clipboard
/// puede tardar al materializar formatos diferidos, así que ninguna llamada del SO corre en UI.
fn spawn_paste_target_probe<F>(
    dir: PathBuf,
    settings: naygo_core::config::Settings,
    now_secs: u64,
    read_clipboard: F,
) -> std::io::Result<std::sync::mpsc::Receiver<Result<naygo_core::clipboard::PastePlan, String>>>
where
    F: FnOnce() -> naygo_core::clipboard::ClipboardContent + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("paste-target-probe".into())
        .spawn(move || {
            let content = read_clipboard();
            let result = decide_paste_worker(&content, &dir, &settings, now_secs);
            let _ = tx.send(result);
        })?;
    Ok(rx)
}

/// Consulta colisiones en worker y conserva errores de acceso como fallo, nunca como destino libre.
fn first_collision_worker(
    paths: &[PathBuf],
    dest: &Path,
    cancel: &naygo_core::CancellationToken,
) -> Result<bool, String> {
    for source in paths {
        if cancel.is_cancelled() {
            return Err("consulta cancelada".to_string());
        }
        let Some(name) = source.file_name() else {
            continue;
        };
        let candidate = dest.join(name);
        match candidate.try_exists() {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(error) => return Err(format!("{}: {error}", candidate.display())),
        }
    }
    Ok(false)
}

impl WorkspaceCtrl {
    /// El id del panel Files activo (o el primer Files), para dirigir navegaciones desde
    /// paneles auxiliares (un Tree/Favoritos activo no es un Files).
    pub(super) fn active_files_id(&self) -> Option<PaneId> {
        let active = self.ws.active_id();
        if let Some(a) = active {
            if self.ws.pane(a).map(|p| p.purpose) == Some(PanePurpose::Files) {
                return Some(a);
            }
        }
        // El activo no es un panel Files (p. ej. el Árbol): usar el ÚLTIMO Files activo (el que
        // el usuario venía usando), si todavía existe; si no, el primer Files que haya.
        if let Some(last) = self.last_active_files {
            if self.ws.pane(last).map(|p| p.purpose) == Some(PanePurpose::Files) {
                return Some(last);
            }
        }
        self.ws.files_panes().first().copied()
    }

    /// Carpeta del panel Files activo (destino de pegar/nuevo). None si no hay Files.
    pub fn active_dir(&self) -> Option<PathBuf> {
        self.ws.active_files().map(|f| f.current_dir.clone())
    }

    /// Rutas reales de los ítems SELECCIONADOS del panel Files activo (o, si no hay
    /// selección, el ítem enfocado). Vacío si no hay nada. Para las operaciones de archivo.
    pub fn selected_paths(&self) -> Vec<PathBuf> {
        match self.ws.active_id() {
            Some(id) => self.selected_paths_of(id),
            None => Vec::new(),
        }
    }

    /// Rutas seleccionadas (o la enfocada si no hay selección) del panel `id` CONCRETO, sin
    /// depender de cuál esté activo. Lo usa el arrastre entre paneles: el origen es el panel donde
    /// nació el gesto, no el activo (si no, arrastrar desde un panel inactivo no movía nada y
    /// obligaba a un clic extra para activarlo primero). Vacío si `id` no es un panel Files.
    pub fn selected_paths_of(&self, id: PaneId) -> Vec<PathBuf> {
        // La vista profunda usa otra fuente de filas; el foco/selección de FilePaneState
        // pertenece a la lista normal y nunca debe convertirse en rutas operables aquí.
        if self.is_deep_active(id) {
            return Vec::new();
        }
        if self
            .ws
            .pane(id)
            .is_some_and(|p| p.purpose == PanePurpose::Basket)
        {
            return self.basket_action_paths();
        }
        let Some(f) = self.ws.pane(id).and_then(|p| p.files.as_ref()) else {
            return Vec::new();
        };
        let view = f.view_indices();
        let mut out: Vec<PathBuf> = f
            .selected
            .iter()
            .filter_map(|&pos| view.get(pos).and_then(|&real| f.entries.get(real)))
            .map(|e| e.path.clone())
            .collect();
        if out.is_empty() {
            if let Some(e) = f.focused_view_entry() {
                out.push(e.path.clone());
            }
        }
        out
    }

    // --- Gestos de operaciones de archivo (delegan en OpsCtrl) ---

    /// Copiar la selección al portapapeles (limpia el corte).
    pub fn op_copy(&mut self) {
        let paths = self.operation_sources();
        if !paths.is_empty() {
            self.ops.set_copy(&paths);
        }
    }

    /// Duplica la selección en su misma carpeta. La desambiguación y el recorrido del árbol se
    /// resuelven en el worker del core; este controlador no toca disco en el hilo UI.
    pub fn op_duplicate(&mut self) -> bool {
        let paths = self.operation_sources();
        if paths.is_empty() {
            return false;
        }
        let req = naygo_core::ops::OpRequest {
            kind: naygo_core::ops::OpKind::Duplicate,
            sources: paths,
            dest_dir: None,
            conflict: naygo_core::ops::ConflictPolicy::Overwrite,
            guards: Vec::new(),
        };
        self.ensure_ops_pane();
        self.ops
            .start_op(req, self.config.t("action.duplicate"), true);
        true
    }

    /// Cortar la selección (marca corte visual).
    pub fn op_cut(&mut self) {
        let paths = self.operation_sources();
        if !paths.is_empty() {
            self.ops.set_cut(&paths);
        }
    }

    /// Pegar en la carpeta activa los archivos del portapapeles. Devuelve true si arrancó
    /// una operación (para reactivar el timer). El pegado de texto/imagen se cablea con el
    /// modal PastePreview (fase de diálogos); aquí solo archivos.
    /// Pega el contenido del portapapeles en la carpeta activa. Reusa `core::clipboard::
    /// decide_paste`, que decide según el contenido + Settings: archivos → transferencia;
    /// TEXTO → crea un .txt (nombre/extensión configurables); IMAGEN → crea un .png/.jpg
    /// (nombre/formato configurables). Antes solo manejaba archivos (el texto/imagen no hacían
    /// nada). Por ahora escribe directo (sin el modal de confirmación de nombre de egui).
    pub fn op_paste(&mut self) -> bool {
        let Some(dir) = self.active_dir() else {
            return false;
        };
        if self.paste_probe.is_some() {
            crate::logging::breadcrumb(
                "op_paste: consulta de destino ocupada; nuevo pegado descartado",
            );
            self.pending_paste_probe_error = Some("consulta de destino ocupada".to_string());
            return true;
        }
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let settings = self.config.settings.clone();
        let worker_dir = dir.clone();
        let clipboard_io = match self.ops.clipboard_io_handle() {
            Ok(clipboard_io) => clipboard_io,
            Err(error) => {
                self.pending_paste_probe_error = Some(error);
                return true;
            }
        };
        let rx = match spawn_paste_target_probe(worker_dir, settings, now_secs, move || {
            clipboard_io.read()
        }) {
            Ok(rx) => rx,
            Err(error) => {
                self.pending_paste_probe_error = Some(error.to_string());
                return true;
            }
        };
        self.paste_probe = Some((dir, rx));
        true
    }

    /// Drena la decisión asíncrona del pegado y arranca la acción con el destino capturado al
    /// invocarla. Devuelve `false` mientras el worker siga pendiente para mantener vivo el tick.
    pub fn pump_paste_probe(&mut self) -> bool {
        let Some((_, rx)) = self.paste_probe.as_ref() else {
            return true;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("worker de consulta desconectado".to_string())
            }
        };
        let (dir, _) = self.paste_probe.take().expect("probe existente");
        let plan = match result {
            Ok(plan) => plan,
            Err(error) => {
                self.pending_paste_probe_error = Some(error);
                return true;
            }
        };
        self.apply_paste_plan(dir, plan);
        true
    }

    pub fn take_paste_probe_error(&mut self) -> Option<String> {
        self.pending_paste_probe_error.take()
    }

    fn apply_paste_plan(&mut self, dir: PathBuf, plan: naygo_core::clipboard::PastePlan) -> bool {
        use naygo_core::clipboard::PastePlan;
        match plan {
            PastePlan::Transfer { paths, cut } => {
                if paths.is_empty() {
                    return false;
                }
                let label = if cut {
                    self.config.t("ops.file_kind_move")
                } else {
                    self.config.t("ops.file_kind_copy")
                };
                let req = naygo_core::ops::transfer(cut, paths, dir);
                self.ensure_ops_pane();
                self.ops.start_op(req, label, true);
                self.ops.clear_cut();
                true
            }
            PastePlan::CreateText { path, body } => {
                self.paste_write_or_confirm(&dir, &path, body.into_bytes())
            }
            PastePlan::CreateImage { path, fmt, img } => {
                match naygo_core::clipboard::encode::encode_image(
                    &img,
                    fmt,
                    self.config.settings.paste_jpg_quality,
                ) {
                    Ok(bytes) => self.paste_write_or_confirm(&dir, &path, bytes),
                    Err(_) => false,
                }
            }
            PastePlan::Nothing => false,
        }
    }

    /// Abre el selector del historial interno; sus entradas ya están en memoria.
    pub fn op_paste_history(&mut self) -> bool {
        self.ops.open_clipboard_history()
    }

    /// Pega una entrada del historial mediante el mismo motor cancelable usado por Ctrl+V.
    pub fn paste_history_entry(&mut self, index: usize) -> bool {
        let Some(dir) = self.active_dir() else {
            self.ops.pending_dialog = None;
            return false;
        };
        let Some(entry) = self.ops.take_clipboard_history_entry(index) else {
            return false;
        };
        let label = if entry.cut {
            self.config.t("ops.file_kind_move")
        } else {
            self.config.t("ops.file_kind_copy")
        };
        let req = naygo_core::ops::transfer(entry.cut, entry.paths, dir);
        self.ensure_ops_pane();
        self.ops.start_op(req, label, true);
        if entry.cut {
            self.ops.clear_cut();
        }
        true
    }

    /// Escribe el archivo pegado en `path` (en un hilo worker: el `fs::write` no bloquea la UI
    /// y un fallo se reporta con toast), o —si `Settings.paste_confirm` está activo— abre el
    /// modal de confirmación de nombre (NameInput con purpose Paste) con el nombre propuesto
    /// editable; al confirmar, `name_confirm` escribe los `bytes` con el nombre elegido (también
    /// en worker).
    fn paste_write_or_confirm(
        &mut self,
        dir: &std::path::Path,
        path: &std::path::Path,
        bytes: Vec<u8>,
    ) -> bool {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ext = path
            .extension()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if self.config.settings.paste_confirm {
            self.ops.pending_dialog = Some(crate::ops_ctrl::OpDialog::NameInput {
                purpose: crate::ops_ctrl::NamePurpose::Paste { ext, bytes },
                dir: dir.to_path_buf(),
                buf: stem,
            });
            true
        } else {
            // Escritura en un hilo worker (un disco lento/lleno o un share de red no congelan
            // la UI). Si falla, `pump_ops` deja el error para que la UI lo anuncie con un toast
            // (antes `fs::write(...).is_ok()` lo tragaba en silencio).
            self.ops.spawn_paste_write(path.to_path_buf(), bytes);
            true
        }
    }

    /// Recibe rutas externas soltadas (drag&drop OLE, Fase 5D) sobre el panel `dest`: copia
    /// (o mueve si `move_`) a su carpeta, reusando el engine de operaciones de F3 (con sus
    /// diálogos de conflicto, panel de progreso y cancelación). No-op si el panel no es Files o
    /// no hay rutas. Devuelve true si arrancó la operación.
    #[allow(dead_code)]
    pub fn drop_external(
        &mut self,
        dest: PaneId,
        sources: Vec<std::path::PathBuf>,
        move_hint: bool,
        copy_forced: bool,
    ) -> bool {
        self.drop_external_with_staging(dest, sources, move_hint, copy_forced, None)
    }

    /// Variante del drop externo que conserva un staging virtual hasta el terminal de la op.
    pub fn drop_external_with_staging(
        &mut self,
        dest: PaneId,
        sources: Vec<std::path::PathBuf>,
        move_hint: bool,
        copy_forced: bool,
        staging: Option<naygo_platform::drop_target::StagedDrop>,
    ) -> bool {
        if sources.is_empty() {
            return false;
        }
        let Some(dir) = self
            .ws
            .pane(dest)
            .and_then(|p| p.files.as_ref())
            .map(|f| f.current_dir.clone())
        else {
            return false;
        };
        // Misma decisión que `drop_at`: usar las señales FIABLES del OLE (Shift=`move_hint`,
        // Ctrl=`copy_forced`) + mismo disco, vía `decide_drop`. Antes este fallback decidía solo por
        // `move_` (Shift), así que un Ctrl+arrastre que cayera aquí (drop fuera de un panel Files
        // concreto) movía en vez de copiar en el mismo disco — la misma pérdida de datos que se
        // arregló en `drop_at`. `is_move` alimenta ejecución y label por igual (el label no miente).
        let same = naygo_core::dnd::same_drive(&sources[0], &dir);
        let move_ = matches!(
            naygo_core::dnd::decide_drop(move_hint, copy_forced, same),
            naygo_core::dnd::DropAction::Move
        );
        let label = if move_ {
            self.config.t("ops.file_kind_move")
        } else {
            self.config.t("ops.file_kind_copy")
        };
        // Diagnóstico: este es el camino de FALLBACK (el drop no se pudo enrutar por el punto y
        // cayó al panel activo). Si aquí el destino coincide con el origen, el resultado es un
        // no-op silencioso — clave para diagnosticar drops "que no hacen nada".
        crate::logging::breadcrumb(&format!(
            "drop_external (fallback panel activo): {} {} ítem(s) → {}",
            label,
            sources.len(),
            dir.display(),
        ));
        let req = naygo_core::ops::transfer(move_, sources, dir);
        self.ensure_ops_pane();
        self.ops
            .start_op_with_staging(req, label, true, staging.into_iter().collect());
        true
    }

    /// Recibe un drop OLE en el PUNTO `(content_x, content_y)` (coordenadas de contenido, el
    /// mismo sistema que usa `pane_rects`/`drop_hit`): enruta al panel Files que está BAJO el
    /// cursor, no al panel activo. Decide mover/copiar con `decide_drop`, usando SOLO las señales
    /// fiables del OLE: `move_hint` (Shift real) y `copy_forced` (Ctrl real), ambas leídas del
    /// `grfKeyState` al soltar. Los flags de teclado de la app NO se usan aquí: durante el bucle
    /// modal de `DoDragDrop` llegan stale. Prioridad: Shift→mover, Ctrl→copiar, si no según disco.
    ///
    /// No-op (devuelve false) si: no hay rutas, el punto no cae sobre ningún panel, el panel
    /// destino no es Files, o el destino ES la misma carpeta de origen de las rutas (soltar
    /// sobre la propia carpeta). Devuelve true si arrancó la operación.
    #[allow(dead_code)]
    pub fn drop_at(
        &mut self,
        content_x: f32,
        content_y: f32,
        move_hint: bool,
        copy_forced: bool,
        paths: Vec<std::path::PathBuf>,
    ) -> bool {
        self.drop_at_with_staging(content_x, content_y, move_hint, copy_forced, paths, None)
    }

    /// El gesto interno resuelve el punto final con la geometría de la lista. OLE puede
    /// notificar Leave antes de entregar las rutas, por lo que el hover ya no es un destino.
    #[allow(clippy::too_many_arguments)]
    pub fn drop_at_from_ole(
        &mut self,
        content_x: f32,
        content_y: f32,
        client_y: f32,
        rendered_rows: Option<&slint::ModelRc<crate::RowData>>,
        move_hint: bool,
        copy_forced: bool,
        internal_source: bool,
        paths: Vec<std::path::PathBuf>,
        staging: Option<naygo_platform::drop_target::StagedDrop>,
    ) -> bool {
        let was_idle = self.pending_drop.is_none();
        if internal_source {
            let Some(target) = self.pane_at(content_x, content_y) else {
                return false;
            };
            if self.purpose_of(target) != Some(PanePurpose::Basket) {
                let Some(dest_dir) = rendered_rows
                    .and_then(|rows| self.internal_drop_folder(target, content_x, client_y, rows))
                else {
                    return false;
                };
                return self.queue_selected_external_drop(
                    target,
                    dest_dir,
                    move_hint,
                    copy_forced,
                    paths,
                    staging,
                );
            }
        }
        if !internal_source {
            self.drag_over_row = None;
            self.drag_over_deep_folder = None;
        }
        let routed =
            self.drop_at_with_staging(content_x, content_y, move_hint, copy_forced, paths, staging);
        if was_idle && self.pending_drop.is_some() {
            self.pending_drop_external_confirmation = !internal_source;
        }
        routed
    }

    fn internal_drop_folder(
        &self,
        target: PaneId,
        client_x: f32,
        client_y: f32,
        rendered_rows: &slint::ModelRc<crate::RowData>,
    ) -> Option<PathBuf> {
        use slint::Model;
        let files = self.ws.pane(target)?.files.as_ref()?;
        let viewport = self.drop_viewports.get(&target)?;
        if viewport.row_height <= 0.0 || viewport.width <= 0.0 || viewport.height <= 0.0 {
            return None;
        }
        let inside = (viewport.left..viewport.left + viewport.width).contains(&client_x)
            && (viewport.top..viewport.top + viewport.height).contains(&client_y);
        let row = inside.then(|| {
            ((client_y - viewport.top - viewport.scroll_y) / viewport.row_height).floor() as usize
        });
        let deep = self.is_deep_active(target);
        let entry = if deep {
            let job = self.deep_job.as_ref()?;
            if job.replacement_items.is_some() {
                return None;
            }
            self.deep_visible_entry(target, row?)
        } else {
            row.and_then(|index| files.view_entry_at(index))
        };
        let rendered = row.and_then(|index| rendered_rows.row_data(index));
        let folder = entry.filter(|entry| entry.is_dir());
        match (folder, rendered.as_ref()) {
            (Some(entry), Some(painted))
                if painted.drop_folder.as_str() == entry.path.to_string_lossy() =>
            {
                Some(entry.path.clone())
            }
            (None, Some(painted)) if !deep && !painted.is_dir && entry.is_some() => {
                Some(files.current_dir.clone())
            }
            (None, None) if !deep && entry.is_none() => Some(files.current_dir.clone()),
            _ => None,
        }
    }

    /// Variante que enlaza el staging de un origen OLE virtual con el modal/cola/operación.
    pub fn drop_at_with_staging(
        &mut self,
        content_x: f32,
        content_y: f32,
        move_hint: bool,
        copy_forced: bool,
        paths: Vec<std::path::PathBuf>,
        staging: Option<naygo_platform::drop_target::StagedDrop>,
    ) -> bool {
        use naygo_core::workspace::layout::drop_hit;
        if paths.is_empty() {
            crate::logging::breadcrumb("drop_at: sin rutas, no-op");
            return false;
        }
        // Panel bajo el cursor, reusando la maquinaria de hit-testing del docking. `last_area`
        // es el área de contenido que la UI mantiene actualizada con `set_area`.
        let panes = self.pane_rects(self.last_area);
        let hit = drop_hit(&panes, content_x, content_y);
        // Diagnóstico: coords (ya en sistema de contenido), nº de rutas, move_ y a qué panel
        // (índice de orden visual en `panes`) acertó el hit-testing — o None si cayó fuera.
        let hit_idx = hit
            .as_ref()
            .and_then(|(id, _)| panes.iter().position(|(pid, _)| pid == id));
        let hit_idx_str = hit_idx
            .map(|i| i.to_string())
            .unwrap_or_else(|| "None".to_string());
        crate::logging::breadcrumb(&format!(
            "drop_at: content=({:.1},{:.1}) rutas={} move_hint={} → panel={}",
            content_x,
            content_y,
            paths.len(),
            move_hint,
            hit_idx_str,
        ));
        let Some((target, _zone)) = hit else {
            return false;
        };
        // La bandeja temporal es un destino LOGICO: soltar aquí agrega referencias, nunca
        // copia/mueve archivos. Resolverla antes del camino Files también evita que el caller
        // interprete el `false` como "drop no enrutado" y aplique el fallback sobre el panel
        // Files activo (que era la causa de los movimientos fantasma de 0 elementos).
        if self.ws.pane(target).map(|p| p.purpose) == Some(PanePurpose::Basket) {
            let added = self.basket.add(paths);
            if added > 0 {
                if let Some(staging) = staging {
                    self.basket_staging.push(staging);
                }
            }
            crate::logging::breadcrumb(&format!(
                "drop_at: {} ítem(s) agregados a bandeja temporal",
                added
            ));
            return true;
        }

        // El hover captura identidad y posición; si el streaming cambió la fila no se adivina
        // destino. Solo carpetas acreditadas, sin fallback silencioso a la raíz profunda.
        if self.is_deep_active(target) {
            let Some(dest_dir) = self.deep_hover_folder(target) else {
                crate::logging::breadcrumb("drop_at: carpeta profunda no acreditada");
                return false;
            };
            return self.queue_selected_external_drop(
                target,
                dest_dir,
                move_hint,
                copy_forced,
                paths,
                staging,
            );
        }

        // El resto de destinos debe ser un panel Files con carpeta resoluble. D-1: si el
        // `body-touch` de Slint detectó que el cursor cayó SOBRE una fila-carpeta de ESTE panel,
        // esa carpeta pasa a ser el destino. Así el arrastre dentro del mismo panel conserva todo
        // el flujo habitual (decisión copiar/mover, confirmación y conflictos) y deja de ser un
        // no-op por comparar contra la carpeta actualmente abierta.
        let Some((panel_dir, row_dest)) =
            self.ws
                .pane(target)
                .and_then(|p| p.files.as_ref())
                .map(|f| {
                    let row_dest = self
                        .drag_over_row
                        .filter(|(pane, _)| *pane == target)
                        .and_then(|(_, row)| f.view_indices().get(row).copied())
                        .and_then(|entry_idx| f.entries.get(entry_idx))
                        .filter(|entry| entry.is_dir())
                        .map(|entry| entry.path.clone());
                    (f.current_dir.clone(), row_dest)
                })
        else {
            crate::logging::breadcrumb("drop_at: el panel destino no es Files, no-op");
            return false;
        };
        let dropped_on_folder = row_dest.is_some();
        let dest_dir = row_dest.unwrap_or(panel_dir);
        if dropped_on_folder {
            crate::logging::breadcrumb(&format!(
                "drop_at: fila-carpeta destino detectada → {}",
                dest_dir.display()
            ));
        }
        self.queue_selected_external_drop(target, dest_dir, move_hint, copy_forced, paths, staging)
    }

    /// Usa un destino elegido expresamente; comparte validación, conflictos y confirmación.
    pub fn queue_selected_external_drop(
        &mut self,
        target: PaneId,
        dest_dir: std::path::PathBuf,
        move_hint: bool,
        copy_forced: bool,
        paths: Vec<std::path::PathBuf>,
        staging: Option<naygo_platform::drop_target::StagedDrop>,
    ) -> bool {
        use naygo_core::dnd::{decide_drop, same_drive, DropAction};
        if paths.is_empty() {
            return false;
        }
        // No permitir soltar una carpeta sobre sí misma ni dentro de uno de sus descendientes.
        // `Path::starts_with` compara componentes, no prefijos de texto, y también cubre el caso
        // de la carpeta exacta. Esta defensa es previa al motor: evita requests imposibles y
        // conserva los archivos de origen intactos.
        if paths.iter().any(|source| dest_dir.starts_with(source)) {
            crate::logging::breadcrumb(
                "drop_at: destino dentro del origen (carpeta sobre sí misma), no-op",
            );
            return false;
        }
        // Soltar sobre la propia carpeta de origen es no-op: si todas las rutas ya viven en
        // `dest_dir`, no hay nada que copiar/mover. (Comparar el padre de cada ruta con el
        // destino; basta con que alguna venga de otra carpeta para proceder.)
        let all_from_dest = paths.iter().all(|p| {
            p.parent()
                .map(|par| par == dest_dir.as_path())
                .unwrap_or(false)
        });
        if all_from_dest {
            crate::logging::breadcrumb("drop_at: soltado sobre la propia carpeta, no-op");
            return false;
        }
        // Acción según las señales del OLE + mismo disco. CLAVE: `move_hint` (Shift) y
        // `copy_forced` (Ctrl) vienen del grfKeyState que Windows entrega al SOLTAR, así que
        // reflejan las teclas REALES en ese instante. Los flags de teclado de la app NO sirven
        // aquí: durante el bucle modal de DoDragDrop la app no recibe eventos de teclado y llegan
        // stale (false) aunque el usuario tenga Ctrl/Shift presionado. `decide_drop` prioriza
        // Shift→mover, Ctrl→copiar, si no según disco (mismo→mover, distinto→copiar).
        let same = same_drive(&paths[0], &dest_dir);
        let is_move = matches!(decide_drop(move_hint, copy_forced, same), DropAction::Move);
        let label = if is_move {
            self.config.t("ops.file_kind_move")
        } else {
            self.config.t("ops.file_kind_copy")
        };
        if self.drop_collision_rx.is_some() {
            self.pending_listing_error = Some(self.config.t("drop.check_busy"));
            crate::logging::breadcrumb(
                "drop_at: probe de conflicto ocupado; nuevo drop descartado",
            );
            return true;
        }
        // No ejecutar todavía: el probe worker decide si hace falta el diálogo específico de
        // conflicto o el modal genérico de confirmar. Así se conserva la regla de un solo diálogo.
        let count = paths.len();
        crate::logging::breadcrumb(&format!(
            "drop_at: {} {} ítem(s) → {} (pendiente de confirmar)",
            label,
            count,
            dest_dir.display(),
        ));
        self.pending_drop = Some(PendingDrop {
            paths: paths.clone(),
            dest_dir: dest_dir.clone(),
            dest_pane: target,
            is_move,
            count,
            staging,
        });
        self.pending_drop_external_confirmation = false;
        self.pending_drop_confirmation = false;
        // El probe de conflicto se hace en worker antes de elegir entre confirmación genérica y
        // diálogo lado a lado. Mantener una sola plaza evita acumular threads cuando un destino
        // de red no responde; el drop entrante se consume y se notifica mientras esté ocupada.
        let (tx, rx) = std::sync::mpsc::channel();
        let probe_cancel = naygo_core::CancellationToken::new();
        let worker_cancel = probe_cancel.clone();
        let probe_dest = dest_dir.clone();
        let probe_paths = paths.clone();
        let spawned = std::thread::Builder::new()
            .name("drop-conflict-probe".into())
            .spawn(move || {
                let result = first_collision_worker(&probe_paths, &probe_dest, &worker_cancel);
                let _ = tx.send(result);
            });
        if let Err(error) = spawned {
            self.pending_drop = None;
            self.pending_drop_external_confirmation = false;
            self.pending_drop_confirmation = false;
            self.pending_listing_error =
                Some(format!("{}: {error}", self.config.t("drop.check_failed")));
            return true;
        }
        self.drop_collision_rx = Some(rx);
        self.drop_collision_cancel = Some(probe_cancel);
        true
    }

    /// Drena la preconsulta de colisiones del drop y decide qué diálogo abrir. Devuelve true
    /// mientras el worker siga vivo para mantener activo el timer de UI.
    pub fn pump_drop_collision_probe(&mut self) -> DropProbeEvent {
        let Some(rx) = self.drop_collision_rx.as_ref() else {
            return DropProbeEvent::Idle;
        };
        let result = match rx.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => return DropProbeEvent::Waiting,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(Err("worker desconectado".to_string()))
            }
        };
        self.drop_collision_rx = None;
        self.drop_collision_cancel = None;
        if self.pending_drop.is_none() {
            return DropProbeEvent::Idle;
        }
        let occupied = match result.expect("se recibió resultado terminal") {
            Ok(occupied) => occupied,
            Err(error) => {
                crate::logging::log_line(&format!("preconsulta de drop falló: {error}"));
                self.pending_drop = None;
                self.pending_drop_external_confirmation = false;
                self.pending_listing_error =
                    Some(format!("{}: {error}", self.config.t("drop.check_failed")));
                return DropProbeEvent::Failed;
            }
        };
        let should_confirm = if self.pending_drop_external_confirmation {
            self.config.settings.confirm_external_drops
                && !self.config.skip_external_drop_confirmation_session
        } else {
            !occupied && self.config.settings.confirm_drop_between_panes
        };
        if should_confirm {
            self.pending_drop_confirmation = true;
            return DropProbeEvent::Confirmation;
        }
        let reason = if occupied {
            "hay conflicto → directo al diálogo de conflicto (sin doble popup)"
        } else {
            "confirmación de drop desactivada → ejecutar directo"
        };
        crate::logging::breadcrumb(&format!("drop_at: {reason}"));
        self.confirm_pending_drop();
        DropProbeEvent::Started
    }

    /// Consume la señal de que el probe terminó libre y la confirmación genérica puede abrirse.
    pub fn take_pending_drop_confirmation(&mut self) -> Option<PendingDrop> {
        if !std::mem::take(&mut self.pending_drop_confirmation) {
            return None;
        }
        self.pending_drop.clone()
    }

    #[cfg(test)]
    pub fn wait_drop_collision_probe_for_test(&mut self) -> DropProbeEvent {
        for _ in 0..5_000 {
            let event = self.pump_drop_collision_probe();
            if event != DropProbeEvent::Waiting {
                return event;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("preconsulta de conflicto no terminó en 5 s");
    }

    /// El usuario CONFIRMÓ el drop pendiente (botón Copiar/Mover del modal): arranca la op real.
    /// Devuelve true si había un drop pendiente y se lanzó. No-op (false) si no había ninguno.
    pub fn confirm_pending_drop(&mut self) -> bool {
        self.pending_drop_confirmation = false;
        self.pending_drop_external_confirmation = false;
        let Some(pd) = self.pending_drop.take() else {
            return false;
        };
        let label = if pd.is_move {
            self.config.t("ops.file_kind_move")
        } else {
            self.config.t("ops.file_kind_copy")
        };
        crate::logging::breadcrumb(&format!(
            "confirm_pending_drop: {} {} ítem(s) → {}",
            label,
            pd.count,
            pd.dest_dir.display(),
        ));
        // Activar el panel destino: tras soltar, el foco queda donde aterrizaron los archivos (lo
        // más intuitivo para seguir trabajando ahí). Solo si sigue existiendo.
        if self.ws.pane(pd.dest_pane).is_some() {
            self.set_active(pd.dest_pane);
            if let Some(dir) = self.ws.active_files().map(|f| f.current_dir.clone()) {
                self.sync_trees_for_files(pd.dest_pane, dir);
            }
        }
        let req = naygo_core::ops::transfer(pd.is_move, pd.paths, pd.dest_dir);
        self.ensure_ops_pane();
        self.ops
            .start_op_with_staging(req, label, true, pd.staging.into_iter().collect());
        true
    }

    /// El usuario CANCELÓ el drop pendiente (botón Cancelar / Esc / clic fuera): lo descarta sin
    /// copiar ni mover nada.
    pub fn cancel_pending_drop(&mut self) {
        self.pending_drop_external_confirmation = false;
        if let Some(cancel) = &self.drop_collision_cancel {
            cancel.cancel();
        }
        self.pending_drop_confirmation = false;
        if self.pending_drop.take().is_some() {
            crate::logging::breadcrumb("cancel_pending_drop: drop descartado por el usuario");
        }
    }

    /// Eliminar la selección: abre el modal de confirmación.
    pub fn op_delete(&mut self, permanent: bool) {
        // Un menú contextual de breadcrumb/árbol no tiene filas seleccionadas en el FilePanel.
        // En ese caso la fuente de verdad es su target explícito; el atajo Delete conserva la
        // selección normal cuando no hay menú abierto.
        let paths = {
            let contextual = self.context_targets();
            if contextual.is_empty() {
                self.operation_sources()
            } else {
                contextual
            }
        };
        {
            let n = paths.len();
            let modo = if permanent { "permanente" } else { "papelera" };
            crate::logging::breadcrumb(&format!("eliminar {} ítem(s) ({})", n, modo));
        }
        if !paths.is_empty() {
            // Permanente siempre confirma. Papelera respeta la preferencia existente: cuando está
            // desactivada se ejecuta directo; cuando está activa, el modal incluye el preview.
            if !permanent && !self.config.settings.confirm_trash {
                self.ensure_ops_pane();
                let req = naygo_core::ops::delete(paths, true);
                self.ops
                    .start_op(req, self.config.t("ops.file_kind_delete"), true);
            } else {
                self.ensure_ops_pane();
                self.ops.pending_dialog = Some(crate::ops_ctrl::OpDialog::ConfirmDelete {
                    sources: paths,
                    permanent,
                });
            }
        }
    }

    /// Nuevo archivo/carpeta en la carpeta activa: abre el modal de nombre.
    pub fn op_new(&mut self, is_dir: bool) {
        let Some(dir) = self.active_dir() else {
            return;
        };
        // El título del modal y la etiqueta de la op se traducen aquí (el caller tiene `config`);
        // `OpsCtrl` los recibe ya resueltos porque no conoce el idioma.
        let purpose = if is_dir {
            crate::ops_ctrl::NamePurpose::NewDir {
                label: self.config.t("op.new_folder"),
            }
        } else {
            crate::ops_ctrl::NamePurpose::NewFile {
                label: self.config.t("op.new_file"),
                template: None,
            }
        };
        self.ops.pending_dialog = Some(crate::ops_ctrl::OpDialog::NameInput {
            purpose,
            dir,
            buf: String::new(),
        });
    }

    // --- Comprimir / Extraer (.zip) ---

    /// Abre el modal de nombre para comprimir la selección en un `.zip` en la carpeta del panel
    /// activo. El campo arranca con `default_zip_name` (nombre del único ítem, o "archivos.zip"
    /// para varios). Al confirmar el modal, `name_confirm` arma la op `Compress` y la lanza.
    /// No-op si no hay selección o no hay carpeta activa.
    pub fn op_compress_prompt(&mut self) {
        let sources = self.operation_sources();
        if sources.is_empty() {
            return;
        }
        let Some(dir) = self.active_dir() else {
            return;
        };
        let default_name = naygo_core::archive_ops::default_zip_name(&sources);
        // Asegurar el panel de ops ANTES de mostrar el modal (igual que op_delete/op_extract_to):
        // así, al confirmar el nombre, el panel de progreso ya está visible. Consistencia de UX.
        self.ensure_ops_pane();
        self.ops.pending_dialog = Some(crate::ops_ctrl::OpDialog::NameInput {
            purpose: crate::ops_ctrl::NamePurpose::Compress { sources },
            dir,
            buf: default_name,
        });
    }

    /// Extrae el `.zip` seleccionado (el primero de la selección) dentro de `dest` (una carpeta).
    /// No-op si no hay selección.
    pub fn op_extract_to(&mut self, dest: std::path::PathBuf) {
        let deep = self
            .ws
            .active_id()
            .is_some_and(|id| self.is_deep_active(id));
        let sources = self.operation_sources();
        if deep && sources.len() != 1 {
            self.deep_selection_notice = true;
            return;
        }
        let Some(zip) = sources.into_iter().next() else {
            return;
        };
        let req = naygo_core::ops::OpRequest {
            kind: naygo_core::ops::OpKind::Extract,
            sources: vec![zip],
            dest_dir: Some(dest),
            conflict: naygo_core::ops::ConflictPolicy::Ask,
            guards: Vec::new(),
        };
        self.ensure_ops_pane();
        let label = self.config.t("ops.kind_extract");
        self.ops.start_op(req, label, true);
    }

    /// "Extraer aquí": crea (a través del motor) una subcarpeta con el nombre del zip sin
    /// extensión dentro de la carpeta activa y extrae ahí. No-op si no hay selección/carpeta.
    pub fn op_extract_here(&mut self) {
        let deep = self
            .ws
            .active_id()
            .is_some_and(|id| self.is_deep_active(id));
        let sources = self.operation_sources();
        if deep && sources.len() != 1 {
            self.deep_selection_notice = true;
            return;
        }
        let Some(zip) = sources.into_iter().next() else {
            return;
        };
        let dir = if deep {
            zip.parent().map(std::path::Path::to_path_buf)
        } else {
            self.active_dir()
        };
        let Some(dir) = dir else {
            return;
        };
        let sub = zip
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("extraido");
        self.op_extract_to(dir.join(sub));
    }

    /// `true` si la selección del panel activo es EXACTAMENTE un archivo `.zip` (para mostrar las
    /// entradas "Extraer aquí" / "Extraer en…" del menú contextual). Compara la extensión sin
    /// importar mayúsculas; una carpeta o varios ítems → false.
    pub fn sel_is_single_zip(&self) -> bool {
        if let Some(id) = self.ws.active_id().filter(|id| self.is_deep_active(*id)) {
            let Some(sel) = self.deep_complete_selection(id) else {
                return false;
            };
            if sel.len() != 1 {
                return false;
            }
            let Some(pos) = self.deep_position_of(id, &sel[0]) else {
                return false;
            };
            return self.deep_visible_entry(id, pos).is_some_and(|entry| {
                !entry.is_dir()
                    && entry
                        .path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
            });
        }
        let sel = self.selected_paths();
        if sel.len() != 1 {
            return false;
        }
        let p = &sel[0];
        p.is_file()
            && p.extension()
                .map(|e| e.eq_ignore_ascii_case("zip"))
                .unwrap_or(false)
    }

    /// Rename inline (F2 / menú): pide a la UI abrir el editor en la celda Name de la fila
    /// enfocada. F2 repetido sobre el mismo archivo recorre nombre → extensión → todo.
    pub fn op_rename(&mut self) {
        // Solo existe un borrador global en la ventana. Si otro panel pide F2 mientras
        // permanece suspendido, volver a su dueño conserva texto, sesión y cursor en vez
        // de reemplazarlo o confirmar un nombre sin intervención explícita.
        if let Some(owner) = self.rename_active.as_ref().map(|request| request.pane) {
            if self.ws.active_id() != Some(owner) && self.ws.pane(owner).is_some() {
                self.set_active_tab(owner);
                return;
            }
        }
        let Some(id) = self.active_files_id() else {
            return;
        };
        if self.is_deep_active(id) {
            let Some(pos) = self.deep_focused_position(id) else {
                return;
            };
            let Some(entry) = self.deep_visible_entry(id, pos) else {
                return;
            };
            let stage = self
                .rename_active
                .as_ref()
                .filter(|r| r.pane == id && r.source == entry.path)
                .map_or(0, |r| (r.stage + 1) % 3);
            self.request_rename_at(id, pos, stage);
            return;
        }
        let Some(f) = self.ws.pane(id).and_then(|p| p.files.as_ref()) else {
            return;
        };
        let Some(pos) = f.focused else {
            return;
        };
        let Some(entry) = f.view_entry_at(pos) else {
            return;
        };
        let stage = self
            .rename_active
            .as_ref()
            .filter(|r| r.pane == id && r.source == entry.path)
            .map_or(0, |r| (r.stage + 1) % 3);
        self.request_rename_at(id, pos, stage);
    }

    /// La UI consume el pedido de mostrar/recrear el editor. `rename_active` se conserva hasta
    /// confirmar o cancelar para validar callbacks tardíos e identificar el archivo por ruta.
    pub fn take_rename_request(&mut self) -> Option<super::RenameRequest> {
        self.rename_requested.take()
    }

    /// F2 dentro del editor conserva la sesión y calcula la selección sobre el borrador vivo.
    pub fn rename_cycle_selection(&mut self, draft: &str) -> Option<(usize, usize)> {
        let active = self.rename_active.as_mut()?;
        active.stage = (active.stage + 1) % 3;
        Some(if active.is_dir {
            (0, draft.len())
        } else {
            naygo_core::rename::rename_selection_byte_offsets(draft, active.stage)
        })
    }

    /// Comprueba que un callback pertenece al editor que sigue activo. La UI lo consulta antes de
    /// cerrar sus propiedades: un callback tardío debe ser un no-op completo y no cerrar la sesión
    /// nueva aunque la operación de filesystem ya esté protegida.
    pub fn rename_session_is_active(&self, id: PaneId, session: u32) -> bool {
        self.rename_active
            .as_ref()
            .is_some_and(|active| active.pane == id && active.session == session)
    }

    /// Reubica el editor al cambiar la vista. Una nueva identidad invalida notificaciones
    /// tardías del editor desmontado, sin confirmar ni alterar el borrador de la ventana.
    pub(crate) fn reposition_rename(&mut self, pos: usize) -> Option<u32> {
        let active = self.rename_active.as_mut()?;
        let session = self.next_rename_session;
        self.next_rename_session = self.next_rename_session.wrapping_add(1).max(1);
        active.session = session;
        active.pos = pos;
        Some(session)
    }

    /// Crea una sesión de rename anclada a la ruta actual de la fila. Las carpetas se seleccionan
    /// completas aunque contengan puntos; para archivos se aplica el ciclo F2.
    fn request_rename_at(&mut self, id: PaneId, pos: usize, stage: u8) -> bool {
        let entry = if self.is_deep_active(id) {
            self.deep_visible_entry(id, pos)
        } else {
            self.ws
                .pane(id)
                .and_then(|p| p.files.as_ref())
                .and_then(|f| f.view_entry_at(pos))
        };
        let Some(entry) = entry else {
            return false;
        };
        let name = entry.name.clone();
        let source = entry.path.clone();
        let is_dir = entry.is_dir();
        let selection = if is_dir {
            (0, name.len())
        } else {
            naygo_core::rename::rename_selection_byte_offsets(&name, stage)
        };
        let session = self.next_rename_session;
        self.next_rename_session = self.next_rename_session.wrapping_add(1).max(1);
        let request = super::RenameRequest {
            session,
            pane: id,
            pos,
            source,
            name,
            is_dir,
            stage,
            selection,
        };
        self.rename_active = Some(request.clone());
        self.rename_requested = Some(request);
        true
    }

    /// Confirma una sesión de rename. El id de sesión vuelve idempotentes Enter + pérdida de
    /// foco y evita que un callback tardío del editor anterior afecte al siguiente del chain.
    pub fn rename_commit(&mut self, id: PaneId, session: u32, new_name: &str) -> bool {
        let new_name = new_name.trim();
        let Some(active) = self.rename_active.as_ref() else {
            return false;
        };
        if active.pane != id || active.session != session {
            return false;
        }
        // La sesión se comprobó inmediatamente antes; si el invariante se rompe, no-op.
        let Some(active) = self.rename_active.take() else {
            return false;
        };
        self.rename_requested = None;
        // Sin cambio o nombre inválido → no hacer nada (evita una op vacía o un error del engine).
        if new_name.is_empty()
            || new_name == active.name
            || !naygo_core::ops::names::is_valid_name(new_name)
        {
            return false;
        }
        crate::logging::breadcrumb("renombrar");
        let req = naygo_core::ops::rename(active.source, new_name.to_string());
        let label = self.config.t("op.rename");
        self.ops.start_op(req, label, true);
        true
    }

    /// Cancela la sesión antes de destruir el editor. Así su notificación posterior de pérdida
    /// de foco no puede convertir Esc en una confirmación accidental.
    pub fn rename_cancel(&mut self) {
        self.rename_active = None;
        self.rename_requested = None;
    }

    /// Rename EN CADENA: confirma el rename actual y pide abrir el editor en la fila anterior
    /// (`dir < 0`) o siguiente (`dir > 0`), seleccionando el nombre sin extensión (etapa 0,
    /// decisión de Nicolás). Devuelve la nueva posición si la hay (clamp a la vista). (6D)
    pub fn rename_chain(
        &mut self,
        id: PaneId,
        session: u32,
        new_name: &str,
        dir: i32,
    ) -> Option<usize> {
        let current_pos = {
            let active = self.rename_active.as_ref()?;
            if active.pane != id || active.session != session {
                return None;
            }
            if self.is_deep_active(id) {
                self.deep_position_of(id, &active.source)
            } else {
                self.ws
                    .pane(id)
                    .and_then(|p| p.files.as_ref())
                    .and_then(|f| {
                        f.view_indices().iter().position(|&real| {
                            f.entries.get(real).is_some_and(|e| e.path == active.source)
                        })
                    })
            }
        };
        let Some(current_pos) = current_pos else {
            // Durante un listado parcial la fuente puede aún no estar visible. Confirmar
            // el borrador solicitado es seguro, pero no adivinar la siguiente fila.
            self.rename_commit(id, session, new_name);
            return None;
        };
        let count = if self.is_deep_active(id) {
            self.deep_visible_count(id)
        } else {
            self.ws
                .pane(id)
                .and_then(|p| p.files.as_ref())
                .map(|f| f.view_len())?
        };
        if count == 0 {
            self.rename_commit(id, session, new_name);
            return None;
        }
        let next = (current_pos as i32 + dir).clamp(0, count as i32 - 1) as usize;
        let invalidated_neighbor = self.is_deep_active(id)
            && self.rename_active.as_ref().is_some_and(|active| {
                active.is_dir
                    && new_name.trim() != active.name
                    && self.deep_visible_entry(id, next).is_some_and(|entry| {
                        entry.path != active.source && entry.path.starts_with(&active.source)
                    })
            });
        self.rename_commit(id, session, new_name);
        if invalidated_neighbor {
            // Un hijo de la carpeta renombrada aún tiene una ruta obsoleta durante el worker.
            return None;
        }
        // Mover el foco/selección a la fila nueva, para que el scroll la acompañe.
        if self.is_deep_active(id) {
            self.deep_focus_at(id, next);
        } else if let Some(f) = self.ws.pane_mut(id).and_then(|p| p.files.as_mut()) {
            f.select_single(next);
        }
        self.request_rename_at(id, next, 0).then_some(next)
    }

    /// Arma el texto de PREVISUALIZACIÓN del deshacer para el popup de confirmación (antes de
    /// ejecutar). Devuelve `None` si la entrada no existe o no está lista para deshacer según la
    /// última comprobación del worker (ya deshecha, deshaciéndose, comprobándose o bloqueada): no
    /// toca el disco. Todo se compone con `config.t(...)` (i18n) para respetar el idioma activo.
    ///
    /// El resultado `(resumen, lineas)`:
    /// - `resumen`: una frase con el verbo y el conteo, p. ej. "Deshacer «Copiar»: se borrarán 2
    ///   archivo(s)" o "Deshacer «Mover»: se devolverán 3 archivo(s) a su origen". El verbo se deriva
    ///   de las `actions` (predominancia de `TrashCreated` vs `MoveBack`); el conteo es la cantidad
    ///   de acciones.
    /// - `lineas`: una por acción — el nombre del archivo + a dónde va (papelera / carpeta origen).
    pub fn undo_preview(&self, id: u64) -> Option<(String, Vec<String>)> {
        let idx = self.ops.undo_history.iter().position(|e| e.id == id)?;
        let entry = &self.ops.undo_history[idx];
        if self.ops.undo_status(entry) != crate::ops_ctrl::UndoStatus::Ready {
            return None;
        }
        // Las carpetas que sólo se recrean en el origen (`RestoreDir`) no se cuentan ni se listan:
        // lo que vuelve es su contenido. Sólo si el deshacer no devuelve nada más (mover una
        // carpeta vacía), se muestran ellas. Igual con las carpetas que sólo se quitan si quedan
        // vacías y con los archivos sobrescritos que se dejan (no se mueven ni van a Papelera).
        let shown: Vec<&naygo_core::ops::undo::UndoAction> = {
            let content: Vec<_> = entry
                .actions
                .iter()
                .filter(|a| {
                    !matches!(
                        a,
                        naygo_core::ops::undo::UndoAction::RestoreDir { .. }
                            | naygo_core::ops::undo::UndoAction::RemoveDirIfEmpty { .. }
                            | naygo_core::ops::undo::UndoAction::KeptReplaced { .. }
                            | naygo_core::ops::undo::UndoAction::KeptExisting { .. }
                            | naygo_core::ops::undo::UndoAction::Unverifiable { .. }
                    )
                })
                .collect();
            if content.is_empty() {
                entry.actions.iter().collect()
            } else {
                content
            }
        };
        let n = shown.len();
        // ¿Es un deshacer de COPIAR/CREAR (trashea) o de MOVER/RENOMBRAR (devuelve)? Se decide por
        // el tipo predominante de acción: si hay al menos un MoveBack, el verbo es "devolver"; si
        // todas son TrashCreated, es "borrar". (Una entrada mezcla un solo tipo en la práctica, pero
        // el criterio es robusto ante cualquier combinación.)
        let has_move = shown.iter().any(|a| {
            matches!(
                a,
                naygo_core::ops::undo::UndoAction::MoveBack { .. }
                    | naygo_core::ops::undo::UndoAction::RestoreDir { .. }
            )
        });
        // Resumen: "Deshacer «<label>»: se {borrarán|devolverán} N archivo(s) [a su origen]".
        let phrase_key = if has_move {
            "slint.undo.will_move_back"
        } else {
            "slint.undo.will_delete"
        };
        let phrase = self.config.t(phrase_key).replace("{n}", &n.to_string());
        let mut summary = self
            .config
            .t("slint.undo.summary")
            .replace("{label}", &entry.label)
            .replace("{detail}", &phrase);
        // Lo que la op escribió sobre archivos que ya existían no vuelve atrás: se avisa.
        let kept = entry
            .actions
            .iter()
            .filter(|a| matches!(a, naygo_core::ops::undo::UndoAction::KeptReplaced { .. }))
            .count();
        if kept > 0 {
            summary.push('\n');
            summary.push_str(
                &self
                    .config
                    .t("slint.undo.kept_replaced")
                    .replace("{n}", &kept.to_string()),
            );
        }
        // Lista: una línea por acción. TrashCreated → "<nombre> → Papelera"; MoveBack → "<nombre> →
        // <carpeta destino>". Los nombres/carpetas se derivan de las rutas de cada acción.
        let to_trash = self.config.t("slint.undo.to_trash");
        let to_arrow = self.config.t("slint.undo.to_arrow");
        let file_name = |p: &std::path::Path| -> String {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.to_string_lossy().into_owned())
        };
        let folder_of = |p: &std::path::Path| -> String {
            p.parent()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let lines: Vec<String> = shown
            .iter()
            .map(|a| match a {
                naygo_core::ops::undo::UndoAction::TrashCreated { path, .. }
                | naygo_core::ops::undo::UndoAction::TrashCreatedTree { root: path, .. } => {
                    format!("{} {} {}", file_name(path), to_arrow, to_trash)
                }
                naygo_core::ops::undo::UndoAction::MoveBack { now, back_to, .. } => {
                    format!("{} {} {}", file_name(now), to_arrow, folder_of(back_to))
                }
                // Bloquea `validate`: una entrada así nunca llega a la vista previa.
                naygo_core::ops::undo::UndoAction::Incomplete { path } => {
                    path.display().to_string()
                }
                naygo_core::ops::undo::UndoAction::RestoreDir { back_to } => {
                    format!("{} {} {}", file_name(back_to), to_arrow, folder_of(back_to))
                }
                naygo_core::ops::undo::UndoAction::RemoveDirIfEmpty { path }
                | naygo_core::ops::undo::UndoAction::KeptReplaced { path }
                | naygo_core::ops::undo::UndoAction::KeptExisting { path }
                | naygo_core::ops::undo::UndoAction::Unverifiable { path } => file_name(path),
                naygo_core::ops::undo::UndoAction::RestoreTrash { original, .. } => {
                    format!(
                        "{} {} {}",
                        file_name(original),
                        to_arrow,
                        folder_of(original)
                    )
                }
            })
            .collect();
        Some((summary, lines))
    }

    /// Deshace la entrada del historial con `id` (botón "Deshacer" del panel Historial, tras
    /// confirmar). La revalida en un worker y recién con ese resultado arranca (fase por fase) o
    /// avisa el motivo. La entrada queda deshecha sólo cuando terminó. Devuelve true si quedó
    /// algo en marcha.
    pub fn undo_entry(&mut self, id: u64) -> bool {
        let Some(entry) = self.ops.undo_history.iter().find(|e| e.id == id) else {
            return false;
        };
        let op_label = self.undo_op_label(entry);
        self.ops.request_undo(id, op_label)
    }

    /// Como [`Self::undo_entry`], cuando el usuario ya aceptó mezclar con la carpeta existente.
    pub fn undo_entry_into_existing(&mut self, id: u64) -> bool {
        let Some(entry) = self.ops.undo_history.iter().find(|e| e.id == id) else {
            return false;
        };
        let op_label = self.undo_op_label(entry);
        self.ops.request_undo_into_existing(id, op_label)
    }

    /// Ctrl+Z: deshace la entrada MÁS RECIENTE no deshecha. Si está bloqueada, comprobándose o
    /// deshaciéndose, sólo avisa con un toast (no deshace una anterior). Devuelve true si arrancó
    /// algo o dejó un aviso (el tick debe correr para mostrarlo).
    pub fn op_undo_last(&mut self) -> bool {
        let config = &self.config;
        self.ops
            .request_undo_last(|entry| Self::undo_op_label_with(config, entry))
    }

    /// Etiqueta de las operaciones de un deshacer en el panel («Deshacer: <op>»).
    fn undo_op_label(&self, entry: &naygo_core::ops::undo::UndoEntry) -> String {
        Self::undo_op_label_with(&self.config, entry)
    }

    fn undo_op_label_with(
        config: &crate::config_ctrl::ConfigCtrl,
        entry: &naygo_core::ops::undo::UndoEntry,
    ) -> String {
        config.t("undo.label").replace("{label}", &entry.label)
    }

    /// Avisos del deshacer traducidos para el toast (el último manda si llegaron varios juntos).
    pub fn take_undo_toast(&mut self) -> Option<String> {
        use crate::ops_ctrl::UndoNotice;
        let notices = self.ops.take_undo_notices();
        let fill = naygo_core::i18n::fill_placeholders;
        notices.last().map(|notice| match notice {
            UndoNotice::Started { label } => {
                fill(&self.config.t("undo.toast.started"), &[("label", label)])
            }
            UndoNotice::AlreadyRunning { label } => {
                fill(&self.config.t("undo.toast.running"), &[("label", label)])
            }
            UndoNotice::Checking { label } => {
                fill(&self.config.t("undo.toast.checking"), &[("label", label)])
            }
            UndoNotice::Blocked { label, block } => {
                // Una pasada: una etiqueta con «{reason}» o un motivo con «{label}» salen tal cual.
                let reason = crate::bridge::undo_block_text(|key| self.config.t(key), block);
                fill(
                    &self.config.t("undo.toast.blocked"),
                    &[("label", label), ("reason", &reason)],
                )
            }
            UndoNotice::Partial { label, remaining } => fill(
                &self.config.t("undo.toast.partial"),
                &[("label", label), ("count", &remaining.to_string())],
            ),
        })
    }

    /// Avisa a las operaciones si el panel Historial está a la vista: al aparecer se recomprueba
    /// todo el historial (en un worker). Lo llama el tick antes de `pump_ops`.
    pub fn note_history_panel(&mut self) {
        let visible = self.has_purpose(naygo_core::workspace::PanePurpose::History);
        self.ops.set_history_visible(visible);
    }
}

#[cfg(test)]
mod paste_probe_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn probe_paste_elige_nombre_libre_fuera_del_callback() {
        let dir = tempfile::tempdir().unwrap();
        let settings = naygo_core::config::Settings::default();
        let content = naygo_core::clipboard::ClipboardContent::Text("contenido".into());
        let first = dir.path().join("pegado 1970-01-01 00.00.00.txt");
        std::fs::write(&first, "ocupado").unwrap();

        let plan = decide_paste_worker(&content, dir.path(), &settings, 0).unwrap();
        let naygo_core::clipboard::PastePlan::CreateText { path, body } = plan else {
            panic!("se esperaba un plan de creación de texto");
        };
        assert_eq!(body, "contenido");
        assert_eq!(path, dir.path().join("pegado 1970-01-01 00.00.00 (2).txt"));
    }

    #[test]
    fn lectura_de_portapapeles_y_plan_se_ejecutan_fuera_del_hilo_llamador() {
        let dir = tempfile::tempdir().unwrap();
        let settings = naygo_core::config::Settings::default();
        let caller = std::thread::current().id();
        let read_thread = Arc::new(Mutex::new(None));
        let observed = Arc::clone(&read_thread);
        let rx = spawn_paste_target_probe(dir.path().to_path_buf(), settings, 0, move || {
            *observed.lock().unwrap() = Some(std::thread::current().id());
            naygo_core::clipboard::ClipboardContent::Empty
        })
        .unwrap();

        let result = rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("el worker debe entregar una respuesta")
            .expect("clipboard vacío produce un plan válido");
        assert!(matches!(result, naygo_core::clipboard::PastePlan::Nothing));
        assert_ne!(*read_thread.lock().unwrap(), Some(caller));
    }
}

#[cfg(test)]
mod undo_preview_tests {
    use super::*;
    use naygo_core::ops::undo::{UndoAction, UndoEntry};

    #[test]
    fn preview_no_cuenta_ni_lista_las_carpetas_que_solo_se_recrean() {
        let root = tempfile::tempdir().unwrap();
        let cfg = tempfile::tempdir().unwrap();
        let dest = root.path().join("archivo/fotos");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("nueva.jpg"), b"x").unwrap();
        let mut c = WorkspaceCtrl::new_in(root.path().to_path_buf(), cfg.path().to_path_buf());
        c.ops.undo_history.push(UndoEntry {
            id: 7,
            label: "Mover".into(),
            when_epoch_secs: 0,
            actions: vec![
                UndoAction::MoveBack {
                    now: dest.join("nueva.jpg"),
                    back_to: root.path().join("fotos/nueva.jpg"),
                    expected: None,
                },
                UndoAction::RestoreDir {
                    back_to: root.path().join("fotos"),
                },
            ],
            undone: false,
        });

        // Sin comprobación del worker todavía, no hay vista previa (no se valida aquí).
        assert!(c.undo_preview(7).is_none());
        pump_ops_idle(&mut c);
        let (_summary, lines) = c.undo_preview(7).expect("deshacible");
        assert_eq!(lines.len(), 1, "sólo el archivo que vuelve: {lines:?}");
        assert!(lines[0].starts_with("nueva.jpg"));
    }

    fn pump_ops_idle(c: &mut WorkspaceCtrl) {
        c.ops.request_undo_check();
        for _ in 0..8000 {
            if c.ops.pump_ops() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("las operaciones no terminaron");
    }

    #[test]
    fn historial_dice_comprobando_hasta_que_responde_el_worker() {
        let root = tempfile::tempdir().unwrap();
        let cfg = tempfile::tempdir().unwrap();
        let mut c = WorkspaceCtrl::new_in(root.path().to_path_buf(), cfg.path().to_path_buf());
        c.ops.undo_history.push(UndoEntry {
            id: 1,
            label: "Copiar".into(),
            when_epoch_secs: 0,
            actions: vec![UndoAction::TrashCreated {
                path: root.path().join("no-existe.txt"),
                expected: None,
            }],
            undone: false,
        });
        let rows = c.history_rows();
        assert_eq!(rows[0].status, c.config.t("slint.history.checking"));
        assert!(!rows[0].undoable && rows[0].reason.is_empty());
        pump_ops_idle(&mut c);
        let rows = c.history_rows();
        assert!(rows[0].status.is_empty());
        assert!(!rows[0].undoable && rows[0].reason.contains("no-existe.txt"));
    }

    #[test]
    fn ctrl_z_bloqueado_avisa_el_motivo_traducido() {
        let root = tempfile::tempdir().unwrap();
        let cfg = tempfile::tempdir().unwrap();
        let mut c = WorkspaceCtrl::new_in(root.path().to_path_buf(), cfg.path().to_path_buf());
        c.ops.undo_history.push(UndoEntry {
            id: 1,
            label: "Copiar".into(),
            when_epoch_secs: 0,
            actions: vec![UndoAction::TrashCreated {
                path: root.path().join("no-existe.txt"),
                expected: None,
            }],
            undone: false,
        });
        pump_ops_idle(&mut c);
        assert!(c.op_undo_last());
        let toast = c.take_undo_toast().expect("avisa");
        assert!(
            toast.contains("Copiar") && toast.contains("no-existe.txt"),
            "{toast}"
        );
        assert!(c.take_undo_toast().is_none(), "se consume una vez");
    }

    #[test]
    fn el_aviso_de_bloqueo_no_reinterpreta_el_motivo() {
        // Un motivo cuya ruta trae «{label}» se muestra tal cual, sin meterle la etiqueta.
        let root = tempfile::tempdir().unwrap();
        let cfg = tempfile::tempdir().unwrap();
        let mut c = WorkspaceCtrl::new_in(root.path().to_path_buf(), cfg.path().to_path_buf());
        c.ops.undo_history.push(UndoEntry {
            id: 1,
            label: "Copiar".into(),
            when_epoch_secs: 0,
            actions: vec![UndoAction::TrashCreated {
                path: root.path().join("no-existe-{label}.txt"),
                expected: None,
            }],
            undone: false,
        });
        pump_ops_idle(&mut c);
        assert!(c.op_undo_last());
        let toast = c.take_undo_toast().expect("avisa");
        assert!(toast.contains("no-existe-{label}.txt"), "{toast}");
        assert_eq!(toast.matches("Copiar").count(), 1, "{toast}");
    }
}
