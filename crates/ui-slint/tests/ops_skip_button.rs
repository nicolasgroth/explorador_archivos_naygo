// Naygo — «Saltar» en la tarjeta de una operación en curso: cuándo aparece y qué archivo pide.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Key, Platform, WindowAdapter, WindowEvent,
    },
    ComponentHandle, Model, VecModel,
};
use std::{cell::RefCell, rc::Rc};

slint::slint! {
    import { OpsPanel } from "../../ui-gen/ui/ops-panel.slint";
    import { OpRowVm } from "../../ui-gen/ui/types.slint";
    export { OpRowVm }
    export component SkipProbe inherits Window {
        width: 640px; height: 300px;
        in property <[OpRowVm]> running;
        callback acted(string, int, int);
        OpsPanel {
            width: 100%; height: 100%; active: true;
            running-rows: root.running; running-count: root.running.length;
            pause(id) => { root.acted("pausar", id, 0); }
            skip(id, file) => { root.acted("saltar", id, file); }
            cancel(id) => { root.acted("cancelar", id, 0); }
            cancel-all => { root.acted("cancelar todo", 0, 0); }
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
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut vec![slint::Rgb8Pixel::default(); 640 * 300], 640);
    });
}

#[test]
fn saltar_pide_el_archivo_visible_y_solo_aparece_si_se_puede() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = SkipProbe::new().unwrap();
    let acted = Rc::new(RefCell::new(Vec::<(String, i32, i32)>::new()));
    ui.on_acted({
        let acted = acted.clone();
        move |what, id, file| acted.borrow_mut().push((what.into(), id, file))
    });
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(640, 300));

    let row = |skip_id: i32, offers_skip: bool| OpRowVm {
        index: 17,
        running: true,
        skip_id,
        offers_skip,
        detail: "Archivo 2 de 5".into(),
        ..Default::default()
    };
    let rows = Rc::new(VecModel::from(vec![row(0, false)]));
    ui.set_running(slint::ModelRc::from(rows.clone()));

    // Recorre los botones con Tab y los pulsa con Enter; mantener Enter apretado no repite.
    let actions = |skip_id: i32, offers_skip: bool| {
        rows.set_row_data(0, row(skip_id, offers_skip));
        pump(&window);
        acted.borrow_mut().clear();
        for _ in 0..6 {
            for event in [
                WindowEvent::KeyPressed {
                    text: Key::Tab.into(),
                },
                WindowEvent::KeyPressed {
                    text: Key::Return.into(),
                },
                WindowEvent::KeyPressRepeated {
                    text: Key::Return.into(),
                },
            ] {
                window.dispatch_event(event);
                pump(&window);
            }
        }
        acted.borrow().clone()
    };

    let with = actions(9, true);
    let skips: Vec<_> = with.iter().filter(|a| a.0 == "saltar").collect();
    assert!(!skips.is_empty(), "{with:?}");
    assert!(skips.iter().all(|a| (a.1, a.2) == (17, 9)), "{with:?}");
    assert!(
        with.windows(2).all(|pair| pair[0] != pair[1]),
        "la tecla apretada no repite la acción: {with:?}"
    );
    let order: Vec<_> = with.iter().map(|a| a.0.as_str()).collect();
    assert!(
        order
            .windows(3)
            .any(|three| three == ["pausar", "saltar", "cancelar"]),
        "va entre Pausar y Cancelar: {order:?}"
    );

    // Apagado (el archivo de ahora no se puede saltar): sigue en su lugar, pero no actúa.
    let disabled = actions(0, true);
    assert!(disabled.iter().any(|a| a.0 == "pausar"), "{disabled:?}");
    assert!(disabled.iter().all(|a| a.0 != "saltar"), "{disabled:?}");

    // Con el mouse vale el archivo que se veía al APRETAR, aunque la tarjeta cambie antes de soltar.
    let mut clicked = Vec::new();
    for (x, y) in (560..636)
        .step_by(6)
        .flat_map(|x| (36..120).step_by(8).map(move |y| (x, y)))
    {
        let position = slint::LogicalPosition::new(x as f32, y as f32);
        let button = slint::platform::PointerEventButton::Left;
        rows.set_row_data(0, row(9, true));
        pump(&window);
        acted.borrow_mut().clear();
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        rows.set_row_data(0, row(10, true));
        pump(&window);
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        clicked.extend(acted.borrow().iter().filter(|a| a.0 == "saltar").cloned());
    }
    assert!(!clicked.is_empty(), "el mouse alcanza el botón");
    assert!(clicked.iter().all(|a| (a.1, a.2) == (17, 9)), "{clicked:?}");

    let without = actions(0, false);
    assert!(without.iter().any(|a| a.0 == "pausar"), "{without:?}");
    assert!(without.iter().all(|a| a.0 != "saltar"), "{without:?}");
    ui.hide().unwrap();
}
