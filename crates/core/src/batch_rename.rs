// Naygo — batch-rename avanzado (R3): plantillas con comodines + preview puro.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Motor del renombrado en lote. TODO es puro y testeable: la UI manda los ítems
//! (ruta + fecha de modificación), el `BatchSpec` (plantilla, buscar/reemplazar,
//! mayúsculas, contador) y los nombres existentes del directorio; `preview` devuelve
//! las filas Antes→Después con su estado (ok / sin cambio / inválido / colisión).
//! La MISMA simulación que detecta colisiones produce el orden de ejecución seguro
//! (shifts tipo foto1→foto2, foto2→foto3 se ordenan solos; los ciclos a↔b se marcan
//! colisión en v1). Aplicar = un `OpKind::BatchRename` (una sola op deshacible).
//!
//! Comodines (alias ES/EN; desconocido queda literal, como `{fecha}` del pegado):
//! `{nombre}`/`{name}`, `{ext}`, `{n}`/`{n:K}` (contador con padding), y de la fecha
//! de modificación del archivo: `{dia}`/`{day}`, `{mes}`/`{month}`, `{año}`/`{anio}`/
//! `{year}`, `{hora}`/`{hour}`, `{min}`, `{seg}`/`{sec}`.

use crate::clipboard::naming::civil_from_epoch;
use crate::ops::is_valid_name;
use std::ffi::OsStr;
use std::path::PathBuf;

/// Transformación de mayúsculas aplicada al final del pipeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaseTransform {
    #[default]
    None,
    Lower,
    Upper,
    /// Primera letra de cada palabra en mayúscula, el resto en minúscula.
    Title,
}

/// Especificación del lote (lo que la UI edita en vivo).
#[derive(Clone, Debug)]
pub struct BatchSpec {
    /// Plantilla con comodines. Con `include_ext = false` transforma solo el STEM.
    pub template: String,
    /// `true`: la plantilla produce el nombre COMPLETO (y `{ext}` está disponible).
    /// `false` (default): la extensión original se conserva tal cual.
    pub include_ext: bool,
    /// Buscar (vacío = paso desactivado). Se aplica DESPUÉS de la plantilla.
    pub find: String,
    pub replace: String,
    /// `find`/`replace` como regex (grupos `$1`). Inválida → todas las filas Invalid.
    pub use_regex: bool,
    pub case: CaseTransform,
    /// Contador `{n}`: valor del primer ítem y paso entre ítems.
    pub counter_start: i64,
    pub counter_step: i64,
}

impl Default for BatchSpec {
    fn default() -> Self {
        Self {
            template: "{nombre}".into(),
            include_ext: false,
            find: String::new(),
            replace: String::new(),
            use_regex: false,
            case: CaseTransform::None,
            counter_start: 1,
            counter_step: 1,
        }
    }
}

/// Un ítem del lote: ruta + fecha de modificación (para los comodines de fecha).
#[derive(Clone, Debug)]
pub struct BatchItem {
    pub path: PathBuf,
    pub modified_epoch_secs: Option<u64>,
}

/// Estado de una fila del preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowStatus {
    Ok,
    /// El nombre no cambia (fila atenuada; no cuenta como cambio).
    Unchanged,
    /// Nombre inválido (caracteres prohibidos, vacío) o regex mala — con motivo.
    Invalid(String),
    /// El nombre contiene unidades que la interfaz textual actual no puede representar.
    /// Se conserva una forma escapada para mostrarlo y se bloquea el renombrado.
    Unrepresentable,
    /// Chocaría con otro resultado del lote, con un archivo existente que no se
    /// libera, o forma un ciclo (swap) — no soportado en v1.
    Collision,
}

/// Una fila Antes→Después del preview.
#[derive(Clone, Debug)]
pub struct PreviewRow {
    pub path: PathBuf,
    pub old_name: String,
    pub new_name: String,
    pub status: RowStatus,
}

/// Calcula el preview completo del lote. `existing_names` = nombres actuales del
/// directorio (incluidos los del propio lote); `utc_offset_secs` = offset local
/// que provee platform (core no conoce la zona horaria).
pub fn preview(
    items: &[BatchItem],
    spec: &BatchSpec,
    existing_names: &[String],
    utc_offset_secs: i64,
) -> Vec<PreviewRow> {
    let parent = items
        .first()
        .and_then(|item| item.path.parent())
        .unwrap_or_else(|| std::path::Path::new(""));
    let paths: Vec<_> = existing_names
        .iter()
        .map(|name| parent.join(name))
        .collect();
    preview_with_paths(items, spec, &paths, utc_offset_secs)
}

/// Variante para varios directorios: los nombres ocupados se identifican por ruta completa.
/// La numeración sigue el orden global de `items`; no consulta el filesystem.
pub fn preview_with_paths(
    items: &[BatchItem],
    spec: &BatchSpec,
    existing_paths: &[PathBuf],
    utc_offset_secs: i64,
) -> Vec<PreviewRow> {
    // Regex compilada una vez; inválida → todas las filas Invalid con el motivo.
    let regex = if spec.use_regex && !spec.find.is_empty() {
        match regex::Regex::new(&spec.find) {
            Ok(r) => Some(r),
            Err(e) => {
                return items
                    .iter()
                    .map(|it| PreviewRow {
                        path: it.path.clone(),
                        old_name: file_name_of(it),
                        new_name: String::new(),
                        status: if is_filename_representable(it) {
                            RowStatus::Invalid(format!("regex: {e}"))
                        } else {
                            RowStatus::Unrepresentable
                        },
                    })
                    .collect();
            }
        }
    } else {
        None
    };

    let mut rows: Vec<PreviewRow> = items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let old_name = file_name_of(it);
            if !is_filename_representable(it) {
                return PreviewRow {
                    path: it.path.clone(),
                    old_name,
                    new_name: String::new(),
                    status: RowStatus::Unrepresentable,
                };
            }
            let counter = spec.counter_start + (i as i64) * spec.counter_step;
            let new_name = compute_name(
                &old_name,
                it,
                spec,
                regex.as_ref(),
                counter,
                utc_offset_secs,
            );
            let status = if new_name == old_name {
                RowStatus::Unchanged
            } else if !is_valid_name(&new_name) {
                RowStatus::Invalid(new_name.clone())
            } else {
                RowStatus::Ok // colisiones se resuelven abajo, con el lote completo
            };
            PreviewRow {
                path: it.path.clone(),
                old_name,
                new_name,
                status,
            }
        })
        .collect();

    mark_path_collisions(&mut rows, existing_paths);
    rows
}

/// `true` si el lote se puede aplicar: ninguna fila inválida/colisión y ≥1 cambio.
pub fn can_apply(rows: &[PreviewRow]) -> bool {
    let mut any_change = false;
    for r in rows {
        match r.status {
            RowStatus::Ok => any_change = true,
            RowStatus::Unchanged => {}
            RowStatus::Invalid(_) | RowStatus::Unrepresentable | RowStatus::Collision => {
                return false;
            }
        }
    }
    any_change
}

/// Orden de ejecución seguro de las filas `Ok` (índices sobre `rows`): cada paso va
/// después de quien libera su destino. Es la MISMA simulación de `mark_collisions`,
/// así que con un preview aplicable nunca falla. La usa el plan del `BatchRename`.
pub fn execution_order(rows: &[PreviewRow]) -> Vec<usize> {
    let changed: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].status == RowStatus::Ok)
        .collect();
    simulate(rows, &changed, &occupied_from(rows, &[])).0
}

// ── internos ────────────────────────────────────────────────────────────────

fn file_name_of(it: &BatchItem) -> String {
    let Some(name) = it.path.file_name() else {
        return String::new();
    };
    #[cfg(unix)]
    if let Some(name) = name.to_str() {
        return name.to_owned();
    }
    display_file_name(name)
}

fn is_filename_representable(it: &BatchItem) -> bool {
    let Some(name) = it.path.file_name() else {
        return false;
    };
    #[cfg(unix)]
    {
        name.to_str().is_some()
    }
    #[cfg(not(unix))]
    {
        let _ = name;
        true
    }
}

fn display_file_name(name: &OsStr) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut display = String::new();
        let mut remaining = name.as_bytes();
        while !remaining.is_empty() {
            match std::str::from_utf8(remaining) {
                Ok(valid) => {
                    append_escaped_text(&mut display, valid);
                    break;
                }
                Err(error) => {
                    let valid_len = error.valid_up_to();
                    if valid_len > 0 {
                        // `valid_up_to` identifies a valid UTF-8 prefix.
                        let valid = std::str::from_utf8(&remaining[..valid_len])
                            .expect("valid_up_to must be a UTF-8 boundary");
                        append_escaped_text(&mut display, valid);
                    }
                    let invalid_len = error.error_len().unwrap_or(remaining.len() - valid_len);
                    for byte in &remaining[valid_len..valid_len + invalid_len] {
                        use std::fmt::Write as _;
                        let _ = write!(display, "\\x{byte:02X}");
                    }
                    remaining = &remaining[valid_len + invalid_len..];
                }
            }
        }
        display
    }
    #[cfg(not(unix))]
    {
        name.to_string_lossy().into_owned()
    }
}

#[cfg(unix)]
fn append_escaped_text(output: &mut String, text: &str) {
    for character in text.chars() {
        output.extend(character.escape_default());
    }
}

/// Pipeline de un nombre: plantilla → buscar/reemplazar → mayúsculas → re-adjuntar
/// extensión si la plantilla no la incluye.
fn compute_name(
    old_name: &str,
    it: &BatchItem,
    spec: &BatchSpec,
    regex: Option<&regex::Regex>,
    counter: i64,
    utc_offset_secs: i64,
) -> String {
    // Separar stem/extensión al estilo del rename inline: el punto final manda y
    // los dotfiles (".gitignore") cuentan como sin extensión.
    let split = old_name
        .rsplit_once('.')
        .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty());
    let (stem, ext) = match split {
        Some((s, e)) => (s, Some(e)),
        None => (old_name, None),
    };

    // `{nombre}` es SIEMPRE el stem; `include_ext` solo decide si la plantilla
    // produce el nombre completo o si la extensión original se re-adjunta al final.
    let mut name = expand_tokens(&spec.template, stem, ext, it, counter, utc_offset_secs);

    if !spec.find.is_empty() {
        name = match regex {
            Some(r) => r.replace_all(&name, spec.replace.as_str()).into_owned(),
            None => name.replace(&spec.find, &spec.replace),
        };
    }

    name = match spec.case {
        CaseTransform::None => name,
        CaseTransform::Lower => name.to_lowercase(),
        CaseTransform::Upper => name.to_uppercase(),
        CaseTransform::Title => title_case(&name),
    };

    if !spec.include_ext {
        if let Some(e) = ext {
            name.push('.');
            name.push_str(e);
        }
    }
    name
}

/// Expande los comodines `{...}` de la plantilla. Desconocidos quedan literales.
fn expand_tokens(
    template: &str,
    base: &str,
    ext: Option<&str>,
    it: &BatchItem,
    counter: i64,
    utc_offset_secs: i64,
) -> String {
    // Fecha de modificación en hora local (epoch + offset, saturando en 0).
    let civil = it
        .modified_epoch_secs
        .map(|s| civil_from_epoch(s.saturating_add_signed(utc_offset_secs)));
    let date_part = |idx: usize| -> String {
        match civil {
            Some((y, mo, d, h, mi, s)) => match idx {
                0 => format!("{d:02}"),
                1 => format!("{mo:02}"),
                2 => format!("{y:04}"),
                3 => format!("{h:02}"),
                4 => format!("{mi:02}"),
                _ => format!("{s:02}"),
            },
            None => String::new(),
        }
    };

    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]); // '{' sin cerrar: literal
            break;
        };
        let token = &after[..close];
        let expanded: Option<String> = match token {
            "nombre" | "name" => Some(base.to_string()),
            "ext" => Some(ext.unwrap_or_default().to_string()),
            "n" => Some(counter.to_string()),
            "dia" | "day" => Some(date_part(0)),
            "mes" | "month" => Some(date_part(1)),
            "año" | "anio" | "year" => Some(date_part(2)),
            "hora" | "hour" => Some(date_part(3)),
            "min" => Some(date_part(4)),
            "seg" | "sec" => Some(date_part(5)),
            _ => token.strip_prefix("n:").and_then(|w| {
                let width: usize = w.parse().ok().filter(|&w| (1..=10).contains(&w))?;
                Some(format!("{counter:0width$}"))
            }),
        };
        match expanded {
            Some(s) => out.push_str(&s),
            None => {
                out.push('{');
                out.push_str(token);
                out.push('}');
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Title Case: primera letra alfabética de cada palabra en mayúscula, el resto en
/// minúscula. Separadores de palabra: espacio, '-', '_' y '.'.
fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at_word_start = true;
    for c in s.chars() {
        if c == ' ' || c == '-' || c == '_' || c == '.' {
            at_word_start = true;
            out.push(c);
        } else if at_word_start {
            out.extend(c.to_uppercase());
            at_word_start = false;
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out
}

/// Rutas ocupadas al inicio, incluyendo fuentes que falten en el snapshot de la UI.
fn occupied_from(
    rows: &[PreviewRow],
    existing: &[PathBuf],
) -> std::collections::HashSet<crate::path_identity::PathIdentityKey> {
    let mut occ: std::collections::HashSet<_> = existing
        .iter()
        .map(|path| crate::path_identity::key(path))
        .collect();
    for r in rows {
        occ.insert(crate::path_identity::key(&r.path));
    }
    occ
}

/// Orden en que se puede renombrar cada par `(origen, destino)` sin pisar nada, y los índices que
/// no pueden correr (ciclo, destino repetido u ocupado por algo que no se libera). `occupied(i)`
/// dice si el destino del par `i` existe antes de empezar.
///
/// Consulta cada destino UNA vez: un par con el destino ocupado espera a que otro lo libere y se
/// agenda en ese momento. Reintentar todos los pendientes en vueltas costaba n² al renumerar en
/// cadena (`foto1→foto2`, `foto2→foto3`…).
pub(crate) fn rename_order(
    pairs: &[(
        crate::path_identity::PathIdentityKey,
        crate::path_identity::PathIdentityKey,
    )],
    mut occupied: impl FnMut(usize) -> bool,
) -> (Vec<usize>, Vec<usize>) {
    use std::collections::{HashMap, HashSet, VecDeque};
    let mut order = Vec::with_capacity(pairs.len());
    let mut scheduled = vec![false; pairs.len()];
    let mut freed = HashSet::new();
    let mut reserved = HashSet::new();
    // Destino ocupado → pares que lo esperan, en el orden del lote.
    let mut waiting: HashMap<_, VecDeque<usize>> = HashMap::new();
    for (index, (from, to)) in pairs.iter().enumerate() {
        if reserved.contains(to) {
            continue;
        }
        // Puede correr si el destino está libre, lo liberó un par ya agendado, o es el propio
        // origen (cambio sólo de mayúsculas).
        let runnable = freed.contains(to) || from == to || !occupied(index);
        if !runnable {
            waiting.entry(to).or_default().push_back(index);
            continue;
        }
        let mut next = Some(index);
        while let Some(current) = next {
            let (from, to) = &pairs[current];
            order.push(current);
            scheduled[current] = true;
            freed.insert(from);
            reserved.insert(to);
            // Agendar `current` libera su origen: corre quien lo esperaba, salvo que ese nombre
            // ya lo haya tomado otro.
            next = if reserved.contains(from) {
                None
            } else {
                waiting.get_mut(from).and_then(VecDeque::pop_front)
            };
        }
    }
    let stuck = (0..pairs.len()).filter(|&i| !scheduled[i]).collect();
    (order, stuck)
}

/// Simula la ejecución de las filas `changed`. Devuelve el orden logrado y los índices de fila que
/// quedaron atascados (ver [`rename_order`]).
fn simulate(
    rows: &[PreviewRow],
    changed: &[usize],
    occupied: &std::collections::HashSet<crate::path_identity::PathIdentityKey>,
) -> (Vec<usize>, Vec<usize>) {
    // Una ruta sin carpeta padre no se puede renombrar: queda atascada.
    let (runnable, mut stuck): (Vec<usize>, Vec<usize>) = changed
        .iter()
        .partition(|&&i| rows[i].path.parent().is_some());
    let pairs: Vec<_> = runnable
        .iter()
        .map(|&i| {
            let path = &rows[i].path;
            (
                crate::path_identity::key(path),
                crate::path_identity::key(&path.with_file_name(&rows[i].new_name)),
            )
        })
        .collect();
    let (order, blocked) = rename_order(&pairs, |i| occupied.contains(&pairs[i].1));
    stuck.extend(blocked.into_iter().map(|i| runnable[i]));
    (order.into_iter().map(|i| runnable[i]).collect(), stuck)
}

/// Marca `Collision` en las filas que la simulación no pudo ejecutar.
fn mark_path_collisions(rows: &mut [PreviewRow], existing: &[PathBuf]) {
    let changed: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].status == RowStatus::Ok)
        .collect();
    let occ = occupied_from(rows, existing);
    let (_, stuck) = simulate(rows, &changed, &occ);
    for i in stuck {
        rows[i].status = RowStatus::Collision;
    }
}

#[cfg(test)]
fn mark_collisions(rows: &mut [PreviewRow], existing: &[String]) {
    let parent = rows
        .first()
        .and_then(|row| row.path.parent())
        .unwrap_or_else(|| std::path::Path::new(""));
    let paths: Vec<_> = existing.iter().map(|name| parent.join(name)).collect();
    mark_path_collisions(rows, &paths);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, epoch: Option<u64>) -> BatchItem {
        BatchItem {
            path: PathBuf::from(format!("D:/x/{name}")),
            modified_epoch_secs: epoch,
        }
    }

    fn spec(template: &str) -> BatchSpec {
        BatchSpec {
            template: template.into(),
            ..BatchSpec::default()
        }
    }

    fn names(rows: &[PreviewRow]) -> Vec<&str> {
        rows.iter().map(|r| r.new_name.as_str()).collect()
    }

    #[test]
    fn rename_order_en_cadena_consulta_cada_destino_una_vez() {
        // foto0→foto1, foto1→foto2…: sólo el último destino está libre. Con una vuelta por
        // archivo eran ~2 millones de consultas. Se cuentan, sin depender del reloj.
        const N: usize = 2_000;
        let key = |i: usize| crate::path_identity::key(&PathBuf::from(format!("base/foto{i}")));
        let pairs: Vec<_> = (0..N).map(|i| (key(i), key(i + 1))).collect();
        let mut queries = 0usize;
        let (order, stuck) = rename_order(&pairs, |i| {
            queries += 1;
            i + 1 < N
        });
        let expected: Vec<usize> = (0..N).rev().collect();
        assert_eq!(order, expected, "cada destino queda libre antes de usarse");
        assert!(stuck.is_empty());
        assert_eq!(queries, N);
    }

    #[test]
    fn rename_order_coincide_con_la_simulacion_por_vueltas() {
        // Referencia: el algoritmo simple (reintentar todos en vueltas) sobre todos los lotes de
        // 4 archivos con destinos entre 6 nombres. Un lote es aplicable en uno si y sólo si lo es
        // en el otro, y el orden nunca pisa un nombre ocupado.
        let key = |i: usize| crate::path_identity::key(&PathBuf::from(format!("base/n{i}")));
        for code in 0..6usize.pow(4) {
            let to: Vec<usize> = (0..4).map(|d| code / 6usize.pow(d) % 6).collect();
            let pairs: Vec<_> = to
                .iter()
                .enumerate()
                .map(|(i, &t)| (key(i), key(t)))
                .collect();
            let mut occ: std::collections::HashSet<usize> = (0..5).collect(); // n4 es ajeno
            let mut pending: Vec<usize> = (0..4).collect();
            loop {
                let before = pending.len();
                pending.retain(|&i| {
                    let run = to[i] == i || !occ.contains(&to[i]);
                    if run {
                        occ.remove(&i);
                        occ.insert(to[i]);
                    }
                    !run
                });
                if pending.len() == before {
                    break;
                }
            }
            let (order, stuck) = rename_order(&pairs, |i| to[i] < 5);
            assert_eq!(stuck.is_empty(), pending.is_empty(), "lote {to:?}");
            let mut occ: std::collections::HashSet<usize> = (0..5).collect();
            for i in order {
                assert!(occ.remove(&i), "lote {to:?}");
                assert!(occ.insert(to[i]), "lote {to:?} pisa n{}", to[i]);
            }
        }
    }

    #[test]
    fn nombre_y_contador_con_padding() {
        let items = vec![item("a.txt", None), item("b.txt", None)];
        let rows = preview(&items, &spec("{nombre}_{n:3}"), &[], 0);
        assert_eq!(names(&rows), vec!["a_001.txt", "b_002.txt"]);
        assert!(rows.iter().all(|r| r.status == RowStatus::Ok));
    }

    #[test]
    fn contador_con_inicio_y_paso() {
        let items = vec![item("a.txt", None), item("b.txt", None)];
        let mut s = spec("foto{n}");
        s.counter_start = 10;
        s.counter_step = 5;
        assert_eq!(
            names(&preview(&items, &s, &[], 0)),
            vec!["foto10.txt", "foto15.txt"]
        );
    }

    #[test]
    fn comodines_de_fecha_es_y_en_con_offset() {
        // 2021-01-01 13:45:30 UTC; offset -3h (Chile verano) → 10:45:30 local.
        let epoch = 1_609_508_730;
        let items = vec![item("f.jpg", Some(epoch))];
        let rows = preview(
            &items,
            &spec("{año}-{mes}-{dia} {hora}{min}{seg}"),
            &[],
            -3 * 3600,
        );
        assert_eq!(names(&rows), vec!["2021-01-01 104530.jpg"]);
        let rows = preview(
            &items,
            &spec("{year}-{month}-{day} {hour}{min}{sec}"),
            &[],
            -3 * 3600,
        );
        assert_eq!(names(&rows), vec!["2021-01-01 104530.jpg"]);
    }

    #[test]
    fn sin_fecha_los_tokens_expanden_vacio() {
        let rows = preview(&[item("f.txt", None)], &spec("x{dia}{hora}"), &[], 0);
        assert_eq!(names(&rows), vec!["x.txt"]);
    }

    #[test]
    fn token_desconocido_queda_literal() {
        let rows = preview(&[item("f.txt", None)], &spec("{otro}-{nombre}"), &[], 0);
        assert_eq!(names(&rows), vec!["{otro}-f.txt"]);
    }

    #[test]
    fn include_ext_da_control_total_del_nombre() {
        let items = vec![item("informe.pdf", None)];
        let mut s = spec("{nombre}.{ext}.bak");
        s.include_ext = true;
        assert_eq!(names(&preview(&items, &s, &[], 0)), vec!["informe.pdf.bak"]);
    }

    #[test]
    fn buscar_reemplazar_plano_y_orden_del_pipeline() {
        // El find/replace corre DESPUÉS de la plantilla (ve el resultado expandido).
        let items = vec![item("IMG_2021.jpg", None)];
        let mut s = spec("{nombre}");
        s.find = "IMG_".into();
        s.replace = "Foto ".into();
        assert_eq!(names(&preview(&items, &s, &[], 0)), vec!["Foto 2021.jpg"]);
    }

    #[test]
    fn regex_con_grupos() {
        let items = vec![item("2021-01-05 viaje.jpg", None)];
        let mut s = spec("{nombre}");
        s.use_regex = true;
        s.find = r"^(\d{4})-(\d{2})-(\d{2}) ".into();
        s.replace = "$3-$2-$1 ".into();
        assert_eq!(
            names(&preview(&items, &s, &[], 0)),
            vec!["05-01-2021 viaje.jpg"]
        );
    }

    #[test]
    fn regex_invalida_marca_todas_las_filas() {
        let items = vec![item("a.txt", None), item("b.txt", None)];
        let mut s = spec("{nombre}");
        s.use_regex = true;
        s.find = "(".into();
        let rows = preview(&items, &s, &[], 0);
        assert!(rows
            .iter()
            .all(|r| matches!(r.status, RowStatus::Invalid(_))));
        assert!(!can_apply(&rows));
    }

    #[test]
    fn transformaciones_de_mayusculas() {
        let items = vec![item("MI archivo-de_prueba.TXT", None)];
        let mut s = spec("{nombre}");
        s.case = CaseTransform::Lower;
        assert_eq!(
            names(&preview(&items, &s, &[], 0)),
            vec!["mi archivo-de_prueba.TXT"]
        );
        s.case = CaseTransform::Title;
        assert_eq!(
            names(&preview(&items, &s, &[], 0)),
            vec!["Mi Archivo-De_Prueba.TXT"]
        );
    }

    #[test]
    fn sin_cambio_es_unchanged_y_no_habilita_aplicar() {
        let rows = preview(
            &[item("a.txt", None)],
            &spec("{nombre}"),
            &["a.txt".into()],
            0,
        );
        assert_eq!(rows[0].status, RowStatus::Unchanged);
        assert!(!can_apply(&rows));
    }

    #[test]
    fn nombre_invalido_se_marca() {
        let mut s = spec("{nombre}");
        s.find = "a".into();
        s.replace = "a/b".into();
        let rows = preview(&[item("a.txt", None)], &s, &[], 0);
        assert!(matches!(rows[0].status, RowStatus::Invalid(_)));
    }

    #[test]
    fn duplicado_interno_es_colision() {
        let items = vec![item("a.txt", None), item("b.txt", None)];
        let rows = preview(&items, &spec("igual"), &[], 0);
        // El primero alcanza a tomar el nombre; el segundo queda en colisión.
        assert_eq!(rows[0].status, RowStatus::Ok);
        assert_eq!(rows[1].status, RowStatus::Collision);
        assert!(!can_apply(&rows));
    }

    #[test]
    fn carpetas_distintas_admiten_nombres_iguales_y_aislan_colisiones() {
        let a = BatchItem {
            path: PathBuf::from("D:/a/original.txt"),
            modified_epoch_secs: None,
        };
        let b = BatchItem {
            path: PathBuf::from("D:/b/original.txt"),
            modified_epoch_secs: None,
        };
        let items = vec![a, b];
        let existing = vec![items[0].path.clone(), items[1].path.clone()];
        let rows = preview_with_paths(&items, &spec("mismo"), &existing, 0);
        assert!(rows.iter().all(|row| row.status == RowStatus::Ok));
        assert_eq!(names(&rows), vec!["mismo.txt", "mismo.txt"]);
        let mut occupied = existing;
        occupied.push(PathBuf::from("D:/a/mismo.txt"));
        let rows = preview_with_paths(&items, &spec("mismo"), &occupied, 0);
        assert_eq!(rows[0].status, RowStatus::Collision);
        assert_eq!(rows[1].status, RowStatus::Ok);
        let rows = preview_with_paths(&items, &spec("nuevo{n}"), &[], 0);
        assert_eq!(names(&rows), vec!["nuevo1.txt", "nuevo2.txt"]);
    }

    #[test]
    fn dependencias_se_resuelven_en_cada_directorio_sin_mezclar_nombres() {
        let items = vec![
            BatchItem {
                path: PathBuf::from("D:/a/foto1.jpg"),
                modified_epoch_secs: None,
            },
            BatchItem {
                path: PathBuf::from("D:/a/foto2.jpg"),
                modified_epoch_secs: None,
            },
            BatchItem {
                path: PathBuf::from("D:/b/foto1.jpg"),
                modified_epoch_secs: None,
            },
        ];
        let mut s = spec("foto{n}");
        s.counter_start = 2;
        let existing: Vec<_> = items.iter().map(|item| item.path.clone()).collect();
        let rows = preview_with_paths(&items, &s, &existing, 0);
        assert!(can_apply(&rows));
        let order = execution_order(&rows);
        assert!(order.iter().position(|i| *i == 1) < order.iter().position(|i| *i == 0));
        assert_eq!(order.len(), 3);
    }

    #[test]
    fn choque_con_existente_que_no_se_libera_es_colision() {
        let existing = vec!["a.txt".into(), "ocupado.txt".into()];
        let rows = preview(&[item("a.txt", None)], &spec("ocupado"), &existing, 0);
        assert_eq!(rows[0].status, RowStatus::Collision);
    }

    #[test]
    fn shift_se_permite_y_ordena_y_swap_se_bloquea() {
        // Shift: foto1→foto2, foto2→foto3 (foto2 se libera) → válido, orden 2,3 antes.
        let items = vec![item("foto1.jpg", None), item("foto2.jpg", None)];
        let existing: Vec<String> = vec!["foto1.jpg".into(), "foto2.jpg".into()];
        let mut s = spec("foto{n}");
        s.counter_start = 2;
        let rows = preview(&items, &s, &existing, 0);
        assert!(rows.iter().all(|r| r.status == RowStatus::Ok));
        // El orden de ejecución libera foto2 primero (índice 1 antes que 0).
        assert_eq!(execution_order(&rows), vec![1, 0]);

        // Swap genuino a↔b (ciclo) → colisión en v1; filas armadas a mano.
        let rows = vec![
            PreviewRow {
                path: PathBuf::from("D:/x/a.txt"),
                old_name: "a.txt".into(),
                new_name: "b.txt".into(),
                status: RowStatus::Ok,
            },
            PreviewRow {
                path: PathBuf::from("D:/x/b.txt"),
                old_name: "b.txt".into(),
                new_name: "a.txt".into(),
                status: RowStatus::Ok,
            },
        ];
        let mut rows = rows;
        mark_collisions(&mut rows, &["a.txt".into(), "b.txt".into()]);
        assert!(rows.iter().all(|r| r.status == RowStatus::Collision));
    }

    #[test]
    fn cambio_solo_de_mayusculas_se_permite() {
        let existing = vec!["informe.txt".into()];
        let mut s = spec("{nombre}");
        s.case = CaseTransform::Upper;
        let rows = preview(&[item("informe.txt", None)], &s, &existing, 0);
        assert_eq!(rows[0].new_name, "INFORME.txt");
        assert_eq!(rows[0].status, RowStatus::Ok);
    }

    #[test]
    fn can_apply_exige_al_menos_un_cambio_y_cero_problemas() {
        assert!(!can_apply(&[]));
        let rows = preview(
            &[item("a.txt", None), item("b.txt", None)],
            &spec("{nombre}x"),
            &[],
            0,
        );
        assert!(can_apply(&rows));
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_filename_is_escaped_and_cannot_be_renamed() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let item = BatchItem {
            path: PathBuf::from(OsString::from_vec(b"/tmp/foto-\xff.jpg".to_vec())),
            modified_epoch_secs: None,
        };
        let rows = preview(&[item], &BatchSpec::default(), &[], 0);

        assert_eq!(rows[0].old_name, r"foto-\xFF.jpg");
        assert!(rows[0].new_name.is_empty());
        assert_eq!(rows[0].status, RowStatus::Unrepresentable);
        assert!(!can_apply(&rows));
    }

    #[cfg(unix)]
    #[test]
    fn valid_posix_backslash_is_preserved_by_default_template() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let item = BatchItem {
            path: PathBuf::from(OsString::from_vec(b"/tmp/foto\\b.jpg".to_vec())),
            modified_epoch_secs: None,
        };
        let rows = preview(&[item], &BatchSpec::default(), &[], 0);

        assert_eq!(rows[0].old_name, r"foto\b.jpg");
        assert_eq!(rows[0].new_name, r"foto\b.jpg");
        assert_eq!(rows[0].status, RowStatus::Unchanged);
    }
}
