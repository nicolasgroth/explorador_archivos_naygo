// Naygo — qué se ve en la barra de herramientas según el espacio disponible.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Decisión PURA del plegado de la barra. La interfaz mide los grupos (sin mirar el paso actual,
//! para que la barra no oscile entre dos pasos) y aquí se elige el primer paso que cabe:
//!
//! 1. todo, con texto si el usuario lo pidió;
//! 2. sin texto;
//! 3. menos discos, de a uno, hasta [`KEPT_DRIVES`]; el resto va al botón «+N»;
//! 4. paneles y crear pasan a «⋯», y los discos bajan hasta un solo botón con el total;
//! 5. Layouts y Espacios también pasan a «⋯».

/// Discos que se conservan a la vista antes de empezar a guardar otros grupos en «⋯».
pub const KEPT_DRIVES: usize = 4;

/// Anchos de la barra solo con íconos; cada uno incluye sus separadores y espacios.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Lo que nunca se esconde: márgenes, navegar, buscar y ver, hueco mínimo, Refrescar y Configurar.
    pub fixed: f32,
    /// Dividir, panel, intercambiar, clonar y apilar, más nueva carpeta y terminal.
    pub actions: f32,
    /// Layouts y Espacios.
    pub spaces: f32,
    /// El botón «⋯».
    pub more: f32,
    /// Lo que suma mostrar el texto de todos los botones que lo tienen.
    pub labels: f32,
    /// El botón «+N», que acompaña a los discos visibles.
    pub more_drives: f32,
    /// El botón único que reemplaza a todos los discos.
    pub all_drives: f32,
}

/// Grupos que están guardados en «⋯».
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Folded {
    /// Ninguno: «⋯» no se muestra.
    None,
    /// Paneles y crear.
    Actions,
    /// Además, Layouts y Espacios.
    ActionsAndSpaces,
}

/// Paso elegido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fit {
    pub labels: bool,
    /// Cuántos discos se ven; los demás van a «+N» (o al botón único, si es 0).
    pub drives: usize,
    pub folded: Folded,
}

/// Ancho que ocupa la barra en el paso `fit`.
pub fn needed(m: &Metrics, drives: &[f32], fit: Fit) -> f32 {
    let groups = match fit.folded {
        Folded::None => m.actions + m.spaces,
        Folded::Actions => m.spaces + m.more,
        Folded::ActionsAndSpaces => m.more,
    };
    let hidden = if fit.drives >= drives.len() {
        0.0
    } else if fit.drives == 0 {
        m.all_drives
    } else {
        m.more_drives
    };
    m.fixed
        + groups
        + drives.iter().take(fit.drives).sum::<f32>()
        + hidden
        + if fit.labels { m.labels } else { 0.0 }
}

/// Primer paso que cabe en `available`; si no cabe ninguno, el más angosto.
pub fn fit(m: &Metrics, drives: &[f32], want_labels: bool, available: f32) -> Fit {
    let count = drives.len();
    let kept = count.min(KEPT_DRIVES);
    // Con un solo disco, el botón que los agrupa no ahorra espacio.
    let least = usize::from(count == 1);
    let step = |labels, drives, folded| Fit {
        labels,
        drives,
        folded,
    };
    let steps = want_labels
        .then(|| step(true, count, Folded::None))
        .into_iter()
        .chain((kept..=count).rev().map(|n| step(false, n, Folded::None)))
        .chain(
            (least..=kept)
                .rev()
                .map(|n| step(false, n, Folded::Actions)),
        );
    // Tolerancia de medio píxel lógico: los anchos medidos vienen redondeados.
    steps
        .into_iter()
        .find(|s| needed(m, drives, *s) <= available + 0.5)
        .unwrap_or(step(false, least, Folded::ActionsAndSpaces))
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: Metrics = Metrics {
        fixed: 400.0,
        actions: 260.0,
        spaces: 66.0,
        more: 40.0,
        labels: 500.0,
        more_drives: 45.0,
        all_drives: 51.0,
    };

    fn drives(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| if i % 4 == 3 { 67.0 } else { 51.0 })
            .collect()
    }

    #[test]
    fn primero_cede_el_texto_y_despues_los_discos_sobre_cuatro() {
        let d = drives(6);
        let all = step_needed(&d, true, 6, Folded::None);
        assert_eq!(fit(&M, &d, true, all), at(true, 6, Folded::None));
        assert_eq!(fit(&M, &d, true, all - 1.0), at(false, 6, Folded::None));
        assert_eq!(fit(&M, &d, false, all), at(false, 6, Folded::None));
        let icons = step_needed(&d, false, 6, Folded::None);
        assert_eq!(fit(&M, &d, true, icons - 1.0), at(false, 5, Folded::None));
        let four = step_needed(&d, false, 4, Folded::None);
        assert_eq!(fit(&M, &d, true, four), at(false, 4, Folded::None));
        // Al guardar las acciones se recupera espacio: vuelven a verse los cuatro discos.
        assert_eq!(fit(&M, &d, true, four - 1.0), at(false, 4, Folded::Actions));
    }

    #[test]
    fn al_final_los_discos_quedan_en_un_boton_y_layouts_se_guarda() {
        let d = drives(6);
        let one = step_needed(&d, false, 0, Folded::Actions);
        assert_eq!(fit(&M, &d, true, one), at(false, 0, Folded::Actions));
        let last = at(false, 0, Folded::ActionsAndSpaces);
        assert_eq!(fit(&M, &d, true, one - 1.0), last);
        assert_eq!(fit(&M, &d, true, 0.0), last);
    }

    #[test]
    fn sin_discos_o_con_uno_no_aparece_el_boton_que_agrupa() {
        for available in 300..1000 {
            assert_eq!(fit(&M, &[], true, available as f32).drives, 0);
            assert_eq!(fit(&M, &[51.0], true, available as f32).drives, 1);
        }
        let none = at(false, 0, Folded::None);
        assert_eq!(needed(&M, &[], none), M.fixed + M.actions + M.spaces);
    }

    #[test]
    fn en_cada_ancho_cabe_lo_elegido_y_agrandar_no_guarda_grupos() {
        for count in [0, 1, 4, 6, 14] {
            let d = drives(count);
            for want_labels in [false, true] {
                let least = needed(&M, &d, fit(&M, &d, want_labels, 0.0));
                let mut before = fit(&M, &d, want_labels, 300.0);
                for available in 300..=2400 {
                    let available = available as f32;
                    let now = fit(&M, &d, want_labels, available);
                    assert!(needed(&M, &d, now) <= available.max(least) + 0.5);
                    assert!(now.folded <= before.folded, "{count} a {available}");
                    assert!(now.labels >= before.labels);
                    if now.folded == before.folded {
                        assert!(now.drives >= before.drives, "{count} a {available}");
                    }
                    before = now;
                }
                assert_eq!(before, at(want_labels, count, Folded::None));
            }
        }
    }

    fn at(labels: bool, drives: usize, folded: Folded) -> Fit {
        Fit {
            labels,
            drives,
            folded,
        }
    }

    fn step_needed(d: &[f32], labels: bool, drives: usize, folded: Folded) -> f32 {
        needed(&M, d, at(labels, drives, folded))
    }
}
