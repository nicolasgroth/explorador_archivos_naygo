// Naygo — el botón «copiar ruta» de la barra del panel: el ✓ se apaga en cada clic.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//! Regresión: `flash-timer` asignaba `self.running = false`, lo que rompe su binding y el ✓ se
//! quedaba pegado desde el segundo clic. Se hacen dos clics con reloj simulado y se comprueba
//! (por píxeles) que el ícono de acento aparece y vuelve a apagarse las dos veces.
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition,
};
use std::{cell::Cell, rc::Rc, time::Duration};

slint::slint! {
    import { FilePanel } from "../../ui-gen/ui/file-panel.slint";
    export { Theme } from "../../ui-gen/ui/theme.slint";
    export { Tr } from "../../ui-gen/ui/i18n.slint";
    export component CopyProbe inherits Window {
        width: 388px; height: 120px;
        callback copied(int);
        FilePanel {
            x: 0px; y: 0px; width: 388px; height: 120px;
            pane-id: 3; active: true;
            segments: [{label:"D:\\",path:"D:\\"},{label:"Ejemplo",path:"D:\\Ejemplo"}];
            copy-path(id) => { root.copied(id); }
        }
    }
}

#[path = "../src/theme_apply.rs"]
mod theme_apply;

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
    clock: Rc<Cell<Duration>>,
}
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        self.clock.get()
    }
}

const W: usize = 388;
const H: usize = 120;
// Centro del botón «copiar» dentro de la barra de ruta (medido sobre el render).
// Panel de 388 px: tras «⋯» y ☆ va copiar, y a su derecha la vista profunda y el menú de
// Windows (26 px cada uno), que ya no se pliegan.
const COPY_X: f32 = 322.0;
const COPY_Y: f32 = 14.0;

fn render(window: &MinimalSoftwareWindow) -> Vec<slint::Rgb8Pixel> {
    window.request_redraw();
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

/// Píxeles del color de acento dentro del botón de copiar (≈ 26×22 px alrededor del centro).
fn accent_pixels(pixels: &[slint::Rgb8Pixel], accent: [u8; 3]) -> usize {
    let mut n = 0;
    for y in 3..25 {
        for x in (COPY_X as usize - 13)..(COPY_X as usize + 13) {
            let p = pixels[y * W + x];
            let d = u32::from(p.r.abs_diff(accent[0]))
                + u32::from(p.g.abs_diff(accent[1]))
                + u32::from(p.b.abs_diff(accent[2]));
            if d <= 6 {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn copy_path_check_turns_off_after_every_click() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let clock = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(Headless {
        window: window.clone(),
        clock: clock.clone(),
    }))
    .unwrap();
    let ui = CopyProbe::new().unwrap();
    let copies = Rc::new(Cell::new(0));
    ui.on_copied({
        let copies = copies.clone();
        move |id| {
            assert_eq!(id, 3);
            copies.set(copies.get() + 1);
        }
    });
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(W as u32, H as u32));

    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V1");
    std::fs::create_dir_all(&out).unwrap();
    let stage = std::env::var("V1_STAGE").unwrap_or_else(|_| "after".into());

    let click = |window: &MinimalSoftwareWindow| {
        let position = LogicalPosition::new(COPY_X, COPY_Y);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        window.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    };
    let advance = |ms: u64| {
        clock.set(clock.get() + Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
    };

    for theme_id in ["dark-blue", "isgroth-nieve"] {
        let theme = catalog.get(&naygo_core::theme::ThemeId(theme_id.to_string()));
        theme_apply::apply(&ui, theme);
        let accent = [
            theme.icon_accent.r,
            theme.icon_accent.g,
            theme.icon_accent.b,
        ];
        // Mueve el puntero fuera del botón entre pruebas.
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(5.0, 100.0),
        });
        advance(10);
        let idle = render(&window);
        save(&out.join(format!("{stage}-{theme_id}-reposo.png")), &idle);
        let idle_accent = accent_pixels(&idle, accent);

        for round in 1..=2 {
            click(&window);
            advance(10);
            let flashed = render(&window);
            if round == 1 {
                save(
                    &out.join(format!("{stage}-{theme_id}-copiado.png")),
                    &flashed,
                );
            }
            let on = accent_pixels(&flashed, accent);
            assert!(
                on > idle_accent + 8,
                "{theme_id} ronda {round}: el ✓ no aparece ({on} vs {idle_accent})"
            );
            // Pasado el tiempo del flash el ícono vuelve al original.
            advance(1500);
            window.dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(5.0, 100.0),
            });
            advance(10);
            let back = render(&window);
            if round == 2 {
                save(&out.join(format!("{stage}-{theme_id}-vuelto.png")), &back);
            }
            let off = accent_pixels(&back, accent);
            assert!(
                off <= idle_accent + 2,
                "{theme_id} ronda {round}: el ✓ sigue pegado ({off} vs {idle_accent})"
            );
        }
    }
    assert_eq!(copies.get(), 4);
    ui.hide().unwrap();
}
