// Naygo — Propiedades: valores completos (expandir, tooltip) y copiar.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//! Comprueba, con un reloj simulado y punteros sintéticos, que en el inspector:
//! un clic expande/colapsa SOLO la fila clicada; pasar el mouse (sin botón) muestra el ícono de
//! copiar y publica el tooltip con el valor completo; el ícono copia el valor completo; y que el
//! overlay de tooltip crece a varias líneas sin salirse de la ventana. Además guarda PNG de
//! evidencia en `target/agent-out/lote-visual/V6/`.
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition,
};
use std::{cell::Cell, cell::RefCell, rc::Rc, time::Duration};

slint::slint! {
    import { InspectorPanel, PropRow } from "../../ui-gen/ui/inspector-panel.slint";
    import { TooltipOverlay } from "../../ui-gen/ui/tooltip-overlay.slint";
    import { InspectorVm } from "../../ui-gen/ui/types.slint";
    export { Theme } from "../../ui-gen/ui/theme.slint";
    export { Tr } from "../../ui-gen/ui/i18n.slint";
    export { InspectorVm } from "../../ui-gen/ui/types.slint";
    export component ValuesProbe inherits Window {
        width: 380px; height: 330px;
        in property <InspectorVm> info;
        in-out property <string> tip;
        in-out property <length> tip-x;
        in-out property <length> tip-y;
        callback copied(string);
        callback focused();
        out property <bool> a-expanded: row-a.expanded;
        out property <bool> b-expanded: row-b.expanded;
        out property <bool> a-truncated: row-a.truncated;
        out property <length> a-h: row-a.shown-h;
        out property <length> b-h: row-b.shown-h;
        out property <length> tip-box-w: overlay.box-w;
        out property <length> tip-box-h: overlay.box-h;
        out property <length> tip-box-y: overlay.box-y;
        out property <length> tip-box-x: overlay.box-x;
        InspectorPanel {
            x: 0px; y: 0px; width: 380px; height: 160px;
            info: root.info;
            copy-text(t) => { root.copied(t); }
            focus-pane() => { root.focused(); }
            hover-tip(t, x, y) => { root.tip = t; root.tip-x = x; root.tip-y = y; }
        }
        VerticalLayout {
            x: 0px; y: 170px; width: 380px; height: 100px;
            row-a := PropRow {
                label: "A"; value: "C:\\Users\\alguien\\Documentos\\Proyectos\\Naygo\\carpeta-muy-larga\\otra-carpeta\\archivo-con-nombre-extenso-de-prueba.txt";
                hover-tip(t, x, y) => { root.tip = t; root.tip-x = x; root.tip-y = y; }
                copy-text(t) => { root.copied(t); }
            }
            row-b := PropRow {
                label: "B"; value: "C:\\Users\\alguien\\Documentos\\Proyectos\\Naygo\\carpeta-muy-larga\\otra-carpeta\\archivo-con-nombre-extenso-de-prueba.txt";
                hover-tip(t, x, y) => { root.tip = t; root.tip-x = x; root.tip-y = y; }
                copy-text(t) => { root.copied(t); }
            }
        }
        overlay := TooltipOverlay {
            x: 0px; y: 0px; width: root.width; height: root.height;
            text: root.tip; anchor-x: root.tip-x; anchor-y: root.tip-y;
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

const W: usize = 380;
const H: usize = 330;
// Centro vertical de la primera línea de las filas A y B, columna del valor y del ícono de copiar.
const VALUE_X: f32 = 150.0;
const COPY_X: f32 = 360.0;
const ROW_A_Y: f32 = 180.0;
const ROW_B_Y: f32 = 202.0;
const LONG_PATH: &str = "C:\\Users\\alguien\\Documentos\\Proyectos\\Naygo\\carpeta-muy-larga\\otra-carpeta\\archivo-con-nombre-extenso-de-prueba.txt";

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

#[test]
fn inspector_values_expand_tooltip_and_copy() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let clock = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(Headless {
        window: window.clone(),
        clock: clock.clone(),
    }))
    .unwrap();
    let ui = ValuesProbe::new().unwrap();
    let copied: Rc<RefCell<Vec<String>>> = Rc::default();
    ui.on_copied({
        let copied = copied.clone();
        move |t| copied.borrow_mut().push(t.to_string())
    });
    let focused = Rc::new(Cell::new(0));
    ui.on_focused({
        let focused = focused.clone();
        move || focused.set(focused.get() + 1)
    });
    ui.set_info(InspectorVm {
        present: true,
        name: "archivo-con-nombre-extenso-de-prueba.txt".into(),
        kind: "Documento de texto".into(),
        path: LONG_PATH.into(),
        size: "12 KB".into(),
        modified: "2026-11-24 10:00".into(),
        created: "2026-11-20 09:00".into(),
        is_dir: false,
        size_calc: "".into(),
        meta: slint::ModelRc::default(),
        meta_loading: false,
        has_provenance: false,
    });
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(W as u32, H as u32));

    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V6");
    std::fs::create_dir_all(&out).unwrap();
    let stage = std::env::var("V6_STAGE").unwrap_or_else(|_| "after".into());

    let advance = |ms: u64| {
        clock.set(clock.get() + Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
    };
    let hover = |x: f32, y: f32| {
        // Movimiento SIN botón apretado: es lo que dispara el hover real.
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
        advance(10);
    };
    let click = |x: f32, y: f32| {
        let position = LogicalPosition::new(x, y);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        window.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        advance(10);
    };

    for theme_id in ["dark-blue", "isgroth-nieve"] {
        let theme = catalog.get(&naygo_core::theme::ThemeId(theme_id.to_string()));
        theme_apply::apply(&ui, theme);
        // Reposo: ambas filas cortadas a una línea.
        hover(5.0, 320.0);
        let _ = render(&window);
        assert!(ui.get_a_truncated(), "el valor largo debe estar cortado");
        assert!(!ui.get_a_expanded() && !ui.get_b_expanded());
        let one_line = ui.get_a_h();
        assert_eq!(ui.get_tip().as_str(), "");
        save(
            &out.join(format!("{stage}-{theme_id}-1-cortado.png")),
            &render(&window),
        );

        // Hover (sin botón) sobre la fila A: tooltip con el valor completo + ícono de copiar.
        hover(VALUE_X, ROW_A_Y);
        let hovered = render(&window);
        assert_eq!(
            ui.get_tip().as_str(),
            LONG_PATH,
            "tooltip con el valor completo"
        );
        assert!(ui.get_tip_box_h() > 22.0, "el tooltip admite varias líneas");
        assert!(ui.get_tip_box_w() <= 420.5, "ancho máximo del tooltip");
        let bx = ui.get_tip_box_x();
        let by = ui.get_tip_box_y();
        assert!(bx >= 3.5 && bx + ui.get_tip_box_w() <= W as f32 - 3.5);
        assert!(by >= 3.5 && by + ui.get_tip_box_h() <= H as f32 - 3.5);
        save(
            &out.join(format!("{stage}-{theme_id}-2-hover-tooltip-icono.png")),
            &hovered,
        );
        // El ícono de copiar se dibuja solo con el hover: la columna de la derecha cambia.
        hover(5.0, 320.0);
        let idle = render(&window);
        let col_diff = |a: &[slint::Rgb8Pixel], b: &[slint::Rgb8Pixel]| {
            let mut n = 0;
            for y in (ROW_A_Y as usize - 8)..(ROW_A_Y as usize + 8) {
                for x in (COPY_X as usize - 8)..(COPY_X as usize + 8) {
                    if a[y * W + x] != b[y * W + x] {
                        n += 1;
                    }
                }
            }
            n
        };
        hover(COPY_X, ROW_A_Y);
        let on_icon = render(&window);
        assert!(
            col_diff(&idle, &on_icon) > 10,
            "{theme_id}: el ícono de copiar no aparece con el mouse en la fila"
        );
        save(
            &out.join(format!("{stage}-{theme_id}-3-icono-copiar.png")),
            &on_icon,
        );

        // Copiar: el ícono llama al callback con el valor COMPLETO (no el cortado).
        let before = copied.borrow().len();
        click(COPY_X, ROW_A_Y);
        assert_eq!(copied.borrow().len(), before + 1);
        assert_eq!(copied.borrow().last().unwrap().as_str(), LONG_PATH);
        assert!(!ui.get_a_expanded(), "copiar no expande la fila");

        // Clic en el valor de A: expande SOLO A (hasta 6 líneas), ajuste en cualquier carácter.
        click(VALUE_X, ROW_A_Y);
        assert!(ui.get_a_expanded(), "el clic expande la fila A");
        assert!(!ui.get_b_expanded(), "B no se toca");
        assert!(ui.get_a_h() > one_line, "A ocupa más de una línea");
        assert!(ui.get_a_h() <= one_line * 6.0 + 1.0, "tope de 6 líneas");
        assert_eq!(ui.get_b_h(), one_line, "B sigue en una línea");
        assert_eq!(
            ui.get_tip().as_str(),
            "",
            "expandida: sin tooltip redundante"
        );
        hover(5.0, 320.0);
        save(
            &out.join(format!("{stage}-{theme_id}-4-expandido.png")),
            &render(&window),
        );

        // Otro clic la vuelve a una línea.
        click(VALUE_X, ROW_A_Y);
        assert!(!ui.get_a_expanded());
        assert_eq!(ui.get_a_h(), one_line);

        // Clic en B expande solo B.
        click(VALUE_X, ROW_B_Y);
        assert!(ui.get_b_expanded() && !ui.get_a_expanded());
        click(VALUE_X, ROW_B_Y);
        assert!(!ui.get_b_expanded());
        hover(5.0, 320.0);
    }
    ui.hide().unwrap();
}
