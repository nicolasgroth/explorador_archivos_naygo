// Naygo — evidencia visual y medidas del panel de operaciones compacto (V8): tarjeta en curso,
// historial plegable y reparto del alto, con el renderer software. Etiqueta de salida por V8_LABEL.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, WindowAdapter,
    },
    ComponentHandle, Model, VecModel,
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
        in property <[OpRowVm]> history;
        in-out property <bool> folded;
        OpsPanel {
            width: 100%; height: 100%; active: true;
            history-folded <=> root.folded;
            running-rows: root.running; running-count: root.running.length;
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

fn running_row() -> OpRowVm {
    OpRowVm {
        index: 1,
        label: "Copiar 120 elementos".into(),
        percent: 42.0,
        status: "en curso…".into(),
        running: true,
        bytes_done: "8,2 GB".into(),
        bytes_total: "100 GB".into(),
        files_done: 37,
        files_total: 120,
        current_file: "informe-anual-2026-version-final.pdf".into(),
        speed: "123 MB/s".into(),
        speed_peak: "126 MB/s".into(),
        eta: "11:08".into(),
        elapsed: "01:48".into(),
        kind: 0,
        op_kind: 0,
        file_position: "Archivo 38 de 120".into(),
        skip_id: 38,
        offers_skip: true,
        skipped_note: "Saltados: 2".into(),
        current_folder: "Informes\\2026".into(),
        finished_1: "presupuesto-q3.xlsx".into(),
        finished_2: "acta-reunion-octubre.docx".into(),
        finished_3: "logo.png".into(),
        ..Default::default()
    }
}

/// Alto (px) de la tarjeta en curso a 600 px de ancho ANTES de V8, medido con este mismo test
/// (`V8_LABEL=before`, sobre d5589ce7) y el mismo criterio (`tallest_run`, con historial debajo).
const CARD_HEIGHT_BEFORE_600: usize = 236;

fn history_rows() -> Vec<OpRowVm> {
    (0..6)
        .map(|i| OpRowVm {
            index: 10 + i,
            label: format!("Copiar {} elementos", 3 + i).into(),
            status: "hecho: 3 copiados, 0 saltados, 0 fallidos".into(),
            kind: 2,
            op_kind: i % 3,
            when: format!("29-11-2026 10:{:02}", 10 + i).into(),
            files_summary: if i % 2 == 0 {
                "foto.jpg, nota.txt".into()
            } else {
                "".into()
            },
            has_file_list: i % 2 == 1,
            known_files: if i % 2 == 1 { 5 } else { 0 },
            skipped_note: if i < 2 {
                "Saltados: respaldo-completo-2025.zip, grabacion-reunion.mp4, …".into()
            } else {
                "".into()
            },
            ..Default::default()
        })
        .collect()
}

/// Alto (px) del bloque contiguo más largo de filas que contienen el color `bg` entre `x0..x1`:
/// mide la tarjeta en curso, la única superficie `row-bg` de la escena de medición.
fn tallest_run(
    pixels: &[slint::Rgb8Pixel],
    width: usize,
    x0: usize,
    x1: usize,
    bg: slint::Rgb8Pixel,
) -> usize {
    let height = pixels.len() / width;
    let (mut best, mut run) = (0, 0);
    for y in 0..height {
        let row = &pixels[y * width..(y + 1) * width];
        if row[x0..x1].contains(&bg) {
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
    }
    best
}

fn render(ui: &OpsProbe, window: &MinimalSoftwareWindow, w: u32, h: u32) -> Vec<slint::Rgb8Pixel> {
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
    pixels
}

fn save(pixels: &[slint::Rgb8Pixel], w: u32, h: u32, path: &std::path::Path) {
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(path, &bytes, w, h, image::ColorType::Rgb8).unwrap();
}

#[test]
fn renders_ops_panel_evidence() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = OpsProbe::new().unwrap();
    let running = Rc::new(VecModel::from(vec![running_row()]));
    let history = Rc::new(VecModel::from(history_rows()));
    ui.set_running(slint::ModelRc::from(running.clone()));
    ui.set_history(slint::ModelRc::from(history.clone()));
    ui.show().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let label = std::env::var("V8_LABEL").unwrap_or_else(|_| "after".into());
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V8");
    std::fs::create_dir_all(&out).unwrap();
    for id in ["dark-blue", "isgroth-nieve"] {
        let theme = catalog.get(&naygo_core::theme::ThemeId::new(id));
        theme_apply::apply(&ui, theme);
        for w in [220u32, 280, 420, 640] {
            let pixels = render(&ui, &window, w, 560);
            save(&pixels, w, 560, &out.join(format!("{label}-{id}-{w}.png")));
            // Historial plegado: solo el encabezado «Historial reciente (N)».
            ui.set_folded(true);
            let pixels = render(&ui, &window, w, 560);
            save(
                &pixels,
                w,
                560,
                &out.join(format!("{label}-{id}-{w}-folded.png")),
            );
            ui.set_folded(false);
        }
        // Poco alto: el historial debe seguir a la vista.
        let pixels = render(&ui, &window, 420, 300);
        save(
            &pixels,
            420,
            300,
            &out.join(format!("{label}-{id}-420-short.png")),
        );
        // Muy poco alto (200 px): el encabezado del historial y su primera fila siguen a la vista.
        // La primera fila se marca con errores: su «!» (color `error-text`, a la izquierda) es la
        // prueba de que la fila se pinta dentro de la ventana.
        let first = history.row_data(0).unwrap();
        history.set_row_data(
            0,
            OpRowVm {
                has_errors: true,
                ..first.clone()
            },
        );
        let pixels = render(&ui, &window, 420, 200);
        save(
            &pixels,
            420,
            200,
            &out.join(format!("{label}-{id}-420-200.png")),
        );
        let error = ui.global::<Theme>().get_error_text();
        let near_error = |p: &slint::Rgb8Pixel| {
            (p.r as i32 - error.red() as i32).abs()
                + (p.g as i32 - error.green() as i32).abs()
                + (p.b as i32 - error.blue() as i32).abs()
                <= 60
        };
        let row_visible =
            (0..200usize).any(|y| pixels[y * 420 + 8..y * 420 + 40].iter().any(near_error));
        assert!(
            row_visible,
            "{id}: a 420×200 la primera fila del historial debe verse"
        );
        history.set_row_data(0, first);
    }

    // Medición: la tarjeta en curso a 600 px de ancho, con historial debajo (alto natural).
    let theme = catalog.get(&naygo_core::theme::ThemeId::new("dark-blue"));
    theme_apply::apply(&ui, theme);
    let bg = ui.global::<Theme>().get_row_bg();
    let bg = slint::Rgb8Pixel::new(bg.red(), bg.green(), bg.blue());
    let pixels = render(&ui, &window, 600, 560);
    let card_h = tallest_run(&pixels, 600, 10, 300, bg);
    eprintln!("V8 {label}: alto de la tarjeta en curso a 600 px = {card_h} px");
    save(
        &pixels,
        600,
        560,
        &out.join(format!("{label}-measure-600.png")),
    );
    history.set_vec(Vec::new());
    let pixels = render(&ui, &window, 600, 560);
    let alone_h = tallest_run(&pixels, 600, 10, 300, bg);
    eprintln!("V8 {label}: sin historial = {alone_h} px");
    assert!(
        card_h * 2 <= CARD_HEIGHT_BEFORE_600,
        "la tarjeta en curso a 600 px mide {card_h} px; debe ser <= {} px (la mitad de antes)",
        CARD_HEIGHT_BEFORE_600 / 2
    );
    // Sin historial la tarjeta NO se estira: mide lo mismo que con historial debajo.
    assert_eq!(
        alone_h, card_h,
        "la tarjeta no debe estirarse para llenar el panel"
    );
    assert!(running.row_count() == 1);
    ui.hide().unwrap();
}
