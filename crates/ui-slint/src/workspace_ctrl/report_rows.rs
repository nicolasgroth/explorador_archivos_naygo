// Naygo — Filas acotadas para los informes de archivos que muestran los diálogos.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

/// El renderizador por software admite 32.767 px de alto, y estos informes se dibujan enteros. Con
/// estos topes caben también con rutas largas, un diálogo angosto y pantallas escaladas.
const MAX_ROWS: usize = 200;
const MAX_CHARS: usize = 20_000;

/// Une las primeras filas que caben y devuelve cuántas de `total` quedaron fuera. Cada fila trae su
/// propio salto de línea. Limita solo lo que se ve: la operación usa la lista completa.
pub(super) fn bounded_rows(rows: impl Iterator<Item = String>, total: usize) -> (String, usize) {
    let mut text = String::new();
    let mut chars = 0;
    let mut shown = 0;
    for row in rows.take(MAX_ROWS) {
        chars += row.chars().count();
        if chars > MAX_CHARS {
            break;
        }
        text.push_str(&row);
        shown += 1;
    }
    (text, total.saturating_sub(shown))
}

impl super::WorkspaceCtrl {
    /// `bounded_rows` más «… y N más» cuando no se muestran todas.
    pub(super) fn report_rows(&self, rows: impl Iterator<Item = String>, total: usize) -> String {
        let (mut text, hidden) = bounded_rows(rows, total);
        if hidden > 0 {
            text.push_str(
                &self
                    .config
                    .t_with("archive.and_more", &[("n", &hidden.to_string())]),
            );
            text.push('\n');
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acota_por_filas_y_por_caracteres() {
        let rows = |n: usize, len: usize| (0..n).map(move |_| format!("{}\n", "a".repeat(len)));
        assert_eq!(bounded_rows(rows(3, 5), 3), ("aaaaa\n".repeat(3), 0));

        let (text, hidden) = bounded_rows(rows(10_000, 5), 10_000);
        assert_eq!(
            (text.lines().count(), hidden),
            (MAX_ROWS, 10_000 - MAX_ROWS)
        );

        let (text, hidden) = bounded_rows(rows(100, 999), 100);
        assert_eq!((text.lines().count(), hidden), (20, 80));

        // Una sola fila más larga que todo el informe no se muestra, pero se cuenta.
        assert_eq!(bounded_rows(rows(1, MAX_CHARS), 1), (String::new(), 1));
    }
}
