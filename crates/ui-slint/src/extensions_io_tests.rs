// Naygo — pruebas de los trabajos de las extensiones: orden, respuestas y qué bytes se instalan.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use crate::preview::extension_tests::{install as put, package as bytes, ID};
use naygo_core::extensions::store::Change;
use std::sync::atomic::{AtomicUsize, Ordering};
use tempfile::TempDir;

const SEED: [u8; 32] = [7; 32];

struct Setup {
    dir: TempDir,
    store: Arc<Store>,
    io: ExtensionIo,
}

impl Setup {
    fn new(remove_profile: RemoveProfile) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::new(&dir.path().join("config")));
        let io = ExtensionIo::new(store.clone(), Arc::new(|| {}), remove_profile).unwrap();
        Self { dir, store, io }
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn submit(&mut self, job: ExtensionJob) {
        assert!(self.io.submit(job));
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
            answers.extend(more);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!self.io.is_asked());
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
    assert!(setup.io.is_asked());
    let (index, answers) = setup.settle();
    assert_eq!(index, Some(setup.store.load().unwrap()));
    let [ExtensionOutcome::Refused(Action::Install, Refusal::Package(_)), ExtensionOutcome::Inspected(good)] =
        &answers[..]
    else {
        panic!("faltan respuestas o llegaron en otro orden");
    };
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
    setup.inspect(missing);
    let folder = setup.dir.path().to_path_buf();
    setup.inspect(folder);
    let huge = setup.file("enorme.naygoext", &vec![0; PACKED_MAX + 10]);
    setup.inspect(huge);
    let (_, answers) = setup.settle();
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
        .filter(|_| setup.io.submit(ExtensionJob::Load))
        .count();
    assert!((QUEUE..QUEUE + 2).contains(&sent), "{sent}");
    release.send(()).unwrap();
    holder.join().unwrap().unwrap();
    setup.settle();
    assert!(setup.io.submit(ExtensionJob::Load), "vuelve a haber lugar");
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
    assert!(!setup.io.submit(ExtensionJob::Load));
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
            read_file(&path, &CancellationToken::new())
        };
        let all: Vec<_> = (0..32).map(|_| scope.spawn(read)).collect();
        for one in all {
            assert_eq!(one.join().unwrap().unwrap(), b"abc");
        }
    });
}
