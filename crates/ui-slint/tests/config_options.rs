// Naygo — ninguna opción de Configuración se puede perder: recorre a clics cada sección de la ventana
// real (en memoria) y compara las acciones que se disparan con la lista de abajo.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use naygo_ui_gen::*;
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, ModelRc, PhysicalSize, Rgb8Pixel, SharedString, VecModel,
};
use std::{cell::RefCell, collections::BTreeSet, path::PathBuf, rc::Rc};

#[path = "../src/config_filter.rs"]
mod config_filter;

/// Cada acción de la ventana y la sección (`cat`) donde está su control.
const OPTIONS: &[(i32, &str)] = &[
    // General
    (0, "set-show-parent"),
    (0, "set-size-no-subdirs"),
    (0, "set-new-items-at-end"),
    (0, "set-home-dir"),
    (0, "browse-home"),
    (0, "set-tray-enabled"),
    (0, "set-close-to-tray"),
    (0, "save-default-table"),
    (0, "clear-default-table"),
    (0, "set-icon-only"),
    (0, "set-bar-position"),
    (0, "set-show-drive-usage"),
    (0, "set-drive-low"),
    (0, "set-window-title-mode"),
    (0, "set-autostart"),
    (0, "set-autostart-minimized"),
    (0, "set-language"),
    (0, "restore-section"),
    // Operaciones
    (1, "set-ops-mode"),
    (1, "set-verify-after-copy"),
    (1, "set-confirm-trash"),
    (1, "set-confirm-drop-between-panes"),
    (1, "set-confirm-external-drops"),
    (1, "set-skip-external-drop-confirmation-session"),
    (1, "set-ops-display"),
    (1, "set-show-op-summary"),
    (1, "set-auto-hide-operations"),
    (1, "set-animations-enabled"),
    (1, "restore-section"),
    // Pegado
    (2, "set-paste-confirm"),
    (2, "set-paste-text-name"),
    (2, "set-paste-text-ext"),
    (2, "set-paste-image-name"),
    (2, "set-paste-image-fmt"),
    (2, "set-paste-jpg-quality"),
    (2, "restore-section"),
    // Apariencia
    (3, "set-theme"),
    (3, "theme-customize"),
    (3, "theme-edit"),
    (3, "theme-delete"),
    (3, "theme-set-name"),
    (3, "theme-set-base"),
    (3, "theme-set-token"),
    (3, "theme-set-flat-inactive"),
    (3, "theme-set-use-inactive-row-color"),
    (3, "theme-save"),
    (3, "theme-restore"),
    (3, "theme-cancel"),
    (3, "set-font"),
    (3, "set-row-density"),
    (3, "set-date-format"),
    (3, "set-size-format"),
    // Atajos
    (4, "set-global-hotkey-enabled"),
    (4, "shortcut-capture __global_hotkey__"),
    (4, "shortcut-capture"),
    (4, "capture-key"),
    (4, "shortcut-reset"),
    (4, "shortcuts-reset-all"),
    (4, "restore-section"),
    // Importar / Exportar
    (5, "export-language"),
    (5, "import-language"),
    (5, "export-theme"),
    (5, "import-theme"),
    (5, "export-icon-set"),
    (5, "import-icon-set"),
    (5, "export-config"),
    (5, "import-config"),
    // Avanzado
    (6, "set-low-power-mode"),
    (6, "recent-limit-changed"),
    (6, "frequent-dirs-limit-changed"),
    (6, "set-footer-enabled"),
    (6, "set-footer-preset-index"),
    (6, "set-footer-custom-template"),
    (6, "factory-reset"),
    (6, "restore-section"),
    // Previsualización
    (7, "set-preview-economical"),
    (7, "set-preview-text-limit"),
    (7, "set-preview-image-limit"),
    (7, "set-auto-highlight-code"),
    (7, "preview-toggle"),
    (7, "preview-set-view-mode"),
    (7, "preview-set-view-lang"),
    (7, "preview-remove"),
    (7, "preview-add"),
    (7, "restore-section"),
    // Acerca de
    (8, "open-repo"),
    // Íconos
    (9, "set-icon-set"),
    (9, "set-system-file-icons"),
    (9, "open-icon-picker"),
    (9, "import-icon-set"),
    (9, "export-icon-set"),
    (9, "reset-icon-overrides"),
    (9, "restore-section"),
];

/// Cerrar la ventana, las acciones del selector de ícono y deshacer una restauración: tienen su prueba.
const WITHOUT_CONTROL: &[&str] = &[
    "close",
    "set-icon-override",
    "set-icon-override-png",
    "close-icon-picker",
    "undo-restore",
    "forget-restore",
];

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

const W: usize = 900;
const H: usize = 2400;

struct Page {
    window: Rc<MinimalSoftwareWindow>,
    ui: ConfigWindow,
    pixels: Vec<Rgb8Pixel>,
    log: Rc<RefCell<BTreeSet<String>>>,
}

fn models<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(items)))
}

fn strings(items: &[&str]) -> ModelRc<SharedString> {
    models(items.iter().map(|s| SharedString::from(*s)).collect())
}

/// Anota el nombre de cada acción que se dispare, sin importar sus valores.
macro_rules! note {
    ($ui:expr, $log:expr, [$($on:ident($($arg:ident),*) = $name:literal),* $(,)?]) => {
        $({
            let log = $log.clone();
            $ui.$on(move |$($arg),*| {
                $(let _ = &$arg;)*
                log.borrow_mut().insert($name.to_owned());
            });
        })*
    };
}

fn vm() -> SettingsVm {
    SettingsVm {
        autostart: true,
        confirm_external_drops: true,
        global_hotkey_enabled: true,
        global_hotkey_text: "Ctrl+Alt+Z".into(),
        paste_image_fmt: 1,
        paste_jpg_quality: 9,
        default_table_on: true,
        system_file_icons_supported: true,
        languages: strings(&["Español", "English"]),
        language_codes: strings(&["es", "en"]),
        icon_rows: models(vec![IconRowVm {
            key: "action_back".into(),
            label: "Atrás".into(),
            overridden: true,
            ..Default::default()
        }]),
        icon_set_cards: models(vec![IconSetCardVm {
            id: "mono".into(),
            label: "Mono".into(),
            ..Default::default()
        }]),
        ..Default::default()
    }
}

impl Page {
    fn new() -> Self {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
        let ui = ConfigWindow::new().unwrap();
        config_filter::install(&ui);
        let cfg = ui.global::<Cfg>();
        cfg.set_vm(vm());
        let card = |id: &str, is_builtin, active| ThemeCardVm {
            id: id.into(),
            name: id.into(),
            is_builtin,
            active,
            ..Default::default()
        };
        cfg.set_theme_cards(models(vec![
            card("dark-blue", true, true),
            card("mio", false, false),
        ]));
        cfg.set_editing_active(true);
        cfg.set_editing_token_hex(strings(&["#102030"; 16]));
        cfg.set_editing_token_r(models(vec![16; 16]));
        cfg.set_editing_token_g(models(vec![32; 16]));
        cfg.set_editing_token_b(models(vec![48; 16]));
        cfg.set_shortcuts(models(vec![ShortcutRowVm {
            action_key: "copy".into(),
            label: "Copiar".into(),
            chord_text: "Ctrl+C".into(),
            ..Default::default()
        }]));
        cfg.set_preview_rules(models(vec![PreviewRuleVm {
            ext: "rs".into(),
            enabled: true,
            view_index: 3,
            lang_index: 0,
        }]));
        cfg.set_lang_names(strings(&["Rust", "Python"]));
        cfg.set_footer_preset_index(4);
        let log = Rc::new(RefCell::new(BTreeSet::new()));
        Self::listen(&ui, &log);
        ui.show().unwrap();
        ui.window().set_size(PhysicalSize::new(W as u32, H as u32));
        Self {
            window,
            ui,
            pixels: vec![Rgb8Pixel::default(); W * H],
            log,
        }
    }

    fn listen(ui: &ConfigWindow, log: &Rc<RefCell<BTreeSet<String>>>) {
        let cfg = ui.global::<Cfg>();
        cfg.on_shortcut_capture({
            let log = log.clone();
            move |key| {
                let name = match key.as_str() {
                    "__global_hotkey__" => "shortcut-capture __global_hotkey__",
                    _ => "shortcut-capture",
                };
                log.borrow_mut().insert(name.to_owned());
            }
        });
        note!(
            ui,
            log,
            [
                on_close() = "close",
                on_capture_key(a, b, c, d) = "capture-key",
            ]
        );
        note!(
            cfg,
            log,
            [
                on_set_ops_mode(a) = "set-ops-mode",
                on_set_window_title_mode(a) = "set-window-title-mode",
                on_set_confirm_trash(a) = "set-confirm-trash",
                on_set_confirm_drop_between_panes(a) = "set-confirm-drop-between-panes",
                on_set_verify_after_copy(a) = "set-verify-after-copy",
                on_set_confirm_external_drops(a) = "set-confirm-external-drops",
                on_set_skip_external_drop_confirmation_session(a) =
                    "set-skip-external-drop-confirmation-session",
                on_set_show_op_summary(a) = "set-show-op-summary",
                on_set_auto_hide_operations(a) = "set-auto-hide-operations",
                on_set_show_parent(a) = "set-show-parent",
                on_set_icon_only(a) = "set-icon-only",
                on_set_show_drive_usage(a) = "set-show-drive-usage",
                on_set_drive_low(a) = "set-drive-low",
                on_set_system_file_icons(a) = "set-system-file-icons",
                on_set_font(a, b) = "set-font",
                on_set_bar_position(a) = "set-bar-position",
                on_set_size_no_subdirs(a) = "set-size-no-subdirs",
                on_set_autostart(a) = "set-autostart",
                on_set_autostart_minimized(a) = "set-autostart-minimized",
                on_set_paste_confirm(a) = "set-paste-confirm",
                on_set_paste_text_name(a) = "set-paste-text-name",
                on_set_paste_text_ext(a) = "set-paste-text-ext",
                on_set_language(a) = "set-language",
                on_set_theme(a) = "set-theme",
                on_set_icon_set(a) = "set-icon-set",
                on_theme_customize(a) = "theme-customize",
                on_theme_edit(a) = "theme-edit",
                on_theme_delete(a) = "theme-delete",
                on_theme_set_flat_inactive(a) = "theme-set-flat-inactive",
                on_theme_set_use_inactive_row_color(a) = "theme-set-use-inactive-row-color",
                on_theme_set_name(a) = "theme-set-name",
                on_theme_set_base(a) = "theme-set-base",
                on_theme_set_token(a, b) = "theme-set-token",
                on_theme_save() = "theme-save",
                on_theme_restore() = "theme-restore",
                on_theme_cancel() = "theme-cancel",
                on_set_date_format(a) = "set-date-format",
                on_set_size_format(a) = "set-size-format",
                on_set_row_density(a) = "set-row-density",
                on_set_ops_display(a) = "set-ops-display",
                on_set_paste_image_fmt(a) = "set-paste-image-fmt",
                on_set_paste_image_name(a) = "set-paste-image-name",
                on_set_paste_jpg_quality(a) = "set-paste-jpg-quality",
                on_set_low_power_mode(a) = "set-low-power-mode",
                on_set_new_items_at_end(a) = "set-new-items-at-end",
                on_set_tray_enabled(a) = "set-tray-enabled",
                on_set_close_to_tray(a) = "set-close-to-tray",
                on_set_global_hotkey_enabled(a) = "set-global-hotkey-enabled",
                on_factory_reset() = "factory-reset",
                on_restore_section(a) = "restore-section",
                on_recent_limit_changed(a) = "recent-limit-changed",
                on_frequent_dirs_limit_changed(a) = "frequent-dirs-limit-changed",
                on_set_auto_highlight_code(a) = "set-auto-highlight-code",
                on_set_preview_economical(a) = "set-preview-economical",
                on_set_preview_text_limit(a) = "set-preview-text-limit",
                on_set_preview_image_limit(a) = "set-preview-image-limit",
                on_set_animations_enabled(a) = "set-animations-enabled",
                on_set_footer_enabled(a) = "set-footer-enabled",
                on_set_footer_preset_index(a) = "set-footer-preset-index",
                on_set_footer_custom_template(a) = "set-footer-custom-template",
                on_set_home_dir(a) = "set-home-dir",
                on_browse_home() = "browse-home",
                on_save_default_table() = "save-default-table",
                on_clear_default_table() = "clear-default-table",
                on_preview_toggle(a) = "preview-toggle",
                on_preview_set_view_mode(a, b) = "preview-set-view-mode",
                on_preview_set_view_lang(a, b) = "preview-set-view-lang",
                on_preview_remove(a) = "preview-remove",
                on_preview_add(a) = "preview-add",
                on_shortcut_reset(a) = "shortcut-reset",
                on_shortcuts_reset_all() = "shortcuts-reset-all",
                on_export_language() = "export-language",
                on_export_theme() = "export-theme",
                on_export_config() = "export-config",
                on_import_language() = "import-language",
                on_import_theme() = "import-theme",
                on_import_config() = "import-config",
                on_open_icon_picker(a) = "open-icon-picker",
                on_close_icon_picker() = "close-icon-picker",
                on_set_icon_override(a, b) = "set-icon-override",
                on_set_icon_override_png(a) = "set-icon-override-png",
                on_reset_icon_overrides() = "reset-icon-overrides",
                on_import_icon_set() = "import-icon-set",
                on_export_icon_set() = "export-icon-set",
                on_open_repo() = "open-repo",
            ]
        );
    }

    fn paint(&mut self) {
        slint::platform::update_timers_and_animations();
        let pixels = &mut self.pixels;
        self.window.request_redraw();
        self.window.draw_if_needed(|renderer| {
            renderer.render(pixels, W);
        });
    }

    fn click(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        let window = self.ui.window();
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    }

    fn key(&self, text: &str) {
        let text = SharedString::from(text);
        let window = self.ui.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// ¿Solo hay fondo alrededor de este punto? Todo control se distingue del fondo en algún lado.
    fn blank(&self, x: usize, y: usize) -> bool {
        let first = self.pixels[y * W + x];
        (y - 6..y + 6).all(|row| {
            self.pixels[row * W + x - 13..row * W + x + 13]
                .iter()
                .all(|pixel| *pixel == first)
        })
    }

    /// Escribe donde esté el foco y lo borra, para que ningún campo crezca sin límite.
    fn type_and_erase(&self) {
        self.key("5");
        self.key(&SharedString::from(slint::platform::Key::Backspace));
    }

    /// Toca toda la zona de contenido de la sección, siguiendo la lista de los desplegables que se
    /// abran y escribiendo en los campos.
    fn sweep(&mut self, cat: i32) -> BTreeSet<String> {
        self.sweep_rows(cat, (8..H - 28).step_by(12))
    }

    fn sweep_rows(&mut self, cat: i32, rows: impl Iterator<Item = usize>) -> BTreeSet<String> {
        self.ui.set_cat(cat);
        self.paint();
        self.log.borrow_mut().clear();
        for y in rows {
            for x in (LEFT..W - 14).step_by(26) {
                if self.blank(x, y) {
                    continue;
                }
                self.click(x as f32, y as f32);
                self.click(x as f32, y as f32);
                self.type_and_erase();
                // La primera o la segunda opción de un desplegable recién abierto.
                self.click(x as f32, y as f32);
                self.click(x as f32, (y + 40) as f32);
                self.type_and_erase();
                if self.ui.get_cat() != cat {
                    self.ui.set_cat(cat);
                    self.paint();
                }
            }
            self.paint();
        }
        self.log.take()
    }
}

/// Donde termina el menú lateral.
const LEFT: usize = 200;

/// Agregar una regla exige escribir la extensión, y el recorrido borra lo que escribe.
fn add_a_preview_rule(page: &mut Page) -> BTreeSet<String> {
    // Volver a entrar cierra el formulario, si el recorrido lo dejó abierto.
    page.ui.set_cat(6);
    page.paint();
    page.ui.set_cat(7);
    page.paint();
    page.click(840.0, 284.0);
    page.paint();
    page.click(290.0, 323.0);
    page.key("s");
    page.key(&SharedString::from(slint::platform::Key::Return));
    page.log.take()
}

fn check(cat: i32) {
    let mut page = Page::new();
    let mut found = page.sweep(cat);
    if cat == 3 {
        // Un tema propio ofrece editar y eliminar; uno de fábrica, personalizar. Y de abajo hacia
        // arriba, porque elegir un color cierra la paleta y sube lo que está debajo.
        page.ui.global::<Cfg>().set_theme_is_builtin(false);
        found.extend(page.sweep_rows(cat, (8..H - 40).step_by(12).rev()));
    }
    if cat == 7 {
        // El formulario de agregar, que el recorrido deja abierto, empuja el pie fuera de la vista.
        page.ui.set_cat(6);
        page.paint();
        found.extend(page.sweep_rows(cat, (H - 60..H - 28).step_by(12)));
        found.extend(add_a_preview_rule(&mut page));
    }
    let expected: BTreeSet<String> = OPTIONS
        .iter()
        .filter(|(section, _)| *section == cat)
        .map(|(_, name)| (*name).to_owned())
        .collect();
    let missing: Vec<_> = expected.difference(&found).collect();
    // Capturar una tecla es parte del control del atajo; el resto no debe estar en dos secciones.
    let extra: Vec<_> = found
        .difference(&expected)
        .filter(|name| *name != "capture-key")
        .collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "sección {cat}: faltan {missing:?}, sobran {extra:?}"
    );
}

#[test]
fn general() {
    check(0);
}

#[test]
fn operaciones() {
    check(1);
}

#[test]
fn pegado() {
    check(2);
}

#[test]
fn apariencia() {
    check(3);
}

#[test]
fn atajos() {
    check(4);
}

#[test]
fn importar_y_exportar() {
    check(5);
}

#[test]
fn avanzado() {
    check(6);
}

#[test]
fn previsualizacion() {
    check(7);
}

#[test]
fn acerca_de() {
    check(8);
}

#[test]
fn iconos() {
    check(9);
}

#[test]
fn el_selector_de_icono_ofrece_los_sets_y_una_imagen_propia() {
    let mut page = Page::new();
    page.ui.global::<Cfg>().set_vm(SettingsVm {
        icon_picker_key: "action_back".into(),
        icon_picker_choices: models(vec![IconChoiceVm {
            set_id: "mono".into(),
            ..Default::default()
        }]),
        ..vm()
    });
    let found = page.sweep(9);
    for name in [
        "set-icon-override",
        "set-icon-override-png",
        "close-icon-picker",
    ] {
        assert!(found.contains(name), "falta {name}: {found:?}");
    }
}

fn ui_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui-gen/ui")
}

/// Una acción nueva de la ventana obliga a decir en qué sección está su control.
#[test]
fn la_lista_cubre_todas_las_acciones_de_la_ventana() {
    let text = ["cfg-state.slint", "config-window.slint"]
        .map(|file| std::fs::read_to_string(ui_dir().join(file)).unwrap())
        .concat();
    let declared: BTreeSet<&str> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("callback "))
        .map(|rest| rest.split('(').next().unwrap())
        .collect();
    let listed: BTreeSet<&str> = OPTIONS
        .iter()
        .map(|(_, name)| name.split(' ').next().unwrap())
        .chain(WITHOUT_CONTROL.iter().copied())
        .collect();
    assert_eq!(declared, listed);
}
