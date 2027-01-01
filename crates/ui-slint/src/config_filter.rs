// Naygo — respaldo Rust de los filtros de Configuración: atajos, reglas de vista previa e íconos.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Las filas que no coinciden se quitan de la lista: ocultarlas (`visible: false`) dentro de un
// ListView deja las demás encimadas.

use crate::{ConfigFilter, ConfigWindow, IconRowVm, PreviewRuleVm, ShortcutRowVm};
use naygo_core::text_match::{contains_folded, fold_for_match};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

/// Las filas cuyo `text` contiene lo buscado, sin distinguir mayúsculas ni tildes. Con el filtro
/// vacío devuelve la misma lista.
fn filtered<T: Clone + 'static>(
    rows: ModelRc<T>,
    search: &str,
    text: impl Fn(&T) -> String,
) -> ModelRc<T> {
    let search = fold_for_match(search.trim());
    if search.is_empty() {
        return rows;
    }
    let kept: Vec<T> = rows
        .iter()
        .filter(|row| contains_folded(&text(row), &search))
        .collect();
    ModelRc::new(VecModel::from(kept))
}

/// Liga los filtros a la ventana de Configuración.
pub fn install(ui: &ConfigWindow) {
    let filter = ui.global::<ConfigFilter>();
    filter.on_shortcuts(|rows, search| {
        filtered(rows, &search, |row: &ShortcutRowVm| {
            format!("{} {}", row.label, row.chord_text)
        })
    });
    filter.on_rules(|rows, search| {
        // La lista muestra la extensión con punto; se puede buscar con él o sin él.
        filtered(rows, &search, |row: &PreviewRuleVm| format!(".{}", row.ext))
    });
    filter
        .on_icons(|rows, search| filtered(rows, &search, |row: &IconRowVm| row.label.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> ModelRc<String> {
        ModelRc::new(VecModel::from(vec![
            "Papelera".to_owned(),
            "Atrás".to_owned(),
        ]))
    }

    fn found(search: &str) -> Vec<String> {
        filtered(rows(), search, String::clone).iter().collect()
    }

    #[test]
    fn filtra_sin_mayusculas_ni_tildes() {
        assert_eq!(found("ATRAS"), ["Atrás"]);
        assert_eq!(found("  pape "), ["Papelera"]);
        assert!(found("zip").is_empty());
    }

    #[test]
    fn sin_texto_entrega_la_misma_lista() {
        let all = rows();
        assert!(filtered(all.clone(), "  ", String::clone) == all);
    }
}
