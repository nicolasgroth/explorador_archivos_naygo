// Naygo — legibilidad de los diálogos en temas claros y oscuros: monta las ventanas reales en
// memoria (renderer software, sin ventana del sistema) y simula Windows en claro y en oscuro.
// Las capturas quedan en target/agent-out/dialogos/<DIALOGS_LABEL>/.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
use i_slint_core::{items::ColorScheme, window::WindowAdapterInternal, InternalToken};
use naygo_core::theme::{
    contrast::{contrast_ratio, TEXT_MIN_CONTRAST},
    ThemeBase, ThemeCatalog, ThemeColor, ThemeId, BUILTIN_THEME_IDS,
};
use naygo_ui_gen::*;
use slint::{
    platform::{
        software_renderer::{RepaintBufferType, SoftwareRenderer},
        Platform, PointerEventButton, Renderer, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, ModelRc, PhysicalSize, Rgb8Pixel, VecModel, Window,
    WindowSize,
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
};

#[path = "../src/theme_apply.rs"]
mod theme_apply;

/// Ventana en memoria que informa el modo claro/oscuro de Windows, como hace el backend winit.
/// `MinimalSoftwareWindow` no lo permite (siempre dice «desconocido»).
struct MemoryWindow {
    window: Window,
    renderer: SoftwareRenderer,
    size: Cell<PhysicalSize>,
    system: ColorScheme,
}

impl WindowAdapterInternal for MemoryWindow {
    fn color_scheme(&self) -> ColorScheme {
        self.system
    }
}

impl WindowAdapter for MemoryWindow {
    fn window(&self) -> &Window {
        &self.window
    }
    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }
    fn size(&self) -> PhysicalSize {
        self.size.get()
    }
    fn set_size(&self, size: WindowSize) {
        self.size.set(size.to_physical(1.0));
        let size = size.to_logical(1.0);
        self.window.dispatch_event(WindowEvent::Resized { size });
    }
    fn internal(&self, _: InternalToken) -> Option<&dyn WindowAdapterInternal> {
        Some(self)
    }
}

/// Entrega una `MemoryWindow` por cada ventana creada y recuerda la última.
struct MemoryPlatform {
    system: ColorScheme,
    last: Rc<RefCell<Option<Rc<MemoryWindow>>>>,
}

impl Platform for MemoryPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        let window = Rc::new_cyclic(|weak: &Weak<MemoryWindow>| MemoryWindow {
            window: Window::new(weak.clone()),
            renderer: SoftwareRenderer::new_with_repaint_buffer_type(RepaintBufferType::NewBuffer),
            size: Cell::default(),
            system: self.system,
        });
        *self.last.borrow_mut() = Some(window.clone());
        Ok(window)
    }
}

type LastWindow = Rc<RefCell<Option<Rc<MemoryWindow>>>>;

fn install_platform(system: ColorScheme) -> LastWindow {
    let last = LastWindow::default();
    slint::platform::set_platform(Box::new(MemoryPlatform {
        system,
        last: last.clone(),
    }))
    .unwrap();
    last
}

const W: usize = 760;
const H: usize = 460;

struct Shot(Vec<Rgb8Pixel>);

impl Shot {
    fn take(window: &MemoryWindow) -> Shot {
        slint::platform::update_timers_and_animations();
        let mut pixels = vec![Rgb8Pixel::default(); W * H];
        window.renderer.render(&mut pixels, W);
        Shot(pixels)
    }

    fn save(&self, name: &str) {
        let label = std::env::var("DIALOGS_LABEL").unwrap_or_else(|_| "actual".into());
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/agent-out/dialogos")
            .join(label);
        std::fs::create_dir_all(&dir).unwrap();
        let bytes: Vec<u8> = self.0.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        let (w, h) = (W as u32, H as u32);
        image::save_buffer(
            dir.join(format!("{name}.png")),
            &bytes,
            w,
            h,
            image::ColorType::Rgb8,
        )
        .unwrap();
    }

    /// Mejor contraste entre el fondo de la zona (su color más repetido) y cualquier otro píxel:
    /// el del trazo del texto si es legible, ~1 si se confunde con el fondo.
    fn text_contrast(&self, x: std::ops::Range<usize>, y: std::ops::Range<usize>) -> f64 {
        let mut count = std::collections::HashMap::<(u8, u8, u8), usize>::new();
        for row in y {
            for p in &self.0[row * W + x.start..row * W + x.end] {
                *count.entry((p.r, p.g, p.b)).or_default() += 1;
            }
        }
        let color = |(r, g, b)| ThemeColor::new(r, g, b);
        let bg = color(*count.iter().max_by_key(|(_, n)| **n).unwrap().0);
        count
            .keys()
            .map(|c| contrast_ratio(color(*c), bg))
            .fold(1.0, f64::max)
    }
}

fn catalog() -> ThemeCatalog {
    let dir = tempfile::tempdir().unwrap();
    ThemeCatalog::load(dir.path(), &ThemeCatalog::default_id())
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn message(kind: i32, danger: bool) -> MessageVm {
    MessageVm {
        kind,
        level: if danger { 1 } else { 0 },
        title: "Expulsar la unidad".into(),
        body: "La unidad E: tiene un panel abierto.".into(),
        confirm_label: "Expulsar".into(),
        cancel_label: "Cancelar".into(),
        danger,
    }
}

fn op_dialog(kind: i32) -> OpDialogVm {
    OpDialogVm {
        kind,
        del_count: 3,
        del_permanent: true,
        del_preview: "informe.pdf\nfotos\nnotas.txt".into(),
        conflict_name: "informe.pdf".into(),
        conflict_from: "D:\\Origen".into(),
        conflict_to: "E:\\Destino".into(),
        existing_name: "informe.pdf".into(),
        existing_size: "1,2 MB".into(),
        existing_date: "2026-12-01".into(),
        existing_ext: "PDF".into(),
        incoming_name: "informe.pdf".into(),
        incoming_size: "1,4 MB".into(),
        incoming_date: "2026-12-20".into(),
        incoming_ext: "PDF".into(),
        name_title: "Nueva carpeta".into(),
        name_value: "Proyectos".into(),
        name_valid: true,
        paste_name: "pegado.txt".into(),
        folder_name: "Fotos".into(),
        folder_more: true,
        links_count: 14,
        links_samples:
            "proyecto\\datos  →  E:\\Compartido\\datos
proyecto\\web\\recursos  →  D:\\Proyectos\\proyecto\\recursos
proyecto\\docs  →  D:\\Documentos\\Manuales\\Versión final de la guía completa\\Borradores antiguos"
                .into(),
        links_more: 11,
        links_base_size: "1,2 GB".into(),
        links_uncreatable: 2,
        links_content_state: 1,
        links_content_size: "5,6 GB".into(),
        links_content_extra: "4,4 GB".into(),
        links_content_refused: 1,
        ..Default::default()
    }
}

fn batch_rename() -> BatchRenameVm {
    let row = |old: &str, new: &str, status| BatchRowVm {
        old_name: old.into(),
        new_name: new.into(),
        parent: "D:\\Fotos".into(),
        status,
    };
    BatchRenameVm {
        active: true,
        template: "viaje-{n}".into(),
        rows: model(vec![
            row("IMG_01.jpg", "viaje-1.jpg", 0),
            row("viaje-2.jpg", "viaje-2.jpg", 1),
            row("IMG_03.jpg", "viaje-1.jpg", 3),
        ]),
        count: 3,
        can_apply: true,
        ..Default::default()
    }
}

fn sync() -> SyncVm {
    let row = |path: &str, action: &str, enabled| SyncRowVm {
        path: path.into(),
        action: action.into(),
        selected: enabled,
        enabled,
    };
    SyncVm {
        active: true,
        dest_options: model(vec!["E:\\Respaldo".into()]),
        left: "D:\\Fotos".into(),
        right: "E:\\Respaldo".into(),
        limit_notice: "Hay más cambios de los que se pueden revisar".into(),
        rows: model(vec![
            row("playa.jpg", "Copiar →", true),
            row("cerro.jpg", "Reemplazar →", true),
            row("lago.jpg", "En conflicto", false),
        ]),
        can_apply: true,
        ..Default::default()
    }
}

/// Una escena por diálogo: nombre y función que deja la ventana mostrándolo.
fn show_scene(ui: &AppWindow, scene: &str) {
    ui.set_op_dialog(OpDialogVm::default());
    ui.set_message(MessageVm::default());
    ui.set_op_file_list_open(false);
    ui.set_listing_export_active(false);
    ui.set_help_open(false);
    ui.set_batch(BatchRenameVm::default());
    ui.set_new_folder_vm(NewFolderVm::default());
    ui.set_sync_vm(SyncVm::default());
    ui.set_text_transform_vm(TextTransformVm::default());
    ui.set_column_menu(ColumnMenuVm::default());
    ui.set_layout_menu_open(false);
    ui.set_ctx_menu(ContextMenuVm::default());
    ui.set_palette_open(false);
    ui.set_destination_radar_open(false);
    ui.set_retry_visible(false);
    ui.set_points_visible(false);
    ui.set_query_visible(false);
    ui.set_spaces_visible(false);
    ui.set_recipe_visible(false);
    ui.set_delivery_visible(false);
    match scene {
        "renombrar-lote" => ui.set_batch(batch_rename()),
        "carpetas-nuevas" => ui.set_new_folder_vm(NewFolderVm {
            active: true,
            dir: "D:\\Proyectos".into(),
            text: "Planos\nFotos".into(),
            status: "Se crearán 2 carpetas".into(),
            can_create: true,
        }),
        "sincronizar" => ui.set_sync_vm(sync()),
        "sincronizar-error" => ui.set_sync_vm(SyncVm {
            error: "No se pudo leer la carpeta de destino".into(),
            ..sync()
        }),
        "convertir-texto" => ui.set_text_transform_vm(TextTransformVm {
            active: true,
            count: 2,
            source: "UTF-8, CRLF".into(),
            finished: true,
            status: "2 archivos convertidos".into(),
            ..Default::default()
        }),
        "filtro-columna" => ui.set_column_menu(ColumnMenuVm {
            active: true,
            kind: 1,
            label: "Extensión".into(),
            mode: 1,
            exts: model(vec![ExtRowVm {
                ext: "pdf".into(),
                label: "pdf".into(),
                checked: true,
                count: 4,
            }]),
            ..Default::default()
        }),
        "disposiciones" => ui.set_layout_menu_open(true),
        "menu-contextual" => ui.set_ctx_menu(ContextMenuVm {
            active: true,
            x: 200.0,
            y: 40.0,
            target_is_folder: true,
            ..Default::default()
        }),
        "paleta" => ui.set_palette_open(true),
        "radar" => ui.set_destination_radar_open(true),
        "reintentar" => {
            ui.set_retry_report("informe.pdf: acceso denegado".into());
            ui.set_retry_ready(true);
            ui.set_retry_visible(true);
        }
        "comparar-puntos" => ui.set_points_visible(true),
        "consulta" => ui.set_query_visible(true),
        "espacios" => ui.set_spaces_visible(true),
        "recetas" => ui.set_recipe_visible(true),
        "entrega" => ui.set_delivery_visible(true),
        "borrar" => ui.set_op_dialog(op_dialog(1)),
        "borrar-papelera" => ui.set_op_dialog(OpDialogVm {
            del_permanent: false,
            ..op_dialog(1)
        }),
        "conflicto" => ui.set_op_dialog(op_dialog(2)),
        "nombre" => ui.set_op_dialog(op_dialog(3)),
        "nombre-invalido" => ui.set_op_dialog(OpDialogVm {
            name_valid: false,
            ..op_dialog(3)
        }),
        "pegar" => ui.set_op_dialog(op_dialog(4)),
        "retomar" => ui.set_op_dialog(op_dialog(5)),
        "conflicto-carpeta" => ui.set_op_dialog(op_dialog(6)),
        "enlaces" => ui.set_op_dialog(op_dialog(8)),
        "enlaces-midiendo" => ui.set_op_dialog(OpDialogVm {
            links_uncreatable: 0,
            links_content_state: 0,
            links_content_refused: 0,
            ..op_dialog(8)
        }),
        "portapapeles" => ui.set_op_dialog(op_dialog(7)),
        "mensaje" => ui.set_message(message(1, false)),
        "mensaje-peligro" => ui.set_message(message(1, true)),
        "arrastre" => ui.set_message(message(3, false)),
        "lista-archivos" => ui.set_op_file_list_open(true),
        "exportar" => ui.set_listing_export_active(true),
        "ayuda" => ui.set_help_open(true),
        other => panic!("escena desconocida: {other}"),
    }
}

const SCENES: [&str; 33] = [
    "enlaces",
    "enlaces-midiendo",
    "borrar",
    "borrar-papelera",
    "conflicto",
    "nombre",
    "nombre-invalido",
    "pegar",
    "retomar",
    "conflicto-carpeta",
    "portapapeles",
    "mensaje",
    "mensaje-peligro",
    "arrastre",
    "lista-archivos",
    "exportar",
    "ayuda",
    "renombrar-lote",
    "carpetas-nuevas",
    "sincronizar",
    "sincronizar-error",
    "convertir-texto",
    "filtro-columna",
    "paleta",
    "radar",
    "reintentar",
    "comparar-puntos",
    "consulta",
    "espacios",
    "recetas",
    "entrega",
    "disposiciones",
    "menu-contextual",
];

fn app_window(last: &LastWindow) -> (AppWindow, Rc<MemoryWindow>) {
    let ui = AppWindow::new().unwrap();
    let window = last.borrow().clone().unwrap();
    ui.set_drop_confirmation_external(true);
    ui.set_resume_rows(model(vec![ResumeRowVm {
        id: "1".into(),
        label: "Copiar 12 archivos".into(),
    }]));
    ui.set_clipboard_history_rows(model(vec![
        ClipboardHistoryRowVm {
            label: "informe.pdf".into(),
            detail: "D:\\Origen".into(),
            cut: false,
        },
        ClipboardHistoryRowVm {
            label: "fotos".into(),
            detail: "D:\\Origen".into(),
            cut: true,
        },
    ]));
    let hit = |text: &str, hit| PaletteSpanVm {
        text: text.into(),
        hit,
    };
    let command = |start: &str, rest: &str| PaletteItemVm {
        label: format!("{start}{rest}").into(),
        spans: model(vec![hit(start, true), hit(rest, false)]),
        shortcut: "Ctrl+C".into(),
        ..Default::default()
    };
    ui.set_palette_results(model(vec![
        command("Cop", "iar al otro panel"),
        command("Cop", "iar ruta"),
    ]));
    ui.set_layout_rows(model(vec![
        LayoutRow {
            name: "Dos paneles".into(),
            builtin: true,
        },
        LayoutRow {
            name: "Mi disposición".into(),
            builtin: false,
        },
    ]));
    ui.set_destination_radar_rows(model(vec![
        DestinationRadarRowVm {
            number: 1,
            label: "Respaldo".into(),
            path: "E:\\Respaldo".into(),
        },
        DestinationRadarRowVm {
            number: 2,
            label: "Fotos".into(),
            path: "D:\\Fotos".into(),
        },
    ]));
    ui.set_op_file_list_label("Mover → E:\\Destino".into());
    ui.set_op_file_list(model(vec![
        OpFileVm {
            rel_path: "informe.pdf".into(),
            size: "1,2 MB".into(),
            ..Default::default()
        },
        OpFileVm {
            rel_path: "notas.txt".into(),
            status: 2,
            detail: "Acceso denegado".into(),
            ..Default::default()
        },
    ]));
    ui.show().unwrap();
    ui.window().set_size(PhysicalSize::new(W as u32, H as u32));
    (ui, window)
}

/// Textos que se miden en la imagen: escena, qué es, y la zona (x, y) que ocupa. Los pares de
/// colores se prueban en `core::theme::contrast`; esto comprueba que la ventana real los usa.
const TEXTS: [(&str, &str, std::ops::Range<usize>, std::ops::Range<usize>); 18] = [
    ("borrar", "pregunta", 200..450, 133..150),
    ("borrar", "Cancelar", 260..325, 295..308),
    ("borrar", "Eliminar", 440..500, 295..308),
    ("mensaje", "título", 215..400, 172..196),
    ("mensaje", "Cancelar", 410..465, 278..294),
    ("mensaje-peligro", "Expulsar", 492..544, 278..294),
    ("arrastre", "casilla", 236..470, 246..262),
    ("lista-archivos", "título", 105..300, 65..82),
    ("exportar", "Cancelar", 350..408, 246..262),
    ("renombrar-lote", "nombre nuevo", 397..452, 280..296),
    // Medir los botones comprueba además que caben: esta ventana es más baja que el diálogo.
    ("renombrar-lote", "Aplicar", 612..655, 410..428),
    ("carpetas-nuevas", "Crear", 537..569, 369..386),
    ("sincronizar", "fila en conflicto", 65..108, 273..290),
    ("sincronizar", "intercambiar", 325..347, 78..94),
    ("filtro-columna", "visto", 11..28, 42..56),
    // Seguido de «Cop»: si los tramos se separan, aquí no queda nada escrito.
    ("paleta", "«iar ruta»", 136..174, 97..113),
    ("paleta", "coincidencia seleccionada", 112..134, 67..83),
    ("disposiciones", "✕", 208..222, 75..90),
];

/// Temas de los que quedan capturas de TODOS los diálogos, para revisarlas a ojo.
const SAVED_THEMES: [&str; 4] = ["dark-blue", "isgroth-nieve", "solarized-dark", "winxp"];

/// Exige que los textos de `TEXTS` se lean en los temas de fábrica con esa base.
fn check_dialogs(base: ThemeBase) {
    // Con Windows en el modo contrario al del tema: el caso en que fallaban las casillas.
    let last = install_platform(match base {
        ThemeBase::Dark => ColorScheme::Light,
        ThemeBase::Light => ColorScheme::Dark,
    });
    let (ui, window) = app_window(&last);
    let catalog = catalog();
    let mut bad = Vec::new();
    for id in BUILTIN_THEME_IDS {
        let theme = catalog.get(&ThemeId::new(id));
        if theme.base != base {
            continue;
        }
        theme_apply::apply(&ui, theme);
        let save = SAVED_THEMES.contains(id);
        for scene in SCENES {
            let texts: Vec<_> = TEXTS.iter().filter(|t| t.0 == scene).collect();
            if texts.is_empty() && !save {
                continue;
            }
            show_scene(&ui, scene);
            let shot = Shot::take(&window);
            if save {
                shot.save(&format!("{id}--{scene}"));
            }
            for (_, label, x, y) in texts {
                let ratio = shot.text_contrast(x.clone(), y.clone());
                if ratio < TEXT_MIN_CONTRAST {
                    bad.push(format!("{id}: {scene}, {label}: {ratio:.2}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "textos ilegibles:\n{}", bad.join("\n"));
}

#[test]
fn dialogos_legibles_en_temas_oscuros() {
    check_dialogs(ThemeBase::Dark);
}

#[test]
fn dialogos_legibles_en_temas_claros() {
    check_dialogs(ThemeBase::Light);
}

/// La ✕ borra la disposición; el resto de la fila la aplica.
#[test]
fn borrar_una_disposicion_no_la_aplica() {
    let last = install_platform(ColorScheme::Light);
    let (ui, window) = app_window(&last);
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = calls.clone();
    ui.on_delete_layout(move |name| log.borrow_mut().push(format!("borrar {name}")));
    let log = calls.clone();
    ui.on_apply_layout(move |name| log.borrow_mut().push(format!("aplicar {name}")));
    for x in [215.0, 100.0] {
        show_scene(&ui, "disposiciones");
        Shot::take(&window);
        let position = LogicalPosition::new(x, 82.0);
        let button = PointerEventButton::Left;
        ui.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        ui.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
    }
    assert_eq!(
        *calls.borrow(),
        ["borrar Mi disposición", "aplicar Mi disposición"]
    );
}

fn check_config_search(system: ColorScheme, label: &str) {
    let last = install_platform(system);
    let cfg = ConfigWindow::new().unwrap();
    let window = last.borrow().clone().unwrap();
    // Dos resultados: el primero queda marcado.
    let filter = cfg.global::<ConfigFilter>();
    filter.on_has_text(|text| !text.is_empty());
    filter.on_options(|_, _| {
        let hit = OptionRow {
            cat: 3,
            key: "theme".into(),
            label: "Tema".into(),
            group: "Tema".into(),
            ..Default::default()
        };
        model(vec![hit.clone(), hit])
    });
    cfg.show().unwrap();
    cfg.window().set_size(PhysicalSize::new(W as u32, H as u32));
    let catalog = catalog();
    theme_apply::apply(&cfg, catalog.get(&ThemeId::new("dark-blue")));
    Shot::take(&window);
    let position = LogicalPosition::new(560.0, 29.0);
    let button = PointerEventButton::Left;
    cfg.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    cfg.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    for key in ["t", "e", "m", "a"] {
        let text = slint::SharedString::from(key);
        cfg.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        cfg.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
    // Sin foco: con el foco puesto el control usa otro fondo, y el defecto se ve al salir de él.
    cfg.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    let mut bad = Vec::new();
    for id in BUILTIN_THEME_IDS {
        theme_apply::apply(&cfg, catalog.get(&ThemeId::new(id)));
        let shot = Shot::take(&window);
        if SAVED_THEMES.contains(id) {
            shot.save(&format!("{id}--config-windows-{label}"));
        }
        for (part, x, y) in [
            ("buscador", 516..570, 20..40),
            ("resultado marcado", 215..400, 78..108),
            ("su sección", 560..720, 78..108),
            ("otro resultado", 215..400, 115..145),
            ("la sección del otro", 560..720, 115..145),
        ] {
            let ratio = shot.text_contrast(x, y);
            if ratio < TEXT_MIN_CONTRAST {
                bad.push(format!("{id}: {part} {ratio:.2}"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "con Windows en {label}:\n{}",
        bad.join("\n")
    );
}

#[test]
fn buscador_de_configuracion_legible_con_windows_oscuro() {
    check_config_search(ColorScheme::Dark, "oscuro");
}

#[test]
fn buscador_de_configuracion_legible_con_windows_claro() {
    check_config_search(ColorScheme::Light, "claro");
}

/// Un blanco escrito a mano se borra en la mitad de los temas. Los pocos casos con fondo
/// también fijo llevan `// color fijo: <motivo>` en la misma línea.
#[test]
fn ningun_slint_dibuja_con_blanco_fijo() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui-gen/ui");
    let is_white = |code: &str| {
        code.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '#'))
            .any(|word| {
                matches!(
                    word.to_ascii_lowercase().as_str(),
                    "white" | "#fff" | "#ffffff"
                )
            })
    };
    let mut bad = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "slint") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (i, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            if is_white(code) && !line.contains("// color fijo:") {
                let file = path.file_name().unwrap().to_string_lossy().into_owned();
                bad.push(format!("{file}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "usa un color de Theme (ver theme.slint):\n{}",
        bad.join("\n")
    );
}

/// El acento, el rojo y el realce del tema son colores de FONDO: como letra no siempre se leen (el
/// realce de Windows XP era casi igual a la fila). Para escribir están sus variantes `*-text`.
#[test]
fn ningun_texto_usa_un_color_de_fondo() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui-gen/ui");
    let mut bad = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "slint") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        // Una expresión puede ocupar varias líneas: se junta hasta el `;` que la cierra.
        let code: Vec<&str> = text
            .lines()
            .map(|l| l.split("//").next().unwrap_or_default())
            .collect();
        let code = code.join("\n");
        // `ink` es la propiedad con que un componente reparte el color de su letra.
        let letters = code
            .match_indices("color:")
            .chain(code.match_indices("ink:"));
        for (at, _) in letters {
            // `border-color:`, `background-color:`… no son el color de la letra.
            if code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_') {
                continue;
            }
            let value = code[at..].split(';').next().unwrap_or_default();
            let background_color = value
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.'))
                .any(|word| {
                    matches!(
                        word,
                        "Theme.accent" | "Theme.error" | "Theme.icon-accent" | "Theme.highlight"
                    )
                });
            if background_color {
                let line = code[..at].matches('\n').count() + 1;
                bad.push(format!("{file}:{line}: {}", value.trim()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "usa la variante de texto (ver theme.slint):\n{}",
        bad.join("\n")
    );
}

/// Símbolos que ni Segoe UI ni Arial traen y que Slint no toma de otra fuente (comprobado dibujándolos
/// uno a uno): un texto que los use sale en blanco. Se dibujan con `Glyph` (`glyph.slint`).
#[test]
fn ningun_texto_usa_simbolos_que_no_se_dibujan() {
    const MISSING: &str = "✓✕✔✖⇄⏷▦★☆▴▾▸⊘↵◆▧◇＋⋯⟳⌄";
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut bad = Vec::new();
    for dir in ["ui-gen/ui", "core/src/i18n"] {
        for entry in std::fs::read_dir(root.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if !path
                .extension()
                .is_some_and(|e| e == "slint" || e == "json")
            {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for (i, line) in text.lines().enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                if code.contains(|c| MISSING.contains(c)) {
                    let file = path.file_name().unwrap().to_string_lossy().into_owned();
                    bad.push(format!("{file}:{}: {}", i + 1, line.trim()));
                }
            }
        }
    }
    assert!(bad.is_empty(), "usa Glyph:\n{}", bad.join("\n"));
}
