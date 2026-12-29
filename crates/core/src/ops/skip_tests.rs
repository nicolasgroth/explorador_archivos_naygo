// Naygo — pruebas de «Saltar»: abandonar el archivo en curso y seguir con los demás.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use crate::cancel::CancellationToken;
use std::fs;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;

/// Copiador que se porta como la UI: cuando el motor empieza a copiar `target`, lee el último
/// progreso y pide saltar el archivo que ese progreso anuncia.
struct SkipsWhileCopying {
    target: &'static str,
    rx: Mutex<Receiver<OpMsg>>,
    seen: Mutex<Vec<OpProgress>>,
    token: Mutex<CancellationToken>,
    /// Como un destino en otra unidad: ningún rename funciona, salvo dentro de la misma carpeta.
    other_volume: bool,
}

impl SkipsWhileCopying {
    fn new(target: &'static str, rx: Receiver<OpMsg>) -> Self {
        Self {
            target,
            rx: Mutex::new(rx),
            seen: Mutex::default(),
            token: Mutex::default(),
            other_volume: false,
        }
    }

    fn drain(&self) {
        let mut seen = self.seen.lock().unwrap();
        for message in self.rx.lock().unwrap().try_iter() {
            if let OpMsg::Progress(progress) = message {
                seen.push(progress);
            }
        }
    }

    fn all(&self) -> Vec<OpProgress> {
        self.drain();
        self.seen.lock().unwrap().clone()
    }
}

impl NoReplaceRename for SkipsWhileCopying {
    fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        if self.other_volume && from.parent() != to.parent() {
            return Err(std::io::ErrorKind::CrossesDevices.into());
        }
        NativeNoReplaceRename.rename_noreplace(from, to)
    }

    fn copy_and_publish(
        &self,
        from: &Path,
        to: &Path,
        overwrite: bool,
        durable: bool,
        token: &CancellationToken,
        on_bytes: &mut dyn FnMut(u64),
    ) -> std::io::Result<bool> {
        if from.file_name().is_some_and(|name| name == self.target) {
            self.drain();
            let skip_id = self.seen.lock().unwrap().last().unwrap().skip_id;
            token.request_skip(skip_id);
        }
        NativeNoReplaceRename.copy_and_publish(from, to, overwrite, durable, token, on_bytes)
    }
}

struct Scene {
    _dir: tempfile::TempDir,
    src: PathBuf,
    dest: PathBuf,
}

/// `a.bin` (10 bytes), `b.bin` (200) y `c.bin` (30) dentro de una carpeta, y un destino vacío.
fn scene() -> Scene {
    let dir = tempfile::tempdir().unwrap();
    let (src, dest) = (dir.path().join("src"), dir.path().join("dest"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&dest).unwrap();
    for (name, len) in [("a.bin", 10), ("b.bin", 200), ("c.bin", 30)] {
        fs::write(src.join(name), vec![b'n'; len]).unwrap();
    }
    Scene {
        _dir: dir,
        src,
        dest,
    }
}

impl Scene {
    fn files(&self) -> Vec<PathBuf> {
        ["a.bin", "b.bin", "c.bin"]
            .map(|name| self.src.join(name))
            .to_vec()
    }

    fn dest_names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.dest)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

fn run_skipping(
    req: &OpRequest,
    plan: &OpPlan,
    target: &'static str,
    other_volume: bool,
    decision: Option<ConflictAction>,
    journal: Option<&mut JournalWriter>,
) -> (OpSummary, Vec<OpProgress>) {
    let (tx, rx) = channel();
    let (conflict_tx, conflict_rx) = channel();
    if let Some(action) = decision {
        conflict_tx
            .send(ConflictDecision {
                action,
                apply_all: true,
            })
            .unwrap();
    }
    let mut copier = SkipsWhileCopying::new(target, rx);
    copier.other_volume = other_volume;
    let token = CancellationToken::new();
    let summary = run_plan_with_no_replace_rename(
        plan,
        &req.kind,
        req.conflict,
        &token,
        &tx,
        &conflict_rx,
        journal,
        &copier,
    );
    assert!(!token.is_cancelled(), "saltar no cancela la operación");
    (summary, copier.all())
}

fn skipped_names(summary: &OpSummary) -> Vec<String> {
    summary
        .skipped_by_user()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn copiar_salta_solo_el_archivo_en_curso() {
    let scene = scene();
    let req = transfer(false, scene.files(), scene.dest.clone());
    let plan = plan(&req).unwrap();

    let (summary, progress) = run_skipping(&req, &plan, "b.bin", false, None, None);

    assert_eq!(scene.dest_names(), ["a.bin", "c.bin"], "sin temporales");
    assert_eq!((summary.count_done(), summary.count_failed()), (2, 0));
    assert_eq!(skipped_names(&summary), ["b.bin"]);
    assert_eq!(summary.bytes_done, 40);
    // Cada archivo tiene su propio número, y el saltado sale del total: 40 de 40.
    let mut ids: Vec<_> = progress.iter().map(|p| p.skip_id).collect();
    ids.dedup();
    assert_eq!(ids.len(), 3, "{ids:?}");
    assert!(ids.iter().all(|id| *id != 0));
    assert_eq!(progress[0].bytes_total, 240);
    let last = progress.last().unwrap();
    assert_eq!((last.bytes_done, last.bytes_total), (40, 40));
    assert_eq!(last.files_skipped, 1);
}

#[test]
fn mover_a_otra_unidad_deja_el_saltado_en_su_carpeta() {
    let scene = scene();
    let req = transfer(true, vec![scene.src.clone()], scene.dest.clone());
    let plan = plan(&req).unwrap();

    let (summary, _) = run_skipping(&req, &plan, "b.bin", true, None, None);

    assert_eq!(skipped_names(&summary), ["b.bin"]);
    assert_eq!(summary.count_failed(), 0, "{summary:?}");
    assert_eq!(fs::read(scene.src.join("b.bin")).unwrap().len(), 200);
    assert!(!scene.src.join("a.bin").exists() && !scene.src.join("c.bin").exists());
    let moved = scene.dest.join("src");
    assert!(moved.join("a.bin").exists() && moved.join("c.bin").exists());
    assert!(!moved.join("b.bin").exists());
}

#[test]
fn saltar_no_toca_el_archivo_que_ya_estaba_en_el_destino() {
    for action in [ConflictAction::Overwrite, ConflictAction::RenameExisting] {
        let scene = scene();
        fs::write(scene.dest.join("b.bin"), b"anterior").unwrap();
        let mut req = transfer(false, scene.files(), scene.dest.clone());
        req.conflict = ConflictPolicy::Ask;
        let plan = plan(&req).unwrap();

        let (summary, _) = run_skipping(&req, &plan, "b.bin", false, Some(action), None);

        assert_eq!(skipped_names(&summary), ["b.bin"]);
        // Con «renombrar el existente» recupera su nombre: no queda «b (2).bin».
        assert_eq!(scene.dest_names(), ["a.bin", "b.bin", "c.bin"]);
        assert_eq!(fs::read(scene.dest.join("b.bin")).unwrap(), b"anterior");
    }
}

#[test]
fn mover_en_la_misma_unidad_respeta_un_salto_pedido_durante_las_comprobaciones() {
    /// Pide saltar justo cuando el motor aparta el archivo existente, antes de mover el nuevo.
    struct SkipsWhileSettingAside(SkipsWhileCopying);
    impl NoReplaceRename for SkipsWhileSettingAside {
        fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            if from.ends_with("dest/b.bin") {
                self.0.drain();
                let skip_id = self.0.seen.lock().unwrap().last().unwrap().skip_id;
                self.0.token.lock().unwrap().request_skip(skip_id);
            }
            NativeNoReplaceRename.rename_noreplace(from, to)
        }
    }
    let scene = scene();
    fs::write(scene.dest.join("b.bin"), b"anterior").unwrap();
    let mut req = transfer(true, scene.files(), scene.dest.clone());
    req.conflict = ConflictPolicy::Ask;
    let plan = plan(&req).unwrap();
    let (tx, rx) = channel();
    let (conflict_tx, conflict_rx) = channel();
    conflict_tx
        .send(ConflictDecision {
            action: ConflictAction::RenameExisting,
            apply_all: true,
        })
        .unwrap();
    let copier = SkipsWhileSettingAside(SkipsWhileCopying::new("", rx));
    let token = copier.0.token.lock().unwrap().clone();

    let summary = run_plan_with_no_replace_rename(
        &plan,
        &req.kind,
        req.conflict,
        &token,
        &tx,
        &conflict_rx,
        None,
        &copier,
    );

    assert_eq!(skipped_names(&summary), ["b.bin"], "{summary:?}");
    assert_eq!(scene.dest_names(), ["a.bin", "b.bin", "c.bin"]);
    assert_eq!(fs::read(scene.dest.join("b.bin")).unwrap(), b"anterior");
    assert_eq!(fs::read(scene.src.join("b.bin")).unwrap().len(), 200);
}

#[test]
fn si_el_apartado_no_recupera_su_nombre_se_informa_donde_quedo() {
    /// El destino vuelve a ocuparse mientras se copiaba.
    struct Occupied(SkipsWhileCopying);
    impl NoReplaceRename for Occupied {
        fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            self.0.rename_noreplace(from, to)
        }
        fn copy_and_publish(
            &self,
            from: &Path,
            to: &Path,
            overwrite: bool,
            durable: bool,
            token: &CancellationToken,
            on_bytes: &mut dyn FnMut(u64),
        ) -> std::io::Result<bool> {
            if from.ends_with("b.bin") {
                fs::write(to, b"ajeno")?;
            }
            self.0
                .copy_and_publish(from, to, overwrite, durable, token, on_bytes)
        }
    }
    let scene = scene();
    fs::write(scene.dest.join("b.bin"), b"anterior").unwrap();
    let mut req = transfer(false, scene.files(), scene.dest.clone());
    req.conflict = ConflictPolicy::Ask;
    let plan = plan(&req).unwrap();
    let (tx, rx) = channel();
    let (conflict_tx, conflict_rx) = channel();
    conflict_tx
        .send(ConflictDecision {
            action: ConflictAction::RenameExisting,
            apply_all: true,
        })
        .unwrap();

    let summary = run_plan_with_no_replace_rename(
        &plan,
        &req.kind,
        req.conflict,
        &CancellationToken::new(),
        &tx,
        &conflict_rx,
        None,
        &Occupied(SkipsWhileCopying::new("b.bin", rx)),
    );

    let failed: Vec<_> = summary
        .items
        .iter()
        .filter_map(|item| match &item.outcome {
            OpOutcome::Failed(detail) => Some(detail.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(failed.len(), 1, "{summary:?}");
    let Some(OpFailure::DisplacedNotRestored { path, .. }) = parse_failure(failed[0]) else {
        panic!("fallo sin código: {}", failed[0]);
    };
    assert_eq!(fs::read(path).unwrap(), b"anterior", "no se perdió");
    assert_eq!(fs::read(scene.dest.join("b.bin")).unwrap(), b"ajeno");
    assert!(plain_failure_text(failed[0]).contains(path));
}

#[test]
fn no_se_ofrece_saltar_donde_no_corresponde() {
    let run_ids = |req: &OpRequest, plan: &OpPlan, token: &CancellationToken| {
        let (tx, rx) = channel();
        let (_conflict_tx, conflict_rx) = channel();
        let summary = run_plan_with_no_replace_rename(
            plan,
            &req.kind,
            req.conflict,
            token,
            &tx,
            &conflict_rx,
            None,
            &NativeNoReplaceRename,
        );
        assert_eq!(summary.count_failed(), 0, "{summary:?}");
        drop(tx);
        let ids: Vec<u64> = rx
            .iter()
            .filter_map(|message| match message {
                OpMsg::Progress(progress) => Some(progress.skip_id),
                _ => None,
            })
            .collect();
        assert!(!ids.is_empty());
        ids
    };
    let token = CancellationToken::new;

    // Un solo archivo: basta Cancelar.
    let one = scene();
    let req = transfer(false, vec![one.src.join("a.bin")], one.dest.clone());
    let ids = run_ids(&req, &plan(&req).unwrap(), &token());
    assert!(ids.iter().all(|id| *id == 0), "un archivo: {ids:?}");

    // Deshacer nunca reemplaza y devuelve el conjunto completo.
    let undo = scene();
    let mut req = transfer(true, undo.files(), undo.dest.clone());
    req.conflict = ConflictPolicy::FailIfOccupied;
    let ids = run_ids(&req, &plan(&req).unwrap(), &token());
    assert!(ids.iter().all(|id| *id == 0), "deshacer: {ids:?}");

    // Quien necesita todos los archivos o ninguno (una entrega).
    let whole = scene();
    let req = transfer(false, whole.files(), whole.dest.clone());
    let ids = run_ids(&req, &plan(&req).unwrap(), &token().without_item_skip());
    assert!(ids.iter().all(|id| *id == 0), "entrega: {ids:?}");

    // Reemplazar una carpeta: su contenido no se salta; un archivo suelto de la misma copia, sí.
    let replace = scene();
    let loose = replace.src.with_file_name("suelto.bin");
    fs::write(&loose, b"suelto").unwrap();
    let root = replace.dest.join("src");
    fs::create_dir(&root).unwrap();
    let mut req = transfer(
        false,
        vec![replace.src.clone(), loose],
        replace.dest.clone(),
    );
    req.conflict = ConflictPolicy::Skip;
    let mut replace_plan = plan(&req).unwrap();
    apply_folder_decision(&mut replace_plan, &root, FolderDecision::Replace);
    let ids = run_ids(&req, &replace_plan, &token());
    let offered = ids.iter().filter(|id| **id != 0).count();
    assert!(offered > 0 && offered < ids.len(), "{ids:?}");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 3, "carpeta completa");
}

#[test]
fn saltar_mientras_se_verifica_descarta_solo_lo_recien_creado() {
    /// Pausa la operación apenas se publica `b.bin`: la verificación espera al hilo del test.
    struct PausesAfterCopy;
    impl NoReplaceRename for PausesAfterCopy {
        fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            NativeNoReplaceRename.rename_noreplace(from, to)
        }
        fn copy_and_publish(
            &self,
            from: &Path,
            to: &Path,
            overwrite: bool,
            durable: bool,
            token: &CancellationToken,
            on_bytes: &mut dyn FnMut(u64),
        ) -> std::io::Result<bool> {
            let done = NativeNoReplaceRename
                .copy_and_publish(from, to, overwrite, durable, token, on_bytes)?;
            if from.ends_with("b.bin") {
                token.pause();
            }
            Ok(done)
        }
    }
    for replaces in [false, true] {
        let scene = scene();
        if replaces {
            fs::write(scene.dest.join("b.bin"), b"anterior").unwrap();
        }
        let mut req = transfer(false, scene.files(), scene.dest.clone());
        req.conflict = ConflictPolicy::Overwrite;
        let mut plan = plan(&req).unwrap();
        plan.verify_after_copy = true;
        let token = CancellationToken::new();
        let (_conflict_tx, conflict_rx) = channel();
        let (rx, handle) = spawn_with_no_replace_rename(
            plan,
            req.kind.clone(),
            req.conflict,
            token.clone(),
            conflict_rx,
            None,
            std::sync::Arc::new(PausesAfterCopy),
        );
        let mut copying_id = 0;
        let mut summary = None;
        while let Ok(message) = rx.recv_timeout(std::time::Duration::from_secs(20)) {
            match message {
                OpMsg::Progress(p) if p.current.ends_with("b.bin") && p.verifying => {
                    // Con un archivo ya reemplazado no se ofrece, y un clic atrasado con el
                    // número de la copia no hace nada.
                    assert_eq!(p.skip_id == 0, replaces);
                    token.request_skip(copying_id);
                    token.resume();
                }
                OpMsg::Progress(p) if p.current.ends_with("b.bin") => copying_id = p.skip_id,
                OpMsg::Done(done) => {
                    summary = Some(done);
                    break;
                }
                _ => {}
            }
        }
        handle.join().unwrap();
        let summary = summary.expect("la operación terminó");
        assert_ne!(copying_id, 0);
        assert_eq!(summary.count_failed(), 0, "{summary:?}");
        assert_eq!(summary.skipped_by_user().count(), usize::from(!replaces));
        assert_eq!(scene.dest.join("b.bin").exists(), replaces);
        assert!(scene.src.join("b.bin").exists());
    }
}

#[test]
fn saltar_en_pausa_deja_esperando_al_siguiente_aunque_no_copie_nada() {
    /// Como mover orígenes de dos unidades: `b.bin` hay que copiarlo; `a.bin` y `c.bin` ya están
    /// en la unidad de destino y se mueven con un rename. Pausa apenas empieza `b.bin`.
    struct OnlyBNeedsCopy;
    impl NoReplaceRename for OnlyBNeedsCopy {
        fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            if from.ends_with("b.bin") {
                return Err(std::io::ErrorKind::CrossesDevices.into());
            }
            NativeNoReplaceRename.rename_noreplace(from, to)
        }
        fn copy_and_publish(
            &self,
            from: &Path,
            to: &Path,
            overwrite: bool,
            durable: bool,
            token: &CancellationToken,
            on_bytes: &mut dyn FnMut(u64),
        ) -> std::io::Result<bool> {
            token.pause();
            on_bytes(1);
            NativeNoReplaceRename.copy_and_publish(from, to, overwrite, durable, token, on_bytes)
        }
    }
    let scene = scene();
    let req = transfer(true, scene.files(), scene.dest.clone());
    let token = CancellationToken::new();
    let (_conflict_tx, conflict_rx) = channel();
    let (rx, handle) = spawn_with_no_replace_rename(
        plan(&req).unwrap(),
        req.kind.clone(),
        req.conflict,
        token.clone(),
        conflict_rx,
        None,
        std::sync::Arc::new(OnlyBNeedsCopy),
    );
    let mut summary = None;
    while let Ok(message) = rx.recv_timeout(std::time::Duration::from_secs(20)) {
        match message {
            OpMsg::Progress(p) if p.current.ends_with("b.bin") && p.bytes_done > 10 => {
                token.request_skip(p.skip_id);
            }
            OpMsg::Progress(p) if p.current.ends_with("c.bin") => {
                // La tarjeta ya muestra el siguiente, en pausa: nada se movió todavía.
                std::thread::sleep(std::time::Duration::from_millis(300));
                assert!(token.is_paused());
                assert!(scene.src.join("c.bin").exists(), "siguió pese a la pausa");
                // Saltar también ese, sin reanudar.
                token.request_skip(p.skip_id);
            }
            OpMsg::Done(done) => {
                summary = Some(done);
                break;
            }
            _ => {}
        }
    }
    handle.join().unwrap();
    let summary = summary.expect("la operación terminó");
    assert_eq!(skipped_names(&summary), ["b.bin", "c.bin"]);
    assert_eq!(scene.dest_names(), ["a.bin"]);
    assert!(scene.src.join("b.bin").exists() && scene.src.join("c.bin").exists());
}

#[test]
fn retomar_distingue_dos_origenes_con_el_mismo_nombre() {
    let scene = scene();
    let other = scene.src.with_file_name("otra");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("b.bin"), b"otro b").unwrap();
    let config = scene.src.with_file_name("config");
    let sources = vec![scene.src.join("b.bin"), other.join("b.bin")];
    let req = transfer(false, sources, scene.dest.clone());
    let plan = plan(&req).unwrap();
    let journal = OpJournal::new("op".into(), req.kind.clone(), req.conflict, plan.clone());
    let mut writer = JournalWriter::new(&config, journal);
    // Se saltó el primero y Naygo se cerró antes de llegar al segundo.
    writer.skip_step(&plan.steps[0]);

    let resumed = resume_plan(&scan(&config).remove(0));

    let pending: Vec<_> = resumed.plan.steps.iter().map(|s| s.from.clone()).collect();
    assert_eq!(pending, [Some(other.join("b.bin"))]);
}

#[test]
fn retomar_no_vuelve_a_copiar_lo_saltado() {
    let scene = scene();
    let config = scene.src.with_file_name("config");
    let req = transfer(false, scene.files(), scene.dest.clone());
    let mut plan = plan(&req).unwrap();
    // El primero falla: el journal no puede avanzar más allá, pero el salto igual se recuerda.
    plan.steps[0].planned_failure = Some("falla".into());
    let journal = OpJournal::new("op".into(), req.kind.clone(), req.conflict, plan.clone());
    let mut writer = JournalWriter::new(&config, journal);

    let (summary, _) = run_skipping(&req, &plan, "b.bin", false, None, Some(&mut writer));
    assert_eq!(skipped_names(&summary), ["b.bin"]);

    // Sin `flush`: como si Naygo se hubiera cerrado de golpe.
    let saved = scan(&config).remove(0);
    let resumed = resume_plan(&saved);
    let pending: Vec<_> = resumed
        .plan
        .steps
        .iter()
        .map(|step| step.to.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(pending, ["a.bin", "c.bin"]);
    assert_eq!(
        (resumed.plan.total_files, resumed.plan.total_bytes),
        (2, 40)
    );
    assert!(
        resumed.skipped_changed.is_empty(),
        "no se avisa como cambiado"
    );

    // Un registro de una versión anterior no trae el campo.
    let mut old = serde_json::to_value(&saved).unwrap();
    old.as_object_mut().unwrap().remove("skipped_by_user");
    let old: OpJournal = serde_json::from_value(old).unwrap();
    assert!(old.skipped_by_user.is_empty());
}
