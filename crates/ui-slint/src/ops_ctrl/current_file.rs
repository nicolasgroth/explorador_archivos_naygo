// Naygo — en qué carpeta va una operación en curso, derivado del progreso.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Para un mismo archivo, el `current` de `OpProgress` alterna entre la ruta de DESTINO (al empezar el
// paso) y la de ORIGEN (durante la copia por bytes). Para que la carpeta que muestra el panel no
// parpadee entre las dos, cada ruta se reduce a su ruta RELATIVA a la raíz de la operación (carpeta
// destino o carpeta padre de los orígenes), que es la misma en ambos lados.

use std::path::{Path, PathBuf};

use naygo_core::ops::OpRequest;

/// Archivo en curso de UNA operación. Cada `ActiveOp` tiene el suyo.
#[derive(Debug, Default, Clone)]
pub struct CurrentFile {
    /// Raíces de la operación (destino + padres de los orígenes), de la más larga a la más corta.
    /// Se calculan una vez, al primer progreso: una op con miles de orígenes suele tener 1-2 raíces.
    roots: Option<Vec<PathBuf>>,
    /// Última ruta cruda vista: los `Progress` por bytes repiten la misma, y así se evita recalcular.
    last_path: Option<PathBuf>,
    /// Ruta relativa del archivo en curso.
    relative: String,
    /// La operación ya ofreció saltar algún archivo: desde ahí el botón conserva su lugar.
    pub offers_skip: bool,
}

impl CurrentFile {
    /// Registra el `current` de un `OpProgress`.
    pub fn note(&mut self, current: &Path, request: Option<&OpRequest>) {
        if self.last_path.as_deref() == Some(current) {
            return;
        }
        self.last_path = Some(current.to_path_buf());
        let roots = self.roots.get_or_insert_with(|| roots_of(request));
        let relative = relative_path(current, roots);
        if !relative.is_empty() {
            self.relative = relative;
        }
    }

    /// Carpeta relativa (a la raíz de la op) del archivo en curso; vacía si está en la raíz.
    pub fn folder(&self) -> String {
        Path::new(&self.relative)
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// Raíces de la operación: la carpeta destino y la carpeta padre de cada origen, sin repetidos y de
/// la más larga a la más corta (la más específica gana al relativizar).
fn roots_of(request: Option<&OpRequest>) -> Vec<PathBuf> {
    let Some(request) = request else {
        return Vec::new();
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    let candidates = request
        .dest_dir
        .iter()
        .map(PathBuf::as_path)
        .chain(request.sources.iter().filter_map(|source| source.parent()));
    for root in candidates {
        if !roots.iter().any(|known| known == root) {
            roots.push(root.to_path_buf());
        }
    }
    roots.sort_by_key(|root| std::cmp::Reverse(root.as_os_str().len()));
    roots
}

/// Ruta relativa a la raíz más específica que la contenga; si ninguna la contiene, el nombre.
fn relative_path(path: &Path, roots: &[PathBuf]) -> String {
    roots
        .iter()
        .find_map(|root| path.strip_prefix(root).ok())
        .filter(|relative| !relative.as_os_str().is_empty())
        .map(|relative| relative.to_string_lossy().into_owned())
        .or_else(|| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use naygo_core::ops::{ConflictPolicy, OpKind};

    fn copy_request() -> OpRequest {
        OpRequest {
            kind: OpKind::Copy,
            sources: vec![PathBuf::from("src/a.txt"), PathBuf::from("src/fotos")],
            dest_dir: Some(PathBuf::from("dst")),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        }
    }

    #[test]
    fn la_carpeta_es_la_misma_vista_desde_el_origen_y_el_destino() {
        let request = copy_request();
        let mut current = CurrentFile::default();
        assert_eq!(current.folder(), "", "antes del primer progreso");
        for side in ["dst", "src", "dst"] {
            current.note(&Path::new(side).join("fotos/2024/a.jpg"), Some(&request));
            assert_eq!(current.folder(), "fotos/2024");
        }
        current.note(Path::new("dst/a.txt"), Some(&request));
        assert_eq!(current.folder(), "", "en la raíz de la operación");
    }

    #[test]
    fn sin_request_no_inventa_carpeta() {
        let mut current = CurrentFile::default();
        current.note(Path::new("x/uno.zip"), None);
        assert_eq!(current.folder(), "");
    }
}
