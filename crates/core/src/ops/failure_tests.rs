// Naygo — pruebas de los fallos al copiar o mover: la barra de avance y el archivo que ya existía.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::*;
use crate::cancel::CancellationToken;
use std::fs;
use std::io::{Error, ErrorKind};
use std::sync::mpsc::channel;

/// Cómo falla `b.bin`; los demás archivos se copian o mueven de verdad.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    /// La copia no se pudo hacer (disco lleno, unidad desconectada).
    Copy,
    /// Lo mismo al mover a otra unidad, donde ningún rename entre carpetas sirve.
    CopyToOtherVolume,
    /// Mover dentro de la misma unidad: el rename del nuevo falla.
    Rename,
    /// La copia se publicó con otro contenido y «Verificar» lo detecta.
    Corrupt,
    /// Otro programa ocupa la ruta mientras se copia.
    Occupied,
    /// La copia dudosa no se puede borrar: en su lugar quedó una carpeta.
    Undeletable,
}

struct Faulty(Fault);

impl NoReplaceRename for Faulty {
    fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        if self.0 == Fault::Rename && from.ends_with("src/b.bin") {
            return Err(Error::new(ErrorKind::PermissionDenied, "rename denegado"));
        }
        if self.0 == Fault::CopyToOtherVolume && from.parent() != to.parent() {
            return Err(ErrorKind::CrossesDevices.into());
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
        if from.ends_with("b.bin") {
            match self.0 {
                Fault::Copy | Fault::CopyToOtherVolume => {
                    return Err(Error::other("disco lleno"));
                }
                Fault::Corrupt => {
                    fs::write(to, b"otra cosa")?;
                    return Ok(true);
                }
                Fault::Undeletable => {
                    fs::create_dir(to)?;
                    return Ok(true);
                }
                Fault::Occupied => fs::write(to, b"ajeno")?,
                Fault::Rename => {}
            }
        }
        NativeNoReplaceRename.copy_and_publish(from, to, overwrite, durable, token, on_bytes)
    }
}

struct Outcome {
    dir: tempfile::TempDir,
    summary: OpSummary,
    progress: Vec<OpProgress>,
}

impl Outcome {
    fn dest(&self) -> PathBuf {
        self.dir.path().join("dest")
    }

    fn dest_names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.dest())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// El detalle del único fallo.
    fn failure(&self) -> &str {
        let failed: Vec<_> = self
            .summary
            .items
            .iter()
            .filter_map(|item| match &item.outcome {
                OpOutcome::Failed(detail) => Some(detail.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(failed.len(), 1, "{:?}", self.summary);
        failed[0]
    }
}

/// Copia o mueve `a.bin` (10 bytes), `b.bin` (200) y `c.bin` (30). Con `existing`, en el destino ya
/// hay un `b.bin` y se elige «Renombrar el existente».
fn run(is_move: bool, fault: Fault, existing: bool) -> Outcome {
    let dir = tempfile::tempdir().unwrap();
    let (src, dest) = (dir.path().join("src"), dir.path().join("dest"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&dest).unwrap();
    let mut sources = Vec::new();
    for (name, len) in [("a.bin", 10), ("b.bin", 200), ("c.bin", 30)] {
        fs::write(src.join(name), vec![b'n'; len]).unwrap();
        sources.push(src.join(name));
    }
    let mut req = transfer(is_move, sources, dest.clone());
    let (tx, rx) = channel();
    let (conflict_tx, conflict_rx) = channel();
    if existing {
        fs::write(dest.join("b.bin"), b"anterior").unwrap();
        req.conflict = ConflictPolicy::Ask;
        conflict_tx
            .send(ConflictDecision {
                action: ConflictAction::RenameExisting,
                apply_all: true,
            })
            .unwrap();
    }
    let mut plan = plan(&req).unwrap();
    plan.verify_after_copy = matches!(fault, Fault::Corrupt | Fault::Undeletable);
    let summary = run_plan_with_no_replace_rename(
        &plan,
        &req.kind,
        req.conflict,
        &CancellationToken::new(),
        &tx,
        &conflict_rx,
        None,
        &Faulty(fault),
    );
    let progress = progress_of(&rx);
    Outcome {
        dir,
        summary,
        progress,
    }
}

fn progress_of(rx: &std::sync::mpsc::Receiver<OpMsg>) -> Vec<OpProgress> {
    rx.try_iter()
        .filter_map(|message| match message {
            OpMsg::Progress(progress) => Some(progress),
            _ => None,
        })
        .collect()
}

#[test]
fn lo_que_falla_sale_del_total_y_la_barra_llega_al_final() {
    for (is_move, fault) in [(false, Fault::Copy), (true, Fault::Rename)] {
        let outcome = run(is_move, fault, false);
        assert_eq!(outcome.summary.count_done(), 2);
        assert_eq!(outcome.summary.bytes_done, 40, "lo fallido no se copió");
        assert_eq!(outcome.progress[0].bytes_total, 240);
        // Mientras se procesa el último: ya no espera los 200 bytes que nunca llegarán.
        let last = outcome.progress.last().unwrap();
        assert_eq!(last.bytes_total, 40);
        assert_eq!((last.files_done, last.files_ended), (1, 2));
        assert!(outcome.failure().contains(match fault {
            Fault::Copy => "disco lleno",
            _ => "rename denegado",
        }));
    }
}

/// Los fallos que se deciden sin llegar a copiar también salen del total, y si el último archivo
/// falla se avisa el total definitivo.
#[test]
fn todo_fallo_cuenta_como_terminado_incluso_el_ultimo() {
    let dir = tempfile::tempdir().unwrap();
    let (src, dest) = (dir.path().join("src"), dir.path().join("dest"));
    fs::create_dir_all(src.join("carpeta")).unwrap();
    fs::create_dir_all(dest.join("carpeta")).unwrap();
    let mut sources = Vec::new();
    for (name, len) in [("a.bin", 10), ("b.bin", 200), ("c.bin", 30), ("d.bin", 70)] {
        fs::write(src.join(name), vec![b'n'; len]).unwrap();
        sources.push(src.join(name));
    }
    fs::write(src.join("carpeta/x.bin"), vec![b'n'; 500]).unwrap();
    sources.insert(1, src.join("carpeta"));
    let mut req = transfer(true, sources, dest.clone());
    // Como un Deshacer: la carpeta ya ocupa su lugar, `c.bin` cambió y `d.bin` choca.
    req.conflict = ConflictPolicy::FailIfOccupied;
    fs::write(dest.join("d.bin"), b"ajeno").unwrap();
    let mut plan = plan(&req).unwrap();
    let other = DestFingerprint::read(&src.join("a.bin")).unwrap().unwrap();
    plan.guards.push((src.join("c.bin"), other));
    let planned = plan
        .steps
        .iter_mut()
        .find(|step| step.to.ends_with("b.bin"))
        .unwrap();
    planned.planned_failure = Some("ilegible".into());
    let (tx, rx) = channel();
    let (_conflict_tx, conflict_rx) = channel();

    let summary = run_plan(
        &plan,
        &req.kind,
        req.conflict,
        &CancellationToken::new(),
        &tx,
        &conflict_rx,
        None,
    );

    assert_eq!((summary.count_done(), summary.count_failed()), (1, 3));
    let progress = progress_of(&rx);
    let last = progress.last().unwrap();
    assert_eq!((last.bytes_done, last.bytes_total), (10, 10), "{summary:?}");
    assert_eq!((last.files_ended, last.files_total), (5, 5));
    // Justo antes de `d.bin`: solo quedaban sus 70 bytes.
    let before = &progress[progress.len() - 2];
    assert_eq!((before.bytes_total, before.files_ended), (80, 4));
}

/// Lo que ocupaba el destino era una carpeta: vuelve a su nombre y se puede reintentar todo.
#[test]
fn reintentar_funciona_aunque_el_existente_sea_una_carpeta() {
    let dir = tempfile::tempdir().unwrap();
    let (src, dest) = (dir.path().join("src"), dir.path().join("dest"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(dest.join("b.bin/dentro")).unwrap();
    fs::write(src.join("b.bin"), b"nuevo").unwrap();
    fs::write(src.join("c.bin"), b"otro").unwrap();
    let mut req = transfer(false, vec![src.join("b.bin")], dest.clone());
    req.conflict = ConflictPolicy::Ask;
    let decision = ConflictDecision {
        action: ConflictAction::RenameExisting,
        apply_all: true,
    };
    let execute = |plan: &OpPlan, copier: &dyn NoReplaceRename| {
        let (tx, _rx) = channel();
        let (conflict_tx, conflict_rx) = channel();
        conflict_tx.send(decision.clone()).unwrap();
        run_plan_with_no_replace_rename(
            plan,
            &req.kind,
            req.conflict,
            &CancellationToken::new(),
            &tx,
            &conflict_rx,
            None,
            copier,
        )
    };
    let failed = execute(&plan(&req).unwrap(), &Faulty(Fault::Copy));
    assert_eq!(failed.count_failed(), 1);
    assert!(dest.join("b.bin/dentro").is_dir());
    assert!(!dest.join("b (2).bin").exists());

    let files = ["b.bin", "c.bin"].map(|name| retry::RetryFile {
        source: src.join(name),
        destination: dest.join(name),
    });
    let review = retry::review(files.to_vec(), &CancellationToken::new()).unwrap();
    let retried = execute(&review.plan(&[]), &NativeNoReplaceRename);
    assert_eq!(retried.count_done(), 2, "{retried:?}");
    assert_eq!(fs::read(dest.join("b.bin")).unwrap(), b"nuevo");
    assert!(dest.join("b (2).bin/dentro").is_dir());
}

#[test]
fn un_fallo_le_devuelve_su_nombre_al_archivo_que_ya_existia() {
    for (is_move, fault) in [
        (false, Fault::Copy),
        (false, Fault::Corrupt),
        (true, Fault::Rename),
        (true, Fault::CopyToOtherVolume),
    ] {
        let outcome = run(is_move, fault, true);
        // Ni «b (2).bin» ni la copia fallida.
        assert_eq!(
            outcome.dest_names(),
            ["a.bin", "b.bin", "c.bin"],
            "{fault:?}"
        );
        assert_eq!(fs::read(outcome.dest().join("b.bin")).unwrap(), b"anterior");
        let source = outcome.dir.path().join("src/b.bin");
        assert_eq!(fs::read(source).unwrap().len(), 200, "{fault:?}");
        // El motivo sigue siendo el de la copia.
        assert!(!matches!(
            parse_failure(outcome.failure()),
            Some(OpFailure::DisplacedNotRestored { .. })
        ));
        assert!(outcome.summary.items.iter().all(|i| i.displaced.is_none()));
    }
}

#[test]
fn si_un_fallo_no_deja_devolver_el_nombre_dice_donde_quedo_y_por_que() {
    for fault in [Fault::Occupied, Fault::Undeletable] {
        let outcome = run(false, fault, true);
        let failure = outcome.failure();
        let Some(OpFailure::DisplacedNotRestored { path, reason }) = parse_failure(failure) else {
            panic!("{fault:?}: sin código: {failure}");
        };
        assert_eq!(fs::read(path).unwrap(), b"anterior", "no se perdió");
        // El motivo conserva su código: la interfaz lo traduce.
        let expected = match fault {
            Fault::Occupied => matches!(
                parse_failure(reason),
                Some(OpFailure::DestinationOccupied { .. })
            ),
            _ => matches!(
                parse_failure(reason),
                Some(OpFailure::VerifyDiscardFailed { .. })
            ),
        };
        assert!(expected, "{fault:?}: {reason}");
        let plain = plain_failure_text(failure);
        assert!(plain.contains(path) && !plain.contains("naygo:"), "{plain}");
        assert!(is_retryable_failure(failure));
    }
}

/// El nuevo entró con su nombre y solo quedó pendiente borrar el origen: el apartado no vuelve.
#[test]
#[cfg(windows)]
fn si_el_nuevo_ya_entro_el_existente_sigue_apartado() {
    struct SourceLocked(std::sync::Mutex<Option<fs::File>>);
    impl NoReplaceRename for SourceLocked {
        fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            if from.parent() != to.parent() {
                return Err(ErrorKind::CrossesDevices.into());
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
            use std::os::windows::fs::OpenOptionsExt;
            if from.ends_with("b.bin") {
                // Se deja leer, pero no borrar.
                let lock = fs::OpenOptions::new().read(true).share_mode(1).open(from)?;
                *self.0.lock().unwrap() = Some(lock);
            }
            NativeNoReplaceRename.copy_and_publish(from, to, overwrite, durable, token, on_bytes)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let (from, dest) = (dir.path().join("b.bin"), dir.path().join("dest"));
    fs::create_dir(&dest).unwrap();
    fs::write(&from, b"nuevo").unwrap();
    fs::write(dest.join("b.bin"), b"anterior").unwrap();
    let next = dir.path().join("c.bin");
    fs::write(&next, b"sigue").unwrap();
    let mut req = transfer(true, vec![from.clone(), next], dest.clone());
    req.conflict = ConflictPolicy::Ask;
    let (tx, rx) = channel();
    let (conflict_tx, conflict_rx) = channel();
    conflict_tx
        .send(ConflictDecision {
            action: ConflictAction::RenameExisting,
            apply_all: true,
        })
        .unwrap();
    let summary = run_plan_with_no_replace_rename(
        &plan(&req).unwrap(),
        &req.kind,
        req.conflict,
        &CancellationToken::new(),
        &tx,
        &conflict_rx,
        None,
        &SourceLocked(Default::default()),
    );
    assert_eq!(summary.count_failed(), 1);
    // Sus bytes sí se copiaron: siguen contando.
    let progress = progress_of(&rx);
    assert_eq!(progress.last().unwrap().bytes_total, 10);
    assert_eq!(summary.bytes_done, 10);
    assert_eq!(fs::read(dest.join("b.bin")).unwrap(), b"nuevo");
    assert_eq!(fs::read(dest.join("b (2).bin")).unwrap(), b"anterior");
    assert!(from.exists());
}
