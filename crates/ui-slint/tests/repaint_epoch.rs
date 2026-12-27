// Naygo — repintado completo cuando Windows descarta lo dibujado, con la AppWindow real.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use naygo_ui_gen::AppWindow;
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, WindowAdapter,
    },
    ComponentHandle,
};
use std::rc::Rc;

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

const W: u32 = 900;
const H: u32 = 400;

/// Pinta sobre el mismo buffer, como la ventana real, y devuelve el tamaño de lo repintado.
fn repaint(window: &MinimalSoftwareWindow, pixels: &mut [slint::Rgb8Pixel]) -> (u32, u32) {
    window.request_redraw();
    slint::platform::update_timers_and_animations();
    let mut size = (0, 0);
    window.draw_if_needed(|renderer| {
        let region = renderer.render(pixels, W as usize).bounding_box_size();
        size = (region.width, region.height);
    });
    size
}

#[test]
fn subir_la_epoca_repinta_la_ventana_entera() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(W, H));
    let mut pixels = vec![slint::Rgb8Pixel::default(); (W * H) as usize];
    while repaint(&window, &mut pixels) != (0, 0) {}
    let painted = pixels.clone();

    // Windows descarta lo dibujado: Slint cree que no hay nada que pintar.
    pixels.fill(slint::Rgb8Pixel::new(255, 255, 255));
    assert_eq!(repaint(&window, &mut pixels), (0, 0));

    ui.set_repaint_epoch(ui.get_repaint_epoch() + 1);
    assert_eq!(repaint(&window, &mut pixels), (W, H));
    assert!(pixels == painted, "el repintado debe quedar igual");
    assert_eq!(repaint(&window, &mut pixels), (0, 0), "solo una vez");
    ui.hide().unwrap();
}
