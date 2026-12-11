// Naygo — evidencia visual de un grupo de pestañas (asa, cerrar y menú contextual).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Pinta la AppWindow real con un grupo de 3 pestañas junto a un panel normal, en un tema
// oscuro y uno claro; abre el menú contextual de una pestaña (comprueba que se pinta con los
// colores del tema) y el tooltip del asa. Las capturas solo se guardan si se pide con
// `NAYGO_TABS_PNG=1`, en `target/agent-out/pestanas/after-*.png`.
use naygo_ui_gen::{AppWindow, PaneVm, TabVm, Theme, Tr};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, ModelRc, VecModel,
};
use std::path::{Path, PathBuf};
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

/// Guarda la captura `after-<name>.png` solo si `out` está definido (`NAYGO_TABS_PNG`).
fn save(out: Option<&Path>, name: &str, pixels: &[slint::Rgb8Pixel]) {
    let Some(out) = out else {
        return;
    };
    let path = out.join(format!("after-{name}.png"));
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(&path, &bytes, W as u32, H as u32, image::ColorType::Rgb8).unwrap();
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

fn key(window: &MinimalSoftwareWindow, key: slint::platform::Key) {
    let text: slint::SharedString = key.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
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
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(W as u32, H as u32));
    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let out: Option<PathBuf> = std::env::var_os("NAYGO_TABS_PNG").map(|_| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/agent-out/pestanas");
        std::fs::create_dir_all(&dir).unwrap();
        dir
    });
    let out = out.as_deref();
    for (theme_id, dark) in [("dark-blue", true), ("isgroth-nieve", false)] {
        let theme = catalog.get(&naygo_core::theme::ThemeId(theme_id.to_string()));
        theme_apply::apply(&ui, theme);
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(300.0, 250.0),
        });
        let pixels = render(&window);
        save(out, theme_id, &pixels);
        // Clic derecho sobre la segunda pestaña: el menú se pinta bajo la barra.
        click(&window, 230.0, 47.0, PointerEventButton::Right);
        let with_menu = render(&window);
        save(out, &format!("{theme_id}-menu"), &with_menu);
        let differing = (62..130)
            .flat_map(|y| (150..420).map(move |x| y * W + x))
            .filter(|&i| pixels[i] != with_menu[i])
            .count();
        assert!(
            differing > 2000,
            "{theme_id}: el menú de la pestaña no se pintó"
        );
        // Fondo temático (superficie flotante), no el gris del Button estándar: oscuro en el
        // tema oscuro y claro en el claro. (405, 70) cae dentro del menú, a la derecha del texto.
        let bg = with_menu[70 * W + 405];
        let luma = (bg.r as u32 * 299 + bg.g as u32 * 587 + bg.b as u32 * 114) / 1000;
        assert!(
            if dark { luma < 90 } else { luma > 170 },
            "{theme_id}: el fondo del menú no sigue el tema (luma {luma})"
        );
        key(&window, slint::platform::Key::Escape);
        // Tooltip del asa de la segunda pestaña.
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(180.0, 47.0),
        });
        let grip_tip = render(&window);
        save(out, &format!("{theme_id}-asa"), &grip_tip);
        let differing = (62..100)
            .flat_map(|y| (60..400).map(move |x| y * W + x))
            .filter(|&i| pixels[i] != grip_tip[i])
            .count();
        assert!(
            differing > 200,
            "{theme_id}: sin tooltip en el asa de la pestaña"
        );
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(300.0, 250.0),
        });
    }
    ui.hide().unwrap();
}
