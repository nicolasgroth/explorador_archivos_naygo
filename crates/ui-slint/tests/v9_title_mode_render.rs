// Naygo — evidencia visual (V9) del selector «Título de la ventana» de Configuración con la opción
// nueva «Carpeta del panel + Naygo», cerrado y desplegado, en los temas dark-blue e isgroth-nieve.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition,
};
use std::rc::Rc;

slint::slint! {
    import { ThemeCombo } from "../../ui-gen/ui/theme-combo.slint";
    import { Theme } from "../../ui-gen/ui/theme.slint";
    import { Tr } from "../../ui-gen/ui/i18n.slint";
    export { Theme, Tr }
    // Réplica del `Field` de config-window.slint (etiqueta a la izquierda, combo de 240 px a la
    // derecha) con el MISMO modelo de opciones que usa la ventana de Configuración.
    export component TitleModeProbe inherits Window {
        width: 560px; height: 220px;
        background: Theme.panel-bg;
        in-out property <int> mode: 3;
        out property <string> value: combo.current-value;
        HorizontalLayout {
            x: 16px; y: 16px; width: parent.width - 32px; height: 30px;
            spacing: 8px;
            Text {
                text: Tr.cfg-window-title;
                color: Theme.text;
                vertical-alignment: center;
                horizontal-stretch: 1;
            }
            combo := ThemeCombo {
                width: 240px;
                model: [Tr.cfg-title-app, Tr.cfg-title-app-path, Tr.cfg-title-path, Tr.cfg-title-folder-app];
                current-index <=> root.mode;
            }
        }
    }
}
#[path = "../src/theme_apply.rs"]
mod theme_apply;

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

const W: u32 = 560;
const H: u32 = 220;

fn render(window: &MinimalSoftwareWindow) -> Vec<slint::Rgb8Pixel> {
    let mut pixels = vec![slint::Rgb8Pixel::default(); (W * H) as usize];
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, W as usize);
        });
    }
    pixels
}

fn save(pixels: &[slint::Rgb8Pixel], path: &std::path::Path) {
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(path, &bytes, W, H, image::ColorType::Rgb8).unwrap();
}

fn click(ui: &TitleModeProbe, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}

#[test]
fn renders_title_mode_selector_evidence() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = TitleModeProbe::new().unwrap();
    window.set_size(slint::PhysicalSize::new(W, H));
    ui.show().unwrap();
    // Textos reales del catálogo español (los mismos que carga la app), no los defaults del .slint.
    let i18n = naygo_core::i18n::I18n::embedded(&naygo_core::i18n::LangId::new("es"));
    let tr = ui.global::<Tr>();
    tr.set_cfg_window_title(i18n.t("slint.cfg.window_title").into());
    tr.set_cfg_title_app(i18n.t("slint.cfg.title_app").into());
    tr.set_cfg_title_app_path(i18n.t("slint.cfg.title_app_path").into());
    tr.set_cfg_title_path(i18n.t("slint.cfg.title_path").into());
    tr.set_cfg_title_folder_app(i18n.t("slint.cfg.title_folder_app").into());
    assert_eq!(
        ui.get_value().as_str(),
        "Carpeta del panel + Naygo",
        "el índice 3 (default) es la opción nueva"
    );

    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V9");
    std::fs::create_dir_all(&out).unwrap();
    for id in ["dark-blue", "isgroth-nieve"] {
        let theme = catalog.get(&naygo_core::theme::ThemeId::new(id));
        theme_apply::apply(&ui, theme);
        let closed = render(&window);
        save(&closed, &out.join(format!("title-mode-{id}-closed.png")));
        // Desplegar el combo (clic en su centro: x = 560 − 16 − 120, y = 16 + 15).
        click(&ui, (W as f32) - 16.0 - 120.0, 31.0);
        let open = render(&window);
        save(&open, &out.join(format!("title-mode-{id}-open.png")));
        assert_ne!(closed, open, "{id}: el desplegable debe abrirse y verse");
        // Cerrar con un clic fuera (close-on-click-outside) antes del siguiente tema.
        click(&ui, 20.0, 200.0);
        render(&window);
    }
    ui.hide().unwrap();
}
