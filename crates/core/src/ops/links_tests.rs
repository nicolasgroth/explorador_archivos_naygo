// Naygo — pruebas de los enlaces al copiar, mover, deshacer y retomar.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Usan junctions (no piden permisos). `Links` recrea con `mklink` porque el `recreate_link` de Windows
//! vive en `platform`; así se prueba el motor de verdad: qué enlace pide, a dónde apunta y qué retira.

use super::*;
use crate::cancel::CancellationToken;
use std::fs;
use std::io;
use std::sync::mpsc;

/// `other_volume`: los renames fallan como si el destino fuera otra unidad.
#[derive(Default)]
struct Links {
    other_volume: bool,
    denied: bool,
    /// Otro programa cambia el original justo después de recrearlo: pasa a apuntar aquí.
    retarget: Option<PathBuf>,
}

impl NoReplaceRename for Links {
    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.other_volume && from.parent() != to.parent() {
            return Err(io::ErrorKind::CrossesDevices.into());
        }
        if fs::symlink_metadata(to).is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        fs::rename(from, to)
    }

    fn recreate_link(&self, from: &Path, target: &Path, to: &Path) -> io::Result<()> {
        if self.denied {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if fs::symlink_metadata(to).is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let mut made = make_junction(to, target);
        if let Some(other) = &self.retarget {
            links::remove_link(from)?;
            made &= make_junction(from, other);
        }
        made.then_some(())
            .ok_or_else(|| io::Error::other("mklink falló"))
    }
}

/// `src/proyecto` con `a.txt`, `sub/b.txt`, `adentro` → `sub` y `afuera` → carpeta externa.
struct Fixture {
    _dir: tempfile::TempDir,
    source: PathBuf,
    outside: PathBuf,
    dest: PathBuf,
}

fn fixture() -> Option<Fixture> {
    let dir = tempfile::tempdir().unwrap();
    // El temporal puede venir con nombre corto (8.3): los enlaces se comparan con la ruta real.
    let base = dir.path().to_path_buf();
    let source = base.join("src").join("proyecto");
    let outside = base.join("externa");
    let dest = base.join("dest");
    fs::create_dir_all(source.join("sub")).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::create_dir(&dest).unwrap();
    fs::write(source.join("a.txt"), b"a").unwrap();
    fs::write(source.join("sub").join("b.txt"), b"bb").unwrap();
    fs::write(outside.join("c.txt"), b"ccc").unwrap();
    let made = make_junction(&source.join("adentro"), &source.join("sub"))
        && make_junction(&source.join("afuera"), &outside);
    made.then_some(Fixture {
        _dir: dir,
        source,
        outside,
        dest,
    })
}

fn run_with(plan: &OpPlan, req: &OpRequest, platform: &Links) -> OpSummary {
    let (tx, _rx) = mpsc::channel();
    let (_ctx, crx) = mpsc::channel();
    run_plan_with_no_replace_rename(
        plan,
        &req.kind,
        req.conflict,
        &CancellationToken::new(),
        &tx,
        &crx,
        None,
        platform,
    )
}

fn copy_request(f: &Fixture, conflict: ConflictPolicy) -> OpRequest {
    OpRequest {
        conflict,
        ..transfer(false, vec![f.source.clone()], f.dest.clone())
    }
}

fn copy_plan(req: &OpRequest, mode: LinkMode) -> OpPlan {
    let mut plan = plan(req).unwrap();
    plan.links.mode = mode;
    plan
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| plan::is_link_like(&m))
}

fn item<'a>(summary: &'a OpSummary, source: &Path) -> &'a OpItem {
    summary
        .items
        .iter()
        .find(|item| item.src.as_deref() == Some(source))
        .unwrap_or_else(|| panic!("falta {}: {summary:?}", source.display()))
}

fn following_plan(req: &OpRequest) -> Result<OpPlan, PlanError> {
    plan::plan_following_links_with(req, &mut |_, _| {}, &|| false)
}

#[test]
fn la_planificacion_encuentra_los_enlaces_de_una_copia_y_mover_no_pregunta() {
    let Some(f) = fixture() else { return };
    let req = copy_request(&f, ConflictPolicy::Skip);
    let mut found = plan(&req).unwrap().links.found;
    found.sort();
    assert_eq!(found, [f.source.join("adentro"), f.source.join("afuera")]);
    let moving = plan(&transfer(true, vec![f.source.clone()], f.dest.clone())).unwrap();
    assert!(moving.links.found.is_empty());
    assert_eq!(moving.links.mode, LinkMode::Recreate);
}

#[test]
fn recrear_apunta_adentro_de_la_copia_y_afuera_al_original() {
    let Some(f) = fixture() else { return };
    let req = copy_request(&f, ConflictPolicy::Skip);
    let summary = run_with(
        &copy_plan(&req, LinkMode::Recreate),
        &req,
        &Links::default(),
    );
    assert_eq!(summary.count_failed(), 0, "{summary:?}");
    let copy = f.dest.join("proyecto");
    assert!(is_link(&copy.join("adentro")) && is_link(&copy.join("afuera")));
    assert_eq!(
        fs::read_link(copy.join("adentro")).unwrap(),
        copy.join("sub")
    );
    assert_eq!(fs::read_link(copy.join("afuera")).unwrap(), f.outside);
    assert!(is_link(&f.source.join("adentro")), "el origen no cambia");
}

#[test]
fn omitir_no_crea_nada_y_queda_como_omitido_no_como_fallo() {
    let Some(f) = fixture() else { return };
    let req = copy_request(&f, ConflictPolicy::Skip);
    let summary = run_with(&copy_plan(&req, LinkMode::Skip), &req, &Links::default());
    assert_eq!(summary.count_failed(), 0, "{summary:?}");
    let skipped = item(&summary, &f.source.join("afuera"));
    assert_eq!(skipped.outcome, OpOutcome::Skipped);
    assert!(matches!(
        skipped.skip_reason.as_deref().and_then(parse_failure),
        Some(OpFailure::LinkSkipped { .. })
    ));
    let copy = f.dest.join("proyecto");
    assert!(!is_link(&copy.join("afuera")) && !copy.join("afuera").exists());
    assert!(copy.join("sub").join("b.txt").exists());
}

#[test]
fn sin_permiso_el_enlace_falla_y_el_resto_se_copia() {
    let Some(f) = fixture() else { return };
    let req = copy_request(&f, ConflictPolicy::Skip);
    let platform = Links {
        denied: true,
        ..Default::default()
    };
    let summary = run_with(&copy_plan(&req, LinkMode::Recreate), &req, &platform);
    assert_eq!(summary.count_failed(), 2, "{summary:?}");
    let OpOutcome::Failed(detail) = &item(&summary, &f.source.join("afuera")).outcome else {
        panic!("{summary:?}");
    };
    assert!(matches!(
        parse_failure(detail),
        Some(OpFailure::LinkNotRecreated { .. })
    ));
    assert!(!is_retryable_failure(detail));
    assert!(f.dest.join("proyecto").join("a.txt").exists());
}

#[test]
fn copiar_el_contenido_suma_su_tamano_y_deja_archivos_de_verdad() {
    let Some(f) = fixture() else { return };
    let req = copy_request(&f, ConflictPolicy::Skip);
    let base = plan(&req).unwrap();
    let full = following_plan(&req).unwrap();
    // a.txt + sub/b.txt, y con los enlaces otra vez b.txt y c.txt.
    assert_eq!((base.total_bytes, full.total_bytes), (3, 8));
    let summary = run_with(&full, &req, &Links::default());
    assert_eq!(summary.count_failed(), 0, "{summary:?}");
    let copied = f.dest.join("proyecto").join("afuera");
    assert!(!is_link(&copied));
    assert_eq!(fs::read(copied.join("c.txt")).unwrap(), b"ccc");
}

#[test]
fn el_contenido_de_un_enlace_que_se_contiene_o_esta_roto_no_se_sigue() {
    let Some(f) = fixture() else { return };
    let missing = f.source.parent().unwrap().join("no-existe");
    fs::create_dir(&missing).unwrap();
    assert!(make_junction(&f.source.join("circular"), &f.source));
    assert!(make_junction(&f.source.join("destino"), &f.dest));
    assert!(make_junction(&f.source.join("roto"), &missing));
    // Ida y vuelta: `afuera/vuelve` apunta otra vez a la carpeta que se copia.
    assert!(make_junction(&f.outside.join("vuelve"), &f.source));
    fs::remove_dir(&missing).unwrap();
    let full = following_plan(&copy_request(&f, ConflictPolicy::Skip)).unwrap();
    let mut refused: Vec<_> = full
        .steps
        .iter()
        .filter(|step| step.planned_failure.is_some())
        .map(|step| step.from.clone().unwrap())
        .collect();
    refused.sort();
    assert_eq!(
        refused,
        [
            f.source.join("afuera").join("vuelve"),
            f.source.join("circular"),
            f.source.join("destino"),
            f.source.join("roto"),
        ]
    );
}

#[test]
fn mover_a_otra_unidad_recrea_el_enlace_y_no_toca_lo_enlazado() {
    let Some(f) = fixture() else { return };
    let req = transfer(true, vec![f.source.clone()], f.dest.clone());
    let platform = Links {
        other_volume: true,
        ..Default::default()
    };
    let summary = run_with(&plan(&req).unwrap(), &req, &platform);
    assert_eq!(summary.count_failed(), 0, "{summary:?}");
    let moved = f.dest.join("proyecto");
    assert_eq!(fs::read_link(moved.join("afuera")).unwrap(), f.outside);
    assert_eq!(
        fs::read_link(moved.join("adentro")).unwrap(),
        moved.join("sub")
    );
    assert_eq!(fs::read(f.outside.join("c.txt")).unwrap(), b"ccc");
    assert!(!f.source.exists(), "el origen se fue entero");
}

#[test]
fn mover_sin_poder_recrear_conserva_el_enlace_en_el_origen() {
    let Some(f) = fixture() else { return };
    let req = transfer(true, vec![f.source.clone()], f.dest.clone());
    let platform = Links {
        other_volume: true,
        denied: true,
        ..Default::default()
    };
    let summary = run_with(&plan(&req).unwrap(), &req, &platform);
    assert!(is_link(&f.source.join("afuera")));
    assert_eq!(fs::read(f.outside.join("c.txt")).unwrap(), b"ccc");
    let OpOutcome::Failed(detail) = &item(&summary, &f.source.join("afuera")).outcome else {
        panic!("{summary:?}");
    };
    assert!(matches!(
        parse_failure(detail),
        Some(OpFailure::LinkNotMoved { .. })
    ));
}

#[test]
fn reemplazar_cambia_el_enlace_anterior_pero_nunca_una_carpeta() {
    let Some(f) = fixture() else { return };
    let copy = f.dest.join("proyecto");
    fs::create_dir_all(copy.join("adentro")).unwrap();
    fs::write(copy.join("adentro").join("mio.txt"), b"mio").unwrap();
    assert!(make_junction(&copy.join("afuera"), &f.source));
    let req = copy_request(&f, ConflictPolicy::Overwrite);
    let summary = run_with(
        &copy_plan(&req, LinkMode::Recreate),
        &req,
        &Links::default(),
    );
    assert_eq!(summary.count_failed(), 1, "{summary:?}");
    assert_eq!(fs::read_link(copy.join("afuera")).unwrap(), f.outside);
    assert_eq!(
        item(&summary, &f.source.join("afuera")).dest_state,
        DestState::Replaced
    );
    assert_eq!(
        fs::read(copy.join("adentro").join("mio.txt")).unwrap(),
        b"mio"
    );
    assert!(
        f.source.join("a.txt").exists(),
        "lo que enlazaba el anterior"
    );
    assert!(
        fs::read_dir(&copy).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".naygo")),
        "no queda nada apartado"
    );
}

#[test]
fn si_falla_el_reemplazo_vuelve_lo_que_habia() {
    let Some(f) = fixture() else { return };
    let copy = f.dest.join("proyecto");
    fs::create_dir_all(&copy).unwrap();
    fs::write(copy.join("afuera"), b"archivo previo").unwrap();
    let req = copy_request(&f, ConflictPolicy::Overwrite);
    let platform = Links {
        denied: true,
        ..Default::default()
    };
    run_with(&copy_plan(&req, LinkMode::Recreate), &req, &platform);
    assert_eq!(fs::read(copy.join("afuera")).unwrap(), b"archivo previo");
}

#[test]
fn reemplazar_la_carpeta_entera_publica_con_enlaces_recreados_u_omitidos() {
    for mode in [LinkMode::Recreate, LinkMode::Skip] {
        let Some(f) = fixture() else { return };
        let copy = f.dest.join("proyecto");
        fs::create_dir(&copy).unwrap();
        fs::write(copy.join("viejo.txt"), b"viejo").unwrap();
        let req = copy_request(&f, ConflictPolicy::Overwrite);
        let mut plan = copy_plan(&req, mode);
        apply_folder_decision(&mut plan, &copy, FolderDecision::Replace);
        let summary = run_with(&plan, &req, &Links::default());
        assert_eq!(summary.count_failed(), 0, "{mode:?}: {summary:?}");
        assert!(!copy.join("viejo.txt").exists(), "{mode:?}");
        assert_eq!(is_link(&copy.join("adentro")), mode == LinkMode::Recreate);
        if mode == LinkMode::Recreate {
            // Apunta al destino final, no a la carpeta de preparación.
            assert_eq!(
                fs::read_link(copy.join("adentro")).unwrap(),
                copy.join("sub")
            );
        }
    }
}

#[test]
fn mover_reemplazando_la_carpeta_retira_los_enlaces_del_origen() {
    let Some(f) = fixture() else { return };
    let copy = f.dest.join("proyecto");
    fs::create_dir(&copy).unwrap();
    fs::write(copy.join("viejo.txt"), b"viejo").unwrap();
    let req = OpRequest {
        conflict: ConflictPolicy::Overwrite,
        ..transfer(true, vec![f.source.clone()], f.dest.clone())
    };
    let mut plan = plan(&req).unwrap();
    apply_folder_decision(&mut plan, &copy, FolderDecision::Replace);
    let summary = run_with(&plan, &req, &Links::default());
    assert_eq!(summary.count_failed(), 0, "{summary:?}");
    assert!(!f.source.exists(), "{summary:?}");
    assert_eq!(fs::read_link(copy.join("afuera")).unwrap(), f.outside);
    assert_eq!(fs::read(f.outside.join("c.txt")).unwrap(), b"ccc");
}

#[test]
fn mover_no_quita_un_enlace_que_cambio_mientras_se_movia() {
    for replace in [false, true] {
        let Some(f) = fixture() else { return };
        let other = f.dest.join("otra");
        fs::create_dir(&other).unwrap();
        let copy = f.dest.join("proyecto");
        let req = transfer(true, vec![f.source.clone()], f.dest.clone());
        if replace {
            fs::create_dir(&copy).unwrap();
        }
        let mut plan = plan(&req).unwrap();
        if replace {
            apply_folder_decision(&mut plan, &copy, FolderDecision::Replace);
        }
        let platform = Links {
            other_volume: true,
            retarget: Some(other.clone()),
            ..Default::default()
        };
        let summary = run_with(&plan, &req, &platform);
        for name in ["adentro", "afuera"] {
            let link = f.source.join(name);
            assert_eq!(
                fs::read_link(&link).unwrap(),
                other,
                "{replace}: {summary:?}"
            );
            assert!(
                matches!(item(&summary, &link).outcome, OpOutcome::Failed(_)),
                "{replace}: {summary:?}"
            );
        }
    }
}

#[test]
fn si_un_enlace_no_se_puede_crear_reemplazar_deja_origen_y_destino_como_estaban() {
    let Some(f) = fixture() else { return };
    let copy = f.dest.join("proyecto");
    fs::create_dir(&copy).unwrap();
    fs::write(copy.join("viejo.txt"), b"viejo").unwrap();
    let req = transfer(true, vec![f.source.clone()], f.dest.clone());
    let mut plan = plan(&req).unwrap();
    apply_folder_decision(&mut plan, &copy, FolderDecision::Replace);
    let platform = Links {
        other_volume: true,
        denied: true,
        ..Default::default()
    };
    let summary = run_with(&plan, &req, &platform);
    assert!(summary.count_failed() > 0, "{summary:?}");
    assert_eq!(fs::read(copy.join("viejo.txt")).unwrap(), b"viejo");
    assert_eq!(fs::read(f.source.join("a.txt")).unwrap(), b"a");
    assert!(is_link(&f.source.join("adentro")) && is_link(&f.source.join("afuera")));
}

#[test]
fn deshacer_reconoce_la_carpeta_copiada_con_sus_enlaces() {
    let Some(f) = fixture() else { return };
    let req = copy_request(&f, ConflictPolicy::Skip);
    let summary = run_with(
        &copy_plan(&req, LinkMode::Recreate),
        &req,
        &Links::default(),
    );
    let actions = undo::build_undo(&req, &summary).expect("deshacible");
    let undo::UndoAction::TrashCreatedTree { files, dirs, .. } = &actions[0] else {
        panic!("se esperaba la carpeta como unidad: {actions:?}");
    };
    let copy = f.dest.join("proyecto");
    let expected = undo::tree_expectation(files, dirs);
    assert!(undo::tree_is_exclusively_ours(&copy, &expected));
    // Otro enlace con el mismo nombre ya no es el que dejó la copia.
    fs::remove_dir(copy.join("afuera")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert!(make_junction(&copy.join("extra"), &f.source));
    assert!(!undo::tree_is_exclusively_ours(&copy, &expected));
}

#[test]
fn retomar_conserva_lo_que_se_eligio_con_los_enlaces() {
    let Some(f) = fixture() else { return };
    let plan = copy_plan(&copy_request(&f, ConflictPolicy::Skip), LinkMode::Recreate);
    let mut saved: OpPlan = serde_json::from_str(&serde_json::to_string(&plan).unwrap()).unwrap();
    assert!(saved.links.found.is_empty(), "sólo sirve para preguntar");
    saved.links.found = plan.links.found.clone();
    assert_eq!(saved, plan);
    // Un plan guardado por una versión anterior no trae el campo.
    let mut old = serde_json::to_value(&plan).unwrap();
    old.as_object_mut().unwrap().remove("links");
    let old: OpPlan = serde_json::from_value(old).unwrap();
    assert_eq!(old.links, LinkPlan::default());
}
