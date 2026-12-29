// Naygo — las extensiones en el controlador: índice vigente, resultados de uso y lo que pide la página.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::WorkspaceCtrl;
use crate::{
    extensions_io::{
        open_in_turn, ExtensionIo, ExtensionJob, ExtensionOutcome, Inspected, NaygoOpens,
        OpenPackage, RemoveProfile,
    },
    extensions_vm::{Action, Refusal},
    preview::{naygo_opens, ExtensionSet},
};
use naygo_core::{
    extensions::store::{Change, Index, Store, StoreError},
    CancellationToken,
};
use naygo_platform::dir_watch::Waker;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) struct Extensions {
    /// La única instancia de la aplicación: su candado ordena a todos los que usan el índice.
    pub(super) store: Arc<Store>,
    pub(super) waker: Option<Waker>,
    /// `None` mientras no haya ninguna instalada.
    set: Option<Arc<ExtensionSet>>,
    /// Aparte de `set`: también puede no haber quedado ninguna.
    damaged: bool,
    io: Option<ExtensionIo>,
    remove_profile: RemoveProfile,
    open: OpenPackage,
    /// `None` hasta que la página lee el índice.
    loaded: Option<Result<(), Refusal>>,
    /// El de más arriba es el que se ve.
    dialogs: Vec<Dialog>,
}

/// Lo que está abierto sobre la página.
pub(crate) enum Dialog {
    /// Se está leyendo un paquete; cancelar lo detiene. El número es el del pedido.
    Reading(u64, CancellationToken),
    /// La ficha de un paquete por instalar.
    Sheet(Box<Inspected>),
    /// La segunda pregunta antes de volver a una versión anterior.
    Downgrade(Box<Inspected>),
    /// Se está instalando, desinstalando o borrando.
    Saving(u64),
    Installed(String),
    Uninstall(String),
    /// La pregunta antes de borrar los paquetes que ya no figuran en el índice.
    ForgetLost,
    Types,
    Refused(Action, Refusal),
}

impl Extensions {
    pub(super) fn new(config_dir: &Path) -> Self {
        Self {
            store: Arc::new(Store::new(config_dir)),
            waker: None,
            set: None,
            damaged: false,
            io: None,
            remove_profile: naygo_platform::extension_process::remove_profile,
            open: open_in_turn,
            loaded: None,
            dialogs: Vec::new(),
        }
    }
}

impl WorkspaceCtrl {
    /// Deja vigente `index` en la Vista previa, con los textos del idioma actual.
    pub(crate) fn apply_extension_index(&mut self, index: Index) {
        let messages = crate::vm_builders::extension_msgs_from_config(&self.config);
        self.preview.set_extension_msgs(messages);
        // Lo que se estaba mirando pudo desinstalarse.
        self.extensions.dialogs.retain(|one| match one {
            Dialog::Installed(id) | Dialog::Uninstall(id) => index.get(id).is_some(),
            Dialog::ForgetLost => index.damaged,
            _ => true,
        });
        self.extensions.damaged = index.damaged;
        self.extensions.set = (!index.extensions.is_empty()).then(|| {
            Arc::new(ExtensionSet {
                store: self.extensions.store.clone(),
                index,
                language: self.config.settings.language.as_str().to_owned(),
            })
        });
        self.preview.set_extensions(self.extensions.set.clone());
    }

    /// Aplica lo que terminó el worker, o el idioma nuevo si lo cambiaron: los visores lo reciben para
    /// escribir sus textos. Indica si hay algo nuevo que mostrar en la página.
    pub(crate) fn pump_extension_changes(&mut self) -> bool {
        let polled = self.extensions.io.as_mut().map(ExtensionIo::poll);
        let (changed, finished) = polled.unwrap_or_default();
        if self
            .extensions
            .io
            .as_ref()
            .is_some_and(ExtensionIo::is_stopped)
        {
            // El próximo pedido parte otro hilo.
            self.extensions.io = None;
        }
        if changed.is_some() {
            self.extensions.loaded = Some(Ok(()));
        }
        let language = self.config.settings.language.as_str();
        let set = self.extensions.set.as_ref();
        let translate = set.filter(|set| set.language != language);
        let index = changed.or_else(|| translate.map(|set| set.index.clone()));
        let news = index.is_some() || !finished.is_empty();
        if let Some(index) = index {
            self.apply_extension_index(index);
        }
        for (id, outcome) in finished {
            self.finish_extension_job(id, outcome);
        }
        news
    }

    /// Cierra la espera de ese pedido, si sigue abierta, y muestra lo que haya que contar.
    fn finish_extension_job(&mut self, id: u64, outcome: Option<ExtensionOutcome>) {
        let extensions = &mut self.extensions;
        let open = extensions.dialogs.len();
        extensions.dialogs.retain(
            |one| !matches!(one, Dialog::Reading(own, _) | Dialog::Saving(own) if *own == id),
        );
        let waited = extensions.dialogs.len() < open;
        let dialog = match outcome {
            // `poll` entrega el índice aparte.
            None | Some(ExtensionOutcome::Changed(_)) => return,
            Some(ExtensionOutcome::Refused(Action::Load, refusal)) => {
                extensions.loaded = Some(Err(refusal));
                return;
            }
            Some(ExtensionOutcome::Inspected(inspected)) if waited => Dialog::Sheet(inspected),
            // Una instalación que hay que volver a preguntar, pero ya cerraron su espera: basta con decir
            // que no se instaló. Una lectura cancelada no llega hasta aquí.
            Some(ExtensionOutcome::Inspected(_)) => {
                Dialog::Refused(Action::Install, Refusal::Store(StoreError::Stale))
            }
            Some(ExtensionOutcome::Refused(action, refusal)) => Dialog::Refused(action, refusal),
        };
        extensions.dialogs.push(dialog);
    }

    /// Lo instalado, o `None` si no hay nada.
    pub(crate) fn extension_index(&self) -> Option<&Index> {
        self.extensions.set.as_ref().map(|set| &set.index)
    }

    /// El índice se dañó y hay paquetes de extensiones que ya no figuran en él.
    pub(crate) fn extensions_damaged(&self) -> bool {
        self.extensions.damaged
    }

    /// `None` mientras no se sabe qué hay instalado.
    pub(crate) fn extensions_loaded(&self) -> Option<Result<(), &Refusal>> {
        match &self.extensions.loaded {
            Some(result) => Some(result.as_ref().copied()),
            None => self.extensions.set.as_ref().map(|_| Ok(())),
        }
    }

    pub(crate) fn extension_dialog(&self) -> Option<&Dialog> {
        self.extensions.dialogs.last()
    }

    /// Lee de nuevo lo instalado, al entrar a la página o al reintentar.
    pub(crate) fn load_extensions(&mut self) {
        self.ask_extensions(ExtensionJob::Load);
    }

    pub(crate) fn ask_forget_lost_extensions(&mut self) {
        if self.extensions.damaged {
            self.extensions.dialogs.push(Dialog::ForgetLost);
        }
    }

    pub(crate) fn inspect_extension(&mut self, path: PathBuf) {
        let token = CancellationToken::new();
        if let Some(id) = self.ask_extensions(ExtensionJob::Inspect(path, token.clone())) {
            self.extensions.dialogs.push(Dialog::Reading(id, token));
        }
    }

    pub(crate) fn set_extension_enabled(&mut self, id: &str, enabled: bool) {
        self.ask_extensions(ExtensionJob::SetEnabled(id.into(), enabled));
    }

    /// `None` deja el tipo con el visor de Naygo.
    pub(crate) fn set_extension_viewer(&mut self, ext: &str, id: Option<String>) {
        self.ask_extensions(ExtensionJob::SetViewer(ext.into(), id));
    }

    pub(crate) fn open_extension_types(&mut self) {
        self.extensions.dialogs.push(Dialog::Types);
    }

    pub(crate) fn open_extension_sheet(&mut self, id: &str) {
        self.open_about(id, Dialog::Installed);
    }

    pub(crate) fn ask_extension_uninstall(&mut self, id: &str) {
        self.open_about(id, Dialog::Uninstall);
    }

    fn open_about(&mut self, id: &str, dialog: fn(String) -> Dialog) {
        let index = self.extension_index();
        if index.is_some_and(|index| index.get(id).is_some()) {
            self.extensions.dialogs.push(dialog(id.into()));
        }
    }

    /// Acepta el diálogo que se ve. Lo aceptado sale de la pila: un segundo clic no lo repite.
    pub(crate) fn confirm_extension_dialog(&mut self) {
        let job = match self.extensions.dialogs.pop() {
            Some(Dialog::Sheet(inspected))
                if matches!(inspected.plan.change, Change::Downgrade { .. }) =>
            {
                self.extensions.dialogs.push(Dialog::Downgrade(inspected));
                return;
            }
            Some(Dialog::Sheet(inspected) | Dialog::Downgrade(inspected)) => {
                ExtensionJob::Install(inspected, self.naygo_opens())
            }
            Some(Dialog::Uninstall(id)) => ExtensionJob::Uninstall(id, self.naygo_opens()),
            Some(Dialog::ForgetLost) => ExtensionJob::ForgetLost,
            Some(other) => {
                self.extensions.dialogs.push(other);
                return;
            }
            None => return,
        };
        if let Some(id) = self.ask_extensions(job) {
            self.extensions.dialogs.push(Dialog::Saving(id));
        }
    }

    pub(crate) fn cancel_extension_dialog(&mut self) {
        match self.extensions.dialogs.pop() {
            Some(Dialog::Reading(_, token)) => token.cancel(),
            // Vuelve a la ficha.
            Some(Dialog::Downgrade(inspected)) => {
                self.extensions.dialogs.push(Dialog::Sheet(inspected));
            }
            _ => {}
        }
    }

    /// Se cerró Configuración: nada a medio aceptar debe reaparecer cuando la abran de nuevo. Lo que ya se
    /// mandó a guardar sigue.
    pub(crate) fn close_extension_dialogs(&mut self) {
        for one in self.extensions.dialogs.drain(..) {
            if let Dialog::Reading(_, token) = one {
                token.cancel();
            }
        }
    }

    /// Qué tipos abre Naygo por su cuenta, con las reglas actuales.
    pub(crate) fn naygo_opens(&self) -> NaygoOpens {
        let rules = self.config.settings.preview_rules.clone();
        Arc::new(move |ext| naygo_opens(ext, &rules))
    }

    /// Encola algo que pidió la persona y entrega su número. Si no entra, se lo dice.
    fn ask_extensions(&mut self, job: ExtensionJob) -> Option<u64> {
        let action = job.action().unwrap_or(Action::Change);
        let sent = self.extension_io().and_then(|io| io.submit(job));
        if sent.is_none() {
            match action {
                Action::Load => self.extensions.loaded = Some(Err(Refusal::Busy)),
                _ => {
                    let refused = Dialog::Refused(action, Refusal::Busy);
                    self.extensions.dialogs.push(refused);
                }
            }
        }
        sent
    }

    /// El hilo de los cambios; parte con el primero.
    fn extension_io(&mut self) -> Option<&mut ExtensionIo> {
        let extensions = &mut self.extensions;
        if extensions.io.is_none() {
            let waker = extensions.waker.clone();
            let waker = waker.unwrap_or_else(|| Arc::new(|| {}));
            let store = extensions.store.clone();
            match ExtensionIo::new(store, waker, extensions.remove_profile, extensions.open) {
                Ok(io) => extensions.io = Some(io),
                Err(error) => {
                    crate::logging::log_line(&format!("[extensión] sin hilo de trabajo: {error}"));
                }
            }
        }
        extensions.io.as_mut()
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
        if let Some(io) = self.extension_io() {
            // Si no entra, queda en el log: es solo la cuenta de un uso.
            let _ = io.submit(ExtensionJob::Record { id, sha256, ok });
        }
    }
}

#[cfg(test)]
impl WorkspaceCtrl {
    /// Las pruebas no borran el perfil de aislamiento de este equipo.
    pub(crate) fn keep_extension_profile_for_test(&mut self) {
        self.extensions.remove_profile = || Ok(());
    }

    pub(crate) fn restart_extension_io_for_test(&mut self, open: OpenPackage) {
        self.extensions.open = open;
        self.extensions.io = None;
    }

    pub(crate) fn extensions_pending_for_test(&self) -> bool {
        self.extension_jobs_for_test() > 0
    }

    pub(crate) fn extension_jobs_for_test(&self) -> usize {
        self.extensions.io.as_ref().map_or(0, ExtensionIo::pending)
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
    fn the_question_about_lost_packages_leaves_with_them() {
        let mut setup = Setup::new();
        setup.ctrl.ask_forget_lost_extensions();
        assert!(setup.ctrl.extension_dialog().is_none(), "no falta ninguna");
        let mut index = setup.set().index.clone();
        index.damaged = true;
        setup.ctrl.apply_extension_index(index.clone());
        setup.ctrl.ask_forget_lost_extensions();
        assert!(matches!(
            setup.ctrl.extension_dialog(),
            Some(Dialog::ForgetLost)
        ));
        index.damaged = false;
        setup.ctrl.apply_extension_index(index);
        assert!(setup.ctrl.extension_dialog().is_none());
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
