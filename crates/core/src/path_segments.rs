// Naygo — soporte puro de la path-bar: breadcrumbs y autocompletado.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Funciones PURAS que alimentan la path-bar interactiva (sin egui ni I/O):
//! - `split_segments`: ruta → segmentos clicables con su ruta acumulada y el tipo
//!   de raíz (unidad, recurso de red u otra).
//! - `visible_tail`: con los anchos medidos por la interfaz, cuántas carpetas
//!   finales caben junto a la raíz y si va la ficha «…» en lugar de las ocultas.
//! - `split_edit_buffer`: texto en edición → (prefijo de carpeta padre, último
//!   segmento tecleado), para saber QUÉ carpeta listar y QUÉ filtrar.
//! - `filter_candidates`: filtra nombres por prefijo case-insensitive (el
//!   autocompletado del modo edición).

use std::path::{Component, Path, PathBuf, Prefix};

/// Tipo de raíz con que empieza una ruta: decide cómo se pinta la ficha raíz del breadcrumb.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootKind {
    /// Unidad con letra (`C:\`, también `\\?\C:\`): un segmento «C:».
    Drive,
    /// Recurso de red (`\\srv\share\`, también `\\?\UNC\srv\share\`): dos segmentos, «srv» y
    /// «share», que se muestran siempre juntos.
    Unc,
    /// Cualquier otra raíz (`\\?\Volume{…}\`, `\\.\COM1\`, la barra sola): un segmento.
    Other,
}

impl RootKind {
    /// Cuántos segmentos iniciales forman la raíz.
    pub fn segment_count(self) -> usize {
        match self {
            RootKind::Unc => 2,
            RootKind::Drive | RootKind::Other => 1,
        }
    }
}

/// Ruta dividida en segmentos clicables. Los primeros `root_len()` son la raíz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitPath {
    /// Tipo de raíz, o `None` si la ruta no empieza en una raíz absoluta.
    pub root: Option<RootKind>,
    /// `(etiqueta, ruta acumulada)` de cada segmento, de la raíz a la carpeta actual.
    pub segments: Vec<(String, PathBuf)>,
}

impl SplitPath {
    /// Cuántos segmentos iniciales son raíz (0 si no hay raíz).
    pub fn root_len(&self) -> usize {
        self.root.map_or(0, RootKind::segment_count)
    }
}

/// Etiquetas de la ficha raíz para un prefijo de Windows, sin el `\\?\` de las rutas extendidas.
fn root_labels(prefix: Prefix<'_>) -> (RootKind, Vec<String>) {
    let text = |s: &std::ffi::OsStr| s.to_string_lossy().into_owned();
    match prefix {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            (RootKind::Drive, vec![format!("{}:", char::from(letter))])
        }
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            (RootKind::Unc, vec![text(server), text(share)])
        }
        Prefix::Verbatim(name) | Prefix::DeviceNS(name) => (RootKind::Other, vec![text(name)]),
    }
}

/// Divide una ruta en segmentos `(etiqueta, ruta acumulada)` para pintar breadcrumbs clicables,
/// e indica si los primeros forman una raíz y de qué tipo:
/// - `D:\Empresas` → raíz `Drive`: «D:» (ruta `D:\`) y «Empresas».
/// - `\\srv\share\x` → raíz `Unc`: «srv» y «share» (ambos a `\\srv\share\`) y «x».
/// - `\\?\C:\x` y `\\?\UNC\srv\share\x` → igual que sin prefijo, pero las rutas lo conservan.
///
/// Una unidad sin barra (`D:`) es relativa al directorio actual de esa unidad: no se emite como
/// raíz (no es una ruta segura de navegar).
pub fn split_segments(path: &Path) -> SplitPath {
    let mut split = SplitPath {
        root: None,
        segments: Vec::new(),
    };
    let mut acc = PathBuf::new();
    // Raíz leída del prefijo que espera su barra para emitirse; el bool marca una unidad sin
    // barra (`D:`), que nunca se emite sola.
    let mut pending: Option<(RootKind, Vec<String>, bool)> = None;
    // Emite la raíz pendiente apuntando a `acc` con su barra final.
    fn flush(
        split: &mut SplitPath,
        acc: &mut PathBuf,
        pending: &mut Option<(RootKind, Vec<String>, bool)>,
    ) {
        if let Some((kind, labels, _)) = pending.take() {
            acc.push(std::path::MAIN_SEPARATOR_STR);
            split.root = Some(kind);
            for label in labels {
                split.segments.push((label, acc.clone()));
            }
        }
    }
    for comp in path.components() {
        match comp {
            Component::Prefix(prefix) => {
                acc.push(comp.as_os_str());
                let (kind, labels) = root_labels(prefix.kind());
                let relative_drive = matches!(prefix.kind(), Prefix::Disk(_));
                pending = Some((kind, labels, relative_drive));
            }
            Component::RootDir => {
                if pending.is_some() {
                    flush(&mut split, &mut acc, &mut pending);
                } else {
                    // Raíz sin prefijo (la barra sola): una ficha con la barra.
                    acc.push(std::path::MAIN_SEPARATOR_STR);
                    split.root = Some(RootKind::Other);
                    split
                        .segments
                        .push((acc.display().to_string(), acc.clone()));
                }
            }
            Component::Normal(name) => {
                // `\\?\UNC\srv\share\x` sin RootDir explícito: la raíz va igual antes que «x».
                if matches!(pending, Some((_, _, false))) {
                    flush(&mut split, &mut acc, &mut pending);
                }
                pending = None;
                acc.push(name);
                split
                    .segments
                    .push((name.to_string_lossy().into_owned(), acc.clone()));
            }
            // `.` y `..` no aparecen en rutas canónicas de los paneles; si llegaran,
            // se acumulan sin emitir segmento (no hay carpeta útil que clicar).
            Component::CurDir | Component::ParentDir => acc.push(comp.as_os_str()),
        }
    }
    // `\\?\UNC\srv\share` (sin barra final) no trae RootDir: es absoluta igual.
    if matches!(pending, Some((_, _, false))) {
        flush(&mut split, &mut acc, &mut pending);
    }
    split
}

/// Qué mostrar de las carpetas que siguen a la raíz: cuántas finales y si va la ficha «…».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrumbFit {
    /// Carpetas finales visibles (la actual incluida); 0 si la ruta es solo la raíz.
    pub tail: usize,
    /// Si va la ficha «…» en lugar de las carpetas ocultas del medio.
    pub ellipsis: bool,
}

/// Qué cabe en `available` px de las carpetas que siguen a la raíz.
///
/// `widths` son los anchos medidos de cada ficha (raíz incluida); entre dos fichas visibles va
/// un `separator` de ancho fijo. Prioridad cuando falta espacio: la raíz con su texto, luego la
/// carpeta actual, luego la ficha «…» (de ancho `ellipsis`) y por último las demás carpetas
/// finales. Es decir, primero se ocultan las del medio; si ni así cabe «…» junto a la raíz y la
/// actual, se omite «…»; y si aun así no cabe la actual, la interfaz la recorta con elipsis.
/// Con algún ancho aún sin medir (0) se muestra lo mínimo seguro: raíz, «…» y la actual.
///
/// `root_min` es el ancho al que la interfaz puede reducir la raíz (el servidor recortado con
/// elipsis, sin el recurso, en una ruta de red apretada). Si con la raíz completa «…» no cabe
/// junto a la actual, se prueba con la raíz en `root_min` antes de descartar «…»: la raíz cede
/// ancho hasta su mínimo antes de que se pierda el acceso a las carpetas ocultas. Pasar el ancho
/// natural de la raíz (o más) desactiva ese último recurso.
pub fn visible_tail(
    widths: &[f32],
    root_len: usize,
    available: f32,
    separator: f32,
    ellipsis: f32,
    root_min: f32,
) -> CrumbFit {
    let root_len = root_len.min(widths.len());
    let (root, tail) = widths.split_at(root_len);
    if tail.is_empty() {
        return CrumbFit {
            tail: 0,
            ellipsis: false,
        };
    }
    let only_current = CrumbFit {
        tail: 1,
        ellipsis: false,
    };
    // Una ficha real nunca mide 0 (lleva relleno): sin medir no se sabe qué cabe, y mostrar todo
    // empujaría la carpeta actual fuera del borde derecho.
    if widths.iter().any(|w| *w <= 0.0) {
        return CrumbFit {
            tail: 1,
            ellipsis: tail.len() > 1,
        };
    }
    // Ancho de una fila de fichas con sus separadores intermedios.
    let row = |items: &[f32]| -> f32 {
        items.iter().sum::<f32>() + separator * items.len().saturating_sub(1) as f32
    };
    // La raíz y lo que la sigue van separados; sin raíz no hay separador inicial.
    let after_root = if root.is_empty() {
        0.0
    } else {
        row(root) + separator
    };
    // Tolerancia de medio píxel lógico: los anchos medidos vienen redondeados.
    let fits = |needed: f32| needed <= available + 0.5;
    if fits(after_root + row(tail)) {
        return CrumbFit {
            tail: tail.len(),
            ellipsis: false,
        };
    }
    if tail.len() == 1 {
        return only_current;
    }
    let collapsed = after_root + ellipsis + separator;
    let found = (1..tail.len())
        .rev()
        .find(|&k| fits(collapsed + row(&tail[tail.len() - k..])));
    if let Some(k) = found {
        return CrumbFit {
            tail: k,
            ellipsis: true,
        };
    }
    // Último recurso: la raíz recortada a su mínimo y solo «…» + la actual.
    let current = tail[tail.len() - 1];
    if root_min + separator + ellipsis + separator + current <= available + 0.5 {
        return CrumbFit {
            tail: 1,
            ellipsis: true,
        };
    }
    only_current
}

/// Divide el texto del editor de ruta en `(prefijo padre, último segmento)`.
/// El prefijo padre INCLUYE el separador final, listo para concatenar un nombre
/// completado. Si no hay separador todavía, el padre es vacío (sin candidatos).
/// `"D:\Emp"` → `("D:\", "Emp")`; `"D:\Empresas\"` → `("D:\Empresas\", "")`.
pub fn split_edit_buffer(buffer: &str) -> (String, String) {
    match buffer.rfind(['\\', '/']) {
        Some(pos) => (buffer[..=pos].to_string(), buffer[pos + 1..].to_string()),
        None => (String::new(), buffer.to_string()),
    }
}

/// Filtra `names` por prefijo case-insensitive, conservando el orden de entrada,
/// hasta `max` resultados. Prefijo vacío → los primeros `max` nombres.
pub fn filter_candidates(names: &[String], prefix: &str, max: usize) -> Vec<String> {
    let needle = prefix.to_lowercase();
    names
        .iter()
        .filter(|n| n.to_lowercase().starts_with(&needle))
        .take(max)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(split: &SplitPath) -> Vec<&str> {
        split.segments.iter().map(|(l, _)| l.as_str()).collect()
    }

    #[test]
    fn split_raiz_de_unidad_es_una_ficha_sin_barra() {
        let split = split_segments(Path::new("C:\\"));
        assert_eq!(split.root, Some(RootKind::Drive));
        assert_eq!(split.root_len(), 1);
        assert_eq!(labels(&split), ["C:"]);
        // La etiqueta pierde la barra, pero la ruta navegable la conserva.
        assert_eq!(split.segments[0].1, PathBuf::from("C:\\"));
    }

    #[test]
    fn split_ruta_de_unidad_con_carpetas() {
        let split = split_segments(Path::new("C:\\a\\b"));
        assert_eq!(split.root, Some(RootKind::Drive));
        assert_eq!(labels(&split), ["C:", "a", "b"]);
        assert_eq!(split.segments[1].1, PathBuf::from("C:\\a"));
        assert_eq!(split.segments[2].1, PathBuf::from("C:\\a\\b"));
    }

    #[test]
    fn split_unc_son_dos_segmentos_de_raiz() {
        let split = split_segments(Path::new("\\\\srv\\share\\x"));
        assert_eq!(split.root, Some(RootKind::Unc));
        assert_eq!(split.root_len(), 2);
        assert_eq!(labels(&split), ["srv", "share", "x"]);
        // Servidor y recurso llevan a la raíz del recurso: el servidor solo no se lista.
        assert_eq!(split.segments[0].1, PathBuf::from("\\\\srv\\share\\"));
        assert_eq!(split.segments[1].1, PathBuf::from("\\\\srv\\share\\"));
        assert_eq!(split.segments[2].1, PathBuf::from("\\\\srv\\share\\x"));
    }

    #[test]
    fn split_unc_sin_barra_final_igual_tiene_raiz() {
        let split = split_segments(Path::new("\\\\srv\\share"));
        assert_eq!(split.root, Some(RootKind::Unc));
        assert_eq!(labels(&split), ["srv", "share"]);
    }

    #[test]
    fn split_verbatim_de_unidad_muestra_la_forma_sin_prefijo() {
        let split = split_segments(Path::new("\\\\?\\C:\\x"));
        assert_eq!(split.root, Some(RootKind::Drive));
        assert_eq!(labels(&split), ["C:", "x"]);
        // La ruta conserva el prefijo \\?\ para navegar sin perder el modo extendido.
        assert_eq!(split.segments[0].1, PathBuf::from("\\\\?\\C:\\"));
        assert_eq!(split.segments[1].1, PathBuf::from("\\\\?\\C:\\x"));
    }

    #[test]
    fn split_verbatim_unc_muestra_servidor_y_recurso() {
        let split = split_segments(Path::new("\\\\?\\UNC\\srv\\share\\x"));
        assert_eq!(split.root, Some(RootKind::Unc));
        assert_eq!(labels(&split), ["srv", "share", "x"]);
        assert_eq!(
            split.segments[1].1,
            PathBuf::from("\\\\?\\UNC\\srv\\share\\")
        );
        assert_eq!(
            split.segments[2].1,
            PathBuf::from("\\\\?\\UNC\\srv\\share\\x")
        );
    }

    #[test]
    fn split_verbatim_unc_sin_barra_final_igual_tiene_raiz() {
        let split = split_segments(Path::new("\\\\?\\UNC\\srv\\share"));
        assert_eq!(split.root, Some(RootKind::Unc));
        assert_eq!(labels(&split), ["srv", "share"]);
        assert_eq!(
            split.segments[1].1,
            PathBuf::from("\\\\?\\UNC\\srv\\share\\")
        );
    }

    #[test]
    fn split_ruta_vacia_no_emite_segmentos() {
        let split = split_segments(Path::new(""));
        assert!(split.segments.is_empty());
        assert_eq!(split.root, None);
    }

    // --- visible_tail: qué carpetas finales caben ---
    // Raíz «C:» de 40 px, separador de 14 px, ficha «…» de 22 px.
    const SEP: f32 = 14.0;
    const DOTS: f32 = 22.0;
    // Sin último recurso: la raíz no se puede reducir.
    const NO_MIN: f32 = f32::MAX;

    fn fit(tail: usize, ellipsis: bool) -> CrumbFit {
        CrumbFit { tail, ellipsis }
    }

    #[test]
    fn tail_cabe_todo() {
        // 40 + 14 + 50 + 14 + 60 + 14 + 70 = 262.
        let widths = [40.0, 50.0, 60.0, 70.0];
        assert_eq!(
            visible_tail(&widths, 1, 262.0, SEP, DOTS, NO_MIN),
            fit(3, false)
        );
        assert_eq!(
            visible_tail(&widths, 1, 500.0, SEP, DOTS, NO_MIN),
            fit(3, false)
        );
    }

    #[test]
    fn tail_solo_raiz_y_actual() {
        // Raíz + … + actual = 40 + 14 + 22 + 14 + 70 = 160; con la penúltima serían 234.
        let widths = [40.0, 50.0, 60.0, 70.0];
        assert_eq!(
            visible_tail(&widths, 1, 160.0, SEP, DOTS, NO_MIN),
            fit(1, true)
        );
        assert_eq!(
            visible_tail(&widths, 1, 233.0, SEP, DOTS, NO_MIN),
            fit(1, true)
        );
    }

    #[test]
    fn tail_raiz_actual_y_n_mas() {
        // 40 + 14 + 22 + 14 + 60 + 14 + 70 = 234 → caben las dos últimas.
        let widths = [40.0, 50.0, 60.0, 70.0, 80.0, 60.0, 70.0];
        assert_eq!(
            visible_tail(&widths, 1, 234.0, SEP, DOTS, NO_MIN),
            fit(2, true)
        );
        // Con 80 + 14 más (328) caben tres.
        assert_eq!(
            visible_tail(&widths, 1, 328.0, SEP, DOTS, NO_MIN),
            fit(3, true)
        );
    }

    #[test]
    fn tail_sin_sitio_para_la_elipsis_la_omite_antes_que_la_actual() {
        // Raíz + actual = 40 + 14 + 70 = 124 cabe; con «…» (160) no: «…» se va primero.
        let widths = [40.0, 50.0, 60.0, 70.0];
        assert_eq!(
            visible_tail(&widths, 1, 124.0, SEP, DOTS, NO_MIN),
            fit(1, false)
        );
        assert_eq!(
            visible_tail(&widths, 1, 159.0, SEP, DOTS, NO_MIN),
            fit(1, false)
        );
    }

    #[test]
    fn tail_raiz_y_actual_no_caben_ni_solas() {
        // Aunque no quepa nada, la actual sigue visible (se recorta con elipsis al final) y «…»
        // ya se fue antes que ella.
        let widths = [40.0, 50.0, 60.0, 300.0];
        assert_eq!(
            visible_tail(&widths, 1, 100.0, SEP, DOTS, NO_MIN),
            fit(1, false)
        );
        assert_eq!(
            visible_tail(&widths, 1, 0.0, SEP, DOTS, NO_MIN),
            fit(1, false)
        );
    }

    #[test]
    fn tail_una_sola_carpeta_que_no_cabe_no_pide_elipsis() {
        assert_eq!(
            visible_tail(&[40.0, 300.0], 1, 100.0, SEP, DOTS, NO_MIN),
            fit(1, false)
        );
    }

    #[test]
    fn tail_solo_raiz_no_tiene_carpetas_finales() {
        assert_eq!(
            visible_tail(&[40.0], 1, 10.0, SEP, DOTS, NO_MIN),
            fit(0, false)
        );
        assert_eq!(
            visible_tail(&[60.0, 70.0], 2, 500.0, SEP, DOTS, NO_MIN),
            fit(0, false)
        );
    }

    #[test]
    fn tail_unc_cuenta_servidor_y_recurso_como_raiz() {
        // srv 60 + 14 + share 70 = 144 de raíz; + 14 + 22 + 14 + 80 = 274.
        let widths = [60.0, 70.0, 50.0, 50.0, 80.0];
        assert_eq!(
            visible_tail(&widths, 2, 274.0, SEP, DOTS, NO_MIN),
            fit(1, true)
        );
        // Todo: 144 + 14 + 50 + 14 + 50 + 14 + 80 = 366.
        assert_eq!(
            visible_tail(&widths, 2, 366.0, SEP, DOTS, NO_MIN),
            fit(3, false)
        );
    }

    #[test]
    fn tail_unc_apretado_recorta_la_raiz_antes_de_perder_la_elipsis() {
        // Servidor 73 + 12 + recurso 52 = 137 de raíz; con la actual (40) y «…» no caben en 144,
        // pero con el servidor en su mínimo (55) sí: 55 + 12 + 20 + 12 + 40 = 139.
        let widths = [73.0, 52.0, 60.0, 60.0, 40.0];
        assert_eq!(
            visible_tail(&widths, 2, 144.0, 12.0, 20.0, NO_MIN),
            fit(1, false)
        );
        assert_eq!(
            visible_tail(&widths, 2, 144.0, 12.0, 20.0, 55.0),
            fit(1, true)
        );
        // Con 138 px ni así cabe «…»: se omite antes que recortar la actual.
        assert_eq!(
            visible_tail(&widths, 2, 138.0, 12.0, 20.0, 55.0),
            fit(1, false)
        );
        // Una raíz que no se puede reducir (o más ancha) no cambia nada.
        assert_eq!(
            visible_tail(&widths, 2, 144.0, 12.0, 20.0, 137.0),
            fit(1, false)
        );
    }

    #[test]
    fn tail_sin_medir_muestra_raiz_elipsis_y_actual() {
        // Antes de que la interfaz mida, los anchos valen 0: lo seguro es raíz, «…» y la actual
        // (mostrar todo empujaría la actual fuera del borde derecho).
        assert_eq!(
            visible_tail(&[0.0, 0.0, 0.0], 1, 500.0, SEP, DOTS, NO_MIN),
            fit(1, true)
        );
        // Basta con una ficha sin medir.
        assert_eq!(
            visible_tail(&[40.0, 50.0, 0.0], 1, 500.0, SEP, DOTS, NO_MIN),
            fit(1, true)
        );
        // Con una sola carpeta tras la raíz no hay nada que ocultar.
        assert_eq!(
            visible_tail(&[0.0, 0.0], 1, 500.0, SEP, DOTS, NO_MIN),
            fit(1, false)
        );
    }

    #[test]
    fn tail_sin_raiz_tambien_colapsa_el_medio() {
        // Sin raíz no hay separador inicial: … + 14 + 70 = 106.
        let widths = [50.0, 60.0, 70.0];
        assert_eq!(
            visible_tail(&widths, 0, 106.0, SEP, DOTS, NO_MIN),
            fit(1, true)
        );
        assert_eq!(
            visible_tail(&widths, 0, 208.0, SEP, DOTS, NO_MIN),
            fit(3, false)
        );
    }

    #[test]
    fn tail_raiz_mas_larga_que_la_lista_no_revienta() {
        assert_eq!(
            visible_tail(&[40.0], 2, 100.0, SEP, DOTS, NO_MIN),
            fit(0, false)
        );
    }

    #[test]
    fn split_edit_buffer_separa_padre_y_prefijo() {
        assert_eq!(
            split_edit_buffer("D:\\Emp"),
            ("D:\\".to_string(), "Emp".to_string())
        );
        assert_eq!(
            split_edit_buffer("D:\\Empresas\\"),
            ("D:\\Empresas\\".to_string(), "".to_string())
        );
        // Acepta también la barra normal (el usuario puede teclearla).
        assert_eq!(
            split_edit_buffer("D:/Empresas/IS"),
            ("D:/Empresas/".to_string(), "IS".to_string())
        );
        // Sin separador no hay padre que listar.
        assert_eq!(split_edit_buffer("D:"), ("".to_string(), "D:".to_string()));
        assert_eq!(split_edit_buffer(""), ("".to_string(), "".to_string()));
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn filter_es_case_insensitive_y_por_prefijo() {
        let ns = names(&["Empresas", "escritorio", "Backup", "EMPLEADOS"]);
        assert_eq!(filter_candidates(&ns, "emp", 12), ["Empresas", "EMPLEADOS"]);
        assert_eq!(filter_candidates(&ns, "ESC", 12), ["escritorio"]);
        assert!(filter_candidates(&ns, "zz", 12).is_empty());
    }

    #[test]
    fn filter_prefijo_vacio_devuelve_todo_hasta_max() {
        let ns = names(&["a", "b", "c", "d"]);
        assert_eq!(filter_candidates(&ns, "", 12).len(), 4);
        assert_eq!(filter_candidates(&ns, "", 2), ["a", "b"]);
    }

    #[test]
    fn filter_respeta_el_tope_con_prefijo() {
        let ns = names(&["ab1", "ab2", "ab3"]);
        assert_eq!(filter_candidates(&ns, "ab", 2), ["ab1", "ab2"]);
    }
}
