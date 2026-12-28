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

/// Píxeles del área de contenido con el color del texto del archivo y con el del aviso.
struct Drawn {
    text: usize,
    notice: usize,
}

struct Probe {
    window: Rc<MinimalSoftwareWindow>,
    ui: TallTextProbe,
}
impl Probe {
    fn draw(&self, body: &str, width: u32, scale: u32) -> Drawn {
        self.ui
            .window()
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale as f32,
            });
        self.window
            .set_size(slint::PhysicalSize::new(width * scale, 300 * scale));
        self.ui.set_body(body.into());
        slint::platform::update_timers_and_animations();
        self.paint()
    }

    fn paint(&self) -> Drawn {
        let size = self.ui.window().size();
        self.window.request_redraw();
        let mut pixels = vec![slint::Rgb8Pixel::default(); (size.width * size.height) as usize];
        self.window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, size.width as usize);
        });
        let content = &pixels[(size.width * size.height / 5) as usize..];
        let count = |is: fn(&slint::Rgb8Pixel) -> bool| content.iter().filter(|p| is(p)).count();
        Drawn {
            text: count(|p| p.r > 200 && p.g < 60 && p.b > 200),
            notice: count(|p| p.r < 60 && p.g > 200 && p.b > 200),
        }
    }
}

#[test]
fn texto_largo_se_dibuja_sin_salir_del_rango_del_renderizador() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = TallTextProbe::new().unwrap();
    ui.global::<Theme>()
        .set_text(slint::Color::from_rgb_u8(255, 0, 255));
    ui.global::<Theme>()
        .set_text_dim(slint::Color::from_rgb_u8(0, 255, 255));
    ui.show().unwrap();
    let probe = Probe { window, ui };

    let normal = "una línea normal\n".repeat(40);
    // `core` admite 250 líneas de 1000 caracteres; con la mitad de las líneas, ajustadas en un
    // panel angosto, ya se superan por mucho los 32.767 px que admite el renderizador.
    let tall = format!("{}\n", "palabra ".repeat(120)).repeat(120);
    for (width, scale) in [(180, 1), (1000, 1), (180, 3)] {
        for body in [&normal, &tall, &normal] {
            let drawn = probe.draw(body, width, scale);
            assert!(
                drawn.text > 50,
                "el texto se ve con ancho {width} y escala {scale}"
            );
        }
    }

    // Panel casi cerrado: cabe una letra por línea y la medida no puede quedarse corta.
    let narrow = "palabra ".repeat(400);
    for width in [20, 30, 40, 50, 60] {
        probe.draw(&narrow, width, 1);
    }

    // Demasiado alto ajustado y demasiado ancho sin ajustar: se explica en vez de dibujarlo.
    let wide = format!("{}\n", "漢".repeat(1000)).repeat(60);
    let hopeless = "x\n".repeat(3_000);
    for (body, scale) in [(&wide, 3), (&hopeless, 1)] {
        let drawn = probe.draw(body, 420, scale);
        assert_eq!(drawn.text, 0);
        assert!(drawn.notice > 50, "aparece el aviso");
        assert!(probe.draw(&normal, 420, 1).text > 50);
    }

    // De un texto enorme a uno corto, pintando antes de que el editor reciba el nuevo.
    probe.draw(&tall, 180, 1);
    probe.ui.set_body(normal.as_str().into());
    probe.paint();
    assert!(probe.draw(&normal, 180, 1).text > 50);
}
