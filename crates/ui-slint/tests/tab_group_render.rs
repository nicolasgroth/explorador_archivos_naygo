// Naygo — evidencia visual de un grupo de pestañas (asa, cerrar y menú contextual).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Pinta la AppWindow real con un grupo de 3 pestañas junto a un panel normal, en un tema
// oscuro y uno claro, y guarda PNGs en `target/agent-out/pestanas/`. `TABS_STAGE=before`
// solo guarda las capturas (para comparar con el estado previo al arreglo); por defecto
// (`after`) además abre el menú contextual de una pestaña y comprueba que se pinta.
use naygo_ui_gen::{AppWindow, PaneVm, TabVm, Theme, Tr};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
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

fn tab(id: i32, label: &str, active: bool) -> TabVm {
    TabVm {
        id,
        label: label.into(),
        active,
    }
}

fn panes() -> Vec<PaneVm> {
    vec![
        PaneVm {
            id: 7,
            x: 0.0,
            y: 0.0,
            w: 560.0,
            h: 300.0,
            active: true,
            title: "canciones".into(),
            tabs: ModelRc::new(VecModel::from(vec![
                tab(7, "canciones", true),
                tab(8, "sodimac", false),
                tab(9, "Descargas", false),
            ])),
            active_tab_index: 0,
            ..Default::default()
        },
        PaneVm {
            id: 5,
            x: 566.0,
            y: 0.0,
            w: 334.0,
            h: 300.0,
            title: "Documentos".into(),
            ..Default::default()
        },
    ]
}

fn click(window: &MinimalSoftwareWindow, x: f32, y: f32, button: PointerEventButton) {
    let position = LogicalPosition::new(x, y);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
}

#[test]
fn grupo_de_pestanas_se_pinta_en_tema_oscuro_y_claro() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    ui.set_panes(ModelRc::new(VecModel::from(panes())));
    ui.global::<Tr>()
        .set_pane_maximize("Maximizar/restaurar panel (Ctrl+Shift+M)".into());
    let closed = Rc::new(std::cell::Cell::new(-1));
    ui.on_tab_close({
        let closed = closed.clone();
        move |id| closed.set(id)
    });
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(W as u32, H as u32));
    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let out =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/agent-out/pestanas");
    std::fs::create_dir_all(&out).unwrap();
    let stage = std::env::var("TABS_STAGE").unwrap_or_else(|_| "after".into());
    for theme_id in ["dark-blue", "isgroth-nieve"] {
        let theme = catalog.get(&naygo_core::theme::ThemeId(theme_id.to_string()));
        theme_apply::apply(&ui, theme);
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(300.0, 250.0),
        });
        let pixels = render(&window);
        save(&out.join(format!("{stage}-{theme_id}.png")), &pixels);
        if stage != "after" {
            // Diagnóstico del estado previo: clic sobre la «x» de la segunda pestaña.
            closed.set(-1);
            click(&window, 324.0, 47.0, PointerEventButton::Left);
            println!(
                "[{stage}] {theme_id}: clic en la x de la 2.ª pestaña → tab-close = {}",
                closed.get()
            );
            continue;
        }
        // Clic derecho sobre la segunda pestaña: el menú se pinta bajo la barra.
        click(&window, 230.0, 47.0, PointerEventButton::Right);
        let with_menu = render(&window);
        save(
            &out.join(format!("{stage}-{theme_id}-menu.png")),
            &with_menu,
        );
        let differing = (62..130)
            .flat_map(|y| (150..420).map(move |x| y * W + x))
            .filter(|&i| pixels[i] != with_menu[i])
            .count();
        assert!(
            differing > 2000,
            "{theme_id}: el menú de la pestaña no se pintó"
        );
        // Esc lo cierra.
        window.dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::Escape.into(),
        });
        window.dispatch_event(WindowEvent::KeyReleased {
            text: slint::platform::Key::Escape.into(),
        });
        // Tooltip del asa de la segunda pestaña.
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(180.0, 47.0),
        });
        let grip_tip = render(&window);
        save(&out.join(format!("{stage}-{theme_id}-asa.png")), &grip_tip);
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(300.0, 250.0),
        });
    }
    ui.hide().unwrap();
}
