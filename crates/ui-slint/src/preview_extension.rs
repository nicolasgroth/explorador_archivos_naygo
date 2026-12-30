// Naygo — visores de extensiones dentro de la Vista previa.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Quién muestra un archivo se decide en memoria al enfocarlo. Leer el paquete, abrir el archivo y
//! ejecutar la extensión van en un worker, con las mismas plazas que los lectores de Naygo.

use super::*;
use crate::extension_view::{self, Outcome};
use crate::extensions_vm::foreign;
use naygo_core::{
    extensions::{
        manifest::ViewerDecl,
        package::Package,
        signature::Origin,
        store::{Index, Installed, LoadError, Store, Unavailable, Viewer},
        text::fit_panel,
    },
    preview_wire::Response,
};
use std::sync::mpsc::TryRecvError;

/// Un mensaje del autor es un aviso, no un documento.
const MESSAGE_MAX_CHARS: usize = 600;
const MESSAGE_MAX_LINES: usize = 12;

/// Las extensiones instaladas, tal como las conoce la interfaz.
pub struct ExtensionSet {
    pub store: Arc<Store>,
    pub index: Index,
    pub language: String,
}

/// Textos de Naygo sobre una extensión, ya traducidos. `{name}`, `{max}` y `{author}` se reemplazan.
#[derive(Clone, Debug)]
pub struct ExtensionMessages {
    /// Cómo se cita un texto del autor, en `{text}`.
    pub quote: String,
    pub from_isgroth: String,
    pub from_other: String,
    pub too_big: String,
    pub timeout: String,
    pub failed: String,
    pub paused: String,
    pub disabled: String,
    pub blocked: String,
    pub package_changed: String,
    pub not_contained: String,
}

impl Default for ExtensionMessages {
    fn default() -> Self {
        Self {
            quote: "«{text}»".into(),
            from_isgroth: "Extensión de ISGroth".into(),
            from_other: "Extensión externa · {author}".into(),
            too_big: "El archivo supera los {max} MB que acepta «{name}».".into(),
            timeout: "«{name}» tardó demasiado en mostrar este archivo.".into(),
            failed: "«{name}» falló al mostrar este archivo.".into(),
            paused: "«{name}» está en pausa porque falló varias veces seguidas.".into(),
            disabled: "«{name}» está desactivada.".into(),
            blocked: "Naygo bloqueó esta versión de «{name}» por seguridad.".into(),
            package_changed:
                "No se pudo usar «{name}»: su paquete falta, cambió o no se puede leer.".into(),
            not_contained: "No se pudo aislar el visor «{name}», así que no se ejecutó.".into(),
        }
    }
}

type View = dyn Fn(&Package, &ViewerDecl, &Path, &str, &CancellationToken) -> Outcome + Send + Sync;

/// La extensión a la que le toca el archivo enfocado.
#[derive(Clone)]
struct Assigned {
    installed: Installed,
    access: Result<ViewerDecl, Unavailable>,
    /// Naygo también abre ese tipo.
    naygo_opens: bool,
}

impl Assigned {
    /// Si mostraría lo mismo. Las fallas acumuladas no cuentan.
    fn same_as(&self, other: &Self) -> bool {
        self.installed.sha256 == other.installed.sha256
            && self.installed.manifest == other.installed.manifest
            && self.access == other.access
            && self.naygo_opens == other.naygo_opens
    }
}

/// Motivo de Naygo para no mostrar el contenido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Notice {
    Unavailable(Unavailable),
    PackageChanged,
    TooBig {
        max_mb: u32,
    },
    Unreadable,
    Timeout,
    Failed,
    NotContained,
    /// La escena no cabe en el máximo por archivo, o en la memoria que queda para la Vista previa.
    SceneTooBig,
    NoMemory,
    Cancelled,
}

impl Notice {
    /// Reintentar puede dar otro resultado.
    fn may_pass(self) -> bool {
        !matches!(
            self,
            Self::Unavailable(_) | Self::TooBig { .. } | Self::SceneTooBig
        )
    }
}

enum Shown {
    Payload(Payload),
    Scene(Arc<RetainedScene>),
    Notice(Notice),
}

struct Finished {
    shown: Shown,
    /// Lo que se le anota a la extensión: `None` si no dice nada de ella.
    worked: Option<bool>,
}

impl Finished {
    fn notice(notice: Notice) -> Self {
        Self {
            shown: Shown::Notice(notice),
            worked: None,
        }
    }
}

pub(super) struct State {
    set: Option<Arc<ExtensionSet>>,
    messages: ExtensionMessages,
    view: Arc<View>,
    assigned: Option<Assigned>,
    /// «Usar el visor de Naygo»: vale para el archivo enfocado.
    use_naygo: bool,
    rx: Option<Receiver<(PathBuf, Finished)>>,
    result: Option<(String, bool)>,
    /// Lo que se ve daría lo mismo al reintentar.
    is_final: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            set: None,
            messages: ExtensionMessages::default(),
            view: Arc::new(extension_view::view),
            assigned: None,
            use_naygo: false,
            rx: None,
            result: None,
            is_final: false,
        }
    }
}

impl State {
    /// Otro archivo, o el mismo desde cero.
    pub(super) fn focus(&mut self, file: Option<&Path>, rules: &[PreviewRule]) {
        self.rx = None;
        self.use_naygo = false;
        self.is_final = false;
        self.assigned = file.and_then(|path| self.assign(path, rules));
    }

    /// Deja de esperar al worker: lo que entregue ya no se muestra ni se cuenta.
    pub(super) fn abandon(&mut self) {
        self.rx = None;
    }

    pub(super) fn retry(&mut self) {
        self.is_final = false;
    }

    pub(super) fn is_waiting(&self) -> bool {
        self.rx.is_some()
    }

    pub(super) fn is_assigned(&self) -> bool {
        self.assigned.is_some()
    }

    pub(super) fn uses_naygo(&self) -> bool {
        self.use_naygo
    }

    /// Mantiene «Usar el visor de Naygo» al recargar, si Naygo todavía abre el tipo.
    pub(super) fn keep_naygo(&mut self) {
        let assigned = self.assigned.as_ref();
        if assigned.is_none_or(|one| one.naygo_opens) {
            self.use_naygo = true;
            self.assigned = None;
        }
    }

    pub(super) fn is_final(&self) -> bool {
        self.is_final
    }

    fn assign(&self, path: &Path, rules: &[PreviewRule]) -> Option<Assigned> {
        let set = self.set.as_ref()?;
        let ext = path.extension()?.to_str()?.to_lowercase();
        let rule_disabled = rules.iter().any(|rule| rule.ext == ext && !rule.enabled);
        let naygo_opens =
            is_archive(path) || preview::classify_rules(path, rules) != PreviewKind::None;
        let (installed, access) = match set.index.viewer_for(&ext, rule_disabled, naygo_opens) {
            Viewer::Naygo => return None,
            Viewer::Extension(installed, viewer) => (installed, Ok(viewer.clone())),
            Viewer::Unavailable(installed, reason) => (installed, Err(reason)),
        };
        Some(Assigned {
            installed: installed.clone(),
            access,
            naygo_opens,
        })
    }

    fn installed_hash(&self, id: &str) -> Option<&str> {
        let extensions = &self.set.as_ref()?.index.extensions;
        let installed = extensions.iter().find(|one| one.manifest.id == id)?;
        Some(&installed.sha256)
    }
}

impl PreviewState {
    /// Cambia el conjunto y vuelve a cargar solo si afecta al archivo enfocado. `None`: sin extensiones.
    pub fn set_extensions(&mut self, extensions: Option<Arc<ExtensionSet>>) {
        let state = &mut self.extension;
        let same_language = match (&state.set, &extensions) {
            (Some(old), Some(new)) => old.language == new.language,
            _ => true,
        };
        let used = state.result.as_ref().map(|(id, _)| id.clone());
        let hash = |state: &State| {
            let id = used.as_ref()?;
            state.installed_hash(id).map(str::to_owned)
        };
        let before = hash(state);
        state.set = extensions;
        if hash(state) != before {
            state.result = None;
        }
        self.reassign_extension(same_language);
    }

    pub fn set_extension_msgs(&mut self, messages: ExtensionMessages) {
        self.extension.messages = messages;
    }

    /// Id de la extensión que se acaba de usar y si resultó, para `Index::record`.
    pub fn take_extension_result(&mut self) -> Option<(String, bool)> {
        self.extension.result.take()
    }

    /// Solo pruebas: reemplaza al visor que ejecuta la extensión.
    #[cfg(test)]
    pub(crate) fn set_extension_view_for_test(
        &mut self,
        view: impl Fn(&Package, &ViewerDecl, &Path, &str, &CancellationToken) -> Outcome
            + Send
            + Sync
            + 'static,
    ) {
        self.extension.view = Arc::new(view);
    }

    /// Vuelve a decidir a quién le toca el archivo enfocado y lo carga de nuevo si cambió.
    pub(super) fn reassign_extension(&mut self, same_language: bool) {
        if self.extension.use_naygo {
            return;
        }
        let assigned = self
            .wanted
            .as_ref()
            .and_then(|path| self.extension.assign(path, &self.rules));
        let same = match (&self.extension.assigned, &assigned) {
            (None, None) => true,
            (Some(old), Some(new)) => same_language && old.same_as(new),
            _ => false,
        };
        if !same {
            self.reload(Instant::now());
        }
    }

    /// Lanza la extensión si le toca `path`. Devuelve false si lo muestra Naygo.
    pub(super) fn start_extension(&mut self, path: &Path) -> bool {
        let Some(assigned) = &self.extension.assigned else {
            return false;
        };
        let viewer = match &assigned.access {
            Ok(viewer) => viewer.clone(),
            Err(reason) => {
                self.finish_extension_notice(Notice::Unavailable(*reason));
                return true;
            }
        };
        let Some(set) = self.extension.set.clone() else {
            return false;
        };
        let installed = assigned.installed.clone();
        let view = self.extension.view.clone();
        let budget = self.retained.clone();
        let path = path.to_owned();
        let token = CancellationToken::new();
        let worker_token = token.clone();
        let started = Instant::now();
        let result = self.workers.spawn(move || {
            let finished = run(
                &set,
                &installed,
                &viewer,
                &*view,
                &path,
                &budget,
                &worker_token,
            );
            crate::metrics::record("preview.extension", started.elapsed());
            (path, finished)
        });
        match result {
            Ok(Some(rx)) => {
                self.token = Some(token);
                self.extension.rx = Some(rx);
            }
            Ok(None) => {} // sin plaza todavía: se reintenta en otro tick.
            Err(_) => {
                self.fail();
            }
        }
        true
    }

    pub(super) fn poll_extension(&mut self) -> Option<Payload> {
        let received = match self.extension.rx.as_ref()?.try_recv() {
            Ok(received) => Some(received),
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => None,
        };
        self.extension.rx = None;
        self.token = None;
        let Some((path, finished)) = received else {
            return Some(self.fail());
        };
        if Some(&path) != self.wanted.as_ref() {
            return None;
        }
        if let (Some(worked), Some(assigned)) = (finished.worked, &self.extension.assigned) {
            self.extension.result = Some((assigned.installed.manifest.id.clone(), worked));
        }
        match finished.shown {
            Shown::Payload(payload) => Some(self.present(path, payload)),
            Shown::Notice(notice) => Some(self.finish_extension_notice(notice)),
            Shown::Scene(scene) => {
                self.loaded = Some(path.clone());
                self.mesh_scene = Some((path.clone(), scene.clone()));
                self.mesh_appearance = self.default_mesh_appearance();
                self.mesh_dirty = true;
                self.start_mesh_render(path, scene);
                None
            }
        }
    }

    fn finish_extension_notice(&mut self, notice: Notice) -> Payload {
        self.terminal = true;
        self.loaded = self.wanted.clone();
        self.extension.is_final = !notice.may_pass();
        let message = self.extension_notice(notice);
        self.set_last(Some(ViewCache::Message(message.clone())));
        Payload::Message(message)
    }

    fn extension_notice(&self, notice: Notice) -> String {
        let messages = &self.extension.messages;
        let text = match notice {
            Notice::Unreadable => return self.preview_msgs.read.clone(),
            Notice::SceneTooBig => return self.preview_msgs.mesh_big.clone(),
            Notice::NoMemory => return self.preview_msgs.reader_stopped.clone(),
            Notice::Cancelled => return self.preview_msgs.cancelled.clone(),
            Notice::Unavailable(Unavailable::Paused) => &messages.paused,
            Notice::Unavailable(Unavailable::Disabled) => &messages.disabled,
            Notice::Unavailable(Unavailable::Blocked) => &messages.blocked,
            Notice::PackageChanged => &messages.package_changed,
            Notice::TooBig { max_mb } => {
                return self.with_name(&messages.too_big.replace("{max}", &max_mb.to_string()))
            }
            Notice::Timeout => &messages.timeout,
            Notice::Failed => &messages.failed,
            Notice::NotContained => &messages.not_contained,
        };
        self.with_name(text)
    }

    fn with_name(&self, text: &str) -> String {
        let assigned = self.extension.assigned.as_ref();
        let name = assigned.map_or("", |one| one.installed.manifest.name.as_str());
        // Los textos ya traen comillas en torno al nombre.
        text.replace("{name}", &foreign(name))
    }

    /// De quién es lo que se ve; vacío si es de Naygo. Lo escribe Naygo a partir de la clave que firmó
    /// el paquete, que `load_package` exige que sea la del índice. El nombre del autor va citado, como en la
    /// página de extensiones: así no se confunde con lo que dice Naygo.
    pub fn extension_label(&self) -> String {
        let (Some(assigned), true) = (&self.extension.assigned, self.last.is_some()) else {
            return String::new();
        };
        let messages = &self.extension.messages;
        let installed = &assigned.installed;
        match installed.origin() {
            Origin::Isgroth => messages.from_isgroth.clone(),
            Origin::External => {
                let author = foreign(&installed.manifest.author.name);
                let quoted = messages.quote.replace("{text}", &author);
                messages.from_other.replace("{author}", &quoted)
            }
        }
    }

    /// ¿Se puede ofrecer «Usar el visor de Naygo»?
    pub fn can_use_naygo(&self) -> bool {
        let assigned = self.extension.assigned.as_ref();
        self.can_retry() && assigned.is_some_and(|one| one.naygo_opens)
    }

    /// Carga el archivo enfocado con el visor de Naygo, solo esta vez.
    pub fn use_naygo_viewer(&mut self, now: Instant) -> bool {
        if !self.can_use_naygo() {
            return false;
        }
        self.extension.use_naygo = true;
        self.extension.assigned = None;
        self.mesh_appearance = self.default_mesh_appearance();
        self.retry(now)
    }
}

fn run(
    set: &ExtensionSet,
    installed: &Installed,
    viewer: &ViewerDecl,
    view: &View,
    path: &Path,
    budget: &RetainedBudget,
    token: &CancellationToken,
) -> Finished {
    if token.is_cancelled() {
        return Finished::notice(Notice::Cancelled);
    }
    let package = match set.store.load_package(installed) {
        Ok(package) => package,
        Err(LoadError::Blocked) => {
            return Finished::notice(Notice::Unavailable(Unavailable::Blocked))
        }
        Err(error) => {
            // Con la petición cancelada, lo normal es que la hayan desinstalado o actualizado.
            if !token.is_cancelled() {
                let manifest = &installed.manifest;
                crate::logging::log_line(&format!(
                    "[extensión] {} {}: no se pudo cargar el paquete: {error:?}",
                    manifest.id, manifest.version
                ));
            }
            return Finished::notice(Notice::PackageChanged);
        }
    };
    let response = match view(&package, viewer, path, &set.language, token) {
        Outcome::Response(response) => response,
        Outcome::TooBig { max_mb } => return Finished::notice(Notice::TooBig { max_mb }),
        Outcome::Unreadable => return Finished::notice(Notice::Unreadable),
        Outcome::NotContained => return Finished::notice(Notice::NotContained),
        Outcome::Cancelled => return Finished::notice(Notice::Cancelled),
        Outcome::Timeout { in_cloud } => {
            return Finished {
                shown: Shown::Notice(Notice::Timeout),
                // Una red colgada no es culpa de la extensión, ni lo que demora bajar el archivo.
                worked: (!in_cloud && !is_remote(path)).then_some(false),
            };
        }
        Outcome::Failed(_) => {
            return Finished {
                shown: Shown::Notice(Notice::Failed),
                worked: Some(false),
            }
        }
    };
    Finished {
        shown: shown(response, budget),
        worked: Some(true),
    }
}

/// Si Naygo abre ese tipo con esas reglas. Uno desactivado también cuenta: la persona no lo quiere ver,
/// no se lo cedió a una extensión.
pub(crate) fn naygo_opens(ext: &str, rules: &[PreviewRule]) -> bool {
    let path = PathBuf::from(format!("a.{ext}"));
    let rule = rules.iter().find(|rule| rule.ext == ext).cloned();
    let rule = rule.map(|rule| PreviewRule {
        enabled: true,
        ..rule
    });
    is_archive(&path) || preview::classify_rules(&path, rule.as_slice()) != PreviewKind::None
}

/// Una unidad que no se reconoce cuenta como remota.
fn is_remote(path: &Path) -> bool {
    use naygo_platform::drives::{drives, DriveTableLocality};
    naygo_core::path_locality::is_remote_path(path, &DriveTableLocality(&drives()))
}

/// Lo que dibuja el panel, con los mismos topes que usan los lectores de Naygo.
fn shown(response: Response, budget: &RetainedBudget) -> Shown {
    match response {
        Response::Text {
            text, truncated, ..
        } => {
            let text = preview::truncate_text(text.as_bytes(), false);
            let (fitted, cut) = fit_panel(&text.text);
            Shown::Payload(Payload::Text {
                text: fitted,
                truncated: truncated || text.truncated || cut,
                bytes_read: None,
                highlighted: None,
            })
        }
        Response::Image {
            width,
            height,
            rgba,
        } => Shown::Payload(Payload::Image {
            rgba,
            width,
            height,
        }),
        Response::Message(text) => Shown::Payload(Payload::Message(short_message(&text))),
        Response::Scene(scene) => {
            let bytes = scene.retained_bytes();
            let max = naygo_core::mesh_preview::SCENE_MAX_BYTES;
            let Some(bytes) = bytes.filter(|&bytes| bytes <= max) else {
                return Shown::Notice(Notice::SceneTooBig);
            };
            match budget.reserve(bytes) {
                Some(reservation) => Shown::Scene(Arc::new(RetainedScene {
                    scene,
                    _reservation: reservation,
                })),
                None => Shown::Notice(Notice::NoMemory),
            }
        }
        // `extension_process` ya lo rechaza.
        Response::StyledText { .. } => Shown::Notice(Notice::Failed),
    }
}

fn short_message(text: &str) -> String {
    let lines: Vec<&str> = text.trim().lines().take(MESSAGE_MAX_LINES).collect();
    let lines = lines.join("\n");
    let short: String = lines.chars().take(MESSAGE_MAX_CHARS).collect();
    let (mut fitted, cut) = fit_panel(&short);
    if short.len() < text.trim().len() && !cut {
        fitted.push('…');
    }
    fitted
}

#[cfg(test)]
#[path = "preview_extension_tests.rs"]
pub(crate) mod tests;
