// Naygo — la Vista previa sin el sistema de extensiones: todo lo muestra Naygo.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Mismas funciones que `preview_extension.rs`, para no llenar la Vista previa de condiciones.

use super::*;

#[derive(Default)]
pub(super) struct State;

impl State {
    pub(super) fn focus(&mut self, _file: Option<&Path>, _rules: &[PreviewRule]) {}

    pub(super) fn abandon(&mut self) {}

    pub(super) fn retry(&mut self) {}

    pub(super) fn is_waiting(&self) -> bool {
        false
    }

    pub(super) fn is_assigned(&self) -> bool {
        false
    }

    pub(super) fn uses_naygo(&self) -> bool {
        false
    }

    pub(super) fn keep_naygo(&mut self) {}

    pub(super) fn is_final(&self) -> bool {
        false
    }
}

impl PreviewState {
    pub(super) fn reassign_extension(&mut self, _same_language: bool) {}

    pub(super) fn start_extension(&mut self, _path: &Path) -> bool {
        false
    }

    pub(super) fn poll_extension(&mut self) -> Option<Payload> {
        None
    }

    pub fn extension_label(&self) -> String {
        String::new()
    }

    pub fn can_use_naygo(&self) -> bool {
        false
    }

    pub fn use_naygo_viewer(&mut self, _now: Instant) -> bool {
        false
    }
}
