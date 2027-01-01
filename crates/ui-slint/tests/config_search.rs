// Naygo — el buscador de Configuración: encuentra cada opción en los 10 idiomas, lleva hasta ella con el
// mouse o solo con el teclado, y la deja a la vista y destacada.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use naygo_core::i18n::{I18n, LangId};
use naygo_ui_gen::*;
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, Model, ModelRc, PhysicalSize, Rgb8Pixel, SharedString,
    VecModel,
};
use std::{cell::Cell, collections::BTreeMap, path::PathBuf, rc::Rc};

#[path = "../src/config_filter.rs"]
mod config_filter;
#[allow(dead_code)]
#[path = "../src/i18n_keys.rs"]
mod i18n_keys;

/// Lo que `i18n_keys` usa del controlador de configuración.
mod config_ctrl {
    pub struct ConfigCtrl(pub naygo_core::i18n::I18n);
    impl ConfigCtrl {
        pub fn t(&self, key: &str) -> String {
            self.0.t(key).to_owned()
        }
        pub fn chord_text_for(&self, _: naygo_core::keymap::Action) -> String {
            String::new()
        }
    }
}

const LANGUAGES: [&str; 10] = ["es", "en", "de", "fr", "hi", "it", "ja", "ko", "pt", "zh"];
const W: usize = 860;
const H: usize = 480;
/// Alto del encabezado fijo.
const HEAD: usize = 58;

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

struct Page {
    window: Rc<MinimalSoftwareWindow>,
    ui: ConfigWindow,
    pixels: Vec<Rgb8Pixel>,
}

/// El color reservado (ver `Page::new`).
fn is_accent(pixel: &Rgb8Pixel) -> bool {
    (pixel.r, pixel.g, pixel.b) == (255, 0, 255)
}

fn models<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

impl Page {
    fn new() -> Self {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
        let ui = ConfigWindow::new().unwrap();
        config_filter::install(&ui);
        // Todas las filas que dependen de otra, a la vista.
        let cfg = ui.global::<Cfg>();
        cfg.set_vm(SettingsVm {
            paste_image_fmt: 1,
            system_file_icons_supported: true,
            row_h: 22.,
            icon_set_cards: models(vec![IconSetCardVm::default(); 10]),
            ..Default::default()
        });
        cfg.set_theme_cards(models(vec![ThemeCardVm::default(); 15]));
        cfg.set_theme_names("Dracula".into());
        cfg.set_sample_rows(models(vec![SampleRowVm::default(); 5]));
        cfg.set_footer_preset_index(4);
        cfg.set_license_text("MIT".into());
        // Un color que no usa nada más: así se reconoce lo destacado.
        ui.global::<Theme>()
            .set_cfg_accent_text(slint::Color::from_rgb_u8(255, 0, 255));
        ui.show().unwrap();
        ui.window().set_size(PhysicalSize::new(W as u32, H as u32));
        // La ventana real recibe el foco al mostrarse.
        ui.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        let mut page = Self {
            window,
            ui,
            pixels: vec![Rgb8Pixel::default(); W * H],
        };
        page.speak("es");
        page.paint();
        page
    }

    fn resize(&mut self, height: usize) {
        let size = PhysicalSize::new(W as u32, height as u32);
        self.ui.window().set_size(size);
        self.pixels = vec![Rgb8Pixel::default(); W * height];
        self.paint();
    }

    fn speak(&self, language: &str) {
        let i18n = I18n::embedded(&LangId::new(language));
        i18n_keys::apply(&self.ui, &config_ctrl::ConfigCtrl(i18n));
    }

    /// Dibuja dos veces: la fila destacada nace con el primer dibujo y recién ahí avisa dónde está.
    fn paint(&mut self) {
        for _ in 0..2 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            slint::platform::update_timers_and_animations();
            slint::platform::update_timers_and_animations();
            let pixels = &mut self.pixels;
            self.window.request_redraw();
            self.window.draw_if_needed(|renderer| {
                renderer.render(pixels, W);
            });
        }
    }

    fn key(&self, text: impl Into<SharedString>) {
        let text = text.into();
        let window = self.ui.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// Ctrl+F y el texto, letra por letra.
    fn search(&mut self, text: &str) {
        let control: SharedString = Key::Control.into();
        let window = self.ui.window();
        window.dispatch_event(WindowEvent::KeyPressed {
            text: control.clone(),
        });
        self.key("f");
        window.dispatch_event(WindowEvent::KeyReleased { text: control });
        for letter in text.chars() {
            self.key(SharedString::from(letter));
        }
        self.paint();
    }

    fn click(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        let window = self.ui.window();
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    }

    /// Primera y última línea del marco de lo destacado, buscadas en los bordes horizontales: una
    /// corrida larga del color reservado.
    fn highlighted(&self) -> Option<(usize, usize)> {
        let marked = |y: &usize| {
            let mut run = 0;
            self.pixels[y * W + 190..(y + 1) * W].iter().any(|p| {
                run = if is_accent(p) { run + 1 } else { 0 };
                run >= 24
            })
        };
        let rows: Vec<usize> = (HEAD..self.pixels.len() / W).filter(marked).collect();
        Some((*rows.first()?, *rows.last()?))
    }

    fn options(&self) -> Vec<OptionRow> {
        self.ui.global::<CfgIndex>().get_rows().iter().collect()
    }

    fn found(&self, search: &str) -> Vec<OptionRow> {
        let index = self.ui.global::<CfgIndex>().get_rows();
        self.ui
            .global::<ConfigFilter>()
            .invoke_options(index, search.into())
            .iter()
            .collect()
    }
}

#[test]
fn cada_opcion_se_encuentra_por_su_nombre_en_los_10_idiomas() {
    let page = Page::new();
    for language in LANGUAGES {
        page.speak(language);
        for option in page.options().into_iter().filter(|o| o.cat >= 0) {
            assert!(!option.label.is_empty(), "{language}: {option:?}");
            // Sale antes que lo que solo lo menciona.
            let found = page.found(&option.label);
            let at = found.iter().position(|o| *o == option);
            let same = found.iter().filter(|o| {
                o.label
                    .to_lowercase()
                    .starts_with(&option.label.to_lowercase())
            });
            assert!(
                at.is_some_and(|at| at < same.count()),
                "{language}: «{}» salió en {at:?}",
                option.label
            );
        }
    }
}

/// Elige cada opción en una ventana baja, donde casi ninguna se ve sin bajar.
#[test]
fn elegir_un_resultado_deja_la_opcion_a_la_vista() {
    let mut page = Page::new();
    let mut bad = Vec::new();
    for option in page.options().into_iter().filter(|o| o.cat >= 0) {
        page.ui.invoke_open(8);
        page.search(&option.label);
        let at = page.found(&option.label).iter().position(|o| *o == option);
        for _ in 0..at.unwrap() {
            page.key(SharedString::from(Key::DownArrow));
        }
        page.key(SharedString::from(Key::Return));
        page.paint();
        let highlighted = page.highlighted();
        let ok = match (option.key.as_str(), highlighted) {
            ("", None) => true,
            // Alto de un título y de una fila.
            (key, Some((top, bottom))) if !key.is_empty() => (20..60).contains(&(bottom - top)),
            _ => false,
        };
        if page.ui.get_cat() != option.cat || !ok {
            bad.push(format!(
                "{} ({}): {highlighted:?}",
                option.label, option.key
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn el_teclado_recorre_los_resultados() {
    let mut page = Page::new();
    let blank = page.pixels.clone();
    page.ui.invoke_open(5);
    page.search("bandeja");
    let found = page.found("bandeja");
    assert!(found.len() > 2);
    // No pasa del primero ni del último.
    page.key(SharedString::from(Key::UpArrow));
    for _ in 0..50 {
        page.key(SharedString::from(Key::DownArrow));
    }
    page.key(SharedString::from(Key::UpArrow));
    page.key(SharedString::from(Key::Return));
    page.paint();
    assert_eq!(page.ui.get_cat(), found[found.len() - 2].cat);
    assert!(page.highlighted().is_some());

    // Esc vuelve a la sección sin moverse de ella.
    let cat = page.ui.get_cat();
    page.search("tema");
    page.key(SharedString::from(Key::Escape));
    page.paint();
    assert_eq!(page.ui.get_cat(), cat);
    // Un espacio no es una búsqueda.
    page.search(" ");
    page.key(SharedString::from(Key::Return));
    assert_eq!(page.ui.get_cat(), cat);
    // Intro con el campo ya vacío no elige nada.
    page.key(SharedString::from(Key::Return));
    assert_eq!(page.ui.get_cat(), cat);
    // Sin coincidencias tampoco.
    page.search("zzzz");
    page.key(SharedString::from(Key::DownArrow));
    page.key(SharedString::from(Key::Return));
    assert_eq!(page.ui.get_cat(), cat);
    assert!(page.pixels != blank);
}

/// Después de elegir, Tab llega al control de esa opción.
#[test]
fn tab_sigue_en_la_opcion_elegida() {
    let mut page = Page::new();
    let toggled = Rc::new(Cell::new(0));
    let cfg = page.ui.global::<Cfg>();
    let mut vm = cfg.get_vm();
    vm.tray_enabled = true;
    cfg.set_vm(vm);
    cfg.on_set_close_to_tray({
        let toggled = toggled.clone();
        move |_| toggled.set(toggled.get() + 1)
    });
    page.search("cerrar a la bandeja");
    page.key(SharedString::from(Key::Return));
    page.paint();
    page.key(SharedString::from(Key::Tab));
    page.key(" ");
    assert_eq!(toggled.get(), 1);
}

#[test]
fn tambien_se_elige_con_el_mouse() {
    let mut page = Page::new();
    page.ui.invoke_open(5);
    page.search("drácula");
    assert_eq!(page.found("drácula")[0].key, "theme");
    page.click(400., HEAD as f32 + 35.);
    page.paint();
    assert_eq!(page.ui.get_cat(), 3);
    assert!(page.highlighted().is_some());
}

/// Cerrar la ventana olvida la búsqueda y lo destacado.
#[test]
fn al_cerrar_no_queda_nada_a_medias() {
    let mut page = Page::new();
    page.search("bandeja");
    page.key(SharedString::from(Key::Return));
    page.paint();
    page.search("tema");
    page.ui.invoke_leave();
    page.paint();
    assert!(page.highlighted().is_none());
    page.key(SharedString::from(Key::Return));
    assert_eq!(page.ui.get_cat(), 0);
}

#[test]
fn restaurar_y_deshacer_son_el_mismo_boton() {
    let mut page = Page::new();
    let calls = Rc::new(Cell::new((-1, 0)));
    let cfg = page.ui.global::<Cfg>();
    cfg.on_restore_section({
        let (calls, ui) = (calls.clone(), page.ui.as_weak());
        move |cat| {
            calls.set((cat, calls.get().1));
            // Como en la app, la sección se arma de nuevo.
            let ui = ui.unwrap();
            let cfg = ui.global::<Cfg>();
            cfg.set_restored(true);
            cfg.set_built(cfg.get_built() + 1);
        }
    });
    cfg.on_undo_restore({
        let calls = calls.clone();
        move || calls.set((calls.get().0, calls.get().1 + 1))
    });
    // Alta y con pocos sets para que quepa cualquier sección: lo último de la página es el botón.
    page.resize(2400);
    let mut vm = page.ui.global::<Cfg>().get_vm();
    vm.icon_set_cards = models(vec![IconSetCardVm::default(); 3]);
    page.ui.global::<Cfg>().set_vm(vm);
    for cat in [0, 1, 2, 3, 4, 6, 7, 9] {
        page.ui.global::<Cfg>().set_restored(false);
        // Con una opción destacada, que no debe quitarle el foco al botón.
        let mut options = page.options().into_iter();
        let option = options.find(|o| o.cat == cat && !o.key.is_empty());
        let label = option.unwrap().label;
        page.ui.invoke_open(8);
        page.search(&label);
        let at = page.found(&label).iter().position(|o| o.cat == cat);
        for _ in 0..at.unwrap() {
            page.key(SharedString::from(Key::DownArrow));
        }
        page.key(SharedString::from(Key::Return));
        page.paint();
        assert_eq!(page.ui.get_cat(), cat);
        calls.set((-1, 0));
        let last = page.pixels.iter().rposition(is_accent).unwrap();
        page.click((last % W) as f32, (last / W - 4) as f32);
        assert_eq!(calls.get(), (cat, 0), "sección {cat}");
        page.paint();
        // Conserva el foco: el teclado deshace.
        page.key(SharedString::from(Key::Return));
        assert_eq!(calls.get(), (cat, 1), "sección {cat}");
    }
    // Ahí no hay valores propios, y editando un tema se perdería lo editado.
    page.ui.global::<Cfg>().set_restored(false);
    page.ui.global::<Cfg>().set_editing_active(true);
    for cat in [3, 5, 8, 10] {
        page.ui.invoke_open(cat);
        page.paint();
        calls.set((-1, 0));
        if let Some(last) = page.pixels.iter().rposition(is_accent) {
            page.click((last % W) as f32, (last / W - 4) as f32);
        }
        assert_eq!(calls.get(), (-1, 0), "sección {cat}");
    }
}

fn ui_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui-gen/ui")
}

/// El valor de `name: …;` o `name: …,` en un trozo de `.slint`.
fn field<'a>(text: &'a str, name: &str, end: &[char]) -> Option<&'a str> {
    let at = text.find(name)? + name.len();
    Some(text[at..].split(end).next()?.trim())
}

/// Toda fila de la ventana está en el índice, en su sección y con el mismo nombre. Una fila nueva sin
/// `key` no se podría encontrar.
#[test]
fn el_indice_tiene_todas_las_filas() {
    let read = |file: &str| std::fs::read_to_string(ui_dir().join(file)).unwrap();
    let index = read("cfg-index.slint");
    let mut listed: BTreeMap<(String, String), String> = BTreeMap::new();
    for line in index.lines().filter(|line| line.contains("{ cat: ")) {
        let (cat, label) = (
            field(line, "cat: ", &[',']).unwrap(),
            field(line, "label: ", &[',', '}']).unwrap(),
        );
        let cat = cat.split(" ? ").last().unwrap().split(' ').next().unwrap();
        let key = field(line, "key: ", &[',']).unwrap();
        // Con dos destinos, el primero es el propio.
        let key = key.split(" ? ").last().unwrap().split('"').nth(1).unwrap();
        listed
            .entry((cat.to_owned(), key.to_owned()))
            .or_insert_with(|| label.to_owned());
    }
    let sections = [
        ("GeneralSection", "cfg-general.slint", "0"),
        ("OpsSection", "cfg-files.slint", "1"),
        ("PasteSection", "cfg-files.slint", "2"),
        ("AppearanceSection", "cfg-appearance.slint", "3"),
        ("ShortcutsSection", "cfg-shortcuts.slint", "4"),
        ("TransferSection", "cfg-system.slint", "5"),
        ("AdvancedSection", "cfg-system.slint", "6"),
        ("PreviewSection", "cfg-preview.slint", "7"),
        ("AboutSection", "cfg-about.slint", "8"),
        ("IconsSection", "cfg-icons.slint", "9"),
    ];
    let mut shown = BTreeMap::new();
    for (component, file, cat) in sections {
        let text = read(file);
        let start = text
            .find(&format!("export component {component} "))
            .unwrap();
        let body = &text[start..];
        let body = &body[..body.find("\n}").unwrap()];
        for kind in ["CfgRow {", "FontChoice {", "CfgTitle {"] {
            for part in body.split(kind).skip(1) {
                let head = part.split("Tr.").next().unwrap();
                let key = field(head, "key: \"", &['"']);
                let Some(key) = key else {
                    // Un título sin clave solo agrupa filas que ya la tienen.
                    assert_eq!(kind, "CfgTitle {", "fila sin clave en {file}: {head}");
                    continue;
                };
                let name = if kind == "CfgTitle {" {
                    "text: "
                } else {
                    "label: "
                };
                let label = field(part, name, &[';']).unwrap();
                shown.insert((cat.to_owned(), key.to_owned()), label.to_owned());
            }
        }
    }
    // Las secciones enteras no son filas.
    listed.retain(|(_, key), _| !key.is_empty());
    assert_eq!(listed, shown);
}
