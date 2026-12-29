// Naygo — la lista «Elementos de la operación» dibuja cada archivo en su propia fila.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, WindowAdapter,
    },
    ComponentHandle, VecModel,
};
use std::rc::Rc;

slint::slint! {
    import { OpFileListModal } from "../../ui-gen/ui/op-file-list-modal.slint";
    import { OpFileVm } from "../../ui-gen/ui/types.slint";
    import { Theme } from "../../ui-gen/ui/theme.slint";
    export { OpFileVm, Theme }
    export component ListProbe inherits Window {
        width: 700px; height: 600px;
        in property <[OpFileVm]> rows;
        OpFileListModal { width: 100%; height: 100%; open: true; rows: root.rows; }
    }
}

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

#[test]
fn cada_archivo_ocupa_su_propia_fila() {
    const W: usize = 700;
    const H: usize = 600;
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = ListProbe::new().unwrap();
    // Los fallidos se pintan con el color `error`, que no aparece en ninguna otra parte del
    // diálogo: el alto que abarca ese color es el alto de las filas.
    let rows: Vec<OpFileVm> = (0..4)
        .map(|i| OpFileVm {
            name: format!("archivo-{i}.bin").into(),
            status: 2,
            ..Default::default()
        })
        .collect();
    ui.set_rows(slint::ModelRc::from(Rc::new(VecModel::from(rows))));
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(W as u32, H as u32));
    let mut pixels = vec![slint::Rgb8Pixel::default(); W * H];
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, W);
        });
    }
    let error = ui.global::<Theme>().get_error();
    let is_error = |p: &slint::Rgb8Pixel| {
        p.r.abs_diff(error.red()) as u32
            + p.g.abs_diff(error.green()) as u32
            + p.b.abs_diff(error.blue()) as u32
            <= 60
    };
    let painted: Vec<usize> = (0..H)
        .filter(|y| pixels[y * W..(y + 1) * W].iter().any(is_error))
        .collect();
    let span = painted.last().unwrap() - painted.first().unwrap();
    assert!(span >= 3 * 24, "4 filas abarcan solo {span} px");
    ui.hide().unwrap();
}
