// Naygo — breadcrumb de la barra de ruta del panel: render angosto y ancho con rutas largas y de red.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use naygo_ui_gen::{AppWindow, BreadcrumbFit, CrumbSeg, PaneVm, Theme, Tr};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, ModelRc, VecModel,
};
use std::{cell::RefCell, rc::Rc};

#[path = "../src/theme_apply.rs"]
mod theme_apply;

#[path = "../src/breadcrumb_fit.rs"]
mod breadcrumb_fit;

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

const W: usize = 1200;
const H: usize = 260;

fn render(window: &MinimalSoftwareWindow) -> Vec<slint::Rgb8Pixel> {
    let mut pixels = vec![slint::Rgb8Pixel::default(); W * H];
    for _ in 0..3 {
        window.request_redraw();
        slint::platform::update_timers_and_animations();
        window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, W);
        });
    }
    pixels
}

fn save(path: &std::path::Path, pixels: &[slint::Rgb8Pixel]) {
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(path, &bytes, W as u32, H as u32, image::ColorType::Rgb8).unwrap();
}

fn segments(path: &str) -> ModelRc<CrumbSeg> {
    let split = naygo_core::path_segments::split_segments(std::path::Path::new(path));
    let root_len = split.root_len();
    let segs: Vec<CrumbSeg> = split
        .segments
        .into_iter()
        .enumerate()
        .map(|(i, (label, p))| CrumbSeg {
            label: label.into(),
            path: p.display().to_string().into(),
            root: i < root_len,
            width: 0.0,
        })
        .collect();
    ModelRc::new(VecModel::from(segs))
}

fn pane(id: i32, x: f32, w: f32, path: &str) -> PaneVm {
    PaneVm {
        id,
        x,
        y: 0.0,
        w,
        h: 250.0,
        active: id == 0,
        title: path.rsplit('\\').next().unwrap_or(path).into(),
        segments: segments(path),
        ..Default::default()
    }
}

const PATHS: [(&str, &str); 3] = [
    (
        "larga",
        "C:\\Users\\alguien\\Documents\\Proyectos\\2026\\cliente-grande\\entregables\\final",
    ),
    ("unc", "\\\\servidor\\recurso\\Compartida\\Informes\\2026"),
    ("verbatim", "\\\\?\\C:\\Datos\\Respaldo\\Fotos"),
];

#[test]
fn breadcrumb_renders_narrow_and_wide_with_long_and_network_paths() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    breadcrumb_fit::install(&ui);
    ui.global::<Tr>()
        .set_pane_maximize("Maximizar/restaurar panel (Ctrl+Shift+M)".into());
    // Sin valor por defecto en Tr (la rellena i18n_keys): para que el menú de «…» se lea.
    ui.global::<Tr>().set_edit_path("Editar ruta".into());
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(W as u32, H as u32));
    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V4");
    std::fs::create_dir_all(&out).unwrap();
    let stage = std::env::var("V4_STAGE").unwrap_or_else(|_| "after".into());
    for (name, path) in PATHS {
        ui.set_panes(ModelRc::new(VecModel::from(vec![
            pane(0, 0.0, 280.0, path),
            pane(1, 290.0, 900.0, path),
        ])));
        for theme_id in ["dark-blue", "isgroth-nieve"] {
            let theme = catalog.get(&naygo_core::theme::ThemeId(theme_id.to_string()));
            theme_apply::apply(&ui, theme);
            window.dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(600.0, 110.0),
            });
            let pixels = render(&window);
            save(&out.join(format!("{stage}-{name}-{theme_id}.png")), &pixels);
        }
    }
    if stage == "after" {
        interactions(&ui, &window, &out);
    }
    ui.hide().unwrap();
}

fn click(window: &MinimalSoftwareWindow, x: f32, y: f32) {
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
    render(window);
}

// Fila de la barra de ruta de los paneles (bajo el encabezado del panel, medido en el render).
const BAR_Y: f32 = 74.0;
const WIDE_USERS_X: f32 = 469.0;
const WIDE_EMPTY_X: f32 = 1080.0;
const NARROW_DOTS_X: f32 = 105.0;
// Menú de «…» bajo la barra (y = 88): «Editar ruta» ocupa sus primeros 32 px.
const POPUP_X: f32 = 120.0;
const POPUP_EDIT_Y: f32 = 88.0 + 16.0;

/// Clic en un segmento, en la zona vacía y en «…» con la ruta larga (tema activo al final).
fn interactions(ui: &AppWindow, window: &MinimalSoftwareWindow, out: &std::path::Path) {
    let (_, long) = PATHS[0];
    ui.set_panes(ModelRc::new(VecModel::from(vec![
        pane(0, 0.0, 280.0, long),
        pane(1, 290.0, 900.0, long),
    ])));
    render(window);
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let edits = Rc::new(RefCell::new(Vec::new()));
    ui.on_path_segment_clicked({
        let n = clicked.clone();
        move |id, path| n.borrow_mut().push((id, path.to_string()))
    });
    ui.on_path_edit_start({
        let n = edits.clone();
        move |id| n.borrow_mut().push(id)
    });
    // Panel ancho: «Users» navega a C:\Users.
    click(window, WIDE_USERS_X, BAR_Y);
    assert_eq!(
        clicked.borrow().last().cloned(),
        Some((1, "C:\\Users".to_string()))
    );
    // Zona vacía a la derecha de «final»: abre el editor del panel.
    click(window, WIDE_EMPTY_X, BAR_Y);
    assert_eq!(*edits.borrow(), vec![1]);
    // Panel angosto: «…» abre el menú de carpetas superiores.
    click(window, NARROW_DOTS_X, BAR_Y);
    assert_eq!(edits.borrow().len(), 1, "«…» no debe abrir el editor");
    save(&out.join("after-larga-ancestros-280.png"), &render(window));
    // «Editar ruta», la primera entrada del menú, prueba que «…» lo abrió bajo la barra y que el
    // menú recibe clics. Las filas de carpetas van en un ListView: en este render sin ventanas el
    // clic simulado sobre ellas no llega (el Flickable demora la pulsación y la emergente se
    // cierra); es el mismo ListView que antes de 0.5.7, ver el reporte de V4.
    click(window, POPUP_X, POPUP_EDIT_Y);
    assert_eq!(
        *edits.borrow(),
        vec![1, 0],
        "el menú de «…» debe abrirse bajo la barra"
    );
}
