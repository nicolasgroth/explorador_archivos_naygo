// Naygo — constructores de view-models y helpers puros de la capa UI (Slint).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Funciones puras de traducción core→VM (filas, columnas, inspector, preview, ops, paleta,
// settings) y helpers sin estado (editor de rename, import/export de packs, PNG de usuario).
// Extraídas de `main.rs` sin cambio de comportamiento (refactor por tamaño de archivo).

use crate::workspace_ctrl::WorkspaceCtrl;
use crate::*;
use slint::{Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

/// Fila del breadcrumb a partir de `WorkspaceCtrl::path_segments_of`. Nace sin medir (ancho 0):
/// la ficha mide su ancho natural en Slint y lo escribe en la fila.
pub(crate) fn crumb_seg((label, path, root): (String, String, bool)) -> CrumbSeg {
    CrumbSeg {
        label: SharedString::from(label),
        path: SharedString::from(path),
        root,
        width: 0.0,
    }
}

/// Modelo del breadcrumb de un panel al reconstruir la estructura (resize, paneles nuevos). Si
/// la ruta no cambió reutiliza el modelo anterior, que conserva los anchos que las fichas ya
/// midieron; si no, arma uno nuevo sin medir con `build`. Sin esto, cada tick de un resize
/// volvía a los anchos 0 y el breadcrumb parpadeaba al estado «sin medir».
pub(crate) fn crumbs_model(
    previous: Option<&(SharedString, ModelRc<CrumbSeg>)>,
    path: &str,
    build: impl FnOnce() -> Vec<CrumbSeg>,
) -> ModelRc<CrumbSeg> {
    match previous {
        Some((previous_path, model)) if previous_path.as_str() == path => model.clone(),
        _ => ModelRc::from(Rc::new(VecModel::from(build()))),
    }
}

/// Publica una sesión de rename en el orden correcto y fuerza a recrear el `LineEdit`.
/// Cerrar primero invalida el editor anterior; su callback tardío lleva otra sesión y el
/// controlador lo ignora. Los offsets ya vienen expresados en bytes UTF-8 para Slint.
pub(crate) fn show_rename_editor(ui: &AppWindow, request: &workspace_ctrl::RenameRequest) {
    ui.set_rename_pane(-1);
    ui.set_rename_pos(-1);
    ui.set_rename_seeded(false);
    ui.set_rename_text(request.name.clone().into());
    // El draft arranca igual al nombre original; de ahí en adelante lo edita el usuario
    // (sobrevive re-montajes del delegate, a diferencia de `rename-text`).
    ui.set_rename_draft(request.name.clone().into());
    // Cursor de respaldo = fin del texto inicial (se usa solo si el delegate se re-monta).
    ui.set_rename_cursor(request.name.len() as i32);
    ui.set_rename_session(request.session as i32);
    ui.set_rename_selection_start(request.selection.0 as i32);
    ui.set_rename_selection_end(request.selection.1 as i32);
    ui.set_rename_pos(request.pos as i32);
    ui.set_rename_pane(request.pane.0 as i32);
}

/// Arma los textos traducidos del preview de comprimidos desde el catálogo i18n activo.
/// Se usa al arrancar y al cambiar el idioma, para no duplicar las claves en cada sitio.
pub(crate) fn archive_labels_from_config(
    cfg: &crate::config_ctrl::ConfigCtrl,
) -> naygo_core::archive_tree::ArchiveLabels {
    naygo_core::archive_tree::ArchiveLabels {
        files: cfg.t("archive.files"),
        folders: cfg.t("archive.folders"),
        uncompressed: cfg.t("archive.uncompressed"),
        more_entries: cfg.t("archive.more_entries"),
        and_more: cfg.t("archive.and_more"),
    }
}

/// Arma los mensajes de error del preview desde el catálogo i18n activo.
/// Se usa al arrancar y al cambiar el idioma, igual que `archive_labels_from_config`.
pub(crate) fn preview_msgs_from_config(
    cfg: &crate::config_ctrl::ConfigCtrl,
) -> crate::preview::PreviewMessages {
    crate::preview::PreviewMessages {
        reader_stopped: cfg.t("preview.err.reader_stopped"),
        not_previewable: cfg.t("preview.err.not_previewable"),
        archive_bad: cfg.t("preview.err.archive_bad"),
        read: cfg.t("preview.err.read"),
        image_big: cfg.t("preview.err.image_big"),
        mesh_big: cfg.t("preview.err.mesh_big"),
        cancelled: cfg.t("preview.err.cancelled"),
        decode: cfg.t("preview.err.decode"),
        svg_big: cfg.t("preview.err.svg_big"),
        svg_bad: cfg.t("preview.err.svg_bad"),
        rasterize: cfg.t("preview.err.rasterize"),
        pdf_big: cfg.t("preview.err.pdf_big"),
        pdf_pages: cfg.t("preview.pdf.pages"),
        pdf_no_text: cfg.t("preview.pdf.no_text"),
    }
}

/// Como `preview_msgs_from_config`, para lo que Naygo dice de una extensión.
#[cfg(feature = "extensions")]
pub(crate) fn extension_msgs_from_config(
    cfg: &crate::config_ctrl::ConfigCtrl,
) -> crate::preview::ExtensionMessages {
    crate::preview::ExtensionMessages {
        quote: cfg.t("extensions.quote"),
        from_isgroth: cfg.t("preview.ext.from_isgroth"),
        from_other: cfg.t("preview.ext.from_other"),
        too_big: cfg.t("preview.ext.too_big"),
        timeout: cfg.t("preview.ext.timeout"),
        failed: cfg.t("preview.ext.failed"),
        paused: cfg.t("preview.ext.paused"),
        disabled: cfg.t("preview.ext.disabled"),
        blocked: cfg.t("preview.ext.blocked"),
        package_changed: cfg.t("preview.ext.package_changed"),
        not_contained: cfg.t("preview.ext.not_contained"),
    }
}

/// Deja los textos propios de la Vista previa en el idioma activo.
pub(crate) fn refresh_preview_texts(ctrl: &Rc<RefCell<WorkspaceCtrl>>) {
    let mut c = ctrl.borrow_mut();
    let labels = archive_labels_from_config(&c.config);
    let messages = preview_msgs_from_config(&c.config);
    c.preview.set_archive_labels(labels);
    c.preview.set_preview_msgs(messages);
}

pub(crate) fn int_to_purpose(p: i32) -> PanePurpose {
    match p {
        1 => PanePurpose::Tree,
        2 => PanePurpose::Inspector,
        3 => PanePurpose::History,
        4 => PanePurpose::Favorites,
        5 => PanePurpose::Preview,
        6 => PanePurpose::Operations,
        7 => PanePurpose::Basket,
        8 => PanePurpose::Search,
        9 => PanePurpose::Recents,
        _ => PanePurpose::Files,
    }
}

/// Muestra un modal de error (temático) si el resultado de un import/export falló;
/// silencioso si OK.
pub(crate) fn report<T>(ui: &slint::Weak<AppWindow>, r: Result<T, String>) {
    if let Err(e) = r {
        if let Some(ui) = ui.upgrade() {
            let tr = ui.global::<Tr>();
            ui.set_message(MessageVm {
                kind: 2,
                level: 2, // error
                title: "Naygo".into(),
                body: e.into(),
                confirm_label: tr.get_dlg_accept(),
                cancel_label: Default::default(),
                danger: false,
            });
        }
    }
}

/// Texto de un error de paquete en el idioma activo. El log recibe el código con todos sus datos.
pub(crate) fn pack_error_text(
    ctrl: &RefCell<WorkspaceCtrl>,
    error: &naygo_core::pack_error::PackError,
) -> String {
    crate::logging::log_line(&format!("paquetes: {error}"));
    let c = ctrl.borrow();
    packs::localize_error(error, |key| c.config.t(key))
}

/// Importa un archivo de pack (idioma/tema/config — cualquier extensión .naygo*, todas son un
/// .zip por dentro) y recarga el catálogo según el tipo que detecte el backend por su CONTENIDO.
/// Lógica común a los tres handlers de import por tópico: el filtro de extensión solo guía el
/// selector; `packs::import_zip` es la autoridad sobre qué se importó realmente.
pub(crate) fn import_topic(
    pack_io: &Rc<RefCell<packs::PackIo>>,
    ctrl: &Rc<RefCell<WorkspaceCtrl>>,
    ui_weak: &slint::Weak<AppWindow>,
    path: &std::path::Path,
) {
    let (config_dir, data_dir, active_language) = {
        let c = ctrl.borrow();
        (
            c.config.config_dir.clone(),
            c.config.icon_data_dir.clone(),
            c.config.settings.language.as_str().to_string(),
        )
    };
    if let Err(error) = pack_io.borrow().submit(packs::PackJob::ImportTopic {
        config_dir,
        data_dir,
        input: path.to_path_buf(),
        active_language,
    }) {
        report(ui_weak, Err::<(), String>(pack_error_text(ctrl, &error)));
    }
}

/// Aplica un import ya completado por PackIo en el hilo de UI.
pub(crate) fn apply_topic_import(
    ctrl: &Rc<RefCell<WorkspaceCtrl>>,
    ui_weak: &slint::Weak<AppWindow>,
    cfg_weak: &slint::Weak<ConfigWindow>,
    refresh: &Rc<dyn Fn()>,
    imported: packs::ImportedTopic,
) {
    let skipped_platform_settings = imported.skipped_platform_settings;
    {
        let mut cb = ctrl.borrow_mut();
        match imported.data {
            packs::ImportedTopicData::Language(catalog) => cb.config.i18n = catalog,
            packs::ImportedTopicData::Theme(catalog, icon_sets) => {
                cb.config.themes = catalog;
                cb.config.icon_sets = icon_sets;
            }
            packs::ImportedTopicData::Config(fresh) => cb.config = *fresh,
        }
    }
    // Reaplicar textos y colores en AMBAS ventanas por si cambió el catálogo.
    let c = ctrl.borrow();
    if let Some(ui) = ui_weak.upgrade() {
        i18n_keys::apply(&ui, &c.config);
        theme_apply::apply(&ui, c.config.active_theme());
    }
    if let Some(cfg) = cfg_weak.upgrade() {
        i18n_keys::apply(&cfg, &c.config);
        theme_apply::apply(&cfg, c.config.active_theme());
    }
    drop(c);
    refresh_preview_texts(ctrl);
    refresh();

    if !skipped_platform_settings.is_empty() {
        let config = ctrl.borrow();
        let labels = skipped_platform_settings
            .iter()
            .map(|setting| {
                let key = match setting {
                    packs::SkippedPlatformSetting::HomePath => "slint.cfg.import_skipped_home_path",
                    packs::SkippedPlatformSetting::RecentPaths => {
                        "slint.cfg.import_skipped_recent_paths"
                    }
                    packs::SkippedPlatformSetting::Autostart => {
                        "slint.cfg.import_skipped_autostart"
                    }
                    packs::SkippedPlatformSetting::GlobalHotkey => {
                        "slint.cfg.import_skipped_global_hotkey"
                    }
                };
                config.config.t(key).to_string()
            })
            .collect::<Vec<_>>()
            .join(", ");
        let title = config.config.t("slint.cfg.import_platform_title");
        let body = config
            .config
            .t("slint.cfg.import_platform_body")
            .replace("{settings}", &labels);
        drop(config);

        if let Some(ui) = ui_weak.upgrade() {
            let tr = ui.global::<Tr>();
            ui.set_message(MessageVm {
                kind: 2,
                level: 1,
                title: title.into(),
                body: body.into(),
                confirm_label: tr.get_dlg_accept(),
                cancel_label: Default::default(),
                danger: false,
            });
        }
    }
}

/// Construye el `SettingsVm` (snapshot para la ventana de config) desde el ConfigCtrl.
pub(crate) fn build_settings_vm(c: &config_ctrl::ConfigCtrl) -> SettingsVm {
    use naygo_core::config::{BarPosition, OpsMode};
    let s = &c.settings;
    // Idiomas con marcador experimental para zh/ja/ko/hi.
    const EXPERIMENTAL_LANGS: &[&str] = &["zh", "ja", "ko", "hi"];
    // Nombre nativo del idioma + sufijo experimental cuando corresponde.
    let make_label = |code: &str| -> SharedString {
        let mut label = c.i18n.t(&format!("lang.{code}")).to_string();
        if EXPERIMENTAL_LANGS.contains(&code) {
            label.push_str(c.i18n.t("lang.experimental_suffix"));
        }
        SharedString::from(label)
    };
    let lang_codes: Vec<SharedString> = c
        .i18n
        .available()
        .iter()
        .map(|l| SharedString::from(l.as_str()))
        .collect();
    let languages: Vec<SharedString> = c
        .i18n
        .available()
        .iter()
        .map(|l| make_label(l.as_str()))
        .collect();
    // Índice del idioma activo dentro de lang_codes, para inicializar el combo en la
    // posición correcta (ThemeCombo deriva current-value de current-index, no al revés).
    let active_code = s.language.as_str();
    let active_idx = lang_codes
        .iter()
        .position(|c| c.as_str() == active_code)
        .unwrap_or(0) as i32;
    let themes: Vec<SharedString> = c
        .themes
        .available()
        .iter()
        .map(|t| SharedString::from(t.as_str()))
        .collect();
    let icon_sets: Vec<SharedString> = c
        .icon_sets
        .available()
        .iter()
        .map(|s| SharedString::from(s.id.as_str()))
        .collect();
    SettingsVm {
        interface_font: s.fonts.interface.as_str().into(),
        listings_font: s.fonts.listings.as_str().into(),
        preview_font: s.fonts.preview.as_str().into(),
        bar_position: if s.bar_position == BarPosition::Side {
            1
        } else {
            0
        },
        icon_only: s.icon_only,
        show_drive_usage: s.show_drive_usage,
        drive_low_index: naygo_core::config::DRIVE_LOW_PERCENTS
            .iter()
            .position(|percent| *percent == s.drive_low_percent)
            .unwrap_or(0) as i32,
        show_parent: s.show_parent_entry,
        ops_mode: if s.ops_mode == OpsMode::Parallel {
            1
        } else {
            0
        },
        window_title_mode: match s.window_title_mode {
            naygo_core::WindowTitleMode::AppOnly => 0,
            naygo_core::WindowTitleMode::AppAndPath => 1,
            naygo_core::WindowTitleMode::PathOnly => 2,
            naygo_core::WindowTitleMode::FolderAndApp => 3,
        },
        confirm_trash: s.confirm_trash,
        confirm_drop_between_panes: s.confirm_drop_between_panes,
        confirm_external_drops: s.confirm_external_drops,
        verify_after_copy: s.verify_after_copy,
        skip_external_drop_confirmation_session: c.skip_external_drop_confirmation_session,
        show_op_summary: s.show_op_summary,
        auto_hide_operations: s.auto_hide_operations,
        size_no_subdirs: s.size_no_subdirs,
        autostart: s.autostart,
        autostart_minimized: s.autostart_minimized,
        date_format: match s.date_format {
            naygo_core::format::DateFormat::IsoMinute => 0,
            naygo_core::format::DateFormat::IsoDate => 1,
            naygo_core::format::DateFormat::DmyMinute => 2,
            naygo_core::format::DateFormat::DmyDate => 3,
        },
        size_format: match s.size_format {
            naygo_core::format::SizeFormat::Auto => 0,
            naygo_core::format::SizeFormat::Bytes => 1,
            naygo_core::format::SizeFormat::Kb => 2,
            naygo_core::format::SizeFormat::Mb => 3,
        },
        row_density: match s.row_density {
            naygo_core::config::RowDensity::Compact => 0,
            naygo_core::config::RowDensity::Comfortable => 1,
        },
        row_h: s.row_density.row_height(),
        ops_display: match s.ops_display {
            naygo_core::config::OpsDisplay::Panel => 0,
            naygo_core::config::OpsDisplay::Modal => 1,
            naygo_core::config::OpsDisplay::AlwaysVisible => 2,
        },
        paste_image_fmt: match s.paste_image_fmt {
            naygo_core::clipboard::ImageFmt::Png => 0,
            naygo_core::clipboard::ImageFmt::Jpg => 1,
        },
        paste_image_name: s.paste_image_name.clone().into(),
        paste_jpg_quality: s.paste_jpg_quality as i32,
        tray_enabled: s.tray_enabled,
        close_to_tray: s.close_to_tray,
        global_hotkey_enabled: s.global_hotkey_enabled,
        global_hotkey_text: config_ctrl::ConfigCtrl::chord_to_text(&s.global_hotkey).into(),
        new_items_at_end: s.new_items_at_end,
        low_power_mode: match s.low_power_mode {
            naygo_core::config::LowPowerMode::Auto => 0,
            naygo_core::config::LowPowerMode::Always => 1,
            naygo_core::config::LowPowerMode::Never => 2,
        },
        default_table_on: s.default_table.is_some(),
        paste_confirm: s.paste_confirm,
        paste_text_name: s.paste_text_name.clone().into(),
        paste_text_ext: s.paste_text_ext.clone().into(),
        language: s.language.as_str().into(),
        language_index: active_idx,
        theme: s.theme.as_str().into(),
        icon_set: s.icon_set.as_str().into(),
        use_system_file_icons: s.use_system_file_icons,
        system_file_icons_supported: cfg!(windows),
        languages: ModelRc::from(Rc::new(VecModel::from(languages))),
        language_codes: ModelRc::from(Rc::new(VecModel::from(lang_codes))),
        themes: ModelRc::from(Rc::new(VecModel::from(themes))),
        icon_sets: ModelRc::from(Rc::new(VecModel::from(icon_sets))),
        // Campos de la grilla de íconos por objeto — se poblarán en Task 15.
        icon_set_tintable: false,
        icon_rows: ModelRc::default(),
        icon_set_labels: ModelRc::default(),
        // Picker de ícono por objeto (Task 14): cerrado por defecto.
        icon_picker_key: SharedString::default(),
        icon_picker_choices: ModelRc::default(),
        // Galería de sets de íconos: se rellena en la fase 2b de refresh_config_vm.
        icon_set_cards: ModelRc::default(),
    }
}

/// El `PreviewVm` actual a partir del último resultado guardado en el controlador. El
/// resultado vivo se entrega por `poll()` en el timer y se cachea en el ctrl; aquí lo
/// reconstruimos para pintarlo. (Mantener la última vista evita parpadeo entre ticks.)
/// Nombre legible de un lenguaje de código para el combobox de Configuración (no es texto i18n:
/// son nombres propios de lenguajes, iguales en todos los idiomas).
pub(crate) fn code_lang_label(lang: naygo_core::preview::CodeLang) -> &'static str {
    use naygo_core::preview::CodeLang;
    match lang {
        CodeLang::Xml => "XML",
        CodeLang::Json => "JSON",
        CodeLang::Html => "HTML",
        CodeLang::Css => "CSS",
        CodeLang::JavaScript => "JavaScript",
        CodeLang::C => "C",
        CodeLang::Cpp => "C++",
        CodeLang::Java => "Java",
        CodeLang::Python => "Python",
        CodeLang::Rust => "Rust",
        CodeLang::Sql => "SQL",
        CodeLang::Bash => "Bash",
        CodeLang::Markdown => "Markdown",
        CodeLang::Yaml => "YAML",
        CodeLang::Toml => "TOML",
        CodeLang::Ini => "INI",
    }
}

/// Parte pesada del `PreviewVm` (texto, imagen, mensaje y líneas resaltadas) derivada de la
/// última vista entregada. `PreviewVmCache` la arma una vez por revisión; los campos de estado
/// los completa `fill_preview_state`. `hl_lines` es SIEMPRE un modelo nuevo (aunque esté vacío):
/// su puntero identifica la base en `preview_vm_eq`.
pub(crate) fn preview_base_vm(c: &WorkspaceCtrl) -> PreviewVm {
    let empty_lines = || ModelRc::from(Rc::new(VecModel::<HlLineVm>::default()));
    match c.preview.last_view() {
        Some(preview::ViewCache::Text {
            text,
            truncated,
            bytes_read,
            highlighted,
            ..
        }) => {
            let text_info = if let Some(bytes_read) = bytes_read {
                c.config
                    .t("slint.preview.text_info")
                    .replace("{bytes}", &bytes_read.to_string())
                    .replace("{chars}", &text.chars().count().to_string())
                    .replace("{lines}", &text.lines().count().to_string())
            } else {
                String::new()
            };
            // Si el worker resaltó el texto, mapeamos cada línea/segmento al modelo de la UI; el
            // color (u8,u8,u8) de core se vuelve `slint::Color::from_rgb_u8`.
            let (is_hl, hl_lines): (bool, Vec<HlLineVm>) = match highlighted {
                Some(lines) => (
                    true,
                    lines
                        .iter()
                        .map(|l| {
                            let spans: Vec<HlSpanVm> = l
                                .spans
                                .iter()
                                .map(|s| HlSpanVm {
                                    text: SharedString::from(s.text.as_str()),
                                    color: slint::Color::from_rgb_u8(
                                        s.color.0, s.color.1, s.color.2,
                                    ),
                                })
                                .collect();
                            HlLineVm {
                                spans: ModelRc::from(Rc::new(VecModel::from(spans))),
                            }
                        })
                        .collect(),
                ),
                None => (false, Vec::new()),
            };
            PreviewVm {
                mode: 1,
                text: SharedString::from(text.as_str()),
                truncated: *truncated,
                text_info: SharedString::from(text_info.as_str()),
                highlighted: is_hl,
                hl_lines: ModelRc::from(Rc::new(VecModel::from(hl_lines))),
                ..PreviewVm::default()
            }
        }
        Some(preview::ViewCache::Image { image, .. }) => PreviewVm {
            mode: 2,
            image: image.clone(),
            hl_lines: empty_lines(),
            ..PreviewVm::default()
        },
        Some(preview::ViewCache::Message(m)) => PreviewVm {
            mode: 3,
            message: SharedString::from(m.as_str()),
            hl_lines: empty_lines(),
            ..PreviewVm::default()
        },
        None => PreviewVm {
            mode: 0,
            hl_lines: empty_lines(),
            ..PreviewVm::default()
        },
    }
}

/// Completa los campos baratos del `PreviewVm` (ruta, metadata y estado de carga/3D/animación)
/// sobre una base de `preview_base_vm`. `meta` es el modelo persistente de metadata.
pub(crate) fn fill_preview_state(
    vm: &mut PreviewVm,
    c: &WorkspaceCtrl,
    meta: ModelRc<MetaFieldVm>,
) {
    // Ruta del archivo enfocado (para "abrir con el programa del sistema"); usar `wanted`
    // primero evita que durante una carga larga se vea el path del archivo anterior.
    vm.path = c
        .preview
        .wanted
        .as_ref()
        .or(c.preview.loaded.as_ref())
        .map(|p| SharedString::from(p.to_string_lossy().as_ref()))
        .unwrap_or_default();
    // Metadata por tipo del archivo enfocado (compartida por todos los modos de vista).
    vm.meta = meta;
    vm.meta_loading = c.meta_loading();
    // Sin vista cargada no hay escena 3D que girar.
    let mesh_interactive = vm.mode != 0 && c.preview.mesh_interactive();
    vm.mesh_interactive = mesh_interactive;
    vm.mesh_busy = c.preview.busy() && mesh_interactive;
    let (mesh_color, mesh_surface) = c.preview.mesh_appearance_indices();
    vm.mesh_color = mesh_color;
    vm.mesh_surface = mesh_surface;
    vm.loading = c.preview.loading();
    vm.can_cancel = c.preview.can_cancel(std::time::Instant::now());
    vm.can_retry = c.preview.offers_retry();
    vm.can_force = c.preview.can_force_image();
    vm.can_use_naygo = c.preview.can_use_naygo();
    vm.extension_label = c.preview.extension_label().into();
    vm.animation_state = c.preview.animation_state();
}

pub(crate) fn to_row_data(r: bridge::PlainRow) -> RowData {
    let name = SharedString::from(r.name.as_str());
    // La celda de la columna Nombre repite el nombre: compartir el mismo `SharedString`
    // (contador de referencias) ahorra una asignación por fila.
    let cells: Vec<SharedString> = r
        .cells
        .iter()
        .map(|c| {
            if *c == r.name {
                name.clone()
            } else {
                SharedString::from(c.as_str())
            }
        })
        .collect();
    RowData {
        name,
        cells: ModelRc::from(Rc::new(VecModel::from(cells))),
        is_dir: r.is_dir,
        drop_folder: r.drop_folder.into(),
        selected: r.selected,
        focused: r.focused,
        cut: r.cut,
        highlight: r.highlight,
        compare_state: r.compare_state as i32,
        filter_match: r.filter_match,
        match_pre: SharedString::from(r.match_pre.as_str()),
        match_mid: SharedString::from(r.match_mid.as_str()),
        match_post: SharedString::from(r.match_post.as_str()),
        icon: r.icon,
        depth: r.depth as i32,
    }
}

pub(crate) fn to_column_vm(c: bridge::ColumnInfo) -> ColumnVm {
    ColumnVm {
        kind: c.kind,
        label: SharedString::from(c.label.as_str()),
        width: c.width,
        align_right: c.align_right,
        sort_dir: c.sort_dir,
        has_filter: c.has_filter,
        x: c.x,
    }
}

pub(crate) fn to_column_toggle_vm(c: bridge::ColumnToggle) -> ColumnToggleVm {
    ColumnToggleVm {
        kind: c.kind,
        label: SharedString::from(c.label.as_str()),
        visible: c.visible,
        fixed: c.fixed,
    }
}

pub(crate) fn to_op_dialog_vm(d: ops_ctrl::OpDialogVmData) -> OpDialogVm {
    OpDialogVm {
        kind: d.kind,
        del_count: d.del_count,
        del_permanent: d.del_permanent,
        del_preview: SharedString::from(d.del_preview.as_str()),
        conflict_name: SharedString::from(d.conflict_name.as_str()),
        op_kind: d.op_kind,
        conflict_from: SharedString::from(d.conflict_from.as_str()),
        conflict_to: SharedString::from(d.conflict_to.as_str()),
        existing_name: SharedString::from(d.existing_name.as_str()),
        existing_size: SharedString::from(d.existing_size.as_str()),
        existing_date: SharedString::from(d.existing_date.as_str()),
        existing_ext: SharedString::from(d.existing_ext.as_str()),
        existing_is_dir: d.existing_is_dir,
        incoming_name: SharedString::from(d.incoming_name.as_str()),
        incoming_size: SharedString::from(d.incoming_size.as_str()),
        incoming_date: SharedString::from(d.incoming_date.as_str()),
        incoming_ext: SharedString::from(d.incoming_ext.as_str()),
        incoming_is_dir: d.incoming_is_dir,
        conflict_advanced: d.conflict_advanced,
        name_title: SharedString::from(d.name_title.as_str()),
        name_value: SharedString::from(d.name_value.as_str()),
        name_valid: d.name_valid,
        name_taken: d.name_taken,
        name_select_len: d.name_select_len as i32,
        name_conflict_for: SharedString::from(d.name_conflict_for.as_str()),
        name_is_compress: d.name_is_compress,
        paste_name: SharedString::from(d.paste_name.as_str()),
        paste_is_image: d.paste_is_image,
        folder_name: SharedString::from(d.folder_name.as_str()),
        folder_more: d.folder_more,
        links_count: d.links.count,
        links_samples: d.links.samples.join("\n").into(),
        links_more: d.links.more,
        links_base_size: d.links.base_size.into(),
        links_uncreatable: d.links.uncreatable,
        links_content_state: d.links.content_state,
        links_content_size: d.links.content_size.into(),
        links_content_extra: d.links.content_extra.into(),
        links_content_refused: d.links.content_refused,
    }
}

/// «Archivo N de M» de la fila en curso. `template` es la cadena traducida con `{n}` y
/// `{total}`; N ya viene calculado (`ops_ctrl::file_position_n`). Vacío si la op no conoce su
/// total de archivos (p. ej. aún no llegó el primer progreso).
pub(crate) fn file_position_text(template: &str, n: i32, files_total: i32) -> String {
    if files_total <= 0 || n <= 0 {
        return String::new();
    }
    template
        .replace("{n}", &n.to_string())
        .replace("{total}", &files_total.to_string())
}

/// Plantillas traducidas de los datos de la fila en curso. Se arman una vez por refresco.
pub(crate) struct OpRowTexts {
    /// Con `{n}` y `{total}`.
    pub file_position: String,
    /// Con `{done}` y `{total}`.
    pub size: String,
    /// Con `{time}`.
    pub time_left: String,
    /// Con `{speed}`.
    pub peak: String,
    /// Con `{time}`.
    pub elapsed: String,
}

impl OpRowTexts {
    pub(crate) fn from_i18n(i18n: &naygo_core::i18n::I18n) -> Self {
        let t = |key: &str| i18n.t(key).to_string();
        Self {
            file_position: t("ops.file_position"),
            size: t("ops.size_progress"),
            time_left: t("ops.time_left"),
            peak: t("ops.peak_speed"),
            elapsed: t("ops.elapsed_time"),
        }
    }
}

/// Une los datos que se conocen con « · »; los vacíos no dejan separador suelto.
fn join_facts(facts: &[String]) -> SharedString {
    let known: Vec<&str> = facts
        .iter()
        .map(String::as_str)
        .filter(|fact| !fact.is_empty())
        .collect();
    known.join("  ·  ").into()
}

pub(crate) fn to_op_row_vm(r: ops_ctrl::OpRowData, texts: &OpRowTexts) -> OpRowVm {
    // Un dato que aún no se conoce no muestra su plantilla vacía («quedan »).
    let fill = |template: &str, mark: &str, value: &str| {
        if r.kind != 0 || value.is_empty() {
            String::new()
        } else {
            template.replace(mark, value)
        }
    };
    let (size_text, activity, detail, extra) = if r.kind == 0 {
        (
            fill(&texts.size, "{total}", &r.bytes_total).replace("{done}", &r.bytes_done),
            join_facts(&[r.speed.clone(), fill(&texts.time_left, "{time}", &r.eta)]),
            join_facts(&[
                file_position_text(&texts.file_position, r.file_position_n, r.files_total),
                r.skipped_note.clone(),
                r.current_folder.clone(),
            ]),
            join_facts(&[
                fill(&texts.peak, "{speed}", &r.speed_peak),
                fill(&texts.elapsed, "{time}", &r.elapsed),
            ]),
        )
    } else {
        Default::default()
    };
    OpRowVm {
        size_text: size_text.into(),
        activity,
        detail,
        extra,
        state_note: SharedString::from(r.state_note.as_str()),
        skip_id: r.skip_id,
        offers_skip: r.offers_skip,
        skipped_note: SharedString::from(r.skipped_note.as_str()),
        in_use_note: SharedString::from(r.in_use_note.as_str()),
        has_errors: r.has_errors,
        index: r.index,
        label: SharedString::from(r.label.as_str()),
        percent: r.percent,
        status: SharedString::from(r.status.as_str()),
        running: r.running,
        paused: r.paused,
        files_done: r.files_done,
        files_total: r.files_total,
        current_file: SharedString::from(r.current_file.as_str()),
        eta: SharedString::from(r.eta.as_str()),
        kind: r.kind,
        op_kind: r.op_kind,
        when: SharedString::from(r.when.as_str()),
        files_summary: SharedString::from(r.files_summary.as_str()),
        has_file_list: r.has_file_list,
        files_done_count: r.files_done_count,
        known_files: r.known_files,
        known_directories: r.known_directories,
        unknown_entries: r.unknown_entries,
    }
}

/// Textos traducidos con los que se reemplazan los códigos estables que core/platform dejan en el
/// detalle de un ítem fallido (ellos no conocen i18n). Se arma una vez por apertura del popup.
pub(crate) struct OpDetailTexts {
    pub trash_unconfirmed: String,
    pub trash_not_supported: String,
    /// Plantilla con `{original}` y `{restored}`.
    pub trash_restored_elsewhere: String,
    /// Plantilla con `{path}`.
    pub trash_restore_uncertain: String,
    /// Plantilla con `{reason}`.
    pub unreadable_folder: String,
    /// Plantilla con `{path}`.
    pub link_not_copied: String,
    /// Plantilla con `{path}` y `{reason}`.
    pub link_not_moved: String,
    /// Plantilla con `{path}` y `{reason}`.
    pub link_not_recreated: String,
    /// Plantilla con `{path}`.
    pub link_not_followed: String,
    /// Plantilla con `{path}`: el usuario eligió omitir los enlaces.
    pub link_skipped: String,
    /// Plantilla con `{reason}`.
    pub publish_failed: String,
    /// Plantilla con `{reason}`.
    pub identity_unknown: String,
    /// Plantilla con `{path}`.
    pub source_kept_cancelled: String,
    /// Plantilla con `{path}`.
    pub source_kept_incomplete: String,
    /// Plantilla con `{path}` y `{reason}`.
    pub source_kept_journal: String,
    /// Texto fijo: el hilo de trabajo de la op se detuvo sin informar resultado.
    pub worker_stopped: String,
    pub changed_since_operation: String,
    /// Plantilla con `{path}`: lo que había que tocar ya no existe.
    pub gone_since_operation: String,
    /// Plantilla con `{path}`: la ruta de llegada está ocupada y no se reemplazó.
    pub destination_occupied: String,
    /// Plantilla con `{path}`: la copia verificada no coincide con el original.
    pub verify_mismatch: String,
    /// Plantilla con `{path}`: la copia dudosa reemplazó al destino.
    pub verify_mismatch_replaced: String,
    /// Plantilla con `{reason}`: no se pudo releer para verificar.
    pub verify_unreadable: String,
    /// Plantilla con `{path}` y `{reason}`: la copia dudosa no se pudo borrar.
    pub verify_discard_failed: String,
    /// Plantilla con `{path}` y `{reason}`: el archivo apartado no recuperó su nombre.
    pub displaced_not_restored: String,
    /// Texto fijo: el usuario pulsó «Saltar» mientras se copiaba.
    pub skipped_by_user: String,
    /// Los que nombran a los programas que tienen el archivo.
    pub in_use: ops_ctrl::InUseTexts,
    /// Antecede a un motivo: la carpeta nueva ya está en el destino.
    pub tree_published: String,
    /// Motivos que el motor y la Papelera escriben en español: `(como lo escriben, traducido)`.
    pub reasons: Vec<(String, String)>,
}

/// Claves de los motivos de fallo que se guardan como texto en español. Su valor en `es.json` es,
/// letra por letra, el texto que escriben `core::ops` y `platform::trash`: así se reconocen también
/// los de registros anteriores. Lo que sigue al motivo (`: detalle`) se conserva.
pub(crate) const REASON_KEYS: [&str; 26] = [
    "ops.reason.source_not_removed",
    "ops.reason.dir_source_kept",
    "ops.reason.attributes",
    "ops.reason.rename_existing",
    "ops.reason.folder_permissions",
    "ops.reason.source_recheck",
    "ops.reason.source_changed",
    "ops.reason.source_kept",
    "ops.reason.source_folder_kept",
    "ops.reason.exists",
    "ops.reason.appeared",
    "ops.reason.destination_link",
    "ops.reason.not_folder",
    "ops.reason.replace_overlap",
    "ops.reason.replace_busy",
    "ops.reason.replace_backup",
    "ops.reason.replace_staging",
    "ops.reason.replace_set_aside",
    "ops.reason.replace_publish",
    "ops.reason.trash_still_there",
    "ops.reason.trash_duplicate",
    "ops.reason.trash_result",
    "ops.reason.trash_occupied",
    "ops.reason.trash_gone",
    "ops.reason.trash_not_returned",
    "ops.reason.trash_not_restored",
];

fn reason_texts(config: &crate::config_ctrl::ConfigCtrl) -> Vec<(String, String)> {
    use naygo_core::i18n::{I18n, LangId};
    static WRITTEN: std::sync::LazyLock<I18n> =
        std::sync::LazyLock::new(|| I18n::embedded(&LangId::new("es")));
    REASON_KEYS
        .iter()
        .map(|key| (WRITTEN.t(key).to_string(), config.t(key)))
        .collect()
}

impl OpDetailTexts {
    pub(crate) fn from_config(config: &crate::config_ctrl::ConfigCtrl) -> Self {
        Self {
            trash_unconfirmed: config.t("ops.trash_unconfirmed"),
            trash_not_supported: config.t("ops.err.trash_not_supported"),
            trash_restored_elsewhere: config.t("ops.err.trash_restored_elsewhere"),
            trash_restore_uncertain: config.t("ops.err.trash_restore_uncertain"),
            unreadable_folder: config.t("ops.failed.unreadable_folder"),
            link_not_copied: config.t("ops.failed.link_not_copied"),
            link_not_moved: config.t("ops.failed.link_not_moved"),
            link_not_recreated: config.t("ops.failed.link_not_recreated"),
            link_not_followed: config.t("ops.failed.link_not_followed"),
            link_skipped: config.t("ops.skipped.link"),
            publish_failed: config.t("ops.failed.publish"),
            identity_unknown: config.t("ops.failed.identity_unknown"),
            source_kept_cancelled: config.t("ops.failed.source_kept_cancelled"),
            source_kept_incomplete: config.t("ops.failed.source_kept_incomplete"),
            source_kept_journal: config.t("ops.failed.source_kept_journal"),
            worker_stopped: config.t("ops.failed.worker_stopped"),
            changed_since_operation: config.t("ops.skipped.changed"),
            gone_since_operation: config.t("ops.skipped.gone"),
            destination_occupied: config.t("ops.failed.occupied"),
            verify_mismatch: config.t("ops.failed.verify_mismatch"),
            verify_mismatch_replaced: config.t("ops.failed.verify_mismatch_replaced"),
            verify_unreadable: config.t("ops.failed.verify_unreadable"),
            verify_discard_failed: config.t("ops.failed.verify_discard_failed"),
            displaced_not_restored: config.t("ops.failed.displaced_not_restored"),
            skipped_by_user: config.t("ops.skipped.by_user"),
            in_use: ops_ctrl::InUseTexts::from_i18n(&config.i18n),
            tree_published: config.t("ops.reason.tree_published"),
            reasons: reason_texts(config),
        }
    }

    /// Detalle listo para mostrar: traduce los códigos estables conocidos y deja pasar el resto
    /// (texto del sistema operativo) tal cual.
    pub(crate) fn localize(&self, detail: &str) -> String {
        use naygo_platform::trash::{
            parse_restore_uncertain, parse_restored_elsewhere, TRASH_NOT_SUPPORTED,
            TRASH_UNCONFIRMED_IDENTITY,
        };
        if detail == TRASH_UNCONFIRMED_IDENTITY {
            return self.trash_unconfirmed.clone();
        }
        if detail == TRASH_NOT_SUPPORTED {
            return self.trash_not_supported.clone();
        }
        if detail == naygo_core::ops::WORKER_STOPPED_FAILURE {
            return self.worker_stopped.clone();
        }
        if detail == naygo_core::ops::SKIPPED_BY_USER {
            return self.skipped_by_user.clone();
        }
        if let Some(original) = parse_restore_uncertain(detail) {
            return self.trash_restore_uncertain.replace("{path}", original);
        }
        if let Some((original, restored)) = parse_restored_elsewhere(detail) {
            return self
                .trash_restored_elsewhere
                .replace("{original}", original)
                .replace("{restored}", restored);
        }
        use naygo_core::ops::OpFailure;
        match naygo_core::ops::parse_failure(detail) {
            Some(OpFailure::UnreadableFolder { reason }) => {
                self.unreadable_folder.replace("{reason}", reason)
            }
            Some(OpFailure::LinkNotCopied { path }) => self.link_not_copied.replace("{path}", path),
            Some(OpFailure::LinkNotMoved { path, reason }) => self
                .link_not_moved
                .replace("{path}", path)
                .replace("{reason}", reason),
            Some(OpFailure::LinkNotRecreated { path, reason }) => {
                naygo_core::i18n::fill_placeholders(
                    &self.link_not_recreated,
                    &[("path", path), ("reason", reason)],
                )
            }
            Some(OpFailure::LinkNotFollowed { path }) => {
                self.link_not_followed.replace("{path}", path)
            }
            Some(OpFailure::LinkSkipped { path }) => self.link_skipped.replace("{path}", path),
            Some(OpFailure::PublishFailed { reason }) => {
                self.publish_failed.replace("{reason}", reason)
            }
            Some(OpFailure::IdentityUnknown { reason }) => {
                self.identity_unknown.replace("{reason}", reason)
            }
            Some(OpFailure::SourceKeptCancelled { path }) => {
                self.source_kept_cancelled.replace("{path}", path)
            }
            Some(OpFailure::SourceKeptIncomplete { path }) => {
                self.source_kept_incomplete.replace("{path}", path)
            }
            Some(OpFailure::SourceKeptJournal { path, reason }) => self
                .source_kept_journal
                .replace("{path}", path)
                .replace("{reason}", reason),
            Some(OpFailure::ChangedSinceOperation { path }) => {
                self.changed_since_operation.replace("{path}", path)
            }
            Some(OpFailure::GoneSinceOperation { path }) => {
                self.gone_since_operation.replace("{path}", path)
            }
            Some(OpFailure::VerifyMismatch { path }) => {
                self.verify_mismatch.replace("{path}", path)
            }
            Some(OpFailure::VerifyMismatchReplaced { path }) => {
                self.verify_mismatch_replaced.replace("{path}", path)
            }
            Some(OpFailure::VerifyUnreadable { reason }) => {
                self.verify_unreadable.replace("{reason}", reason)
            }
            Some(OpFailure::VerifyDiscardFailed { path, reason }) => {
                naygo_core::i18n::fill_placeholders(
                    &self.verify_discard_failed,
                    &[("path", path), ("reason", reason)],
                )
            }
            Some(OpFailure::DisplacedNotRestored { path, reason }) => {
                naygo_core::i18n::fill_placeholders(
                    &self.displaced_not_restored,
                    // El motivo puede ser otro fallo con código.
                    &[("path", path), ("reason", &self.localize(reason))],
                )
            }
            Some(OpFailure::DestinationOccupied { path }) => {
                self.destination_occupied.replace("{path}", path)
            }
            None => self.localize_reason(detail),
        }
    }

    /// Traduce un motivo escrito en español por Naygo; un texto de Windows queda igual.
    fn localize_reason(&self, detail: &str) -> String {
        // «árbol publicado; » antecede a otro motivo.
        if let Some(rest) = detail.strip_prefix("árbol publicado; ") {
            return format!("{}. {}", self.tree_published, self.localize_reason(rest));
        }
        self.reasons
            .iter()
            .find_map(|(written, translated)| {
                let rest = detail.strip_prefix(written.as_str())?;
                (rest.is_empty() || rest.starts_with(':')).then(|| format!("{translated}{rest}"))
            })
            .unwrap_or_else(|| detail.to_string())
    }
}

pub(crate) fn to_op_file_vm(e: ops_ctrl::OpFileEntry, texts: &OpDetailTexts) -> OpFileVm {
    let detail = texts
        .in_use
        .explain(texts.localize(&e.detail), &e.detail, &e.users);
    OpFileVm {
        name: SharedString::from(e.name.as_str()),
        rel_path: SharedString::from(e.rel_path.as_str()),
        size: SharedString::from(e.size.as_str()),
        status: e.status,
        detail: SharedString::from(detail.as_str()),
    }
}

pub(crate) fn to_op_file_context_vm(c: ops_ctrl::OpFileContext) -> OpFileContextVm {
    OpFileContextVm {
        kind: c.kind,
        origin: SharedString::from(c.origin.as_str()),
        dest: SharedString::from(c.dest.as_str()),
        total_files: c.total_files,
        done: c.done,
        skipped: c.skipped,
        failed: c.failed,
        total_size: SharedString::from(c.total_size.as_str()),
    }
}

/// Categoría de comando de la paleta → el `int` que espera `PaletteItemVm.category`
/// (0=Acción 1=Archivo 2=Reciente 3=Favorito 4=Tema 5=Config). Espeja `CommandCategory`.
pub(crate) fn palette_category_to_int(c: naygo_core::palette::CommandCategory) -> i32 {
    use naygo_core::palette::CommandCategory as Cat;
    match c {
        Cat::Action => 0,
        Cat::File => 1,
        Cat::Recent => 2,
        Cat::Favorite => 3,
        Cat::Theme => 4,
        Cat::Config => 5,
    }
}

/// Mapea los resultados de `filter_and_rank` a la vista: un `PaletteItemVm` por match (con el
/// label partido en segmentos resaltados/normales según `hit_positions`) y, en paralelo, el
/// índice del COMANDO que cada fila ejecuta (para que `on_palette_run(result_idx)` sepa qué
/// comando correr). Devuelve `(items, cmd_indices)` con la misma longitud y orden.
pub(crate) fn palette_items_from_matches(
    commands: &[naygo_core::palette::Command],
    matches: &[naygo_core::palette::CommandMatch],
) -> (Vec<PaletteItemVm>, Vec<usize>) {
    let mut items: Vec<PaletteItemVm> = Vec::with_capacity(matches.len());
    let mut cmd_indices: Vec<usize> = Vec::with_capacity(matches.len());
    for m in matches {
        let Some(cmd) = commands.get(m.index) else {
            continue;
        };
        // Partir el label en runs contiguos: cada char se marca como hit si su índice está en
        // `hit_positions`. Acumulamos en spans alternando el flag `hit`.
        let chars: Vec<char> = cmd.label.chars().collect();
        let hit_set: std::collections::HashSet<usize> = m.hit_positions.iter().copied().collect();
        let mut spans: Vec<PaletteSpanVm> = Vec::new();
        let mut cur = String::new();
        let mut cur_hit: Option<bool> = None;
        for (i, ch) in chars.iter().enumerate() {
            let is_hit = hit_set.contains(&i);
            match cur_hit {
                Some(h) if h == is_hit => cur.push(*ch),
                Some(h) => {
                    spans.push(PaletteSpanVm {
                        text: SharedString::from(cur.as_str()),
                        hit: h,
                    });
                    cur.clear();
                    cur.push(*ch);
                    cur_hit = Some(is_hit);
                }
                None => {
                    cur.push(*ch);
                    cur_hit = Some(is_hit);
                }
            }
        }
        if let Some(h) = cur_hit {
            spans.push(PaletteSpanVm {
                text: SharedString::from(cur.as_str()),
                hit: h,
            });
        }
        items.push(PaletteItemVm {
            label: SharedString::from(cmd.label.as_str()),
            spans: ModelRc::from(Rc::new(VecModel::from(spans))),
            category: palette_category_to_int(cmd.category),
            shortcut: SharedString::from(cmd.shortcut.as_str()),
        });
        cmd_indices.push(m.index);
    }
    (items, cmd_indices)
}

pub(crate) fn to_nav_row(r: bridge::NavRow) -> NavRow {
    NavRow {
        label: SharedString::from(r.label.as_str()),
        path: SharedString::from(r.path.as_str()),
        icon: r.icon,
    }
}

/// Vuelca la tira de unidades a la toolbar actualizando el modelo en su lugar: recrearlo
/// destruiría el botón bajo el mouse y con él su tooltip.
pub(crate) fn publish_drives(ui: &AppWindow, ctrl: &RefCell<WorkspaceCtrl>) {
    let rows = ctrl.borrow_mut().drive_strip();
    let current = ui.get_drives();
    match current.as_any().downcast_ref::<VecModel<DriveRow>>() {
        Some(model) => crate::persistent_models::update_rows(model, rows),
        None => ui.set_drives(ModelRc::new(VecModel::from(rows))),
    }
}

pub(crate) fn to_hist_row(r: bridge::HistRow) -> HistRow {
    HistRow {
        id: r.id as i32,
        label: SharedString::from(r.label.as_str()),
        when: SharedString::from(r.when.as_str()),
        count: r.count,
        undoable: r.undoable,
        undone: r.undone,
        reason: SharedString::from(r.reason.as_str()),
        status: SharedString::from(r.status.as_str()),
    }
}

/// Convierte una ruta de la pila de navegación en una entrada del menú ▾ de historial: `name` es
/// el nombre de la carpeta (o la ruta completa si es raíz, p. ej. "C:\") y `path` la ruta completa
/// atenuada. Lo consumen los menús de Atrás/Adelante de la toolbar.
pub(crate) fn path_to_history_item(p: &std::path::Path) -> HistoryItemVm {
    let display = p.display().to_string();
    let name = p
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| display.clone());
    HistoryItemVm {
        name: SharedString::from(name),
        path: SharedString::from(display),
    }
}

pub(crate) fn to_tree_row(r: bridge::TreeRow) -> TreeRow {
    TreeRow {
        depth: r.depth,
        name: SharedString::from(r.name.as_str()),
        path: SharedString::from(r.path.as_str()),
        expanded: r.expanded,
        has_children: r.has_children,
        is_drive: r.is_drive,
        active: r.active,
        loading: r.loading,
        error: r.error,
        disk_percent: r.disk_percent,
        disk_detail: SharedString::from(r.disk_detail.as_str()),
        special_icon: SharedString::from(r.special_icon.as_str()),
        icon: r.icon,
    }
}

pub(crate) fn to_fav_tree_row(r: bridge::FavTreeRow) -> FavTreeRow {
    FavTreeRow {
        depth: r.depth,
        is_group: r.is_group,
        name: SharedString::from(r.name.as_str()),
        path: SharedString::from(r.path.as_str()),
        path_hint: SharedString::from(r.path_hint.as_str()),
        group_id: SharedString::from(r.group_id.as_str()),
        name_path: SharedString::from(r.name_path.as_str()),
        expanded: r.expanded,
        has_children: r.has_children,
        icon: r.icon,
    }
}

pub(crate) fn to_inspector_vm(i: bridge::InspectorInfo) -> InspectorVm {
    InspectorVm {
        present: i.present,
        name: SharedString::from(i.name.as_str()),
        kind: SharedString::from(i.kind.as_str()),
        path: SharedString::from(i.path.as_str()),
        size: SharedString::from(i.size.as_str()),
        modified: SharedString::from(i.modified.as_str()),
        created: SharedString::from(i.created.as_str()),
        is_dir: i.is_dir,
        size_calc: SharedString::from(i.size_calc.as_str()),
        // La metadata por tipo (dimensiones, versión) se puebla en `sync_rows` leyendo del worker
        // (ahí está el ctrl con la traducción i18n); aquí van los valores por defecto.
        meta: ModelRc::default(),
        meta_loading: false,
        has_provenance: false,
    }
}

/// Campos de metadata del archivo enfocado, traduciendo cada clave i18n de etiqueta con
/// `config.t`. Los pares vienen del worker como (clave_i18n, valor_formateado).
pub(crate) fn meta_fields(c: &WorkspaceCtrl) -> Vec<MetaFieldVm> {
    c.meta_fields()
        .iter()
        .map(|(label_key, value)| MetaFieldVm {
            label: SharedString::from(c.config.t(label_key)),
            value: SharedString::from(value.as_str()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use naygo_core::palette::{Command, CommandCategory, CommandMatch, CommandPayload};
    use std::path::PathBuf;

    #[test]
    fn crumbs_model_reutiliza_los_anchos_si_la_ruta_no_cambio() {
        use slint::Model;
        let measured = ModelRc::from(Rc::new(VecModel::from(vec![
            CrumbSeg {
                label: "C:".into(),
                path: "C:\\".into(),
                root: true,
                width: 41.0,
            },
            CrumbSeg {
                label: "Datos".into(),
                path: "C:\\Datos".into(),
                root: false,
                width: 52.0,
            },
        ])));
        let previous = (SharedString::from("C:\\Datos"), measured.clone());
        let fresh = || {
            vec![
                crumb_seg(("C:".into(), "C:\\".into(), true)),
                crumb_seg(("Datos".into(), "C:\\Datos".into(), false)),
            ]
        };
        // Misma ruta (p. ej. un resize): el mismo modelo, con los anchos medidos intactos.
        let kept = crumbs_model(Some(&previous), "C:\\Datos", fresh);
        let widths: Vec<f32> = kept.iter().map(|s| s.width).collect();
        assert_eq!(widths, vec![41.0, 52.0]);
        // Otra ruta: modelo nuevo, sin medir.
        let rebuilt = crumbs_model(Some(&previous), "C:\\Otra", fresh);
        assert!(rebuilt.iter().all(|s| s.width == 0.0));
        // Panel nuevo (sin modelo previo): también sin medir.
        let new_pane = crumbs_model(None, "C:\\Datos", fresh);
        assert!(new_pane.iter().all(|s| s.width == 0.0));
    }

    fn detail_texts() -> OpDetailTexts {
        OpDetailTexts {
            trash_unconfirmed: "T-UNCONFIRMED".into(),
            trash_not_supported: "T-UNSUPPORTED".into(),
            trash_restored_elsewhere: "T-ELSEWHERE {original} -> {restored}".into(),
            trash_restore_uncertain: "T-UNCERTAIN {path}".into(),
            unreadable_folder: "T-UNREADABLE {reason}".into(),
            link_not_copied: "T-LINK {path}".into(),
            link_not_moved: "T-LINKMOVE {path} {reason}".into(),
            link_not_recreated: "T-LINKNEW {path} {reason}".into(),
            link_not_followed: "T-LINKFOLLOW {path}".into(),
            link_skipped: "T-LINKSKIP {path}".into(),
            publish_failed: "T-PUBLISH {reason}".into(),
            identity_unknown: "T-IDENTITY {reason}".into(),
            source_kept_cancelled: "T-KEPT-CANCEL {path}".into(),
            source_kept_incomplete: "T-KEPT-INCOMPLETE {path}".into(),
            source_kept_journal: "T-KEPT-JOURNAL {path} {reason}".into(),
            worker_stopped: "T-WORKER-STOPPED".into(),
            changed_since_operation: "T-CHANGED {path}".into(),
            gone_since_operation: "T-GONE {path}".into(),
            destination_occupied: "T-OCCUPIED {path}".into(),
            verify_mismatch: "T-VERIFY {path}".into(),
            verify_mismatch_replaced: "T-VERIFY-REPL {path}".into(),
            verify_unreadable: "T-VERIFY-IO {reason}".into(),
            verify_discard_failed: "T-VERIFY-LEFT {path} {reason}".into(),
            displaced_not_restored: "T-DISPLACED {path} {reason}".into(),
            skipped_by_user: "T-USER-SKIP".into(),
            in_use: ops_ctrl::InUseTexts::from_i18n(&naygo_core::i18n::I18n::embedded(
                &naygo_core::i18n::LangId::new("es"),
            )),
            tree_published: "T-TREE".into(),
            reasons: Vec::new(),
        }
    }

    fn entry_with_detail(detail: &str) -> ops_ctrl::OpFileEntry {
        ops_ctrl::OpFileEntry {
            name: "file".into(),
            rel_path: "file".into(),
            size: String::new(),
            status: 2,
            detail: detail.into(),
            users: Vec::new(),
        }
    }

    #[test]
    fn stable_failure_codes_are_translated_in_operation_details() {
        let texts = detail_texts();
        let detail_of = |detail: &str| {
            to_op_file_vm(entry_with_detail(detail), &texts)
                .detail
                .to_string()
        };
        assert_eq!(
            detail_of(naygo_platform::trash::TRASH_UNCONFIRMED_IDENTITY),
            "T-UNCONFIRMED"
        );
        assert_eq!(
            detail_of(naygo_platform::trash::TRASH_NOT_SUPPORTED),
            "T-UNSUPPORTED"
        );
        let elsewhere = format!(
            "{}\u{1f}C:\\a\\x.txt\u{1f}C:\\a\\x (2).txt",
            naygo_platform::trash::TRASH_RESTORED_ELSEWHERE
        );
        let uncertain = format!(
            "{}\u{1f}C:\\a\\x.txt",
            naygo_platform::trash::TRASH_RESTORE_UNCERTAIN
        );
        assert_eq!(detail_of(&uncertain), "T-UNCERTAIN C:\\a\\x.txt");
        assert_eq!(
            detail_of(&elsewhere),
            "T-ELSEWHERE C:\\a\\x.txt -> C:\\a\\x (2).txt"
        );
        let unreadable = format!(
            "{}\u{1f}access denied",
            naygo_core::ops::UNREADABLE_FOLDER_FAILURE
        );
        assert_eq!(detail_of(&unreadable), "T-UNREADABLE access denied");
        let link = std::path::Path::new("C:\\e");
        assert_eq!(
            [
                detail_of(&naygo_core::ops::link_not_recreated_failure(
                    link,
                    "sin permiso"
                )),
                detail_of(&naygo_core::ops::link_not_followed_failure(link)),
                detail_of(&naygo_core::ops::link_skipped_reason(link)),
            ],
            [
                "T-LINKNEW C:\\e sin permiso",
                "T-LINKFOLLOW C:\\e",
                "T-LINKSKIP C:\\e"
            ]
        );
        assert_eq!(
            detail_of(&naygo_core::ops::link_not_copied_failure(
                std::path::Path::new("l")
            )),
            "T-LINK l"
        );
        assert_eq!(
            detail_of(&naygo_core::ops::link_not_moved_failure(
                std::path::Path::new("l"),
                "otro volumen"
            )),
            "T-LINKMOVE l otro volumen"
        );
        assert_eq!(
            detail_of(&naygo_core::ops::publish_failed_failure("denied")),
            "T-PUBLISH denied"
        );
        assert_eq!(
            detail_of(&naygo_core::ops::identity_unknown_failure("io")),
            "T-IDENTITY io"
        );
        // Un motivo que también lleva código se traduce completo.
        assert_eq!(
            detail_of(&naygo_core::ops::displaced_not_restored_failure(
                std::path::Path::new("a (2)"),
                &naygo_core::ops::destination_occupied_failure(std::path::Path::new("a")),
            )),
            "T-DISPLACED a (2) T-OCCUPIED a"
        );
        assert_eq!(
            detail_of(naygo_core::ops::WORKER_STOPPED_FAILURE),
            "T-WORKER-STOPPED"
        );
        let kept = std::path::Path::new("C:\\o\\a.txt");
        assert_eq!(
            detail_of(&naygo_core::ops::source_kept_cancelled_failure(kept)),
            "T-KEPT-CANCEL C:\\o\\a.txt"
        );
        assert_eq!(
            detail_of(&naygo_core::ops::source_kept_incomplete_failure(kept)),
            "T-KEPT-INCOMPLETE C:\\o\\a.txt"
        );
        assert_eq!(
            detail_of(&naygo_core::ops::source_kept_journal_failure(
                kept,
                "disco lleno"
            )),
            "T-KEPT-JOURNAL C:\\o\\a.txt disco lleno"
        );
        assert_eq!(
            detail_of(&naygo_core::ops::gone_since_operation_failure(kept)),
            "T-GONE C:\\o\\a.txt"
        );
        assert_eq!(
            detail_of(&naygo_core::ops::destination_occupied_failure(kept)),
            "T-OCCUPIED C:\\o\\a.txt"
        );
        assert_eq!(
            detail_of(&naygo_core::ops::verify_mismatch_failure(kept)),
            "T-VERIFY C:\\o\\a.txt"
        );
        assert_eq!(
            detail_of(&naygo_core::ops::verify_mismatch_replaced_failure(kept)),
            "T-VERIFY-REPL C:\\o\\a.txt"
        );
        assert_eq!(
            detail_of(&naygo_core::ops::verify_unreadable_failure("io")),
            "T-VERIFY-IO io"
        );
        assert_eq!(
            detail_of(&naygo_core::ops::verify_discard_failed_failure(
                kept, "en uso"
            )),
            "T-VERIFY-LEFT C:\\o\\a.txt en uso"
        );
        // Un texto previo sin código (journal viejo) se muestra sin cambios.
        assert_eq!(
            detail_of("enlace no copiado: C:\\l"),
            "enlace no copiado: C:\\l"
        );
        // Un detalle ordinario (texto del sistema) pasa sin cambios.
        assert_eq!(detail_of("access denied"), "access denied");
    }

    #[test]
    fn operation_detail_texts_use_existing_i18n_keys() {
        // Las cuatro claves existen en el catálogo: si faltara una, `t` devolvería la clave.
        let dir = tempfile::tempdir().unwrap();
        let config = crate::config_ctrl::ConfigCtrl::new(dir.path().to_path_buf());
        let texts = OpDetailTexts::from_config(&config);
        for (key, text) in [
            ("ops.trash_unconfirmed", &texts.trash_unconfirmed),
            ("ops.err.trash_not_supported", &texts.trash_not_supported),
            (
                "ops.err.trash_restored_elsewhere",
                &texts.trash_restored_elsewhere,
            ),
            (
                "ops.err.trash_restore_uncertain",
                &texts.trash_restore_uncertain,
            ),
            ("ops.failed.unreadable_folder", &texts.unreadable_folder),
            ("ops.failed.link_not_copied", &texts.link_not_copied),
            ("ops.failed.link_not_recreated", &texts.link_not_recreated),
            ("ops.failed.link_not_followed", &texts.link_not_followed),
            ("ops.skipped.link", &texts.link_skipped),
            ("ops.failed.link_not_moved", &texts.link_not_moved),
            ("ops.failed.publish", &texts.publish_failed),
            ("ops.failed.identity_unknown", &texts.identity_unknown),
            (
                "ops.failed.source_kept_cancelled",
                &texts.source_kept_cancelled,
            ),
            (
                "ops.failed.source_kept_incomplete",
                &texts.source_kept_incomplete,
            ),
            ("ops.failed.source_kept_journal", &texts.source_kept_journal),
            ("ops.failed.worker_stopped", &texts.worker_stopped),
            ("ops.skipped.changed", &texts.changed_since_operation),
            ("ops.skipped.gone", &texts.gone_since_operation),
            ("ops.failed.occupied", &texts.destination_occupied),
            ("ops.failed.verify_mismatch", &texts.verify_mismatch),
            (
                "ops.failed.verify_mismatch_replaced",
                &texts.verify_mismatch_replaced,
            ),
            ("ops.failed.verify_unreadable", &texts.verify_unreadable),
            (
                "ops.failed.verify_discard_failed",
                &texts.verify_discard_failed,
            ),
            (
                "ops.failed.displaced_not_restored",
                &texts.displaced_not_restored,
            ),
            ("ops.skipped.by_user", &texts.skipped_by_user),
        ] {
            assert_ne!(text, key, "falta la clave {key}");
        }
    }

    /// Los motivos se reconocen por su texto: si alguien cambia uno en el motor, esto avisa.
    #[test]
    fn los_motivos_en_espanol_siguen_escritos_igual_donde_nacen() {
        use naygo_core::i18n::{I18n, LangId};
        // El código parte los textos largos con `\\` al final de línea.
        let sources = [
            include_str!("../../core/src/ops/engine.rs"),
            include_str!("../../core/src/ops/mod.rs"),
            include_str!("../../platform/src/trash.rs"),
        ]
        .map(|source| {
            let lines = source.lines().map(str::trim).collect::<Vec<_>>();
            lines.join("\n").replace("\\\n", "")
        });
        let es = I18n::embedded(&LangId::new("es"));
        for key in REASON_KEYS {
            let written = es.t(key);
            assert_ne!(written, key, "falta la clave {key}");
            assert!(
                sources.iter().any(|source| source.contains(written)),
                "{key}: nadie escribe «{written}»"
            );
        }
    }

    #[test]
    fn los_motivos_del_motor_se_traducen_y_conservan_el_detalle() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::config_ctrl::ConfigCtrl::new(dir.path().to_path_buf());
        config.set_language(naygo_core::i18n::LangId::new("en"));
        let texts = OpDetailTexts::from_config(&config);
        assert_eq!(
            texts.localize("copiado pero no se borró el origen: os error 5"),
            "copied, but the original was not deleted: os error 5"
        );
        assert_eq!(
            texts.localize("árbol publicado; no se retiró el origen: os error 5"),
            "The new folder is already at the destination. the original was not removed: os error 5"
        );
        assert_eq!(
            texts.localize("el destino ya existe"),
            "the destination already exists"
        );
        // Lo que no escribió Naygo queda igual.
        assert_eq!(texts.localize("Access is denied."), "Access is denied.");
    }

    #[test]
    fn palette_accessible_label_reuses_visible_text_without_exposing_payload_path() {
        let commands = [Command {
            label: "Informe.pdf".to_string(),
            category: CommandCategory::Recent,
            shortcut: String::new(),
            payload: CommandPayload::Navigate(PathBuf::from("C:/datos/privado/Informe.pdf")),
        }];
        let matches = [CommandMatch {
            index: 0,
            score: 1,
            hit_positions: vec![0, 1],
        }];

        let (rows, indices) = palette_items_from_matches(&commands, &matches);

        assert_eq!(indices, vec![0]);
        assert_eq!(rows[0].label.as_str(), "Informe.pdf");
        assert_eq!(rows[0].shortcut.as_str(), "");
    }

    #[test]
    fn posicion_de_archivo_cuenta_el_actual_y_no_pasa_del_total() {
        let tpl = "Archivo {n} de {total}";
        assert_eq!(file_position_text(tpl, 38, 120), "Archivo 38 de 120");
        assert_eq!(file_position_text(tpl, 120, 120), "Archivo 120 de 120");
        assert_eq!(file_position_text(tpl, 0, 0), "");
    }

    /// Los datos que aún no se conocen no dejan plantillas a medias ni separadores sueltos.
    #[test]
    fn la_fila_en_curso_arma_solo_los_datos_conocidos() {
        let texts = OpRowTexts::from_i18n(&naygo_core::i18n::I18n::embedded(
            &naygo_core::i18n::LangId::new("es"),
        ));
        let known = ops_ctrl::OpRowData {
            files_total: 120,
            file_position_n: 38,
            bytes_done: "8,2 GB".into(),
            bytes_total: "19,5 GB".into(),
            speed: "123 MB/s".into(),
            speed_peak: "126 MB/s".into(),
            eta: "01:34".into(),
            elapsed: "01:48".into(),
            current_folder: "fotos".into(),
            ..Default::default()
        };
        let row = to_op_row_vm(known.clone(), &texts);
        assert_eq!(row.size_text, "8,2 GB de 19,5 GB");
        assert_eq!(row.activity, "123 MB/s  ·  quedan 01:34");
        assert_eq!(row.detail, "Archivo 38 de 120  ·  fotos");
        assert_eq!(row.extra, "pico 126 MB/s  ·  lleva 01:48");

        let unknown = to_op_row_vm(
            ops_ctrl::OpRowData {
                bytes_done: "0 B".into(),
                ..Default::default()
            },
            &texts,
        );
        for text in [
            &unknown.size_text,
            &unknown.activity,
            &unknown.detail,
            &unknown.extra,
        ] {
            assert_eq!(text, "");
        }
        // En el historial no van datos de la fila en curso.
        let history = to_op_row_vm(ops_ctrl::OpRowData { kind: 2, ..known }, &texts);
        assert_eq!(history.size_text, "");
        assert_eq!(history.detail, "");
    }
}
