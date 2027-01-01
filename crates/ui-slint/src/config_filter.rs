// Naygo — respaldo Rust del buscador de Configuración y de sus listas: atajos, reglas e íconos.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Las filas que no coinciden se quitan de la lista: ocultarlas (`visible: false`) dentro de un
// ListView deja las demás encimadas.

use crate::{ConfigFilter, ConfigWindow, IconRowVm, OptionRow, PreviewRuleVm, ShortcutRowVm};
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

/// Las opciones que tienen todas las palabras buscadas en su nombre, su ayuda, su grupo o sus valores.
/// Primero las que parten con lo buscado, después las que lo tienen en el nombre y al final el resto.
fn options(rows: &ModelRc<OptionRow>, search: &str) -> Vec<OptionRow> {
    let search = fold_for_match(search.trim());
    let mut found: Vec<(u8, OptionRow)> = rows
        .iter()
        .filter(|row| row.cat >= 0)
        .filter_map(|row| {
            let label = fold_for_match(&row.label);
            let all = format!(
                "{label} {}",
                fold_for_match(&format!("{} {}", row.group, row.more))
            );
            let rank = if label.starts_with(&search) {
                0
            } else if label.contains(&search) {
                1
            } else if search.split_whitespace().all(|word| all.contains(word)) {
                2
            } else {
                return None;
            };
            Some((rank, row))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, row)| row).collect()
}

/// Liga los filtros a la ventana de Configuración.
pub fn install(ui: &ConfigWindow) {
    let filter = ui.global::<ConfigFilter>();
    filter.on_options(|rows, search| ModelRc::new(VecModel::from(options(&rows, &search))));
    filter.on_has_text(|text| !text.trim().is_empty());
    filter.on_fill(|phrase, text| phrase.replace("{text}", &text).into());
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
    fn el_buscador_mira_todo_y_ordena_por_nombre() {
        let row = |cat, label: &str, more: &str| OptionRow {
            cat,
            label: label.into(),
            more: more.into(),
            group: "Paneles".into(),
            ..Default::default()
        };
        let rows = ModelRc::new(VecModel::from(vec![
            row(0, "Fecha", "El tema de las fechas"),
            row(0, "Otro tema", ""),
            row(0, "Tema", "Dracula"),
            row(-1, "Tema que no está en esta versión", ""),
        ]));
        let labels = |search: &str| -> Vec<String> {
            let found = options(&rows, search);
            found.iter().map(|row| row.label.to_string()).collect()
        };
        assert_eq!(labels("TEMA"), ["Tema", "Otro tema", "Fecha"]);
        assert_eq!(labels(" drácula "), ["Tema"]);
        // Palabras sueltas, en cualquier orden y de cualquier parte.
        assert_eq!(labels("paneles fecha"), ["Fecha"]);
        assert!(labels("tema zip").is_empty());
    }

    #[test]
    fn sin_texto_entrega_la_misma_lista() {
        let all = rows();
        assert!(filtered(all.clone(), "  ", String::clone) == all);
    }
}
