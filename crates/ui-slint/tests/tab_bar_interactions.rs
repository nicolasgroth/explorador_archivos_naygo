// Naygo — regresiones de mouse de las pestañas: «x», menú contextual y arrastre por el asa.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Usa la AppWindow real (no un probe) para cubrir también el cableado TabBar → callbacks de la
// ventana (`tab-select`, `tab-close`, `tab-detach`, `pane-drag-move`, `pane-drag-drop`) y la
// traducción de coordenadas de la pestaña a coordenadas de contenido.
//
// Geometría: el contenido empieza en y = 34 (barra superior). El grupo (panel 7) ocupa
// x 0..560; su barra de pestañas mide 560 − 54 = 506 px, con 3 pestañas de 166 px cada una
// (relleno y separación de 2 px): la 2.ª (panel 8) va de x 170 a 336 y su «x» está centrada en
// x = 324. La barra mide 26 px: su centro vertical en la ventana es y = 47.
use naygo_ui_gen::{AppWindow, PaneVm, TabVm};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, ModelRc, VecModel,
};
use std::{cell::RefCell, rc::Rc};

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

const BAR_Y: f32 = 47.0;
const SECOND_TAB_X: f32 = 230.0;
const SECOND_TAB_CLOSE_X: f32 = 324.0;
const SECOND_TAB_GRIP_X: f32 = 181.0;
const CONTENT_Y: f32 = 34.0;

/// Registro de las llamadas a los callbacks de la ventana, en orden.
type Log = Rc<RefCell<Vec<String>>>;

fn tab(id: i32, label: &str, active: bool) -> TabVm {
    TabVm {
        id,
        label: label.into(),
        active,
    }
}

fn setup() -> (Rc<MinimalSoftwareWindow>, AppWindow, Log) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    // Cada test corre en su propio hilo y la plataforma de Slint es por hilo.
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    ui.set_panes(ModelRc::new(VecModel::from(vec![
        PaneVm {
            id: 7,
            w: 560.0,
            h: 300.0,
            active: true,
            title: "canciones".into(),
            tabs: ModelRc::new(VecModel::from(vec![
                tab(7, "canciones", true),
                tab(8, "sodimac", false),
                tab(9, "Descargas", false),
            ])),
            ..Default::default()
        },
        PaneVm {
            id: 5,
            x: 566.0,
            w: 334.0,
            h: 300.0,
            title: "Documentos".into(),
            ..Default::default()
        },
    ])));
    let log: Log = Rc::default();
    ui.on_tab_select({
        let log = log.clone();
        move |id| log.borrow_mut().push(format!("select {id}"))
    });
    ui.on_tab_close({
        let log = log.clone();
        move |id| log.borrow_mut().push(format!("close {id}"))
    });
    ui.on_tab_detach({
        let log = log.clone();
        move |id| log.borrow_mut().push(format!("detach {id}"))
    });
    ui.on_pane_drag_move({
        let log = log.clone();
        move |id, x, y| log.borrow_mut().push(format!("move {id} {x:.0} {y:.0}"))
    });
    ui.on_pane_drag_drop({
        let log = log.clone();
        move |id, x, y| log.borrow_mut().push(format!("drop {id} {x:.0} {y:.0}"))
    });
    ui.on_close_pane({
        let log = log.clone();
        move |id| log.borrow_mut().push(format!("close-pane {id}"))
    });
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(900, 400));
    // Un primer pintado resuelve la geometría de los repetidores.
    window.request_redraw();
    window.draw_if_needed(|_| {});
    (window, ui, log)
}

fn at(x: f32, y: f32) -> LogicalPosition {
    LogicalPosition::new(x, y)
}

fn press(window: &MinimalSoftwareWindow, x: f32, y: f32, button: PointerEventButton) {
    window.dispatch_event(WindowEvent::PointerMoved { position: at(x, y) });
    window.dispatch_event(WindowEvent::PointerPressed {
        position: at(x, y),
        button,
    });
}

fn release(window: &MinimalSoftwareWindow, x: f32, y: f32, button: PointerEventButton) {
    window.dispatch_event(WindowEvent::PointerReleased {
        position: at(x, y),
        button,
    });
}

fn click(window: &MinimalSoftwareWindow, x: f32, y: f32, button: PointerEventButton) {
    press(window, x, y, button);
    release(window, x, y, button);
}

fn key(window: &MinimalSoftwareWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
}

fn taken(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

#[test]
fn la_x_de_una_pestana_cierra_esa_pestana_sin_seleccionarla() {
    let (window, _ui, log) = setup();
    click(&window, SECOND_TAB_CLOSE_X, BAR_Y, PointerEventButton::Left);
    assert_eq!(taken(&log), vec!["close 8"]);
    // Un clic en el resto de la pestaña la selecciona (y no la cierra).
    click(&window, SECOND_TAB_X, BAR_Y, PointerEventButton::Left);
    assert_eq!(taken(&log), vec!["select 8"]);
}

#[test]
fn clic_derecho_en_una_pestana_abre_su_menu() {
    let (window, _ui, log) = setup();
    // El menú se abre bajo la barra (y = 34 + 26 = 60), con dos ítems de 32 px, en la X del clic.
    click(&window, SECOND_TAB_X, BAR_Y, PointerEventButton::Right);
    assert!(
        taken(&log).is_empty(),
        "el clic derecho solo abre el menú: ni selecciona ni cierra el panel"
    );
    click(&window, SECOND_TAB_X + 60.0, 76.0, PointerEventButton::Left);
    assert_eq!(taken(&log), vec!["close 8"], "«Cerrar pestaña»");

    click(&window, SECOND_TAB_X, BAR_Y, PointerEventButton::Right);
    click(
        &window,
        SECOND_TAB_X + 60.0,
        108.0,
        PointerEventButton::Left,
    );
    assert_eq!(taken(&log), vec!["detach 8"], "«Separar pestaña»");

    // Esc cierra el menú sin actuar: el clic posterior ya no cae en «Separar pestaña».
    click(&window, SECOND_TAB_X, BAR_Y, PointerEventButton::Right);
    key(&window, Key::Escape);
    click(
        &window,
        SECOND_TAB_X + 60.0,
        108.0,
        PointerEventButton::Left,
    );
    assert!(
        !taken(&log).iter().any(|c| c.starts_with("detach")),
        "Esc debe cerrar el menú"
    );
}

#[test]
fn la_tecla_menu_abre_el_menu_de_la_pestana_enfocada() {
    let (window, _ui, log) = setup();
    // Clic en la 1.ª pestaña (toma el foco de la barra), → pasa el foco a la 2.ª.
    click(&window, 60.0, BAR_Y, PointerEventButton::Left);
    key(&window, Key::RightArrow);
    taken(&log);
    key(&window, Key::Menu);
    // Abierto por teclado, el menú se ancla al inicio de la barra (x = 8).
    click(&window, 100.0, 108.0, PointerEventButton::Left);
    assert_eq!(taken(&log), vec!["detach 8"]);
}

#[test]
fn arrastrar_una_pestana_por_el_asa_mueve_ese_panel() {
    let (window, _ui, log) = setup();
    press(&window, SECOND_TAB_GRIP_X, BAR_Y, PointerEventButton::Left);
    // Un temblor de 2 px no es arrastre.
    window.dispatch_event(WindowEvent::PointerMoved {
        position: at(SECOND_TAB_GRIP_X + 2.0, BAR_Y),
    });
    assert!(taken(&log).is_empty(), "sin arrastre antes del umbral");
    // Arrastrar hasta el centro del panel de la derecha.
    window.dispatch_event(WindowEvent::PointerMoved {
        position: at(700.0, 150.0),
    });
    release(&window, 700.0, 150.0, PointerEventButton::Left);
    let content_y = 150.0 - CONTENT_Y;
    assert_eq!(
        taken(&log),
        vec![
            format!("move 8 700 {content_y:.0}"),
            format!("drop 8 700 {content_y:.0}"),
        ],
        "el arrastre usa el id de la pestaña y coordenadas de contenido; no selecciona"
    );
    // Un clic corto sobre el asa sigue siendo una selección, nunca un drop.
    click(&window, SECOND_TAB_GRIP_X, BAR_Y, PointerEventButton::Left);
    assert_eq!(taken(&log), vec!["select 8"]);
}
