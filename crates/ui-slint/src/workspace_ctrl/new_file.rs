// Naygo — WorkspaceCtrl: menú «Nuevo archivo» con los tipos registrados en Windows.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use naygo_core::new_file::{is_known, suggested_name, with_extension, NewFileType};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Última lista leída del registro. Leerla recorre miles de claves y consulta el disco por las
/// plantillas: lo hace un worker y el hilo de UI solo toma la lista ya lista.
#[derive(Default)]
struct TypesCache {
    types: Arc<Vec<NewFileType>>,
    read_at: Option<Instant>,
    reading: bool,
}

static CACHE: std::sync::LazyLock<Mutex<TypesCache>> = std::sync::LazyLock::new(Mutex::default);

/// Un programa recién instalado aparece, como mucho, este rato después de volver a abrir el menú.
const REFRESH_AFTER: Duration = Duration::from_secs(60);

fn cache() -> std::sync::MutexGuard<'static, TypesCache> {
    CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Lee los tipos en un hilo propio, salvo que ya haya una lectura en curso o reciente.
pub(crate) fn start_new_file_types_refresh() {
    {
        let mut cache = cache();
        if cache.reading || cache.read_at.is_some_and(|at| at.elapsed() < REFRESH_AFTER) {
            return;
        }
        cache.reading = true;
    }
    let spawned = std::thread::Builder::new()
        .name("naygo-new-file-types".into())
        .spawn(|| {
            let types = Arc::new(naygo_platform::new_file_types::read());
            let mut cache = cache();
            cache.types = types;
            cache.read_at = Some(Instant::now());
            cache.reading = false;
        });
    if let Err(error) = spawned {
        cache().reading = false;
        crate::logging::log_line(&format!("no se leyeron los tipos de archivo: {error}"));
    }
}

/// Lista para el menú que se está abriendo, y lectura de fondo para el próximo.
pub(super) fn types_for_menu() -> Arc<Vec<NewFileType>> {
    // Las pruebas ponen su propia lista: no dependen de lo instalado en la máquina.
    if !cfg!(test) {
        start_new_file_types_refresh();
    }
    cache().types.clone()
}

impl WorkspaceCtrl {
    /// Nombre del tipo en el menú: el traducido si Naygo lo conoce; si no, el de Windows.
    pub(crate) fn new_file_type_label(&self, kind: &NewFileType) -> String {
        if is_known(&kind.ext) {
            self.config.t(&format!("newfile.{}.type", kind.ext))
        } else if kind.type_name.is_empty() {
            kind.ext.to_uppercase()
        } else {
            kind.type_name.clone()
        }
    }

    /// «Nuevo archivo ▸»: pide el nombre de lo elegido en la carpeta del menú. La fila 0 es el
    /// archivo vacío; las siguientes, los tipos de Windows en orden. Cierra el menú.
    pub fn ctx_new_file(&mut self, row: usize) {
        // El modal puede tragarse el key-release que limpia Ctrl (igual que «Nueva carpeta…»).
        self.clear_modifiers();
        let Some(menu) = self.context_menu.take().filter(|menu| menu.folder_mode) else {
            return;
        };
        let Some(dir) = menu.targets.into_iter().next() else {
            return;
        };
        let (label, buf, template) = if row == 0 {
            (self.config.t("op.new_file"), String::new(), None)
        } else {
            let Some(kind) = menu.new_file_types.get(row - 1).cloned() else {
                return;
            };
            let (title, base) = if is_known(&kind.ext) {
                let name = self.config.t(&format!("newfile.{}.new", kind.ext));
                (name.clone(), name)
            } else {
                let title = self.config.t("newfile.other");
                (
                    title.replace("{type}", &self.new_file_type_label(&kind)),
                    self.config.t("op.new_file"),
                )
            };
            let used = self.loaded_names_in(&dir);
            let buf = suggested_name(&base, &kind.ext, |name| used.contains(&name.to_lowercase()));
            (title, buf, Some(kind))
        };
        self.ops.pending_dialog = Some(crate::ops_ctrl::OpDialog::NameInput {
            purpose: crate::ops_ctrl::NamePurpose::NewFile { label, template },
            dir,
            buf,
        });
    }

    /// El diálogo de operación pendiente. Al crear un archivo avisa si el nombre ya está en la
    /// carpeta: el motor nunca reemplaza, pero sin este aviso el fallo pasaba inadvertido.
    pub fn op_dialog_vm(&self) -> crate::ops_ctrl::OpDialogVmData {
        let mut vm = self.ops.dialog_vm();
        if let Some(crate::ops_ctrl::OpDialog::NameInput {
            purpose: crate::ops_ctrl::NamePurpose::NewFile { template, .. },
            dir,
            buf,
        }) = &self.ops.pending_dialog
        {
            let name = match template {
                Some(kind) => with_extension(buf.clone(), &kind.ext),
                None => buf.clone(),
            };
            if vm.name_valid && self.is_name_loaded_in(dir, &name) {
                vm.name_valid = false;
                vm.name_taken = true;
            }
        }
        vm
    }

    /// `true` si algún panel tiene cargado `name` en `dir`, sin distinguir mayúsculas. Se consulta
    /// mientras se escribe: compara sin copiar cada nombre.
    fn is_name_loaded_in(&self, dir: &std::path::Path, name: &str) -> bool {
        self.ws
            .panes()
            .iter()
            .filter_map(|pane| pane.files.as_ref())
            .filter(|files| files.current_dir == dir)
            .flat_map(|files| files.entries.iter())
            .any(|entry| {
                entry
                    .name
                    .chars()
                    .flat_map(char::to_lowercase)
                    .eq(name.chars().flat_map(char::to_lowercase))
            })
    }

    /// Nombres (en minúsculas) que algún panel ya tiene cargados de `dir`. Solo memoria: sirve
    /// para sugerir un nombre libre; si `dir` no está a la vista, no se sabe y va vacío.
    fn loaded_names_in(&self, dir: &std::path::Path) -> HashSet<String> {
        self.ws
            .panes()
            .iter()
            .filter_map(|pane| pane.files.as_ref())
            .filter(|files| files.current_dir == dir)
            .flat_map(|files| files.entries.iter())
            .map(|entry| entry.name.to_lowercase())
            .collect()
    }
}
