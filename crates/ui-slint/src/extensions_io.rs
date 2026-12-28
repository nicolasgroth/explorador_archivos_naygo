// Naygo — trabajos de las extensiones: leer, instalar y cambiar, de a uno y fuera del hilo de UI.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Un solo hilo hace todos los cambios y entrega el índice de cada uno en el mismo orden, para que la
//! interfaz nunca se quede con uno viejo. Las respuestas a lo que pidió la persona van aparte: de los
//! índices basta el último, pero de ellas no se puede perder ninguna.

use crate::extensions_vm::{Action, Refusal};
use naygo_core::{
    extensions::{
        manifest::Manifest,
        package::{self, Package, PACKED_MAX},
        store::{Index, Plan, Store, StoreError},
    },
    CancellationToken,
};
use naygo_platform::{
    dir_watch::Waker,
    extension_process::{open_file, OpenError},
};
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver, SyncSender, TryRecvError},
        Arc,
    },
    time::{Duration, Instant},
};

const QUEUE: usize = 16;
/// Lo que se lee entre una consulta y otra de si cancelaron.
const CHUNK: u64 = 256 * 1024;
/// Lo que se insiste en abrir el archivo elegido.
const OPEN_WAIT: Duration = Duration::from_secs(5);

/// Si Naygo abre ese tipo de archivo sin extensiones.
pub(crate) type NaygoOpens = Arc<dyn Fn(&str) -> bool + Send + Sync>;

pub(crate) enum ExtensionJob {
    /// Lee el índice, sin cambiar nada.
    Load,
    /// Lee y valida un paquete para mostrar su ficha. No instala.
    Inspect(PathBuf, CancellationToken),
    /// Instala exactamente los bytes que se inspeccionaron.
    Install(Box<Inspected>, NaygoOpens),
    Uninstall(String, NaygoOpens),
    SetEnabled(String, bool),
    /// `None` deja el tipo con el visor de Naygo.
    SetViewer(String, Option<String>),
    /// Anota si un uso resultó. `sha256` es del paquete usado: si después se reemplazó, no se anota.
    Record {
        id: String,
        sha256: String,
        ok: bool,
    },
}

/// Un paquete leído y lo que pasaría al instalarlo: todo lo que muestra su ficha sale de aquí.
pub(crate) struct Inspected {
    pub bytes: Vec<u8>,
    pub package: Package,
    pub plan: Plan,
    /// Lo que está instalado, si hay algo.
    pub previous: Option<Manifest>,
    /// Lo instalado cambió mientras se veía la ficha anterior.
    pub again: bool,
}

pub(crate) enum ExtensionOutcome {
    Changed(Index),
    Inspected(Box<Inspected>),
    Refused(Action, Refusal),
}

pub(crate) type RemoveProfile = fn() -> io::Result<()>;

struct Reply {
    asked: bool,
    /// Si la persona lo cancela, la respuesta ya no se entrega.
    token: Option<CancellationToken>,
    /// `None` si no hay nada que contar: un uso que no se anotó, o una lectura cancelada.
    outcome: Option<ExtensionOutcome>,
}

pub(crate) struct ExtensionIo {
    jobs: SyncSender<ExtensionJob>,
    done: Receiver<Reply>,
    pending: usize,
    /// De los pendientes, los que pidió la persona.
    asked: usize,
    /// Lo último que pidió, para nombrarlo si el hilo se cae.
    last_action: Action,
    stopped: bool,
}

impl ExtensionJob {
    /// La acción que pidió la persona; `None` si es de Naygo.
    pub(crate) fn action(&self) -> Option<Action> {
        match self {
            Self::Load => Some(Action::Load),
            Self::Inspect(..) | Self::Install(..) => Some(Action::Install),
            Self::Uninstall(..) => Some(Action::Uninstall),
            Self::SetEnabled(..) | Self::SetViewer(..) => Some(Action::Change),
            Self::Record { .. } => None,
        }
    }
}

/// Avisa cuando el hilo termina, también si se cayó: si no, nadie se enteraría.
struct WakeOnExit(Waker);

impl Drop for WakeOnExit {
    fn drop(&mut self) {
        (self.0)();
    }
}

impl ExtensionIo {
    /// `remove_profile` se llama al desinstalar la última extensión.
    pub(crate) fn new(
        store: Arc<Store>,
        waker: Waker,
        remove_profile: RemoveProfile,
    ) -> io::Result<Self> {
        let (jobs, queue) = mpsc::sync_channel::<ExtensionJob>(QUEUE);
        // Sin tope: el hilo nunca espera a la interfaz, y cada respuesta viene de un trabajo ya acotado.
        let (tx, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("naygo-extensions".into())
            .spawn(move || {
                // Se suelta después de `tx`: al despertar, la interfaz ya ve el canal cerrado.
                let _wake = WakeOnExit(waker.clone());
                let tx = tx;
                for job in queue {
                    let asked = job.action().is_some();
                    let token = match &job {
                        ExtensionJob::Inspect(_, token) => Some(token.clone()),
                        _ => None,
                    };
                    let outcome = run(&store, job, remove_profile);
                    let reply = Reply {
                        asked,
                        token,
                        outcome,
                    };
                    if tx.send(reply).is_err() {
                        break;
                    }
                    waker();
                }
            })?;
        Ok(Self {
            jobs,
            done,
            pending: 0,
            asked: 0,
            last_action: Action::Load,
            stopped: false,
        })
    }

    /// No espera. Devuelve `false` si el trabajo no entró: si lo pidió la persona, hay que decírselo.
    #[must_use]
    pub(crate) fn submit(&mut self, job: ExtensionJob) -> bool {
        let action = job.action();
        let sent = self.jobs.try_send(job).is_ok();
        if sent {
            self.pending += 1;
            if let Some(action) = action {
                self.asked += 1;
                self.last_action = action;
            }
        } else {
            crate::logging::log_line("[extensión] se descartó un cambio: cola llena o hilo caído");
        }
        sent
    }

    #[cfg(test)]
    pub(crate) fn pending(&self) -> usize {
        self.pending
    }

    /// Queda algún trabajo que `poll` todavía no entrega.
    pub(crate) fn has_pending(&self) -> bool {
        self.pending > 0
    }

    /// Falta responder algo que pidió la persona.
    pub(crate) fn is_asked(&self) -> bool {
        self.asked > 0
    }

    /// El índice más nuevo que haya llegado, y todas las demás respuestas en orden. Si el hilo se cayó
    /// con algo pendiente, lo dice y ya no sirve: `is_stopped`.
    pub(crate) fn poll(&mut self) -> (Option<Index>, Vec<ExtensionOutcome>) {
        let mut newest = None;
        let mut answers = Vec::new();
        loop {
            match self.done.try_recv() {
                Ok(reply) => {
                    self.pending -= 1;
                    self.asked -= usize::from(reply.asked);
                    let cancelled = reply.token.is_some_and(|token| token.is_cancelled());
                    match reply.outcome.filter(|_| !cancelled) {
                        Some(ExtensionOutcome::Changed(index)) => newest = Some(index),
                        Some(answer) => answers.push(answer),
                        None => {}
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.asked > 0 {
                        answers.push(ExtensionOutcome::Refused(self.last_action, Refusal::Busy));
                    }
                    self.stopped = true;
                    (self.pending, self.asked) = (0, 0);
                    break;
                }
            }
        }
        (newest, answers)
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped
    }
}

fn run(
    store: &Store,
    job: ExtensionJob,
    remove_profile: RemoveProfile,
) -> Option<ExtensionOutcome> {
    let action = job.action();
    let result = match job {
        ExtensionJob::Load => store.load().map_err(StoreError::Io),
        ExtensionJob::Inspect(path, token) => return inspect(store, &path, &token),
        ExtensionJob::Install(inspected, naygo_opens) => {
            return Some(install(store, *inspected, &naygo_opens))
        }
        ExtensionJob::Uninstall(id, naygo_opens) => {
            let result = store.uninstall(&id, &*naygo_opens);
            if result
                .as_ref()
                .is_ok_and(|index| index.extensions.is_empty())
            {
                if let Err(error) = remove_profile() {
                    crate::logging::log_line(&format!(
                        "[extensión] no se pudo borrar el perfil de aislamiento: {error}"
                    ));
                }
            }
            result
        }
        ExtensionJob::SetEnabled(id, enabled) => {
            store.update(|index| index.set_enabled(&id, enabled))
        }
        ExtensionJob::SetViewer(ext, id) => {
            store.update(|index| index.set_viewer(&ext, id.as_deref()))
        }
        ExtensionJob::Record { id, sha256, ok } => store.update(|index| {
            if index.get(&id).is_some_and(|one| one.sha256 == sha256) {
                index.record(&id, ok);
            }
        }),
    };
    match result {
        Ok(index) => Some(ExtensionOutcome::Changed(index)),
        Err(error) => {
            crate::logging::log_line(&format!(
                "[extensión] no se pudo leer o guardar el índice: {error:?}"
            ));
            action.map(|action| ExtensionOutcome::Refused(action, Refusal::Store(error)))
        }
    }
}

/// `None` si lo cancelaron.
fn inspect(store: &Store, path: &Path, token: &CancellationToken) -> Option<ExtensionOutcome> {
    let refused = |refusal: Refusal| {
        // Sin la ruta: puede traer el nombre de la persona.
        crate::logging::log_line(&format!("[extensión] paquete rechazado: {refusal:?}"));
        Some(ExtensionOutcome::Refused(Action::Install, refusal))
    };
    let bytes = match read_file(path, token) {
        Ok(bytes) => bytes,
        Err(OpenError::Cancelled) => return None,
        Err(error) => {
            crate::logging::log_line(&format!(
                "[extensión] no se pudo leer el paquete: {error:?}"
            ));
            return refused(Refusal::Unreadable);
        }
    };
    let package = match package::read(&bytes) {
        Ok(package) => package,
        Err(error) => return refused(Refusal::Package(error)),
    };
    if token.is_cancelled() {
        return None;
    }
    match planned(store, bytes, package, false) {
        Ok(inspected) => Some(ExtensionOutcome::Inspected(inspected)),
        Err(error) => refused(Refusal::Store(error)),
    }
}

/// `open_file` responde `Timeout` al instante si los pocos lugares que comparte con la Vista previa están
/// ocupados. Como esto lo pidió la persona, aquí se espera a que se libere uno.
fn open_in_turn(path: &Path, token: &CancellationToken) -> Result<File, OpenError> {
    let started = Instant::now();
    loop {
        match open_file(path, token) {
            Err(OpenError::Timeout) if started.elapsed() < OPEN_WAIT => {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

/// Hasta un byte más que el máximo de un paquete: `package::read` rechaza el que se pase.
fn read_file(path: &Path, token: &CancellationToken) -> Result<Vec<u8>, OpenError> {
    let mut file = open_in_turn(path, token)?.take(PACKED_MAX as u64 + 1);
    let mut bytes = Vec::new();
    loop {
        if token.is_cancelled() {
            return Err(OpenError::Cancelled);
        }
        let read = (&mut file).take(CHUNK).read_to_end(&mut bytes);
        if read.map_err(OpenError::Io)? == 0 {
            return Ok(bytes);
        }
    }
}

fn planned(
    store: &Store,
    bytes: Vec<u8>,
    package: Package,
    again: bool,
) -> Result<Box<Inspected>, StoreError> {
    let index = store.load()?;
    let plan = store.plan(&index, &package)?;
    let previous = index.get(&package.manifest.id);
    Ok(Box::new(Inspected {
        previous: previous.map(|one| one.manifest.clone()),
        bytes,
        package,
        plan,
        again,
    }))
}

fn install(store: &Store, inspected: Inspected, naygo_opens: &NaygoOpens) -> ExtensionOutcome {
    let Inspected {
        bytes,
        package,
        plan,
        ..
    } = inspected;
    let error = match store.install(&bytes, &package, &plan, &**naygo_opens) {
        Ok(index) => return ExtensionOutcome::Changed(index),
        // Lo que se aceptó ya no es lo que pasaría: se vuelve a preguntar.
        Err(StoreError::Stale) => match planned(store, bytes, package, true) {
            Ok(inspected) => return ExtensionOutcome::Inspected(inspected),
            Err(error) => error,
        },
        Err(error) => error,
    };
    crate::logging::log_line(&format!("[extensión] no se pudo instalar: {error:?}"));
    ExtensionOutcome::Refused(Action::Install, Refusal::Store(error))
}

#[cfg(test)]
#[path = "extensions_io_tests.rs"]
mod tests;
