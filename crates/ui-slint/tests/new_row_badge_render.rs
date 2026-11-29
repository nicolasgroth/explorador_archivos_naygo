// Naygo — ícono de «nuevo» junto al nombre: render headless e interacción real del puntero.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Genera `target/agent-out/lote-visual/V5/{stage}-{tema}.png` (stage = `V5_STAGE`, por defecto
// `after`) con un listado que tiene dos filas marcadas «nuevas», una seleccionada y el resto
// normales, y comprueba: (1) la fila marcada ya no se tiñe, (2) el punto cabe en su caja,
// (3) un movimiento libre del puntero (sin botón) sobre el punto abre el tooltip, (4) salir de
// él o presionar/arrastrar lo cierra.
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition,
};
use std::rc::Rc;

const W: usize = 420;
const H: usize = 210;
const ROW_H: i32 = 22;

slint::slint! {
    import { FilePanel } from "../../ui-gen/ui/file-panel.slint";
    import { Theme } from "../../ui-gen/ui/theme.slint";
    export { Theme }
    export component BadgeProbe inherits Window {
        width: 420px; height: 210px; background: Theme.panel-bg;
        in property <image> folder-icon;
        in property <image> file-icon;
        in-out property <string> tip;
        in-out property <length> tip-x;
        in-out property <length> tip-y;
        in-out property <int> tip-calls;
        FilePanel {
            x: 4px; y: 4px; width: 412px; height: 202px;
            pane-id: 0; active: true;
            segments: [{label:"D:\\",path:"D:\\"},{label:"Ejemplo",path:"D:\\Ejemplo"}];
            columns: [{kind:0,label:"Nombre",width:200px,sort-dir:1,x:0px},
                {kind:2,label:"Tamaño",width:90px,align-right:true,x:200px},
                {kind:3,label:"Fecha",width:100px,x:290px}];
            rows: [
                {name:"Proyectos",is-dir:true,icon:root.folder-icon,cells:["Proyectos","", "2026-09-09"]},
                {name:"seleccionado.txt",selected:true,focused:true,icon:root.file-icon,cells:["seleccionado.txt","1.2 KB","2026-09-09"]},
                {name:"archivo nuevo.txt",highlight:true,icon:root.file-icon,cells:["archivo nuevo.txt","3.4 KB","2026-09-09"]},
                {name:"fila alternada.txt",icon:root.file-icon,cells:["fila alternada.txt","5.6 KB","2026-09-09"]},
                {name:"otro nuevo.txt",highlight:true,icon:root.file-icon,cells:["otro nuevo.txt","7.8 KB","2026-09-09"]}
            ];
            footer-text: "5 elementos"; footer-disk-text: "12 GB libres";
            new-row-tip(id, pos) => { root.tip-calls += 1; return "Nuevo · llegó hace 2 min"; }
            hover-tip(t, x, y) => { root.tip = t; root.tip-x = x; root.tip-y = y; }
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

type Pixels = Vec<slint::Rgb8Pixel>;

fn render(window: &MinimalSoftwareWindow) -> Pixels {
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut pixels = vec![slint::Rgb8Pixel::default(); W * H];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, W);
    });
    pixels
}

/// Ícono real de un set embebido; si el set no existe, un cuadro plano.
fn set_icon(set: &str, key: naygo_core::icon_kind::IconKey) -> slint::Image {
    let bytes = naygo_core::icons::bytes_for_id(set, key);
    match image::load_from_memory(&bytes) {
        Ok(decoded) => {
            let rgba = decoded.to_rgba8();
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
            );
            slint::Image::from_rgba8(buffer)
        }
        Err(_) => {
            let mut flat = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(16, 16);
            flat.make_mut_slice()
                .fill(slint::Rgba8Pixel::new(40, 140, 210, 255));
            slint::Image::from_rgba8(flat)
        }
    }
}

/// Cajas (min_x, min_y, max_x, max_y) de los grupos de píxeles EXACTAMENTE del color `rgb` en la
/// columna Name (x < 70) por debajo de la cabecera (y >= 56).
fn accent_boxes(pixels: &Pixels, rgb: [u8; 3]) -> Vec<(i32, i32, i32, i32)> {
    let mut boxes: Vec<(i32, i32, i32, i32)> = Vec::new();
    for y in 56..H as i32 {
        for x in 0..70i32 {
            let p = pixels[y as usize * W + x as usize];
            if [p.r, p.g, p.b] != rgb {
                continue;
            }
            match boxes
                .iter_mut()
                .find(|b| y - b.3 <= 2 && x >= b.0 - 3 && x <= b.2 + 3)
            {
                Some(b) => {
                    b.0 = b.0.min(x);
                    b.1 = b.1.min(y);
                    b.2 = b.2.max(x);
                    b.3 = b.3.max(y);
                }
                None => boxes.push((x, y, x, y)),
            }
        }
    }
    boxes
}

fn move_to(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    window.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(x, y),
    });
    slint::platform::update_timers_and_animations();
}

#[test]
fn new_rows_show_a_badge_instead_of_a_painted_row() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = BadgeProbe::new().unwrap();
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(W as u32, H as u32));
    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V5");
    std::fs::create_dir_all(&out).unwrap();
    let stage = std::env::var("V5_STAGE").unwrap_or_else(|_| "after".into());
    use naygo_core::icon_kind::{FileCategory, IconKey};
    for (theme_id, set) in [("dark-blue", "flat-color"), ("isgroth-nieve", "fluent")] {
        let theme = catalog.get(&naygo_core::theme::ThemeId(theme_id.to_string()));
        theme_apply::apply(&ui, theme);
        ui.set_folder_icon(set_icon(set, IconKey::Folder));
        ui.set_file_icon(set_icon(set, IconKey::File(FileCategory::Document)));
        ui.set_tip(Default::default());
        ui.set_tip_calls(0);
        let pixels = render(&window);
        // Se guarda ampliada 3x (vecino más cercano) para que el punto de 9 px se aprecie.
        let mut bytes = Vec::with_capacity(W * 3 * H * 3 * 3);
        for y in 0..H * 3 {
            for x in 0..W * 3 {
                let p = pixels[(y / 3) * W + x / 3];
                bytes.extend_from_slice(&[p.r, p.g, p.b]);
            }
        }
        image::save_buffer(
            out.join(format!("{stage}-{theme_id}.png")),
            &bytes,
            (W * 3) as u32,
            (H * 3) as u32,
            image::ColorType::Rgb8,
        )
        .unwrap();
        if stage != "after" {
            continue;
        }

        let accent = theme.icon_accent;
        let boxes = accent_boxes(&pixels, [accent.r, accent.g, accent.b]);
        assert_eq!(
            boxes.len(),
            2,
            "{theme_id}: un punto por fila marcada: {boxes:?}"
        );
        let (a, b) = (boxes[0], boxes[1]);
        for bx in [a, b] {
            assert!(
                bx.2 - bx.0 <= 10 && bx.3 - bx.1 <= 10,
                "{theme_id}: el punto cabe en ~9 px: {bx:?}"
            );
        }
        assert_eq!(a.0, b.0, "{theme_id}: misma columna en ambas filas");
        assert_eq!(
            b.1 - a.1,
            ROW_H * 2,
            "{theme_id}: filas 2 y 4, 44 px de distancia"
        );

        // (1) La fila marcada ya no se tiñe: a la derecha del nombre (x=160) su fondo es el de las
        // filas normales de la misma paridad (0 y 4 del listado frente a la 2).
        let cy = a.1;
        let at = |y: i32| {
            let p = pixels[y as usize * W + 160];
            [p.r, p.g, p.b]
        };
        assert_eq!(
            at(cy),
            at(cy - 2 * ROW_H),
            "{theme_id}: fila marcada sin tinte"
        );
        assert_eq!(
            at(cy),
            at(cy + 2 * ROW_H),
            "{theme_id}: fila marcada sin tinte"
        );

        // (3) Movimiento libre (sin botón) sobre el punto: abre el tooltip, calculado una vez.
        let (px, py) = (
            (a.0 + a.2) as f32 / 2.0 + 0.5,
            (a.1 + a.3) as f32 / 2.0 + 0.5,
        );
        move_to(&window, px, py);
        assert_eq!(
            ui.get_tip(),
            "Nuevo · llegó hace 2 min",
            "{theme_id}: tooltip al hover"
        );
        assert_eq!(ui.get_tip_calls(), 1);
        assert!(
            (ui.get_tip_x() - px).abs() <= 6.0,
            "{theme_id}: el tooltip se ancla al punto"
        );
        move_to(&window, px + 0.5, py + 0.5);
        assert_eq!(
            ui.get_tip_calls(),
            1,
            "{theme_id}: no se recalcula mientras sigue encima"
        );
        // Sobre el nombre de la misma fila: se cierra.
        move_to(&window, px + 60.0, py);
        assert_eq!(
            ui.get_tip(),
            "",
            "{theme_id}: salir del punto cierra el tooltip"
        );
        // Sobre una fila NO marcada, a la misma x: no hay tooltip.
        move_to(&window, px, py + ROW_H as f32);
        assert_eq!(ui.get_tip(), "", "{theme_id}: fila sin marca, sin tooltip");

        // (4) Presionar y arrastrar sobre el punto cierra el tooltip y no lo reabre.
        move_to(&window, px, py);
        assert_eq!(ui.get_tip(), "Nuevo · llegó hace 2 min");
        window.dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(px, py),
            button: PointerEventButton::Left,
        });
        assert_eq!(ui.get_tip(), "", "{theme_id}: presionar cierra el tooltip");
        move_to(&window, px + 8.0, py);
        move_to(&window, px + 30.0, py);
        assert_eq!(ui.get_tip(), "", "{theme_id}: arrastrando no hay tooltip");
        window.dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(px + 30.0, py),
            button: PointerEventButton::Left,
        });
        // Volver a entrar al punto y salir del panel cierra el tooltip.
        move_to(&window, px, py);
        window.dispatch_event(WindowEvent::PointerExited);
        slint::platform::update_timers_and_animations();
        assert_eq!(
            ui.get_tip(),
            "",
            "{theme_id}: salir del panel cierra el tooltip"
        );
    }
    ui.hide().unwrap();
}
