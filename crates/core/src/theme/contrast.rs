// Naygo — contraste WCAG 2.1 y mezcla de colores de tema (puro, sin UI ni Windows).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Funciones puras que usan tanto la UI (`theme_apply`, para calcular `control-border`) como
//! los tests de contraste de los temas de fábrica.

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

/// Borde de control del tema `theme` (atajo de `control_border` para la UI).
pub fn control_border_of(theme: &Theme) -> ThemeColor {
    control_border(theme.text_dim, theme.text, theme.row_bg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeCatalog, ThemeId, BUILTIN_THEME_IDS};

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
}
