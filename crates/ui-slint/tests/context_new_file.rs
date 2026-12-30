// Naygo — interacción de puntero con el submenú «Nuevo archivo ▸».
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition,
};
use std::{cell::RefCell, rc::Rc};

slint::slint! {
    import { ContextMenu } from "../../ui-gen/ui/context-menu.slint";
    import { NewFileRowVm } from "../../ui-gen/ui/types.slint";
    export component NewFileProbe inherits Window {
        width: 800px; height: 400px;
        in property <length> menu-x: 100px;
        in property <bool> many: false;
        property <[NewFileRowVm]> short: [{ label: "Vacío" }, { label: "Texto" }, { label: "Word" }];
        property <[NewFileRowVm]> long: [
            { label: "0" }, { label: "1" }, { label: "2" }, { label: "3" }, { label: "4" },
            { label: "5" }, { label: "6" }, { label: "7" }, { label: "8" }, { label: "9" },
            { label: "10" }, { label: "11" }, { label: "12" }, { label: "13" }, { label: "14" },
            { label: "15" }, { label: "16" }, { label: "17" }, { label: "18" }, { label: "19" },
        ];
        callback new-file(int);
        callback explorer();
        ContextMenu {
            width: 100%; height: 100%;
            vm: { active: true, x: root.menu-x, y: 10px, folder-mode: true, target-is-folder: true };
            new-file-rows: root.many ? root.long : root.short;
            new-file(i) => { root.new-file(i); }
            explorer => { root.explorer(); }
        }
    }
}

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

fn pump(window: &MinimalSoftwareWindow) {
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        window.draw_if_needed(|renderer| {
            let mut pixels = vec![slint::Rgb8Pixel::default(); 800 * 400];
            renderer.render(&mut pixels, 800);
        });
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn move_through(window: &MinimalSoftwareWindow, points: &[(f32, f32)]) {
    for &(x, y) in points {
        window.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
        pump(window);
    }
}

fn click(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    // El ScrollView retiene el clic un instante para distinguirlo de un arrastre.
    std::thread::sleep(std::time::Duration::from_millis(120));
    pump(window);
}

/// Centro de la fila «Nuevo archivo ▸»: menú en y=10, margen 4, «Abrir ▸» (26+1), línea (1+1),
/// «Nueva carpeta…» (26+1).
const ROW_Y: f32 = 10. + 4. + 29. + 27. + 13.;

#[test]
fn se_abre_junto_a_su_fila_y_entrega_la_fila_elegida() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = NewFileProbe::new().unwrap();
    let chosen = Rc::new(RefCell::new(Vec::new()));
    ui.on_new_file({
        let chosen = chosen.clone();
        move |i| chosen.borrow_mut().push(i)
    });
    ui.on_explorer({
        let chosen = chosen.clone();
        move || chosen.borrow_mut().push(-1)
    });
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(800, 400));
    pump(&window);

    // Pasar por «Abrir ▸» no debe dejar su submenú abierto ni cerrar el de «Nuevo archivo ▸».
    move_through(&window, &[(150., 25.), (150., ROW_Y)]);
    std::thread::sleep(std::time::Duration::from_millis(300));
    move_through(&window, &[(200., ROW_Y), (300., ROW_Y), (330., ROW_Y)]);
    // La primera fila queda a la altura de la que abrió el submenú.
    click(&window, 330., ROW_Y);
    assert_eq!(*chosen.borrow(), [0]);
    // Segunda fila: tras la línea separadora (26 + 1 + 1 + 1).
    move_through(&window, &[(330., ROW_Y + 29.)]);
    click(&window, 330., ROW_Y + 29.);
    assert_eq!(*chosen.borrow(), [0, 1]);

    // Recorrer las filas hacia arriba y quedarse quieto no lo cierra.
    move_through(
        &window,
        &[(330., ROW_Y + 56.), (330., ROW_Y + 29.), (330., ROW_Y)],
    );
    std::thread::sleep(std::time::Duration::from_millis(300));
    pump(&window);
    click(&window, 330., ROW_Y);
    assert_eq!(*chosen.borrow(), [0, 1, 0]);

    // Junto al borde derecho se abre hacia la izquierda.
    move_through(&window, &[(5., 5.)]);
    std::thread::sleep(std::time::Duration::from_millis(300));
    ui.set_menu_x(700.0);
    pump(&window);
    move_through(
        &window,
        &[(700., ROW_Y), (600., ROW_Y), (580., ROW_Y), (400., ROW_Y)],
    );
    click(&window, 400., ROW_Y);
    assert_eq!(*chosen.borrow(), [0, 1, 0, 0]);

    // Con más tipos que alto de ventana, la rueda llega al último.
    ui.set_many(true);
    pump(&window);
    for _ in 0..20 {
        window.dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(400., 200.),
            delta_x: 0.,
            delta_y: -60.,
        });
        pump(&window);
    }
    move_through(&window, &[(400., 380.)]);
    click(&window, 400., 380.);
    assert_eq!(chosen.borrow().last(), Some(&19));
}
