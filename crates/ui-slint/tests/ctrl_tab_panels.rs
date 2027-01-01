// Naygo — regresión: Ctrl+Tab recorre también los paneles que no toman el teclado.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Propiedades, Historial o Recientes no toman el teclado: mientras están activos, las teclas las
// sigue recibiendo el panel anterior. Ese panel se activaba con cualquier tecla, incluida Ctrl sola,
// así que Ctrl+Tab volvía siempre a Propiedades y no pasaba de ahí. Usa la AppWindow real; Rust se
// reemplaza por un modelo mínimo que activa el panel pedido y avanza uno con Ctrl+Tab.
use naygo_ui_gen::{AppWindow, PaneVm};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, Model, ModelRc, VecModel,
};
use std::{cell::RefCell, rc::Rc};

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

const FILES: i32 = 0;
const TREE: i32 = 1;
const INSPECTOR: i32 = 2;
const HISTORY: i32 = 3;
const BASKET: i32 = 7;

fn activate(panes: &VecModel<PaneVm>, id: i32) {
    for row in 0..panes.row_count() {
        let mut pane = panes.row_data(row).unwrap();
        if pane.active != (pane.id == id) {
            pane.active = pane.id == id;
            panes.set_row_data(row, pane);
        }
    }
}

fn active(panes: &VecModel<PaneVm>) -> usize {
    panes.iter().position(|pane| pane.active).unwrap()
}

struct Bench {
    window: Rc<MinimalSoftwareWindow>,
    panes: Rc<VecModel<PaneVm>>,
    /// Teclas que no son Ctrl+Tab, con el panel que estaba activo al llegar.
    keys: Rc<RefCell<Vec<(String, usize)>>>,
    _ui: AppWindow,
}

impl Bench {
    /// Un panel por cada propósito, uno al lado del otro; el primero queda activo.
    fn new(purposes: &[i32]) -> Self {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
        let ui = AppWindow::new().unwrap();
        let panes = Rc::new(VecModel::from(
            purposes
                .iter()
                .enumerate()
                .map(|(i, purpose)| PaneVm {
                    id: i as i32 + 1,
                    purpose: *purpose,
                    x: i as f32 * 300.0,
                    w: 296.0,
                    h: 300.0,
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        ));
        ui.set_panes(ModelRc::from(panes.clone()));
        ui.on_activate({
            let panes = panes.clone();
            move |id| activate(&panes, id)
        });
        let keys: Rc<RefCell<Vec<(String, usize)>>> = Rc::default();
        ui.on_key({
            let (panes, keys) = (panes.clone(), keys.clone());
            move |text, ctrl, _, _| {
                if ctrl && text == slint::SharedString::from(Key::Tab) {
                    activate(
                        &panes,
                        ((active(&panes) + 1) % panes.row_count()) as i32 + 1,
                    );
                } else {
                    keys.borrow_mut().push((text.into(), active(&panes)));
                }
            }
        });
        ui.show().unwrap();
        window.set_size(slint::PhysicalSize::new(1300, 400));
        let bench = Self {
            window,
            panes,
            keys,
            _ui: ui,
        };
        bench.settle();
        activate(&bench.panes, 1);
        bench.settle();
        // El usuario parte con un clic en el primer panel: el teclado queda ahí.
        bench.click(150.0, 250.0);
        bench
    }

    /// Aplica los cambios de panel activo y el foco que traen.
    fn settle(&self) {
        slint::platform::update_timers_and_animations();
        self.window.request_redraw();
        self.window.draw_if_needed(|_| {});
        slint::platform::update_timers_and_animations();
    }

    fn click(&self, x: f32, y: f32) {
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        self.window
            .dispatch_event(WindowEvent::PointerMoved { position });
        self.window
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        self.window
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        self.settle();
    }

    fn press(&self, text: impl Into<slint::SharedString>) {
        self.window
            .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
        self.settle();
    }

    fn release(&self, text: impl Into<slint::SharedString>) {
        self.window
            .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
        self.settle();
    }

    fn ctrl_tab(&self) -> usize {
        self.press(Key::Control);
        self.press(Key::Tab);
        self.release(Key::Tab);
        self.release(Key::Control);
        active(&self.panes)
    }
}

/// Suelta Ctrl entre cada pulsación, como se usa de verdad: así fallaba.
#[test]
fn ctrl_tab_pasa_por_propiedades_e_historial_y_vuelve_al_principio() {
    let bench = Bench::new(&[FILES, INSPECTOR, HISTORY, TREE]);
    let visited: Vec<_> = (0..5).map(|_| bench.ctrl_tab()).collect();
    assert_eq!(visited, [1, 2, 3, 0, 1]);
}

/// La Bandeja también activaba su panel con cualquier tecla.
#[test]
fn ctrl_tab_sale_de_propiedades_viniendo_de_la_bandeja() {
    let bench = Bench::new(&[BASKET, INSPECTOR, FILES]);
    assert_eq!(
        (0..3).map(|_| bench.ctrl_tab()).collect::<Vec<_>>(),
        [1, 2, 0]
    );
}

/// Con Propiedades activo, los demás atajos siguen actuando sobre el panel de archivos.
#[test]
fn otra_tecla_en_propiedades_vuelve_al_panel_de_archivos() {
    let bench = Bench::new(&[FILES, INSPECTOR]);
    assert_eq!(bench.ctrl_tab(), 1);
    bench.press(Key::Control);
    assert_eq!(active(&bench.panes), 1, "Ctrl sola no cambia de panel");
    bench.keys.borrow_mut().clear();
    bench.press("c");
    assert_eq!(*bench.keys.borrow(), [("c".to_string(), 0)]);
}
