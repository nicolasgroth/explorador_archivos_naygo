// Naygo — el avance del panel de Operaciones se ve a cualquier tamaño: una y varias copias, con y
// sin historial, dibujado con el renderer por software. Deja las imágenes en target/agent-out.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use naygo_core::theme::contrast::{
    accent_text_of, contrast_ratio, error_text_of, icon_accent_of, mix, CONTROL_MIN_CONTRAST,
    TEXT_MIN_CONTRAST,
};
use naygo_core::theme::{ThemeCatalog, ThemeId};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, ModelRc, VecModel,
};
use std::rc::Rc;

slint::slint! {
    import { OpsPanel } from "../../ui-gen/ui/ops-panel.slint";
    import { OpRowVm } from "../../ui-gen/ui/types.slint";
    import { Theme } from "../../ui-gen/ui/theme.slint";
    export { Theme, OpRowVm }
    export { Tr } from "../../ui-gen/ui/i18n.slint";
    export component OpsProbe inherits Window {
        in property <length> w: 640px;
        in property <length> h: 560px;
        width: root.w; height: root.h;
        background: Theme.active-panel-bg;
        in property <[OpRowVm]> running;
        in property <[OpRowVm]> queued;
        in property <[OpRowVm]> history;
        out property <bool> history-shown: panel.history-shown;
        panel := OpsPanel {
            width: 100%; height: 100%; active: true;
            running-rows: root.running; running-count: root.running.length;
            queued-rows: root.queued; queued-count: root.queued.length;
            history-rows: root.history; history-count: root.history.length;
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

fn running_row(index: i32, percent: f32) -> OpRowVm {
    OpRowVm {
        index,
        percent,
        running: true,
        current_file: "informe-anual-2026-version-final.pdf".into(),
        size_text: "8,2 GB de 19,5 GB".into(),
        activity: "123 MB/s  ·  quedan 11:08".into(),
        eta: "11:08".into(),
        detail: "Archivo 38 de 120  ·  Saltados: 2  ·  Informes\\2026".into(),
        extra: "pico 126 MB/s  ·  lleva 01:48".into(),
        skip_id: 38,
        offers_skip: true,
        ..Default::default()
    }
}

fn history_rows() -> Vec<OpRowVm> {
    (0..20)
        .map(|i| OpRowVm {
            index: 10 + i,
            label: format!("Copiar {} elementos", 3 + i).into(),
            status: "hecho: 3 copiados, 0 saltados, 0 fallidos".into(),
            kind: 2,
            when: format!("29-11-2026 10:{:02}", 10 + i).into(),
            files_summary: if i % 2 == 0 { "foto.jpg" } else { "" }.into(),
            has_file_list: i % 2 == 1,
            known_files: if i % 2 == 1 { 5 } else { 0 },
            ..Default::default()
        })
        .collect()
}

fn rows(rows: Vec<OpRowVm>) -> ModelRc<OpRowVm> {
    ModelRc::new(VecModel::from(rows))
}

struct Picture {
    pixels: Vec<slint::Rgb8Pixel>,
    width: usize,
}

impl Picture {
    /// Largo en px de cada línea de avance a la vista, de arriba abajo. La línea es el único trazo
    /// del color de acento que parte junto al borde izquierdo del panel.
    fn progress_lines(&self, accent: slint::Rgb8Pixel) -> Vec<usize> {
        // Pasado el redondeo de la esquina: 5 px de margen + 6 px de radio.
        const START: usize = 12;
        let mut lines = Vec::new();
        let mut previous = false;
        for row in self.pixels.chunks_exact(self.width) {
            let length = row[START..].iter().take_while(|p| **p == accent).count();
            if length > 0 && !previous {
                lines.push(length + START - 5);
            }
            previous = length > 0;
        }
        lines
    }
}

fn render(ui: &OpsProbe, window: &MinimalSoftwareWindow, w: u32, h: u32, name: &str) -> Picture {
    ui.set_w(w as f32);
    ui.set_h(h as f32);
    window.set_size(slint::PhysicalSize::new(w, h));
    let mut pixels = vec![slint::Rgb8Pixel::default(); (w * h) as usize];
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, w as usize);
        });
    }
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/agent-out/ops");
    std::fs::create_dir_all(&out).unwrap();
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(
        out.join(format!("{name}-{w}x{h}.png")),
        &bytes,
        w,
        h,
        image::ColorType::Rgb8,
    )
    .unwrap();
    Picture {
        pixels,
        width: w as usize,
    }
}

/// Las líneas de avance dibujadas corresponden a `percents`, con 2 px de tolerancia.
fn assert_lines(picture: &Picture, accent: slint::Rgb8Pixel, percents: &[f32], case: &str) {
    let lines = picture.progress_lines(accent);
    assert_eq!(lines.len(), percents.len(), "{case}: líneas {lines:?}");
    let row_width = (picture.width - 10) as f32;
    for (line, percent) in lines.iter().zip(percents) {
        let expected = row_width * percent / 100.0;
        assert!(
            (*line as f32 - expected).abs() <= 2.0,
            "{case}: {percent} % mide {line} px, debía medir {expected}"
        );
    }
}

fn accent_of(ui: &OpsProbe) -> slint::Rgb8Pixel {
    let accent = ui.global::<Theme>().get_accent();
    slint::Rgb8Pixel::new(accent.red(), accent.green(), accent.blue())
}

fn probe() -> (OpsProbe, Rc<MinimalSoftwareWindow>) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = OpsProbe::new().unwrap();
    ui.set_history(rows(history_rows()));
    ui.show().unwrap();
    (ui, window)
}

/// Tamaños donde antes el historial o el recorte tapaban la barra, más uno mínimo y dos altos.
const SIZES: [(u32, u32); 8] = [
    (220, 60),
    (260, 120),
    (300, 160),
    (420, 200),
    (700, 150),
    (900, 110),
    (240, 420),
    (700, 420),
];

#[test]
fn el_avance_se_ve_a_cualquier_tamano() {
    let (ui, window) = probe();
    let tmp = tempfile::tempdir().unwrap();
    let catalog = ThemeCatalog::load(tmp.path(), &ThemeCatalog::default_id());
    for id in ["dark-blue", "isgroth-nieve"] {
        theme_apply::apply(&ui, catalog.get(&ThemeId::new(id)));
        let accent = accent_of(&ui);
        for (w, h) in SIZES {
            ui.set_queued(rows(Vec::new()));
            ui.set_running(rows(vec![running_row(1, 42.0)]));
            let picture = render(&ui, &window, w, h, &format!("{id}-una"));
            assert_lines(&picture, accent, &[42.0], &format!("{id} {w}×{h} una"));

            let percents = [42.0, 78.0, 19.0];
            ui.set_running(rows(vec![
                running_row(1, percents[0]),
                running_row(2, percents[1]),
                running_row(3, percents[2]),
            ]));
            ui.set_queued(rows(vec![OpRowVm {
                index: 4,
                kind: 1,
                label: "Copiar 12 elementos".into(),
                ..Default::default()
            }]));
            let picture = render(&ui, &window, w, h, &format!("{id}-varias"));
            // En 60 px de alto cabe una fila; en los demás, las tres.
            let visible = if h == 60 {
                &percents[..1]
            } else {
                &percents[..]
            };
            assert_lines(&picture, accent, visible, &format!("{id} {w}×{h} varias"));
        }
    }
}

/// Con poco alto el historial parte oculto; el botón lo muestra y la copia sigue a la vista.
#[test]
fn el_historial_se_guarda_con_poco_alto_y_no_tapa_el_avance() {
    let (ui, window) = probe();
    ui.set_running(rows(vec![running_row(1, 42.0)]));
    let accent = accent_of(&ui);
    render(&ui, &window, 700, 340, "alto");
    assert!(ui.get_history_shown(), "con alto de sobra se muestra solo");
    render(&ui, &window, 420, 200, "bajo");
    assert!(!ui.get_history_shown(), "con poco alto se guarda");

    let click = |x: f32, y: f32| {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    for (w, h) in [(260, 120), (300, 160), (420, 200), (700, 150)] {
        render(&ui, &window, w, h, "cerrado");
        // El botón «Historial N» va pegado a la derecha del encabezado.
        click(w as f32 - 24.0, 16.0);
        let picture = render(&ui, &window, w, h, "abierto");
        assert!(ui.get_history_shown(), "{w}×{h}: el botón lo muestra");
        assert_lines(&picture, accent, &[42.0], &format!("{w}×{h} con historial"));
        click(w as f32 - 24.0, 16.0);
        assert!(!ui.get_history_shown(), "{w}×{h}: el botón lo oculta");
    }

    // Al terminar todo, el panel no queda vacío: vuelve el historial.
    ui.set_running(rows(Vec::new()));
    render(&ui, &window, 420, 200, "terminado");
    assert!(ui.get_history_shown());
}

/// «En uso por …» va a continuación de «Revisar fallidos…», sin mover las demás filas.
#[test]
fn el_programa_que_tiene_el_archivo_no_cambia_el_alto_de_la_fila() {
    let (ui, window) = probe();
    let history = |note: &str| {
        let mut all = history_rows();
        all[0] = OpRowVm {
            index: 10,
            label: "Eliminar 1 elemento".into(),
            status: "hecho: 0 copiados, 0 saltados, 1 fallidos".into(),
            kind: 2,
            has_errors: true,
            has_file_list: true,
            in_use_note: note.into(),
            ..Default::default()
        };
        rows(all)
    };
    ui.set_history(history(""));
    let without = render(&ui, &window, 640, 300, "sin-programa");
    ui.set_history(history("En uso por Microsoft Word"));
    let with = render(&ui, &window, 640, 300, "con-programa");
    let changed: Vec<usize> = without
        .pixels
        .chunks_exact(without.width)
        .zip(with.pixels.chunks_exact(with.width))
        .enumerate()
        .filter(|(_, (before, after))| before != after)
        .map(|(y, _)| y)
        .collect();
    let (first, last) = (changed[0], changed[changed.len() - 1]);
    assert!(
        last - first < 16,
        "cambió más que una línea: {first}..{last}"
    );
}

/// El texto y la X van encima del avance: deben leerse sobre él en todos los temas de fábrica.
#[test]
fn lo_escrito_sobre_el_avance_se_lee_en_todos_los_temas() {
    let tmp = tempfile::tempdir().unwrap();
    let catalog = ThemeCatalog::load(tmp.path(), &ThemeCatalog::default_id());
    for id in catalog.available() {
        let theme = catalog.get(id);
        // Réplica del relleno de `OpRow`: el fondo de fila con una parte del color de avance.
        for (state, tint, strength) in [
            ("en curso", theme.accent, 0.3),
            ("en pausa", icon_accent_of(theme), 0.25),
        ] {
            let fill = mix(theme.row_bg, tint, strength);
            for (what, color, minimum) in [
                ("texto", theme.text, TEXT_MIN_CONTRAST),
                ("X de cancelar", error_text_of(theme), CONTROL_MIN_CONTRAST),
                (
                    "ícono de reanudar",
                    // Solo aparece en pausa.
                    if strength == 0.25 {
                        accent_text_of(theme)
                    } else {
                        theme.text
                    },
                    CONTROL_MIN_CONTRAST,
                ),
                ("ícono de saltar", theme.text_dim, CONTROL_MIN_CONTRAST),
            ] {
                let ratio = contrast_ratio(color, fill);
                assert!(
                    ratio >= minimum,
                    "{} ({state}): {what} {ratio:.2} < {minimum}",
                    id.as_str()
                );
            }
        }
    }
}
