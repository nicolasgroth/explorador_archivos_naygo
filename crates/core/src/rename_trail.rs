// Naygo — adónde fue a parar una ruta después de una serie de renombrados.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! La vista recursiva traslada filas y marcas cuando termina un renombrado. Aplicar cada cambio a
//! todas las filas crece con el producto de ambos; aquí cada fila consulta solo los cambios que
//! tocan su ruta o alguna de sus carpetas. No toca el disco.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Destino de una ruta tras aplicar, en orden, todos los renombrados.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fate {
    /// Ningún renombrado la toca.
    Unchanged,
    /// Cambió de ruta. `renamed`: cambió ella misma, no solo una carpeta que la contiene.
    Moved { path: PathBuf, renamed: bool },
    /// Otro elemento tomó su lugar: la fila anterior ya no representa nada.
    Replaced,
}

/// Índice de una lista de renombrados confirmados, en el orden en que se ejecutaron.
pub struct RenameTrail<'a> {
    moves: &'a [(PathBuf, PathBuf)],
    by_source: HashMap<&'a Path, Vec<usize>>,
    by_destination: HashMap<&'a Path, Vec<usize>>,
    /// Último componente de cada origen y destino. Casi ninguna carpeta de una fila aparece aquí:
    /// así se evita buscar su ruta completa, que con un solo renombrado costaba más que comparar.
    names: HashSet<&'a OsStr>,
}

impl<'a> RenameTrail<'a> {
    pub fn new(moves: &'a [(PathBuf, PathBuf)]) -> Self {
        let mut by_source: HashMap<&Path, Vec<usize>> = HashMap::with_capacity(moves.len());
        let mut by_destination: HashMap<&Path, Vec<usize>> = HashMap::with_capacity(moves.len());
        let mut names = HashSet::with_capacity(moves.len());
        for (step, (source, destination)) in moves.iter().enumerate() {
            names.extend(
                source
                    .file_name()
                    .into_iter()
                    .chain(destination.file_name()),
            );
            by_source.entry(source).or_default().push(step);
            by_destination.entry(destination).or_default().push(step);
        }
        Self {
            moves,
            by_source,
            by_destination,
            names,
        }
    }

    /// Sigue una fila visible: si otro elemento ocupa su lugar, queda [`Fate::Replaced`].
    pub fn follow_row(&self, path: &Path) -> Fate {
        self.follow(path, true)
    }

    /// Sigue una marca (selección, foco): apunta a una ruta, así que un reemplazo no la borra.
    pub fn follow_mark(&self, path: &Path) -> Option<PathBuf> {
        match self.follow(path, false) {
            Fate::Moved { path, .. } => Some(path),
            Fate::Unchanged | Fate::Replaced => None,
        }
    }

    fn follow(&self, original: &Path, drop_replaced: bool) -> Fate {
        let mut current: Option<PathBuf> = None;
        let mut renamed = false;
        let mut next_step = 0;
        loop {
            let path = current.as_deref().unwrap_or(original);
            let (source, destination) = self.next_steps(path, next_step);
            // En un mismo paso manda el origen: es el propio elemento el que se traslada.
            if drop_replaced
                && destination.is_some_and(|step| source.is_none_or(|source| step < source))
            {
                return Fate::Replaced;
            }
            let Some(step) = source else { break };
            let (from, to) = &self.moves[step];
            let suffix = path.strip_prefix(from).unwrap_or(Path::new(""));
            let itself = suffix.as_os_str().is_empty();
            let moved = if itself { to.clone() } else { to.join(suffix) };
            renamed |= itself;
            current = Some(moved);
            next_step = step + 1;
        }
        match current {
            Some(path) => Fate::Moved { path, renamed },
            None => Fate::Unchanged,
        }
    }

    /// Primer paso, desde `from_step`, que tiene como origen (y como destino) a `path` o a alguna
    /// de sus carpetas.
    fn next_steps(&self, path: &Path, from_step: usize) -> (Option<usize>, Option<usize>) {
        let first = |index: &HashMap<&Path, Vec<usize>>, path: &Path| {
            let steps = index.get(path)?;
            steps
                .get(steps.partition_point(|step| *step < from_step))
                .copied()
        };
        let earliest = |a: Option<usize>, b: Option<usize>| a.into_iter().chain(b).min();
        let mut found = (None, None);
        for ancestor in path.ancestors() {
            if ancestor
                .file_name()
                .is_some_and(|name| self.names.contains(name))
            {
                found.0 = earliest(found.0, first(&self.by_source, ancestor));
                found.1 = earliest(found.1, first(&self.by_destination, ancestor));
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moves(pairs: &[(&str, &str)]) -> Vec<(PathBuf, PathBuf)> {
        pairs
            .iter()
            .map(|(from, to)| (PathBuf::from(from), PathBuf::from(to)))
            .collect()
    }

    fn moved(path: &str, renamed: bool) -> Fate {
        Fate::Moved {
            path: path.into(),
            renamed,
        }
    }

    #[test]
    fn sigue_cadenas_carpetas_y_reemplazos() {
        let list = moves(&[("r/b", "r/c"), ("r/a", "r/b"), ("r", "s")]);
        let trail = RenameTrail::new(&list);
        assert_eq!(trail.follow_row(Path::new("r/a")), moved("s/b", true));
        assert_eq!(trail.follow_row(Path::new("r/b")), moved("s/c", true));
        assert_eq!(trail.follow_row(Path::new("r/b/x")), moved("s/c/x", false));
        assert_eq!(trail.follow_row(Path::new("r/z")), moved("s/z", false));
        assert_eq!(trail.follow_row(Path::new("otra")), Fate::Unchanged);
        // Había una fila en `r/c`: la ocupa el primer renombrado.
        assert_eq!(trail.follow_row(Path::new("r/c")), Fate::Replaced);
        assert_eq!(
            trail.follow_mark(Path::new("r/c")),
            Some(PathBuf::from("s/c"))
        );
    }

    #[test]
    fn un_nombre_que_empieza_igual_no_es_una_carpeta_contenedora() {
        let list = moves(&[("r/foto", "r/foto2")]);
        let trail = RenameTrail::new(&list);
        assert_eq!(trail.follow_row(Path::new("r/foto1")), Fate::Unchanged);
    }

    /// Aplica los cambios uno por uno a todas las filas: el resultado de referencia.
    fn one_by_one(
        rows: &[PathBuf],
        list: &[(PathBuf, PathBuf)],
        drop_replaced: bool,
    ) -> Vec<(usize, PathBuf, bool)> {
        let mut rows: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(index, path)| (index, path.clone(), false))
            .collect();
        for (source, destination) in list {
            rows.retain(|(_, path, _)| {
                !drop_replaced || !path.starts_with(destination) || path.starts_with(source)
            });
            for (_, path, renamed) in rows.iter_mut() {
                if let Ok(suffix) = path.strip_prefix(source) {
                    if suffix.as_os_str().is_empty() {
                        *path = destination.clone();
                        *renamed = true;
                    } else {
                        *path = destination.join(suffix);
                    }
                }
            }
        }
        rows
    }

    #[test]
    fn coincide_con_aplicar_los_cambios_uno_por_uno() {
        // Generador determinista: pocos nombres y poca profundidad, para que haya cadenas,
        // intercambios, carpetas dentro de carpetas y reemplazos.
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = |limit: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % limit
        };
        for _ in 0..3_000 {
            let mut path = |depth: u64| {
                let mut path = PathBuf::from("r");
                for _ in 0..=next(depth) {
                    path.push(["a", "b", "c", "d"][next(4) as usize]);
                }
                path
            };
            let rows: Vec<_> = (0..12).map(|_| path(3)).collect();
            let list: Vec<_> = (0..8).map(|_| (path(2), path(2))).collect();
            let trail = RenameTrail::new(&list);
            let actual: Vec<_> = rows
                .iter()
                .enumerate()
                .filter_map(|(index, row)| match trail.follow_row(row) {
                    Fate::Unchanged => Some((index, row.clone(), false)),
                    Fate::Moved { path, renamed } => Some((index, path, renamed)),
                    Fate::Replaced => None,
                })
                .collect();
            assert_eq!(actual, one_by_one(&rows, &list, true), "{rows:?}\n{list:?}");
            let marks: Vec<_> = rows
                .iter()
                .map(|row| trail.follow_mark(row).unwrap_or_else(|| row.clone()))
                .collect();
            let expected: Vec<_> = one_by_one(&rows, &list, false)
                .into_iter()
                .map(|(_, path, _)| path)
                .collect();
            assert_eq!(marks, expected, "{rows:?}\n{list:?}");
        }
    }
}
