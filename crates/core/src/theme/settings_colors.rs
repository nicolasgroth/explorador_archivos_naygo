// Naygo — colores de la ventana de Configuración, calculados desde los campos de cualquier tema.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::contrast::{
    mix, readable_tint, relative_luminance, CONTROL_MIN_CONTRAST, TEXT_SEARCH_TARGET,
};
use super::{Theme, ThemeColor};

/// Parte del acento en la sección abierta del menú y en la fila marcada.
const ACTIVE_TINT: f64 = 0.16;
/// Parte del texto en la línea que separa dos filas de un grupo.
const HAIRLINE_TINT: f64 = 0.09;
/// Parte de la selección bajo el cursor.
const HOVER_TINT: f64 = 0.58;
/// Margen sobre 3:1 que absorbe el redondeo a u8.
const CONTROL_SEARCH_TARGET: f64 = CONTROL_MIN_CONTRAST + 0.05;

/// Superficies y tintas de la ventana. No son campos del tema: sirven igual para los del usuario.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsColors {
    /// Fondo del contenido y de los controles: el más oscuro entre el panel y la fila.
    pub page: ThemeColor,
    /// Fondo de los grupos: el más claro de los dos.
    pub group: ThemeColor,
    pub menu: ThemeColor,
    pub menu_active: ThemeColor,
    pub hover: ThemeColor,
    pub menu_hover: ThemeColor,
    pub hairline: ThemeColor,
    pub control_border: ThemeColor,
    pub dim: ThemeColor,
    pub accent_text: ThemeColor,
    pub error_text: ThemeColor,
}

pub fn settings_colors(theme: &Theme) -> SettingsColors {
    let (page, group) = if relative_luminance(theme.panel_bg) <= relative_luminance(theme.row_bg) {
        (theme.panel_bg, theme.row_bg)
    } else {
        (theme.row_bg, theme.panel_bg)
    };
    let menu = theme.toolbar_bg;
    let menu_active = mix(menu, theme.accent, ACTIVE_TINT);
    let hover = mix(group, theme.selection_bg, HOVER_TINT);
    let menu_hover = mix(menu, theme.selection_bg, HOVER_TINT);
    let surfaces = [
        page,
        group,
        menu,
        menu_active,
        hover,
        menu_hover,
        theme.row_alt_bg,
    ];
    let ink = |color| readable_tint(color, theme.text, &surfaces, TEXT_SEARCH_TARGET);
    SettingsColors {
        page,
        group,
        menu,
        menu_active,
        hover,
        menu_hover,
        hairline: mix(group, theme.text, HAIRLINE_TINT),
        control_border: readable_tint(
            mix(group, theme.text_dim, 0.2),
            theme.text,
            &[page, group],
            CONTROL_SEARCH_TARGET,
        ),
        dim: ink(theme.text_dim),
        accent_text: ink(theme.accent),
        error_text: ink(theme.error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast::{contrast_ratio, TEXT_MIN_CONTRAST};
    use crate::theme::{ThemeCatalog, ThemeId, BUILTIN_THEME_IDS};

    #[test]
    fn todo_se_lee_en_los_temas_de_fabrica() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = ThemeCatalog::load(dir.path(), &ThemeId::new("dark-blue"));
        let mut bad = Vec::new();
        for id in BUILTIN_THEME_IDS {
            let theme = catalog.get(&ThemeId::new(id));
            let c = settings_colors(theme);
            assert!(
                relative_luminance(c.page) <= relative_luminance(c.group),
                "{id}"
            );
            assert_eq!(c.menu, theme.toolbar_bg, "{id}");
            let surfaces = [
                ("página", c.page),
                ("grupo", c.group),
                ("menú", c.menu),
                ("sección activa", c.menu_active),
                ("cursor", c.hover),
                ("cursor en el menú", c.menu_hover),
            ];
            for (surface, bg) in surfaces {
                for (ink, color) in [
                    ("texto", theme.text),
                    ("atenuado", c.dim),
                    ("acento", c.accent_text),
                    ("error", c.error_text),
                ] {
                    let ratio = contrast_ratio(color, bg);
                    if ratio < TEXT_MIN_CONTRAST {
                        bad.push(format!("{id}: {ink} sobre {surface} = {ratio:.2}"));
                    }
                }
            }
            for (surface, bg) in [("página", c.page), ("grupo", c.group)] {
                let ratio = contrast_ratio(c.control_border, bg);
                if ratio < CONTROL_MIN_CONTRAST {
                    bad.push(format!("{id}: borde sobre {surface} = {ratio:.2}"));
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
}
