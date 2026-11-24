// Naygo — el editor de ruta del panel (único editor desde 0.5.7) con teclado, clics y render software.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//! Reemplaza la prueba del campo de ruta de la toolbar: el mismo contrato (borrador intacto,
//! sugerencias por teclado y por clic, Enter confirma, Esc cancela, el error no pisa el borrador)
//! se verifica ahora sobre el `FilePanel` real a un ancho angosto.
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle,
};
use std::{cell::RefCell, rc::Rc};

slint::slint! {
    import { FilePanel } from "../../ui-gen/ui/file-panel.slint";
    export { Theme } from "../../ui-gen/ui/theme.slint";
    export { Tr } from "../../ui-gen/ui/i18n.slint";
    export component PaneEditorProbe inherits Window {
        width: 280px; height: 220px;
        in-out property <string> value;
        in property <bool> editing;
        in property <int> session;
        in property <[string]> suggestions;
        in property <string> error;
        // El foco de teclado está en el listado (el FocusScope del panel), no en el editor.
        out property <bool> list-focused: panel.has-focus;
        callback changed-text(string);
        callback commit(string);
        callback cancel();
        callback suggest(string);
        callback copied();
        callback fav();
        callback key(string, bool);
        panel := FilePanel {
            x: 0px; y: 0px; width: 280px; height: 220px;
            pane-id: 7; active: true;
            segments: [{label:"C:",path:"C:\\",root:true},{label:"carpeta",path:"C:\\carpeta"}];
            copy-path(id) => { root.copied(); }
            fav-toggle(id) => { root.fav(); }
            key(text, ctrl, shift, alt) => { root.key(text, ctrl); }
            editing: root.editing;
            edit-text <=> root.value;
            edit-session: root.session;
            suggestions: root.suggestions;
            edit-error: root.error;
            path-edit-changed(id, v) => { root.changed-text(v); }
            path-edit-commit(id, v) => { root.commit(v); }
            path-edit-cancel(id) => { root.cancel(); }
            suggestion-clicked(id, v) => { root.suggest(v); }
        }
    }
}
struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}
const W: usize = 280;
const H: usize = 220;
fn render(window: &MinimalSoftwareWindow) -> Vec<slint::Rgb8Pixel> {
    window.request_redraw();
    let mut pixels = vec![slint::Rgb8Pixel::default(); W * H];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, W);
    });
    pixels
}
// Un bucle real pinta un cuadro antes de que corran los timers de 0 ms que dan el foco.
fn pump(window: &MinimalSoftwareWindow) {
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        render(window);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}
fn key(ui: &PaneEditorProbe, window: &MinimalSoftwareWindow, value: slint::SharedString) {
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: value.clone(),
    });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: value });
    pump(window);
}
fn click(ui: &PaneEditorProbe, window: &MinimalSoftwareWindow, x: f32, y: f32) {
    let position = slint::LogicalPosition::new(x, y);
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    pump(window);
}

#[test]
fn pane_editor_preserves_draft_and_handles_suggestions_at_narrow_width() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = PaneEditorProbe::new().unwrap();
    let changes = Rc::new(RefCell::new(Vec::new()));
    let commits = Rc::new(RefCell::new(Vec::new()));
    let cancels = Rc::new(RefCell::new(0));
    let suggestions = Rc::new(RefCell::new(Vec::new()));
    ui.on_changed_text({
        let n = changes.clone();
        move |v| n.borrow_mut().push(v.to_string())
    });
    ui.on_commit({
        let n = commits.clone();
        move |v| n.borrow_mut().push(v.to_string())
    });
    ui.on_cancel({
        let n = cancels.clone();
        move || *n.borrow_mut() += 1
    });
    ui.on_suggest({
        let n = suggestions.clone();
        move |v| n.borrow_mut().push(v.to_string())
    });
    let confirmed = format!("C:\\{}", "carpeta\\".repeat(40));
    ui.set_value(confirmed.into());
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(W as u32, H as u32));
    pump(&window);
    ui.set_editing(true);
    ui.set_session(1);
    pump(&window);
    // El editor abre con la ruta completa seleccionada: escribir la reemplaza.
    key(&ui, &window, "subcarpeta ñ".into());
    assert_eq!(ui.get_value(), "subcarpeta ñ");
    assert_eq!(
        changes.borrow().last().map(String::as_str),
        Some("subcarpeta ñ")
    );
    // Un error de validación no pisa ni confirma el borrador.
    ui.set_error("Carpeta no encontrada".into());
    pump(&window);
    assert_eq!(ui.get_value(), "subcarpeta ñ");
    assert!(commits.borrow().is_empty());
    ui.set_error("".into());
    ui.set_suggestions(Rc::new(slint::VecModel::from(vec!["uno".into(), "dos".into()])).into());
    pump(&window);
    // ↓ + Enter acepta la sugerencia resaltada sin confirmar la navegación.
    key(&ui, &window, Key::DownArrow.into());
    key(&ui, &window, Key::Return.into());
    assert_eq!(*suggestions.borrow(), vec!["uno"]);
    assert!(commits.borrow().is_empty());
    // Clic en la segunda sugerencia de la lista flotante bajo el editor.
    click(&ui, &window, 60., SECOND_SUGGESTION_Y);
    assert_eq!(*suggestions.borrow(), vec!["uno", "dos"]);
    // Evidencia: editor abierto con sugerencias a 280 px.
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V3");
    std::fs::create_dir_all(&out).unwrap();
    let pixels = render(&window);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(
        out.join("pane-editor-280.png"),
        &bytes,
        W as u32,
        H as u32,
        image::ColorType::Rgb8,
    )
    .unwrap();
    ui.set_suggestions(slint::ModelRc::default());
    pump(&window);
    key(&ui, &window, Key::Return.into());
    assert_eq!(*commits.borrow(), vec!["subcarpeta ñ"]);
    key(&ui, &window, Key::Escape.into());
    assert_eq!(*cancels.borrow(), 1);

    // Al cerrar el editor (Rust baja `editing` tras Esc) el foco vuelve al listado.
    ui.set_editing(false);
    pump(&window);
    assert!(
        ui.get_list_focused(),
        "tras Esc el foco debe volver al listado"
    );

    // Ctrl+L desde el listado llega a Rust como atajo (allí es «editar ruta»).
    let keys = Rc::new(RefCell::new(Vec::new()));
    ui.on_key({
        let n = keys.clone();
        move |text, ctrl| n.borrow_mut().push((text.to_string(), ctrl))
    });
    ctrl_key(&ui, &window, "l");
    assert_eq!(
        keys.borrow().last().cloned(),
        Some(("l".to_string(), true)),
        "Ctrl+L debe llegar a Rust desde el listado"
    );
    // Rust abre el editor: el listado suelta el foco.
    ui.set_editing(true);
    ui.set_session(2);
    pump(&window);
    assert!(
        !ui.get_list_focused(),
        "con el editor abierto el foco es del editor"
    );

    // Mientras se edita siguen visibles y operativos favorito y copiar, sin cerrar el editor.
    let copies = Rc::new(RefCell::new(0));
    let favs = Rc::new(RefCell::new(0));
    ui.on_copied({
        let n = copies.clone();
        move || *n.borrow_mut() += 1
    });
    ui.on_fav({
        let n = favs.clone();
        move || *n.borrow_mut() += 1
    });
    key(&ui, &window, "otra".into());
    click(&ui, &window, EDIT_FAV_X, BAR_Y);
    click(&ui, &window, EDIT_COPY_X, BAR_Y);
    assert_eq!(
        *favs.borrow(),
        1,
        "favorito debe responder con el editor abierto"
    );
    assert_eq!(
        *copies.borrow(),
        1,
        "copiar debe responder con el editor abierto"
    );
    assert_eq!(
        ui.get_value(),
        "otra",
        "favorito y copiar no tocan el borrador"
    );
    // Evidencia: editor abierto con favorito y copiar a 280 px.
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agent-out/lote-visual/V4");
    std::fs::create_dir_all(&out).unwrap();
    let pixels = render(&window);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(
        out.join("pane-editor-280-fav-copiar.png"),
        &bytes,
        W as u32,
        H as u32,
        image::ColorType::Rgb8,
    )
    .unwrap();

    // Sin reabrir el editor (ninguna sesión nueva), se sigue escribiendo justo después de los
    // clics: el foco quedó en el campo y el texto se agrega al final del borrador.
    key(&ui, &window, "X".into());
    assert_eq!(
        ui.get_value(),
        "otraX",
        "tras favorito y copiar el foco debe seguir en el editor"
    );
    // Enter confirma y el foco vuelve al listado.
    key(&ui, &window, Key::Return.into());
    assert_eq!(commits.borrow().last().map(String::as_str), Some("otraX"));
    ui.set_editing(false);
    pump(&window);
    assert!(
        ui.get_list_focused(),
        "tras Enter el foco debe volver al listado"
    );
    ui.hide().unwrap();
}

fn ctrl_key(ui: &PaneEditorProbe, window: &MinimalSoftwareWindow, text: &str) {
    let control: slint::SharedString = Key::Control.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: control.clone(),
    });
    key(ui, window, text.into());
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: control });
    pump(window);
}

// Barra de ruta del panel: 28 px de alto. En edición, a la derecha del campo van favorito
// (24 px) y copiar (26 px), en ese orden.
const BAR_Y: f32 = 14.0;
const EDIT_COPY_X: f32 = 280.0 - 13.0;
const EDIT_FAV_X: f32 = 280.0 - 26.0 - 12.0;

// Centro de la segunda fila de sugerencias (barra de ruta 28 px + borde + una fila de 22 px).
const SECOND_SUGGESTION_Y: f32 = 63.0;
