// Naygo — toolbar real (cinco grupos, colores del set, umbral compacto) con renderer software.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//! Pinta la `AppWindow` real en temas oscuros y claros con un set multicolor (`flat-color`).
//! Verifica que en cada ancho cabe todo lo que se muestra y que Configurar queda siempre al borde
//! derecho; que «+N» y «⋯» llevan a lo que no cabe; y que los glifos dibujados usan el color de
//! toolbar fijado por el usuario.
use naygo_core::icon_kind::{ActionIcon, DriveKind, IconKey};
use naygo_ui_gen::{AppWindow, DriveRow, Theme, ToolbarFit, ToolbarFitVm, ToolbarMetrics, Tr};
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
#[path = "../src/toolbar_fit.rs"]
mod toolbar_fit;

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

const H: usize = 300;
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
    // Un segundo cuadro: el plegado se asienta con los anchos ya medidos.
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
    let bg = ui.global::<Theme>().get_toolbar_bg();
    let tone = icons::ToolbarTone::Colors {
        background: (bg.red(), bg.green(), bg.blue()),
    };
    let mut get = |action| cache.get_toolbar(IconKey::Action(action), tone);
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
    let drives: Vec<DriveRow> = DRIVES[..count]
        .iter()
        .map(|(label, removable)| DriveRow {
            label: (*label).into(),
            path: format!("{label}\\").into(),
            icon: cache.get(IconKey::Drive(if *removable {
                DriveKind::Removable
            } else {
                DriveKind::Fixed
            })),
            removable: *removable,
            tip: Default::default(),
            warning: Default::default(),
            usage: -1.0,
            low: false,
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

/// El relleno sigue la fracción ocupada, el aviso va en rojo, y el ▾ de una extraíble abre su
/// menú en vez de navegar.
fn drive_fill_and_eject(
    ui: &AppWindow,
    window: &MinimalSoftwareWindow,
    cache: &mut icons::IconCache,
    out: &std::path::Path,
) {
    use slint::{platform::WindowEvent, LogicalPosition, Model};
    use std::cell::{Cell, RefCell};
    let accent = ui.global::<Theme>().get_accent();
    let error = ui.global::<Theme>().get_error();
    ui.global::<Theme>()
        .set_accent(slint::Color::from_rgb_u8(0, 0, 255));
    ui.global::<Theme>()
        .set_error(slint::Color::from_rgb_u8(255, 0, 0));
    set_drives(ui, cache, 4);
    let base = render(ui, window, 1500);
    let model = ui.get_drives();
    let set = |index: usize, usage: f32, low: bool| {
        let mut row = model.row_data(index).unwrap();
        row.usage = usage;
        row.low = low;
        row.tip = "Datos (D:)\nDisco local · NTFS\nCapacidad: 932 GB".into();
        model.set_row_data(index, row);
    };
    // Píxeles que cambian respecto de la barra sin relleno; con `red`, solo los que viran a rojo.
    let changed = |pixels: &[slint::Rgb8Pixel], red: bool| -> Vec<usize> {
        (3..31)
            .flat_map(|y| (0..1500).map(move |x| y * 1500 + x))
            .filter(|&i| {
                let (p, q) = (pixels[i], base[i]);
                let delta = u32::from(p.r.abs_diff(q.r))
                    + u32::from(p.g.abs_diff(q.g))
                    + u32::from(p.b.abs_diff(q.b));
                delta > 12 && (!red || p.r > p.g.saturating_add(40))
            })
            .collect()
    };
    set(0, 0.5, false);
    let half = changed(&render(ui, window, 1500), false).len();
    set(0, 1.0, false);
    let full = changed(&render(ui, window, 1500), false).len();
    assert!(
        half > 200 && full.abs_diff(half * 2) < full / 4,
        "medio {half}, completo {full}"
    );
    set(0, -1.0, false);
    assert!(
        changed(&render(ui, window, 1500), false).is_empty(),
        "sin relleno"
    );
    set(1, 0.95, true);
    let pixels = render(ui, window, 1500);
    let alert = changed(&pixels, true);
    assert!(alert.len() > 200, "el aviso va en rojo: {}", alert.len());
    let red = alert[0];

    // Hover: muestra los datos y pide refrescarlos; si llegan con el mouse encima, se actualiza.
    let hovered = Rc::new(Cell::new(0));
    ui.on_drive_hovered({
        let hovered = hovered.clone();
        move || hovered.set(hovered.get() + 1)
    });
    let position = LogicalPosition::new((red % 1500) as f32 + 6.0, (red / 1500) as f32 + 6.0);
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    render(ui, window, 1500);
    assert_eq!(hovered.get(), 1);
    assert!(ui.get_hovered_tip().starts_with("Datos (D:)"));
    let mut row = model.row_data(1).unwrap();
    row.tip =
        "Datos (D:)\nDisco local · NTFS\nCapacidad: 932 GB\nUsado: 885 GB (95%)\nLibre: 47 GB (5%)"
            .into();
    model.set_row_data(1, row.clone());
    let calm = render(ui, window, 1500);
    row.warning = "Queda poco espacio libre".into();
    model.set_row_data(1, row);
    let pixels = render(ui, window, 1500);
    // El aviso es una franja roja con letra blanca bajo los datos, y solo si corresponde.
    let strip = |pixels: &[slint::Rgb8Pixel], rgb: [u8; 3]| {
        pixels[34 * 1500..]
            .iter()
            .filter(|p| [p.r, p.g, p.b] == rgb)
            .count()
    };
    assert_eq!(ui.get_hovered_warning(), "Queda poco espacio libre");
    assert_eq!(strip(&calm, [0xb3, 0x26, 0x1e]), 0);
    assert!(strip(&pixels, [0xb3, 0x26, 0x1e]) > 1500);
    assert!(strip(&pixels, [255, 255, 255]) > strip(&calm, [255, 255, 255]) + 60);
    assert!(
        ui.get_hovered_tip().contains("Libre: 47 GB"),
        "el tooltip abierto se actualiza: {}",
        ui.get_hovered_tip()
    );
    save(&out.join("discos-tooltip.png"), &pixels, 1500);

    // Barrer la barra con clics: la extraíble (4.ª) debe poder abrir su menú de expulsión.
    let navigated = Rc::new(RefCell::new(Vec::<String>::new()));
    ui.on_nav_drive({
        let navigated = navigated.clone();
        move |path| navigated.borrow_mut().push(path.to_string())
    });
    let mut opened = false;
    for x in (position.x as i32..position.x as i32 + 260).step_by(4) {
        let position = LogicalPosition::new(x as f32, 17.0);
        for event in [
            WindowEvent::PointerPressed {
                position,
                button: slint::platform::PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position,
                button: slint::platform::PointerEventButton::Left,
            },
        ] {
            ui.window().dispatch_event(event);
        }
        if ui.get_drive_menu_path() == "F:\\" {
            opened = true;
            ui.set_drive_menu_path("".into());
            break;
        }
    }
    assert!(navigated.borrow().iter().any(|path| path == "F:\\"));
    assert!(
        opened,
        "el ▾ de la unidad extraíble abre el menú de expulsión"
    );
    ui.window().dispatch_event(WindowEvent::PointerExited);
    ui.global::<Theme>().set_accent(accent);
    ui.global::<Theme>().set_error(error);
}

/// En cada ancho, los botones dibujados caben de verdad (`toolbar-slack` mide el layout real, no la
/// cuenta con que se decidió) y se ve todo lo que cabría.
fn every_width_fits(ui: &AppWindow, window: &MinimalSoftwareWindow, cache: &mut icons::IconCache) {
    let long = |label: &str| DriveRow {
        label: label.into(),
        path: label.into(),
        usage: -1.0,
        ..Default::default()
    };
    for icon_only in [false, true] {
        set_icon_only(ui, icon_only);
        for count in [0, 1, 4, 6, 14] {
            if count <= DRIVES.len() {
                set_drives(ui, cache, count);
            } else {
                // Puntos de montaje largos mezclados con letras.
                let rows: Vec<DriveRow> = (0..count)
                    .map(|i| {
                        long(if i % 3 == 0 {
                            "/media/usuario/respaldo-2026"
                        } else {
                            "W:"
                        })
                    })
                    .collect();
                ui.set_drives(ModelRc::new(VecModel::from(rows)));
            }
            let mut before = None;
            for width in (500..2400).step_by(37) {
                window.set_size(slint::PhysicalSize::new(width, H as u32));
                slint::platform::update_timers_and_animations();
                let fit = ui.get_toolbar_fit();
                let slack = ui.get_toolbar_slack();
                assert!(
                    slack >= -0.5,
                    "{count} discos a {width}: faltan {slack} px ({fit:?})"
                );
                if before.as_ref() == Some(&fit) && fit.folded == 0 {
                    continue;
                }
                before = Some(fit);
            }
            let fit = before.unwrap();
            assert_eq!(
                (fit.labels, fit.folded),
                (!icon_only, 0),
                "{count} discos a 2400"
            );
            assert_eq!(fit.drives, count as i32);
        }
    }
}

/// Clic en el centro de `(x, y)` lógicos.
fn click(ui: &AppWindow, x: f32, y: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    ui.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    ui.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
}

/// «+N» lista los discos guardados (con navegar y expulsar), «⋯» las acciones guardadas, y ambos
/// se cierran cuando su botón deja de existir.
fn menus_reach_what_does_not_fit(
    ui: &AppWindow,
    window: &MinimalSoftwareWindow,
    out: &std::path::Path,
) {
    use slint::Model;
    use std::cell::RefCell;
    set_icon_only(ui, true);
    let model = ui.get_drives();
    for (i, usage) in [0.72, 0.4, 0.55, 0.3, 0.95, 0.6].into_iter().enumerate() {
        let mut row = model.row_data(i).unwrap();
        row.usage = usage;
        if i == 4 {
            row.low = true;
            row.warning = "Queda poco espacio libre".into();
        }
        model.set_row_data(i, row);
    }
    // El primer ancho donde quedan solo cuatro discos a la vista.
    let width = (600..1500)
        .rev()
        .find(|w| {
            render(ui, window, *w);
            ui.get_toolbar_fit().drives == 4
        })
        .expect("algún ancho deja cuatro discos");
    let fit = ui.get_toolbar_fit();
    assert_eq!(fit.folded, 0, "los discos ceden antes que las acciones");
    assert_eq!(
        fit.warning, "Queda poco espacio libre",
        "el aviso de G: se ve en «+2»"
    );
    // Barrer desde Configurar hacia la izquierda hasta abrir la lista.
    let open = |ui: &AppWindow, width: usize| {
        (40..120).step_by(4).any(|dx| {
            click(ui, (width - dx) as f32, 17.0);
            ui.get_drives_menu_open()
        })
    };
    let visited = Rc::new(RefCell::new(Vec::<String>::new()));
    let ejected = Rc::new(RefCell::new(Vec::<String>::new()));
    ui.on_nav_drive({
        let visited = visited.clone();
        move |p| visited.borrow_mut().push(p.to_string())
    });
    ui.on_eject_drive({
        let ejected = ejected.clone();
        move |p| ejected.borrow_mut().push(p.to_string())
    });
    assert!(open(ui, width), "«+2» abre la lista");
    save(
        &out.join("discos-lista.png"),
        &render(ui, window, width),
        width,
    );
    // Filas G: y H: bajo la barra; el menú queda pegado al borde derecho.
    click(ui, (width - 300) as f32, 34.0 + 2.0 + 4.0 + 29.0 + 14.0);
    assert_eq!(visited.borrow().as_slice(), ["H:\\"]);
    assert!(!ui.get_drives_menu_open(), "elegir cierra la lista");
    assert!(open(ui, width));
    render(ui, window, width);
    click(ui, (width - 36) as f32, 34.0 + 2.0 + 4.0 + 14.0);
    assert_eq!(
        ejected.borrow().as_slice(),
        ["G:\\"],
        "G: se puede expulsar"
    );
    // Agrandar la ventana retira «+2» y su lista.
    render(ui, window, width);
    assert!(open(ui, width));
    render(ui, window, 1500);
    assert!(
        !ui.get_drives_menu_open(),
        "la lista no sobrevive a su botón"
    );

    // «⋯» aparece al guardar acciones y se cierra al recuperar el espacio.
    render(ui, window, 520);
    assert_eq!(ui.get_toolbar_fit().folded, 2);
    let opened = (300..420).step_by(4).any(|x| {
        click(ui, x as f32, 17.0);
        ui.get_more_menu_open()
    });
    assert!(opened, "«⋯» abre su menú");
    save(&out.join("mas-opciones.png"), &render(ui, window, 520), 520);
    render(ui, window, 1500);
    assert!(!ui.get_more_menu_open());

    // Se desconectan los discos que sobraban con la lista abierta: se cierra sola.
    render(ui, window, width);
    assert!(open(ui, width));
    ui.set_drives(ModelRc::new(VecModel::from(
        model.iter().take(4).collect::<Vec<_>>(),
    )));
    render(ui, window, width);
    assert!(
        !ui.get_drives_menu_open(),
        "sin discos guardados no hay lista"
    );

    // Catorce discos en una ventana baja: la lista se desplaza y se llega al último.
    let many: Vec<DriveRow> = ('C'..='P')
        .map(|letter| DriveRow {
            label: format!("{letter}:").into(),
            path: format!("{letter}:\\").into(),
            usage: -1.0,
            ..Default::default()
        })
        .collect();
    ui.set_drives(ModelRc::new(VecModel::from(many)));
    render(ui, window, 520);
    assert_eq!(ui.get_toolbar_fit().drives, 0);
    assert!(open(ui, 520));
    render(ui, window, 520);
    ui.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(260.0, 150.0),
            delta_x: 0.0,
            delta_y: -2000.0,
        });
    save(
        &out.join("discos-catorce.png"),
        &render(ui, window, 520),
        520,
    );
    visited.borrow_mut().clear();
    // El menú termina a 6 px del borde inferior; la última fila mide 29.
    click(ui, 260.0, H as f32 - 6.0 - 4.0 - 15.0);
    assert_eq!(visited.borrow().as_slice(), ["P:\\"]);
}

#[test]
fn toolbar_groups_colors_and_folding() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    toolbar_fit::install(&ui);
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
    // Todo cambio de tema en pantalla avisa, para rehacer los íconos con el fondo nuevo.
    let notified = Rc::new(std::cell::Cell::new(0));
    ui.on_toolbar_colors_changed({
        let notified = notified.clone();
        move || notified.set(notified.get() + 1)
    });
    render(&ui, &window, 1500);
    // Una muestra por tema de fábrica, para revisarlas a ojo.
    set_drives(&ui, &mut cache, 4);
    set_icon_only(&ui, true);
    for id in catalog.available() {
        let theme = catalog.get(id);
        theme_apply::apply(&ui, theme);
        cache.set_tint(false, (theme.text.r, theme.text.g, theme.text.b));
        set_icons(&ui, &mut cache);
        let pixels = render(&ui, &window, 1500);
        save(
            &out.join(format!("tema-{}.png", id.as_str())),
            &pixels,
            1500,
        );
    }
    for theme_id in ["dark-blue", "dracula", "isgroth-nieve"] {
        let theme = catalog.get(&naygo_core::theme::ThemeId(theme_id.to_string()));
        notified.set(0);
        theme_apply::apply(&ui, theme);
        render(&ui, &window, 1500);
        assert!(
            notified.get() > 0,
            "{theme_id}: la barra se entera del tema"
        );
        // `flat-color` no es tintable: el set de filas conserva sus colores.
        cache.set_tint(false, (theme.text.r, theme.text.g, theme.text.b));
        set_icons(&ui, &mut cache);
        for icon_only in [false, true] {
            set_icon_only(&ui, icon_only);
            let mode = if icon_only { "iconos" } else { "etiquetas" };
            for drives in [4, 6] {
                set_drives(&ui, &mut cache, drives);
                for width in [1920, 1500, 1000, 700, 520, 300] {
                    let pixels = render(&ui, &window, width);
                    let name = format!("{stage}-{theme_id}-{mode}-{drives}unidades-{width}.png");
                    save(&out.join(name), &pixels, width);
                    let right = content_right(&ui, &pixels, width);
                    // Configurar termina en el margen derecho de 6 px (el ícono va centrado en
                    // un botón de 34; con texto, a 8 del borde).
                    assert!(
                        (width - 24..width - 6).contains(&right),
                        "{theme_id} {mode} {drives} a {width}: el último botón termina en {right}"
                    );
                }
            }
        }
    }
    every_width_fits(&ui, &window, &mut cache);
    set_drives(&ui, &mut cache, 6);
    menus_reach_what_does_not_fit(&ui, &window, &out);
    set_icon_only(&ui, true);
    drive_fill_and_eject(&ui, &window, &mut cache, &out);
    // Los glifos dibujados (Espacios, «Más opciones») siguen al color de toolbar del usuario.
    set_icon_only(&ui, false);
    let magenta = [255, 0, 255];
    let before = count_color(&render(&ui, &window, 1000), 1000, magenta, 60);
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
