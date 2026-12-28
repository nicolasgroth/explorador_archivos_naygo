// Naygo — trabajos de las extensiones: leer, instalar y cambiar, de a uno y fuera del hilo de UI.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Un solo hilo hace todos los cambios y entrega el índice de cada uno en el mismo orden, para que la
//! interfaz nunca se quede con uno viejo. Los paquetes se leen en otros: una red caída no puede detener
//! los cambios. Cada pedido lleva un número y recibe una sola respuesta con el mismo.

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
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError},
        Arc,
    },
    time::{Duration, Instant},
};

const QUEUE: usize = 16;
/// Lo más que se pide en una lectura.
const CHUNK: usize = 256 * 1024;
/// Cada cuánto se consulta si cancelaron.
const POLL: Duration = Duration::from_millis(20);
/// Lo que se insiste en abrir el archivo elegido.
const OPEN_WAIT: Duration = Duration::from_secs(5);
/// Lo que se espera a que llegue más del archivo, aunque sea un byte.
const READ_STALL: Duration = Duration::from_secs(10);
/// Lecturas a la vez, contando las que quedaron trabadas: el sistema puede tardar minutos en soltarlas.
const READERS: usize = 2;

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
    /// Borra los paquetes de las que se perdieron al dañarse el índice.
    ForgetLost,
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
pub(crate) type OpenPackage =
    fn(&Path, &CancellationToken) -> Result<Box<dyn Read + Send>, OpenError>;

struct Reply {
    id: u64,
    /// Si la persona lo cancela, la respuesta ya no se entrega.
    token: Option<CancellationToken>,
    /// `None` si no hay nada que contar: un uso que no se anotó, o una lectura cancelada.
    outcome: Option<ExtensionOutcome>,
}

pub(crate) struct ExtensionIo {
    jobs: SyncSender<(u64, ExtensionJob)>,
    done: Receiver<Reply>,
    /// Aparte de `done`: ese canal se cierra cuando el hilo de los cambios se cae.
    read: (Sender<Reply>, Receiver<Reply>),
    store: Arc<Store>,
    waker: Waker,
    open: OpenPackage,
    /// Cada lectura en curso guarda una copia.
    readers: Arc<()>,
    next: u64,
    pending: usize,
    /// De los pendientes, los que pidió la persona.
    asked: Vec<(u64, Action)>,
    stopped: bool,
}

impl ExtensionJob {
    /// La acción que pidió la persona; `None` si es de Naygo.
    pub(crate) fn action(&self) -> Option<Action> {
        match self {
            Self::Load => Some(Action::Load),
            Self::Inspect(..) | Self::Install(..) => Some(Action::Install),
            Self::Uninstall(..) => Some(Action::Uninstall),
            Self::SetEnabled(..) | Self::SetViewer(..) | Self::ForgetLost => Some(Action::Change),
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

/// Entrega la respuesta de una lectura al soltarse, también si la lectura se cayó o no pudo partir.
struct ReadReply {
    reply: Option<Reply>,
    tx: Sender<Reply>,
    waker: Waker,
}

impl Drop for ReadReply {
    fn drop(&mut self) {
        if let Some(reply) = self.reply.take() {
            // Si nadie la espera, no importa.
            let _ = self.tx.send(reply);
            (self.waker)();
        }
    }
}

impl ExtensionIo {
    /// `remove_profile` se llama al desinstalar la última extensión.
    pub(crate) fn new(
        store: Arc<Store>,
        waker: Waker,
        remove_profile: RemoveProfile,
        open: OpenPackage,
    ) -> io::Result<Self> {
        let (jobs, queue) = mpsc::sync_channel::<(u64, ExtensionJob)>(QUEUE);
        // Sin tope: el hilo nunca espera a la interfaz, y cada respuesta viene de un trabajo ya acotado.
        let (tx, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("naygo-extensions".into())
            .spawn({
                let (store, waker) = (store.clone(), waker.clone());
                move || {
                    // Se suelta después de `tx`: al despertar, la interfaz ya ve el canal cerrado.
                    let _wake = WakeOnExit(waker.clone());
                    let tx = tx;
                    for (id, job) in queue {
                        let reply = Reply {
                            id,
                            token: None,
                            outcome: run(&store, job, remove_profile),
                        };
                        if tx.send(reply).is_err() {
                            break;
                        }
                        waker();
                    }
                }
            })?;
        Ok(Self {
            jobs,
            done,
            read: mpsc::channel(),
            store,
            waker,
            open,
            readers: Arc::default(),
            next: 0,
            pending: 0,
            asked: Vec::new(),
            stopped: false,
        })
    }

    /// No espera. Entrega el número del pedido, o `None` si no entró: si era de la persona, hay que
    /// decírselo.
    #[must_use]
    pub(crate) fn submit(&mut self, job: ExtensionJob) -> Option<u64> {
        let (id, action) = (self.next, job.action());
        let sent = match job {
            ExtensionJob::Inspect(path, token) => self.start_reading(id, path, token),
            job => self.jobs.try_send((id, job)).is_ok(),
        };
        if !sent {
            crate::logging::log_line(
                "[extensión] se descartó un pedido: no hay lugar o hilo caído",
            );
            return None;
        }
        self.next += 1;
        self.pending += 1;
        self.asked.extend(action.map(|action| (id, action)));
        Some(id)
    }

    fn start_reading(&self, id: u64, path: PathBuf, token: CancellationToken) -> bool {
        if Arc::strong_count(&self.readers) > READERS {
            return false;
        }
        let place = self.readers.clone();
        let mut answer = ReadReply {
            reply: Some(Reply {
                id,
                token: Some(token.clone()),
                outcome: Some(ExtensionOutcome::Refused(Action::Install, Refusal::Busy)),
            }),
            tx: self.read.0.clone(),
            waker: self.waker.clone(),
        };
        let (store, open) = (self.store.clone(), self.open);
        let started = std::thread::Builder::new()
            .name("naygo-extension-package".into())
            .spawn(move || {
                let outcome = inspect(&store, &path, &token, open, place);
                if let Some(reply) = &mut answer.reply {
                    reply.outcome = outcome;
                }
            });
        if let Err(error) = started {
            // `answer` ya respondió al soltarse.
            crate::logging::log_line(&format!("[extensión] sin hilo de lectura: {error}"));
        }
        true
    }

    #[cfg(test)]
    pub(crate) fn pending(&self) -> usize {
        self.pending
    }

    /// Queda algún trabajo que `poll` todavía no entrega.
    pub(crate) fn has_pending(&self) -> bool {
        self.pending > 0
    }

    /// El índice más nuevo que haya llegado, y cada pedido de la persona que terminó, con lo que haya que
    /// contarle. Si el hilo de los cambios se cayó, todo lo pendiente termina y ya no sirve: `is_stopped`.
    pub(crate) fn poll(&mut self) -> (Option<Index>, Vec<(u64, Option<ExtensionOutcome>)>) {
        let mut newest = None;
        let mut finished = Vec::new();
        loop {
            let reply = match self.read.1.try_recv() {
                Ok(reply) => Ok(reply),
                Err(_) => self.done.try_recv(),
            };
            match reply {
                Ok(reply) => {
                    self.pending -= 1;
                    let cancelled = reply.token.is_some_and(|token| token.is_cancelled());
                    let outcome = match reply.outcome.filter(|_| !cancelled) {
                        Some(ExtensionOutcome::Changed(index)) => {
                            newest = Some(index);
                            None
                        }
                        outcome => outcome,
                    };
                    let asked = self.asked.iter().position(|(id, _)| *id == reply.id);
                    if let Some(at) = asked {
                        self.asked.remove(at);
                        finished.push((reply.id, outcome));
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // Basta decirlo una vez, por lo último que pidió.
                    let last = self.asked.len().saturating_sub(1);
                    for (at, (id, action)) in self.asked.drain(..).enumerate() {
                        let refused = ExtensionOutcome::Refused(action, Refusal::Busy);
                        finished.push((id, (at == last).then_some(refused)));
                    }
                    self.stopped = true;
                    self.pending = 0;
                    break;
                }
            }
        }
        (newest, finished)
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
        // `submit` lo manda a otro hilo.
        ExtensionJob::Inspect(..) => return None,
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
        ExtensionJob::ForgetLost => store.forget_lost(),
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
fn inspect(
    store: &Store,
    path: &Path,
    token: &CancellationToken,
    open: OpenPackage,
    place: Arc<()>,
) -> Option<ExtensionOutcome> {
    let refused = |refusal: Refusal| {
        // Sin la ruta: puede traer el nombre de la persona.
        crate::logging::log_line(&format!("[extensión] paquete rechazado: {refusal:?}"));
        Some(ExtensionOutcome::Refused(Action::Install, refusal))
    };
    let bytes = match open(path, token).and_then(|file| read_all(file, token, place, READ_STALL)) {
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
pub(crate) fn open_in_turn(
    path: &Path,
    token: &CancellationToken,
) -> Result<Box<dyn Read + Send>, OpenError> {
    let started = Instant::now();
    loop {
        match open_file(path, token) {
            Err(OpenError::Timeout) if started.elapsed() < OPEN_WAIT => {
                std::thread::sleep(POLL);
            }
            result => return result.map(|(file, _)| Box::new(file) as _),
        }
    }
}

/// Hasta un byte más que el máximo de un paquete: `package::read` rechaza el que se pase. Lee en otro hilo,
/// porque una lectura trabada no se puede interrumpir; ese hilo conserva `place` hasta que termine.
fn read_all(
    file: Box<dyn Read + Send>,
    token: &CancellationToken,
    place: Arc<()>,
    stall: Duration,
) -> Result<Vec<u8>, OpenError> {
    // Un trozo vacío es el final. Si ya nadie recibe, el hilo termina.
    let (tx, chunks) = mpsc::sync_channel::<io::Result<Vec<u8>>>(1);
    std::thread::Builder::new()
        .name("naygo-extension-read".into())
        .spawn(move || {
            let _place = place;
            let mut file = file.take(PACKED_MAX as u64 + 1);
            let mut buffer = vec![0; CHUNK];
            loop {
                // Lo que entregue cada lectura se avisa enseguida: así, una red lenta que avanza no parece trabada.
                let read = match file.read(&mut buffer) {
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    read => read,
                };
                let last = !matches!(read, Ok(size) if size > 0);
                if tx.send(read.map(|size| buffer[..size].to_vec())).is_err() || last {
                    break;
                }
            }
        })
        .map_err(OpenError::Io)?;
    let mut bytes = Vec::new();
    let mut progress = Instant::now();
    loop {
        if token.is_cancelled() {
            return Err(OpenError::Cancelled);
        }
        match chunks.recv_timeout(POLL) {
            Ok(chunk) => {
                let chunk = chunk.map_err(OpenError::Io)?;
                if chunk.is_empty() {
                    return Ok(bytes);
                }
                bytes.extend(chunk);
                progress = Instant::now();
            }
            Err(RecvTimeoutError::Timeout) if progress.elapsed() < stall => {}
            Err(RecvTimeoutError::Timeout) => return Err(OpenError::Timeout),
            Err(RecvTimeoutError::Disconnected) => {
                return Err(OpenError::Io(io::Error::other("la lectura se cayó")))
            }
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
pub(crate) mod tests;
