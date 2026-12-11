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
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

thread_local! {
    /// Reloj manual de la plataforma (uno por hilo, como la plataforma de Slint): los Timers
    /// de la ventana vencen solo cuando el test lo adelanta con `advance`, sin `sleep`.
    static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// Adelanta el reloj de la plataforma y procesa los Timers vencidos.
fn advance(ms: u64) {
    CLOCK.with(|clock| clock.set(clock.get() + Duration::from_millis(ms)));
    slint::platform::update_timers_and_animations();
}

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}

const BAR_Y: f32 = 47.0;
const SECOND_TAB_X: f32 = 230.0;
const SECOND_TAB_CLOSE_X: f32 = 324.0;
const SECOND_TAB_GRIP_X: f32 = 181.0;
const CONTENT_Y: f32 = 34.0;
const MENU_CLOSE_Y: f32 = 77.0;
const MENU_DETACH_Y: f32 = 104.0;

/// Registro de las llamadas a los callbacks de la ventana, en orden.
type Log = Rc<RefCell<Vec<String>>>;

fn tab(id: i32, label: &str, active: bool) -> TabVm {
    TabVm {
        id,
        label: label.into(),
        active,
    }
}

/// Los paneles como los arma `sync_layout`: el grupo `[7, 8, 9]` se pinta como el panel de su
/// pestaña activa (`active`), que lleva la barra; a la derecha, el panel suelto 5.
fn panes_with_active(active: i32) -> Vec<PaneVm> {
    let members = [(7, "canciones"), (8, "sodimac"), (9, "Descargas")];
    let index = members.iter().position(|(id, _)| *id == active).unwrap();
    vec![
        PaneVm {
            id: active,
            w: 560.0,
            h: 300.0,
            active: true,
            title: members[index].1.into(),
            tabs: ModelRc::new(VecModel::from(
                members
                    .iter()
                    .map(|(id, label)| tab(*id, label, *id == active))
                    .collect::<Vec<_>>(),
            )),
            active_tab_index: index as i32,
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
    ]
}

fn setup() -> (Rc<MinimalSoftwareWindow>, AppWindow, Log) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    // Cada test corre en su propio hilo y la plataforma de Slint es por hilo.
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    ui.set_panes(ModelRc::new(VecModel::from(panes_with_active(7))));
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
    // Un segundo clic inmediato en la misma «x» (en la app real, la de la pestaña siguiente,
    // que quedó bajo el puntero) se ignora durante la guarda de 400 ms…
    click(&window, SECOND_TAB_CLOSE_X, BAR_Y, PointerEventButton::Left);
    assert!(taken(&log).is_empty(), "doble clic no cierra dos pestañas");
    // …y pasada la guarda la «x» vuelve a responder.
    advance(450);
    click(&window, SECOND_TAB_CLOSE_X, BAR_Y, PointerEventButton::Left);
    assert_eq!(taken(&log), vec!["close 8"]);
    // Un clic en el resto de la pestaña la selecciona (y no la cierra).
    click(&window, SECOND_TAB_X, BAR_Y, PointerEventButton::Left);
    assert_eq!(taken(&log), vec!["select 8"]);
}

#[test]
fn clic_derecho_en_una_pestana_abre_su_menu() {
    let (window, _ui, log) = setup();
    // El menú se abre bajo la barra (y = 34 + 26 = 60) en la X del clic: 4 px de relleno y dos
    // filas de 26 px separadas por 1 px → «Cerrar» centrada en y = 77, «Separar» en y = 104.
    click(&window, SECOND_TAB_X, BAR_Y, PointerEventButton::Right);
    assert!(
        taken(&log).is_empty(),
        "el clic derecho solo abre el menú: ni selecciona ni cierra el panel"
    );
    click(
        &window,
        SECOND_TAB_X + 60.0,
        MENU_CLOSE_Y,
        PointerEventButton::Left,
    );
    assert_eq!(taken(&log), vec!["close 8"], "«Cerrar pestaña»");

    click(&window, SECOND_TAB_X, BAR_Y, PointerEventButton::Right);
    click(
        &window,
        SECOND_TAB_X + 60.0,
        MENU_DETACH_Y,
        PointerEventButton::Left,
    );
    assert_eq!(taken(&log), vec!["detach 8"], "«Separar pestaña»");

    // Esc cierra el menú sin actuar: el clic posterior ya no cae en «Separar pestaña».
    click(&window, SECOND_TAB_X, BAR_Y, PointerEventButton::Right);
    key(&window, Key::Escape);
    click(
        &window,
        SECOND_TAB_X + 60.0,
        MENU_DETACH_Y,
        PointerEventButton::Left,
    );
    assert!(
        !taken(&log).iter().any(|c| c.starts_with("detach")),
        "Esc debe cerrar el menú"
    );
}

/// Da el foco a la barra con un clic en la 1.ª pestaña y lo pasa a la 2.ª con →.
fn focus_second_tab(window: &MinimalSoftwareWindow, log: &Log) {
    click(window, 60.0, BAR_Y, PointerEventButton::Left);
    key(window, Key::RightArrow);
    taken(log);
}

#[test]
fn el_menu_abierto_con_teclado_se_opera_solo_con_teclado() {
    let (window, _ui, log) = setup();
    focus_second_tab(&window, &log);
    // Menú → (primera fila marcada) ↓ → Enter: «Separar pestaña» de la enfocada.
    key(&window, Key::Menu);
    key(&window, Key::DownArrow);
    key(&window, Key::Return);
    assert_eq!(taken(&log), vec!["detach 8"]);

    // Shift+F10 también lo abre; Enter sin mover la marca es «Cerrar pestaña».
    focus_second_tab(&window, &log);
    window.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(&window, Key::F10);
    window.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    key(&window, Key::Return);
    assert_eq!(taken(&log), vec!["close 8"]);

    // Esc cierra el menú sin actuar; ↓/Enter posteriores ya no llegan al menú.
    focus_second_tab(&window, &log);
    key(&window, Key::Menu);
    key(&window, Key::Escape);
    key(&window, Key::DownArrow);
    key(&window, Key::Return);
    assert!(
        !taken(&log)
            .iter()
            .any(|c| c.starts_with("detach") || c.starts_with("close")),
        "Esc debe cerrar el menú sin actuar"
    );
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

#[test]
fn con_un_panel_maximizado_las_pestanas_no_se_arrastran() {
    let (window, ui, log) = setup();
    ui.set_maximized_pane(7);
    press(&window, SECOND_TAB_GRIP_X, BAR_Y, PointerEventButton::Left);
    window.dispatch_event(WindowEvent::PointerMoved {
        position: at(700.0, 150.0),
    });
    release(&window, 700.0, 150.0, PointerEventButton::Left);
    let calls = taken(&log);
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("move") || c.starts_with("drop")),
        "sin arrastre con un panel maximizado: {calls:?}"
    );
}

/// Elegir una pestaña inactiva con el mouse reconstruye los paneles (como `sync_layout`, con
/// `set_vec`): la barra nueva debe recuperar el foco para que Shift+F10 / Menú / ←/→ sigan
/// funcionando sin otro clic.
#[test]
fn tras_elegir_una_pestana_inactiva_la_barra_conserva_el_foco() {
    let (window, ui, log) = setup();
    let panes = Rc::new(VecModel::from(panes_with_active(7)));
    ui.set_panes(ModelRc::from(panes.clone()));
    ui.on_tab_select({
        let log = log.clone();
        let panes = panes.clone();
        move |id| {
            log.borrow_mut().push(format!("select {id}"));
            panes.set_vec(panes_with_active(id));
        }
    });
    window.request_redraw();
    window.draw_if_needed(|_| {});

    click(&window, SECOND_TAB_X, BAR_Y, PointerEventButton::Left);
    assert_eq!(taken(&log), vec!["select 8"]);
    // Pintar instancia la barra recreada (su `init` toma el foco).
    window.request_redraw();
    window.draw_if_needed(|_| {});

    window.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(&window, Key::F10);
    window.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    key(&window, Key::DownArrow);
    key(&window, Key::Return);
    assert_eq!(
        taken(&log),
        vec!["detach 8"],
        "el menú se abre por teclado sobre la pestaña recién elegida"
    );

    // ← mueve el foco a la 1.ª pestaña y Enter la elige (otra reconstrucción, mismo foco).
    key(&window, Key::LeftArrow);
    key(&window, Key::Return);
    assert_eq!(taken(&log), vec!["select 7"]);
}

/// Si el `select` no recrea la barra (Rust lo ignoró, panel maximizado, actualización en sitio),
/// la petición de foco expira: una recreación POSTERIOR de esa barra no le roba el foco a nadie.
#[test]
fn la_peticion_de_foco_de_un_select_sin_recreacion_expira() {
    let (window, ui, log) = setup();
    let panes = Rc::new(VecModel::from(panes_with_active(7)));
    ui.set_panes(ModelRc::from(panes.clone()));
    window.request_redraw();
    window.draw_if_needed(|_| {});

    // El handler de `setup` solo registra: la barra NO se recrea.
    click(&window, SECOND_TAB_X, BAR_Y, PointerEventButton::Left);
    assert_eq!(taken(&log), vec!["select 8"]);
    advance(300);

    // Más tarde el grupo pasa a mostrar el panel 8 por otro motivo: la barra nueva no toma el
    // foco, así que Shift+F10 → ↓ → Enter no llega a ningún menú.
    panes.set_vec(panes_with_active(8));
    window.request_redraw();
    window.draw_if_needed(|_| {});
    window.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(&window, Key::F10);
    window.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    key(&window, Key::DownArrow);
    key(&window, Key::Return);
    assert!(
        !taken(&log).iter().any(|c| c.starts_with("detach")),
        "una petición de foco vencida no debe aplicarse"
    );
}
