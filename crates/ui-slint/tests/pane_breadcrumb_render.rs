// Naygo — breadcrumb de la barra de ruta del panel: render angosto y ancho con rutas largas y de red.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use naygo_ui_gen::{AppWindow, BreadcrumbFit, CrumbFitVm, CrumbSeg, PaneVm, Theme, Tr};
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
        .join("../../target/agent-out/lote-visual/V4b");
    std::fs::create_dir_all(&out).unwrap();
    let stage = std::env::var("V4_STAGE").unwrap_or_else(|_| "after".into());
    for (name, path) in PATHS {
        let narrow = pane(0, 0.0, 280.0, path);
        let narrow_crumbs = narrow.segments.clone();
        ui.set_panes(ModelRc::new(VecModel::from(vec![
            narrow,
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
            if stage == "after" {
                let text = ui.global::<Theme>().get_text();
                assert_root_and_current_visible(
                    &pixels,
                    &narrow_crumbs,
                    text,
                    &format!("{name}/{theme_id}"),
                );
                // A 280 px la ruta larga y la de red conservan «…» entre la raíz y la actual.
                if name != "verbatim" {
                    assert_dots_visible(
                        &pixels,
                        &narrow_crumbs,
                        text,
                        name == "unc",
                        &format!("{name}/{theme_id}"),
                    );
                }
            }
        }
    }
    if stage == "after" {
        interactions(&ui, &window, &out);
    }
    ui.hide().unwrap();
}

// Panel angosto (280 px): el breadcrumb empieza tras el borde, el relleno y ‹ › ↑ (20 px c/u).
const NARROW_CRUMBS_X: f32 = 1.0 + 4.0 + 3.0 * 20.0;
// Ancho del breadcrumb a 280 px: le quitan ‹ › ↑ (60), «⋯» (20), ☆ (24), copiar (26), el relleno (4)
// y los bordes (2). Refrescar, vista profunda y editar viven plegados en «⋯».
const NARROW_CRUMBS_W: f32 = 280.0 - 2.0 - 4.0 - 60.0 - 20.0 - 24.0 - 26.0;
// Ficha de raíz: relleno 6 px + ícono 13 px + 5 px antes del texto.
const ROOT_TEXT_X: f32 = 6.0 + 13.0 + 5.0;

/// Píxeles del color de texto del tema en la franja `[x0, x1)` de la barra de ruta.
fn text_pixels(pixels: &[slint::Rgb8Pixel], text: slint::Color, x0: f32, x1: f32) -> usize {
    (64..86)
        .flat_map(|y| (x0.floor() as usize..x1.ceil() as usize).map(move |x| pixels[y * W + x]))
        .filter(|p| {
            u32::from(p.r.abs_diff(text.red()))
                + u32::from(p.g.abs_diff(text.green()))
                + u32::from(p.b.abs_diff(text.blue()))
                < 90
        })
        .count()
}

/// A 280 px se ven a la vez el texto de la raíz («C:», o el servidor en una ruta de red) y el de
/// la carpeta actual. La raíz va al inicio de la barra (tras su ícono); la actual es siempre la
/// última ficha y termina en el borde derecho de la barra o antes (si sobra sitio, a su ancho natural).
fn assert_root_and_current_visible(
    pixels: &[slint::Rgb8Pixel],
    crumbs: &ModelRc<CrumbSeg>,
    text: slint::Color,
    what: &str,
) {
    use slint::Model;
    assert!(
        crumbs.iter().all(|s| s.width > 0.0),
        "{what}: todas las fichas deben estar medidas"
    );
    let root_x = NARROW_CRUMBS_X + ROOT_TEXT_X;
    let root_ink = text_pixels(pixels, text, root_x, root_x + 12.0);
    assert!(
        root_ink >= 6,
        "{what}: el texto de la raíz debe verse a 280 px ({root_ink} píxeles de texto)"
    );
    let end = NARROW_CRUMBS_X + NARROW_CRUMBS_W;
    let current_ink = text_pixels(pixels, text, end - 44.0, end - 4.0);
    assert!(
        current_ink >= 6,
        "{what}: el texto de la carpeta actual debe verse a 280 px ({current_ink} píxeles)"
    );
}

/// «…» entre la raíz y la carpeta actual a 280 px. Las fichas van pegadas a la izquierda: «…»
/// empieza tras la raíz y su «›». En una ruta de red apretada el servidor cede (con elipsis) lo
/// que no necesitan «…» y la actual, y el recurso se pliega.
fn assert_dots_visible(
    pixels: &[slint::Rgb8Pixel],
    crumbs: &ModelRc<CrumbSeg>,
    text: slint::Color,
    unc: bool,
    what: &str,
) {
    use slint::Model;
    let nat0 = crumbs.row_data(0).unwrap().width;
    let current = crumbs.row_data(crumbs.row_count() - 1).unwrap().width;
    let root_w = if unc {
        // 12 px de separador, 20 px de «…», otro separador y la actual a su ancho natural.
        nat0.min(NARROW_CRUMBS_W - 12.0 - 32.0 - current)
    } else {
        nat0
    };
    let dots_x = NARROW_CRUMBS_X + root_w + 12.0;
    // Los puntos de «…» son finos y el suavizado no llega al color de texto: se cuentan los
    // píxeles que se apartan claramente del fondo de la ficha (muestra a 3 px sobre el texto).
    let _ = text;
    let (x0, x1) = ((dots_x + 5.0) as usize, (dots_x + 15.0) as usize);
    let ink = (68..80)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let (p, bg) = (pixels[y * W + x], pixels[66 * W + x]);
            u32::from(p.r.abs_diff(bg.r))
                + u32::from(p.g.abs_diff(bg.g))
                + u32::from(p.b.abs_diff(bg.b))
                > 100
        })
        .count();
    assert!(
        ink >= 3,
        "{what}: «…» debe verse entre la raíz y la actual a 280 px ({ink} píxeles de texto)"
    );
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
// Panel de 400 px: la ruta larga cabe como «C: › … › final»; «…» va tras la raíz y su «›».
const MID_DOTS_X: f32 = NARROW_CRUMBS_X + 44.0 + 12.0 + 10.0;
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
    fold_menu(ui, window, out, long, &edits);
    // Panel de 400 px: «…» abre el menú de carpetas superiores. (A 280 px no hay sitio para «…»
    // sin recortar la carpeta actual, así que allí se omite.)
    ui.set_panes(ModelRc::new(VecModel::from(vec![pane(
        0, 0.0, 400.0, long,
    )])));
    render(window);
    save(&out.join("after-larga-400.png"), &render(window));
    click(window, MID_DOTS_X, BAR_Y);
    assert_eq!(edits.borrow().len(), 1, "«…» no debe abrir el editor");
    save(&out.join("after-larga-ancestros-400.png"), &render(window));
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

// Botón «⋯» del panel de 280 px: centro (x) y entradas del menú (y) bajo la barra (bottom = 88).
const MORE_X: f32 = 219.0;
const MORE_MENU_X: f32 = 130.0;
const MORE_REFRESH_Y: f32 = 88.0 + 16.0;
const MORE_DEEP_Y: f32 = 88.0 + 48.0;
const MORE_EDIT_Y: f32 = 88.0 + 80.0;

/// A 280 px refrescar, vista profunda y editar se pliegan en «⋯»: cada entrada del menú dispara
/// el mismo callback que el botón original y el menú se cierra al elegir.
fn fold_menu(
    ui: &AppWindow,
    window: &MinimalSoftwareWindow,
    out: &std::path::Path,
    long: &str,
    edits: &Rc<RefCell<Vec<i32>>>,
) {
    ui.set_panes(ModelRc::new(VecModel::from(vec![pane(
        0, 0.0, 280.0, long,
    )])));
    render(window);
    let refreshes = Rc::new(RefCell::new(Vec::new()));
    let deeps = Rc::new(RefCell::new(Vec::new()));
    ui.on_refresh_panel({
        let n = refreshes.clone();
        move |id| n.borrow_mut().push(id)
    });
    ui.on_toggle_deep({
        let n = deeps.clone();
        move |id| n.borrow_mut().push(id)
    });
    ui.global::<Tr>()
        .set_pathbar_more_tip("Más acciones".into());
    ui.global::<Tr>().set_refresh_panel("Refrescar".into());
    ui.global::<Tr>().set_deep_view_tip("Vista profunda".into());
    ui.global::<Tr>().set_edit_path_tip("Editar ruta".into());
    render(window);
    click(window, MORE_X, BAR_Y);
    save(&out.join("after-larga-menu-mas-280.png"), &render(window));
    // Esc cierra el menú sin ejecutar nada: la entrada «Refrescar» ya no recibe el clic.
    window.dispatch_event(WindowEvent::KeyPressed {
        text: slint::platform::Key::Escape.into(),
    });
    window.dispatch_event(WindowEvent::KeyReleased {
        text: slint::platform::Key::Escape.into(),
    });
    render(window);
    click(window, MORE_MENU_X, MORE_REFRESH_Y);
    assert!(
        refreshes.borrow().is_empty(),
        "Esc debe cerrar el menú «⋯» antes de elegir"
    );
    click(window, MORE_X, BAR_Y);
    click(window, MORE_MENU_X, MORE_REFRESH_Y);
    assert_eq!(*refreshes.borrow(), vec![0], "«Refrescar» del menú «⋯»");
    click(window, MORE_X, BAR_Y);
    click(window, MORE_MENU_X, MORE_DEEP_Y);
    assert_eq!(*deeps.borrow(), vec![0], "«Vista profunda» del menú «⋯»");
    let before = edits.borrow().len();
    click(window, MORE_X, BAR_Y);
    click(window, MORE_MENU_X, MORE_EDIT_Y);
    assert_eq!(
        edits.borrow().len(),
        before + 1,
        "«Editar ruta» del menú «⋯»"
    );
    // Cerrado tras elegir: un clic en la misma zona ya no repite la acción.
    click(window, MORE_MENU_X, MORE_REFRESH_Y);
    assert_eq!(refreshes.borrow().len(), 1);
    // Deja la lista de ediciones como la encontró para las comprobaciones siguientes.
    edits.borrow_mut().truncate(before);
}
