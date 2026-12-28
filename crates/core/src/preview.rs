// Naygo — clasificación y truncado para la vista previa liviana (puro, sin egui).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Lógica PURA del panel Preview: decide qué tipo de vista previa admite una ruta
//! según las reglas configuradas (toggle + alias por extensión) y trunca el texto a un
//! tope de líneas y de bytes. No toca disco ni egui: la UI lee el archivo en un worker y
//! aplica esto.

use serde::{Deserialize, Serialize};

/// El tipo de vista previa que admite un archivo, decidido por su extensión.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    /// Texto plano (se muestran las primeras líneas en monospace).
    Text,
    /// Imagen liviana (se decodifica y se muestra escalada).
    Image,
    /// SVG: imagen vectorial. Se rasteriza a RGBA en el worker y se muestra como imagen.
    Svg,
    /// PDF: se muestra el TEXTO extraído + metadatos (nº páginas). NO se renderiza la página
    /// (preview liviano, sin DLLs): la salida es texto.
    Pdf,
    /// Modelo 3D STL/3MF: se rasteriza por CPU a una imagen estática en el worker.
    Mesh,
    /// Sin vista previa (video/audio/binario/desconocido): NUNCA se lee el archivo.
    None,
}

/// Extensiones de imagen previsualizables. Fijas en v1 (el decoder de `image` soporta
/// todas: png/jpeg/bmp/gif/webp/ico).
pub const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "apng", "bmp", "gif", "webp", "ico"];

/// Extensión de imagen vectorial: se rasteriza con resvg (no la decodifica `image`).
pub const SVG_EXTENSIONS: &[&str] = &["svg"];

/// Extensión de documento PDF: preview de texto + metadatos (sin render de página).
pub const PDF_EXTENSIONS: &[&str] = &["pdf"];

/// Modelos de impresión 3D previsualizables con el rasterizador CPU de Naygo.
pub const MESH_EXTENSIONS: &[&str] = &["stl", "3mf"];

/// Extensiones de texto previsualizables por defecto. La UI permite editar la lista en
/// Configuración; esta es la semilla.
pub const DEFAULT_TEXT_EXTENSIONS: &[&str] = &[
    "txt", "log", "md", "json", "xml", "csv", "toml", "yaml", "yml", "ini", "rs", "py", "js",
    "html", "java", "ts", "c", "cpp", "h", "css", "sh", "bat", "cfg", "conf", "go", "rb", "php",
    "sql", "kt", "swift", "lua", "sif",
];

/// Tope de líneas que se muestran de un archivo de texto. 250 líneas deja recorrer un bloque
/// útil de letras, logs y README sin transformar la vista previa en un editor ni aumentar el
/// límite de lectura en memoria (que continúa fijo en `TEXT_MAX_BYTES`).
pub const TEXT_MAX_LINES: usize = 250;
/// Límites que la persona puede elegir para la lectura del preview de texto. El máximo de 1 MiB
/// queda bajo el límite del protocolo aislado y mantiene acotado el trabajo incluso con resaltado.
pub const TEXT_MAX_BYTES_OPTIONS: &[u32] = &[64 * 1024, 256 * 1024, 512 * 1024, 1024 * 1024];
/// Tope conservador usado cuando una configuración antigua no contiene la opción.
pub const DEFAULT_TEXT_MAX_BYTES: u32 = 256 * 1024;
/// Máximo fijo para validar settings importados o editados externamente.
pub const TEXT_MAX_BYTES: usize = 1024 * 1024;

/// Normaliza un límite persistido a una de las opciones expuestas por la interfaz.
pub fn normalize_text_max_bytes(bytes: u32) -> u32 {
    TEXT_MAX_BYTES_OPTIONS
        .iter()
        .copied()
        .min_by_key(|candidate| candidate.abs_diff(bytes))
        .unwrap_or(DEFAULT_TEXT_MAX_BYTES)
}
/// Tope de caracteres por línea. Una línea más larga se recorta (con marcador). Defensa dura:
/// el renderizador por software de Slint posiciona cada glifo en coordenadas i16 (máx ~32767px);
/// una línea larguísima (típica en logs) sin ajuste empuja un glifo fuera de ese rango y la app
/// caía al pintarla. Recortar la línea + ajustar el texto en la UI evita el desborde de raíz.
pub const TEXT_MAX_LINE_CHARS: usize = 1000;
/// Tope de bytes de una imagen para intentar decodificarla (más grande → "muy grande").
pub const IMAGE_MAX_BYTES: u64 = 20 * 1024 * 1024;
/// Lado máximo (px) de la textura de la imagen: si excede, se reescala antes de subirla.
///
/// 2048 px mantiene nítidas las vistas ajustadas y permite inspección a tamaño natural en la
/// mayoría de capturas y gráficos, sin convertir la vista previa en un visor que cargue bitmaps
/// enormes. El límite del archivo codificado continúa siendo `IMAGE_MAX_BYTES`.
pub const IMAGE_MAX_SIDE: u32 = 2048;

/// Lenguaje para el resaltado de sintaxis (set curado). `as_str` es la clave estable de
/// serialización y el nombre que `core::highlight` mapea a la gramática de syntect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeLang {
    Xml,
    Json,
    Html,
    Css,
    JavaScript,
    C,
    Cpp,
    Java,
    Python,
    Rust,
    Sql,
    Bash,
    Markdown,
    Yaml,
    Toml,
    Ini,
}

impl CodeLang {
    /// Clave estable (serialización + búsqueda). Minúsculas, sin espacios.
    pub fn as_str(self) -> &'static str {
        match self {
            CodeLang::Xml => "xml",
            CodeLang::Json => "json",
            CodeLang::Html => "html",
            CodeLang::Css => "css",
            CodeLang::JavaScript => "javascript",
            CodeLang::C => "c",
            CodeLang::Cpp => "cpp",
            CodeLang::Java => "java",
            CodeLang::Python => "python",
            CodeLang::Rust => "rust",
            CodeLang::Sql => "sql",
            CodeLang::Bash => "bash",
            CodeLang::Markdown => "markdown",
            CodeLang::Yaml => "yaml",
            CodeLang::Toml => "toml",
            CodeLang::Ini => "ini",
        }
    }

    /// El lenguaje cuya clave es `s`, o `None` si ninguno coincide. (No es `FromStr`: devuelve
    /// `Option`, no `Result`, porque "clave desconocida" no es un error sino un caso normal.)
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<CodeLang> {
        CodeLang::all().into_iter().find(|l| l.as_str() == s)
    }

    /// Lenguaje deducido por la extensión de archivo (sin punto, en minúsculas). Cubre las
    /// extensiones reales (`rs`, `py`, `js`, …), no solo la clave estable: `as_str()` da
    /// nombres largos ("rust"), pero los archivos llevan la extensión corta. `None` si la
    /// extensión no corresponde a ningún lenguaje del set.
    pub fn from_extension(ext: &str) -> Option<CodeLang> {
        match ext {
            "xml" => Some(CodeLang::Xml),
            "json" => Some(CodeLang::Json),
            "html" | "htm" => Some(CodeLang::Html),
            "css" => Some(CodeLang::Css),
            "js" | "mjs" | "cjs" => Some(CodeLang::JavaScript),
            "ts" => Some(CodeLang::JavaScript),
            "c" | "h" => Some(CodeLang::C),
            "cpp" | "cc" | "cxx" | "hpp" | "hxx" => Some(CodeLang::Cpp),
            "java" => Some(CodeLang::Java),
            "py" => Some(CodeLang::Python),
            "rs" => Some(CodeLang::Rust),
            "sql" => Some(CodeLang::Sql),
            "sh" | "bash" => Some(CodeLang::Bash),
            "md" | "markdown" => Some(CodeLang::Markdown),
            "yaml" | "yml" => Some(CodeLang::Yaml),
            "toml" => Some(CodeLang::Toml),
            "ini" | "cfg" | "conf" => Some(CodeLang::Ini),
            _ => None,
        }
    }

    /// Todos los lenguajes en orden estable (para poblar el combobox).
    pub fn all() -> [CodeLang; 16] {
        [
            CodeLang::Xml,
            CodeLang::Json,
            CodeLang::Html,
            CodeLang::Css,
            CodeLang::JavaScript,
            CodeLang::C,
            CodeLang::Cpp,
            CodeLang::Java,
            CodeLang::Python,
            CodeLang::Rust,
            CodeLang::Sql,
            CodeLang::Bash,
            CodeLang::Markdown,
            CodeLang::Yaml,
            CodeLang::Toml,
            CodeLang::Ini,
        ]
    }
}

/// Modo de previsualización forzado por extensión. `Auto` = clasificación por extensión
/// (el comportamiento histórico); los demás fuerzan el tipo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ViewMode {
    #[default]
    Auto,
    Text,
    Image,
    Code(CodeLang),
}

/// Regla de previsualización para UNA extensión: si se previsualiza y con qué modo de vista.
/// Editable en Configuración.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewRule {
    /// Extensión sin punto, en minúscula ("sif", "txt", "png").
    pub ext: String,
    /// Si se previsualiza esta extensión.
    pub enabled: bool,
    /// Modo de vista: `Auto` clasifica por extensión; `Text`/`Image`/`Code(lang)` fuerzan.
    #[serde(default)]
    pub view: ViewMode,
}

/// Construye una regla desde el formato viejo (`treat_as` como alias de extensión), para
/// migrar settings.json previos: alias de lenguaje conocido → `Code`; alias de imagen →
/// `Image`; alias de texto → `Text`; resto (o `None`) → `Auto`.
pub fn rule_from_legacy(ext: &str, enabled: bool, treat_as: Option<&str>) -> PreviewRule {
    let view = match treat_as {
        None => ViewMode::Auto,
        Some(a) => {
            let a = a.trim().trim_start_matches('.').to_lowercase();
            if let Some(l) = CodeLang::from_str(&a) {
                ViewMode::Code(l)
            } else if IMAGE_EXTENSIONS.contains(&a.as_str()) || SVG_EXTENSIONS.contains(&a.as_str())
            {
                ViewMode::Image
            } else if DEFAULT_TEXT_EXTENSIONS.contains(&a.as_str()) {
                ViewMode::Text
            } else {
                ViewMode::Auto
            }
        }
    };
    PreviewRule {
        ext: ext.to_string(),
        enabled,
        view,
    }
}

/// Clasifica una ruta según las reglas configuradas. Resuelve el alias `treat_as` (un
/// salto, sin ciclar) y luego decide Text/Image/None por la extensión efectiva. Una
/// extensión sin regla, o con la regla deshabilitada, es `None`.
pub fn classify_rules(path: &std::path::Path, rules: &[PreviewRule]) -> PreviewKind {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if ext.is_empty() {
        return PreviewKind::None;
    }
    let Some(rule) = rules.iter().find(|r| r.ext == ext) else {
        return PreviewKind::None;
    };
    if !rule.enabled {
        return PreviewKind::None;
    }
    // El modo de vista decide: Auto clasifica por la propia extensión; el resto fuerza.
    // Code(_) se previsualiza como texto (el lenguaje se lee aparte con `code_lang_for`).
    match &rule.view {
        ViewMode::Auto => kind_of_extension(&ext),
        ViewMode::Text => PreviewKind::Text,
        ViewMode::Image => PreviewKind::Image,
        ViewMode::Code(_) => PreviewKind::Text,
    }
}

/// Lenguaje de código para el resaltado de `path`. Si una regla fuerza `Code(l)`, gana ese
/// (manda sobre el global). Si la regla es `Auto` (o no hay regla que fuerce Text/Image) y
/// `auto_highlight` está activo, intenta deducir el lenguaje por la extensión conocida.
pub fn code_lang_for(
    path: &std::path::Path,
    rules: &[PreviewRule],
    auto_highlight: bool,
) -> Option<CodeLang> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if ext.is_empty() {
        return None;
    }
    let rule = rules.iter().find(|r| r.ext == ext && r.enabled);
    // 1) Regla que fuerza un lenguaje: manda siempre.
    if let Some(PreviewRule {
        view: ViewMode::Code(l),
        ..
    }) = rule
    {
        return Some(*l);
    }
    // 2) Global ON + (regla Auto o sin regla que fuerce Text/Image): deducir por extensión.
    let forces_non_code = matches!(
        rule,
        Some(PreviewRule {
            view: ViewMode::Text,
            ..
        }) | Some(PreviewRule {
            view: ViewMode::Image,
            ..
        })
    );
    if auto_highlight && !forces_non_code {
        return CodeLang::from_extension(&ext);
    }
    None
}

/// Tipo intrínseco de una extensión (sin reglas): imagen fija, o texto si está en la
/// lista semilla de texto, o None. Lo usa `classify_rules` tras resolver el alias.
fn kind_of_extension(ext: &str) -> PreviewKind {
    if IMAGE_EXTENSIONS.contains(&ext) {
        PreviewKind::Image
    } else if SVG_EXTENSIONS.contains(&ext) {
        PreviewKind::Svg
    } else if PDF_EXTENSIONS.contains(&ext) {
        PreviewKind::Pdf
    } else if MESH_EXTENSIONS.contains(&ext) {
        PreviewKind::Mesh
    } else if DEFAULT_TEXT_EXTENSIONS.contains(&ext) {
        PreviewKind::Text
    } else {
        PreviewKind::None
    }
}

/// Reglas por defecto: cada extensión de texto semilla + cada imagen, todas
/// habilitadas y sin alias.
pub fn default_preview_rules() -> Vec<PreviewRule> {
    let mk = |e: &&str| PreviewRule {
        ext: (*e).to_string(),
        enabled: true,
        view: ViewMode::Auto,
    };
    DEFAULT_TEXT_EXTENSIONS
        .iter()
        .chain(IMAGE_EXTENSIONS.iter())
        .chain(SVG_EXTENSIONS.iter())
        .chain(PDF_EXTENSIONS.iter())
        .chain(MESH_EXTENSIONS.iter())
        .map(mk)
        .collect()
}

/// Migra un CSV viejo de extensiones de texto a reglas (cada una habilitada, sin
/// alias) + las reglas de imagen por defecto. Para settings.json previos (lote 2).
pub fn rules_from_csv(csv: &str) -> Vec<PreviewRule> {
    let mut rules: Vec<PreviewRule> = parse_text_extensions(csv)
        .into_iter()
        .map(|ext| PreviewRule {
            ext,
            enabled: true,
            view: ViewMode::Auto,
        })
        .collect();
    // Agregar las imágenes + SVG + PDF que falten (habilitadas).
    for ext in IMAGE_EXTENSIONS
        .iter()
        .chain(SVG_EXTENSIONS.iter())
        .chain(PDF_EXTENSIONS.iter())
        .chain(MESH_EXTENSIONS.iter())
    {
        if !rules.iter().any(|r| r.ext == *ext) {
            rules.push(PreviewRule {
                ext: (*ext).to_string(),
                enabled: true,
                view: ViewMode::Auto,
            });
        }
    }
    rules
}

/// Extrae la extensión de una ruta en minúsculas (sin punto). Vacío si no tiene.
fn extension_lower(path: &std::path::Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Clasifica una ruta según su extensión y la lista de extensiones de texto configurada.
/// Las imágenes son fijas (`IMAGE_EXTENSIONS`); el resto del trabajo (leer/decodificar)
/// lo hace el worker. `text_exts` debe venir en minúsculas.
pub fn classify(path: &std::path::Path, text_exts: &[String]) -> PreviewKind {
    let ext = extension_lower(path);
    if ext.is_empty() {
        return PreviewKind::None;
    }
    if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        return PreviewKind::Image;
    }
    if SVG_EXTENSIONS.contains(&ext.as_str()) {
        return PreviewKind::Svg;
    }
    if PDF_EXTENSIONS.contains(&ext.as_str()) {
        return PreviewKind::Pdf;
    }
    if MESH_EXTENSIONS.contains(&ext.as_str()) {
        return PreviewKind::Mesh;
    }
    if text_exts.iter().any(|e| e == &ext) {
        return PreviewKind::Text;
    }
    PreviewKind::None
}

/// Parsea la lista de extensiones de texto desde un String separado por comas (como se
/// guarda en Settings). Normaliza a minúsculas, quita puntos/espacios y vacíos.
pub fn parse_text_extensions(csv: &str) -> Vec<String> {
    csv.split(',')
        .map(|s| s.trim().trim_start_matches('.').to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// La lista de extensiones de texto por defecto como CSV (para el default del Setting).
pub fn default_text_extensions_csv() -> String {
    DEFAULT_TEXT_EXTENSIONS.join(", ")
}

/// Resultado de truncar un texto para la vista previa.
pub struct TruncatedText {
    /// El texto a mostrar (a lo más `TEXT_MAX_LINES` líneas).
    pub text: String,
    /// Si se truncó (por líneas o por bytes): la UI agrega un aviso final.
    pub truncated: bool,
}

/// Decodifica texto para la vista previa sin asumir que todo `.txt` moderno es UTF-8. Orden:
/// UTF-8 válido, UTF-16 con BOM y finalmente Windows-1252 (la codificación histórica de la gran
/// mayoría de TXT creados por aplicaciones Windows en español). Así `Peñalolén` no termina como
/// `Pe�alol�n`; los bytes inválidos aislados quedan reemplazados solo cuando CP-1252 no los define.
pub fn decode_text_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes
        .strip_prefix(&[0xff, 0xfe])
        .filter(|rest| rest.len() % 2 == 0)
    {
        let words: Vec<u16> = rest
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16_lossy(&words);
    }
    if let Some(rest) = bytes
        .strip_prefix(&[0xfe, 0xff])
        .filter(|rest| rest.len() % 2 == 0)
    {
        let words: Vec<u16> = rest
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16_lossy(&words);
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.strip_prefix('\u{feff}').unwrap_or(utf8).to_owned();
    }
    bytes.iter().map(|&b| windows_1252_char(b)).collect()
}

fn windows_1252_char(byte: u8) -> char {
    match byte {
        0x80 => '€',
        0x82 => '‚',
        0x83 => 'ƒ',
        0x84 => '„',
        0x85 => '…',
        0x86 => '†',
        0x87 => '‡',
        0x88 => 'ˆ',
        0x89 => '‰',
        0x8a => 'Š',
        0x8b => '‹',
        0x8c => 'Œ',
        0x8e => 'Ž',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0x98 => '˜',
        0x99 => '™',
        0x9a => 'š',
        0x9b => '›',
        0x9c => 'œ',
        0x9e => 'ž',
        0x9f => 'Ÿ',
        0x81 | 0x8d | 0x8f | 0x90 | 0x9d => '\u{fffd}',
        _ => byte as char,
    }
}

/// Deja `\n` como único salto de línea. `str::lines` solo conoce `\n` y `\r\n`, pero la vista previa
/// también corta en estos otros: sin normalizarlos, un archivo pasaba el tope de líneas sin contar.
fn normalize_line_breaks(s: &str) -> std::borrow::Cow<'_, str> {
    const OTHER_BREAKS: [char; 6] = ['\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'];
    if s.contains(OTHER_BREAKS) {
        s.replace("\r\n", "\n").replace(OTHER_BREAKS, "\n").into()
    } else {
        s.into()
    }
}

/// Recorta cada línea de `s` a `TEXT_MAX_LINE_CHARS` caracteres (añadiendo `…` a las
/// recortadas) y conserva a lo más `TEXT_MAX_LINES` líneas. Devuelve el texto y si recortó algo. Defensa contra el
/// desborde i16 del renderizador por software de Slint con líneas larguísimas. Útil para
/// textos que NO pasan por `truncate_text` (p. ej. el texto extraído de un PDF).
pub fn clip_long_lines(s: &str) -> (String, bool) {
    let s = normalize_line_breaks(s);
    let mut out = String::with_capacity(s.len());
    let mut clipped = false;
    for (i, line) in s.lines().enumerate() {
        if i >= TEXT_MAX_LINES {
            clipped = true;
            break;
        }
        if i > 0 {
            out.push('\n');
        }
        if line.chars().count() > TEXT_MAX_LINE_CHARS {
            out.extend(line.chars().take(TEXT_MAX_LINE_CHARS));
            out.push('…');
            clipped = true;
        } else {
            out.push_str(line);
        }
    }
    (out, clipped)
}

/// Trunca `bytes` ya decodificados de forma tolerante a las primeras `TEXT_MAX_LINES` líneas.
/// Marca `truncated` si había más líneas que el tope O si el buffer ya venía cortado por
/// bytes (`hit_byte_cap`). No agrega el aviso: eso es presentación (i18n) de la UI.
pub fn truncate_text(bytes: &[u8], hit_byte_cap: bool) -> TruncatedText {
    // A preview byte cap can land in the middle of a UTF-8 scalar or UTF-16 code unit.
    // Preserve the valid prefix in that case; otherwise decode_text_bytes would classify the
    // entire UTF-8 file as Windows-1252 (or lose UTF-16's BOM) and corrupt otherwise valid text.
    let bytes = if hit_byte_cap {
        text_prefix_at_encoding_boundary(bytes)
    } else {
        bytes
    };
    let s = decode_text_bytes(bytes);
    let s = normalize_line_breaks(&s);
    let mut out = String::new();
    let mut more_lines = false;
    let mut clipped_line = false;
    for (i, line) in s.lines().enumerate() {
        if i >= TEXT_MAX_LINES {
            more_lines = true;
            break;
        }
        if i > 0 {
            out.push('\n');
        }
        // Recorte por línea: cuenta caracteres (no bytes) para no partir un carácter
        // multibyte. Una línea más larga que el tope se trunca y se añade un marcador.
        if line.chars().count() > TEXT_MAX_LINE_CHARS {
            out.extend(line.chars().take(TEXT_MAX_LINE_CHARS));
            out.push('…');
            clipped_line = true;
        } else {
            out.push_str(line);
        }
    }
    TruncatedText {
        text: out,
        truncated: more_lines || hit_byte_cap || clipped_line,
    }
}

fn text_prefix_at_encoding_boundary(bytes: &[u8]) -> &[u8] {
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        return utf16_prefix_at_boundary(bytes, rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        return utf16_prefix_at_boundary(bytes, rest, false);
    }
    match std::str::from_utf8(bytes) {
        Err(error) if error.error_len().is_none() => &bytes[..error.valid_up_to()],
        _ => bytes,
    }
}

fn utf16_prefix_at_boundary<'a>(bytes: &'a [u8], rest: &[u8], little_endian: bool) -> &'a [u8] {
    let mut end = bytes.len() - (rest.len() % 2);
    if end >= 4 {
        let last = if little_endian {
            u16::from_le_bytes([bytes[end - 2], bytes[end - 1]])
        } else {
            u16::from_be_bytes([bytes[end - 2], bytes[end - 1]])
        };
        // Do not turn a valid but cut surrogate pair into U+FFFD at the end of the preview.
        if (0xd800..=0xdbff).contains(&last) {
            end -= 2;
        }
    }
    &bytes[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn todos_los_saltos_de_linea_cuentan_para_el_tope() {
        for salto in [
            "\n", "\r\n", "\r", "\u{b}", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}",
        ] {
            let src = format!("á{salto}").repeat(TEXT_MAX_LINES + 50);
            let t = truncate_text(src.as_bytes(), false);
            assert_eq!(t.text.split('\n').count(), TEXT_MAX_LINES, "{salto:?}");
            assert!(t.truncated, "{salto:?}");
            assert!(t.text.chars().all(|c| c == 'á' || c == '\n'), "{salto:?}");
        }
        assert_eq!(clip_long_lines("uno\u{2028}dos").0, "uno\ndos");
        let (body, clipped) = clip_long_lines(&"a\n".repeat(TEXT_MAX_LINES + 1));
        assert_eq!((body.lines().count(), clipped), (TEXT_MAX_LINES, true));
    }

    #[test]
    fn clasifica_imagen_texto_y_nada() {
        let texts: Vec<String> = parse_text_extensions("txt,md,rs");
        assert_eq!(classify(Path::new("a.PNG"), &texts), PreviewKind::Image);
        assert_eq!(classify(Path::new("a.jpg"), &texts), PreviewKind::Image);
        assert_eq!(classify(Path::new("a.txt"), &texts), PreviewKind::Text);
        assert_eq!(classify(Path::new("a.MD"), &texts), PreviewKind::Text);
        // Extensión de texto NO configurada → None.
        assert_eq!(classify(Path::new("a.json"), &texts), PreviewKind::None);
        // Video/binario → None.
        assert_eq!(classify(Path::new("a.mp4"), &texts), PreviewKind::None);
        assert_eq!(classify(Path::new("a.exe"), &texts), PreviewKind::None);
        // Sin extensión → None.
        assert_eq!(classify(Path::new("LICENSE"), &texts), PreviewKind::None);
    }

    #[test]
    fn clasifica_svg_y_pdf() {
        let texts: Vec<String> = parse_text_extensions("txt");
        // classify (lista de texto): svg/pdf tienen su propio tipo, no dependen de la lista.
        assert_eq!(classify(Path::new("dibujo.SVG"), &texts), PreviewKind::Svg);
        assert_eq!(classify(Path::new("doc.pdf"), &texts), PreviewKind::Pdf);
        // classify_rules (reglas por defecto): idem, ambas habilitadas de fábrica.
        let rules = default_preview_rules();
        assert_eq!(classify_rules(Path::new("a.svg"), &rules), PreviewKind::Svg);
        assert_eq!(classify_rules(Path::new("a.pdf"), &rules), PreviewKind::Pdf);
        // `.sif` se usa como archivo de texto; Auto debe mostrarlo como texto sin que el
        // usuario tenga que cambiar el modo manualmente.
        assert_eq!(
            classify_rules(Path::new("a.sif"), &rules),
            PreviewKind::Text
        );
    }

    #[test]
    fn parse_extensiones_normaliza() {
        let v = parse_text_extensions("  TXT , .md ,, json ,");
        assert_eq!(v, vec!["txt", "md", "json"]);
    }

    #[test]
    fn texto_windows_1252_preserva_tildes_y_enies() {
        let text = decode_text_bytes(b"Pe\xf1alol\xe9n: coraz\xf3n");
        assert_eq!(text, "Peñalolén: corazón");
    }

    #[test]
    fn texto_utf16_con_bom_se_decodifica() {
        let bytes = [0xff, 0xfe, b'H', 0, b'o', 0, b'l', 0, b'a', 0];
        assert_eq!(decode_text_bytes(&bytes), "Hola");
    }

    #[test]
    fn limite_de_bytes_utf8_no_corrompe_un_caracter_multibyte_cortado() {
        let bytes = [b'A', b' ', 0xe2, 0x82]; // prefijo incompleto de “€” al alcanzar el tope
        let text = truncate_text(&bytes, true);
        assert_eq!(text.text, "A ");
        assert!(text.truncated);
    }

    #[test]
    fn limite_de_bytes_utf16_descarta_unidad_o_surrogate_incompleto() {
        let odd_unit = [0xff, 0xfe, b'H', 0, b'i', 0, 0x3d];
        assert_eq!(truncate_text(&odd_unit, true).text, "Hi");

        let cut_pair = [0xfe, 0xff, 0xd8, 0x3d]; // surrogate alto sin su pareja baja
        assert_eq!(truncate_text(&cut_pair, true).text, "");
    }

    #[test]
    fn default_csv_round_trip() {
        let csv = default_text_extensions_csv();
        let parsed = parse_text_extensions(&csv);
        assert_eq!(parsed.len(), DEFAULT_TEXT_EXTENSIONS.len());
        assert!(parsed.contains(&"txt".to_string()));
        assert!(parsed.contains(&"json".to_string()));
    }

    #[test]
    fn trunca_por_lineas() {
        // 350 líneas → se muestran 250 y se marca truncado.
        let src: String = (0..350).map(|i| format!("línea {i}\n")).collect();
        let t = truncate_text(src.as_bytes(), false);
        assert_eq!(t.text.lines().count(), TEXT_MAX_LINES);
        assert!(t.truncated);
        assert!(t.text.starts_with("línea 0"));
    }

    #[test]
    fn no_trunca_si_cabe() {
        let src = "una\ndos\ntres";
        let t = truncate_text(src.as_bytes(), false);
        assert_eq!(t.text, "una\ndos\ntres");
        assert!(!t.truncated);
    }

    #[test]
    fn marca_truncado_si_se_corto_por_bytes() {
        // Pocas líneas pero el buffer venía cortado por el tope de bytes.
        let src = "una\ndos";
        let t = truncate_text(src.as_bytes(), true);
        assert!(t.truncated, "el corte por bytes también marca truncado");
    }

    #[test]
    fn texto_no_utf8_es_lossy_sin_panic() {
        let bytes = [0xff, 0xfe, b'h', b'i', b'\n'];
        let t = truncate_text(&bytes, false);
        assert!(t.text.contains("hi"));
    }

    #[test]
    fn recorta_linea_larguisima_y_marca_truncado() {
        // Una sola línea más larga que el tope por línea (caso típico de logs): se recorta a
        // TEXT_MAX_LINE_CHARS + el marcador, y se marca truncado. Esto evita que el render por
        // software posicione un glifo fuera del rango i16 (~32767px) y caiga.
        let src = "x".repeat(TEXT_MAX_LINE_CHARS + 500);
        let t = truncate_text(src.as_bytes(), false);
        assert!(t.truncated, "una línea recortada marca truncado");
        // La línea resultante tiene a lo más el tope + 1 carácter (el marcador …).
        let first_line = t.text.lines().next().unwrap();
        assert_eq!(first_line.chars().count(), TEXT_MAX_LINE_CHARS + 1);
        assert!(first_line.ends_with('…'));
    }

    #[test]
    fn no_recorta_linea_dentro_del_tope() {
        let src = "x".repeat(TEXT_MAX_LINE_CHARS); // exactamente el tope: no se recorta
        let t = truncate_text(src.as_bytes(), false);
        assert!(!t.truncated);
        assert_eq!(t.text.chars().count(), TEXT_MAX_LINE_CHARS);
        assert!(!t.text.contains('…'));
    }

    #[test]
    fn clip_long_lines_recorta_solo_las_largas() {
        let corta = "hola";
        let larga = "y".repeat(TEXT_MAX_LINE_CHARS + 10);
        let src = format!("{corta}\n{larga}\notra");
        let (out, clipped) = clip_long_lines(&src);
        assert!(clipped);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "hola"); // corta intacta
        assert_eq!(lines[1].chars().count(), TEXT_MAX_LINE_CHARS + 1); // recortada + …
        assert!(lines[1].ends_with('…'));
        assert_eq!(lines[2], "otra");
    }

    #[test]
    fn clip_long_lines_no_marca_si_todo_corto() {
        let (out, clipped) = clip_long_lines("una\ndos\ntres");
        assert!(!clipped);
        assert_eq!(out, "una\ndos\ntres");
    }

    #[test]
    fn classify_con_reglas_toggle_y_alias() {
        let rules = vec![
            PreviewRule {
                ext: "txt".into(),
                enabled: true,
                view: ViewMode::Auto,
            },
            PreviewRule {
                ext: "log".into(),
                enabled: false,
                view: ViewMode::Auto,
            },
            PreviewRule {
                ext: "sif".into(),
                enabled: true,
                view: ViewMode::Code(CodeLang::Xml),
            },
            PreviewRule {
                ext: "xml".into(),
                enabled: true,
                view: ViewMode::Auto,
            },
            PreviewRule {
                ext: "png".into(),
                enabled: true,
                view: ViewMode::Auto,
            },
            PreviewRule {
                ext: "jpg".into(),
                enabled: false,
                view: ViewMode::Auto,
            },
        ];
        assert_eq!(
            classify_rules(Path::new("a.txt"), &rules),
            PreviewKind::Text
        );
        // log deshabilitado -> None aunque sea texto.
        assert_eq!(
            classify_rules(Path::new("a.log"), &rules),
            PreviewKind::None
        );
        // sif (alias a xml) -> texto.
        assert_eq!(
            classify_rules(Path::new("a.sif"), &rules),
            PreviewKind::Text
        );
        // png habilitado -> imagen.
        assert_eq!(
            classify_rules(Path::new("a.PNG"), &rules),
            PreviewKind::Image
        );
        // jpg deshabilitado -> None.
        assert_eq!(
            classify_rules(Path::new("a.jpg"), &rules),
            PreviewKind::None
        );
        // extensión sin regla -> None.
        assert_eq!(
            classify_rules(Path::new("a.mp4"), &rules),
            PreviewKind::None
        );
    }

    #[test]
    fn classify_alias_a_imagen_y_alias_roto() {
        let rules = vec![
            PreviewRule {
                ext: "raw".into(),
                enabled: true,
                view: ViewMode::Image,
            },
            PreviewRule {
                ext: "png".into(),
                enabled: true,
                view: ViewMode::Auto,
            },
            PreviewRule {
                ext: "weird".into(),
                enabled: true,
                view: ViewMode::Auto,
            },
        ];
        // raw -> png -> imagen.
        assert_eq!(
            classify_rules(Path::new("a.raw"), &rules),
            PreviewKind::Image
        );
        // alias a una extensión sin tipo conocido -> None (un salto, no cicla).
        assert_eq!(
            classify_rules(Path::new("a.weird"), &rules),
            PreviewKind::None
        );
    }

    #[test]
    fn default_rules_tiene_texto_e_imagen_habilitados() {
        let rules = default_preview_rules();
        assert!(rules.iter().any(|r| r.ext == "txt" && r.enabled));
        assert!(rules.iter().any(|r| r.ext == "sif" && r.enabled));
        assert!(rules.iter().any(|r| r.ext == "png" && r.enabled));
        assert!(rules.iter().all(|r| r.enabled && r.view == ViewMode::Auto));
    }

    #[test]
    fn limite_textual_admite_opciones_acotadas_y_normaliza_valores_invalidos() {
        assert_eq!(
            TEXT_MAX_BYTES_OPTIONS,
            &[64 * 1024, 256 * 1024, 512 * 1024, 1024 * 1024]
        );
        assert_eq!(DEFAULT_TEXT_MAX_BYTES, 256 * 1024);
        assert_eq!(normalize_text_max_bytes(512 * 1024), 512 * 1024);
        assert_eq!(normalize_text_max_bytes(u32::MAX), 1024 * 1024);
    }

    #[test]
    fn migracion_csv_a_reglas() {
        let rules = rules_from_csv("txt, md, .RS,, json");
        assert!(rules
            .iter()
            .any(|r| r.ext == "txt" && r.enabled && r.view == ViewMode::Auto));
        assert!(rules.iter().any(|r| r.ext == "rs"));
        assert!(rules.iter().any(|r| r.ext == "png"));
    }

    #[test]
    fn codelang_round_trip_y_all() {
        for l in CodeLang::all() {
            assert_eq!(
                CodeLang::from_str(l.as_str()),
                Some(l),
                "round-trip de {}",
                l.as_str()
            );
        }
        assert_eq!(CodeLang::from_str("noexiste"), None);
        assert!(CodeLang::all().contains(&CodeLang::Xml));
        assert!(CodeLang::all().contains(&CodeLang::Json));
    }

    #[test]
    fn migra_treat_as_a_view_mode() {
        // alias a lenguaje conocido -> Code
        assert_eq!(
            rule_from_legacy("sif", true, Some("xml")).view,
            ViewMode::Code(CodeLang::Xml)
        );
        // alias a imagen -> Image
        assert_eq!(
            rule_from_legacy("raw", true, Some("png")).view,
            ViewMode::Image
        );
        // alias a extensión de texto -> Text
        assert_eq!(
            rule_from_legacy("foo", true, Some("txt")).view,
            ViewMode::Text
        );
        // sin alias -> Auto
        assert_eq!(rule_from_legacy("md", true, None).view, ViewMode::Auto);
        // alias desconocido -> Auto
        assert_eq!(
            rule_from_legacy("zz", true, Some("zzz")).view,
            ViewMode::Auto
        );
    }

    #[test]
    fn classify_respeta_view_forzado() {
        let rules = vec![
            PreviewRule {
                ext: "dat".into(),
                enabled: true,
                view: ViewMode::Code(CodeLang::Json),
            },
            PreviewRule {
                ext: "bin".into(),
                enabled: true,
                view: ViewMode::Image,
            },
        ];
        // Code(_) se previsualiza como texto; code_lang_for da el lenguaje.
        assert_eq!(
            classify_rules(Path::new("a.dat"), &rules),
            PreviewKind::Text
        );
        // La regla fuerza el lenguaje: manda aunque el global esté apagado.
        assert_eq!(
            code_lang_for(Path::new("a.dat"), &rules, false),
            Some(CodeLang::Json)
        );
        // Image forzado.
        assert_eq!(
            classify_rules(Path::new("a.bin"), &rules),
            PreviewKind::Image
        );
        assert_eq!(code_lang_for(Path::new("a.bin"), &rules, false), None);
    }

    #[test]
    fn auto_highlight_on_resalta_extension_conocida() {
        let rules = default_preview_rules(); // todas Auto
        let p = std::path::Path::new("main.rs");
        // ON: una extensión de código conocida en modo Auto se resalta sola.
        assert_eq!(code_lang_for(p, &rules, true), Some(CodeLang::Rust));
        // OFF: en Auto no se resalta.
        assert_eq!(code_lang_for(p, &rules, false), None);
    }

    #[test]
    fn regla_forzada_manda_sobre_el_global() {
        // Una regla que fuerza Code(Json) se resalta aunque auto_highlight esté OFF.
        let rules = vec![PreviewRule {
            ext: "txt".into(),
            enabled: true,
            view: ViewMode::Code(CodeLang::Json),
        }];
        let p = std::path::Path::new("notas.txt");
        assert_eq!(code_lang_for(p, &rules, false), Some(CodeLang::Json));
    }
}
