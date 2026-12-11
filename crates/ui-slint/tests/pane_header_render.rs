// Naygo — encabezado de panel (asa, maximizar, cerrar y tooltips) con la AppWindow real.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use naygo_ui_gen::{AppWindow, PaneVm, Theme, Tr};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, ModelRc, VecModel,
};
use std::rc::Rc;

#[path = "../src/theme_apply.rs"]
mod theme_apply;

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

const W: usize = 900;
const H: usize = 400;

fn render(window: &MinimalSoftwareWindow) -> Vec<slint::Rgb8Pixel> {
    window.request_redraw();
    slint::platform::update_timers_and_animations();
    let mut pixels = vec![slint::Rgb8Pixel::default(); W * H];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, W);
    });
    pixels
}

fn save(path: &std::path::Path, pixels: &[slint::Rgb8Pixel]) {
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(path, &bytes, W as u32, H as u32, image::ColorType::Rgb8).unwrap();
}

fn pane(id: i32, x: f32, active: bool, title: &str) -> PaneVm {
    PaneVm {
        id,
        x,
        y: 0.0,
        w: 440.0,
        h: 300.0,
        active,
        title: title.into(),
        ..Default::default()
    }
}

#[test]
fn pane_header_renders_in_dark_and_light_themes() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    ui.set_panes(ModelRc::new(VecModel::from(vec![
        pane(0, 0.0, true, "Documentos"),
        pane(1, 450.0, false, "Descargas"),
    ])));
    // Esta clave no tiene valor por defecto: la rellena `i18n_keys` con el atajo real.
    ui.global::<Tr>()
        .set_pane_maximize("Maximizar/restaurar panel (Ctrl+Shift+M)".into());
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(W as u32, H as u32));
    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V2");
    std::fs::create_dir_all(&out).unwrap();
    let stage = std::env::var("V2_STAGE").unwrap_or_else(|_| "after".into());
    for theme_id in ["dark-blue", "isgroth-nieve"] {
        let theme = catalog.get(&naygo_core::theme::ThemeId(theme_id.to_string()));
        theme_apply::apply(&ui, theme);
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(300.0, 250.0),
        });
        let pixels = render(&window);
        save(&out.join(format!("{stage}-{theme_id}.png")), &pixels);
        if stage != "after" {
            continue;
        }
        // Maximizar sin fondo propio en reposo: coincide con el de la barra a su lado.
        assert_eq!(
            pixels[38 * W + 392],
            pixels[38 * W + 370],
            "{theme_id}: maximizar debe ser transparente en reposo"
        );
        // Cada control muestra su tooltip al pasar el mouse (el overlay pinta bajo la barra).
        for (name, x) in [("asa", 13.0), ("maximizar", 402.0), ("cerrar", 426.0)] {
            window.dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(x, 47.0),
            });
            let hovered = render(&window);
            save(
                &out.join(format!("{stage}-{theme_id}-{name}.png")),
                &hovered,
            );
            let differing = (62..100)
                .flat_map(|y| (0..440).map(move |x| y * W + x))
                .filter(|&i| pixels[i] != hovered[i])
                .count();
            assert!(
                differing > 200,
                "{theme_id}: sin tooltip al pasar por {name}"
            );
        }
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(300.0, 250.0),
        });
    }
    ui.hide().unwrap();
}
