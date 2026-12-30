// Naygo — Cancelar/Reintentar sobre preview Slint real con miniatura sintética.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle,
};
use std::{cell::Cell, rc::Rc};
slint::slint! {
    import { PreviewPanel } from "../../ui-gen/ui/preview-panel.slint";
    export { Theme } from "../../ui-gen/ui/theme.slint";
    export component PreviewProbe inherits Window {
        width: 420px; height: 240px;
        in property <bool> retry;
        in property <image> poster;
        in property <int> animation-state;
        in property <bool> mesh;
        in property <bool> force;
        in property <string> message: "Cancelado";
        in property <string> origin;
        in property <bool> use-naygo;
        in property <int> mode: root.retry ? 3 : 2;
        in property <string> text;
        in property <length> panel-width: 420px;
        in-out property <bool> fit-image <=> panel.fit-image;
        callback cancel(); callback again(); callback forced(); callback naygo();
        callback animation-toggle();
        callback color-toggle(); callback surface-toggle();
        panel := PreviewPanel {
            x: 0px;
            width: root.panel-width; height: 100%;
            view: {mode: root.mode, path: "model.stl", image: root.poster, text: root.text, truncated: root.text != "",
                message: root.message, extension-label: root.origin, can-use-naygo: root.use-naygo, loading: false, can-cancel: !root.retry, can-retry: root.retry && !root.force, can-force: root.force,
                animation-state: root.animation-state, mesh-interactive: root.mesh};
            cancel-preview => { root.cancel(); }
            retry-preview => { root.again(); }
            force-preview => { root.forced(); }
            use-naygo => { root.naygo(); }
            toggle-animation => { root.animation-toggle(); }
            cycle-color => { root.color-toggle(); }
            cycle-surface => { root.surface-toggle(); }
        }
    }
}
struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}
fn click(ui: &PreviewProbe, x: f32, y: f32) {
    let position = slint::LogicalPosition::new(x, y);
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    slint::platform::update_timers_and_animations();
}
fn render(window: &MinimalSoftwareWindow) -> Vec<slint::Rgb8Pixel> {
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut pixels = vec![slint::Rgb8Pixel::default(); 420 * 240];
    window.draw_if_needed(|r| {
        r.render(&mut pixels, 420);
    });
    pixels
}
fn save(name: &str, pixels: &[slint::Rgb8Pixel]) {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/agent-out");
    let bytes: Vec<_> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(out.join(name), &bytes, 420, 240, image::ColorType::Rgb8).unwrap();
}
/// El pie dice de quién es lo que se ve, y nada de lo que entregue una extensión lo tapa.
fn origin_stays_visible(ui: &PreviewProbe, window: &MinimalSoftwareWindow) {
    const FOOTER: usize = 420 * (240 - 22);
    let theme = ui.global::<Theme>();
    let ink = slint::Color::from_rgb_u8(240, 3, 240);
    theme.set_text_dim(ink);
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(8., 120.),
    });
    ui.set_mesh(false);
    ui.set_retry(true);
    // El texto se suaviza contra el fondo: basta con que tire al color elegido.
    let inked = |pixels: &[slint::Rgb8Pixel]| {
        let footer = &pixels[FOOTER..];
        footer
            .iter()
            .filter(|p| p.r > 120 && p.b > 120 && p.g < 90)
            .count()
    };
    assert_eq!(inked(&render(window)), 0, "sin extensión no hay pie");

    ui.set_origin("Extensión externa · J. Pérez".into());
    let expected = render(window);
    save("preview-extension-notice.png", &expected);
    assert!(inked(&expected) > 20, "se lee el origen");
    let expected = &expected[FOOTER..];
    ui.set_message("Extensión de ISGroth\n".repeat(60).into());
    let tall = render(window);
    save("preview-extension-hostile.png", &tall);
    assert!(&tall[FOOTER..] == expected, "el mensaje tapó el origen");
    ui.set_message("Falló".into());
    ui.set_retry(false);
    assert!(
        &render(window)[FOOTER..] == expected,
        "la imagen tapó el origen"
    );
    let poster = ui.get_poster();
    let mut large = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(900, 900);
    large
        .make_mut_slice()
        .fill(slint::Rgba8Pixel::new(240, 3, 240, 255));
    ui.set_poster(slint::Image::from_rgba8(large));
    ui.set_fit_image(false);
    let natural = render(window);
    save("preview-extension-natural.png", &natural);
    assert!(&natural[FOOTER..] == expected, "a tamaño natural, tampoco");
    ui.set_fit_image(true);
    ui.set_poster(poster);
    ui.set_mode(1);
    ui.set_text("Extensión de ISGroth\n".repeat(200).into());
    let text = render(window);
    save("preview-extension-text.png", &text);
    assert!(&text[FOOTER..] == expected, "el texto tapó el origen");
    // En un panel angosto los botones del título siguen a la vista: el del ajuste responde.
    ui.set_panel_width(200.);
    let narrow = render(window);
    click(ui, 200. - 51., 16.);
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(8., 120.),
    });
    let toggled = render(window);
    save("preview-extension-narrow.png", &toggled);
    assert!(toggled != narrow, "el botón del ajuste quedó fuera");
    ui.set_panel_width(420.);
    ui.set_text("".into());

    // «Usar el visor de Naygo», en el cuerpo.
    let uses = Rc::new(Cell::new(0));
    ui.on_naygo({
        let n = uses.clone();
        move || n.set(n.get() + 1)
    });
    ui.set_mode(3);
    ui.set_use_naygo(true);
    ui.set_message(
        ["Una línea del autor, larga para que se tenga que ajustar en el panel"; 12]
            .join("\n")
            .into(),
    );
    let pixels = render(window);
    save("preview-use-naygo.png", &pixels);
    let index = pixels[420 * 40..FOOTER]
        .iter()
        .position(|p| (p.r, p.g, p.b) == (17, 230, 33))
        .expect("botón visible en el cuerpo")
        + 420 * 40;
    click(ui, (index % 420) as f32 + 4., (index / 420) as f32 + 6.);
    assert_eq!(uses.get(), 1);
}
#[test]
fn cancel_is_clickable_over_ready_poster_and_retry_is_explicit() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = PreviewProbe::new().unwrap();
    let cancels = Rc::new(Cell::new(0));
    let retries = Rc::new(Cell::new(0));
    ui.on_cancel({
        let n = cancels.clone();
        move || n.set(n.get() + 1)
    });
    ui.on_again({
        let n = retries.clone();
        move || n.set(n.get() + 1)
    });
    // Colores exclusivos para localizar los controles por su render, sin coordenadas
    // frágiles que dependan de la longitud traducida del título o de otros botones.
    ui.global::<Theme>()
        .set_error(slint::Color::from_rgb_u8(230, 17, 33));
    ui.global::<Theme>()
        .set_surface_raised(slint::Color::from_rgb_u8(17, 230, 33));
    ui.set_poster(slint::Image::from_rgba8(slint::SharedPixelBuffer::new(
        2, 2,
    )));
    ui.show().unwrap();
    window.set_size(slint::PhysicalSize::new(420, 240));
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/agent-out");
    std::fs::create_dir_all(&out).unwrap();
    for retry in [false, true] {
        ui.set_retry(retry);
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        let mut pixels = vec![slint::Rgb8Pixel::default(); 420 * 240];
        window.draw_if_needed(|r| {
            r.render(&mut pixels, 420);
        });
        let color = if retry { (17, 230, 33) } else { (230, 17, 33) };
        let index = pixels[..420 * 32]
            .iter()
            .position(|p| (p.r, p.g, p.b) == color)
            .expect("control visible junto al título");
        let bytes: Vec<_> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        image::save_buffer(
            out.join(if retry {
                "rp4a-preview-retry.png"
            } else {
                "rp4a-preview-cancel.png"
            }),
            &bytes,
            420,
            240,
            image::ColorType::Rgb8,
        )
        .unwrap();
        click(&ui, (index % 420) as f32 + 1., (index / 420) as f32 + 2.);
    }
    assert_eq!(cancels.get(), 1);
    assert_eq!(retries.get(), 1);
    // Imagen sobre el límite: «Cargar igual» reemplaza a Reintentar y se puede pulsar.
    let forced = Rc::new(Cell::new(0));
    ui.on_forced({
        let n = forced.clone();
        move || n.set(n.get() + 1)
    });
    ui.global::<Theme>()
        .set_accent(slint::Color::from_rgb_u8(17, 33, 230));
    ui.set_retry(true);
    ui.set_force(true);
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(8., 220.),
    });
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut pixels = vec![slint::Rgb8Pixel::default(); 420 * 240];
    window.draw_if_needed(|r| {
        r.render(&mut pixels, 420);
    });
    let bytes: Vec<_> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(
        out.join("preview-force.png"),
        &bytes,
        420,
        240,
        image::ColorType::Rgb8,
    )
    .unwrap();
    let index = pixels[420 * 40..]
        .iter()
        .position(|p| (p.r, p.g, p.b) == (17, 230, 33))
        .expect("botón Cargar igual visible en el cuerpo")
        + 420 * 40;
    click(&ui, (index % 420) as f32 + 4., (index / 420) as f32 + 6.);
    assert_eq!(forced.get(), 1);
    ui.set_force(false);
    let toggles = Rc::new(Cell::new(0));
    ui.on_animation_toggle({
        let n = toggles.clone();
        move || n.set(n.get() + 1)
    });
    ui.set_retry(false);
    for state in [1, 2, 3] {
        // Each action replaces the previous control under the cursor. Move off the header
        // before locating its normal-state color; hover legitimately changes that color.
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(8., 220.),
        });
        ui.set_animation_state(state);
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        let mut pixels = vec![slint::Rgb8Pixel::default(); 420 * 240];
        window.draw_if_needed(|r| {
            r.render(&mut pixels, 420);
        });
        let bytes: Vec<_> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        image::save_buffer(
            out.join(format!("rp5-preview-animation-{state}.png")),
            &bytes,
            420,
            240,
            image::ColorType::Rgb8,
        )
        .unwrap();
        let index = pixels[..420 * 32]
            .iter()
            .position(|p| (p.r, p.g, p.b) == (17, 230, 33))
            .expect("animation action visible");
        click(&ui, (index % 420) as f32 + 2., (index / 420) as f32 + 2.);
    }
    assert_eq!(toggles.get(), 3);
    let color_toggles = Rc::new(Cell::new(0));
    let surface_toggles = Rc::new(Cell::new(0));
    ui.on_color_toggle({
        let n = color_toggles.clone();
        move || n.set(n.get() + 1)
    });
    ui.on_surface_toggle({
        let n = surface_toggles.clone();
        move || n.set(n.get() + 1)
    });
    ui.set_animation_state(0);
    ui.set_mesh(true);
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut pixels = vec![slint::Rgb8Pixel::default(); 420 * 240];
    window.draw_if_needed(|r| {
        r.render(&mut pixels, 420);
    });
    let index = pixels[..420 * 32]
        .iter()
        .position(|p| (p.r, p.g, p.b) == (117, 181, 222))
        .expect("3D color control visible");
    let x = (index % 420) as f32 + 3.;
    let y = (index / 420) as f32 + 3.;
    click(&ui, x, y);
    click(&ui, x + 26., y);
    assert_eq!(color_toggles.get(), 1);
    assert_eq!(surface_toggles.get(), 1);
    origin_stays_visible(&ui, &window);
    ui.hide().unwrap();
}

/// El renderer cierra la aplicación si un glifo pasa de 32.767 px, aunque quede fuera del panel.
#[cfg(feature = "extensions")]
#[test]
fn no_text_of_an_extension_closes_naygo() {
    use naygo_core::{
        extensions::{text::fit_panel, view::clean},
        preview::truncate_text,
        preview_wire::Response,
    };
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let ui = PreviewProbe::new().unwrap();
    ui.set_origin("Extensión externa · J. Pérez".into());
    ui.show().unwrap();
    let draw = |scale: f32| {
        let size = slint::PhysicalSize::new((420. * scale) as u32, (240. * scale) as u32);
        ui.window().dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
        window.set_size(size);
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        let mut pixels = vec![slint::Rgb8Pixel::default(); (size.width * size.height) as usize];
        assert!(window.draw_if_needed(|r| {
            r.render(&mut pixels, size.width as usize);
        }));
        pixels
    };

    let ink = slint::Color::from_rgb_u8(255, 0, 255);
    ui.global::<Theme>().set_text(ink);
    let shows_text = |pixels: &[slint::Rgb8Pixel]| {
        let body = &pixels[pixels.len() / 5..];
        let inked = |p: &&slint::Rgb8Pixel| p.r > 200 && p.g < 60 && p.b > 200;
        body.iter().filter(inked).count() > 50
    };

    let line = |unit: &str| {
        let chars = unit.chars().count();
        unit.repeat(1_000 / chars) + "\n"
    };
    // Una sílaba se une a las letras hangul que la rodean, y un número a ciertos signos anteriores.
    let syllable = "\u{1100}".repeat(200) + "가" + &"\u{11a8}".repeat(200);
    let number = "\u{600}".repeat(200) + "1" + &"\u{301}".repeat(200);
    let worst = [
        "x\u{2028}",
        "x\u{2029}",
        "x",
        "W",
        "palabra ",
        "mmmmmmmmmmmm ",
        "xxxxxxxxxxxxxxxxxxxx-",
        "\t",
        " ",
        "漢",
        "👩‍🚀",
        "\u{fdfd}",
        "\u{a9c5}",
        "\u{a9c5} က ",
        "\u{1242b}",
        "\u{301}",
        "👩\u{200d}",
        "\u{1100}",
        "क\u{94d}",
        "ث",
        "\u{3000}",
        "\u{2003}",
        &syllable,
        &number,
    ];
    for unit in worst {
        let mut response = Response::Text {
            text: line(unit).repeat(250),
            truncated: false,
            bytes_read: None,
        };
        clean(&mut response);
        let Response::Text { text, .. } = response else {
            unreachable!()
        };
        let text = fit_panel(&truncate_text(text.as_bytes(), false).text).0;
        assert!(!text.is_empty());
        ui.set_mode(1);
        ui.set_text(text.into());
        for _ in 0..2 {
            for (width, scale) in [420., 60.]
                .into_iter()
                .flat_map(|width| [1., 2., 3., 5.].map(|scale| (width, scale)))
            {
                println!("{unit:?} a {width} px y escala {scale}");
                ui.set_panel_width(width);
                let pixels = draw(scale);
                // Hasta el 200 %, lo que `fit_panel` acepta se ve; no lo reemplaza un aviso. Con más
                // escala, al menos el texto de líneas cortas.
                let visible = match unit {
                    "x" => true,
                    "palabra " | "漢" => scale <= 2.,
                    _ => false,
                };
                if visible && width == 420. {
                    assert!(shows_text(&pixels), "se ve el texto");
                }
            }
            // Cambia el ajuste de línea.
            ui.set_panel_width(420.);
            let before = draw(1.);
            click(&ui, 420. - 51., 16.);
            assert!(unit != "x" || draw(1.) != before, "cambió el ajuste");
        }
        // Un mensaje del autor.
        let mut response = Response::Message(line(unit).chars().take(600).collect());
        clean(&mut response);
        let Response::Message(message) = response else {
            unreachable!()
        };
        ui.set_mode(3);
        ui.set_message(fit_panel(&message).0.into());
        for scale in [1., 2., 3., 5.] {
            println!("mensaje {unit:?} al {scale}");
            ui.set_panel_width(60.);
            draw(scale);
        }
    }
    ui.hide().unwrap();
}
