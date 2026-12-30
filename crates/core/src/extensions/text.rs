// Naygo — limpieza de los textos que escriben los autores de extensiones.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Se quita lo que permite disfrazar un nombre: caracteres de control y de cambio de dirección. Y se
//! acota lo que ocupa en pantalla: el renderer cierra la aplicación si un glifo pasa de 32.767 px.

/// Ancho del texto con que se calcula cuántos renglones ocupa, en em: 240 px con letra de 12. En un
/// panel más angosto ocupa más, y el panel mide antes de dibujar.
const COLUMN: u32 = 20 * EM;
/// Alto y ancho máximos en em: 24.000 px con la pantalla al 200 %, el máximo que dibuja el panel. Con
/// más escala puede no caber, y el panel lo avisa en vez de dibujarlo.
const MAX_SIDE: u32 = 1_000 * EM;
/// Alto de un renglón, y de uno con escrituras altas como la javanesa o la birmana.
const ROW: u32 = 140;
const TALL_ROW: u32 = 280;
/// El motor de texto cuenta en un byte los caracteres que se dibujan juntos: una letra con sus marcas y
/// con los signos que se le unen por delante. Este tope no cuenta la letra.
const JOINED_MAX: u32 = 200;
/// Las medidas van en centésimas de em.
const EM: u32 = 100;

/// Limpia un texto de varias líneas: conserva tabuladores y saltos de línea, todos como `\n`.
pub fn clean_block(text: &str) -> String {
    text.chars()
        .filter(|&c| matches!(c, '\n' | '\t') || !is_deceptive(c))
        .map(|c| if is_separator(c) { '\n' } else { c })
        .collect()
}

/// Recorta un texto limpio para que se pueda dibujar entero, con o sin ajuste de línea. Indica si
/// cortó algo.
pub fn fit_panel(text: &str) -> (String, bool) {
    let mut fitted = String::new();
    let mut cut = false;
    let mut left = MAX_SIDE;
    for (at, line) in text.split('\n').enumerate() {
        let (mut width, mut tall, mut end) = (0, 0, line.len());
        let (mut word, mut longest) = (0, 0);
        // Los que se unen al último carácter que empieza grupo, por delante y por detrás, y los que se
        // unirían al que venga.
        let (mut before, mut joined, mut ahead) = (0, 0, 0);
        for (at, c) in line.char_indices() {
            let (advance, is_tall) = size(c);
            if stands_alone(c) {
                (before, joined) = (ahead, 0);
            } else {
                joined += 1;
            }
            ahead = if joins_next(c) { ahead + 1 } else { 0 };
            if width + advance > MAX_SIDE - EM || before + joined > JOINED_MAX {
                end = at;
                break;
            }
            width += advance;
            tall += u32::from(is_tall);
            word = if c == ' ' { 0 } else { word + advance };
            longest = longest.max(word);
        }
        // Un renglón se corta porque la palabra siguiente no cupo: le falta menos que esa palabra. Y dos
        // seguidos siempre suman más que la columna; si no, serían uno solo.
        let rows = 1 + width / (COLUMN - longest.min(COLUMN / 2));
        let height = rows * ROW + tall.min(rows) * (TALL_ROW - ROW);
        let Some(rest) = left.checked_sub(height) else {
            return (fitted, true);
        };
        left = rest;
        if at > 0 {
            fitted.push('\n');
        }
        fitted.push_str(&line[..end]);
        if end < line.len() {
            fitted.push('…');
            cut = true;
        }
    }
    (fitted, cut)
}

/// Se une al carácter que sigue: las letras hangul con que parte una sílaba («ᄀ» y «가») y los signos que
/// preceden a un número o una letra (`Prepend` en Unicode 17).
fn joins_next(c: char) -> bool {
    matches!(c,
        '\u{1100}'..='\u{115f}'
        | '\u{a960}'..='\u{a97c}'
        | '\u{600}'..='\u{605}'
        | '\u{6dd}'
        | '\u{70f}'
        | '\u{890}'..='\u{891}'
        | '\u{8e2}'
        | '\u{d4e}'
        | '\u{110bd}'
        | '\u{110cd}'
        | '\u{111c2}'..='\u{111c3}'
        | '\u{113d1}'
        | '\u{1193f}'
        | '\u{11941}'
        | '\u{11a84}'..='\u{11a89}'
        | '\u{11d46}'
        | '\u{11f02}')
}

/// No es una marca del carácter anterior. Igual se le unen los de delante que [`joins_next`].
fn stands_alone(c: char) -> bool {
    match c {
        '©' | '®' => false,
        ' '..='~' | '\u{a0}'..='\u{17f}' => true,
        // Kana, ideogramas y sílabas hangul.
        'ぁ'..='ゖ' | 'ァ'..='ヺ' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}' => true,
        _ => false,
    }
}

/// Ancho máximo de un carácter y si puede agrandar el renglón. Medido en Windows con Consolas, Segoe UI
/// y Verdana, y con las letras que el sistema pone cuando a esas les falta el carácter.
fn size(c: char) -> (u32, bool) {
    match c {
        '%' | '@' | 'W' | 'M' | 'm' | '\t' => (110, false),
        'A'..='Z' | 'w' | '#' | '&' | '+' | '<'..='>' | '^' | '~' => (84, false),
        ' '..='~' => (68, false),
        // Latín con acentos, kana, ideogramas y hangul.
        '\u{a0}'..='\u{17f}'
        | '\u{3040}'..='\u{318f}'
        | '\u{3400}'..='\u{9fff}'
        | '\u{ac00}'..='\u{d7a3}' => (110, false),
        // Otros alfabetos, puntuación, símbolos y emojis.
        '\u{180}'..='\u{77f}'
        | '\u{900}'..='\u{aff}'
        | '\u{e00}'..='\u{fff}'
        | '\u{1e00}'..='\u{2bff}'
        | '\u{2e80}'..='\u{33ff}'
        | '\u{1f000}'..='\u{1faff}' => (170, false),
        _ => (610, true),
    }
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
    !is_deceptive(c) && !is_separator(c) && (!is_invisible(c) || is_writing_aid(c))
}

/// Con qué comparar dos textos de una línea que se ven iguales: en minúsculas y sin lo que no se dibuja.
pub fn visible_key(text: &str) -> String {
    text.chars()
        .filter(|&c| !is_invisible(c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// No se dibuja: los `Default_Ignorable_Code_Point` de Unicode, y el patrón braille en blanco. Los rellenos
/// hangul cuentan además como letras, así que un nombre hecho de ellos no parecería vacío.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}'
        | '\u{34f}'
        | '\u{61c}'
        | '\u{115f}'..='\u{1160}'
        | '\u{17b4}'..='\u{17b5}'
        | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{2800}'
        | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}'
        | '\u{feff}'
        | '\u{ffa0}'
        | '\u{fff0}'..='\u{fff8}'
        | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e0fff}')
}

/// De los que no se dibujan, los que hacen falta para escribir bien: unión de letras (persa, idiomas de la
/// India, emojis), variantes de un carácter, y las letras de las banderas regionales.
fn is_writing_aid(c: char) -> bool {
    matches!(c,
        '\u{200c}'..='\u{200d}'
        | '\u{180b}'..='\u{180d}'
        | '\u{180f}'
        | '\u{fe00}'..='\u{fe0f}'
        | '\u{e0020}'..='\u{e007f}'
        | '\u{e0100}'..='\u{e01ef}')
}

/// Saltos de línea que `str::lines` no cuenta y la pantalla sí.
fn is_separator(c: char) -> bool {
    matches!(c, '\u{2028}' | '\u{2029}')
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
        assert_eq!(clean_block("a\u{2028}b\u{2029}c"), "a\nb\nc");
    }

    #[test]
    fn ordinary_text_fits_whole() {
        let code = format!("{}\n", "    let suma = a + b; // año".repeat(2)).repeat(200);
        // El tailandés no separa las palabras: solo deja un espacio entre frases.
        let thai = ["ก".repeat(120), "ข".repeat(120)].join(" ");
        for text in [
            "",
            "Sin caras.\n\n  fin\n",
            "漢字かな交じり文\n한국어",
            &code,
            &thai,
        ] {
            assert!(fit_panel(text) == (text.into(), false), "{text:.80}");
        }
    }

    #[test]
    fn tall_and_wide_texts_are_cut() {
        for (text, most) in [
            ("a\n".repeat(5_000), 833),
            (format!("{}\n", "a".repeat(1_000)).repeat(250), 14_000),
            (format!("{}\n", "漢".repeat(1_000)).repeat(250), 8_000),
            ("\u{a9c5}\n".repeat(5_000), 417),
            (format!("{}\n", "\u{fdfd}".repeat(1_000)).repeat(250), 700),
        ] {
            let (fitted, cut) = fit_panel(&text);
            let drawn = fitted.chars().filter(|&c| c != '\n').count();
            assert!(
                cut && (most / 2..=most).contains(&drawn),
                "{drawn} de {most}"
            );
        }
        for joined in ["\u{301}", "👩\u{200d}", "\u{1100}", "©\u{200d}"] {
            let (line, cut) = fit_panel(&joined.repeat(150));
            let long = joined.chars().count() > 1;
            assert!(cut == long && line.chars().count() <= 201, "{joined:?}");
        }
        // Un número se une también a los signos que trae antes.
        let number = |marks| "\u{600}".repeat(marks) + "1" + &"\u{301}".repeat(marks);
        let (line, cut) = fit_panel(&number(150));
        assert!(cut && line.chars().count() == 202);
        assert!(fit_panel(&number(100)) == (number(100), false));
        let syllable = "\u{1100}".repeat(200) + "가" + &"\u{11a8}".repeat(200);
        let (line, cut) = fit_panel(&syllable);
        assert!(cut && line.chars().count() <= 202);
        // Entre medio, uno que no se une hacia adelante separa los grupos.
        let apart = "\u{600}".repeat(150) + "\u{301}1" + &"\u{301}".repeat(150);
        assert!(fit_panel(&apart) == (apart.clone(), false));
        let (line, cut) = fit_panel(&"W".repeat(2_000));
        assert!(cut && line.ends_with('…') && line.chars().count() < 1_070);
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
    fn invisible_characters_do_not_make_a_text_different() {
        for text in [
            "Nay\u{200d}go",
            "naygo\u{fe0f}",
            "\u{200c}NAYGO",
            "Na\u{e0061}ygo",
        ] {
            assert!(is_clean_line(text), "{text:?}");
            assert_eq!(visible_key(text), "naygo", "{text:?}");
        }
        assert_ne!(visible_key("Naygo"), visible_key("Nay go"));
        // Ninguno de los que se aceptan puede hacer pasar por escrito un texto en blanco.
        for c in ('\0'..=char::MAX).filter(|&c| is_invisible(c) && fits_in_line(c)) {
            assert!(!c.is_alphanumeric(), "{c:?}");
        }
    }

    #[test]
    fn excerpt_is_clean_and_short() {
        assert_eq!(excerpt("a\n\u{202e}\u{2028}\u{2029}b"), "ab");
        assert_eq!(excerpt(&"ñ".repeat(70_000)).chars().count(), 80);
    }
}
