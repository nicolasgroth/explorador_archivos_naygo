// Naygo — encabezado plegable del historial de operaciones: recuento y plegado.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition,
};
use std::{cell::Cell, rc::Rc};

slint::slint! {
    import { OpsPanel } from "../../ui-gen/ui/ops-panel.slint";
    import { Theme } from "../../ui-gen/ui/theme.slint";
    export { Theme }
    export component ToggleProbe inherits Window {
        width: 500px; height: 350px;
        background: Theme.active-panel-bg;
        in-out property <bool> folded;
        out property <string> history-title: panel.history-title;
        callback opened(int);
        panel := OpsPanel {
            width: 100%; height: 100%; active: true;
            history-folded <=> root.folded;
            history-count: 2;
            history-rows: [
                { index: 7, label: "Copiar", status: "Listo", has-file-list: true, known-files: 3 },
                { index: 8, label: "Mover", status: "Listo", has-file-list: true, known-files: 4 },
            ];
            show-files(id) => { root.opened(id); }
        }
    }
}
struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

fn render(w: &MinimalSoftwareWindow) -> Vec<slint::Rgb8Pixel> {
    let mut pixels = vec![slint::Rgb8Pixel::default(); 500 * 350];
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        w.request_redraw();
        w.draw_if_needed(|r| {
            r.render(&mut pixels, 500);
        });
    }
    pixels
}

fn click(ui: &ToggleProbe, x: f32, y: f32) {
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

/// `true` si la franja derecha del encabezado (donde va «Solo fallidos») tiene algo pintado.
fn filter_drawn(pixels: &[slint::Rgb8Pixel], bg: slint::Rgb8Pixel) -> bool {
    (36..64usize).any(|y| {
        pixels[y * 500 + 300..y * 500 + 492]
            .iter()
            .any(|p| *p != bg)
    })
}

#[test]
fn encabezado_muestra_recuento_y_pliega_filas_y_filtro() {
    let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(w.clone()))).unwrap();
    let ui = ToggleProbe::new().unwrap();
    let opened = Rc::new(Cell::new(0));
    ui.on_opened({
        let opened = opened.clone();
        move |id| opened.set(id)
    });
    ui.show().unwrap();
    w.set_size(slint::PhysicalSize::new(500, 350));
    let bg = ui.global::<Theme>().get_active_panel_bg();
    let bg = slint::Rgb8Pixel::new(bg.red(), bg.green(), bg.blue());

    assert_eq!(ui.get_history_title().as_str(), "Historial reciente (2)");
    assert!(filter_drawn(&render(&w), bg), "desplegado: se ve el filtro");

    // Clic en el encabezado (x=40 cae sobre «Historial reciente (2)»): pliega.
    for y in (36..60).step_by(4) {
        click(&ui, 40.0, y as f32);
        render(&w);
        if ui.get_folded() {
            break;
        }
    }
    assert!(
        ui.get_folded(),
        "el clic en el encabezado pliega el historial"
    );
    let pixels = render(&w);
    assert!(
        !filter_drawn(&pixels, bg),
        "plegado: el filtro no se muestra"
    );
    // Plegado: ni con el mouse ni con el teclado se llega a las filas.
    for y in (64..340).step_by(4) {
        click(&ui, 40.0, y as f32);
        render(&w);
    }
    for _ in 0..6 {
        ui.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Tab.into(),
        });
        ui.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Return.into(),
        });
        render(&w);
    }
    assert_eq!(opened.get(), 0, "plegado: las filas no están");
    assert!(ui.get_folded(), "los clics de abajo no lo despliegan");

    // Desplegar devuelve las filas.
    ui.set_folded(false);
    render(&w);
    for y in (64..250).step_by(4) {
        click(&ui, 40.0, y as f32);
        render(&w);
        if opened.get() != 0 {
            break;
        }
    }
    assert_eq!(
        opened.get(),
        7,
        "desplegado: el enlace de la primera fila abre su detalle"
    );
}
