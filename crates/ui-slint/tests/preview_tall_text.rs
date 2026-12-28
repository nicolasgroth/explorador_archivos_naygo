// Naygo — La vista previa nunca dibuja texto fuera del rango del renderizador por software.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, WindowAdapter, WindowEvent,
    },
    ComponentHandle,
};
use std::rc::Rc;
slint::slint! {
    import { PreviewPanel } from "../../ui-gen/ui/preview-panel.slint";
    export { Theme } from "../../ui-gen/ui/theme.slint";
    export component TallTextProbe inherits Window {
        in property <string> body;
        in property <string> path: "largo.txt";
        PreviewPanel {
            width: 100%; height: 100%;
            view: {mode: 1, path: root.path, text: root.body};
        }
    }
}
struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

/// Dibuja `body` y devuelve cuántos píxeles del área de texto llevan el color del texto.
fn text_pixels(
    window: &MinimalSoftwareWindow,
    ui: &TallTextProbe,
    body: &str,
    width: u32,
    scale: f32,
) -> usize {
    let height = 300 * scale as u32;
    let width = width * scale as u32;
    ui.window().dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    window.set_size(slint::PhysicalSize::new(width, height));
    ui.set_body(body.into());
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut pixels = vec![slint::Rgb8Pixel::default(); (width * height) as usize];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    pixels[(width * 60 * scale as u32) as usize..]
        .iter()
        .filter(|p| p.r > 200 && p.g < 60 && p.b > 200)
        .count()
}

#[test]
fn texto_largo_se_dibuja_sin_salir_del_rango_del_renderizador() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = TallTextProbe::new().unwrap();
    ui.global::<Theme>()
        .set_text(slint::Color::from_rgb_u8(255, 0, 255));
    ui.show().unwrap();

    let normal = "una línea normal\n".repeat(40);
    // Los topes de `core`: 250 líneas de 1000 caracteres. Ajustadas en un panel angosto superan
    // por mucho los 32.767 px que admite el renderizador.
    let tall = format!("{}\n", "palabra ".repeat(120)).repeat(250);
    for (width, scale) in [(180, 1.0), (420, 1.0), (1000, 1.0), (180, 3.0)] {
        for body in [&normal, &tall, &normal] {
            assert!(
                text_pixels(&window, &ui, body, width, scale) > 50,
                "el texto se ve con ancho {width} y escala {scale}"
            );
        }
    }

    // Una línea ancha sin ajuste posible en alto, y un texto que no cabe de ninguna forma: el
    // segundo no se dibuja, pero la ventana sigue viva y el archivo siguiente se ve.
    let wide = "漢".repeat(1000);
    assert!(text_pixels(&window, &ui, &wide, 420, 4.0) > 50);
    let hopeless = "x\n".repeat(20_000);
    text_pixels(&window, &ui, &hopeless, 420, 1.0);
    assert!(text_pixels(&window, &ui, &normal, 420, 1.0) > 50);
}
