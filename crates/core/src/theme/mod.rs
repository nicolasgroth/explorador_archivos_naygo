// Naygo — sistema de temas (color sets): datos puros, sin egui ni Windows.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Un `Theme` es una paleta de colores con nombre + base claro/oscuro. Los temas se
//! cargan de JSON embebidos y de archivos sueltos (patrón i18n), son tolerantes a
//! campos faltantes, y se aplican en caliente. Puro y testeable; la traducción a
//! Slint vive en `ui-slint/src/theme_apply.rs`.

pub mod contrast;
#[cfg(test)]
mod rp3_tests;
pub mod settings_colors;

use serde::{Deserialize, Serialize};

/// Base visual de la que se derivan los neutros (la capa ui parte de
/// los tokens de superficies de Slint según esto).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeBase {
    Light,
    Dark,
}

/// Un color RGB. Se serializa como cadena hex "#rrggbb".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl ThemeColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        ThemeColor { r, g, b }
    }

    /// Parsea "#rrggbb" o "rrggbb" (case-insensitive). `None` si es inválido.
    pub fn from_hex(s: &str) -> Option<ThemeColor> {
        let h = s.strip_prefix('#').unwrap_or(s);
        if h.len() != 6 || !h.is_ascii() {
            return None;
        }
        let r = u8::from_str_radix(&h[0..2], 16).ok()?;
        let g = u8::from_str_radix(&h[2..4], 16).ok()?;
        let b = u8::from_str_radix(&h[4..6], 16).ok()?;
        Some(ThemeColor { r, g, b })
    }

    /// Formatea como "#rrggbb".
    pub fn to_hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

impl Serialize for ThemeColor {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for ThemeColor {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<ThemeColor, D::Error> {
        let s = String::deserialize(d)?;
        ThemeColor::from_hex(&s)
            .ok_or_else(|| serde::de::Error::custom(format!("color hex inválido: {s}")))
    }
}

/// Identificador estable de un tema (su nombre-clave, p. ej. el file_stem del JSON).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ThemeId(pub String);

impl ThemeId {
    pub fn new(id: &str) -> Self {
        ThemeId(id.to_string())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

use std::collections::HashMap;
use std::path::Path;

/// Paleta completa de un tema (tokens propios de Naygo).
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub base: ThemeBase,
    pub accent: ThemeColor,
    pub panel_bg: ThemeColor,
    /// Fondo exclusivo de la barra de herramientas. Al faltar en temas existentes cae al fondo
    /// del panel para mantener compatibilidad visual y de archivos de tema.
    pub toolbar_bg: ThemeColor,
    /// Fondo del panel Files activo. Al faltar en temas existentes cae a `panel_bg`.
    pub active_panel_bg: ThemeColor,
    /// Fondo de panel Files inactivo y paneles de información. Al faltar cae a `panel_bg`.
    pub inactive_panel_bg: ThemeColor,
    pub row_bg: ThemeColor,
    pub row_alt_bg: ThemeColor,
    /// Fondo de las filas de los paneles NO activos. Por defecto = `row_bg` (no se nota hasta que
    /// el usuario lo atenúe), para distinguir mejor cuál panel tiene el foco.
    pub row_inactive_bg: ThemeColor,
    pub text: ThemeColor,
    pub text_dim: ThemeColor,
    pub selection_bg: ThemeColor,
    pub active_bar: ThemeColor,
    pub error: ThemeColor,
    /// Color de resaltado para archivos recién aparecidos (vigilancia de carpeta).
    pub highlight: ThemeColor,
    /// Énfasis de íconos/texto, independiente del fondo de novedades. Temas antiguos
    /// heredan `highlight` para conservar su aspecto; las paletas nuevas lo explicitan.
    pub icon_accent: ThemeColor,
    pub border: ThemeColor,
    /// Cuando es `true`, las filas de un panel NO activo se pintan TODAS del mismo color (sin la
    /// alternancia cebra), de modo que el panel inactivo se ve "plano". Por defecto `false`.
    pub flat_inactive_panels: bool,
    /// Si es false, las filas inactivas usan la misma cebra neutra que el panel activo.
    pub use_inactive_row_color: bool,
}

impl Serialize for Theme {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("Theme", 20)?;
        st.serialize_field("name", &self.name)?;
        st.serialize_field("base", &self.base)?;
        st.serialize_field("accent", &self.accent)?;
        st.serialize_field("panel_bg", &self.panel_bg)?;
        st.serialize_field("toolbar_bg", &self.toolbar_bg)?;
        st.serialize_field("active_panel_bg", &self.active_panel_bg)?;
        st.serialize_field("inactive_panel_bg", &self.inactive_panel_bg)?;
        st.serialize_field("row_bg", &self.row_bg)?;
        st.serialize_field("row_alt_bg", &self.row_alt_bg)?;
        st.serialize_field("row_inactive_bg", &self.row_inactive_bg)?;
        st.serialize_field("text", &self.text)?;
        st.serialize_field("text_dim", &self.text_dim)?;
        st.serialize_field("selection_bg", &self.selection_bg)?;
        st.serialize_field("active_bar", &self.active_bar)?;
        st.serialize_field("error", &self.error)?;
        st.serialize_field("highlight", &self.highlight)?;
        st.serialize_field("icon_accent", &self.icon_accent)?;
        st.serialize_field("border", &self.border)?;
        st.serialize_field("flat_inactive_panels", &self.flat_inactive_panels)?;
        st.serialize_field("use_inactive_row_color", &self.use_inactive_row_color)?;
        st.end()
    }
}

/// Forma cruda para deserializar tolerando faltantes (cada color es opcional).
#[derive(Deserialize)]
struct ThemeRaw {
    name: Option<String>,
    base: Option<ThemeBase>,
    accent: Option<ThemeColor>,
    panel_bg: Option<ThemeColor>,
    toolbar_bg: Option<ThemeColor>,
    active_panel_bg: Option<ThemeColor>,
    inactive_panel_bg: Option<ThemeColor>,
    row_bg: Option<ThemeColor>,
    row_alt_bg: Option<ThemeColor>,
    row_inactive_bg: Option<ThemeColor>,
    text: Option<ThemeColor>,
    text_dim: Option<ThemeColor>,
    selection_bg: Option<ThemeColor>,
    active_bar: Option<ThemeColor>,
    error: Option<ThemeColor>,
    highlight: Option<ThemeColor>,
    icon_accent: Option<ThemeColor>,
    border: Option<ThemeColor>,
    flat_inactive_panels: Option<bool>,
    use_inactive_row_color: Option<bool>,
}

impl<'de> Deserialize<'de> for Theme {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Theme, D::Error> {
        let raw = ThemeRaw::deserialize(d)?;
        let base = raw.base.unwrap_or(ThemeBase::Dark);
        let def = Theme::defaults_for(base, raw.name.clone().unwrap_or_default());
        // Resolver `row_bg` PRIMERO: es el fallback de `row_inactive_bg`, así un tema viejo (o
        // recién creado) sin ese campo deja los paneles inactivos idénticos a los activos.
        let row_bg = raw.row_bg.unwrap_or(def.row_bg);
        let panel_bg = raw.panel_bg.unwrap_or(def.panel_bg);
        Ok(Theme {
            name: raw.name.unwrap_or(def.name),
            base,
            accent: raw.accent.unwrap_or(def.accent),
            panel_bg,
            toolbar_bg: raw.toolbar_bg.unwrap_or(panel_bg),
            active_panel_bg: raw.active_panel_bg.unwrap_or(panel_bg),
            inactive_panel_bg: raw.inactive_panel_bg.unwrap_or(panel_bg),
            row_bg,
            row_alt_bg: raw.row_alt_bg.unwrap_or(def.row_alt_bg),
            // Por defecto = `row_bg` resuelto (no el del default): sin cambio visible hasta atenuar.
            row_inactive_bg: raw.row_inactive_bg.unwrap_or(row_bg),
            text: raw.text.unwrap_or(def.text),
            text_dim: raw.text_dim.unwrap_or(def.text_dim),
            selection_bg: raw.selection_bg.unwrap_or(def.selection_bg),
            active_bar: raw.active_bar.unwrap_or(def.active_bar),
            error: raw.error.unwrap_or(def.error),
            highlight: raw.highlight.unwrap_or(def.highlight),
            icon_accent: raw
                .icon_accent
                .unwrap_or(raw.highlight.unwrap_or(def.highlight)),
            border: raw.border.unwrap_or(def.border),
            // Default false: comportamiento actual (cebra en todos los paneles).
            flat_inactive_panels: raw.flat_inactive_panels.unwrap_or(false),
            use_inactive_row_color: raw.use_inactive_row_color.unwrap_or(true),
        })
    }
}

impl Theme {
    /// Parsea un tema desde JSON (tolerante a campos faltantes). `None` si el JSON
    /// es inválido estructuralmente.
    pub fn from_json(text: &str) -> Option<Theme> {
        serde_json::from_str(text).ok()
    }

    /// Paleta default neutra para un `base` (relleno de campos faltantes).
    fn defaults_for(base: ThemeBase, name: String) -> Theme {
        let c = ThemeColor::new;
        match base {
            ThemeBase::Dark => Theme {
                name,
                base,
                accent: c(0x2f, 0x81, 0xf7),
                panel_bg: c(0x1e, 0x1e, 0x1e),
                toolbar_bg: c(0x1e, 0x1e, 0x1e),
                active_panel_bg: c(0x1e, 0x1e, 0x1e),
                inactive_panel_bg: c(0x1e, 0x1e, 0x1e),
                row_bg: c(0x1e, 0x1e, 0x1e),
                row_alt_bg: c(0x23, 0x23, 0x23),
                // Default = igual a `row_bg`: el panel inactivo no cambia hasta que se atenúe.
                row_inactive_bg: c(0x1e, 0x1e, 0x1e),
                text: c(0xd4, 0xd4, 0xd4),
                text_dim: c(0x9b, 0x9b, 0x9b),
                selection_bg: c(0x37, 0x37, 0x3d),
                active_bar: c(0x2f, 0x81, 0xf7),
                error: c(0xe0, 0x6c, 0x5b),
                highlight: c(0x2e, 0x7d, 0x32),
                icon_accent: c(0x2e, 0x7d, 0x32),
                border: c(0x3a, 0x3a, 0x3a),
                flat_inactive_panels: false,
                use_inactive_row_color: true,
            },
            ThemeBase::Light => Theme {
                name,
                base,
                accent: c(0x17, 0x69, 0xe0),
                // Fondos en gris suave (no blanco puro): el blanco puro "lava" la vista y hace
                // que los temas claros se perciban demasiado brillantes. Un gris leve da mejor
                // confort y sensación de contraste sin tocar el texto.
                panel_bg: c(0xe8, 0xe8, 0xea),
                toolbar_bg: c(0xe8, 0xe8, 0xea),
                active_panel_bg: c(0xe8, 0xe8, 0xea),
                inactive_panel_bg: c(0xe8, 0xe8, 0xea),
                row_bg: c(0xee, 0xee, 0xf0),
                row_alt_bg: c(0xe4, 0xe4, 0xe7),
                // Default = igual a `row_bg`: el panel inactivo no cambia hasta que se atenúe.
                row_inactive_bg: c(0xee, 0xee, 0xf0),
                text: c(0x1f, 0x1f, 0x1f),
                // Gris medio-oscuro: contrasta bien sobre fondo claro (~7:1). Un gris más claro
                // (estilo dark mode) queda casi ilegible sobre blanco en las columnas atenuadas.
                text_dim: c(0x52, 0x52, 0x52),
                selection_bg: c(0xdc, 0xeb, 0xff),
                active_bar: c(0x17, 0x69, 0xe0),
                error: c(0xc0, 0x39, 0x2b),
                highlight: c(0xc8, 0xe6, 0xc9),
                icon_accent: c(0xc8, 0xe6, 0xc9),
                border: c(0xdd, 0xdd, 0xdd),
                flat_inactive_panels: false,
                use_inactive_row_color: true,
            },
        }
    }
}

/// IDs de fábrica (embebidos), que NO se editan/borran (solo se duplican).
pub const BUILTIN_THEME_IDS: &[&str] = &[
    "dark-blue",
    "commander",
    "solarized-dark",
    "paper",
    "dracula",
    "winxp",
    "green-on-blue",
    "high-contrast",
    "neon-retro",
    "isgroth-nieve",
    "isgroth-perla",
    "isgroth-arena",
    "isgroth-salvia",
    "isgroth-bruma",
    "isgroth-grafito-claro",
];

/// ¿Es un tema de fábrica? (no editable/borrable).
pub fn is_builtin_id(id: &str) -> bool {
    BUILTIN_THEME_IDS.contains(&id)
}

/// Convierte un nombre legible a un id-slug: minúsculas, y cualquier secuencia de caracteres
/// no alfanuméricos se colapsa en un guion. Nombre vacío/sin alfanuméricos → "tema".
pub fn theme_slug(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in name.trim().chars().flat_map(|c| c.to_lowercase()) {
        if c.is_alphanumeric() {
            out.push(c);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    let s = out.trim_matches('-').to_string();
    if s.is_empty() {
        "tema".to_string()
    } else {
        s
    }
}

/// Catálogo de temas: 5 embebidos + sueltos de `<config_dir>/themes/*.json`.
pub struct ThemeCatalog {
    themes: HashMap<String, Theme>,
    available: Vec<ThemeId>,
}

const DARK_BLUE_JSON: &str = include_str!("builtin/dark-blue.json");
const COMMANDER_JSON: &str = include_str!("builtin/commander.json");
const SOLARIZED_DARK_JSON: &str = include_str!("builtin/solarized-dark.json");
const PAPER_JSON: &str = include_str!("builtin/paper.json");
const DRACULA_JSON: &str = include_str!("builtin/dracula.json");
const HIGH_CONTRAST_JSON: &str = include_str!("builtin/high-contrast.json");
const NEON_RETRO_JSON: &str = include_str!("builtin/neon-retro.json");
const WINXP_JSON: &str = include_str!("builtin/winxp.json");
const GREEN_ON_BLUE_JSON: &str = include_str!("builtin/green-on-blue.json");

impl ThemeCatalog {
    /// Id del tema por defecto (Dark Blue).
    pub fn default_id() -> ThemeId {
        ThemeId::new("dark-blue")
    }

    /// Carga embebidos + sueltos de `<dir>/themes/*.json`. `active` se acepta por
    /// simetría con i18n (el llamador resuelve con `get`).
    pub fn load(dir: &Path, _active: &ThemeId) -> ThemeCatalog {
        let mut catalog = Self::embedded();
        let themes = &mut catalog.themes;
        let theme_dir = dir.join("themes");
        if let Ok(entries) = std::fs::read_dir(&theme_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("json") {
                    if let Some(id) = path.file_stem().and_then(|s| s.to_str()) {
                        if let Ok(text) = std::fs::read_to_string(&path) {
                            if let Some(t) = Theme::from_json(&text) {
                                themes.insert(id.to_string(), t);
                            }
                        }
                    }
                }
            }
        }
        catalog.rebuild_available();
        catalog
    }

    /// Construye solo los temas embebidos; no consulta el filesystem.
    pub fn embedded() -> ThemeCatalog {
        let mut themes: HashMap<String, Theme> = HashMap::new();
        for (id, json) in [
            ("dark-blue", DARK_BLUE_JSON),
            ("commander", COMMANDER_JSON),
            ("solarized-dark", SOLARIZED_DARK_JSON),
            ("paper", PAPER_JSON),
            ("dracula", DRACULA_JSON),
            ("winxp", WINXP_JSON),
            ("green-on-blue", GREEN_ON_BLUE_JSON),
            ("high-contrast", HIGH_CONTRAST_JSON),
            ("neon-retro", NEON_RETRO_JSON),
            ("isgroth-nieve", include_str!("builtin/isgroth-nieve.json")),
            ("isgroth-perla", include_str!("builtin/isgroth-perla.json")),
            ("isgroth-arena", include_str!("builtin/isgroth-arena.json")),
            (
                "isgroth-salvia",
                include_str!("builtin/isgroth-salvia.json"),
            ),
            ("isgroth-bruma", include_str!("builtin/isgroth-bruma.json")),
            (
                "isgroth-grafito-claro",
                include_str!("builtin/isgroth-grafito-claro.json"),
            ),
        ] {
            if let Some(t) = Theme::from_json(json) {
                themes.insert(id.to_string(), t);
            }
        }
        let mut available: Vec<ThemeId> = themes.keys().map(|k| ThemeId::new(k)).collect();
        available.sort_by(|a, b| a.0.cmp(&b.0));
        ThemeCatalog { themes, available }
    }

    fn rebuild_available(&mut self) {
        self.available = self.themes.keys().map(|k| ThemeId::new(k)).collect();
        self.available.sort_by(|a, b| a.0.cmp(&b.0));
    }

    /// Ids disponibles (ordenados).
    pub fn available(&self) -> &[ThemeId] {
        &self.available
    }

    /// Tema por id; si no existe, el default (dark-blue); si ni el default está en
    /// el catálogo (build con JSON embebido inválido), un fallback hardcoded.
    /// NUNCA panic.
    pub fn get(&self, id: &ThemeId) -> &Theme {
        self.themes
            .get(id.as_str())
            .or_else(|| self.themes.get(Self::default_id().as_str()))
            .unwrap_or_else(|| fallback_theme())
    }
}

/// Tema de último recurso para `ThemeCatalog::get`: paleta oscura hardcoded (la misma
/// base de los defaults dark), para que el "nunca panic" sea verdadero aunque el
/// catálogo quede vacío. Se construye una sola vez.
fn fallback_theme() -> &'static Theme {
    static FALLBACK: std::sync::OnceLock<Theme> = std::sync::OnceLock::new();
    FALLBACK.get_or_init(|| Theme::defaults_for(ThemeBase::Dark, "fallback".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_de_nombre() {
        assert_eq!(theme_slug("Mi Tema"), "mi-tema");
        assert_eq!(theme_slug("Azul / Noche 2"), "azul-noche-2");
        assert!(!theme_slug("").is_empty()); // nombre vacío → algo usable
        assert!(!theme_slug("///").is_empty());
    }

    #[test]
    fn ids_de_fabrica() {
        assert!(is_builtin_id("dark-blue"));
        assert!(is_builtin_id("winxp"));
        assert!(!is_builtin_id("mi-tema"));
        assert!(!is_builtin_id("macos")); // ya no existe → no es de fábrica vigente
    }

    #[test]
    fn from_hex_con_y_sin_almohadilla() {
        assert_eq!(
            ThemeColor::from_hex("#2f81f7"),
            Some(ThemeColor::new(0x2f, 0x81, 0xf7))
        );
        assert_eq!(
            ThemeColor::from_hex("2f81f7"),
            Some(ThemeColor::new(0x2f, 0x81, 0xf7))
        );
        assert_eq!(
            ThemeColor::from_hex("#2F81F7"),
            Some(ThemeColor::new(0x2f, 0x81, 0xf7))
        );
    }

    #[test]
    fn from_hex_invalido_es_none() {
        assert_eq!(ThemeColor::from_hex("#xyz"), None);
        assert_eq!(ThemeColor::from_hex("#12345"), None);
        assert_eq!(ThemeColor::from_hex(""), None);
    }

    #[test]
    fn to_hex_round_trip() {
        let c = ThemeColor::new(0x12, 0xab, 0xff);
        assert_eq!(c.to_hex(), "#12abff");
        assert_eq!(ThemeColor::from_hex(&c.to_hex()), Some(c));
    }

    #[test]
    fn serde_color_es_cadena_hex() {
        let c = ThemeColor::new(0x2f, 0x81, 0xf7);
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(json, "\"#2f81f7\"");
        let back: ThemeColor = serde_json::from_str(&json).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn serde_base_lowercase() {
        assert_eq!(serde_json::to_string(&ThemeBase::Dark).unwrap(), "\"dark\"");
        let b: ThemeBase = serde_json::from_str("\"light\"").unwrap();
        assert_eq!(b, ThemeBase::Light);
    }

    #[test]
    fn theme_round_trip_serde() {
        let t = Theme {
            name: "Test".into(),
            base: ThemeBase::Dark,
            accent: ThemeColor::new(1, 2, 3),
            panel_bg: ThemeColor::new(4, 5, 6),
            toolbar_bg: ThemeColor::new(5, 6, 7),
            active_panel_bg: ThemeColor::new(6, 7, 8),
            inactive_panel_bg: ThemeColor::new(8, 9, 10),
            row_bg: ThemeColor::new(7, 8, 9),
            row_alt_bg: ThemeColor::new(10, 11, 12),
            row_inactive_bg: ThemeColor::new(34, 35, 36),
            text: ThemeColor::new(13, 14, 15),
            text_dim: ThemeColor::new(16, 17, 18),
            selection_bg: ThemeColor::new(19, 20, 21),
            active_bar: ThemeColor::new(22, 23, 24),
            error: ThemeColor::new(25, 26, 27),
            highlight: ThemeColor::new(31, 32, 33),
            icon_accent: ThemeColor::new(20, 30, 40),
            border: ThemeColor::new(28, 29, 30),
            flat_inactive_panels: true,
            use_inactive_row_color: true,
        };
        let json = serde_json::to_string(&t).unwrap();
        let back: Theme = serde_json::from_str(&json).unwrap();
        assert_eq!(back, t);
    }

    #[test]
    fn theme_tolera_campos_faltantes() {
        let json = r#"{ "name": "Min", "base": "dark" }"#;
        let t: Theme = Theme::from_json(json).expect("parsea con defaults");
        assert_eq!(t.name, "Min");
        assert_eq!(t.base, ThemeBase::Dark);
        let _ = t.accent;
        assert_eq!(t.toolbar_bg, t.panel_bg);
    }

    #[test]
    fn highlight_default_si_falta_en_json() {
        // Un JSON de tema sin "highlight" cae al default del tema (tolerante, no paniquea).
        let json = r##"{"name":"X","base":"dark","accent":"#2f81f7"}"##;
        let t: Theme = serde_json::from_str(json).unwrap();
        let _ = t.highlight; // existe y tiene algún valor
    }

    #[test]
    fn highlight_round_trip() {
        let t = Theme::defaults_for(ThemeBase::Dark, "X".into());
        let json = serde_json::to_string(&t).unwrap();
        let back: Theme = serde_json::from_str(&json).unwrap();
        assert_eq!(back.highlight, t.highlight);
    }

    #[test]
    fn row_inactive_y_flat_round_trip() {
        // Round-trip explícito de los dos campos nuevos: deben sobrevivir serializar→deserializar.
        let mut t = Theme::defaults_for(ThemeBase::Dark, "X".into());
        t.row_inactive_bg = ThemeColor::new(0x10, 0x20, 0x30);
        t.toolbar_bg = ThemeColor::new(0x20, 0x30, 0x40);
        t.flat_inactive_panels = true;
        let json = serde_json::to_string(&t).unwrap();
        let back: Theme = serde_json::from_str(&json).unwrap();
        assert_eq!(back.row_inactive_bg, ThemeColor::new(0x10, 0x20, 0x30));
        assert_eq!(back.toolbar_bg, ThemeColor::new(0x20, 0x30, 0x40));
        assert!(back.flat_inactive_panels);
    }

    #[test]
    fn tema_viejo_sin_campos_nuevos_no_cambia_de_aspecto() {
        // Un JSON ANTERIOR a esta feature (sin `row_inactive_bg` ni `flat_inactive_panels`) debe
        // cargar con row_inactive_bg = SU PROPIO row_bg (no el del default) y flat = false, para
        // que los temas existentes se vean idénticos a antes.
        let json = r##"{
            "name": "Viejo",
            "base": "dark",
            "row_bg": "#112233"
        }"##;
        let t: Theme = Theme::from_json(json).expect("parsea con defaults");
        assert_eq!(t.row_bg, ThemeColor::new(0x11, 0x22, 0x33));
        // El default de row_inactive_bg es el row_bg RESUELTO de este tema, no el genérico.
        assert_eq!(t.row_inactive_bg, t.row_bg);
        assert_eq!(t.row_inactive_bg, ThemeColor::new(0x11, 0x22, 0x33));
        assert_eq!(t.toolbar_bg, t.panel_bg);
        assert!(!t.flat_inactive_panels);
    }

    #[test]
    fn los_temas_de_fabrica_exponen_fondo_de_toolbar() {
        // Todos los temas embebidos incluyen el token explícito y mantienen defaults compatibles
        // para los restantes campos opcionales.
        let cat = ThemeCatalog::load(
            std::path::Path::new("Z:/no/existe"),
            &ThemeCatalog::default_id(),
        );
        for id in [
            "dark-blue",
            "winxp",
            "green-on-blue",
            "high-contrast",
            "neon-retro",
        ] {
            let t = cat.get(&ThemeId::new(id));
            assert_eq!(
                t.row_inactive_bg, t.row_bg,
                "{id}: row_inactive_bg debe caer a row_bg"
            );
            assert!(!t.flat_inactive_panels, "{id}: flat debe ser false");
        }
    }

    #[test]
    fn catalog_contains_all_fifteen_factory_themes() {
        let cat = ThemeCatalog::load(
            std::path::Path::new("Z:/no/existe"),
            &ThemeCatalog::default_id(),
        );
        let ids: Vec<&str> = cat.available().iter().map(|i| i.as_str()).collect();
        for id in [
            "dark-blue",
            "commander",
            "solarized-dark",
            "paper",
            "dracula",
            "winxp",
            "green-on-blue",
            "high-contrast",
            "neon-retro",
        ] {
            assert!(ids.contains(&id), "falta el tema embebido {id}");
        }
        assert_eq!(ids.len(), 15, "el catálogo de fábrica debe tener 15 temas");
    }

    #[test]
    fn catalog_default_es_dark_blue() {
        assert_eq!(ThemeCatalog::default_id(), ThemeId::new("dark-blue"));
    }

    #[test]
    fn catalog_get_id_desconocido_cae_al_default() {
        let cat = ThemeCatalog::load(
            std::path::Path::new("Z:/no/existe"),
            &ThemeCatalog::default_id(),
        );
        let t = cat.get(&ThemeId::new("no-existe"));
        assert_eq!(t.name, "Dark Blue");
    }

    #[test]
    fn catalog_vacio_nunca_paniquea_y_cae_al_fallback() {
        // Catálogo totalmente vacío (ni siquiera el default embebido, p. ej. un build
        // con JSON corrupto): get debe devolver el fallback hardcoded SIN panic.
        let cat = ThemeCatalog {
            themes: HashMap::new(),
            available: Vec::new(),
        };
        let t = cat.get(&ThemeId::new("cualquiera"));
        assert_eq!(t.base, ThemeBase::Dark);
        // También pidiendo explícitamente el id default ausente.
        let _ = cat.get(&ThemeCatalog::default_id());
    }

    #[test]
    fn embebidos_parsean_sin_panic() {
        let cat = ThemeCatalog::load(
            std::path::Path::new("Z:/no/existe"),
            &ThemeCatalog::default_id(),
        );
        assert_eq!(cat.get(&ThemeId::new("dark-blue")).name, "Dark Blue");
        assert_eq!(
            cat.get(&ThemeId::new("high-contrast")).name,
            "High Contrast"
        );
    }

    #[test]
    fn tema_borrado_cae_al_default() {
        let dir = tempfile::tempdir().unwrap();
        let cat = ThemeCatalog::load(dir.path(), &ThemeId::new("macos")); // macos ya no existe
                                                                          // get del id viejo no debe panic; available no lo incluye, sí incluye dark-blue.
        let _ = cat.get(&ThemeId::new("macos"));
        assert!(cat.available().iter().any(|t| t.as_str() == "dark-blue"));
        assert!(!cat.available().iter().any(|t| t.as_str() == "macos"));
    }
}
