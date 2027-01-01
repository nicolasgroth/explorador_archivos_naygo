// Naygo — persistencia portable del workspace/plantillas/ajustes (JSON).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Carga y guarda tres archivos JSON independientes junto al ejecutable
//! (portable). Tolerante: un archivo ausente, corrupto o de versión incompatible
//! NO crashea — se cae al default y se loguea. Cada archivo es independiente.

use crate::i18n::LangId;
use crate::theme::ThemeId;
use crate::workspace::template::TemplateStore;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub mod fonts;
pub mod section;
mod settings_writer;
pub mod user_dirs;
pub use settings_writer::SaveTicket;

/// Versión del formato de los archivos de config; permite migrar/descartar. Público para que
/// quien escribe un `WorkspacePersist` (la capa UI) estampe la MISMA versión que el loader
/// exige (`load_workspace_flagged` descarta un workspace.json con versión distinta). Antes la
/// UI hardcodeaba `version: 1` y, al subir esta constante, la sesión dejaba de restaurarse.
///
/// Historial de subidas con migración de settings: v2 (cerrar a bandeja), v3 (atajo global),
/// v7 (modo de título por defecto). El workspace.json y los espacios de tarea aceptan cualquier
/// versión hasta la actual, así que subirla no borra la disposición de paneles del usuario.
pub const CONFIG_VERSION: u32 = 7;

/// Versión de config en la que se incorporaron por última vez reglas de preview de fábrica
/// (STL/3MF, SIF… llegaron con la v6). Al cargar una config ANTERIOR se agregan las reglas de
/// fábrica que falten; subir `CONFIG_VERSION` por otro motivo (p. ej. la v7, modo de título) NO
/// debe re-agregar las que el usuario borró a propósito. Quien agregue reglas nuevas a
/// `preview::default_preview_rules` sube esta constante a la `CONFIG_VERSION` de ese momento.
const PREVIEW_RULES_REVISION: u32 = 6;

/// Dónde se ancla la barra de íconos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BarPosition {
    Top,
    Side,
}

/// Densidad de las filas de la tabla. Compacta (default) maximiza cuántos archivos se ven;
/// Cómoda da un poco más de aire (estilo egui). La UI traduce a px.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowDensity {
    /// 22 px por fila — máxima densidad (default; prioridad del proyecto = navegación rápida).
    #[default]
    Compact,
    /// 26 px por fila — un toque más respirado.
    Comfortable,
}

impl RowDensity {
    /// Alto de fila en px lógicos para esta densidad.
    pub fn row_height(self) -> f32 {
        match self {
            RowDensity::Compact => 22.0,
            RowDensity::Comfortable => 26.0,
        }
    }
}

/// Estilo de los íconos de la barra de herramientas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolbarIconStyle {
    /// Glifos Unicode (liviano; default).
    Glyphs,
    /// Íconos del set activo (pack).
    Pack,
}

/// Modo de ejecución de operaciones múltiples.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpsMode {
    /// Una operación a la vez (las demás esperan en cola).
    Queue,
    /// Varias en paralelo.
    Parallel,
}

/// Qué muestra el título de la ventana principal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowTitleMode {
    /// Solo "Naygo" (default hasta la versión 6 de la config).
    AppOnly,
    /// "Naygo — <ruta del panel activo>".
    AppAndPath,
    /// Solo la ruta del panel activo (el nombre de la app se esconde).
    PathOnly,
    /// "<carpeta del panel activo> — Naygo" (la raíz se muestra como «D:\»). Default desde la
    /// versión 7: las configs v6 o anteriores con `AppOnly` migran aquí una vez (ver
    /// `migrate_default_title_mode`).
    #[default]
    FolderAndApp,
}

/// Cómo se muestra el progreso de operaciones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpsDisplay {
    /// Panel acoplado abajo (oculto si no hay ops).
    Panel,
    /// Diálogo modal.
    Modal,
    /// Panel siempre visible.
    AlwaysVisible,
}

/// Cómo se reparten los anchos de columna del file panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColumnWidthMode {
    /// Anchos fijos del `TableState` (resizables a mano; default histórico).
    Fixed,
    /// La tabla reparte el ancho según el contenido (egui_extras `Column::auto`).
    Auto,
}

/// Cuándo activar el modo de bajo consumo (menos repaints, sin animaciones): para
/// equipos sin GPU dedicada. `Auto` lo decide la app según el renderer detectado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LowPowerMode {
    /// Automático: ON si el render es por software (sin GPU), OFF si hay GPU.
    Auto,
    /// Siempre ON (fuerza bajo consumo aunque haya GPU).
    Always,
    /// Siempre OFF (todo activo: animaciones + framerate pleno).
    Never,
}

/// Cuánto dura el resaltado de un archivo recién aparecido (watcher).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HighlightDuration {
    /// Hasta que el usuario interactúa con el panel (default).
    UntilInteract,
    /// Se desvanece tras N segundos.
    FadeSeconds(u32),
    /// Persiste hasta re-listar la carpeta.
    UntilRefresh,
}

/// Geometría persistida de la ventana principal, para restaurarla entre sesiones.
/// Coordenadas en px físicos (las que da/consume el SO). `maximized` recuerda el estado;
/// `width/height/x/y` guardan SIEMPRE el rect "restaurado" (des-maximizado), para volver a
/// un tamaño sensato al des-maximizar.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub maximized: bool,
}

impl WindowGeometry {
    /// ¿El rect de la ventana intersecta de forma USABLE alguno de los monitores dados?
    /// `monitors` son rects (x,y,w,h) en las mismas coords físicas. "Usable" = al menos
    /// `MIN_VISIBLE` px de la ventana caen dentro de algún monitor, así una ventana en un
    /// monitor desconectado o fuera de pantalla se detecta como no visible. Puro y testeable.
    pub fn is_visible_on(&self, monitors: &[(i32, i32, u32, u32)]) -> bool {
        const MIN_VISIBLE: i64 = 64;
        // Toda la aritmética en i64: un settings.json corrupto puede traer coords/tamaños
        // extremos (x=i32::MAX, width=u32::MAX) y las sumas i32 harían overflow (panic en
        // debug, wrap en release). Esta función existe justo para sanear entrada hostil, así
        // que no puede caer ella misma.
        let (wx, wy, ww, wh) = (
            self.x as i64,
            self.y as i64,
            self.width as i64,
            self.height as i64,
        );
        monitors.iter().any(|&(mx, my, mw, mh)| {
            let (mx, my, mw, mh) = (mx as i64, my as i64, mw as i64, mh as i64);
            // Ancho/alto del solape entre el rect de la ventana y el del monitor.
            let ox = (wx + ww).min(mx + mw) - wx.max(mx);
            let oy = (wy + wh).min(my + mh) - wy.max(my);
            ox >= MIN_VISIBLE && oy >= MIN_VISIBLE
        })
    }
}

/// Ajustes de la app (settings.json).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub version: u32,
    pub bar_position: BarPosition,
    /// Botones de la barra solo con ícono (sin texto).
    pub icon_only: bool,
    #[serde(default)]
    pub fonts: fonts::FontPreferences,
    /// Set de íconos activo. `#[serde(default)]`: un settings.json v1 previo (sin
    /// este campo) conserva el resto y solo este cae al default (honra CONFIG_VERSION).
    #[serde(default = "default_icon_set")]
    pub icon_set: String,
    /// Preferir los iconos asociados por Windows Shell para archivos, consultados por extensión
    /// en segundo plano. Desactivado por defecto para conservar el aspecto y costo actuales.
    #[serde(default)]
    pub use_system_file_icons: bool,
    /// Overrides por objeto sobre el set base: clave estable (`"action_back"`,
    /// `"file_image"`, …) → fuente del ícono. Vacío = solo el set base.
    #[serde(default)]
    pub icon_overrides: std::collections::BTreeMap<String, crate::icon_source::IconSource>,
    /// Estilo de los íconos de la barra de herramientas (glifos vs pack). `#[serde(default)]`
    /// por retro-compat.
    #[serde(default = "default_toolbar_icon_style")]
    pub toolbar_icon_style: ToolbarIconStyle,
    /// Color de los glifos de la barra (cuando el estilo es Glyphs). `None` = usa el color
    /// del tema. `#[serde(default)]` por retro-compat.
    #[serde(default)]
    pub toolbar_glyph_color: Option<crate::theme::ThemeColor>,
    /// Mostrar la fila virtual ".." al tope del panel de archivos. `#[serde(default)]`
    /// por la misma razón que `icon_set`.
    #[serde(default = "default_show_parent_entry")]
    pub show_parent_entry: bool,
    /// Idioma activo de la UI. Vacío/ausente → se detecta del SO al arrancar.
    #[serde(default = "default_language")]
    pub language: LangId,
    /// Tema (color set) activo. `#[serde(default)]` por retro-compat (settings viejo
    /// sin este campo cae al default).
    #[serde(default = "default_theme")]
    pub theme: ThemeId,
    /// Modo de ejecución de operaciones múltiples. `#[serde(default)]` por retro-compat.
    #[serde(default = "default_ops_mode")]
    pub ops_mode: OpsMode,
    /// Qué muestra el título de la ventana (carpeta + app / solo app / app + ruta del panel /
    /// solo ruta). `#[serde(default)]` por retro-compat (configs viejas sin la clave → carpeta
    /// + app, el default actual).
    #[serde(default)]
    pub window_title_mode: WindowTitleMode,
    /// Cómo se muestra el progreso de operaciones. `#[serde(default)]` por retro-compat.
    #[serde(default = "default_ops_display")]
    pub ops_display: OpsDisplay,
    /// Confirmar también el borrado a papelera (el permanente siempre confirma).
    #[serde(default)]
    pub confirm_trash: bool,
    /// Mostrar el resumen al terminar una operación. `#[serde(default)]` por retro-compat.
    #[serde(default = "default_show_op_summary")]
    pub show_op_summary: bool,
    /// Ocultar al finalizar el panel abierto automáticamente, si no hubo errores.
    #[serde(default = "default_auto_hide_operations")]
    pub auto_hide_operations: bool,
    /// Pegar texto/imagen: pedir confirmación de nombre antes de crear (modo B).
    /// `false` (default) = crear directo con nombre automático (modo A).
    #[serde(default = "default_paste_confirm")]
    pub paste_confirm: bool,
    /// Plantilla de nombre para un archivo de texto pegado. `{fecha}` → fecha/hora.
    #[serde(default = "default_paste_text_name")]
    pub paste_text_name: String,
    /// Extensión (sin punto) para texto pegado.
    #[serde(default = "default_paste_text_ext")]
    pub paste_text_ext: String,
    /// Plantilla de nombre para una imagen pegada. `{fecha}` → fecha/hora.
    #[serde(default = "default_paste_image_name")]
    pub paste_image_name: String,
    /// Formato de salida para imagen pegada.
    #[serde(default = "default_paste_image_fmt")]
    pub paste_image_fmt: crate::clipboard::ImageFmt,
    /// Calidad JPG (1..=100) para imagen pegada como JPG.
    #[serde(default = "default_paste_jpg_quality")]
    pub paste_jpg_quality: u8,
    /// Duración del resaltado de archivos recién aparecidos (watcher).
    #[serde(default = "default_highlight_duration")]
    pub highlight_duration: HighlightDuration,
    /// Si los archivos nuevos se agregan al final hasta reordenar explícitamente, en vez de
    /// insertarse ya ordenados.
    #[serde(default = "default_new_items_at_end")]
    pub new_items_at_end: bool,
    /// Al calcular el tamaño de una carpeta (F3), NO bajar a subdirectorios (solo el
    /// primer nivel). Más barato. `false` (default) = recursivo.
    #[serde(default = "default_size_no_subdirs")]
    pub size_no_subdirs: bool,
    /// Ícono de Naygo en la bandeja del sistema (junto al reloj). `true` por defecto:
    /// pedido de Nicolás (acceso rápido). `#[serde(default)]` retro-compat.
    #[serde(default = "default_tray_enabled")]
    pub tray_enabled: bool,
    /// Al cerrar la ventana, ocultar a la bandeja en vez de salir. Default `true`
    /// (pedido de Nicolás): la X esconde a la bandeja en vez de salir.
    #[serde(default = "default_close_to_tray")]
    pub close_to_tray: bool,
    /// Iniciar Naygo con Windows (entrada Run del registro). `#[serde(default)]` retro-compat.
    #[serde(default)]
    pub autostart: bool,
    /// Al iniciar con Windows (autostart), arrancar minimizado en la bandeja (sin mostrar la
    /// ventana). Solo tiene efecto si `autostart` está activo. Default true (caso pedido).
    #[serde(default = "default_autostart_minimized")]
    pub autostart_minimized: bool,
    /// Formato de las columnas de fecha (Modificado/Creado). `#[serde(default)]` retro-compat.
    #[serde(default)]
    pub date_format: crate::format::DateFormat,
    /// Formato de la columna de tamaño (Auto/Bytes/KB/MB). `#[serde(default)]` retro-compat.
    #[serde(default)]
    pub size_format: crate::format::SizeFormat,
    /// Densidad de las filas (Compacta/Cómoda). `#[serde(default)]` retro-compat.
    #[serde(default)]
    pub row_density: RowDensity,
    /// Caché de carpetas visitadas: nº máximo de carpetas recordadas en memoria
    /// (0 = desactivado). Volver a una carpeta cacheada pinta al instante y el
    /// listado real corre por detrás (stale-while-revalidate).
    #[serde(default = "default_cache_max_dirs")]
    pub cache_max_dirs: usize,
    /// Modo de ancho de columnas de los file panels: fijo (resizable a mano) o
    /// automático (la tabla reparte por contenido). `#[serde(default)]` retro-compat.
    #[serde(default = "default_column_width_mode")]
    pub column_width_mode: ColumnWidthMode,
    /// Plantilla de tabla para los paneles NUEVOS: columnas visibles, orden y anchos
    /// tomados del panel activo con «Usar el panel activo como predeterminado». `None`
    /// (default) = los paneles nuevos nacen con `TableState::default()`.
    #[serde(default)]
    pub default_table: Option<crate::columns::TableState>,
    /// Reglas de previsualización (una por extensión): toggle + alias. Editable en
    /// Configuración → Previsualización. `#[serde(default)]` retro-compat.
    #[serde(default = "default_preview_rules_cfg")]
    pub preview_rules: Vec<crate::preview::PreviewRule>,
    /// DEPRECADO: CSV de extensiones de texto (lote 2). Solo se LEE para migrar a
    /// `preview_rules`. Ya no se escribe (skip si está vacío). El `rename` lo hace leer
    /// el campo `preview_text_exts` de un settings.json del lote 2.
    #[serde(
        default,
        rename = "preview_text_exts",
        skip_serializing_if = "String::is_empty"
    )]
    pub preview_text_exts_legacy: String,
    /// Cuándo usar el modo de bajo consumo. `#[serde(default)]` retro-compat (settings
    /// previos → Auto).
    #[serde(default = "default_low_power_mode")]
    pub low_power_mode: LowPowerMode,
    /// Cuántas visitas de carpeta conservar para Recientes y su estadística (1–1000).
    /// `#[serde(default)]` conserva compatibilidad con settings previos.
    #[serde(default = "default_recent_limit")]
    pub recent_limit: usize,
    /// Cuántas carpetas mostrar en el ranking de las más usadas (1–50).
    #[serde(default = "default_frequent_dirs_limit")]
    pub frequent_dirs_limit: usize,
    /// Rutas de los diez últimos espacios `.naygospace` usados. Solo guarda referencias, nunca
    /// indexa sus carpetas ni lee su contenido al iniciar. `#[serde(default)]` migra settings previos.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        with = "crate::path_wire::vec"
    )]
    pub task_space_recents: Vec<PathBuf>,
    /// Mostrar el footer (barra inferior) en cada panel de archivos. `#[serde(default)]`
    /// retro-compat (settings viejo → true).
    #[serde(default = "default_footer_enabled")]
    pub footer_enabled: bool,
    /// Plantilla del footer (global a todos los paneles). `#[serde(default)]` retro-compat.
    #[serde(default)]
    pub footer_preset: crate::footer::FooterPreset,
    /// Template personalizado del footer (cuando `footer_preset == Custom`). `#[serde(default)]`.
    #[serde(default)]
    pub footer_custom_template: String,
    /// Resaltar automáticamente el código de extensiones conocidas en modo Auto del preview.
    /// `#[serde(default)]` retro-compat (settings viejo → true).
    #[serde(default = "default_auto_highlight_code")]
    pub auto_highlight_code: bool,
    /// Menor resolución y frecuencia del preview. Aditivo en esquema 4: ausente = false.
    #[serde(default)]
    pub preview_economical: bool,
    /// Máximo de bytes leídos para el texto del preview; se restringe a opciones acotadas.
    #[serde(default = "default_preview_text_max_bytes")]
    pub preview_text_max_bytes: u32,
    /// Tamaño máximo de imagen que se decodifica en la vista previa. Ausente = `High`.
    #[serde(default)]
    pub preview_image_limit: crate::preview_policy::ImageLimit,
    /// Rellena el fondo de los botones de disco según el espacio ocupado.
    #[serde(default = "default_show_drive_usage")]
    pub show_drive_usage: bool,
    /// Porcentaje libre bajo el cual el botón del disco se pone rojo. `0` = no avisar.
    #[serde(default = "default_drive_low_percent")]
    pub drive_low_percent: u8,
    /// Activa animaciones adicionales de mayor costo (p. ej. el brillo continuo de la barra del
    /// panel de operaciones). Flag GLOBAL: pensado para gobernar cualquier animación costosa
    /// futura de la app. Las transiciones baratas (interpolar un valor que cambió) NO dependen de
    /// esto: son siempre activas y no cuestan CPU en reposo. Default false (prioridad: bajo consumo).
    #[serde(default = "default_animations_enabled")]
    pub animations_enabled: bool,
    /// Carpeta de inicio (botón Home). Vacío = carpeta personal del usuario. `#[serde(default)]`.
    #[serde(default)]
    pub home_dir: String,
    /// Mostrar archivos/carpetas con atributo oculto (HIDDEN). Default true (Naygo muestra todo).
    #[serde(default = "default_show_hidden")]
    pub show_hidden: bool,
    /// Mostrar archivos/carpetas con atributo de sistema (SYSTEM). Default true.
    #[serde(default = "default_show_system")]
    pub show_system: bool,
    /// Ocultar los que empiezan con punto (dotfiles estilo Linux). Default false.
    #[serde(default)]
    pub hide_dotfiles: bool,
    /// Preguntar (modal de confirmación) al arrastrar archivos/carpetas entre paneles antes de
    /// copiar o mover. Default `true`: red de seguridad contra arrastres accidentales. En `false`
    /// el drop se ejecuta directo. OJO: el modal de CONFLICTO (archivo que ya existe en el destino)
    /// es independiente y SIEMPRE aparece, esté esto en `true` o `false`.
    #[serde(default = "default_confirm_drop_between_panes")]
    pub confirm_drop_between_panes: bool,
    /// Preguntar antes de aceptar un arrastre desde otra aplicación (Explorer, 7-Zip, etc.).
    /// Es independiente de la confirmación de arrastres internos entre paneles. Default `true`.
    #[serde(default = "default_confirm_external_drops")]
    pub confirm_external_drops: bool,
    /// «Verificar después de copiar»: tras copiar cada archivo (Copy y Move entre volúmenes) se
    /// releen origen y destino y se comparan byte a byte. Default `false` (cuesta una lectura
    /// extra); un `settings.json` anterior sin el campo queda apagado.
    #[serde(default)]
    pub verify_after_copy: bool,
    /// Geometría de la ventana principal (tamaño/posición/maximizado) para restaurar al
    /// abrir. `None` = nunca se guardó (primera vez) → la app usa el tamaño por defecto.
    #[serde(default)]
    pub window: Option<WindowGeometry>,
    /// Atajo GLOBAL del sistema para mostrar/ocultar Naygo (funciona desde cualquier app).
    /// Activado de fábrica. `#[serde(default)]` retro-compat.
    #[serde(default = "default_global_hotkey_enabled")]
    pub global_hotkey_enabled: bool,
    /// Combinación del atajo global. Default Ctrl+Alt+Z (ver `default_global_hotkey` por qué
    /// no Q). La tecla Win NO se soporta (`RegisterHotKey` la reserva el sistema).
    /// `#[serde(default)]` retro-compat.
    #[serde(default = "default_global_hotkey")]
    pub global_hotkey: crate::keymap::Chord,
}

/// Resuelve la carpeta Home: si `home_dir` está vacío, usa la carpeta personal del usuario
/// (`HOME` en Linux, `USERPROFILE` en Windows); si tiene una ruta, usa esa. Pura, testeable.
pub fn resolve_home_dir(home_dir: &str) -> PathBuf {
    if !home_dir.trim().is_empty() {
        return PathBuf::from(home_dir);
    }

    #[cfg(target_os = "linux")]
    {
        // El arranque valida HOME mediante UserDirs antes de crear la UI. La raíz es un
        // fallback absoluto conservador para callers aislados que invoquen este helper sin
        // pasar por ese arranque; nunca se interpreta el cwd como carpeta personal.
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    #[cfg(not(target_os = "linux"))]
    // Carpeta personal del usuario vía USERPROFILE; último recurso: la raíz C:\
    // (nunca vacío, nunca panic). `naygo-core` NO tiene la crate `dirs`.
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\"))
}

/// Default de `low_power_mode`: Auto (lo decide la app según el renderer).
fn default_low_power_mode() -> LowPowerMode {
    LowPowerMode::Auto
}

/// Default de `recent_limit`: 200 visitas recientes para un ranking representativo.
fn default_recent_limit() -> usize {
    200
}

/// Default del ranking visible de carpetas más usadas.
fn default_frequent_dirs_limit() -> usize {
    10
}

/// Default de `footer_enabled`: true (mostrar el footer).
fn default_footer_enabled() -> bool {
    true
}

/// Default de `auto_highlight_code`: true (resaltar código en Auto).
fn default_auto_highlight_code() -> bool {
    true
}

/// Opciones del aviso de poco espacio (porcentaje libre; `0` = nunca avisar).
pub const DRIVE_LOW_PERCENTS: [u8; 5] = [0, 5, 10, 15, 20];

fn default_show_drive_usage() -> bool {
    true
}

fn default_drive_low_percent() -> u8 {
    10
}

fn default_preview_text_max_bytes() -> u32 {
    crate::preview::DEFAULT_TEXT_MAX_BYTES
}

/// Default de `animations_enabled`: false (las animaciones costosas vienen apagadas por consumo).
fn default_animations_enabled() -> bool {
    false
}

/// Default de `preview_rules`: las reglas semilla (texto + imagen, habilitadas).
fn default_preview_rules_cfg() -> Vec<crate::preview::PreviewRule> {
    crate::preview::default_preview_rules()
}

/// Default de `column_width_mode` para `#[serde(default)]`: fijo (comportamiento previo).
fn default_column_width_mode() -> ColumnWidthMode {
    ColumnWidthMode::Fixed
}

/// Default de `cache_max_dirs` para `#[serde(default)]`.
fn default_cache_max_dirs() -> usize {
    50
}

/// Default de `tray_enabled` para `#[serde(default)]`.
fn default_tray_enabled() -> bool {
    true
}

/// Default de `close_to_tray`: true (la X esconde a la bandeja en vez de salir).
fn default_close_to_tray() -> bool {
    true
}

/// Default de `autostart_minimized`: true.
fn default_autostart_minimized() -> bool {
    true
}

/// Default de `icon_set` para `#[serde(default)]` (campo aditivo retro-compatible).
fn default_icon_set() -> String {
    "lucide".to_string()
}

/// Default de `toolbar_icon_style` para `#[serde(default)]`: glifos Unicode.
fn default_toolbar_icon_style() -> ToolbarIconStyle {
    ToolbarIconStyle::Glyphs
}

/// Default de `show_parent_entry` para `#[serde(default)]`.
fn default_show_parent_entry() -> bool {
    true
}

/// Default de `language` para `#[serde(default)]`. La detección real del SO la hace
/// la capa ui en el primer arranque; aquí un marcador neutro ("en").
fn default_language() -> LangId {
    LangId::new("en")
}

/// Default de `theme` para `#[serde(default)]`: Dark Blue.
fn default_theme() -> ThemeId {
    ThemeId::new("dark-blue")
}

/// Default de `ops_mode` para `#[serde(default)]`: cola (una a la vez).
fn default_ops_mode() -> OpsMode {
    OpsMode::Queue
}

/// Default de `ops_display` para `#[serde(default)]`: panel acoplado.
fn default_ops_display() -> OpsDisplay {
    OpsDisplay::Panel
}

/// Default de `show_op_summary` para `#[serde(default)]`.
fn default_show_op_summary() -> bool {
    true
}

fn default_auto_hide_operations() -> bool {
    true
}

/// Default de `paste_confirm`: false (crear directo).
fn default_paste_confirm() -> bool {
    false
}

/// Default de `paste_text_name`.
fn default_paste_text_name() -> String {
    "pegado {fecha}".to_string()
}

/// Default de `paste_text_ext`.
fn default_paste_text_ext() -> String {
    "txt".to_string()
}

/// Default de `paste_image_name`.
fn default_paste_image_name() -> String {
    "captura {fecha}".to_string()
}

/// Default de `paste_image_fmt`: PNG.
fn default_paste_image_fmt() -> crate::clipboard::ImageFmt {
    crate::clipboard::ImageFmt::Png
}

/// Default de `paste_jpg_quality`: 90.
fn default_paste_jpg_quality() -> u8 {
    90
}

/// Default de `highlight_duration`: UntilInteract.
fn default_highlight_duration() -> HighlightDuration {
    HighlightDuration::UntilInteract
}

fn default_new_items_at_end() -> bool {
    true
}

/// Default de `size_no_subdirs`: false (recursivo).
fn default_size_no_subdirs() -> bool {
    false
}

/// Default de `show_hidden`: true (Naygo muestra los ocultos por defecto).
fn default_show_hidden() -> bool {
    true
}

/// Default de `show_system`: true.
fn default_show_system() -> bool {
    true
}

/// Default de `confirm_drop_between_panes`: true (preguntar antes de copiar/mover entre paneles).
fn default_confirm_drop_between_panes() -> bool {
    true
}

/// Default de `confirm_external_drops`: true (preguntar antes de aceptar un drop OLE externo).
fn default_confirm_external_drops() -> bool {
    true
}

/// Default de `global_hotkey_enabled`: true (activado de fábrica).
fn default_global_hotkey_enabled() -> bool {
    true
}

/// Default de `global_hotkey`: Ctrl+Alt+Z.
///
/// Por qué Z y no Q: en el teclado latinoamericano `@` se escribe con AltGr+Q, y Windows trata
/// AltGr como Ctrl+Alt — un atajo global Ctrl+Alt+Q le ROBA la tecla `@` a todo el sistema
/// (el usuario no puede escribir arrobas mientras Naygo corre). Z no produce ningún carácter
/// con AltGr en los layouts español/latinoamericano. Ver también `migrate_legacy_hotkey`.
fn default_global_hotkey() -> crate::keymap::Chord {
    crate::keymap::Chord::ctrl_alt(crate::keymap::KeyCode::Char('z'))
}

/// Migra el atajo global viejo: si la config guardada tiene el default histórico Ctrl+Alt+Q
/// (que rompía la tecla `@` en teclados latinoamericanos, ver `default_global_hotkey`), lo
/// reemplaza por el default nuevo. Solo toca ese valor exacto: cualquier otra combinación
/// elegida por el usuario se respeta. Devuelve `true` si migró (el llamador decide re-guardar).
fn migrate_legacy_hotkey(s: &mut Settings) -> bool {
    let legacy = crate::keymap::Chord::ctrl_alt(crate::keymap::KeyCode::Char('q'));
    if s.global_hotkey == legacy {
        s.global_hotkey = default_global_hotkey();
        return true;
    }
    false
}

/// Migra el modo de título del default viejo al nuevo: hasta la versión 6 el default era
/// `AppOnly` («Naygo») y, como no se distingue de una elección, toda config v6 o anterior con
/// `AppOnly` pasa a `FolderAndApp` («Documentos — Naygo»). Cualquier otro modo elegido se
/// respeta. El llamador lo aplica solo a configs de versión ≤ 6: en v7+ `AppOnly` ya es una
/// elección deliberada. Devuelve `true` si migró.
fn migrate_default_title_mode(s: &mut Settings) -> bool {
    if s.window_title_mode == WindowTitleMode::AppOnly {
        s.window_title_mode = WindowTitleMode::FolderAndApp;
        return true;
    }
    false
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: CONFIG_VERSION,
            bar_position: BarPosition::Top,
            icon_only: true,
            fonts: Default::default(),
            icon_set: "lucide".into(),
            use_system_file_icons: false,
            icon_overrides: std::collections::BTreeMap::new(),
            toolbar_icon_style: ToolbarIconStyle::Glyphs,
            toolbar_glyph_color: None,
            show_parent_entry: true,
            language: default_language(),
            theme: default_theme(),
            ops_mode: OpsMode::Queue,
            window_title_mode: WindowTitleMode::FolderAndApp,
            ops_display: OpsDisplay::Panel,
            confirm_trash: false,
            show_op_summary: true,
            auto_hide_operations: true,
            paste_confirm: false,
            paste_text_name: "pegado {fecha}".into(),
            paste_text_ext: "txt".into(),
            paste_image_name: "captura {fecha}".into(),
            paste_image_fmt: crate::clipboard::ImageFmt::Png,
            paste_jpg_quality: 90,
            highlight_duration: HighlightDuration::UntilInteract,
            new_items_at_end: default_new_items_at_end(),
            size_no_subdirs: false,
            tray_enabled: true,
            close_to_tray: true,
            autostart: false,
            autostart_minimized: true,
            date_format: crate::format::DateFormat::IsoMinute,
            size_format: crate::format::SizeFormat::Auto,
            row_density: RowDensity::Compact,
            cache_max_dirs: 50,
            column_width_mode: ColumnWidthMode::Fixed,
            default_table: None,
            preview_rules: default_preview_rules_cfg(),
            preview_text_exts_legacy: String::new(),
            low_power_mode: LowPowerMode::Auto,
            recent_limit: 200,
            frequent_dirs_limit: 10,
            task_space_recents: Vec::new(),
            footer_enabled: true,
            footer_preset: crate::footer::FooterPreset::Compact,
            footer_custom_template: String::new(),
            auto_highlight_code: true,
            preview_economical: false,
            preview_text_max_bytes: default_preview_text_max_bytes(),
            preview_image_limit: crate::preview_policy::ImageLimit::default(),
            show_drive_usage: default_show_drive_usage(),
            drive_low_percent: default_drive_low_percent(),
            animations_enabled: false,
            home_dir: String::new(),
            show_hidden: true,
            show_system: true,
            hide_dotfiles: false,
            confirm_drop_between_panes: true,
            confirm_external_drops: true,
            verify_after_copy: false,
            window: None,
            global_hotkey_enabled: true,
            global_hotkey: default_global_hotkey(),
        }
    }
}

/// Estado persistible del workspace (workspace.json).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkspacePersist {
    pub version: u32,
    /// La disposición (árbol de splits con PaneId).
    pub layout: crate::workspace::layout::SerializableDockLayout,
    /// El id del panel activo.
    pub active: Option<crate::workspace::PaneId>,
    /// Estado persistible de cada panel Files, indexado por PaneId.
    pub files: Vec<(
        crate::workspace::PaneId,
        crate::workspace::file_pane::FilePanePersist,
    )>,
    /// Tipo de cada panel del layout (para reconstruir Tree/Inspector también).
    pub purposes: Vec<(crate::workspace::PaneId, crate::workspace::PanePurpose)>,
    /// Árboles dedicados y el panel Files al que siguen. Ausente en sesiones
    /// anteriores a 0.4; serde lo migra como lista vacía (árboles comunes).
    #[serde(default)]
    pub tree_links: Vec<(crate::workspace::PaneId, crate::workspace::PaneId)>,
    /// Ubicación previa del panel de operaciones cuando está oculto. Ausente en sesiones antiguas.
    #[serde(default)]
    pub operations_placement: Option<crate::workspace::layout::ClosedPanePlacement>,
}

/// Lee un archivo JSON y lo deserializa, devolviendo `None` si no existe o falla.
fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    read_json_recovering(path).0
}

/// Como `read_json`, pero con ARRANQUE SEGURO: si el archivo existe y está corrupto
/// (no parsea), lo renombra a `<nombre>.json.bad` (backup: no se pierde y no se
/// reintenta al próximo arranque) y devuelve `(None, true)` — el llamador cae a
/// defaults y puede avisar al usuario. `(_, false)` = no había archivo o se leyó bien.
fn read_json_recovering<T: for<'de> Deserialize<'de>>(path: &Path) -> (Option<T>, bool) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (None, false);
    };
    match serde_json::from_str::<T>(&text) {
        Ok(v) => (Some(v), false),
        Err(e) => {
            tracing::warn!(
                "config ilegible en {}: {e}; respaldando como .bad",
                path.display()
            );
            let bad = path.with_extension("json.bad");
            if let Err(re) = std::fs::rename(path, &bad) {
                tracing::warn!("no se pudo respaldar {}: {re}", path.display());
            }
            (None, true)
        }
    }
}

/// Escribe un valor como JSON (pretty) de forma ATÓMICA (tmp + rename: un crash a
/// media escritura no corrompe el archivo real). Loguea y traga el error (nunca crashea).
fn write_json<T: Serialize>(path: &Path, value: &T) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => {
            if let Err(e) = crate::fs_util::write_atomic(path, &text) {
                tracing::warn!("no se pudo guardar {}: {e}", path.display());
            }
        }
        Err(e) => tracing::warn!("no se pudo serializar {}: {e}", path.display()),
    }
}

/// Normaliza el id del set de íconos: mapea las formas capitalizadas del enum viejo
/// (`"Flat"`, `"Fluent"`, `"Mono"`) a los ids actuales. El id canónico `fluent` se conserva:
/// es un set de color real, no el enum heredado. Cualquier otro id se mantiene tal cual (packs
/// sueltos; el catálogo/IconProvider resuelven los desconocidos).
fn normalize_icon_set_id(id: &str) -> String {
    match id {
        "Flat" | "flat" => "flat-color".to_string(),
        "Fluent" => "fluent".to_string(),
        "Mono" => "mono".to_string(),
        other => other.to_string(),
    }
}

/// Carga settings; si falta/corrupto/versión incompatible → default.
pub fn load_settings(dir: &Path) -> Settings {
    load_settings_flagged(dir).0
}

/// Como `load_settings`, pero informa si hubo RECUPERACIÓN (archivo corrupto
/// respaldado como .bad y defaults aplicados) para que la UI avise al usuario.
pub fn load_settings_flagged(dir: &Path) -> (Settings, bool) {
    load_settings_flagged_with_data_dir(dir, dir)
}

/// Resuelve `icon_set` contra packs del directorio XDG data y conserva lectura de la ubicación
/// histórica bajo config. La versión anterior sigue disponible para callers portables.
pub fn load_settings_flagged_with_data_dir(config_dir: &Path, data_dir: &Path) -> (Settings, bool) {
    load_settings_flagged_with_catalog_resolution(config_dir, true, Some(data_dir))
}

/// Carga settings para un arranque que descubrirá los sets de íconos en segundo plano.
/// Normaliza aliases históricos, pero conserva un id personalizado hasta que el catálogo
/// externo esté disponible. Así no explora `icons/` en el hilo de UI ni descarta la selección.
pub fn load_settings_flagged_deferred_icon_set(dir: &Path) -> (Settings, bool) {
    load_settings_flagged_with_catalog_resolution(dir, false, None)
}

fn load_settings_flagged_with_catalog_resolution(
    dir: &Path,
    resolve_icon_set: bool,
    data_dir: Option<&Path>,
) -> (Settings, bool) {
    let (read, recovered) = read_json_recovering::<Settings>(&dir.join("settings.json"));
    let settings = match read {
        // Un settings de versión menor o igual se acepta y se migra por etapas (v1→v2→v3…);
        // uno de versión MAYOR (downgrade de la app) se descarta a defaults (brazo de abajo).
        Some(mut s) if s.version <= CONFIG_VERSION => {
            let loaded_version = s.version;
            // Migración v1 → v2: forzar close_to_tray=true una vez (la X esconde a bandeja por
            // defecto). Se hace explícita para que instalaciones existentes adopten el nuevo
            // comportamiento sin que el usuario toque nada.
            if s.version == 1 {
                s.close_to_tray = true;
            }
            // Migración v2 → v3: el atajo global default histórico Ctrl+Alt+Q rompía la tecla
            // `@` (AltGr+Q) en teclados latinoamericanos → pasa a Ctrl+Alt+Z. Solo hasta v2:
            // en v3+ una elección deliberada de Ctrl+Alt+Q por el usuario se respeta.
            if s.version <= 2 && migrate_legacy_hotkey(&mut s) {
                tracing::info!("atajo global migrado de Ctrl+Alt+Q a Ctrl+Alt+Z (Q rompía la @)");
            }
            // Migración v6 → v7: el default del título pasó de «Naygo» a «Carpeta — Naygo».
            // Solo hasta v6: en v7+ un `AppOnly` guardado es una elección del usuario.
            if s.version <= 6 && migrate_default_title_mode(&mut s) {
                tracing::info!(
                    "modo de título migrado de solo app a carpeta + app (nuevo default)"
                );
            }
            s.version = CONFIG_VERSION;
            // Normalizaciones comunes a toda carga: migra el formato viejo de icon_set y luego
            // coacciona contra el catálogo: un id de pack suelto que ya no existe en disco
            // (carpeta borrada) cae a "lucide" en vez de quedar como selección colgada con la
            // toolbar rota.
            let normalized = normalize_icon_set_id(&s.icon_set);
            s.icon_set = if resolve_icon_set {
                crate::icon_set::IconSetCatalog::load_with_legacy(
                    data_dir.unwrap_or(dir),
                    Some(dir),
                )
                .resolve(&normalized)
            } else {
                normalized
            };
            // Migrar el CSV de preview (lote 2) a reglas, si venía el campo viejo y no
            // hay reglas explícitas (settings anterior al lote 3). Si tras eso siguen
            // vacías (settings raro), caer a las reglas por defecto.
            if !s.preview_text_exts_legacy.is_empty() && s.preview_rules.is_empty() {
                s.preview_rules = crate::preview::rules_from_csv(&s.preview_text_exts_legacy);
            }
            if s.preview_rules.is_empty() {
                s.preview_rules = crate::preview::default_preview_rules();
            } else if loaded_version < PREVIEW_RULES_REVISION {
                // Las reglas se persisten completas. Por eso una instalación actualizada desde
                // una versión anterior no recibe automáticamente extensiones incorporadas más
                // tarde (por ejemplo STL/3MF o SIF): no hay campo ausente para que actúe serde(default).
                // Agregar solo las reglas NUEVAS que falten conserva cualquier habilitación,
                // deshabilitación o modo que el usuario ya haya elegido.
                for default_rule in crate::preview::default_preview_rules() {
                    if !s
                        .preview_rules
                        .iter()
                        .any(|rule| rule.ext.eq_ignore_ascii_case(&default_rule.ext))
                    {
                        s.preview_rules.push(default_rule);
                    }
                }
            }
            s.preview_text_max_bytes =
                crate::preview::normalize_text_max_bytes(s.preview_text_max_bytes);
            s.preview_text_exts_legacy.clear();
            if !DRIVE_LOW_PERCENTS.contains(&s.drive_low_percent) {
                s.drive_low_percent = default_drive_low_percent();
            }
            s
        }
        Some(_) => {
            tracing::warn!("settings.json de versión incompatible; usando default");
            Settings::default()
        }
        None => Settings::default(),
    };
    (settings, recovered)
}

/// Guarda settings.
pub fn save_settings(dir: &Path, s: &Settings) {
    if let Err(e) = settings_writer::save_sync(&dir.join("settings.json"), s) {
        tracing::warn!("no se pudo guardar settings.json: {e}");
    }
}

/// Guarda settings en el worker único y coalesce cambios rápidos por archivo. La serialización
/// ocurre antes de encolar; filesystem y escritura atómica quedan fuera del hilo llamador.
pub fn save_settings_async(dir: &Path, s: &Settings) -> Result<SaveTicket, String> {
    settings_writer::save_async(&dir.join("settings.json"), s)
}

/// Espera un ticket fuera del hilo de UI, por ejemplo desde la coordinación de cierre.
pub fn wait_settings_saved(
    ticket: &SaveTicket,
    timeout: std::time::Duration,
) -> Result<(), String> {
    settings_writer::wait(ticket, timeout)
}

/// Encola la persistencia de la sesión de workspace en el worker JSON compartido.
pub fn save_workspace_async(
    dir: &Path,
    workspace: &WorkspacePersist,
) -> Result<SaveTicket, String> {
    settings_writer::save_async(&dir.join("workspace.json"), workspace)
}

/// Encola la persistencia de los atajos en el worker JSON compartido.
pub fn save_keymap_async(dir: &Path, keymap: &crate::keymap::KeyMap) -> Result<SaveTicket, String> {
    settings_writer::save_async(&dir.join("keybindings.json"), keymap)
}

/// Carga el store de plantillas; si falta/corrupto → vacío.
pub fn load_templates(dir: &Path) -> TemplateStore {
    read_json::<TemplateStore>(&dir.join("templates.json")).unwrap_or_default()
}

/// Guarda el store de plantillas.
pub fn save_templates(dir: &Path, store: &TemplateStore) {
    write_json(&dir.join("templates.json"), store);
}

/// Guarda plantillas desde UI mediante el worker compartido de JSON.
pub fn save_templates_async(dir: &Path, store: &TemplateStore) -> Result<SaveTicket, String> {
    settings_writer::save_async(&dir.join("templates.json"), store)
}

/// Guarda favoritos desde UI mediante el worker compartido de JSON.
pub fn save_favorites_async(
    dir: &Path,
    favorites: &crate::favorites::Favorites,
) -> Result<SaveTicket, String> {
    settings_writer::save_async(&crate::favorites::favorites_path(dir), favorites)
}

/// Carga el workspace persistido; `None` si falta/corrupto/versión incompatible
/// (el llamador cae a la plantilla default).
pub fn load_workspace(dir: &Path) -> Option<WorkspacePersist> {
    load_workspace_flagged(dir).0
}

/// Como `load_workspace`, pero informa si hubo RECUPERACIÓN (archivo corrupto
/// respaldado como .bad) para que la UI avise al usuario.
pub fn load_workspace_flagged(dir: &Path) -> (Option<WorkspacePersist>, bool) {
    let (read, recovered) = read_json_recovering::<WorkspacePersist>(&dir.join("workspace.json"));
    let ws = match read {
        // Se acepta cualquier versión HASTA la actual (`<=`), no solo la exacta: el struct
        // `WorkspacePersist` no ha cambiado de forma incompatible entre versiones y el layout
        // en formato viejo (binario `fraction/first/second`) se migra solo al deserializar
        // (`DockNodeWire`). Exigir igualdad estricta hacía que subir `CONFIG_VERSION` (p. ej.
        // por una migración de settings.json) descartara el workspace.json del usuario y le
        // borrara su disposición de paneles al actualizar. Una versión FUTURA (mayor que la
        // que entiende este binario) sí se ignora, porque podría traer campos que no sabemos leer.
        Some(w) if w.version <= CONFIG_VERSION => Some(w),
        Some(_) => {
            tracing::warn!("workspace.json de versión más nueva que la soportada; ignorando");
            None
        }
        None => None,
    };
    (ws, recovered)
}

/// Guarda el workspace persistido.
pub fn save_workspace(dir: &Path, w: &WorkspacePersist) {
    write_json(&dir.join("workspace.json"), w);
}

/// Carga el keymap desde `keybindings.json`; ausente/corrupto → defaults.
pub fn load_keymap(dir: &Path) -> crate::keymap::KeyMap {
    let mut keymap = read_json::<crate::keymap::KeyMap>(&dir.join("keybindings.json"))
        .unwrap_or_else(crate::keymap::KeyMap::defaults);
    keymap.migrate_legacy_f3_search();
    keymap.migrate_ctrl_tab_switch_pane();
    keymap.migrate_legacy_ctrl_d_favorites();
    keymap.migrate_legacy_new_item_shortcuts();
    keymap
}

/// Guarda el keymap.
pub fn save_keymap(dir: &Path, km: &crate::keymap::KeyMap) {
    write_json(&dir.join("keybindings.json"), km);
}

/// Directorio de config portable: junto al ejecutable, o el cwd como fallback.
pub fn portable_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn economical_preview_is_additive_and_preserves_existing_settings() {
        let settings = Settings {
            preview_economical: true,
            ..Settings::default()
        };
        let mut value = serde_json::to_value(&settings).unwrap();
        assert_eq!(
            serde_json::from_value::<Settings>(value.clone()).unwrap(),
            settings
        );
        value.as_object_mut().unwrap().remove("preview_economical");
        value
            .as_object_mut()
            .unwrap()
            .remove("preview_text_max_bytes");
        let legacy: Settings = serde_json::from_value(value.clone()).unwrap();
        assert!(!legacy.preview_economical);
        assert_eq!(legacy.version, settings.version);
        assert_eq!(legacy.preview_rules, settings.preview_rules);
        assert_eq!(legacy.fonts, settings.fonts);
        assert_eq!(
            legacy.preview_text_max_bytes,
            crate::preview::DEFAULT_TEXT_MAX_BYTES
        );
        // Unknown future fields are ignored by old settings readers; no schema bump/reset.
        value["unknown_preview_setting"] = serde_json::json!(true);
        assert_eq!(serde_json::from_value::<Settings>(value).unwrap(), legacy);
    }

    #[test]
    fn settings_corrupto_se_respalda_y_cae_a_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{ esto no es json válido ]]").unwrap();
        let (s, recovered) = load_settings_flagged(dir.path());
        assert!(recovered, "debe reportar recuperación");
        assert_eq!(s, Settings::default());
        assert!(!path.exists(), "el corrupto no debe quedar en su lugar");
        assert!(
            dir.path().join("settings.json.bad").exists(),
            "debe quedar el respaldo .bad"
        );
    }

    #[test]
    fn settings_ausente_no_es_recuperacion() {
        let dir = tempfile::tempdir().unwrap();
        let (s, recovered) = load_settings_flagged(dir.path());
        assert!(!recovered);
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn settings_diferidos_conservan_el_set_personalizado_hasta_cargar_catalogo() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("icons/custom-set")).unwrap();
        let settings = Settings {
            icon_set: "custom-set".into(),
            ..Settings::default()
        };
        write_json(&dir.path().join("settings.json"), &settings);

        let (deferred, recovered) = load_settings_flagged_deferred_icon_set(dir.path());
        assert!(!recovered);
        assert_eq!(deferred.icon_set, "custom-set");

        let (resolved, _) = load_settings_flagged(dir.path());
        assert_eq!(resolved.icon_set, "custom-set");
    }

    #[test]
    fn settings_resuelven_icon_set_desde_data_y_config_legacy() {
        let config = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(data.path().join("icons/custom-data")).unwrap();
        std::fs::create_dir_all(config.path().join("icons/custom-legacy")).unwrap();
        write_json(
            &config.path().join("settings.json"),
            &Settings {
                icon_set: "custom-data".into(),
                ..Settings::default()
            },
        );
        let (resolved, recovered) = load_settings_flagged_with_data_dir(config.path(), data.path());
        assert!(!recovered);
        assert_eq!(resolved.icon_set, "custom-data");

        write_json(
            &config.path().join("settings.json"),
            &Settings {
                icon_set: "custom-legacy".into(),
                ..Settings::default()
            },
        );
        let (legacy, recovered) = load_settings_flagged_with_data_dir(config.path(), data.path());
        assert!(!recovered);
        assert_eq!(legacy.icon_set, "custom-legacy");
    }

    #[test]
    fn workspace_corrupto_se_respalda() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        std::fs::write(&path, "no-json").unwrap();
        let (w, recovered) = load_workspace_flagged(dir.path());
        assert!(recovered);
        assert!(w.is_none());
        assert!(dir.path().join("workspace.json.bad").exists());
    }

    #[test]
    fn settings_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let s = Settings {
            version: CONFIG_VERSION,
            bar_position: BarPosition::Side,
            icon_only: false,
            fonts: Default::default(),
            icon_set: "mono".to_string(),
            use_system_file_icons: false,
            icon_overrides: std::collections::BTreeMap::new(),
            toolbar_icon_style: ToolbarIconStyle::Pack,
            toolbar_glyph_color: Some(crate::theme::ThemeColor::new(0x10, 0x20, 0x30)),
            show_parent_entry: false,
            language: default_language(),
            theme: default_theme(),
            ops_mode: OpsMode::Parallel,
            window_title_mode: WindowTitleMode::AppAndPath,
            ops_display: OpsDisplay::Modal,
            confirm_trash: true,
            show_op_summary: false,
            auto_hide_operations: false,
            paste_confirm: true,
            paste_text_name: "nota {fecha}".into(),
            paste_text_ext: "md".into(),
            paste_image_name: "img {fecha}".into(),
            paste_image_fmt: crate::clipboard::ImageFmt::Jpg,
            paste_jpg_quality: 75,
            highlight_duration: HighlightDuration::FadeSeconds(6),
            new_items_at_end: true,
            size_no_subdirs: true,
            tray_enabled: false,
            close_to_tray: true,
            autostart: false,
            autostart_minimized: false,
            date_format: crate::format::DateFormat::DmyMinute,
            size_format: crate::format::SizeFormat::Kb,
            row_density: RowDensity::Comfortable,
            cache_max_dirs: 12,
            column_width_mode: ColumnWidthMode::Auto,
            default_table: Some({
                let mut t = crate::columns::TableState::default();
                t.toggle_visible(crate::columns::ColumnKind::Created);
                t.set_width(crate::columns::ColumnKind::Name, 333.0);
                t
            }),
            preview_rules: vec![
                crate::preview::PreviewRule {
                    ext: "sif".into(),
                    enabled: true,
                    view: crate::preview::ViewMode::Code(crate::preview::CodeLang::Xml),
                },
                crate::preview::PreviewRule {
                    ext: "png".into(),
                    enabled: false,
                    view: crate::preview::ViewMode::Auto,
                },
            ],
            preview_text_exts_legacy: String::new(),
            low_power_mode: LowPowerMode::Always,
            recent_limit: 25,
            frequent_dirs_limit: 7,
            task_space_recents: Vec::new(),
            footer_enabled: false,
            footer_preset: crate::footer::FooterPreset::Full,
            footer_custom_template: "{sel}/{total}".into(),
            auto_highlight_code: false,
            preview_economical: true,
            preview_text_max_bytes: 512 * 1024,
            preview_image_limit: crate::preview_policy::ImageLimit::Maximum,
            show_drive_usage: false,
            drive_low_percent: 20,
            animations_enabled: true,
            home_dir: "D:\\Trabajo".into(),
            show_hidden: false,
            show_system: false,
            hide_dotfiles: true,
            confirm_drop_between_panes: false,
            confirm_external_drops: true,
            verify_after_copy: true,
            window: Some(WindowGeometry {
                width: 1280,
                height: 800,
                x: 50,
                y: 60,
                maximized: true,
            }),
            global_hotkey_enabled: false,
            global_hotkey: crate::keymap::Chord::alt(crate::keymap::KeyCode::Char('z')),
        };
        save_settings(dir.path(), &s);
        assert_eq!(load_settings(dir.path()), s);
    }

    #[test]
    fn settings_v3_recibe_reglas_3d_sin_pisar_preferencias() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            version: 3,
            preview_rules: vec![crate::preview::PreviewRule {
                ext: "txt".into(),
                enabled: false,
                view: crate::preview::ViewMode::Text,
            }],
            ..Settings::default()
        };
        save_settings(dir.path(), &settings);
        let loaded = load_settings(dir.path());
        assert_eq!(loaded.version, CONFIG_VERSION);
        assert!(loaded
            .preview_rules
            .iter()
            .any(|rule| rule.ext == "txt" && !rule.enabled));
        assert!(loaded
            .preview_rules
            .iter()
            .any(|rule| rule.ext == "stl" && rule.enabled));
        assert!(loaded
            .preview_rules
            .iter()
            .any(|rule| rule.ext == "3mf" && rule.enabled));
    }

    #[test]
    fn subir_a_v7_no_reagrega_reglas_de_fabrica_borradas_en_v6() {
        // En v6 las reglas de fábrica ya estaban sembradas: si el usuario borró una (STL), la
        // subida a v7 (modo de título) no debe devolverla.
        let dir = tempfile::tempdir().unwrap();
        let rules: Vec<_> = crate::preview::default_preview_rules()
            .into_iter()
            .filter(|rule| rule.ext != "stl")
            .collect();
        assert!(!rules.is_empty());
        let settings = Settings {
            version: 6,
            preview_rules: rules.clone(),
            ..Settings::default()
        };
        save_settings(dir.path(), &settings);
        let loaded = load_settings(dir.path());
        assert_eq!(loaded.version, CONFIG_VERSION);
        assert!(
            !loaded.preview_rules.iter().any(|rule| rule.ext == "stl"),
            "la regla borrada sigue borrada"
        );
        assert_eq!(loaded.preview_rules, rules);
    }

    #[test]
    fn settings_v4_recibe_regla_sif_y_preserva_modo_de_shell() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            version: 4,
            preview_rules: vec![crate::preview::PreviewRule {
                ext: "sh".into(),
                enabled: true,
                view: crate::preview::ViewMode::Text,
            }],
            ..Settings::default()
        };
        save_settings(dir.path(), &settings);

        let loaded = load_settings(dir.path());

        assert_eq!(loaded.version, CONFIG_VERSION);
        assert!(loaded.preview_rules.iter().any(|rule| {
            rule.ext == "sif" && rule.enabled && rule.view == crate::preview::ViewMode::Auto
        }));
        assert!(loaded.preview_rules.iter().any(|rule| {
            rule.ext == "sh" && rule.enabled && rule.view == crate::preview::ViewMode::Text
        }));
    }

    #[test]
    fn settings_v5_sin_limite_textual_adopta_default_y_normaliza_limite_invalido() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            version: 5,
            preview_text_max_bytes: 0,
            ..Settings::default()
        };
        let mut json = serde_json::to_value(&settings).unwrap();
        json.as_object_mut()
            .unwrap()
            .remove("preview_text_max_bytes");
        std::fs::write(
            dir.path().join("settings.json"),
            serde_json::to_vec(&json).unwrap(),
        )
        .unwrap();

        let loaded = load_settings(dir.path());
        assert_eq!(loaded.version, CONFIG_VERSION);
        assert_eq!(
            loaded.preview_text_max_bytes,
            crate::preview::DEFAULT_TEXT_MAX_BYTES
        );

        let mut invalid = loaded;
        invalid.preview_text_max_bytes = u32::MAX;
        save_settings(dir.path(), &invalid);
        assert_eq!(
            load_settings(dir.path()).preview_text_max_bytes,
            1024 * 1024
        );
    }

    #[test]
    fn settings_viejo_sin_low_power_cae_a_auto() {
        let json = r#"{"version":1,"bar_position":"Top","icon_only":true,"icon_set":"flat"}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(s.low_power_mode, LowPowerMode::Auto);
    }

    #[test]
    fn settings_migra_preview_csv_a_reglas() {
        let dir = tempfile::tempdir().unwrap();
        // settings.json del lote 2: trae preview_text_exts (CSV), sin preview_rules.
        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"bar_position":"Top","icon_only":true,"icon_set":"flat","preview_text_exts":"txt, md"}"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert!(s.preview_rules.iter().any(|r| r.ext == "txt" && r.enabled));
        assert!(s.preview_rules.iter().any(|r| r.ext == "md"));
        // Las imágenes se agregan en la migración.
        assert!(s.preview_rules.iter().any(|r| r.ext == "png"));
        assert!(
            s.preview_text_exts_legacy.is_empty(),
            "el CSV viejo se limpia"
        );
    }

    #[test]
    fn settings_viejo_sin_columnas_cae_a_fijo_y_sin_plantilla() {
        // Un settings.json previo sin los campos de columnas debe conservar el resto y
        // que los nuevos caigan a su default (Fixed, None) por #[serde(default)].
        let json = r#"{"version":1,"bar_position":"Top","icon_only":true,"icon_set":"flat","show_parent_entry":true,"language":"es","theme":"dark-blue"}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(s.column_width_mode, ColumnWidthMode::Fixed);
        assert!(s.default_table.is_none());
    }

    #[test]
    fn settings_round_trip_con_idioma() {
        let dir = tempfile::tempdir().unwrap();
        let s = Settings {
            language: crate::i18n::LangId::new("es"),
            ..Settings::default()
        };
        save_settings(dir.path(), &s);
        assert_eq!(load_settings(dir.path()).language, s.language);
    }

    #[test]
    fn save_settings_es_atomico_y_no_deja_tmp() {
        // write_json escribe con tmp + rename: el settings.json queda íntegro y NO
        // queda .tmp huérfano (un crash a media escritura no puede truncarlo).
        let dir = tempfile::tempdir().unwrap();
        let s = Settings {
            language: crate::i18n::LangId::new("es"),
            ..Settings::default()
        };
        save_settings(dir.path(), &s);
        let path = dir.path().join("settings.json");
        assert!(path.exists());
        assert_eq!(
            load_settings(dir.path()).language,
            crate::i18n::LangId::new("es"),
            "el contenido escrito es correcto"
        );
        assert!(
            !dir.path().join("settings.json.tmp").exists(),
            "la escritura atómica no debe dejar .tmp"
        );
    }

    #[test]
    fn settings_v1_sin_idioma_cae_a_default() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"bar_position":"Top","icon_only":true,"icon_set":"Flat","show_parent_entry":true}"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s.language, crate::i18n::LangId::new("en"));
        assert!(s.task_space_recents.is_empty());
    }

    #[test]
    fn task_space_recents_round_trip_and_old_settings_default_empty() {
        let path = std::env::temp_dir().join("Trabajo.naygospace");
        let settings = Settings {
            task_space_recents: vec![path.clone()],
            ..Settings::default()
        };
        let json = serde_json::to_vec(&settings).unwrap();
        let loaded: Settings = serde_json::from_slice(&json).unwrap();
        assert_eq!(loaded.task_space_recents, vec![path]);
    }

    #[test]
    fn settings_default_tiene_iconos_lucide_y_fila_padre_on() {
        // El default de icon_set lo cubre `icon_set_default_es_lucide`; aquí afirmamos
        // que la fila virtual ".." viene activada por defecto.
        let s = Settings::default();
        assert!(s.show_parent_entry);
    }

    #[test]
    fn toolbar_defaults_y_round_trip() {
        let mut s = Settings::default();
        assert_eq!(s.toolbar_icon_style, ToolbarIconStyle::Glyphs);
        assert!(s.toolbar_glyph_color.is_none());
        s.toolbar_icon_style = ToolbarIconStyle::Pack;
        s.toolbar_glyph_color = Some(crate::theme::ThemeColor::new(0xe0, 0xa0, 0x30));
        let json = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.toolbar_icon_style, ToolbarIconStyle::Pack);
        assert_eq!(back.toolbar_glyph_color, s.toolbar_glyph_color);
    }

    #[test]
    fn icon_set_migra_del_enum_viejo() {
        // "Flat" (mayúscula, enum viejo) → normaliza a "flat-color".
        // "Mono" sigue siendo "mono" (no cambió).
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("icons").join("flat-color")).unwrap();
        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"bar_position":"Top","icon_only":false,"icon_set":"Flat"}"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s.icon_set, "flat-color");

        // "Mono" (mayúscula) sigue resolviendo a "mono" (embebido).
        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"bar_position":"Top","icon_only":false,"icon_set":"Mono"}"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s.icon_set, "mono");
    }

    #[test]
    fn icon_set_de_pack_borrado_cae_a_lucide() {
        // Un id de pack suelto guardado cuya carpeta ya no existe en disco se coacciona
        // a "lucide" al cargar (no queda como selección colgada con la toolbar rota).
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"bar_position":"Top","icon_only":false,"icon_set":"pack-borrado"}"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s.icon_set, "lucide");
    }

    #[test]
    fn icon_set_de_pack_suelto_existente_se_conserva() {
        // Si la carpeta del pack suelto sí existe en <config>/icons/<id>/, el id se conserva.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("icons").join("mi-pack")).unwrap();
        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"bar_position":"Top","icon_only":false,"icon_set":"mi-pack"}"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s.icon_set, "mi-pack");
    }

    #[test]
    fn settings_ausente_da_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_settings(dir.path()), Settings::default());
    }

    #[test]
    fn settings_v1_sin_campos_nuevos_conserva_los_viejos() {
        // Un settings.json v1 escrito por un build previo (sin icon_set ni
        // show_parent_entry) debe conservar bar_position/icon_only y solo caer al
        // default en los campos nuevos, gracias a #[serde(default)] (honra CONFIG_VERSION).
        // "lucide" es de fábrica desde Task 3 → resolve devuelve "lucide".
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"bar_position":"Side","icon_only":false}"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s.bar_position, BarPosition::Side, "conserva lo viejo");
        assert!(!s.icon_only, "conserva lo viejo");
        assert_eq!(
            s.icon_set, "lucide",
            "lucide es de fábrica → resolve lo conserva"
        );
        assert!(s.show_parent_entry, "campo nuevo cae al default");
    }

    #[test]
    fn settings_default_theme_es_dark_blue() {
        use crate::theme::ThemeId;
        let s = Settings::default();
        assert_eq!(s.theme, ThemeId::new("dark-blue"));
    }

    #[test]
    fn settings_viejo_sin_theme_cae_al_default() {
        use crate::theme::ThemeId;
        let json = r#"{"version":1,"bar_position":"Top","icon_only":true,"icon_set":"Flat","show_parent_entry":true,"language":"es"}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(s.theme, ThemeId::new("dark-blue"));
    }

    #[test]
    fn settings_default_ops() {
        let s = Settings::default();
        assert_eq!(s.ops_mode, OpsMode::Queue);
        assert_eq!(s.ops_display, OpsDisplay::Panel);
        assert!(!s.confirm_trash);
        assert!(s.show_op_summary);
        assert!(s.auto_hide_operations);
    }

    #[test]
    fn settings_viejo_sin_ops_cae_a_defaults() {
        let json = r#"{"version":1,"bar_position":"Top","icon_only":true,"icon_set":"Flat","show_parent_entry":true,"language":"es","theme":"dark-blue"}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(s.ops_mode, OpsMode::Queue);
        assert!(s.show_op_summary);
        assert!(s.auto_hide_operations);
    }

    #[test]
    fn settings_corrupto_da_default_sin_panic() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), b"{ no es json valido").unwrap();
        assert_eq!(load_settings(dir.path()), Settings::default());
    }

    #[test]
    fn settings_version_incompatible_da_default() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"version":999,"bar_position":"Top","icon_only":true}"#,
        )
        .unwrap();
        assert_eq!(load_settings(dir.path()), Settings::default());
    }

    #[test]
    fn templates_ausente_da_vacio() {
        let dir = tempfile::tempdir().unwrap();
        let store = load_templates(dir.path());
        assert!(store.user.is_empty());
        assert!(store.recents.is_empty());
    }

    #[test]
    fn workspace_ausente_da_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_workspace(dir.path()).is_none());
    }

    #[test]
    fn workspace_round_trip_conserva_layout_y_activo() {
        use crate::workspace::layout::SerializableDockLayout;
        use crate::workspace::PaneId;

        let dir = tempfile::tempdir().unwrap();
        let persist = WorkspacePersist {
            version: CONFIG_VERSION,
            layout: SerializableDockLayout::single(PaneId(3)),
            active: Some(PaneId(3)),
            files: Vec::new(),
            purposes: vec![(PaneId(3), crate::workspace::PanePurpose::Files)],
            tree_links: Vec::new(),
            operations_placement: None,
        };
        save_workspace(dir.path(), &persist);
        let loaded = load_workspace(dir.path()).expect("debe cargar");
        assert_eq!(loaded.version, CONFIG_VERSION);
        assert_eq!(loaded.active, Some(PaneId(3)));
        assert_eq!(loaded.layout.pane_ids(), vec![PaneId(3)]);
        assert_eq!(loaded.purposes.len(), 1);
    }

    #[test]
    fn workspace_de_version_vieja_se_acepta() {
        // Un workspace.json escrito por un binario anterior (version 1) NO debe descartarse al
        // subir CONFIG_VERSION: el usuario perdería su disposición de paneles al actualizar.
        // El formato es compatible y el layout viejo se migra al deserializar.
        let dir = tempfile::tempdir().unwrap();
        let viejo = r#"{"version":1,"layout":{"root":{"Leaf":5}},"active":5,"files":[],"purposes":[[5,"Files"]]}"#;
        std::fs::write(dir.path().join("workspace.json"), viejo).unwrap();
        let loaded = load_workspace(dir.path()).expect("un workspace v1 debe seguir cargando");
        assert_eq!(loaded.layout.pane_ids(), vec![crate::workspace::PaneId(5)]);
        assert!(loaded.tree_links.is_empty());
        assert!(loaded.operations_placement.is_none());
    }

    #[test]
    fn workspace_de_version_futura_se_ignora() {
        // Una versión MÁS NUEVA que la que entiende este binario sí se ignora (podría traer
        // campos no soportados). Se cae al layout por defecto, sin romper.
        let dir = tempfile::tempdir().unwrap();
        let futuro = format!(
            r#"{{"version":{},"layout":{{"root":{{"Leaf":5}}}},"active":5,"files":[],"purposes":[[5,"Files"]]}}"#,
            CONFIG_VERSION + 1
        );
        std::fs::write(dir.path().join("workspace.json"), futuro).unwrap();
        assert!(
            load_workspace(dir.path()).is_none(),
            "versión futura → ignorada"
        );
    }

    #[test]
    fn keymap_ausente_es_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let km = load_keymap(dir.path());
        assert_eq!(km, crate::keymap::KeyMap::defaults());
    }

    #[test]
    fn keymap_round_trip_en_disco() {
        use crate::keymap::{Action, Chord, KeyCode};
        let dir = tempfile::tempdir().unwrap();
        let mut km = crate::keymap::KeyMap::defaults();
        km.bind(Action::Copy, Chord::ctrl(KeyCode::Char('z')));
        save_keymap(dir.path(), &km);
        let back = load_keymap(dir.path());
        assert_eq!(
            back.action_for(&Chord::ctrl(KeyCode::Char('z'))),
            Some(Action::Copy)
        );
    }

    #[test]
    fn keymap_corrupto_es_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("keybindings.json"), b"{ no es json").unwrap();
        let km = load_keymap(dir.path());
        assert_eq!(km, crate::keymap::KeyMap::defaults());
    }

    #[test]
    fn recent_limit_default_es_200() {
        // (a) El default del struct es 200.
        let s = Settings::default();
        assert_eq!(s.recent_limit, 200);
        assert_eq!(s.frequent_dirs_limit, 10);
    }

    #[test]
    fn recent_limit_sin_campo_deserializa_a_200() {
        // (b) Un JSON sin los campos nuevos cae a los defaults vía #[serde(default)].
        let json = r#"{"version":1,"bar_position":"Top","icon_only":true,"icon_set":"flat"}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(s.recent_limit, 200);
        assert_eq!(s.frequent_dirs_limit, 10);
    }

    #[test]
    fn settings_nuevos_tienen_defaults() {
        let s = Settings::default();
        assert!(s.footer_enabled);
        assert_eq!(s.footer_preset, crate::footer::FooterPreset::Compact);
        assert!(s.footer_custom_template.is_empty());
        assert!(s.auto_highlight_code);
        assert!(s.home_dir.is_empty());
    }

    #[test]
    fn animations_enabled_default_es_false() {
        let s = Settings::default();
        assert!(
            !s.animations_enabled,
            "las animaciones costosas vienen apagadas"
        );
    }

    #[test]
    fn settings_viejo_sin_campos_nuevos_migra_a_defaults() {
        // Un JSON v1 mínimo SIN los campos nuevos debe cargar con defaults (serde default).
        let json = r#"{"version":1,"bar_position":"Top","icon_only":false}"#;
        let s: Settings = serde_json::from_str(json).expect("debe migrar");
        assert!(s.footer_enabled);
        assert!(s.auto_highlight_code);
        assert!(s.home_dir.is_empty());
    }

    #[test]
    fn settings_visibilidad_defaults() {
        let s = Settings::default();
        assert!(s.show_hidden); // mostrar todo por defecto
        assert!(s.show_system);
        assert!(!s.hide_dotfiles);
    }

    #[test]
    fn settings_viejo_migra_visibilidad() {
        // Un settings.json sin estos campos: show_hidden/show_system caen a true (default fn).
        let json = r#"{"version":1,"bar_position":"Top","icon_only":false}"#;
        let s: Settings = serde_json::from_str(json).expect("debe migrar");
        assert!(s.show_hidden);
        assert!(s.show_system);
        assert!(!s.hide_dotfiles);
        // Un settings.json viejo sin el campo conserva la red de seguridad (preguntar = true).
        assert!(s.confirm_drop_between_panes);
        assert!(s.confirm_external_drops);
    }

    #[test]
    fn settings_confirm_drop_default_es_true() {
        let s = Settings::default();
        assert!(
            s.confirm_drop_between_panes,
            "por defecto se pregunta antes de copiar/mover entre paneles"
        );
    }

    #[test]
    fn settings_viejos_reciben_defaults_de_discos_e_imagenes() {
        let mut json = serde_json::to_value(Settings::default()).unwrap();
        for key in [
            "show_drive_usage",
            "drive_low_percent",
            "preview_image_limit",
        ] {
            json.as_object_mut().unwrap().remove(key);
        }
        let viejo: Settings = serde_json::from_value(json).unwrap();
        assert!(viejo.show_drive_usage);
        assert_eq!(viejo.drive_low_percent, 10);
        assert_eq!(
            viejo.preview_image_limit,
            crate::preview_policy::ImageLimit::High
        );
    }

    #[test]
    fn settings_verify_after_copy_default_es_false_y_json_viejo_lo_apaga() {
        assert!(!Settings::default().verify_after_copy);
        let mut json = serde_json::to_value(Settings::default()).unwrap();
        json.as_object_mut().unwrap().remove("verify_after_copy");
        let viejo: Settings = serde_json::from_value(json).unwrap();
        assert!(!viejo.verify_after_copy);
    }

    #[test]
    fn settings_confirm_external_drops_default_es_true() {
        assert!(Settings::default().confirm_external_drops);
    }

    #[test]
    fn home_vacio_cae_al_perfil_del_usuario() {
        // Una ruta explícita se respeta tal cual.
        let explicit = resolve_home_dir("D:\\Trabajo");
        assert_eq!(explicit, std::path::PathBuf::from("D:\\Trabajo"));

        // Vacío → alguna ruta no vacía (el perfil del usuario; varía por máquina).
        let fallback = resolve_home_dir("");
        assert!(
            !fallback.as_os_str().is_empty(),
            "vacío debe resolver a una ruta"
        );
    }

    #[test]
    fn icon_set_default_es_lucide() {
        assert_eq!(Settings::default().icon_set, "lucide");
        assert!(Settings::default().icon_overrides.is_empty());
    }

    #[test]
    fn migra_flat_y_conserva_el_set_fluent_de_color() {
        let dir = tempfile::tempdir().unwrap();
        for s in ["lucide", "flat-color", "fluent"] {
            std::fs::create_dir_all(dir.path().join("icons").join(s)).unwrap();
        }
        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"bar_position":"Top","icon_only":false,"icon_set":"flat"}"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s.icon_set, "flat-color");

        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"bar_position":"Top","icon_only":false,"icon_set":"fluent"}"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s.icon_set, "fluent");

        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"bar_position":"Top","icon_only":false,"icon_set":"Fluent"}"#,
        )
        .unwrap();
        let s = load_settings(dir.path());
        assert_eq!(s.icon_set, "fluent");
    }

    #[test]
    fn overrides_persisten_round_trip() {
        use crate::icon_source::IconSource;
        let dir = tempfile::tempdir().unwrap();
        let mut s = Settings::default();
        s.icon_overrides.insert(
            "folder".into(),
            IconSource::Builtin {
                set_id: "material".into(),
            },
        );
        save_settings(dir.path(), &s);
        let back = load_settings(dir.path());
        assert_eq!(
            back.icon_overrides.get("folder"),
            Some(&IconSource::Builtin {
                set_id: "material".into()
            })
        );
    }

    #[test]
    fn window_geometry_visibilidad_multimonitor() {
        let primario = (0i32, 0i32, 1920u32, 1080u32);
        let g = WindowGeometry {
            width: 800,
            height: 600,
            x: 100,
            y: 100,
            maximized: false,
        };
        assert!(g.is_visible_on(&[primario]));
        let g2 = WindowGeometry {
            width: 800,
            height: 600,
            x: 3000,
            y: 100,
            maximized: false,
        };
        assert!(
            !g2.is_visible_on(&[primario]),
            "fuera de todo monitor → no visible"
        );
        let secundario = (1920i32, 0i32, 1920u32, 1080u32);
        assert!(g2.is_visible_on(&[primario, secundario]));
    }

    #[test]
    fn window_geometry_coords_extremas_no_paniquean() {
        // Un settings.json corrupto/adversarial puede traer coords y tamaños extremos. La
        // validación de visibilidad NO debe hacer overflow (panic en debug, wrap en release):
        // es justo la función que existe para sanear esa entrada.
        let primario = (0i32, 0i32, 1920u32, 1080u32);
        // La garantía es NO PANICAR (ni overflow en debug ni wrap en release) con cualquier
        // combinación de extremos; el booleano concreto es secundario. Con las sumas en i32 esto
        // reventaba; con i64 no.
        let extremos = [
            (i32::MAX, i32::MAX, u32::MAX, u32::MAX),
            (i32::MIN, i32::MIN, u32::MAX, u32::MAX),
            (i32::MAX, i32::MIN, 0, 0),
            (0, 0, u32::MAX, u32::MAX),
        ];
        for (x, y, width, height) in extremos {
            let g = WindowGeometry {
                width,
                height,
                x,
                y,
                maximized: false,
            };
            // Solo debe devolver un bool sin panic. Una ventana lejana (i32::MAX) no es visible;
            // una que cubre todo el plano (x=0,width=MAX) sí.
            let _ = g.is_visible_on(&[primario]);
        }
        // Caso concreto: una ventana muy lejos a la derecha no es visible en el monitor primario.
        let lejos = WindowGeometry {
            width: 800,
            height: 600,
            x: i32::MAX - 1000,
            y: 0,
            maximized: false,
        };
        assert!(!lejos.is_visible_on(&[primario]));
    }

    #[test]
    fn settings_default_no_tiene_ventana_guardada() {
        assert!(Settings::default().window.is_none());
    }

    #[test]
    fn settings_viejo_sin_window_deserializa_a_none() {
        // Un settings.json previo (sin el campo `window`) debe conservar el resto y
        // caer a `None` en `window` gracias a #[serde(default)].
        let json = r#"{"version":1,"bar_position":"Top","icon_only":true,"icon_set":"flat"}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert!(s.window.is_none());
        assert!(!s.use_system_file_icons);
    }

    #[test]
    fn system_file_icons_are_disabled_by_default_and_old_settings_remain_compatible() {
        assert!(!Settings::default().use_system_file_icons);
        let old: Settings =
            serde_json::from_str(r#"{"version":4,"bar_position":"Top","icon_only":true}"#).unwrap();
        assert!(!old.use_system_file_icons);
    }

    #[test]
    fn settings_viejo_con_window_was_open_se_ignora() {
        // El campo `window_was_open_on_exit` se eliminó (el autostart-a-bandeja ahora SIEMPRE
        // arranca escondido). Un settings.json viejo que aún lo trae debe deserializar sin
        // error (serde ignora claves desconocidas).
        let json = r#"{"version":2,"bar_position":"Top","icon_only":true,"window_was_open_on_exit":false}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert!(s.window.is_none());
    }

    #[test]
    fn migracion_v1_a_v2_fuerza_close_to_tray() {
        let dir = tempfile::tempdir().unwrap();
        let s = Settings {
            version: 1,
            close_to_tray: false,
            ..Settings::default()
        };
        std::fs::write(
            dir.path().join("settings.json"),
            serde_json::to_string_pretty(&s).unwrap(),
        )
        .unwrap();
        let loaded = load_settings(dir.path());
        assert_eq!(
            loaded.version, CONFIG_VERSION,
            "se migra a la versión nueva"
        );
        assert!(
            loaded.close_to_tray,
            "la migración fuerza close_to_tray=true una vez"
        );
    }

    #[test]
    fn default_close_to_tray_es_true() {
        assert!(Settings::default().close_to_tray);
    }

    #[test]
    fn defaults_del_hotkey_global() {
        let s = Settings::default();
        assert!(
            s.global_hotkey_enabled,
            "el hotkey global viene activado de fábrica"
        );
        // Ctrl+Alt+Z, NO Q: AltGr+Q escribe `@` en teclado latinoamericano y el atajo global
        // se la robaría al sistema entero (ver default_global_hotkey).
        assert_eq!(
            s.global_hotkey,
            crate::keymap::Chord::ctrl_alt(crate::keymap::KeyCode::Char('z'))
        );
    }

    #[test]
    fn settings_viejo_sin_hotkey_hereda_defaults() {
        let json = r#"{"version":2,"bar_position":"Top","icon_only":false}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert!(s.global_hotkey_enabled);
        assert_eq!(
            s.global_hotkey,
            crate::keymap::Chord::ctrl_alt(crate::keymap::KeyCode::Char('z'))
        );
    }

    #[test]
    fn migracion_hotkey_ctrl_alt_q_pasa_a_z() {
        // El default histórico Ctrl+Alt+Q rompía la tecla @ (AltGr+Q) en teclados
        // latinoamericanos: al cargar una config guardada con ese valor exacto, se migra al
        // default nuevo. Cualquier otra combinación elegida por el usuario se respeta.
        let dir = tempfile::tempdir().unwrap();
        // Config v2 guardada con el default viejo → migra a Z.
        let s = Settings {
            version: 2,
            global_hotkey: crate::keymap::Chord::ctrl_alt(crate::keymap::KeyCode::Char('q')),
            ..Settings::default()
        };
        save_settings(dir.path(), &s);
        let loaded = load_settings(dir.path());
        assert_eq!(
            loaded.global_hotkey,
            crate::keymap::Chord::ctrl_alt(crate::keymap::KeyCode::Char('z')),
            "Ctrl+Alt+Q guardado en v2 migra a Ctrl+Alt+Z"
        );
        assert_eq!(
            loaded.version, CONFIG_VERSION,
            "y la versión sube a la actual"
        );

        // Una combinación personalizada distinta NO se toca (ni en v2).
        let custom = Settings {
            version: 2,
            global_hotkey: crate::keymap::Chord::ctrl_alt(crate::keymap::KeyCode::Char('m')),
            ..Settings::default()
        };
        save_settings(dir.path(), &custom);
        let loaded = load_settings(dir.path());
        assert_eq!(
            loaded.global_hotkey,
            crate::keymap::Chord::ctrl_alt(crate::keymap::KeyCode::Char('m')),
            "una combinación elegida por el usuario se respeta"
        );

        // En v3+ (versión actual) NI SIQUIERA Ctrl+Alt+Q se migra: si el usuario lo eligió a
        // propósito después de la migración, se respeta.
        let deliberate = Settings {
            global_hotkey: crate::keymap::Chord::ctrl_alt(crate::keymap::KeyCode::Char('q')),
            ..Settings::default()
        };
        save_settings(dir.path(), &deliberate);
        let loaded = load_settings(dir.path());
        assert_eq!(
            loaded.global_hotkey,
            crate::keymap::Chord::ctrl_alt(crate::keymap::KeyCode::Char('q')),
            "en v3 una elección deliberada de Ctrl+Alt+Q se respeta"
        );
    }

    #[test]
    fn default_del_titulo_es_carpeta_y_app() {
        assert_eq!(
            Settings::default().window_title_mode,
            WindowTitleMode::FolderAndApp
        );
        // Un settings.json sin la clave cae al default actual.
        let s: Settings =
            serde_json::from_str(r#"{"version":7,"bar_position":"Top","icon_only":true}"#).unwrap();
        assert_eq!(s.window_title_mode, WindowTitleMode::FolderAndApp);
        // Serializa en snake_case como los demás modos.
        assert_eq!(
            serde_json::to_string(&WindowTitleMode::FolderAndApp).unwrap(),
            r#""folder_and_app""#
        );
    }

    /// Settings v6 en disco con el modo de título `mode` y otros ajustes no default, para
    /// comprobar que la migración solo toca el título.
    fn write_v6_settings(dir: &Path, mode: WindowTitleMode) {
        let s = Settings {
            version: 6,
            window_title_mode: mode,
            bar_position: BarPosition::Side,
            close_to_tray: false,
            confirm_trash: true,
            recent_limit: 77,
            ..Settings::default()
        };
        save_settings(dir, &s);
    }

    #[test]
    fn migracion_v6_app_only_pasa_a_carpeta_y_app() {
        let dir = tempfile::tempdir().unwrap();
        write_v6_settings(dir.path(), WindowTitleMode::AppOnly);
        let loaded = load_settings(dir.path());
        assert_eq!(loaded.window_title_mode, WindowTitleMode::FolderAndApp);
        assert_eq!(loaded.version, CONFIG_VERSION);
        // El resto de la config del usuario queda intacto.
        assert_eq!(loaded.bar_position, BarPosition::Side);
        assert!(
            !loaded.close_to_tray,
            "v6 no fuerza close_to_tray (eso era v1)"
        );
        assert!(loaded.confirm_trash);
        assert_eq!(loaded.recent_limit, 77);
    }

    #[test]
    fn migracion_v6_respeta_otros_modos_de_titulo() {
        for mode in [
            WindowTitleMode::AppAndPath,
            WindowTitleMode::PathOnly,
            WindowTitleMode::FolderAndApp,
        ] {
            let dir = tempfile::tempdir().unwrap();
            write_v6_settings(dir.path(), mode);
            assert_eq!(
                load_settings(dir.path()).window_title_mode,
                mode,
                "{mode:?} elegido en v6 se respeta"
            );
        }
    }

    #[test]
    fn en_v7_app_only_es_eleccion_y_se_respeta() {
        let dir = tempfile::tempdir().unwrap();
        let s = Settings {
            window_title_mode: WindowTitleMode::AppOnly,
            ..Settings::default()
        };
        assert_eq!(s.version, 7);
        save_settings(dir.path(), &s);
        let loaded = load_settings(dir.path());
        assert_eq!(loaded.window_title_mode, WindowTitleMode::AppOnly);
        // Y una segunda carga (ya re-estampada en v7) tampoco la toca.
        save_settings(dir.path(), &loaded);
        assert_eq!(
            load_settings(dir.path()).window_title_mode,
            WindowTitleMode::AppOnly
        );
    }

    #[test]
    fn migracion_v6_conserva_la_disposicion_de_paneles() {
        // Una instalación v6 (settings + workspace) al actualizar: la migración del título no
        // debe descartar el workspace.json (layout de dos paneles, activo y propósitos).
        let dir = tempfile::tempdir().unwrap();
        write_v6_settings(dir.path(), WindowTitleMode::AppOnly);
        let v6_workspace = r#"{"version":6,"layout":{"root":{"Split":{"dir":"Horizontal","children":[{"Leaf":1},{"Leaf":2}],"weights":[0.4,0.6]}}},"active":2,"files":[],"purposes":[[1,"Files"],[2,"Files"]]}"#;
        std::fs::write(dir.path().join("workspace.json"), v6_workspace).unwrap();
        let settings = load_settings(dir.path());
        assert_eq!(settings.window_title_mode, WindowTitleMode::FolderAndApp);
        let ws = load_workspace(dir.path()).expect("el workspace v6 sigue cargando");
        assert_eq!(ws.version, 6);
        assert_eq!(
            ws.layout.pane_ids(),
            vec![crate::workspace::PaneId(1), crate::workspace::PaneId(2)]
        );
        assert_eq!(ws.active, Some(crate::workspace::PaneId(2)));
        assert_eq!(ws.purposes.len(), 2);
    }
}
