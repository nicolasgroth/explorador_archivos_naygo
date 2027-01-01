// Naygo — la ventana de Configuración en los 10 idiomas, angosta y ancha: ningún control se sale de su
// columna. Con `NAYGO_CONFIG_SHOTS` definida guarda además las capturas en esa carpeta.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use naygo_core::{
    i18n::{I18n, LangId},
    theme::{ThemeCatalog, ThemeId},
};
use naygo_ui_gen::*;
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Key, Platform, WindowAdapter, WindowEvent,
    },
    ComponentHandle, ModelRc, PhysicalSize, Rgb8Pixel, SharedString, VecModel,
};
use std::rc::Rc;

#[path = "../src/config_filter.rs"]
mod config_filter;
#[allow(dead_code)]
#[path = "../src/i18n_keys.rs"]
mod i18n_keys;
#[path = "../src/theme_apply.rs"]
mod theme_apply;

/// Lo que `i18n_keys` usa del controlador de configuración.
mod config_ctrl {
    pub struct ConfigCtrl(pub naygo_core::i18n::I18n);
    impl ConfigCtrl {
        pub fn t(&self, key: &str) -> String {
            self.0.t(key).to_owned()
        }
        pub fn chord_text_for(&self, _: naygo_core::keymap::Action) -> String {
            String::new()
        }
    }
}

const LANGUAGES: [&str; 10] = ["es", "en", "de", "fr", "hi", "it", "ja", "ko", "pt", "zh"];
const HEIGHT: u32 = 1500;

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

fn models<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn strings(items: &[&str]) -> ModelRc<SharedString> {
    models(items.iter().map(|s| SharedString::from(*s)).collect())
}

/// Todo lo que puede ocupar lugar a la vez: opciones condicionales encendidas y textos largos.
fn fill(ui: &ConfigWindow) {
    let cfg = ui.global::<Cfg>();
    cfg.set_vm(SettingsVm {
        autostart: true,
        confirm_external_drops: true,
        global_hotkey_enabled: true,
        global_hotkey_text: "Ctrl+Alt+Mayús+F12".into(),
        paste_image_fmt: 1,
        paste_jpg_quality: 90,
        default_table_on: true,
        system_file_icons_supported: true,
        row_h: 26.,
        languages: strings(&["Español"]),
        language_codes: strings(&["es"]),
        icon_rows: models(vec![IconRowVm {
            label: "Un objeto de nombre bastante largo para la lista".into(),
            origin: "Un set con nombre largo".into(),
            overridden: true,
            ..Default::default()
        }]),
        icon_set_cards: models(vec![IconSetCardVm::default(); 10]),
        ..Default::default()
    });
    let card = ThemeCardVm {
        name: "Tema de nombre muy largo".into(),
        ..Default::default()
    };
    cfg.set_theme_cards(models(vec![card; 17]));
    cfg.set_theme_is_builtin(false);
    cfg.set_editing_active(true);
    cfg.set_sample_rows(models(vec![
        SampleRowVm {
            name: "IMG_0412.png".into(),
            size: "3.565.158 B".into(),
            date: "31-12-2025 12:00".into(),
            ..Default::default()
        };
        5
    ]));
    cfg.set_shortcuts(models(vec![ShortcutRowVm {
        action_key: "copy".into(),
        label: "Una acción de nombre bastante largo para la lista".into(),
        chord_text: "Ctrl+Alt+Mayús+F12".into(),
        ..Default::default()
    }]));
    cfg.set_preview_rules(models(vec![PreviewRuleVm {
        ext: "unaextensionlarga".into(),
        enabled: true,
        view_index: 3,
        lang_index: 0,
    }]));
    cfg.set_lang_names(strings(&["JavaScript / TypeScript"]));
    cfg.set_footer_preset_index(4);
    cfg.set_footer_preview("3/120 · 4,2 MB · ".repeat(12).into());
    cfg.set_config_dir("C:\\una\\carpeta\\de\\nombre\\largo".repeat(6).into());
    cfg.set_version_short("10.20.30".into());
    cfg.set_app_version("10.20.30 (0123456789)".into());
}

#[test]
fn nada_se_sale_de_su_columna_en_ningun_idioma() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = ConfigWindow::new().unwrap();
    config_filter::install(&ui);
    fill(&ui);
    ui.show().unwrap();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let themes = ThemeCatalog::embedded();
    let shots = std::env::var_os("NAYGO_CONFIG_SHOTS").map(std::path::PathBuf::from);
    let mut bad = Vec::new();
    for language in LANGUAGES {
        let i18n = I18n::embedded(&LangId::new(language));
        i18n_keys::apply(&ui, &config_ctrl::ConfigCtrl(i18n));
        // (ancho, menú, margen de la columna, tema)
        for (width, menu, margin, theme) in
            [(560, 48, 14, "isgroth-nieve"), (860, 186, 22, "dark-blue")]
        {
            theme_apply::apply(&ui, themes.get(&ThemeId::new(theme)));
            window.set_size(PhysicalSize::new(width, HEIGHT));
            // La última vuelta son los resultados del buscador.
            for cat in 0..=10 {
                if cat < 10 {
                    ui.set_cat(cat);
                } else {
                    press(&ui, Key::Control.into(), &["f"]);
                    press(&ui, "n".into(), &[]);
                }
                // Un cambio puede encadenar otros antes del dibujo.
                for _ in 0..3 {
                    slint::platform::update_timers_and_animations();
                }
                let mut pixels = vec![Rgb8Pixel::default(); (width * HEIGHT) as usize];
                window.request_redraw();
                window.draw_if_needed(|renderer| {
                    renderer.render(&mut pixels, width as usize);
                });
                // Entre los grupos y la barra de desplazamiento solo hay fondo.
                let column = |x: u32| (70..HEIGHT).map(move |y| (y * width + x) as usize);
                let page = pixels[(75 * width + menu + 5) as usize];
                let gap = width - margin..width - SCROLLBAR;
                if gap.flat_map(column).any(|at| pixels[at] != page) {
                    bad.push(format!("{language}, {width} px, sección {cat}"));
                }
                if let Some(folder) = &shots {
                    let rgb: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
                    image::save_buffer(
                        folder.join(format!("{language}-{width}-{cat}.png")),
                        &rgb,
                        width,
                        HEIGHT,
                        image::ColorType::Rgb8,
                    )
                    .unwrap();
                }
            }
            ui.invoke_leave();
        }
    }
    assert!(bad.is_empty(), "se salen:\n{}", bad.join("\n"));
}

/// Pulsa una tecla y, antes de soltarla, otras.
fn press(ui: &ConfigWindow, held: SharedString, keys: &[&str]) {
    let window = ui.window();
    window.dispatch_event(WindowEvent::KeyPressed { text: held.clone() });
    for key in keys {
        let text = SharedString::from(*key);
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }
    window.dispatch_event(WindowEvent::KeyReleased { text: held });
}

/// Lo que ocupa la barra de desplazamiento contra el borde derecho.
const SCROLLBAR: u32 = 7;
