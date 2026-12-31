// Naygo — contraste WCAG 2.1 y mezcla de colores de tema (puro, sin UI ni Windows).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Funciones puras que usan tanto la UI (`theme_apply`, para calcular `control-border` y los
//! colores de texto sobre acento y error) como los tests de contraste de los temas de fábrica.

use super::{Theme, ThemeColor};

/// Proporción mínima de contraste para bordes de controles (WCAG 1.4.11, componentes UI).
pub const CONTROL_MIN_CONTRAST: f64 = 3.0;

/// Proporción mínima de contraste para texto normal (WCAG 1.4.3, nivel AA).
pub const TEXT_MIN_CONTRAST: f64 = 4.5;

/// Luminancia relativa WCAG 2.1 (0.0 negro, 1.0 blanco).
pub fn relative_luminance(c: ThemeColor) -> f64 {
    let channel = |v: u8| {
        let s = f64::from(v) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

/// Proporción de contraste WCAG 2.1 entre dos colores (1.0 ..= 21.0); simétrica.
pub fn contrast_ratio(a: ThemeColor, b: ThemeColor) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Mezcla lineal en sRGB: `t = 0` devuelve `from`, `t = 1` devuelve `to`.
pub fn mix(from: ThemeColor, to: ThemeColor, t: f64) -> ThemeColor {
    let t = t.clamp(0.0, 1.0);
    let ch = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8;
    ThemeColor::new(ch(from.r, to.r), ch(from.g, to.g), ch(from.b, to.b))
}

/// Fondo del encabezado de columnas: réplica de `Theme.header-bg` (`row-bg.darker(6%)`), que en
/// Slint divide el valor HSV entre 1,06 (equivale a escalar los canales RGB).
pub fn header_bg(row_bg: ThemeColor) -> ThemeColor {
    let ch = |v: u8| (f64::from(v) / 1.06).round() as u8;
    ThemeColor::new(ch(row_bg.r), ch(row_bg.g), ch(row_bg.b))
}

/// Fondo de menús y globos: réplica de `Theme.surface-floating` (`row-bg.brighter(9%)`), que en
/// Slint multiplica el valor HSV por 1,09 sin pasar de 1.
fn floating_bg(row_bg: ThemeColor) -> ThemeColor {
    let max = f64::from(row_bg.r.max(row_bg.g).max(row_bg.b));
    let scale = if max == 0.0 {
        1.0
    } else {
        (255.0 / max).min(1.09)
    };
    let ch = |v: u8| (f64::from(v) * scale).round() as u8;
    ThemeColor::new(ch(row_bg.r), ch(row_bg.g), ch(row_bg.b))
}

/// Objetivo de la búsqueda de `control_border`: un pequeño margen sobre el mínimo 3:1, para que el
/// redondeo a u8 que hace Slint en `darker()` (encabezado) no baje un tema por debajo de 3:1.
const CONTROL_SEARCH_TARGET: f64 = 3.05;

/// Color del borde de controles: `text_dim` mezclado con el fondo de fila en la MENOR proporción
/// que alcance ~3:1 (con margen, ver `CONTROL_SEARCH_TARGET`) contra `row_bg` y contra el
/// encabezado. Si ninguna mezcla lo logra (p. ej. `text_dim` igual al fondo), cae a `text`.
pub fn control_border(text_dim: ThemeColor, text: ThemeColor, row_bg: ThemeColor) -> ThemeColor {
    let header = header_bg(row_bg);
    (0..=100)
        .map(|step| mix(row_bg, text_dim, f64::from(step) / 100.0))
        .find(|c| {
            contrast_ratio(*c, row_bg) >= CONTROL_SEARCH_TARGET
                && contrast_ratio(*c, header) >= CONTROL_SEARCH_TARGET
        })
        .unwrap_or(text)
}

/// Color de texto para un fondo SÓLIDO cualquiera (acento, error): blanco o negro, el que más
/// contraste. Uno de los dos supera siempre 4,5:1 (el peor caso posible es 4,58:1), así que sirve
/// también para temas importados.
pub fn text_on(bg: ThemeColor) -> ThemeColor {
    let white = ThemeColor::new(255, 255, 255);
    let black = ThemeColor::new(0, 0, 0);
    if contrast_ratio(white, bg) >= contrast_ratio(black, bg) {
        white
    } else {
        black
    }
}

/// Opacidades del tinte rojo de los botones destructivos (`DlgBtn` de `op-dialogs.slint`), en
/// reposo y con el cursor encima. El rótulo rojo debe leerse sobre ambas.
const DANGER_TINTS: [f64; 2] = [0.18, 0.28];

/// Objetivo al ajustar un color de texto: un margen sobre 4,5:1 que absorbe el redondeo a u8.
pub(super) const TEXT_SEARCH_TARGET: f64 = 4.6;

/// `color` acercado a `text` lo MÍNIMO para alcanzar `target` sobre todos los `backgrounds`; si ya lo
/// alcanza, vuelve intacto. Conserva el tono (rojo, acento) mientras sea posible.
pub(super) fn readable_tint(
    color: ThemeColor,
    text: ThemeColor,
    backgrounds: &[ThemeColor],
    target: f64,
) -> ThemeColor {
    (0..=100)
        .map(|step| mix(color, text, f64::from(step) / 100.0))
        .find(|c| {
            backgrounds
                .iter()
                .all(|bg| contrast_ratio(*c, *bg) >= target)
        })
        .unwrap_or(text)
}

/// Opacidad de `Theme.hover-bg` (la selección) sobre la superficie que tenga el cursor encima.
const HOVER_TINT: f64 = 0.58;

/// Opacidad de `Theme.active-pane-bg` (el acento): pestaña activa. Es el tinte de acento más fuerte
/// bajo un texto; las filas del filtro (18 %) y su barra (12 %) quedan entre medio.
const ACCENT_TINT: f64 = 0.20;

/// Todo fondo sobre el que se escribe, salvo la selección a plena opacidad: paneles, filas,
/// encabezado y menús, y cada superficie lisa con el cursor encima o teñida de acento.
fn text_surfaces(theme: &Theme) -> Vec<ThemeColor> {
    let plain = [
        theme.panel_bg,
        theme.active_panel_bg,
        theme.inactive_panel_bg,
        theme.row_bg,
        theme.row_inactive_bg,
    ];
    let mut surfaces = vec![
        theme.row_alt_bg,
        header_bg(theme.row_bg),
        floating_bg(theme.row_bg),
    ];
    for bg in plain {
        surfaces.push(bg);
        surfaces.push(mix(bg, theme.selection_bg, HOVER_TINT));
        surfaces.push(mix(bg, theme.accent, ACCENT_TINT));
    }
    surfaces
}

/// Rojo de error para TEXTO: legible sobre las superficies del tema y sobre el tinte de los botones
/// destructivos. `theme.error` queda para fondos, franjas y bordes.
pub fn error_text_of(theme: &Theme) -> ThemeColor {
    let mut backgrounds = text_surfaces(theme);
    backgrounds.extend(DANGER_TINTS.map(|a| mix(theme.panel_bg, theme.error, a)));
    readable_tint(theme.error, theme.text, &backgrounds, TEXT_SEARCH_TARGET)
}

/// Acento para TEXTO. `theme.accent` queda para fondos y bordes; sobre una fila seleccionada se usa
/// `accent_text_marked_of`.
pub fn accent_text_of(theme: &Theme) -> ThemeColor {
    let backgrounds = text_surfaces(theme);
    readable_tint(theme.accent, theme.text, &backgrounds, TEXT_SEARCH_TARGET)
}

/// Acento para TEXTO que puede caer sobre una fila seleccionada. Va aparte porque ahí el acento debe
/// acercarse más al texto, y en el resto perdería su tono.
pub fn accent_text_marked_of(theme: &Theme) -> ThemeColor {
    let mut backgrounds = text_surfaces(theme);
    backgrounds.push(theme.selection_bg);
    readable_tint(theme.accent, theme.text, &backgrounds, TEXT_SEARCH_TARGET)
}

/// Realce para TEXTO (alias de favoritos, nombre nuevo al renombrar en lote), también sobre la fila
/// seleccionada. Un tema sin `icon_accent` hereda `highlight`, que suele ser un fondo muy claro.
pub fn icon_accent_text_of(theme: &Theme) -> ThemeColor {
    let mut backgrounds = text_surfaces(theme);
    backgrounds.push(theme.selection_bg);
    readable_tint(
        theme.icon_accent,
        theme.text,
        &backgrounds,
        TEXT_SEARCH_TARGET,
    )
}

/// Realce para DIBUJOS (estrella de favorito, visto de «copiado», punto de «nuevo»): 3:1. Los temas de
/// fábrica ya cumplen y no cambian; protege a los importados que heredan un `highlight` claro.
pub fn icon_accent_of(theme: &Theme) -> ThemeColor {
    let backgrounds = [
        theme.panel_bg,
        theme.active_panel_bg,
        theme.inactive_panel_bg,
        theme.row_bg,
        theme.selection_bg,
    ];
    readable_tint(
        theme.icon_accent,
        theme.text,
        &backgrounds,
        CONTROL_MIN_CONTRAST,
    )
}

/// ¿Las superficies del tema son oscuras? Decide el modo de los controles estándar de Slint. Se
/// mide en el fondo de fila y no en `base`, que un tema importado puede traer equivocado.
pub fn is_dark(theme: &Theme) -> bool {
    text_on(theme.row_bg) == ThemeColor::new(255, 255, 255)
}

/// Borde de control del tema `theme` (atajo de `control_border` para la UI).
pub fn control_border_of(theme: &Theme) -> ThemeColor {
    control_border(theme.text_dim, theme.text, theme.row_bg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeBase, ThemeCatalog, ThemeId, BUILTIN_THEME_IDS};

    #[test]
    fn contraste_blanco_negro_es_21() {
        let r = contrast_ratio(ThemeColor::new(255, 255, 255), ThemeColor::new(0, 0, 0));
        assert!((r - 21.0).abs() < 1e-9);
    }

    #[test]
    fn mezcla_extremos_y_punto_medio() {
        let (a, b) = (ThemeColor::new(0, 0, 0), ThemeColor::new(200, 100, 50));
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(mix(a, b, 0.5), ThemeColor::new(100, 50, 25));
    }

    #[test]
    fn sin_mezcla_posible_cae_a_text() {
        let bg = ThemeColor::new(30, 30, 30);
        let text = ThemeColor::new(230, 230, 230);
        assert_eq!(control_border(bg, text, bg), text);
    }

    #[test]
    fn todos_los_temas_de_fabrica_cumplen_contraste() {
        let dir = tempfile::tempdir().unwrap();
        let cat = ThemeCatalog::load(dir.path(), &ThemeId::new("dark-blue"));
        for id in BUILTIN_THEME_IDS {
            let t = cat.get(&ThemeId::new(id));
            for (label, bg) in [("row_bg", t.row_bg), ("row_alt_bg", t.row_alt_bg)] {
                let r = contrast_ratio(t.text_dim, bg);
                assert!(r >= TEXT_MIN_CONTRAST, "{id}: text_dim/{label} = {r:.2}");
            }
            let r = contrast_ratio(t.text, t.selection_bg);
            assert!(r >= TEXT_MIN_CONTRAST, "{id}: text/selection_bg = {r:.2}");
            let cb = control_border_of(t);
            let r = contrast_ratio(cb, t.row_bg);
            assert!(
                r >= CONTROL_MIN_CONTRAST,
                "{id}: control-border/row_bg = {r:.2}"
            );
            let r = contrast_ratio(cb, header_bg(t.row_bg));
            assert!(
                r >= CONTROL_MIN_CONTRAST,
                "{id}: control-border/header = {r:.2}"
            );
        }
    }

    #[test]
    fn texto_sobre_fondo_solido_siempre_se_lee() {
        for r in (0..=255).step_by(15) {
            for g in (0..=255).step_by(15) {
                for b in (0..=255).step_by(15) {
                    let bg = ThemeColor::new(r as u8, g as u8, b as u8);
                    let ratio = contrast_ratio(text_on(bg), bg);
                    assert!(ratio >= TEXT_MIN_CONTRAST, "{bg:?} = {ratio:.2}");
                }
            }
        }
    }

    #[test]
    fn tinte_legible_no_toca_un_color_que_ya_se_lee() {
        let (black, white) = (ThemeColor::new(0, 0, 0), ThemeColor::new(255, 255, 255));
        let red = ThemeColor::new(170, 0, 0);
        assert_eq!(readable_tint(red, black, &[white], TEXT_SEARCH_TARGET), red);
        // Sin mezcla posible cae al texto del tema.
        assert_eq!(
            readable_tint(white, white, &[white], TEXT_SEARCH_TARGET),
            white
        );
    }

    /// Cada par texto/fondo que dibujan los diálogos, con los mismos tokens que usa la UI.
    #[test]
    fn textos_de_dialogos_se_leen_en_todos_los_temas_de_fabrica() {
        // `darker(10%)` de Slint divide el valor HSV por 1,1: equivale a escalar los canales.
        let darker = |c: ThemeColor| {
            let ch = |v: u8| (f64::from(v) / 1.1).round() as u8;
            ThemeColor::new(ch(c.r), ch(c.g), ch(c.b))
        };
        let dir = tempfile::tempdir().unwrap();
        let cat = ThemeCatalog::load(dir.path(), &ThemeId::new("dark-blue"));
        let mut bad = Vec::new();
        for id in BUILTIN_THEME_IDS {
            let t = cat.get(&ThemeId::new(id));
            let danger = |alpha| mix(t.panel_bg, t.error, alpha);
            let (error_text, accent_text) = (error_text_of(t), accent_text_of(t));
            let (marked, icon_text) = (accent_text_marked_of(t), icon_accent_text_of(t));
            let (on_accent, on_error) = (text_on(t.accent), text_on(t.error));
            for (label, fg, bg) in [
                ("text/row_bg", t.text, t.row_bg),
                ("text/panel_bg", t.text, t.panel_bg),
                ("text/selection_bg", t.text, t.selection_bg),
                ("text_dim/panel_bg", t.text_dim, t.panel_bg),
                ("text_dim/selection_bg", t.text_dim, t.selection_bg),
                // Botón destructivo con foco: 22 % en reposo, 32 % con el cursor encima.
                ("text/peligro 22", t.text, danger(0.22)),
                ("text/peligro 32", t.text, danger(0.32)),
                ("error_text/peligro 18", error_text, danger(0.18)),
                ("error_text/peligro 28", error_text, danger(0.28)),
                ("error_text/panel_bg", error_text, t.panel_bg),
                ("error_text/row_bg", error_text, t.row_bg),
                ("marcado/selection_bg", marked, t.selection_bg),
                ("realce/selection_bg", icon_text, t.selection_bg),
                // Filas de comparación: el tinte es fijo (naranja y rojo de `file-panel.slint`).
                (
                    "text/distinto",
                    t.text,
                    mix(t.panel_bg, ThemeColor::new(0xd9, 0x77, 0x06), 0.30),
                ),
                (
                    "text/falta",
                    t.text,
                    mix(t.panel_bg, ThemeColor::new(0xdc, 0x26, 0x26), 0.24),
                ),
                ("on_accent/accent", on_accent, t.accent),
                ("on_accent/accent oscuro", on_accent, darker(t.accent)),
                ("on_error/error", on_error, t.error),
                ("on_error/error oscuro", on_error, darker(t.error)),
            ] {
                let r = contrast_ratio(fg, bg);
                if r < TEXT_MIN_CONTRAST {
                    bad.push(format!("{id}: {label} = {r:.2}"));
                }
            }
            for (name, fg) in [
                ("error_text", error_text),
                ("accent_text", accent_text),
                ("marcado", marked),
                ("realce", icon_text),
            ] {
                for (label, bg) in writing_surfaces(t) {
                    let r = contrast_ratio(fg, bg);
                    if r < TEXT_MIN_CONTRAST {
                        bad.push(format!("{id}: {name}/{label} = {r:.2}"));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// Fondos reales de los `.slint`, escritos aparte de `text_surfaces` para no probarla consigo misma.
    fn writing_surfaces(t: &Theme) -> Vec<(&'static str, ThemeColor)> {
        vec![
            ("panel", t.panel_bg),
            ("panel activo", t.active_panel_bg),
            ("panel inactivo", t.inactive_panel_bg),
            ("fila", t.row_bg),
            ("fila alterna", t.row_alt_bg),
            ("fila inactiva", t.row_inactive_bg),
            ("encabezado", header_bg(t.row_bg)),
            ("menú", floating_bg(t.row_bg)),
            ("cursor", mix(t.active_panel_bg, t.selection_bg, 0.58)),
            (
                "cursor inactivo",
                mix(t.inactive_panel_bg, t.selection_bg, 0.58),
            ),
            (
                "selección inactiva",
                mix(t.inactive_panel_bg, t.selection_bg, 0.48),
            ),
            ("pestaña activa", mix(t.active_panel_bg, t.accent, 0.20)),
            ("filtro", mix(t.active_panel_bg, t.accent, 0.18)),
            ("filtro inactivo", mix(t.inactive_panel_bg, t.accent, 0.18)),
        ]
    }

    /// Un tema importado con paneles muy distintos entre sí y un realce heredado casi blanco.
    #[test]
    fn un_tema_importado_tambien_se_lee() {
        let mut t = Theme::from_json(
            r##"{"base":"light","text":"#101010","accent":"#6fa8ff","error":"#ff8080",
                "highlight":"#fff9c0","panel_bg":"#ffffff","row_bg":"#ffffff",
                "row_alt_bg":"#f4f4f4","selection_bg":"#cce0ff"}"##,
        )
        .unwrap();
        t.active_panel_bg = ThemeColor::new(0xe0, 0xe8, 0xd0);
        t.inactive_panel_bg = ThemeColor::new(0xd0, 0xd0, 0xd8);
        t.row_inactive_bg = ThemeColor::new(0xd8, 0xd0, 0xd0);
        for (label, bg) in writing_surfaces(&t) {
            for fg in [
                error_text_of(&t),
                accent_text_of(&t),
                accent_text_marked_of(&t),
                icon_accent_text_of(&t),
            ] {
                let r = contrast_ratio(fg, bg);
                assert!(r >= TEXT_MIN_CONTRAST, "{label}: {r:.2}");
            }
        }
        for bg in [t.active_panel_bg, t.inactive_panel_bg, t.selection_bg] {
            assert!(contrast_ratio(icon_accent_of(&t), bg) >= CONTROL_MIN_CONTRAST);
        }
    }

    /// El realce también pinta íconos (estrella, visto bueno): 3:1, el mínimo para gráficos. En
    /// Windows XP heredaba un amarillo de fondo y quedaba en 1,0:1.
    #[test]
    fn el_realce_de_iconos_se_distingue_en_todos_los_temas_de_fabrica() {
        let dir = tempfile::tempdir().unwrap();
        let cat = ThemeCatalog::load(dir.path(), &ThemeId::new("dark-blue"));
        for id in BUILTIN_THEME_IDS {
            let t = cat.get(&ThemeId::new(id));
            for bg in [t.panel_bg, t.row_bg, t.selection_bg, t.toolbar_bg] {
                let r = contrast_ratio(t.icon_accent, bg);
                assert!(r >= CONTROL_MIN_CONTRAST, "{id}: icon_accent = {r:.2}");
            }
            assert_eq!(icon_accent_of(t), t.icon_accent, "{id}");
        }
    }

    #[test]
    fn el_modo_oscuro_coincide_con_la_base_de_los_temas_de_fabrica() {
        let dir = tempfile::tempdir().unwrap();
        let cat = ThemeCatalog::load(dir.path(), &ThemeId::new("dark-blue"));
        for id in BUILTIN_THEME_IDS {
            let t = cat.get(&ThemeId::new(id));
            assert_eq!(is_dark(t), t.base == ThemeBase::Dark, "{id}");
        }
    }
}
