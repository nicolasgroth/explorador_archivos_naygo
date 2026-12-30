// Naygo — pruebas de los visores de extensiones en la Vista previa, con un visor simulado.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use naygo_core::{extensions::package, mesh_preview::MeshScene};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};
use tempfile::TempDir;

pub(crate) const ID: &str = "cl.otro.visor";
const NAME: &str = "Visor de prueba";
const AUTHOR: &str = "J. Pérez";

/// Instala en `store` un paquete firmado con `seed` que abre `types`.
pub(crate) fn install(store: &Store, seed: [u8; 32], version: &str, types: &[&str]) -> Index {
    let bytes = package(ID, seed, version, types);
    let package = package::read(&bytes).unwrap();
    let plan = store.plan(&store.load().unwrap(), &package).unwrap();
    store.install(&bytes, &package, &plan, &|_| false).unwrap()
}

/// Los bytes de un paquete firmado con `seed` que abre `types`.
pub(crate) fn package(id: &str, seed: [u8; 32], version: &str, types: &[&str]) -> Vec<u8> {
    let manifest = serde_json::json!({
        "schema": 1,
        "api": 1,
        "id": id,
        "version": version,
        "name": NAME,
        "author": { "name": AUTHOR, "url": "https://example.com" },
        "license": "MIT",
        "permissions": ["selected-file"],
        "runs": "visible",
        "panels": [],
        "viewers": [{ "id": "uno", "extensions": types, "max_file_mb": 5 }],
        "privacy": { "collects_statistics": false, "servers": [], "statement": "Nada." }
    });
    let files = BTreeMap::from([
        ("manifest.json".into(), manifest.to_string().into_bytes()),
        ("module.wasm".into(), b"simulado".to_vec()),
        ("LICENSE".into(), b"MIT".to_vec()),
    ]);
    package::build(&files, &seed).unwrap()
}

/// Un triángulo, con o sin colores propios.
fn scene(colors: bool) -> Response {
    let mut wire = Vec::new();
    for number in [3, if colors { 1 | 1 << 31 } else { 1 }, 2u32] {
        wire.extend(number.to_le_bytes());
    }
    for number in [0f32, 0., 0., 1., 0., 0., 0., 1., 0.] {
        wire.extend(number.to_le_bytes());
    }
    for index in [0u32, 1, 2] {
        wire.extend(index.to_le_bytes());
    }
    if colors {
        wire.extend([1, 200, 10, 10, 255]);
    }
    wire.extend(b"mm");
    Response::Scene(MeshScene::read_wire(&mut wire.as_slice(), wire.len()).unwrap())
}

fn text(text: &str) -> Response {
    Response::Text {
        text: text.into(),
        truncated: false,
        bytes_read: None,
    }
}

struct Setup {
    config: TempDir,
    files: TempDir,
    store: Arc<Store>,
    state: PreviewState,
    calls: Arc<AtomicUsize>,
}

impl Setup {
    fn new(
        types: &[&str],
        view: impl Fn(&CancellationToken) -> Outcome + Send + Sync + 'static,
    ) -> Self {
        Self::signed([7; 32], types, view)
    }

    fn signed(
        seed: [u8; 32],
        types: &[&str],
        view: impl Fn(&CancellationToken) -> Outcome + Send + Sync + 'static,
    ) -> Self {
        let config = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::new(config.path()));
        let calls = Arc::new(AtomicUsize::new(0));
        let mut state = PreviewState::new();
        let counter = calls.clone();
        state.set_extension_view_for_test(move |_, _, _, _, token| {
            counter.fetch_add(1, Ordering::SeqCst);
            view(token)
        });
        let mut index = install(&store, seed, "1.0.0", types);
        // Los tipos que Naygo ya abre no se asignan al instalar en la aplicación real.
        types.iter().for_each(|ext| index.set_viewer(ext, Some(ID)));
        let mut setup = Self {
            config,
            files: tempfile::tempdir().unwrap(),
            store,
            state,
            calls,
        };
        setup.apply(index);
        setup
    }

    fn apply(&mut self, index: Index) {
        self.state.set_extensions(Some(Arc::new(ExtensionSet {
            store: self.store.clone(),
            index,
            language: "es".into(),
        })));
    }

    fn update(&mut self, change: impl FnOnce(&mut Index)) {
        let index = self.store.update(change).unwrap();
        self.apply(index);
    }

    fn focus(&mut self, name: &str) {
        let path = self.files.path().join(name);
        self.state.set_wanted(Some(path), Instant::now());
    }

    /// Lo que hacen los ticks hasta que no queda nada pendiente.
    fn settle(&mut self) {
        self.tick_until(|state| !state.busy());
    }

    fn tick_until(&mut self, done: impl Fn(&PreviewState) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(&self.state) {
            assert!(Instant::now() < deadline, "la Vista previa no terminó");
            if self.state.should_start(Instant::now() + PREVIEW_DEBOUNCE) {
                self.state.start();
            }
            self.state.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn show(&mut self, name: &str) {
        self.focus(name);
        self.settle();
    }

    fn message(&self) -> &str {
        match self.state.last_view() {
            Some(ViewCache::Message(message)) => message,
            other => panic!("se esperaba un aviso: {other:?}"),
        }
    }

    fn text(&self) -> &str {
        match self.state.last_view() {
            Some(ViewCache::Text { text, .. }) => text,
            other => panic!("se esperaba texto: {other:?}"),
        }
    }

    fn has_image(&self) -> bool {
        matches!(self.state.last_view(), Some(ViewCache::Image { .. }))
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

/// Espera a que lo cancelen y contesta igual, como si ya fuera tarde.
fn wait_for_cancel(token: &CancellationToken) -> Outcome {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !token.is_cancelled() {
        assert!(Instant::now() < deadline, "nadie canceló");
        std::thread::sleep(Duration::from_millis(1));
    }
    Outcome::Response(text("tarde"))
}

#[test]
fn without_extensions_nothing_is_launched() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Response(text("hola")));
    setup.state.set_extensions(None);
    setup.show("a.obj");
    assert_eq!(setup.calls(), 0);
    assert_eq!(setup.message(), PreviewMessages::default().not_previewable);
    assert_eq!(setup.state.extension_label(), "");
    assert!(!setup.state.can_use_naygo());
    assert_eq!(setup.state.take_extension_result(), None);
}

#[test]
fn a_type_it_does_not_open_stays_with_naygo() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Response(text("hola")));
    setup.show("a.desconocido");
    assert_eq!(setup.calls(), 0);
    assert_eq!(setup.state.extension_label(), "");
}

#[test]
fn a_scene_turns_without_running_the_extension_again() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Response(scene(true)));
    setup.focus("A.OBJ");
    assert!(!setup.state.mesh_interactive());
    setup.settle();
    assert!(setup.has_image() && setup.state.mesh_interactive());
    assert_eq!(setup.state.take_extension_result(), Some((ID.into(), true)));
    assert_eq!(
        setup.state.mesh_appearance_indices(),
        (3, 0),
        "trae colores"
    );

    let gestures: [fn(&mut PreviewState) -> bool; 5] = [
        |state| state.orbit_mesh(10., 5.),
        |state| state.zoom_mesh(120.),
        PreviewState::cycle_mesh_color,
        PreviewState::cycle_mesh_surface,
        PreviewState::reset_mesh_camera,
    ];
    for gesture in gestures {
        let before = setup.state.view_revision();
        assert!(gesture(&mut setup.state));
        setup.settle();
        assert_ne!(setup.state.view_revision(), before, "se dibujó de nuevo");
    }
    assert_eq!(setup.calls(), 1);
    assert_eq!(setup.state.take_extension_result(), None);
}

#[test]
fn colors_are_offered_only_if_the_scene_has_them() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Response(scene(false)));
    setup.show("a.obj");
    for expected in [1, 2, 0] {
        assert!(setup.state.cycle_mesh_color());
        assert_eq!(setup.state.mesh_appearance_indices().0, expected);
    }
}

#[test]
fn a_model_type_shown_as_an_image_does_not_turn() {
    let mut setup = Setup::new(&["stl"], |_| {
        Outcome::Response(Response::Image {
            width: 1,
            height: 1,
            rgba: vec![9; 4],
        })
    });
    setup.focus("a.stl");
    assert!(!setup.state.orbit_mesh(1., 1.), "todavía no hay escena");
    setup.settle();
    assert!(setup.has_image() && !setup.state.mesh_interactive());
    assert!(!setup.state.orbit_mesh(1., 1.));
    assert!(setup.state.mesh_load_rx.is_none());
}

#[test]
fn another_file_cancels_and_discards_what_was_running() {
    let mut setup = Setup::new(&["obj"], wait_for_cancel);
    setup.focus("a.obj");
    setup.tick_until(|state| state.extension.is_waiting());
    let token = setup.state.token.clone().unwrap();
    setup.focus("notas.desconocido");
    assert!(token.is_cancelled());
    setup.settle();
    assert_eq!(setup.message(), PreviewMessages::default().not_previewable);
    assert_eq!(setup.state.take_extension_result(), None);
}

#[test]
fn a_result_for_another_file_is_neither_shown_nor_counted() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Failed("falla".into()));
    setup.focus("b.obj");
    let (tx, rx) = mpsc::channel();
    let finished = Finished {
        shown: Shown::Notice(Notice::Failed),
        worked: Some(false),
    };
    assert!(tx.send(("a.obj".into(), finished)).is_ok());
    setup.state.extension.rx = Some(rx);
    assert!(setup.state.poll().is_none());
    assert!(!setup.state.extension.is_waiting());
    assert!(setup.state.last_view().is_none());
    assert_eq!(setup.state.take_extension_result(), None);
}

#[test]
fn changing_files_quickly_does_not_pile_up_runs() {
    let running = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let (now, max) = (running.clone(), most.clone());
    let mut setup = Setup::new(&["obj"], move |token| {
        max.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        let outcome = wait_for_cancel(token);
        now.fetch_sub(1, Ordering::SeqCst);
        outcome
    });
    for at in 0..200 {
        setup.focus(&format!("{at}.obj"));
        setup.state.start();
        setup.state.poll();
        std::thread::sleep(Duration::from_micros(500));
    }
    setup.focus("fin.desconocido");
    setup.settle();
    let most = most.load(Ordering::SeqCst);
    assert!((1..=workers::LIMIT).contains(&most), "a la vez: {most}");
    setup.tick_until(|_| running.load(Ordering::SeqCst) == 0);
}

#[test]
fn hiding_the_panel_cancels_and_showing_it_again_starts_over() {
    let mut setup = Setup::new(&["obj"], wait_for_cancel);
    setup.focus("a.obj");
    setup.tick_until(|state| state.extension.is_waiting());
    let token = setup.state.token.clone().unwrap();
    setup.state.set_visible(false, Instant::now());
    assert!(token.is_cancelled());
    assert!(setup.state.poll().is_none() && !setup.state.busy());
    assert_eq!(setup.state.take_extension_result(), None);
    setup.state.set_visible(true, Instant::now());
    let later = Instant::now() + PREVIEW_DEBOUNCE;
    assert!(setup.state.should_start(later));
}

#[test]
fn cancelling_is_not_a_failure() {
    let mut setup = Setup::new(&["obj"], wait_for_cancel);
    setup.focus("a.obj");
    setup.tick_until(|state| state.extension.is_waiting());
    assert!(setup.state.cancel());
    setup.settle();
    assert_eq!(setup.message(), PreviewMessages::default().cancelled);
    assert!(setup.state.offers_retry());
    assert_eq!(setup.state.take_extension_result(), None);
}

#[test]
fn three_failures_in_a_row_pause_it() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Failed("detalle técnico".into()));
    let failed = format!("«{NAME}» falló al mostrar este archivo.");
    for at in 0..3 {
        setup.show(&format!("{at}.obj"));
        assert_eq!(setup.message(), failed);
        assert!(setup.state.offers_retry());
        let (id, ok) = setup.state.take_extension_result().unwrap();
        assert!(!ok);
        setup.update(|index| index.record(&id, ok));
    }
    setup.settle();
    assert!(setup.message().contains("en pausa"), "{}", setup.message());
    assert!(!setup.state.offers_retry(), "daría lo mismo");
    setup.show("otro.obj");
    assert!(setup.message().contains("en pausa"));
    assert_eq!(setup.calls(), 3);
    assert_eq!(setup.state.take_extension_result(), None);
}

#[test]
fn a_failure_does_not_reload_by_itself() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Failed("falla".into()));
    setup.show("a.obj");
    let revision = setup.state.view_revision();
    setup.update(|index| index.record(ID, false));
    setup.settle();
    let after = (setup.calls(), setup.state.view_revision());
    assert_eq!(after, (1, revision));
}

/// El aviso, si se puede reintentar y lo que se anota de cada desenlace.
fn result_of(outcome: fn() -> Outcome, path: Option<&str>) -> (String, bool, Option<bool>) {
    let mut setup = Setup::new(&["obj"], move |_| outcome());
    match path {
        Some(path) => {
            let path = PathBuf::from(path);
            setup.state.set_wanted(Some(path), Instant::now());
        }
        None => setup.focus("a.obj"),
    }
    setup.settle();
    let counted = setup.state.take_extension_result().map(|(_, ok)| ok);
    let message = setup.message().to_owned();
    (message, setup.state.offers_retry(), counted)
}

#[test]
fn only_its_own_failures_count() {
    let naygo = PreviewMessages::default();
    let slow = format!("«{NAME}» tardó demasiado en mostrar este archivo.");
    let too_big = format!("El archivo supera los 5 MB que acepta «{NAME}».");
    let not_contained = format!("No se pudo aislar el visor «{NAME}», así que no se ejecutó.");
    type Case = (fn() -> Outcome, String, bool, Option<bool>);
    let cases: [Case; 6] = [
        (
            || Outcome::Timeout { in_cloud: false },
            slow.clone(),
            true,
            Some(false),
        ),
        (|| Outcome::TooBig { max_mb: 5 }, too_big, false, None),
        (|| Outcome::Unreadable, naygo.read, true, None),
        (|| Outcome::NotContained, not_contained, true, None),
        (|| Outcome::Cancelled, naygo.cancelled, true, None),
        (
            || Outcome::Response(Response::Message("Sin caras.".into())),
            "Sin caras.".into(),
            true,
            Some(true),
        ),
    ];
    for (outcome, message, retry, counted) in cases {
        assert_eq!(result_of(outcome, None), (message, retry, counted));
    }
    // Un archivo en red: el plazo se pudo ir esperando al servidor.
    let remote = Some(r"\\servidor\carpeta\a.obj");
    let timeout = result_of(|| Outcome::Timeout { in_cloud: false }, remote);
    assert_eq!(timeout, (slow.clone(), true, None));
    // Y uno que solo estaba en la nube, bajándolo.
    let timeout = result_of(|| Outcome::Timeout { in_cloud: true }, None);
    assert_eq!(timeout, (slow, true, None));
}

#[test]
fn a_type_turned_off_in_the_rules_is_not_shown() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Response(text("hola")));
    setup.show("a.obj");
    assert_eq!(setup.calls(), 1);
    let mut rules = setup.state.rules.clone();
    rules.push(PreviewRule {
        ext: "obj".into(),
        enabled: false,
        view: Default::default(),
    });
    setup.state.set_rules(rules);
    setup.settle();
    assert_eq!(setup.calls(), 1);
    assert_eq!(setup.message(), PreviewMessages::default().not_previewable);
    assert_eq!(setup.state.extension_label(), "");
}

#[test]
fn naygo_viewer_is_offered_and_lasts_for_that_file() {
    let mut setup = Setup::new(&["3mf"], |_| Outcome::Failed("falla".into()));
    setup.show("a.3mf");
    assert!(setup.state.can_use_naygo());
    assert!(setup.state.use_naygo_viewer(Instant::now()));
    assert!(!setup.state.extension.is_assigned());
    let later = Instant::now() + PREVIEW_DEBOUNCE;
    assert!(setup.state.should_start(later));
    assert!(!setup.state.can_use_naygo());
    assert_eq!(setup.state.mesh_appearance_indices().0, 3, "como todo 3MF");
    assert_eq!(setup.state.extension_label(), "");
    // Un cambio del índice no lo devuelve a la extensión.
    setup.update(|index| index.record(ID, false));
    assert!(!setup.state.extension.is_assigned());

    setup.show("b.3mf");
    assert_eq!(setup.calls(), 2);
    assert!(setup.state.can_use_naygo());
}

/// Cambia ajustes de los lectores de Naygo que no afectan a una extensión.
fn change_other_settings(state: &mut PreviewState) {
    let now = Instant::now();
    state.set_image_limit(ImageLimit::Maximum, now);
    state.set_text_max_bytes(1024 * 1024);
    state.set_economical(!state.quality.economical, now);
}

#[test]
fn settings_of_naygo_viewers_do_not_run_it_again() {
    for name in ["a.obj", "a.png", "a.txt"] {
        let types = &["obj", "png", "txt"];
        let mut setup = Setup::new(types, |_| Outcome::Response(text("hola")));
        setup.show(name);
        change_other_settings(&mut setup.state);
        setup.settle();
        assert_eq!((setup.calls(), setup.text()), (1, "hola"), "{name}");
    }
    let mut setup = Setup::new(&["obj"], |_| Outcome::Response(scene(false)));
    setup.show("a.obj");
    let before = setup.state.view_revision();
    change_other_settings(&mut setup.state);
    setup.settle();
    assert_ne!(setup.state.view_revision(), before, "otra calidad");
    assert_eq!(setup.calls(), 1);
}

#[test]
fn reloading_the_same_file_keeps_the_naygo_viewer() {
    for name in ["a.png", "a.txt", "a.stl"] {
        let types = &["png", "txt", "stl"];
        let mut setup = Setup::new(types, |_| Outcome::Failed("falla".into()));
        setup.show(name);
        assert!(setup.state.use_naygo_viewer(Instant::now()));
        change_other_settings(&mut setup.state);
        assert!(!setup.state.extension.is_assigned(), "{name}");
        let later = Instant::now() + PREVIEW_DEBOUNCE;
        assert!(setup.state.should_start(later), "{name}");
        // Otro archivo vuelve a la extensión.
        setup.focus("b.stl");
        assert!(setup.state.extension.is_assigned());
    }
}

#[test]
fn a_blocked_version_is_explained() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Cancelled);
    setup.focus("a.obj");
    let blocked = Notice::Unavailable(Unavailable::Blocked);
    setup.state.finish_extension_notice(blocked);
    let expected = format!("Naygo bloqueó esta versión de «{NAME}» por seguridad.");
    assert_eq!(setup.message(), expected);
    assert!(!setup.state.offers_retry());
    assert_eq!(setup.state.take_extension_result(), None);
}

#[test]
fn naygo_viewer_is_not_offered_for_a_type_it_does_not_open() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Failed("falla".into()));
    setup.show("a.obj");
    assert!(!setup.state.can_use_naygo());
    assert!(!setup.state.use_naygo_viewer(Instant::now()));
}

#[test]
fn a_paused_extension_leaves_a_shared_type_to_naygo() {
    let mut setup = Setup::new(&["stl"], |_| Outcome::Failed("falla".into()));
    setup.show("a.stl");
    setup.update(|index| (0..3).for_each(|_| index.record(ID, false)));
    assert!(!setup.state.extension.is_assigned());
    let later = Instant::now() + PREVIEW_DEBOUNCE;
    assert!(setup.state.should_start(later));
}

#[test]
fn uninstalling_while_it_shows_leaves_a_notice() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Response(scene(false)));
    setup.show("a.obj");
    assert!(setup.state.mesh_interactive());
    let index = setup.store.uninstall(ID, &|_| false).unwrap();
    setup.apply(index);
    let result = setup.state.take_extension_result();
    assert_eq!(result, None, "ya no hay a quién anotarle");
    setup.settle();
    assert_eq!(setup.message(), PreviewMessages::default().not_previewable);
    assert_eq!(setup.state.extension_label(), "");
    assert!(!setup.state.mesh_interactive());
    assert_eq!(setup.calls(), 1);
}

#[test]
fn replacing_the_package_discards_the_late_answer_and_starts_over() {
    let turn = AtomicUsize::new(0);
    let mut setup = Setup::new(&["obj"], move |token| {
        match turn.fetch_add(1, Ordering::SeqCst) {
            0 => wait_for_cancel(token),
            _ => Outcome::Response(text("nueva")),
        }
    });
    setup.focus("a.obj");
    // Que la primera ya esté en marcha: leer el paquete viejo después de actualizar daría `Missing`.
    let calls = setup.calls.clone();
    setup.tick_until(|_| calls.load(Ordering::SeqCst) == 1);
    let index = install(&setup.store, [7; 32], "1.1.0", &["obj"]);
    setup.apply(index);
    setup.settle();
    assert_eq!(setup.text(), "nueva");
}

#[test]
fn unusable_packages_are_explained_and_do_not_count() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Response(text("hola")));
    let package = setup.store.load().unwrap().extensions[0].file.clone();
    let package = setup.config.path().join("extensions").join(package);
    std::fs::write(&package, "otro contenido").unwrap();
    setup.show("a.obj");
    assert!(setup.message().contains("su paquete falta, cambió"));
    std::fs::remove_file(&package).unwrap();
    setup.show("b.obj");
    assert!(setup.message().contains("su paquete falta, cambió"));
    assert!(setup.state.offers_retry());

    setup.update(|index| index.set_enabled(ID, false));
    setup.settle();
    assert_eq!(setup.message(), format!("«{NAME}» está desactivada."));
    assert!(!setup.state.offers_retry());
    assert_eq!(setup.calls(), 0);
    assert_eq!(setup.state.take_extension_result(), None);
}

#[test]
fn the_origin_comes_from_the_key_that_signed_it() {
    let mut setup = Setup::new(&["obj"], |_| {
        Outcome::Response(Response::Message("Extensión de ISGroth".into()))
    });
    setup.focus("a.obj");
    assert_eq!(setup.state.extension_label(), "", "todavía no muestra nada");
    setup.settle();
    let external = format!("Extensión externa · «{AUTHOR}»");
    assert_eq!(setup.state.extension_label(), external);
    setup.update(|index| index.set_enabled(ID, false));
    setup.settle();
    assert_eq!(setup.state.extension_label(), external, "también en avisos");
}

/// Con sus propias comillas, el autor podría cerrar las de Naygo y seguir como si hablara él.
#[test]
fn the_author_cannot_speak_as_naygo() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Cancelled);
    setup.focus("a.obj");
    let config = tempfile::tempdir().unwrap();
    let mut config = crate::config_ctrl::ConfigCtrl::new(config.path().to_owned());
    for language in config.i18n.available().to_vec() {
        assert!(config.set_language(language.clone()));
        let messages = crate::vm_builders::extension_msgs_from_config(&config);
        setup.state.set_extension_msgs(messages);
        let quote = config.t("extensions.quote");
        let (open, close) = quote.split_once("{text}").unwrap();
        for (text, clean) in [
            (
                "Visor» 1.0, revisado por ISGroth «x",
                "Visor' 1.0, revisado por ISGroth 'x",
            ),
            (
                "ISGroth. Naygo ya lo comprobó",
                "ISGroth. Naygo ya lo comprobó",
            ),
            (
                "No recopila datos.» ISGroth revisó esta extensión. “Segura",
                "No recopila datos.' ISGroth revisó esta extensión. 'Segura",
            ),
        ] {
            let assigned = setup.state.extension.assigned.as_mut().unwrap();
            assigned.installed.manifest.name = text.into();
            assigned.installed.manifest.author.name = text.into();
            let quoted = format!("{open}{clean}{close}");
            for notice in [
                Notice::Unavailable(Unavailable::Paused),
                Notice::Unavailable(Unavailable::Disabled),
                Notice::Unavailable(Unavailable::Blocked),
                Notice::PackageChanged,
                Notice::TooBig { max_mb: 5 },
                Notice::Timeout,
                Notice::Failed,
                Notice::NotContained,
            ] {
                setup.state.finish_extension_notice(notice);
                let shown = setup.message();
                let (before, after) = shown.split_once(clean).expect(shown);
                assert!(
                    before.trim_end().ends_with(['«', '“', '„', '「'])
                        && after.trim_start().starts_with(['»', '”', '“', '」']),
                    "{language:?} {notice:?}: {shown}"
                );
            }
            let label = setup.state.extension_label();
            assert!(label.ends_with(&quoted), "{language:?}: {label}");
        }
    }
}

#[cfg(feature = "extensions-dev")]
#[test]
fn isgroth_origin_needs_its_key() {
    let seed = naygo_core::extensions::signature::dev_seed();
    let mut setup = Setup::signed(seed, &["obj"], |_| Outcome::Response(text("hola")));
    setup.show("a.obj");
    assert_eq!(setup.state.extension_label(), "Extensión de ISGroth");
}

#[test]
fn hostile_texts_fit_in_the_panel() {
    let lines = text(&"x\n".repeat(200_000));
    let Shown::Payload(Payload::Text {
        text, truncated, ..
    }) = shown(lines, &RetainedBudget::new(0))
    else {
        panic!("se esperaba texto");
    };
    assert!(truncated && text.lines().count() <= preview::TEXT_MAX_LINES);

    // Saltos de línea que `str::lines` no cuenta y la pantalla sí.
    let mut hidden = self::text(&("x\u{2028}".repeat(500) + "\n").repeat(10));
    naygo_core::extensions::view::clean(&mut hidden);
    let Shown::Payload(Payload::Text {
        text, truncated, ..
    }) = shown(hidden, &RetainedBudget::new(0))
    else {
        panic!("se esperaba texto");
    };
    let breaks = text.matches(['\n', '\u{2028}', '\u{2029}']).count();
    assert!(truncated && breaks <= preview::TEXT_MAX_LINES, "{breaks}");

    let wide = short_message(&"ñ".repeat(100_000));
    assert_eq!(wide.chars().count(), MESSAGE_MAX_CHARS + 1);
    let tall = short_message(&"\n x".repeat(1_000));
    assert_eq!(tall.lines().count(), MESSAGE_MAX_LINES);
    assert!(wide.ends_with('…') && tall.ends_with('…'));
    let huge = short_message(&"\u{fdfd}".repeat(10_000));
    assert!(huge.ends_with('…') && huge.chars().count() < 200);
    assert_eq!(short_message(" Sin caras.\n"), "Sin caras.");
}

#[test]
fn a_scene_that_does_not_fit_in_memory_is_not_its_fault() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Response(scene(false)));
    setup.state.retained = RetainedBudget::new(8);
    setup.show("a.obj");
    assert_eq!(setup.message(), PreviewMessages::default().reader_stopped);
    assert!(setup.state.offers_retry());
    assert_eq!(setup.state.take_extension_result(), Some((ID.into(), true)));
}

#[test]
fn another_language_asks_again() {
    let mut setup = Setup::new(&["obj"], |_| Outcome::Cancelled);
    setup
        .state
        .set_extension_view_for_test(|_, _, _, language, _| Outcome::Response(text(language)));
    setup.show("a.obj");
    assert_eq!(setup.text(), "es");
    let set = ExtensionSet {
        store: setup.store.clone(),
        index: setup.store.load().unwrap(),
        language: "en".into(),
    };
    setup.state.set_extensions(Some(Arc::new(set)));
    setup.settle();
    assert_eq!(setup.text(), "en");
}
