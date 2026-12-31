// Naygo — ejecutor de acciones Shell fuera del hilo de UI.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! ShellExecute y compañía pueden bloquearse segundos o minutos (handler lento, unidad de red
//! caída), así que el hilo de UI solo encola una orden y vuelve. Hay dos carriles, disco local y
//! red, cada uno con un hilo worker que ejecuta sus órdenes de a una (con COM en STA, ver
//! `naygo_platform::open::shell_job_runner`): una unidad de red caída no detiene lo local.
//!
//! Si la orden en curso de un carril lleva más de `STALL_LIMIT`, lo que espera detrás se descarta
//! con un aviso. Sin eso, al volver la red se abrirían de golpe archivos pedidos hace minutos.

use naygo_platform::dir_watch::Waker;
use naygo_platform::open::{ShellError, ShellJob};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Cuánto puede tardar la orden en curso, y cuánto puede esperar una detrás, antes de descartarla.
const STALL_LIMIT: Duration = Duration::from_secs(10);

/// Por qué no se completó una orden.
#[derive(Debug)]
pub enum ShellFailure {
    Shell(ShellError),
    /// No llegó a empezar: la orden anterior sigue sin responder.
    Stalled(PathBuf),
}

/// Resultado de una orden. `report == false` significa que el error no se muestra al usuario
/// (comportamiento previo de los botones que ignoraban el resultado).
pub struct ShellOutcome {
    pub report: bool,
    pub result: Result<(), ShellFailure>,
}

struct Waiting {
    job: ShellJob,
    report: bool,
    since: Instant,
}

/// La orden que el worker tiene entre manos.
struct Running {
    since: Instant,
    /// Espera una respuesta de la persona (elegir programa, permiso de administrador), así que
    /// tardar no significa que algo esté colgado.
    interactive: bool,
}

#[derive(Default)]
struct LaneState {
    waiting: VecDeque<Waiting>,
    running: Option<Running>,
    /// Hay un hilo vigilando que lo encolado no espere de más.
    watched: bool,
    closed: bool,
}

struct Lane {
    state: Mutex<LaneState>,
    changed: Condvar,
    results: Sender<ShellOutcome>,
    waker: Arc<Mutex<Option<Waker>>>,
    stall_limit: Duration,
}

impl Lane {
    fn lock(&self) -> MutexGuard<'_, LaneState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn finish(&self, outcome: ShellOutcome) {
        let _ = self.results.send(outcome);
        let waker = self.waker.lock().ok().and_then(|waker| waker.clone());
        if let Some(waker) = waker {
            waker();
        }
    }

    /// Bucle del worker: toma la siguiente orden, la ejecuta y entrega el resultado.
    fn run(&self, mut runner: impl FnMut(ShellJob) -> Result<(), ShellError>) {
        loop {
            let next = {
                let mut state = self.lock();
                loop {
                    if state.closed {
                        return;
                    }
                    if let Some(next) = state.waiting.pop_front() {
                        state.running = Some(Running {
                            since: Instant::now(),
                            interactive: matches!(
                                next.job,
                                ShellJob::OpenWith(_) | ShellJob::RunAsAdministrator(_)
                            ),
                        });
                        break next;
                    }
                    state = self
                        .changed
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| runner(next.job)))
                    .unwrap_or_else(|_| Err(ShellError::Failed("Shell worker failed".into())));
            self.lock().running = None;
            self.changed.notify_all();
            self.finish(ShellOutcome {
                report: next.report,
                result: result.map_err(ShellFailure::Shell),
            });
        }
    }

    /// Bucle del vigilante: vive solo mientras quede algo encolado.
    fn watch(&self) {
        let mut state = self.lock();
        loop {
            let Some(oldest) = state.waiting.front().map(|waiting| waiting.since) else {
                state.watched = false;
                return;
            };
            if state.closed {
                return;
            }
            let expires = state
                .running
                .as_ref()
                .filter(|running| !running.interactive)
                .map(|running| running.since.max(oldest) + self.stall_limit);
            let now = Instant::now();
            if expires.is_some_and(|expires| expires <= now) {
                if let Some(dropped) = state.waiting.pop_front() {
                    drop(state);
                    self.finish(ShellOutcome {
                        report: dropped.report,
                        result: Err(ShellFailure::Stalled(job_path(&dropped.job).to_path_buf())),
                    });
                    state = self.lock();
                }
                continue;
            }
            let wait = expires.map_or(self.stall_limit, |expires| expires - now);
            state = self
                .changed
                .wait_timeout(state, wait)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

pub struct ShellExecutor {
    local: Arc<Lane>,
    remote: Arc<Lane>,
    rx: Receiver<ShellOutcome>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl ShellExecutor {
    /// Arranca los dos workers. `make_runner` se invoca DENTRO de cada hilo (ahí se inicializa
    /// COM) y devuelve la función que ejecuta cada orden; inyectable para tests sin Win32.
    pub fn spawn<M, R>(make_runner: M) -> Self
    where
        M: Fn() -> R + Send + Sync + 'static,
        R: FnMut(ShellJob) -> Result<(), ShellError> + 'static,
    {
        Self::spawn_with_limit(make_runner, STALL_LIMIT)
    }

    fn spawn_with_limit<M, R>(make_runner: M, stall_limit: Duration) -> Self
    where
        M: Fn() -> R + Send + Sync + 'static,
        R: FnMut(ShellJob) -> Result<(), ShellError> + 'static,
    {
        let (results, rx) = mpsc::channel::<ShellOutcome>();
        let waker: Arc<Mutex<Option<Waker>>> = Arc::new(Mutex::new(None));
        let make_runner = Arc::new(make_runner);
        let lane = |name: &str| {
            let lane = Arc::new(Lane {
                state: Mutex::default(),
                changed: Condvar::new(),
                results: results.clone(),
                waker: waker.clone(),
                stall_limit,
            });
            let worker = lane.clone();
            let make_runner = make_runner.clone();
            let started = std::thread::Builder::new()
                .name(name.into())
                .spawn(move || worker.run(make_runner()));
            if let Err(error) = started {
                crate::logging::log_line(&format!("no se pudo crear el hilo Shell: {error}"));
                lane.lock().closed = true;
            }
            lane
        };
        Self {
            local: lane("naygo-shell"),
            remote: lane("naygo-shell-net"),
            rx,
            waker,
        }
    }

    /// Ejecutor real de producción.
    pub fn spawn_system() -> Self {
        Self::spawn(naygo_platform::open::shell_job_runner)
    }

    pub fn set_waker(&self, waker: Waker) {
        if let Ok(mut slot) = self.waker.lock() {
            *slot = Some(waker);
        }
    }

    /// Encola la orden y retorna de inmediato (nunca bloquea). `remote` elige el carril.
    /// Una orden igual a otra ya encolada (sin empezar) se descarta.
    pub fn submit(&self, job: ShellJob, report: bool, remote: bool) -> Result<(), ShellFailure> {
        let lane = if remote { &self.remote } else { &self.local };
        let mut state = lane.lock();
        if state.closed {
            return Err(ShellFailure::Shell(ShellError::Failed(
                "Shell worker disconnected".into(),
            )));
        }
        if state.waiting.iter().any(|waiting| waiting.job == job) {
            return Ok(());
        }
        state.waiting.push_back(Waiting {
            job,
            report,
            since: Instant::now(),
        });
        // Con el worker libre y nada delante no hay nada que vigilar.
        let queued_behind = state.running.is_some() || state.waiting.len() > 1;
        if queued_behind && !state.watched {
            let watcher = lane.clone();
            state.watched = std::thread::Builder::new()
                .name("naygo-shell-watch".into())
                .spawn(move || watcher.watch())
                .is_ok();
        }
        drop(state);
        lane.changed.notify_all();
        Ok(())
    }

    /// Recoge, sin bloquear, los resultados ya disponibles.
    pub fn drain(&self) -> Vec<ShellOutcome> {
        self.rx.try_iter().collect()
    }
}

impl Drop for ShellExecutor {
    /// Los hilos libres terminan; uno bloqueado en Windows termina cuando vuelva.
    fn drop(&mut self) {
        for lane in [&self.local, &self.remote] {
            lane.lock().closed = true;
            lane.changed.notify_all();
        }
    }
}

/// Ruta sobre la que actúa la orden.
pub fn job_path(job: &ShellJob) -> &Path {
    match job {
        ShellJob::Open(path)
        | ShellJob::OpenWith(path)
        | ShellJob::RunAsAdministrator(path)
        | ShellJob::Folder { dir: path, .. } => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_opener_does_not_block_submit_and_result_arrives_later() {
        let exec = ShellExecutor::spawn(|| {
            |_job: ShellJob| {
                std::thread::sleep(Duration::from_millis(400));
                Err(ShellError::Failed("lento".into()))
            }
        });
        let woke = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let woke2 = woke.clone();
        exec.set_waker(Arc::new(move || {
            woke2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        let start = Instant::now();
        exec.submit(ShellJob::Open(PathBuf::from("x.txt")), true, false)
            .unwrap();
        assert!(start.elapsed() < Duration::from_millis(50));
        assert!(exec.drain().is_empty());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let got = exec.drain();
            if let Some(outcome) = got.first() {
                assert!(outcome.report);
                assert_eq!(failure(outcome), "lento");
                break;
            }
            assert!(Instant::now() < deadline, "el resultado nunca llegó");
            std::thread::sleep(Duration::from_millis(10));
        }
        // El worker envía el resultado antes de llamar al waker: esperar el despertar.
        let deadline = Instant::now() + Duration::from_secs(5);
        while woke.load(std::sync::atomic::Ordering::SeqCst) < 1 {
            assert!(Instant::now() < deadline, "el waker nunca se llamó");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn panicking_opener_is_reported_as_error() {
        let exec =
            ShellExecutor::spawn(|| |_job: ShellJob| -> Result<(), ShellError> { panic!("x") });
        exec.submit(ShellJob::Open(PathBuf::from("x")), false, false)
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(outcome) = exec.drain().pop() {
                assert!(!outcome.report);
                assert!(outcome.result.is_err());
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn failure(outcome: &ShellOutcome) -> String {
        match outcome.result.as_ref().unwrap_err() {
            ShellFailure::Shell(error) => error.to_string(),
            ShellFailure::Stalled(path) => format!("sin empezar: {}", path.display()),
        }
    }

    fn collect(exec: &ShellExecutor, count: usize) -> Vec<ShellOutcome> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut all = Vec::new();
        while all.len() < count {
            all.extend(exec.drain());
            assert!(Instant::now() < deadline, "faltan resultados");
            std::thread::sleep(Duration::from_millis(10));
        }
        all
    }

    fn failing_with_path() -> impl Fn() -> Box<dyn FnMut(ShellJob) -> Result<(), ShellError>> {
        || {
            Box::new(|job: ShellJob| {
                std::thread::sleep(Duration::from_millis(200));
                match job {
                    ShellJob::Open(p) => Err(ShellError::Failed(p.display().to_string())),
                    _ => Ok(()),
                }
            })
        }
    }

    #[test]
    fn two_distinct_failures_both_arrive_in_order() {
        let exec = ShellExecutor::spawn(failing_with_path());
        exec.submit(ShellJob::Open(PathBuf::from("uno.txt")), true, false)
            .unwrap();
        exec.submit(ShellJob::Open(PathBuf::from("dos.txt")), true, false)
            .unwrap();
        let got = collect(&exec, 2);
        assert!(got.iter().all(|o| o.report));
        assert_eq!(failure(&got[0]), "uno.txt");
        assert_eq!(failure(&got[1]), "dos.txt");
    }

    #[test]
    fn identical_queued_job_is_skipped() {
        let exec = ShellExecutor::spawn(failing_with_path());
        // El primero ocupa al worker (200 ms); los repetidos mientras el 2.º espera se omiten.
        exec.submit(ShellJob::Open(PathBuf::from("a.txt")), true, false)
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
        for _ in 0..5 {
            exec.submit(ShellJob::Open(PathBuf::from("b.txt")), true, false)
                .unwrap();
        }
        let got = collect(&exec, 2);
        std::thread::sleep(Duration::from_millis(500));
        assert!(exec.drain().is_empty(), "b.txt se ejecutó más de una vez");
        assert_eq!(failure(&got[0]), "a.txt");
        assert_eq!(failure(&got[1]), "b.txt");
    }

    /// Runner que se cuelga con «colgado» hasta que se suelte el canal y anota lo que ejecuta.
    fn hanging(
        release: Receiver<()>,
        ran: Arc<Mutex<Vec<String>>>,
    ) -> impl Fn() -> Box<dyn FnMut(ShellJob) -> Result<(), ShellError>> {
        let release = Arc::new(Mutex::new(release));
        move || {
            let (release, ran) = (release.clone(), ran.clone());
            Box::new(move |job: ShellJob| {
                let path = job_path(&job).display().to_string();
                if path == "colgado" {
                    let _ = release.lock().unwrap().recv();
                }
                ran.lock().unwrap().push(path);
                Ok(())
            })
        }
    }

    fn open(path: &str) -> ShellJob {
        ShellJob::Open(PathBuf::from(path))
    }

    #[test]
    fn una_unidad_de_red_colgada_no_detiene_lo_local() {
        let (release, held) = mpsc::channel();
        let ran = Arc::new(Mutex::new(Vec::new()));
        let exec = ShellExecutor::spawn(hanging(held, ran.clone()));
        exec.submit(open("colgado"), true, true).unwrap();
        exec.submit(open("local.txt"), true, false).unwrap();
        collect(&exec, 1);
        assert_eq!(*ran.lock().unwrap(), ["local.txt"]);
        release.send(()).unwrap();
        collect(&exec, 1);
    }

    #[test]
    fn lo_que_espera_tras_una_orden_colgada_se_descarta_y_no_se_abre_despues() {
        let (release, held) = mpsc::channel();
        let ran = Arc::new(Mutex::new(Vec::new()));
        let exec =
            ShellExecutor::spawn_with_limit(hanging(held, ran.clone()), Duration::from_millis(150));
        exec.submit(open("colgado"), true, true).unwrap();
        exec.submit(open("a.txt"), true, true).unwrap();
        exec.submit(open("b.txt"), false, true).unwrap();
        // Los avisos llegan sin esperar a que se suelte la orden colgada.
        let got = collect(&exec, 2);
        assert_eq!(failure(&got[0]), "sin empezar: a.txt");
        assert!(got[0].report);
        assert_eq!(failure(&got[1]), "sin empezar: b.txt");
        assert!(!got[1].report);
        release.send(()).unwrap();
        assert!(collect(&exec, 1)[0].result.is_ok());
        // El carril vuelve a servir y lo descartado no se ejecutó.
        exec.submit(open("c.txt"), true, true).unwrap();
        collect(&exec, 1);
        assert_eq!(*ran.lock().unwrap(), ["colgado", "c.txt"]);
    }

    #[test]
    fn una_cola_larga_que_avanza_no_se_descarta() {
        let exec = ShellExecutor::spawn_with_limit(
            || {
                |_job: ShellJob| {
                    std::thread::sleep(Duration::from_millis(60));
                    Ok(())
                }
            },
            Duration::from_millis(400),
        );
        // En total tarda más que el límite, pero ninguna orden por sí sola.
        for number in 0..12 {
            exec.submit(open(&format!("{number}.txt")), true, false)
                .unwrap();
        }
        assert!(collect(&exec, 12).iter().all(|got| got.result.is_ok()));
    }

    #[test]
    fn esperar_la_respuesta_de_la_persona_no_cuenta_como_atasco() {
        let (release, held) = mpsc::channel();
        let ran = Arc::new(Mutex::new(Vec::new()));
        let exec =
            ShellExecutor::spawn_with_limit(hanging(held, ran.clone()), Duration::from_millis(80));
        exec.submit(
            ShellJob::RunAsAdministrator(PathBuf::from("colgado")),
            true,
            false,
        )
        .unwrap();
        exec.submit(open("a.txt"), true, false).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert!(exec.drain().is_empty());
        release.send(()).unwrap();
        assert!(collect(&exec, 2).iter().all(|got| got.result.is_ok()));
        assert_eq!(*ran.lock().unwrap(), ["colgado", "a.txt"]);
    }
}
