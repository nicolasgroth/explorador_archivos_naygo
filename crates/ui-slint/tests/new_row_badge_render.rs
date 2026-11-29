// Naygo — render headless del ícono de «nuevo» junto al nombre (sin pintar la fila).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Genera `target/agent-out/lote-visual/V5/{stage}-{tema}.png` (stage = `V5_STAGE`, por defecto
// `after`) con un listado que tiene una fila marcada «nueva», una seleccionada y el resto normales.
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
    export component BadgeProbe inherits Window {
        width: 420px; height: 210px; background: Theme.panel-bg;
        in property <image> sample-icon;
        FilePanel {
            x: 4px; y: 4px; width: 412px; height: 202px;
            pane-id: 0; active: true;
            segments: [{label:"D:\\",path:"D:\\"},{label:"Ejemplo",path:"D:\\Ejemplo"}];
            columns: [{kind:0,label:"Nombre",width:200px,sort-dir:1,x:0px},
                {kind:2,label:"Tamaño",width:90px,align-right:true,x:200px},
                {kind:3,label:"Fecha",width:100px,x:290px}];
            rows: [
                {name:"Proyectos",is-dir:true,icon:root.sample-icon,cells:["Proyectos","", "2026-09-09"]},
                {name:"seleccionado.txt",selected:true,focused:true,icon:root.sample-icon,cells:["seleccionado.txt","1.2 KB","2026-09-09"]},
                {name:"archivo nuevo.txt",highlight:true,icon:root.sample-icon,cells:["archivo nuevo.txt","3.4 KB","2026-09-09"]},
                {name:"fila alternada.txt",icon:root.sample-icon,cells:["fila alternada.txt","5.6 KB","2026-09-09"]},
                {name:"otro nuevo.txt",highlight:true,icon:root.sample-icon,cells:["otro nuevo.txt","7.8 KB","2026-09-09"]}
            ];
            footer-text: "5 elementos"; footer-disk-text: "12 GB libres";
            new-row-tip(id, pos) => { return "Nuevo · llegó hace 2 min"; }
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
fn new_rows_show_a_badge_instead_of_a_painted_row() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = BadgeProbe::new().unwrap();
    let mut icon = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(16, 16);
    for pixel in icon.make_mut_slice().iter_mut() {
        *pixel = slint::Rgba8Pixel::new(40, 140, 210, 255);
    }
    ui.set_sample_icon(slint::Image::from_rgba8(icon));
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(420, 210));
    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V5");
    std::fs::create_dir_all(&out).unwrap();
    let stage = std::env::var("V5_STAGE").unwrap_or_else(|_| "after".into());
    for theme_id in ["dark-blue", "isgroth-nieve"] {
        let theme = catalog.get(&naygo_core::theme::ThemeId(theme_id.to_string()));
        theme_apply::apply(&ui, theme);
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        let mut pixels = vec![slint::Rgb8Pixel::default(); 420 * 210];
        window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, 420);
        });
        // Se guarda ampliada 3x (vecino más cercano) para que el destello de 9 px se aprecie.
        let mut bytes = Vec::with_capacity(1260 * 630 * 3);
        for y in 0..630usize {
            for x in 0..1260usize {
                let p = pixels[(y / 3) * 420 + x / 3];
                bytes.extend_from_slice(&[p.r, p.g, p.b]);
            }
        }
        image::save_buffer(
            out.join(format!("{stage}-{theme_id}.png")),
            &bytes,
            1260,
            630,
            image::ColorType::Rgb8,
        )
        .unwrap();
        if stage == "after" {
            // La fila marcada ya NO se tiñe: su fondo (lejos del nombre) es el de una fila normal.
            let accent = theme.icon_accent;
            let count = pixels
                .iter()
                .filter(|p| p.r == accent.r && p.g == accent.g && p.b == accent.b)
                .count();
            assert!(
                count >= 8,
                "{theme_id}: el destello en icon-accent debe verse ({count} px)"
            );
        }
    }
    ui.hide().unwrap();
}
