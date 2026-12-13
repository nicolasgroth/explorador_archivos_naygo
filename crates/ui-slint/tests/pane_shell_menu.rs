// Naygo — botón «Menú de Windows» de la barra de ruta del panel: emite el pedido con el ancla.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//! El cuarto botón de la barra (tras favorito, copiar ruta y vista profunda) pide el menú nativo
//! del Shell con el id del panel y un ancla bajo el botón. Los botones de los extremos de la barra
//! no se pliegan: la ruta del medio cede el ancho. Cada botón se ubica por su tooltip, recorriendo
//! la fila de la barra con el mouse, para no depender de medidas fijas.
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition,
};
use std::{cell::RefCell, rc::Rc, time::Duration};

slint::slint! {
    import { FilePanel } from "../../ui-gen/ui/file-panel.slint";
    export { Theme } from "../../ui-gen/ui/theme.slint";
    export { Tr } from "../../ui-gen/ui/i18n.slint";
    export component ShellMenuProbe inherits Window {
        in property <length> panel-width: 640px;
        width: 640px; height: 220px;
        callback shell-menu(int, length, length);
        callback tip(string);
        FilePanel {
            x: 0px; y: 0px; width: root.panel-width; height: 220px;
            pane-id: 7; active: true;
            // Con historial: los botones deshabilitados no muestran tooltip.
            can-go-back: true; can-go-forward: true;
            segments: [{label:"D:\\",path:"D:\\"},{label:"Ejemplo",path:"D:\\Ejemplo"}];
            shell-menu(id, x, y) => { root.shell-menu(id, x, y); }
            hover-tip(t, x, y) => { root.tip(t); }
        }
    }
}

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
}
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        Duration::ZERO
    }
}

/// Fila de la barra de ruta (centro vertical de sus botones).
const BAR_Y: f32 = 14.0;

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
}

/// Los `changed has-hover` de Slint corren diferidos: se procesan al actualizar timers y pintar.
fn pump(window: &MinimalSoftwareWindow) {
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut pixels = vec![slint::Rgb8Pixel::default(); 640 * 220];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, 640);
    });
}

/// Primer x (de derecha a izquierda) cuya posición sobre la barra muestra el tooltip `wanted`.
fn find_by_tip(
    window: &MinimalSoftwareWindow,
    tips: &RefCell<Vec<String>>,
    width: f32,
    wanted: &str,
) -> Option<f32> {
    let mut x = width - 2.0;
    while x > 0.0 {
        tips.borrow_mut().clear();
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, BAR_Y),
        });
        pump(window);
        if tips.borrow().iter().any(|tip| tip == wanted) {
            return Some(x);
        }
        x -= 2.0;
    }
    None
}

struct Probe {
    window: Rc<MinimalSoftwareWindow>,
    ui: ShellMenuProbe,
    /// Tooltips recibidos (en orden). Al cruzar de un botón a otro llegan dos: «» y el nuevo.
    tips: Rc<RefCell<Vec<String>>>,
    requests: Rc<RefCell<Vec<(i32, f32, f32)>>>,
}

fn probe(panel_width: f32) -> Probe {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    // Cada test corre en su propio hilo: la plataforma es por hilo.
    slint::platform::set_platform(Box::new(Headless {
        window: window.clone(),
    }))
    .unwrap();
    let ui = ShellMenuProbe::new().unwrap();
    ui.set_panel_width(panel_width);
    let tips = Rc::new(RefCell::new(Vec::new()));
    ui.on_tip({
        let tips = tips.clone();
        move |t| tips.borrow_mut().push(t.to_string())
    });
    let requests = Rc::new(RefCell::new(Vec::new()));
    ui.on_shell_menu({
        let requests = requests.clone();
        move |id, x, y| requests.borrow_mut().push((id, x, y))
    });
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(640, 220));
    Probe {
        window,
        ui,
        tips,
        requests,
    }
}

#[test]
fn boton_pide_el_menu_de_windows_anclado_bajo_el_boton() {
    let p = probe(640.0);
    let tip = p.ui.global::<Tr>().get_pathbar_shell_menu_tip().to_string();
    let deep_tip = p.ui.global::<Tr>().get_deep_view_tip().to_string();
    let x = find_by_tip(&p.window, &p.tips, 640.0, &tip)
        .expect("el panel ancho muestra el botón «Menú de Windows»");
    let deep_x = find_by_tip(&p.window, &p.tips, 640.0, &deep_tip)
        .expect("la vista profunda sigue en la barra");
    assert!(x > deep_x, "el botón va a la derecha de la vista profunda");

    p.window.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(x, BAR_Y),
    });
    pump(&p.window);
    p.tips.borrow_mut().clear();
    click(&p.window, x, BAR_Y);
    let requests = p.requests.borrow();
    assert_eq!(requests.len(), 1, "un clic, un pedido");
    let (id, ax, ay) = requests[0];
    assert_eq!(id, 7);
    // Ancla: esquina inferior izquierda del botón (26 px de ancho, bajo la fila de la barra).
    assert!(
        ax <= x && x - ax <= 26.0,
        "ancla x {ax} junto al botón en {x}"
    );
    assert!(ay > BAR_Y && ay <= 30.0, "ancla y {ay} bajo la barra");
    assert_eq!(
        p.tips.borrow().last().map(String::as_str),
        Some(""),
        "el tooltip se apaga antes de abrir el menú modal"
    );
}

/// Barra en tres zonas: navegación a la izquierda y ☆, copiar, vista profunda y menú de Windows
/// a la derecha siguen visibles y en orden en paneles angostos; la ruta ocupa el medio. Solo en un
/// panel de 300 px o menos se pliegan los ⌄ de historial.
#[test]
fn zonas_fijas_de_la_barra_siguen_visibles_en_panel_angosto() {
    // Una sola sonda por hilo (la plataforma de Slint se fija una vez): cambia el ancho del panel.
    let p = probe(640.0);
    for (width, history_visible) in [(388.0, true), (320.0, true), (300.0, false), (240.0, false)] {
        p.ui.set_panel_width(width);
        pump(&p.window);
        let tr = p.ui.global::<Tr>();
        let find = |tip: String| find_by_tip(&p.window, &p.tips, width, &tip);
        let back = find(tr.get_nav_back_tip().to_string());
        let forward = find(tr.get_nav_forward_tip().to_string());
        let up = find(tr.get_toolbar_up_tip().to_string());
        let more = find(tr.get_pathbar_more_tip().to_string());
        let fav = find(tr.get_pathbar_fav_tip().to_string());
        let copy = find(tr.get_pathbar_copy_tip().to_string());
        let deep = find(tr.get_deep_view_tip().to_string());
        let shell = find(tr.get_pathbar_shell_menu_tip().to_string());
        let order = [back, forward, up, more, fav, copy, deep, shell];
        assert!(
            order.iter().all(Option::is_some),
            "a {width} px todos los botones fijos se ven: {order:?}"
        );
        let xs: Vec<f32> = order.iter().map(|x| x.unwrap()).collect();
        assert!(
            xs.windows(2).all(|pair| pair[0] < pair[1]),
            "a {width} px van en orden: {xs:?}"
        );
        let history = find(tr.get_nav_back_history_tip().to_string());
        assert_eq!(
            history.is_some(),
            history_visible,
            "⌄ de historial a {width} px"
        );
        // La navegación de la izquierda es compacta: ‹ ⌄ › ⌄ ↑ caben en ~75 px.
        assert!(up.unwrap() < 80.0, "↑ termina antes de 80 px: {up:?}");
    }
}

#[test]
fn el_icono_de_cuatro_ventanas_se_pinta_en_la_barra() {
    // Humo de render: el botón dibuja trazos (no queda un hueco transparente).
    let p = probe(640.0);
    let tip = p.ui.global::<Tr>().get_pathbar_shell_menu_tip().to_string();
    let x = find_by_tip(&p.window, &p.tips, 640.0, &tip).unwrap() as usize;
    // Sacar el mouse para pintar el estado de reposo.
    p.window.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(320.0, 200.0),
    });
    const W: usize = 640;
    const H: usize = 220;
    p.window.request_redraw();
    let mut pixels = vec![slint::Rgb8Pixel::default(); W * H];
    p.window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, W);
    });
    let background = pixels[3 * W + x];
    // `x` es el borde derecho del botón (la búsqueda va de derecha a izquierda); se mira solo su
    // interior (26 px de ancho): ni el borde del panel ni los botones vecinos.
    let distinct = (6..22)
        .flat_map(|y| ((x - 22)..(x - 4)).map(move |xx| (y, xx)))
        .filter(|&(y, xx)| pixels[y * W + xx] != background)
        .count();
    assert!(
        distinct > 20,
        "el ícono pinta trazos visibles ({distinct} px)"
    );
}
