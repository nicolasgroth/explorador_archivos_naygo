// Naygo — las extensiones instaladas en el controlador: índice vigente y resultados de uso.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::WorkspaceCtrl;
use crate::{
    extensions_io::{ExtensionIo, ExtensionJob},
    preview::ExtensionSet,
};
use naygo_core::extensions::store::{Index, Store};
use naygo_platform::dir_watch::Waker;
use std::{path::Path, sync::Arc};

pub(crate) struct Extensions {
    /// La única instancia de la aplicación: su candado ordena a todos los que usan el índice.
    pub(super) store: Arc<Store>,
    pub(super) waker: Option<Waker>,
    /// `None` mientras no haya ninguna instalada.
    set: Option<Arc<ExtensionSet>>,
    io: Option<ExtensionIo>,
}

impl Extensions {
    pub(super) fn new(config_dir: &Path) -> Self {
        Self {
            store: Arc::new(Store::new(config_dir)),
            waker: None,
            set: None,
            io: None,
        }
    }
}

impl WorkspaceCtrl {
    /// Deja vigente `index` en la Vista previa, con los textos del idioma actual.
    pub(crate) fn apply_extension_index(&mut self, index: Index) {
        let messages = crate::vm_builders::extension_msgs_from_config(&self.config);
        self.preview.set_extension_msgs(messages);
        self.extensions.set = (!index.extensions.is_empty()).then(|| {
            Arc::new(ExtensionSet {
                store: self.extensions.store.clone(),
                index,
                language: self.config.settings.language.as_str().to_owned(),
            })
        });
        self.preview.set_extensions(self.extensions.set.clone());
    }

    /// Aplica el último cambio que terminó el worker, o el idioma nuevo si lo cambiaron: los visores lo
    /// reciben para escribir sus textos.
    pub(crate) fn pump_extension_changes(&mut self) {
        let changed = self.extensions.io.as_mut().and_then(ExtensionIo::poll);
        let language = self.config.settings.language.as_str();
        let set = self.extensions.set.as_ref();
        let translate = set.filter(|set| set.language != language);
        if let Some(index) = changed.or_else(|| translate.map(|set| set.index.clone())) {
            self.apply_extension_index(index);
        }
    }

    /// Manda a guardar si resultó el último uso de una extensión.
    pub(crate) fn save_extension_result(&mut self) {
        let Some((id, ok)) = self.preview.take_extension_result() else {
            return;
        };
        let Some(set) = &self.extensions.set else {
            return;
        };
        let mut all = set.index.extensions.iter();
        let Some(installed) = all.find(|one| one.manifest.id == id) else {
            return;
        };
        // Un uso correcto solo importa si corta una racha; una falla puede ir todavía en la cola.
        let pending = self
            .extensions
            .io
            .as_ref()
            .is_some_and(ExtensionIo::has_pending);
        if ok && installed.failures == 0 && !pending {
            return;
        }
        let sha256 = installed.sha256.clone();
        if self.extensions.io.is_none() {
            let waker = self.extensions.waker.clone();
            let waker = waker.unwrap_or_else(|| Arc::new(|| {}));
            match ExtensionIo::new(self.extensions.store.clone(), waker) {
                Ok(io) => self.extensions.io = Some(io),
                Err(error) => {
                    crate::logging::log_line(&format!("[extensión] sin hilo de trabajo: {error}"));
                    return;
                }
            }
        }
        if let Some(io) = &mut self.extensions.io {
            io.submit(ExtensionJob::Record { id, sha256, ok });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{extension_view::Outcome, preview::extension_tests::install};
    use naygo_core::preview_wire::Response;
    use std::{
        sync::atomic::{AtomicBool, Ordering},
        time::{Duration, Instant},
    };

    struct Setup {
        ctrl: WorkspaceCtrl,
        dirs: [tempfile::TempDir; 2],
    }

    impl Setup {
        /// Una extensión instalada que falla siempre.
        fn new() -> Self {
            let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
            let [files, config] = [0, 1].map(|at: usize| dirs[at].path().to_path_buf());
            let mut ctrl = WorkspaceCtrl::new_in(files, config);
            ctrl.preview
                .set_extension_view_for_test(|_, _, _, _, _| Outcome::Failed("falla".into()));
            let index = install(&ctrl.extensions.store, [7; 32], "1.0.0", &["obj"]);
            ctrl.apply_extension_index(index);
            Self { ctrl, dirs }
        }

        fn show(&mut self, name: &str) {
            let preview = &mut self.ctrl.preview;
            preview.set_wanted(Some(self.dirs[0].path().join(name)), Instant::now());
            let deadline = Instant::now() + Duration::from_secs(20);
            while preview.busy() {
                assert!(Instant::now() < deadline);
                if preview.should_start(Instant::now() + crate::preview::PREVIEW_DEBOUNCE) {
                    preview.start();
                }
                preview.poll();
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        fn wait(&mut self, done: impl Fn(&Index) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !done(&self.set().index) {
                assert!(Instant::now() < deadline);
                self.ctrl.pump_extension_changes();
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        fn set(&self) -> &ExtensionSet {
            self.ctrl.extensions.set.as_ref().unwrap()
        }
    }

    #[test]
    fn three_failures_reach_the_disk_and_pause_it() {
        let mut setup = Setup::new();
        for (name, failures) in [("a.obj", 1), ("b.obj", 2), ("c.obj", 3)] {
            setup.show(name);
            setup.ctrl.save_extension_result();
            setup.wait(|index| index.extensions[0].failures == failures);
        }
        let saved = setup.ctrl.extensions.store.load().unwrap();
        assert!(saved.extensions[0].paused);
        setup.show("d.obj");
        assert!(
            !setup.ctrl.preview.offers_retry(),
            "el aviso ya es el de pausa"
        );
        assert_eq!(setup.ctrl.preview.take_extension_result(), None);
    }

    #[test]
    fn a_success_is_saved_only_if_it_ends_a_streak() {
        let mut setup = Setup::new();
        let works = Arc::new(AtomicBool::new(true));
        let answer = works.clone();
        setup
            .ctrl
            .preview
            .set_extension_view_for_test(move |_, _, _, _, _| {
                if answer.load(Ordering::SeqCst) {
                    Outcome::Response(Response::Message("Sin caras.".into()))
                } else {
                    Outcome::Failed("falla".into())
                }
            });
        setup.show("a.obj");
        setup.ctrl.save_extension_result();
        assert!(
            setup.ctrl.extensions.io.is_none(),
            "no había nada que cortar"
        );

        // La falla sigue en la cola: la interfaz todavía ve cero.
        works.store(false, Ordering::SeqCst);
        setup.show("b.obj");
        setup.ctrl.save_extension_result();
        works.store(true, Ordering::SeqCst);
        setup.show("c.obj");
        assert_eq!(setup.set().index.extensions[0].failures, 0);
        setup.ctrl.save_extension_result();
        let deadline = Instant::now() + Duration::from_secs(20);
        while setup.ctrl.extensions.io.as_ref().unwrap().has_pending() {
            assert!(Instant::now() < deadline);
            setup.ctrl.pump_extension_changes();
            std::thread::sleep(Duration::from_millis(1));
        }
        let saved = setup.ctrl.extensions.store.load().unwrap();
        assert_eq!(saved.extensions[0].failures, 0);
    }

    #[test]
    fn a_result_of_a_replaced_package_is_not_recorded() {
        let mut setup = Setup::new();
        setup.show("a.obj");
        // Otro cambio alcanzó a reemplazarla antes de que el worker anotara el resultado.
        install(&setup.ctrl.extensions.store, [7; 32], "1.1.0", &["obj"]);
        setup.ctrl.save_extension_result();
        setup.wait(|index| index.extensions[0].manifest.version.to_string() == "1.1.0");
        assert_eq!(setup.set().index.extensions[0].failures, 0);
    }

    #[test]
    fn viewers_follow_the_language() {
        let mut setup = Setup::new();
        let other = if setup.set().language == "en" {
            "es"
        } else {
            "en"
        };
        let language = naygo_core::i18n::LangId::new(other);
        setup.ctrl.config.set_language(language);
        setup.ctrl.pump_extension_changes();
        assert_eq!(setup.set().language, other);
    }

    #[test]
    fn without_extensions_there_is_no_worker() {
        let mut setup = Setup::new();
        setup.ctrl.apply_extension_index(Index::default());
        setup.show("a.desconocido");
        setup.ctrl.save_extension_result();
        assert!(setup.ctrl.extensions.set.is_none() && setup.ctrl.extensions.io.is_none());
    }
}
