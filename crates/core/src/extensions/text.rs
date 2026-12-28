// Naygo — limpieza de los textos que escriben los autores de extensiones.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Se quita lo que permite disfrazar un nombre: caracteres de control y de cambio de dirección.

/// Limpia un texto de varias líneas: conserva saltos de línea y tabuladores.
pub fn clean_block(text: &str) -> String {
    text.chars()
        .filter(|&c| matches!(c, '\n' | '\t') || !is_deceptive(c))
        .collect()
}

/// Indica si un texto de una línea se puede mostrar tal como viene.
pub fn is_clean_line(text: &str) -> bool {
    text.chars().all(fits_in_line)
}

/// Recorte limpio de un texto ajeno, para nombrarlo en un error.
pub(super) fn excerpt(text: &str) -> String {
    clean_line(text, 80)
}

/// Lo que cabe en una línea de un texto ajeno, hasta `max` caracteres.
pub(crate) fn clean_line(text: &str, max: usize) -> String {
    text.chars()
        .filter(|&c| fits_in_line(c))
        .take(max)
        .collect()
}

fn fits_in_line(c: char) -> bool {
    !is_deceptive(c) && !matches!(c, '\u{2028}' | '\u{2029}')
}

fn is_deceptive(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_loses_control_and_direction_characters() {
        let hidden = (0..=0x1f)
            .chain(0x7f..=0x9f)
            .chain([0x200e, 0x200f, 0x061c])
            .chain(0x202a..=0x202e)
            .chain(0x2066..=0x2069)
            .filter_map(char::from_u32)
            .filter(|c| !matches!(c, '\n' | '\t'));
        for c in hidden {
            assert_eq!(clean_block(&format!("a{c}b")), "ab", "{c:?}");
            assert!(!is_clean_line(&format!("a{c}b")), "{c:?}");
        }
    }

    #[test]
    fn block_keeps_line_breaks_and_tabs() {
        assert_eq!(clean_block("uno\r\n\tdos\n"), "uno\n\tdos\n");
    }

    #[test]
    fn line_has_no_breaks_or_tabs() {
        for text in ["a\nb", "a\tb", "a\rb", "a\u{2028}b", "a\u{2029}b"] {
            assert!(!is_clean_line(text), "{text:?}");
        }
    }

    #[test]
    fn ordinary_writing_is_untouched() {
        for text in [
            "Ñandú, pingüino y café",
            "👩‍🚀 🇨🇱 👍🏽",
            "مرحبا بالعالم",
            "שלום עולם",
            "می‌خواهم",
        ] {
            assert_eq!(clean_block(text), text);
            assert!(is_clean_line(text), "{text:?}");
        }
    }

    #[test]
    fn excerpt_is_clean_and_short() {
        assert_eq!(excerpt("a\n\u{202e}\u{2028}\u{2029}b"), "ab");
        assert_eq!(excerpt(&"ñ".repeat(70_000)).chars().count(), 80);
    }
}
