// Naygo — pruebas de los trabajos de las extensiones: orden, respuestas y qué bytes se instalan.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use crate::preview::extension_tests::{install as put, package as bytes, ID};
use naygo_core::extensions::store::Change;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Condvar, Mutex,
};
use tempfile::TempDir;

const SEED: [u8; 32] = [7; 32];

/// Un archivo que no entrega nada hasta que se abre la compuerta, como uno de una red caída.
pub(crate) struct Gate(Mutex<bool>, Condvar);

impl Gate {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(false), Condvar::new())
    }

    pub(crate) fn release(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }

    pub(crate) fn stuck(&'static self) -> Result<Box<dyn Read + Send>, OpenError> {
        Ok(Box::new(Stuck(self)))
    }
}

struct Stuck(&'static Gate);

impl Read for Stuck {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        let held = self.0 .0.lock().unwrap();
        drop(self.0 .1.wait_while(held, |released| !*released).unwrap());
        Ok(0)
    }
}

struct Setup {
    dir: TempDir,
    store: Arc<Store>,
    io: ExtensionIo,
}

impl Setup {
    fn new(remove_profile: RemoveProfile) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::new(&dir.path().join("config")));
        let io =
            ExtensionIo::new(store.clone(), Arc::new(|| {}), remove_profile, open_in_turn).unwrap();
        Self { dir, store, io }
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn submit(&mut self, job: ExtensionJob) {
        assert!(self.io.submit(job).is_some());
    }

    fn inspect(&mut self, path: PathBuf) {
        self.submit(ExtensionJob::Inspect(path, CancellationToken::new()));
    }

    /// Todo lo que llega hasta que no queda nada pendiente.
    fn settle(&mut self) -> (Option<Index>, Vec<ExtensionOutcome>) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let (mut newest, mut answers) = (None, Vec::new());
        while self.io.has_pending() {
            assert!(Instant::now() < deadline);
            let (index, more) = self.io.poll();
            newest = index.or(newest);
            answers.extend(more.into_iter().filter_map(|(_, outcome)| outcome));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(self.io.asked.is_empty());
        (newest, answers)
    }

    fn inspected(&mut self, bytes: &[u8]) -> Box<Inspected> {
        let path = self.file("a.naygoext", bytes);
        self.inspect(path);
        let (_, answers) = self.settle();
        let [ExtensionOutcome::Inspected(inspected)] =
            <[_; 1]>::try_from(answers).ok().expect("una respuesta")
        else {
            panic!("se esperaba la ficha");
        };
        inspected
    }
}

fn nothing() -> io::Result<()> {
    Ok(())
}

fn naygo_opens() -> NaygoOpens {
    Arc::new(|ext| ext == "stl")
}

#[test]
fn answers_survive_among_newer_indexes() {
    let mut setup = Setup::new(nothing);
    put(&setup.store, SEED, "1.0.0", &["obj"]);
    let bad = setup.file("mala.naygoext", b"no es un paquete");
    let good = setup.file("buena.naygoext", &bytes(ID, SEED, "1.1.0", &["obj"]));
    setup.submit(ExtensionJob::SetEnabled(ID.into(), false));
    setup.inspect(bad);
    setup.submit(ExtensionJob::SetEnabled(ID.into(), true));
    setup.inspect(good);
    setup.submit(ExtensionJob::Load);
    let (index, answers) = setup.settle();
    assert_eq!(index, Some(setup.store.load().unwrap()));
    // Cada una se lee en su hilo: pueden llegar en cualquier orden.
    assert_eq!(answers.len(), 2);
    let refused = |one: &ExtensionOutcome| {
        matches!(
            one,
            ExtensionOutcome::Refused(Action::Install, Refusal::Package(_))
        )
    };
    assert!(answers.iter().any(refused));
    let good = answers.iter().find_map(|one| match one {
        ExtensionOutcome::Inspected(good) => Some(good),
        _ => None,
    });
    let good = good.expect("falta la ficha");
    assert!(matches!(good.plan.change, Change::Update { .. }));
    assert_eq!(good.previous.as_ref().unwrap().version.to_string(), "1.0.0");
}

#[test]
fn installs_the_inspected_bytes_even_if_the_file_changed() {
    let mut setup = Setup::new(nothing);
    let original = bytes(ID, SEED, "1.0.0", &["obj"]);
    let inspected = setup.inspected(&original);
    setup.file("a.naygoext", &bytes(ID, SEED, "6.6.6", &["obj"]));
    setup.submit(ExtensionJob::Install(inspected, naygo_opens()));
    let (index, answers) = setup.settle();
    assert!(answers.is_empty());
    let installed = &index.unwrap().extensions[0];
    let saved = setup.dir.path().join("config/extensions");
    assert_eq!(
        std::fs::read(saved.join(&installed.file)).unwrap(),
        original
    );
}

#[test]
fn an_outdated_sheet_is_shown_again_instead_of_installing() {
    let mut setup = Setup::new(nothing);
    put(&setup.store, SEED, "1.0.0", &["obj"]);
    let inspected = setup.inspected(&bytes(ID, SEED, "1.1.0", &["obj"]));
    let newer = put(&setup.store, SEED, "1.2.0", &["obj"]);
    setup.submit(ExtensionJob::Install(inspected, naygo_opens()));
    let (index, answers) = setup.settle();
    let [ExtensionOutcome::Inspected(again)] = &answers[..] else {
        panic!("se esperaba la ficha de nuevo");
    };
    assert!(again.again && matches!(again.plan.change, Change::Downgrade { .. }));
    assert_eq!(again.previous.as_ref(), Some(&newer.extensions[0].manifest));
    assert_eq!((index, setup.store.load().unwrap()), (None, newer));
}

#[test]
fn the_profile_is_removed_only_with_the_last_extension() {
    static REMOVED: AtomicUsize = AtomicUsize::new(0);
    fn failing() -> io::Result<()> {
        REMOVED.fetch_add(1, Ordering::SeqCst);
        Err(io::Error::other("en uso"))
    }
    let mut setup = Setup::new(failing);
    put(&setup.store, SEED, "1.0.0", &["obj"]);
    let other = setup.inspected(&bytes("cl.segunda.visor", SEED, "1.0.0", &["ply"]));
    setup.submit(ExtensionJob::Install(other, naygo_opens()));
    setup.submit(ExtensionJob::Uninstall(ID.into(), naygo_opens()));
    setup.settle();
    assert_eq!(REMOVED.load(Ordering::SeqCst), 0);
    let last = ExtensionJob::Uninstall("cl.segunda.visor".into(), naygo_opens());
    setup.submit(last);
    let (index, answers) = setup.settle();
    assert_eq!(REMOVED.load(Ordering::SeqCst), 1);
    // Que falle no cambia lo que ve la persona.
    assert!(index.unwrap().extensions.is_empty() && answers.is_empty());
}

#[test]
fn a_cancelled_inspection_answers_nothing() {
    let mut setup = Setup::new(nothing);
    let path = setup.file("a.naygoext", &bytes(ID, SEED, "1.0.0", &["obj"]));
    let token = CancellationToken::new();
    setup.submit(ExtensionJob::Inspect(path, token.clone()));
    // Aunque el hilo ya haya terminado, la respuesta sigue sin entregarse.
    std::thread::sleep(Duration::from_millis(50));
    token.cancel();
    let (index, answers) = setup.settle();
    assert!(index.is_none() && answers.is_empty());
}

#[test]
fn unreadable_and_oversized_files_are_refused() {
    let mut setup = Setup::new(nothing);
    let missing = setup.dir.path().join("no-existe.naygoext");
    let folder = setup.dir.path().to_path_buf();
    let huge = setup.file("enorme.naygoext", &vec![0; PACKED_MAX + 10]);
    let mut answers = Vec::new();
    for path in [missing, folder, huge] {
        setup.inspect(path);
        answers.extend(setup.settle().1);
    }
    let refusals: Vec<_> = answers
        .iter()
        .map(|answer| match answer {
            ExtensionOutcome::Refused(Action::Install, refusal) => format!("{refusal:?}"),
            _ => panic!("se esperaba un rechazo"),
        })
        .collect();
    assert_eq!(refusals, ["Unreadable", "Unreadable", "Package(TooBig)"]);
}

#[test]
fn a_full_queue_is_reported() {
    let mut setup = Setup::new(nothing);
    let store = setup.store.clone();
    let (locked, is_locked) = mpsc::channel();
    let (release, wait) = mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        store.update(|_| {
            locked.send(()).unwrap();
            wait.recv().unwrap();
        })
    });
    is_locked.recv().unwrap();
    let sent = (0..QUEUE + 2)
        .filter(|_| setup.io.submit(ExtensionJob::Load).is_some())
        .count();
    assert!((QUEUE..QUEUE + 2).contains(&sent), "{sent}");
    release.send(()).unwrap();
    holder.join().unwrap().unwrap();
    setup.settle();
    assert!(
        setup.io.submit(ExtensionJob::Load).is_some(),
        "vuelve a haber lugar"
    );
    setup.settle();
}

#[test]
fn a_crashed_worker_answers_what_was_asked() {
    let mut setup = Setup::new(|| panic!("caída de prueba"));
    put(&setup.store, SEED, "1.0.0", &["obj"]);
    setup.submit(ExtensionJob::Uninstall(ID.into(), naygo_opens()));
    let (_, answers) = setup.settle();
    let [ExtensionOutcome::Refused(Action::Uninstall, Refusal::Busy)] = &answers[..] else {
        panic!("la persona tiene que saber que falló");
    };
    assert!(setup.io.is_stopped());
    assert!(setup.io.submit(ExtensionJob::Load).is_none());
}

/// Los lugares para abrir archivos son pocos y se comparten con la Vista previa: que estén ocupados un
/// momento no es motivo para rechazar lo que pidió la persona.
#[test]
fn reading_waits_for_its_turn() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.naygoext");
    std::fs::write(&path, b"abc").unwrap();
    let start = std::sync::Barrier::new(32);
    std::thread::scope(|scope| {
        let read = || {
            start.wait();
            let token = CancellationToken::new();
            read_all(
                open_in_turn(&path, &token)?,
                &token,
                Arc::default(),
                READ_STALL,
            )
        };
        let all: Vec<_> = (0..32).map(|_| scope.spawn(read)).collect();
        for one in all {
            assert_eq!(one.join().unwrap().unwrap(), b"abc");
        }
    });
}

#[test]
fn a_stuck_read_does_not_hold_the_other_jobs() {
    static GATE: Gate = Gate::new();
    let mut setup = Setup::new(nothing);
    put(&setup.store, SEED, "1.0.0", &["obj"]);
    let store = setup.store.clone();
    setup.io = ExtensionIo::new(store, Arc::new(|| {}), nothing, |_, _| GATE.stuck()).unwrap();
    setup.inspect("a.naygoext".into());
    setup.submit(ExtensionJob::SetEnabled(ID.into(), false));
    let started = Instant::now();
    let mut index = None;
    while index.is_none() && started.elapsed() < Duration::from_secs(3) {
        index = setup.io.poll().0;
        std::thread::sleep(Duration::from_millis(1));
    }
    GATE.release();
    setup.settle();
    assert!(
        !index
            .expect("el interruptor espera a la lectura")
            .extensions[0]
            .enabled
    );
}

#[test]
fn stuck_reads_can_be_cancelled_and_do_not_pile_up() {
    static GATE: Gate = Gate::new();
    let mut setup = Setup::new(nothing);
    let store = setup.store.clone();
    setup.io = ExtensionIo::new(store, Arc::new(|| {}), nothing, |_, _| GATE.stuck()).unwrap();
    let inspect = |io: &mut ExtensionIo| {
        let token = CancellationToken::new();
        let sent = io.submit(ExtensionJob::Inspect("a.naygoext".into(), token.clone()));
        token.cancel();
        sent.is_some()
    };
    for _ in 0..READERS {
        assert!(inspect(&mut setup.io));
        // La cancelada responde aunque su lectura siga trabada.
        assert!(setup.settle().1.is_empty());
    }
    assert!(!inspect(&mut setup.io), "no se acumulan");
    assert!(!setup.io.has_pending());
    GATE.release();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !inspect(&mut setup.io) {
        assert!(Instant::now() < deadline, "no volvió a haber lugar");
        std::thread::sleep(Duration::from_millis(1));
    }
    setup.settle();
}

#[test]
fn a_read_that_stops_advancing_gives_up() {
    static GATE: Gate = Gate::new();
    let file = GATE.stuck().unwrap();
    let place = Arc::new(());
    let read = read_all(
        file,
        &CancellationToken::new(),
        place.clone(),
        Duration::from_millis(60),
    );
    assert!(matches!(read, Err(OpenError::Timeout)));
    assert_eq!(Arc::strong_count(&place), 2, "su hilo sigue ocupando lugar");
    GATE.release();
}

/// Una red lenta entrega de a poco, y el sistema puede interrumpir una lectura.
struct Slow(Vec<u8>, bool);

impl Read for Slow {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.1 = !self.1;
        if self.1 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        std::thread::sleep(Duration::from_millis(100));
        let size = 3.min(self.0.len()).min(out.len());
        out[..size].copy_from_slice(&self.0[..size]);
        self.0.drain(..size);
        Ok(size)
    }
}

#[test]
fn a_slow_read_that_advances_is_not_rejected() {
    let content: Vec<u8> = (0..40).collect();
    let stall = Duration::from_millis(700);
    let started = Instant::now();
    let read = read_all(
        Box::new(Slow(content.clone(), false)),
        &CancellationToken::new(),
        Arc::default(),
        stall,
    );
    assert_eq!(read.unwrap(), content);
    assert!(started.elapsed() > stall, "tardó más que el plazo");
}

#[test]
fn a_read_that_crashes_is_answered() {
    let mut setup = Setup::new(nothing);
    let store = setup.store.clone();
    let open: OpenPackage = |_, _| panic!("caída de prueba");
    setup.io = ExtensionIo::new(store, Arc::new(|| {}), nothing, open).unwrap();
    setup.inspect("a.naygoext".into());
    let (_, answers) = setup.settle();
    let [ExtensionOutcome::Refused(Action::Install, Refusal::Busy)] = &answers[..] else {
        panic!("la persona tiene que saber que falló");
    };
    // Los cambios siguen funcionando.
    setup.submit(ExtensionJob::Load);
    assert!(setup.settle().0.is_some());
}
