// Naygo — toolbar real (cinco grupos, un solo tono, umbral compacto) con renderer software.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//! Pinta la `AppWindow` real a un ancho amplio y a uno compacto, en un tema oscuro y uno claro,
//! con un set de íconos multicolor (`flat-color`) para que se note el tinte de un solo tono.
//! Verifica que el umbral de `toolbar-compact` sale del contenido real: con 4 y con 6 unidades,
//! en el umbral la barra amplia se ve completa y un píxel por debajo pasa a compacta. Además,
//! que los glifos dibujados usan el color de toolbar fijado por el usuario.
use naygo_core::icon_kind::{ActionIcon, DriveKind, IconKey};
use naygo_ui_gen::{AppWindow, NavRow, Theme, Tr};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, WindowAdapter,
    },
    ComponentHandle, ModelRc, VecModel,
};
use std::rc::Rc;

#[allow(dead_code)]
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/theme_apply.rs"]
mod theme_apply;

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

const H: usize = 120;
/// Unidades de muestra: las 4 primeras son un equipo típico (una extraíble, con su ▾); las 6
/// simulan dos memorias USB más conectadas.
const DRIVES: [(&str, bool); 6] = [
    ("C:", false),
    ("D:", false),
    ("E:", false),
    ("F:", true),
    ("G:", true),
    ("H:", false),
];

fn render(ui: &AppWindow, window: &MinimalSoftwareWindow, width: usize) -> Vec<slint::Rgb8Pixel> {
    window.set_size(slint::PhysicalSize::new(width as u32, H as u32));
    slint::platform::update_timers_and_animations();
    ui.window().request_redraw();
    let mut pixels = vec![slint::Rgb8Pixel::default(); width * H];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width);
    });
    slint::platform::update_timers_and_animations();
    // Un segundo cuadro: el cambio de `toolbar-compact` monta/desmonta grupos.
    ui.window().request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width);
    });
    pixels
}

fn save(path: &std::path::Path, pixels: &[slint::Rgb8Pixel], width: usize) {
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(path, &bytes, width as u32, H as u32, image::ColorType::Rgb8).unwrap();
}

/// Última columna con algo pintado dentro de la franja de la toolbar (sin la línea inferior).
fn content_right(ui: &AppWindow, pixels: &[slint::Rgb8Pixel], width: usize) -> usize {
    let bg = ui.global::<Theme>().get_toolbar_bg();
    let mut right = 0;
    for y in 3..31 {
        for x in 0..width {
            let p = pixels[y * width + x];
            let d = u32::from(p.r.abs_diff(bg.red()))
                + u32::from(p.g.abs_diff(bg.green()))
                + u32::from(p.b.abs_diff(bg.blue()));
            if d > 12 {
                right = right.max(x);
            }
        }
    }
    right
}

fn set_icons(ui: &AppWindow, cache: &mut icons::IconCache) {
    let mut get = |action| cache.get_toolbar(IconKey::Action(action));
    use ActionIcon::*;
    ui.set_tb_back(get(Back));
    ui.set_tb_forward(get(Forward));
    ui.set_tb_up(get(Up));
    ui.set_tb_refresh(get(Refresh));
    ui.set_tb_home(get(Home));
    ui.set_tb_search(get(Search));
    ui.set_tb_show_hidden(get(ShowHidden));
    ui.set_tb_history(get(History));
    ui.set_tb_favorites(get(Favorites));
    ui.set_tb_split(get(Split));
    ui.set_tb_panel(get(Panel));
    ui.set_tb_tabs(get(Tabs));
    ui.set_tb_swap(get(SwapPanes));
    ui.set_tb_clone(get(ClonePath));
    ui.set_tb_new_folder(get(NewFolder));
    ui.set_tb_terminal(get(Terminal));
    ui.set_tb_layouts(get(Layouts));
    ui.set_tb_settings(get(Settings));
}

fn set_drives(ui: &AppWindow, cache: &mut icons::IconCache, count: usize) {
    let drives: Vec<NavRow> = DRIVES[..count]
        .iter()
        .map(|(label, removable)| NavRow {
            label: (*label).into(),
            path: format!("{label}\\").into(),
            icon: cache.get(IconKey::Drive(if *removable {
                DriveKind::Removable
            } else {
                DriveKind::Fixed
            })),
            removable: *removable,
        })
        .collect();
    ui.set_drives(ModelRc::new(VecModel::from(drives)));
}

fn set_icon_only(ui: &AppWindow, icon_only: bool) {
    let mut settings = ui.get_settings_vm();
    settings.icon_only = icon_only;
    ui.set_settings_vm(settings);
}

/// Píxeles de la franja de la toolbar a menos de `tolerance` del color `rgb`.
fn count_color(pixels: &[slint::Rgb8Pixel], width: usize, rgb: [u8; 3], tolerance: u32) -> usize {
    (3..31)
        .flat_map(|y| (0..width).map(move |x| y * width + x))
        .filter(|&i| {
            let p = pixels[i];
            u32::from(p.r.abs_diff(rgb[0]))
                + u32::from(p.g.abs_diff(rgb[1]))
                + u32::from(p.b.abs_diff(rgb[2]))
                <= tolerance
        })
        .count()
}

#[test]
fn toolbar_groups_single_tone_and_compact_breakpoints() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    ui.show().unwrap();
    let stage = std::env::var("V3_STAGE").unwrap_or_else(|_| "after".into());
    // Claves sin valor por defecto en i18n.slint (las llena i18n_keys): texto real en español.
    ui.global::<Tr>()
        .set_spaces_title("Espacios por tarea".into());
    ui.global::<Tr>().set_toolbar_tabs("Pestañas".into());
    let tmp = tempfile::tempdir().unwrap();
    let catalog = naygo_core::theme::ThemeCatalog::load(
        tmp.path(),
        &naygo_core::theme::ThemeCatalog::default_id(),
    );
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V3");
    std::fs::create_dir_all(&out).unwrap();
    let mut cache = icons::IconCache::new("flat-color", std::path::PathBuf::new());
    for theme_id in ["dark-blue", "isgroth-nieve"] {
        let theme = catalog.get(&naygo_core::theme::ThemeId(theme_id.to_string()));
        theme_apply::apply(&ui, theme);
        // `flat-color` no es tintable: el set de filas conserva sus colores.
        cache.set_tint(false, (theme.text.r, theme.text.g, theme.text.b));
        set_icons(&ui, &mut cache);
        for icon_only in [false, true] {
            set_icon_only(&ui, icon_only);
            let mode = if icon_only { "iconos" } else { "etiquetas" };
            for drives in [4, 6] {
                set_drives(&ui, &mut cache, drives);
                if drives == 4 {
                    for width in [1500, 1000] {
                        let pixels = render(&ui, &window, width);
                        save(
                            &out.join(format!("{stage}-{theme_id}-{mode}-{width}.png")),
                            &pixels,
                            width,
                        );
                    }
                }
                // Contenido completo de la barra amplia en una ventana muy ancha.
                let pixels = render(&ui, &window, 2400);
                assert!(!ui.get_toolbar_compact());
                let right = content_right(&ui, &pixels, 2400);
                let need = ui.get_toolbar_wide_need().ceil() as usize;
                println!(
                    "{stage} {theme_id} {mode} {drives} unidades: contenido amplio termina en \
                     x={right}, umbral calculado {need} px"
                );
                // Nada pinta en el margen derecho de 6 px: el umbral cubre todo el contenido.
                assert!(
                    right + 1 + 6 <= need,
                    "{theme_id} {mode} {drives}: la barra amplia ({right}) no cabe en {need}"
                );
                let pixels = render(&ui, &window, need);
                assert!(
                    !ui.get_toolbar_compact(),
                    "{theme_id} {mode} {drives}: amplia en {need}"
                );
                assert_eq!(
                    content_right(&ui, &pixels, need),
                    right,
                    "{theme_id} {mode} {drives}: nada se recorta en el umbral"
                );
                if drives == 6 {
                    save(
                        &out.join(format!("{stage}-{theme_id}-{mode}-6unidades-{need}.png")),
                        &pixels,
                        need,
                    );
                }
                render(&ui, &window, need - 1);
                assert!(
                    ui.get_toolbar_compact(),
                    "{theme_id} {mode} {drives}: compacta bajo {need}"
                );
            }
        }
    }
    // Los glifos dibujados (Espacios, «Más opciones») siguen al color de toolbar del usuario.
    set_icon_only(&ui, false);
    let magenta = [255, 0, 255];
    let before = count_color(&render(&ui, &window, 1000), 1000, magenta, 60);
    assert!(ui.get_toolbar_compact());
    ui.set_toolbar_glyph_rgb(slint::Color::from_rgb_u8(255, 0, 255));
    ui.set_toolbar_glyph_custom(true);
    let custom = render(&ui, &window, 1000);
    save(
        &out.join(format!("{stage}-glifos-color-toolbar.png")),
        &custom,
        1000,
    );
    let tinted = count_color(&custom, 1000, magenta, 60);
    assert!(
        tinted > before + 20,
        "los glifos deben usar toolbar_glyph_color ({before} -> {tinted})"
    );
    ui.hide().unwrap();
}
