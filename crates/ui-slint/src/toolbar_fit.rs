// Naygo — respaldo Rust del plegado de la barra de herramientas.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// app-window.slint suma los anchos de los botones y el global `ToolbarFit` llama aquí desde un
// binding. La decisión es la función pura `naygo_core::toolbar_fit::fit`; este módulo solo traduce
// las unidades a anchos. Las lee CON seguimiento (`row_data_tracked`): así el binding se recalcula
// cuando se conecta un disco o cambia su aviso de espacio.

use crate::{AppWindow, DriveRow, ToolbarFit, ToolbarFitVm, ToolbarMetrics};
use naygo_core::toolbar_fit::{fit, Folded, Metrics};
use slint::{ComponentHandle, Model, ModelExt, ModelRc};

/// Etiquetas de más caracteres usan el botón ancho: la misma regla que `long-label` en
/// drive-button.slint.
const SHORT_LABEL: usize = 3;

fn choose(
    drives: &ModelRc<DriveRow>,
    m: &ToolbarMetrics,
    available: f32,
    want_labels: bool,
) -> ToolbarFitVm {
    drives.model_tracker().track_row_count_changes();
    let rows: Vec<DriveRow> = (0..drives.row_count())
        .filter_map(|i| drives.row_data_tracked(i))
        .collect();
    let widths: Vec<f32> = rows
        .iter()
        .map(|d| {
            let body = if d.label.chars().count() > SHORT_LABEL {
                m.drive_long
            } else {
                m.drive
            };
            body + if d.removable { m.drive_eject } else { 0.0 }
        })
        .collect();
    let metrics = Metrics {
        fixed: m.fixed,
        actions: m.actions,
        spaces: m.spaces,
        more: m.more,
        labels: m.labels,
        more_drives: m.more_drives,
        all_drives: m.all_drives,
    };
    let chosen = fit(&metrics, &widths, want_labels, available);
    ToolbarFitVm {
        labels: chosen.labels,
        drives: i32::try_from(chosen.drives).unwrap_or(i32::MAX),
        folded: match chosen.folded {
            Folded::None => 0,
            Folded::Actions => 1,
            Folded::ActionsAndSpaces => 2,
        },
        warning: rows
            .iter()
            .skip(chosen.drives)
            .find(|d| d.low)
            .map(|d| d.warning.clone())
            .unwrap_or_default(),
    }
}

/// Liga el respaldo al global `ToolbarFit` de la ventana principal.
pub fn install(ui: &AppWindow) {
    ui.global::<ToolbarFit>()
        .on_fit(|drives, metrics, available, want_labels| {
            choose(&drives, &metrics, available, want_labels)
        });
}
