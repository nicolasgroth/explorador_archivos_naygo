// Naygo — botón «Historial N» del panel de Operaciones: con mouse y con teclado.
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
        out property <bool> shown: panel.history-shown;
        callback opened(int);
        panel := OpsPanel {
            width: 100%; height: 100%; active: true;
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

/// `true` si la franja bajo el encabezado, donde va «Solo fallidos», tiene algo pintado.
fn filter_drawn(pixels: &[slint::Rgb8Pixel], bg: slint::Rgb8Pixel) -> bool {
    (34..58usize).any(|y| {
        pixels[y * 500 + 300..y * 500 + 492]
            .iter()
            .any(|p| *p != bg)
    })
}

#[test]
fn el_boton_oculta_y_muestra_filas_y_filtro() {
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

    assert!(filter_drawn(&render(&w), bg), "a la vista: se ve el filtro");
    assert!(ui.get_shown());

    // El botón va a la derecha del encabezado.
    click(&ui, 470.0, 16.0);
    assert!(!ui.get_shown(), "el clic oculta el historial");
    let pixels = render(&w);
    assert!(!filter_drawn(&pixels, bg), "oculto: no queda el filtro");
    for y in (40..340).step_by(4) {
        click(&ui, 40.0, y as f32);
        render(&w);
    }
    assert_eq!(opened.get(), 0, "oculto: las filas no están");
    assert!(!ui.get_shown(), "los clics de abajo no lo muestran");

    // Sin mouse: Tab llega al botón y Enter lo muestra; mantenerla apretada no lo hace parpadear.
    let key = |event| ui.window().dispatch_event(event);
    key(WindowEvent::KeyPressed {
        text: Key::Tab.into(),
    });
    key(WindowEvent::KeyPressed {
        text: Key::Return.into(),
    });
    key(WindowEvent::KeyPressRepeated {
        text: Key::Return.into(),
    });
    render(&w);
    assert!(ui.get_shown(), "Tab y Enter muestran el historial");
    for y in (58..250).step_by(4) {
        click(&ui, 40.0, y as f32);
        render(&w);
        if opened.get() != 0 {
            break;
        }
    }
    assert_eq!(
        opened.get(),
        7,
        "a la vista: el enlace de la primera fila abre su detalle"
    );
}
