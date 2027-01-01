// Naygo — puente de temas: vuelca los colores del tema activo del core al global `Theme` de
// Slint. Se llama al arrancar y cada vez que se cambia de tema en la configuración.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use crate::Theme;
use naygo_core::theme::contrast::{
    accent_text_marked_of, accent_text_of, control_border_of, error_text_of, icon_accent_of,
    icon_accent_text_of, is_dark, text_on,
};
use naygo_core::theme::settings_colors::settings_colors;
use naygo_core::theme::{Theme as CoreTheme, ThemeColor};
use slint::{Color, ComponentHandle, Global};

/// Convierte un color del core (RGB u8) a un `slint::Color` opaco.
fn col(c: ThemeColor) -> Color {
    Color::from_rgb_u8(c.r, c.g, c.b)
}

/// Aplica todos los colores del tema `t` al global `Theme` de la ventana `ui`.
///
/// Genérico sobre la ventana: cada ventana Slint (AppWindow, ConfigWindow) tiene su PROPIA
/// copia del global `Theme`, así que hay que aplicarlo a cada instancia por separado.
pub fn apply<'a, W>(ui: &'a W, t: &CoreTheme)
where
    W: ComponentHandle,
    Theme<'a>: Global<'a, W>,
{
    let theme = ui.global::<Theme>();
    theme.set_accent(col(t.accent));
    theme.set_panel_bg(col(t.panel_bg));
    theme.set_toolbar_bg(col(t.toolbar_bg));
    theme.set_active_panel_bg(col(t.active_panel_bg));
    theme.set_inactive_panel_bg(col(t.inactive_panel_bg));
    theme.set_row_bg(col(t.row_bg));
    theme.set_row_alt_bg(col(t.row_alt_bg));
    theme.set_row_inactive_bg(col(t.row_inactive_bg));
    theme.set_text(col(t.text));
    theme.set_text_dim(col(t.text_dim));
    theme.set_selection_bg(col(t.selection_bg));
    theme.set_active_bar(col(t.active_bar));
    theme.set_error(col(t.error));
    theme.set_highlight(col(t.highlight));
    theme.set_icon_accent(col(icon_accent_of(t)));
    theme.set_border(col(t.border));
    // Calculado por tema (no es un campo del JSON): sirve también a temas importados.
    theme.set_control_border(col(control_border_of(t)));
    theme.set_on_accent(col(text_on(t.accent)));
    theme.set_on_error(col(text_on(t.error)));
    theme.set_error_text(col(error_text_of(t)));
    theme.set_accent_text(col(accent_text_of(t)));
    theme.set_accent_text_marked(col(accent_text_marked_of(t)));
    theme.set_icon_accent_text(col(icon_accent_text_of(t)));
    let cfg = settings_colors(t);
    theme.set_cfg_page(col(cfg.page));
    theme.set_cfg_group(col(cfg.group));
    theme.set_cfg_menu(col(cfg.menu));
    theme.set_cfg_menu_active(col(cfg.menu_active));
    theme.set_cfg_menu_hover(col(cfg.menu_hover));
    theme.set_cfg_hover(col(cfg.hover));
    theme.set_cfg_hairline(col(cfg.hairline));
    theme.set_cfg_control_border(col(cfg.control_border));
    theme.set_cfg_dim(col(cfg.dim));
    theme.set_cfg_accent_text(col(cfg.accent_text));
    theme.set_cfg_error_text(col(cfg.error_text));
    theme.invoke_follow_theme(is_dark(t));
    theme.set_flat_inactive_panels(t.flat_inactive_panels);
    theme.set_use_inactive_row_color(t.use_inactive_row_color);
}
