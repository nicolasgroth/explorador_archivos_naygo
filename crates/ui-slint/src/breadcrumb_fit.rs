// Naygo — respaldo Rust del breadcrumb del panel: cuántas carpetas finales caben en la barra.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Cada ficha del breadcrumb mide su ancho natural y lo escribe en su fila (`CrumbSeg.width`); el
// global `BreadcrumbFit` de breadcrumb-bar.slint llama aquí desde un binding con el ancho
// disponible. La decisión es la función pura `naygo_core::path_segments::visible_tail`; este
// módulo solo lee las filas. Las lee CON seguimiento (`row_data_tracked`): así el binding de
// Slint se recalcula cuando una ficha termina de medirse, no solo cuando cambia el ancho.

use crate::{AppWindow, BreadcrumbFit, CrumbFitVm, CrumbSeg};
use slint::{ComponentHandle, Model, ModelExt, ModelRc};

/// Qué mostrar tras la raíz en `available` px lógicos: carpetas finales y ficha «…».
pub fn visible_tail(
    segments: &ModelRc<CrumbSeg>,
    available: f32,
    separator: f32,
    ellipsis: f32,
    root_min: f32,
) -> CrumbFitVm {
    segments.model_tracker().track_row_count_changes();
    let rows: Vec<CrumbSeg> = (0..segments.row_count())
        .filter_map(|i| segments.row_data_tracked(i))
        .collect();
    let widths: Vec<f32> = rows.iter().map(|s| s.width).collect();
    let root_len = rows.iter().take_while(|s| s.root).count();
    let fit = naygo_core::path_segments::visible_tail(
        &widths, root_len, available, separator, ellipsis, root_min,
    );
    CrumbFitVm {
        tail: i32::try_from(fit.tail).unwrap_or(i32::MAX),
        ellipsis: fit.ellipsis,
    }
}

/// Liga el respaldo al global `BreadcrumbFit` de la ventana principal.
pub fn install(ui: &AppWindow) {
    ui.global::<BreadcrumbFit>().on_visible_tail(
        |segments, available, separator, ellipsis, root_min| {
            visible_tail(&segments, available, separator, ellipsis, root_min)
        },
    );
}
