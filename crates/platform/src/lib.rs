// Naygo — capa de plataforma: todo lo que toca Windows, aislado.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! `naygo-platform` aísla las llamadas a Win32 / Shell / COM tras interfaces
//! limpias. En la Fase 1 está vacío a propósito: la integración del Shell
//! (íconos, ShellExecute, papelera, discos) y el drag&drop COM llegan en fases
//! posteriores. Este crate existe ahora para fijar la frontera arquitectónica.

pub mod autostart;
pub mod clipboard;
pub mod comparison_point_store;
pub mod context_menu;
// Copia con CopyFile2: solo Windows; en otras plataformas rige la copia por defecto de `core`.
#[cfg(windows)]
mod copy_file;
pub mod device_watch;
pub mod dir_watch;
pub mod dnd;
pub mod drive_space;
pub mod drives;
pub mod drop_target;
pub mod eject;
pub mod exe_meta;
#[cfg(feature = "extensions")]
pub mod extension_process;
pub mod file_users;
pub mod global_hotkey;
pub mod known_folders;
pub mod links;
pub mod locale;
pub mod long_path;
pub mod mountinfo;
pub mod move_rename;
pub mod new_file_types;
pub mod open;
pub mod preview_process;
pub mod recipe_store;
pub mod saved_search_store;
pub mod single_instance;
pub mod system_file_icons;
pub mod task_space_store;
pub mod time;
pub mod trash;
pub mod window;
pub mod window_geometry;
pub mod zone_identifier;

pub fn hello() -> &'static str {
    "naygo-platform"
}
