// Naygo — parser del CHANGELOG: extrae las notas de una versión concreta.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Parser mínimo de un CHANGELOG con formato "Keep a Changelog":
//! encabezados de versión `## [X.Y.Z] — fecha`, subsecciones `### Categoría`
//! y viñetas `- …`. Sin dependencias: parseo línea a línea. Tolerante a
//! formatos imperfectos (nunca hace panic; ante algo inesperado devuelve
//! `None` o secciones vacías). Lo consume la UI para la sección "Novedades".

/// Una subsección de notas (una categoría con sus viñetas).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteSection {
    /// Nombre de la categoría tal cual aparece tras `### ` (p. ej. "Añadido").
    pub category: String,
    /// Viñetas de la categoría, sin el "- " inicial.
    pub items: Vec<String>,
}

/// Notas de una versión del CHANGELOG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseNotes {
    /// Versión tal cual aparece entre corchetes en `## [..]`.
    pub version: String,
    /// Fecha si el encabezado la incluye tras un guion (p. ej. "2026-06-18").
    pub date: Option<String>,
    /// Subsecciones en el orden en que aparecen.
    pub sections: Vec<NoteSection>,
}

/// Extrae del texto de un CHANGELOG el bloque de la versión `version`.
///
/// Busca un encabezado `## [<version>]` (la coincidencia es por el contenido
/// EXACTO entre corchetes). Devuelve `None` si no existe tal bloque. El bloque
/// termina en el siguiente `## ` o al final del texto.
///
/// Cada viñeta se devuelve como una sola línea de prosa: las líneas de
/// continuación (no vacías, sin `- `) se unen al ítem con un espacio, y una
/// línea en blanco cierra la viñeta (el párrafo suelto posterior se ignora).
/// Decisión sobre sub-viñetas: una línea con sangría que empieza con `- ` se
/// trata como un ítem propio de la misma sección (el CHANGELOG real no las usa;
/// es lo más simple y no pierde texto).
pub fn release_notes(changelog: &str, version: &str) -> Option<ReleaseNotes> {
    // Tolerar un BOM UTF-8 al inicio (común en archivos editados en Windows).
    let changelog = changelog.trim_start_matches('\u{FEFF}');
    let mut lines = changelog.lines();
    // Encontrar el encabezado de la versión pedida.
    let header = lines
        .by_ref()
        .find(|l| version_in_header(l).is_some_and(|v| v == version))?;
    let date = date_in_header(header);

    let mut sections: Vec<NoteSection> = Vec::new();
    // `true` mientras el último ítem de la sección actual admite continuación.
    let mut open = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.starts_with("## ") {
            break; // empezó la siguiente versión
        }
        if let Some(cat) = trimmed.strip_prefix("### ") {
            sections.push(NoteSection {
                category: cat.trim().to_string(),
                items: Vec::new(),
            });
            open = false;
        } else if let Some(item) = trimmed.strip_prefix("- ") {
            // Viñeta nueva (también una sub-viñeta con sangría: ítem propio).
            if let Some(last) = sections.last_mut() {
                last.items.push(item.trim().to_string());
                open = true;
            }
            // Una viñeta antes de cualquier `### ` se ignora (formato raro).
        } else if trimmed.is_empty() {
            open = false; // la línea en blanco cierra la viñeta
        } else if open {
            // Continuación con sangría: se une al último ítem con un espacio.
            if let Some(item) = sections.last_mut().and_then(|s| s.items.last_mut()) {
                item.push(' ');
                item.push_str(trimmed);
            }
        }
        // Texto suelto sin viñeta abierta se ignora.
    }
    // Se muestra como texto plano: la negrita de Markdown se quita al final, porque puede abrir en una
    // línea y cerrar en otra.
    for item in sections.iter_mut().flat_map(|section| &mut section.items) {
        *item = item.replace("**", "");
    }

    Some(ReleaseNotes {
        version: version.to_string(),
        date,
        sections,
    })
}

/// Si la línea es un encabezado `## [algo] …`, devuelve `algo` (lo de dentro de
/// los corchetes). Si no, `None`.
fn version_in_header(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("## ")?;
    let rest = rest.trim_start();
    let inner = rest.strip_prefix('[')?;
    let end = inner.find(']')?;
    Some(inner[..end].trim())
}

/// Extrae la fecha de un encabezado de versión: el texto que viene tras un guion
/// (em-dash `—` o guion normal `-`) después del `]`. Si no hay guion, devuelve
/// `None` (así no se confunde texto suelto, p. ej. "(sin publicar)", con una fecha).
fn date_in_header(line: &str) -> Option<String> {
    // Tomar lo que viene después del `]`.
    let after = line.split_once(']')?.1.trim();
    // Debe empezar por un guion para considerarse fecha.
    let date = after
        .strip_prefix('—')
        .or_else(|| after.strip_prefix('-'))?
        .trim();
    if date.is_empty() {
        None
    } else {
        Some(date.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# Changelog

## [Sin publicar]

## [0.2.0] — 2026-07-01
### Añadido
- Vista profunda recursiva.
- Copiar rutas absolutas.
### Corregido
- Fuga de z-order en el encabezado.

## [0.1.0] — 2026-06-18
### Añadido
- Navegación tipo Commander.
";

    #[test]
    fn extrae_la_version_pedida_e_ignora_otras() {
        let n = release_notes(SAMPLE, "0.2.0").expect("debe encontrar 0.2.0");
        assert_eq!(n.version, "0.2.0");
        assert_eq!(n.date.as_deref(), Some("2026-07-01"));
        assert_eq!(n.sections.len(), 2);
        assert_eq!(n.sections[0].category, "Añadido");
        assert_eq!(
            n.sections[0].items,
            vec![
                "Vista profunda recursiva.".to_string(),
                "Copiar rutas absolutas.".to_string()
            ]
        );
        assert_eq!(n.sections[1].category, "Corregido");
        assert_eq!(
            n.sections[1].items,
            vec!["Fuga de z-order en el encabezado.".to_string()]
        );
    }

    #[test]
    fn la_negrita_de_markdown_no_llega_al_texto() {
        let changelog =
            "## [1.0.0]\n### Panel\n- **Un cambio que sigue\n  en otra línea**: detalle.\n";
        let notes = release_notes(changelog, "1.0.0").unwrap();
        assert_eq!(
            notes.sections[0].items,
            ["Un cambio que sigue en otra línea: detalle."]
        );
    }

    #[test]
    fn version_inexistente_devuelve_none() {
        assert!(release_notes(SAMPLE, "9.9.9").is_none());
    }

    #[test]
    fn changelog_vacio_o_sin_encabezados_devuelve_none() {
        assert!(release_notes("", "0.1.0").is_none());
        assert!(release_notes("texto suelto sin secciones", "0.1.0").is_none());
    }

    #[test]
    fn bloque_sin_vinetas_da_secciones_vacias_sin_panic() {
        let cl = "## [1.0.0]\n### Añadido\n";
        let n = release_notes(cl, "1.0.0").expect("encuentra 1.0.0");
        assert_eq!(n.date, None);
        assert_eq!(n.sections.len(), 1);
        assert!(n.sections[0].items.is_empty());
    }

    #[test]
    fn no_se_mezclan_vinetas_de_la_version_siguiente() {
        // 0.1.0 es el último bloque: solo su categoría/viñeta, nada de 0.2.0.
        let n = release_notes(SAMPLE, "0.1.0").expect("encuentra 0.1.0");
        assert_eq!(n.sections.len(), 1);
        assert_eq!(
            n.sections[0].items,
            vec!["Navegación tipo Commander.".to_string()]
        );
    }

    #[test]
    fn tolera_bom_al_inicio() {
        let cl = "\u{FEFF}## [1.0.0] — 2026-01-01\n### Añadido\n- algo\n";
        let n = release_notes(cl, "1.0.0").expect("debe encontrar 1.0.0 pese al BOM");
        assert_eq!(n.date.as_deref(), Some("2026-01-01"));
        assert_eq!(n.sections.len(), 1);
    }

    #[test]
    fn fecha_con_guion_normal_se_acepta() {
        let cl = "## [1.0.0] - 2026-02-02\n### Añadido\n- x\n";
        let n = release_notes(cl, "1.0.0").unwrap();
        assert_eq!(n.date.as_deref(), Some("2026-02-02"));
    }

    #[test]
    fn texto_sin_guion_tras_corchete_no_es_fecha() {
        let cl = "## [1.0.0] (sin publicar)\n### Añadido\n- x\n";
        let n = release_notes(cl, "1.0.0").unwrap();
        assert_eq!(n.date, None);
    }

    #[test]
    fn guion_sin_fecha_da_none() {
        let cl = "## [1.0.0] —   \n### Añadido\n- x\n";
        let n = release_notes(cl, "1.0.0").unwrap();
        assert_eq!(n.date, None);
    }

    #[test]
    fn vineta_en_varias_lineas_se_une_con_espacios() {
        let cl = "## [1.0.0]
### Añadido
- Primera parte
  segunda parte
  tercera parte.
- Otra.
";
        let n = release_notes(cl, "1.0.0").unwrap();
        assert_eq!(
            n.sections[0].items,
            vec![
                "Primera parte segunda parte tercera parte.".to_string(),
                "Otra.".to_string()
            ]
        );
    }

    #[test]
    fn linea_en_blanco_cierra_la_vineta() {
        let cl = "## [1.0.0]
### Añadido
- Viñeta.

Párrafo suelto.
";
        let n = release_notes(cl, "1.0.0").unwrap();
        assert_eq!(n.sections[0].items, vec!["Viñeta.".to_string()]);
    }

    #[test]
    fn texto_suelto_antes_de_la_primera_vineta_se_ignora() {
        let cl = "## [1.0.0]
Intro suelta.
### Añadido
Texto previo.
- Real
  continua.
";
        let n = release_notes(cl, "1.0.0").unwrap();
        assert_eq!(n.sections.len(), 1);
        assert_eq!(n.sections[0].items, vec!["Real continua.".to_string()]);
    }

    #[test]
    fn sub_vineta_con_sangria_es_un_item_propio() {
        let cl = "## [1.0.0]
### Añadido
- Padre
  - Hija
  continuación de la hija
";
        let n = release_notes(cl, "1.0.0").unwrap();
        assert_eq!(
            n.sections[0].items,
            vec![
                "Padre".to_string(),
                "Hija continuación de la hija".to_string()
            ]
        );
    }

    #[test]
    fn changelog_real_0_5_6_tiene_vinetas_completas() {
        let n = release_notes(include_str!("../../../CHANGELOG.md"), "0.5.6")
            .expect("0.5.6 existe en el CHANGELOG");
        let first = &n.sections[0].items;
        assert!(!first.is_empty());
        assert!(first[0].ends_with('.'), "primer ítem cortado: {}", first[0]);
        for s in &n.sections {
            for item in &s.items {
                assert!(!item.contains(char::from(10)));
                assert!(!item.contains("  "), "doble espacio: {item}");
            }
        }
    }
}
