// Naygo — evidencia visual del contraste acotado (V7): fila seleccionada, fichas del breadcrumb y
// campo del editor de ruta, con el renderer software. Etiqueta de salida por V7_LABEL.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, WindowAdapter,
    },
    ComponentHandle,
};
use std::rc::Rc;

slint::slint! {
    import { FilePanel } from "../../ui-gen/ui/file-panel.slint";
    import { Theme } from "../../ui-gen/ui/theme.slint";
    export { Theme }
    export { Tr } from "../../ui-gen/ui/i18n.slint";
    export component ContrastProbe inherits Window {
        width: 820px; height: 230px; background: Theme.panel-bg;
        in property <image> sample-icon;
        for editing-panel[i] in [false, true]: FilePanel {
            x: 8px + i * 406px; y: 8px; width: 398px; height: 214px;
            pane-id: i; active: true; editing: editing-panel; edit-text: "D:/Ejemplo/Carpeta";
            segments: [{label:"D:\\",path:"D:\\",root:true},{label:"Ejemplo",path:"D:/Ejemplo"},{label:"Carpeta",path:"D:/Ejemplo/Carpeta"}];
            columns: [{kind:0,label:"Nombre",width:175px,sort-dir:1},
                {kind:2,label:"Tamaño",width:85px,align-right:true},
                {kind:3,label:"Fecha",width:100px}];
            rows: [
                {name:"Proyectos",is-dir:true,icon:root.sample-icon,cells:["Proyectos","", "2026-09-09"]},
                {name:"seleccionado.txt",selected:true,focused:true,icon:root.sample-icon,cells:["seleccionado.txt","1.2 KB","2026-09-09"]},
                {name:"fila alternada.txt",icon:root.sample-icon,cells:["fila alternada.txt","5.6 KB","2026-09-09"]},
                {name:"otro.txt",icon:root.sample-icon,cells:["otro.txt","7.8 KB","2026-09-09"]}
            ];
            footer-text: "4 elementos"; footer-disk-text: "12 GB libres";
        }
    }
}
#[path = "../src/theme_apply.rs"]
mod theme_apply;
struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

#[test]
fn renders_contrast_evidence() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = ContrastProbe::new().unwrap();
    let mut icon = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(16, 16);
    for pixel in icon.make_mut_slice().iter_mut() {
        *pixel = slint::Rgba8Pixel::new(220, 145, 30, 255);
    }
    ui.set_sample_icon(slint::Image::from_rgba8(icon));
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(820, 230));
    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let label = std::env::var("V7_LABEL").unwrap_or_else(|_| "after".into());
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V7");
    std::fs::create_dir_all(&out).unwrap();
    for id in ["dark-blue", "isgroth-nieve"] {
        let theme = catalog.get(&naygo_core::theme::ThemeId::new(id));
        theme_apply::apply(&ui, theme);
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        let mut pixels = vec![slint::Rgb8Pixel::default(); 820 * 230];
        window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, 820);
        });
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        image::save_buffer(
            out.join(format!("{label}-{id}.png")),
            &bytes,
            820,
            230,
            image::ColorType::Rgb8,
        )
        .unwrap();
    }
    ui.hide().unwrap();
}
