// Naygo — lista corta de archivos terminados de una operación en curso, derivada del progreso.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// El motor no avisa "archivo terminado" en vivo: solo manda `OpProgress` con el `current` que está
// procesando. Cuando `current` pasa a OTRO archivo, el anterior ya terminó, con el resultado que sea
// (hecho, saltado o fallido: eso se sabe recién en el resumen final). Por eso el panel los rotula
// "terminados" y nunca afirma que se copiaron bien.
//
// Detalle del motor: para un mismo archivo `current` alterna entre la ruta de DESTINO (al empezar el
// paso) y la de ORIGEN (durante la copia por bytes). Para no tomar ese vaivén por un cambio de
// archivo, cada ruta se reduce a su ruta RELATIVA a la raíz de la operación (carpeta destino o
// carpeta padre de los orígenes), que es la misma en ambos lados.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use naygo_core::ops::OpRequest;

/// Cuántos archivos terminados se muestran en la tarjeta en curso.
pub const RECENT_FINISHED_CAP: usize = 3;

/// Seguimiento de los últimos archivos terminados de UNA operación. Cada `ActiveOp` tiene el suyo,
/// así una operación nueva arranca siempre con la lista vacía.
#[derive(Debug, Default, Clone)]
pub struct FinishedFiles {
    /// Raíces de la operación (destino + padres de los orígenes), de la más larga a la más corta.
    /// Se calculan una vez, al primer progreso: una op con miles de orígenes suele tener 1-2 raíces.
    roots: Option<Vec<PathBuf>>,
    /// Última ruta cruda vista: los `Progress` por bytes repiten la misma, y así se evita recalcular.
    last_path: Option<PathBuf>,
    /// Clave relativa del archivo en curso.
    current: Option<String>,
    /// Claves de los terminados, la más reciente primero, sin repetidos, a lo sumo `RECENT_FINISHED_CAP`.
    recent: VecDeque<String>,
    /// Cuántos archivos terminaron en total (con cualquier resultado: hecho, saltado o fallido),
    /// con las mismas reglas que la lista (sin el vaivén destino/origen ni las carpetas que se
    /// recorren). El `files_done` del motor solo cuenta los HECHOS: con «Saltar» o fallos se
    /// quedaría quieto, así que «Archivo N de M» usa el mayor de los dos.
    finished_count: u64,
    /// La operación ya ofreció saltar algún archivo: desde ahí el botón conserva su lugar.
    pub offers_skip: bool,
}

impl FinishedFiles {
    /// Registra el `current` de un `OpProgress`. Si cambió de archivo, el anterior pasa a terminado
    /// (salvo que fuera la carpeta que contiene al nuevo: una carpeta se "visita" antes que sus hijos).
    pub fn note_current(&mut self, current: &Path, request: Option<&OpRequest>) {
        if self.last_path.as_deref() == Some(current) {
            return;
        }
        self.last_path = Some(current.to_path_buf());
        let roots = self.roots.get_or_insert_with(|| roots_of(request));
        let key = relative_key(current, roots);
        if key.is_empty() || self.current.as_deref() == Some(key.as_str()) {
            return;
        }
        if let Some(previous) = self.current.take() {
            if !is_container_of(&previous, &key) {
                self.finished_count += 1;
                self.recent.retain(|k| k != &previous);
                self.recent.push_front(previous);
                self.recent.truncate(RECENT_FINISHED_CAP);
            }
        }
        // Si el motor vuelve a un archivo (p. ej. reintento), deja de figurar como terminado.
        self.recent.retain(|k| k != &key);
        self.current = Some(key);
    }

    /// Archivos terminados hasta ahora (cualquier resultado). Puede pasar del total si el motor
    /// vuelve a un archivo; quien lo muestra lo acota (ver `file_position_n`).
    pub fn finished_count(&self) -> u64 {
        self.finished_count
    }

    /// Nombres de los últimos terminados, el más reciente primero.
    pub fn recent_names(&self) -> Vec<String> {
        self.recent.iter().map(|key| name_of(key)).collect()
    }

    /// Carpeta relativa (a la raíz de la op) del archivo en curso; vacía si está en la raíz.
    pub fn current_folder(&self) -> String {
        self.current
            .as_deref()
            .and_then(|key| Path::new(key).parent())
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
fn relative_key(path: &Path, roots: &[PathBuf]) -> String {
    roots
        .iter()
        .find_map(|root| path.strip_prefix(root).ok())
        .filter(|relative| !relative.as_os_str().is_empty())
        .map(|relative| relative.to_string_lossy().into_owned())
        .unwrap_or_else(|| name_of(&path.to_string_lossy()))
}

fn name_of(key: &str) -> String {
    Path::new(key)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| key.to_owned())
}

/// `true` si `folder` es una carpeta que contiene a `child` (ambas claves relativas).
fn is_container_of(folder: &str, child: &str) -> bool {
    child
        .strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with(['\\', '/']))
}

#[cfg(test)]
mod tests {
    use super::*;
    use naygo_core::ops::{ConflictPolicy, OpKind};

    fn copy_request(source_dir: &str, dest_dir: &str, names: &[&str]) -> OpRequest {
        OpRequest {
            kind: OpKind::Copy,
            sources: names
                .iter()
                .map(|name| Path::new(source_dir).join(name))
                .collect(),
            dest_dir: Some(PathBuf::from(dest_dir)),
            conflict: ConflictPolicy::Overwrite,
            guards: Vec::new(),
        }
    }

    #[test]
    fn cambio_de_current_pasa_el_anterior_a_terminados() {
        let request = copy_request("src", "dst", &["a.txt", "b.txt", "c.txt", "d.txt"]);
        let mut finished = FinishedFiles::default();
        for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            finished.note_current(&Path::new("dst").join(name), Some(&request));
        }
        // El último (d.txt) sigue en curso; los terminados, el más reciente primero.
        assert_eq!(finished.recent_names(), vec!["c.txt", "b.txt", "a.txt"]);
    }

    #[test]
    fn el_tope_es_tres_y_descarta_el_mas_viejo() {
        let request = copy_request("src", "dst", &["1", "2", "3", "4", "5"]);
        let mut finished = FinishedFiles::default();
        for name in ["1", "2", "3", "4", "5"] {
            finished.note_current(&Path::new("dst").join(name), Some(&request));
        }
        assert_eq!(finished.recent_names(), vec!["4", "3", "2"]);
    }

    #[test]
    fn repetir_el_mismo_archivo_no_lo_marca_terminado() {
        let request = copy_request("src", "dst", &["grande.iso", "chico.txt"]);
        let mut finished = FinishedFiles::default();
        // El motor alterna destino (inicio del paso) y origen (progreso por bytes) del MISMO archivo.
        finished.note_current(Path::new("dst/grande.iso"), Some(&request));
        for _ in 0..4 {
            finished.note_current(Path::new("src/grande.iso"), Some(&request));
            finished.note_current(Path::new("src/grande.iso"), Some(&request));
        }
        assert!(finished.recent_names().is_empty());
        finished.note_current(Path::new("dst/chico.txt"), Some(&request));
        assert_eq!(finished.recent_names(), vec!["grande.iso"]);
    }

    #[test]
    fn la_carpeta_que_se_recorre_no_cuenta_como_archivo() {
        let request = copy_request("src", "dst", &["fotos"]);
        let mut finished = FinishedFiles::default();
        finished.note_current(Path::new("dst/fotos"), Some(&request));
        finished.note_current(Path::new("dst/fotos/2024/a.jpg"), Some(&request));
        assert!(finished.recent_names().is_empty());
        assert_eq!(finished.current_folder(), "fotos/2024");
        finished.note_current(Path::new("dst/fotos/2024/b.jpg"), Some(&request));
        assert_eq!(finished.recent_names(), vec!["a.jpg"]);
    }

    #[test]
    fn el_conteo_avanza_con_cualquier_resultado_y_sin_doble_conteo() {
        let request = copy_request("src", "dst", &["a", "b", "c"]);
        let mut finished = FinishedFiles::default();
        for name in ["a", "b", "c"] {
            // Vaivén destino → origen → origen del mismo archivo: cuenta una sola vez.
            finished.note_current(&Path::new("dst").join(name), Some(&request));
            finished.note_current(&Path::new("src").join(name), Some(&request));
            finished.note_current(&Path::new("src").join(name), Some(&request));
        }
        assert_eq!(
            finished.finished_count(),
            2,
            "a y b terminaron; c sigue en curso"
        );
        // La carpeta que se recorre antes de su hijo no cuenta.
        let tree = copy_request("src", "dst", &["fotos"]);
        let mut finished = FinishedFiles::default();
        finished.note_current(Path::new("dst/fotos"), Some(&tree));
        finished.note_current(Path::new("dst/fotos/1.jpg"), Some(&tree));
        assert_eq!(finished.finished_count(), 0);
    }

    #[test]
    fn operacion_nueva_arranca_vacia() {
        let request = copy_request("src", "dst", &["a.txt", "b.txt"]);
        let mut first = FinishedFiles::default();
        first.note_current(Path::new("dst/a.txt"), Some(&request));
        first.note_current(Path::new("dst/b.txt"), Some(&request));
        assert_eq!(first.recent_names(), vec!["a.txt"]);
        let second = FinishedFiles::default();
        assert!(second.recent_names().is_empty());
        assert_eq!(second.current_folder(), "");
    }

    #[test]
    fn sin_request_usa_el_nombre() {
        let mut finished = FinishedFiles::default();
        finished.note_current(Path::new("x/uno.zip"), None);
        finished.note_current(Path::new("y/uno.zip"), None);
        finished.note_current(Path::new("x/dos.zip"), None);
        assert_eq!(finished.recent_names(), vec!["uno.zip"]);
    }
}
