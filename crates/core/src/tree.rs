// Naygo — modelo del árbol de directorios (puro, sin egui ni Windows).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Estado de un árbol de carpetas: raíces (unidades) + nodos lazy. Las
//! operaciones son puras y testeables; el I/O (listar hijos, enumerar unidades)
//! ocurre fuera (workers de `listing`, `platform::drives`). El árbol SOLO modela
//! carpetas: nunca contiene archivos.

use crate::icon_kind::DriveKind;
use std::path::{Path, PathBuf};

/// Estado de carga de un nodo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeState {
    /// Aún no expandido (no se han pedido sus hijos).
    Collapsed,
    /// Expandido y listando sus hijos (worker en vuelo).
    Loading,
    /// Expandido con hijos cargados.
    Loaded,
    /// Expandido pero sin subcarpetas.
    Empty,
    /// Falló al listar (permiso, disco caído).
    Error,
}

/// Resultado de un intento de listado de un nodo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeOutcome {
    /// Terminó bien; el nodo queda Loaded o Empty según tenga hijos.
    Done,
    /// Falló.
    Error,
}

/// Un nodo del árbol = una carpeta o una unidad.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeNode {
    pub path: PathBuf,
    /// Nombre visible (último componente, o etiqueta de unidad si es raíz).
    pub name: String,
    /// `Some(..)` si el nodo es una raíz (unidad de disco).
    pub drive_kind: Option<DriveKind>,
    /// Marcador visual opcional de una raíz física conocida (Escritorio, Documentos, nube…).
    /// Es una clave de presentación, nunca una ruta virtual ni lógica de navegación.
    pub special_icon: Option<String>,
    pub expanded: bool,
    pub state: NodeState,
    /// `None` = nunca expandido (lazy). `Some(vec)` = hijos ya cargados.
    pub children: Option<Vec<TreeNode>>,
}

impl TreeNode {
    /// Crea un nodo de carpeta colapsado (lazy).
    pub fn folder(path: PathBuf) -> Self {
        let name = path
            .file_name()
            .map(crate::path_display::display_os_str)
            .unwrap_or_else(|| crate::path_display::display_os_str(path.as_os_str()));
        TreeNode {
            path,
            name,
            drive_kind: None,
            special_icon: None,
            expanded: false,
            state: NodeState::Collapsed,
            children: None,
        }
    }

    /// Crea un acceso raíz a una carpeta física con nombre visible provisto por la plataforma
    /// (por ejemplo el nombre localizado que Windows muestra para Documentos o Escritorio).
    pub fn folder_named(path: PathBuf, name: String, special_icon: Option<String>) -> Self {
        TreeNode {
            path,
            name,
            drive_kind: None,
            special_icon,
            expanded: false,
            state: NodeState::Collapsed,
            children: None,
        }
    }

    /// Crea un nodo raíz (unidad) colapsado.
    pub fn drive(path: PathBuf, name: String, kind: DriveKind) -> Self {
        TreeNode {
            path,
            name,
            drive_kind: Some(kind),
            special_icon: None,
            expanded: false,
            state: NodeState::Collapsed,
            children: None,
        }
    }
}

/// El árbol completo: raíces (unidades) + carpeta activa + reveal pendiente.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DirTree {
    pub roots: Vec<TreeNode>,
    /// Carpeta del panel activo, a resaltar.
    pub active_path: Option<PathBuf>,
    /// Si `Some(path)`, la UI debe hacer scroll a ese nodo y luego limpiarlo.
    pub reveal_to: Option<PathBuf>,
}

impl DirTree {
    /// Crea el árbol con una raíz por unidad. `(path, label, kind)` por unidad.
    pub fn from_drives(drives: &[(PathBuf, String, DriveKind)]) -> Self {
        Self::from_folders_and_drives(&[], drives)
    }

    /// Crea el árbol con accesos a carpetas físicas primero y unidades después. Los accesos no
    /// son rutas virtuales: su `path` es el destino real y por ello navegan/listan igual que
    /// cualquier carpeta. El orden hace que `reveal_chain` prefiera el acceso más específico a
    /// Documentos/OneDrive antes que expandir toda la cadena desde C:\.
    pub fn from_folders_and_drives(
        folders: &[(PathBuf, String, String)],
        drives: &[(PathBuf, String, DriveKind)],
    ) -> Self {
        let mut roots: Vec<TreeNode> = folders
            .iter()
            .map(|(path, label, icon)| {
                TreeNode::folder_named(path.clone(), label.clone(), Some(icon.clone()))
            })
            .collect();
        roots.extend(
            drives
                .iter()
                .map(|(path, label, kind)| TreeNode::drive(path.clone(), label.clone(), *kind)),
        );
        DirTree {
            roots,
            active_path: None,
            reveal_to: None,
        }
    }

    /// Reemplaza las raíces de unidades cuando la plataforma detecta cambios de dispositivos.
    /// Conserva la expansión y los hijos cargados de las unidades que siguen conectadas; las
    /// carpetas raíz conocidas y el estado de selección/reveal permanecen intactos.
    pub fn replace_drives(&mut self, drives: &[(PathBuf, String, DriveKind)]) {
        let old_roots = std::mem::take(&mut self.roots);
        let mut existing: std::collections::HashMap<PathBuf, TreeNode> = old_roots
            .iter()
            .filter(|root| root.drive_kind.is_some())
            .map(|root| (root.path.clone(), root.clone()))
            .collect();
        self.roots = old_roots
            .into_iter()
            .filter(|root| root.drive_kind.is_none())
            .collect();
        for (path, label, kind) in drives {
            let mut root = existing
                .remove(path)
                .unwrap_or_else(|| TreeNode::drive(path.clone(), label.clone(), *kind));
            root.name.clone_from(label);
            root.drive_kind = Some(*kind);
            self.roots.push(root);
        }
    }

    /// `true` si el árbol no tiene raíces todavía (aún no inicializado).
    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// Recorre todas las raíces buscando el primer nodo cuyo `path == path`.
    pub fn node_at(&self, path: &Path) -> Option<&TreeNode> {
        self.roots.iter().find_map(|r| find_node(r, path))
    }

    /// Versión mutable de `node_at`.
    pub fn node_at_mut(&mut self, path: &Path) -> Option<&mut TreeNode> {
        self.roots.iter_mut().find_map(|r| find_node_mut(r, path))
    }

    /// Las rutas de los nodos VISIBLES en orden de display (raíces, y los hijos de cada nodo
    /// expandido, recursivo). Mismo orden que la lista aplanada que pinta la UI; base de la
    /// navegación por teclado del árbol (foco anterior/siguiente).
    pub fn flat_paths(&self) -> Vec<PathBuf> {
        fn walk(node: &TreeNode, out: &mut Vec<PathBuf>) {
            out.push(node.path.clone());
            if node.expanded {
                if let Some(children) = node.children.as_ref() {
                    for child in children {
                        walk(child, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        for root in &self.roots {
            walk(root, &mut out);
        }
        out
    }

    /// Las rutas de `flat_paths` que están expandidas, sin copiar las demás.
    pub fn expanded_paths(&self) -> Vec<PathBuf> {
        fn walk(node: &TreeNode, out: &mut Vec<PathBuf>) {
            if !node.expanded {
                return;
            }
            out.push(node.path.clone());
            for child in node.children.iter().flatten() {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        for root in &self.roots {
            walk(root, &mut out);
        }
        out
    }

    /// La ruta del padre de `path` en el árbol (el nodo cuyo `children` lo contiene), o `None`
    /// si es una raíz o no está. Para colapsar/subir con ←.
    pub fn parent_of(&self, path: &Path) -> Option<PathBuf> {
        fn walk(node: &TreeNode, target: &Path) -> Option<PathBuf> {
            if let Some(children) = node.children.as_ref() {
                if children.iter().any(|c| c.path == target) {
                    return Some(node.path.clone());
                }
                for child in children {
                    if let Some(p) = walk(child, target) {
                        return Some(p);
                    }
                }
            }
            None
        }
        self.roots.iter().find_map(|r| walk(r, path))
    }

    /// Marca el nodo como `Loading`, expandido, y prepara su lista de hijos vacía
    /// (lista para recibir los que lleguen del worker). No-op si el path no existe.
    pub fn begin_loading(&mut self, path: &Path) {
        if let Some(node) = self.node_at_mut(path) {
            node.expanded = true;
            node.state = NodeState::Loading;
            node.children = Some(Vec::new());
        }
    }

    /// Inserta una subcarpeta `child_dir` en el nodo `parent`, manteniendo el orden
    /// por nombre (case-insensitive). No-op si el padre no existe o aún no tiene
    /// `children` inicializado.
    pub fn push_child(&mut self, parent: &Path, child_dir: PathBuf) {
        if let Some(node) = self.node_at_mut(parent) {
            if let Some(children) = node.children.as_mut() {
                let child = TreeNode::folder(child_dir);
                let key = child.name.to_lowercase();
                // Los hijos ya están ordenados: búsqueda binaria. Recorrerlos todos por cada
                // subcarpeta que llega congelaba la ventana en carpetas con miles de ellas.
                let pos = children.partition_point(|c| c.name.to_lowercase() <= key);
                children.insert(pos, child);
            }
        }
    }

    /// Cierra el listado de un nodo: `Loaded`/`Empty` según tenga hijos, o `Error`.
    pub fn finish_loading(&mut self, path: &Path, outcome: NodeOutcome) {
        if let Some(node) = self.node_at_mut(path) {
            node.state = match outcome {
                NodeOutcome::Error => NodeState::Error,
                NodeOutcome::Done => {
                    let has = node
                        .children
                        .as_ref()
                        .map(|c| !c.is_empty())
                        .unwrap_or(false);
                    if has {
                        NodeState::Loaded
                    } else {
                        NodeState::Empty
                    }
                }
            };
        }
    }

    /// Colapsa un nodo conservando sus hijos ya cargados.
    pub fn collapse(&mut self, path: &Path) {
        if let Some(node) = self.node_at_mut(path) {
            node.expanded = false;
        }
    }

    /// Reabre un nodo YA cargado sin re-listar: solo marca `expanded = true`,
    /// conservando sus hijos y su estado. Simétrico de `collapse`. (Para re-listar
    /// de cero, usar `begin_loading`.)
    pub fn expand_loaded(&mut self, path: &Path) {
        if let Some(node) = self.node_at_mut(path) {
            node.expanded = true;
        }
    }

    /// Fija la carpeta activa (a resaltar) y marca que hay que revelarla (scroll).
    pub fn set_active(&mut self, path: PathBuf) {
        self.active_path = Some(path.clone());
        self.reveal_to = Some(path);
    }

    /// Limpia el scroll pendiente (tras hacerlo). Conserva `active_path`.
    pub fn clear_reveal(&mut self) {
        self.reveal_to = None;
    }

    /// Dada una carpeta destino, devuelve la cadena de ancestros que hay que
    /// EXPANDIR para revelarla, desde la raíz/unidad hacia abajo (sin incluir el
    /// destino final). Vacía si ninguna raíz del árbol es prefijo del destino.
    pub fn reveal_chain(&self, target: &Path) -> Vec<PathBuf> {
        // Buscar la raíz (unidad) que es prefijo del destino.
        let root = self
            .roots
            .iter()
            .find(|r| target.starts_with(&r.path))
            .map(|r| r.path.clone());
        let Some(root) = root else {
            return Vec::new();
        };
        // Si el destino ES la raíz, no hay nada que expandir.
        if target == root {
            return Vec::new();
        }
        // Construir desde la raíz: root, root/a, root/a/b, ... sin incluir target.
        let mut chain = Vec::new();
        let mut acc = root.clone();
        chain.push(acc.clone());
        if let Ok(rel) = target.strip_prefix(&root) {
            let comps: Vec<_> = rel.components().collect();
            // Todos menos el último componente (ese es el destino, no se expande).
            for comp in comps.iter().take(comps.len().saturating_sub(1)) {
                acc = acc.join(comp.as_os_str());
                chain.push(acc.clone());
            }
        }
        chain
    }
}

/// Busca recursivamente un nodo por path dentro de `node`.
fn find_node<'a>(node: &'a TreeNode, path: &Path) -> Option<&'a TreeNode> {
    if node.path == path {
        return Some(node);
    }
    let children = node.children.as_ref()?;
    // Los hijos están dentro de la carpeta de su padre: las demás ramas no se recorren.
    if !path.starts_with(&node.path) {
        return None;
    }
    children.iter().find_map(|c| find_node(c, path))
}

/// Versión mutable de `find_node`.
fn find_node_mut<'a>(node: &'a mut TreeNode, path: &Path) -> Option<&'a mut TreeNode> {
    if node.path == path {
        return Some(node);
    }
    let children = node.children.as_mut()?;
    if !path.starts_with(&node.path) {
        return None;
    }
    children.iter_mut().find_map(|c| find_node_mut(c, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive_list() -> Vec<(PathBuf, String, DriveKind)> {
        vec![
            (PathBuf::from("C:\\"), "C:\\".into(), DriveKind::Fixed),
            (PathBuf::from("D:\\"), "D:\\".into(), DriveKind::Removable),
        ]
    }

    #[test]
    fn from_drives_crea_una_raiz_por_unidad() {
        let t = DirTree::from_drives(&drive_list());
        assert_eq!(t.roots.len(), 2);
        assert_eq!(t.roots[0].path, PathBuf::from("C:\\"));
        assert_eq!(t.roots[0].drive_kind, Some(DriveKind::Fixed));
        assert!(!t.roots[0].expanded);
        assert_eq!(t.roots[0].state, NodeState::Collapsed);
        assert!(t.roots[0].children.is_none());
    }

    #[test]
    fn replace_drives_preserva_raices_fisicas_y_estado_de_unidades_conservadas() {
        let folders = vec![(
            PathBuf::from("C:\\Users\\usuario\\Documents"),
            "Documentos".to_string(),
            "documents".to_string(),
        )];
        let mut t = DirTree::from_folders_and_drives(&folders, &drive_list());
        t.begin_loading(Path::new("C:\\"));
        t.push_child(Path::new("C:\\"), PathBuf::from("C:\\Users"));
        t.finish_loading(Path::new("C:\\"), NodeOutcome::Done);
        t.set_active(PathBuf::from("C:\\Users"));

        t.replace_drives(&[
            (PathBuf::from("C:\\"), "Windows".into(), DriveKind::Fixed),
            (PathBuf::from("E:\\"), "E:\\".into(), DriveKind::Removable),
        ]);

        assert_eq!(t.roots.len(), 3);
        assert_eq!(t.roots[0].name, "Documentos");
        let c = t.node_at(Path::new("C:\\")).unwrap();
        assert_eq!(c.name, "Windows");
        assert!(c.expanded);
        assert_eq!(c.state, NodeState::Loaded);
        assert_eq!(c.children.as_ref().map(Vec::len), Some(1));
        assert!(t.node_at(Path::new("D:\\")).is_none());
        assert!(t.node_at(Path::new("E:\\")).is_some());
        assert_eq!(t.active_path, Some(PathBuf::from("C:\\Users")));
    }

    #[test]
    fn folder_toma_el_ultimo_componente_como_nombre() {
        let n = TreeNode::folder(PathBuf::from("C:\\Users\\usuario"));
        assert_eq!(n.name, "usuario");
        assert_eq!(n.drive_kind, None);
    }

    #[cfg(unix)]
    #[test]
    fn folder_muestra_bytes_no_utf8_escapados_y_conserva_la_ruta_original() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let path = PathBuf::from(OsString::from_vec(b"/tmp/carpeta-\xff".to_vec()));
        let node = TreeNode::folder(path.clone());

        assert_eq!(node.name, r"carpeta-\xFF");
        assert_eq!(node.path, path);
    }

    #[test]
    fn node_at_encuentra_la_raiz() {
        let t = DirTree::from_drives(&drive_list());
        assert!(t.node_at(Path::new("C:\\")).is_some());
        assert!(t.node_at(Path::new("Z:\\")).is_none());
    }

    #[test]
    fn begin_loading_marca_loading_y_expandido() {
        let mut t = DirTree::from_drives(&drive_list());
        t.begin_loading(Path::new("C:\\"));
        let n = t.node_at(Path::new("C:\\")).unwrap();
        assert_eq!(n.state, NodeState::Loading);
        assert!(n.expanded);
        assert_eq!(n.children.as_ref().map(|c| c.len()), Some(0));
    }

    #[test]
    fn push_child_inserta_ordenado_case_insensitive() {
        let mut t = DirTree::from_drives(&drive_list());
        t.begin_loading(Path::new("C:\\"));
        t.push_child(Path::new("C:\\"), PathBuf::from("C:\\Windows"));
        t.push_child(Path::new("C:\\"), PathBuf::from("C:\\apps"));
        t.push_child(Path::new("C:\\"), PathBuf::from("C:\\Users"));
        let n = t.node_at(Path::new("C:\\")).unwrap();
        let names: Vec<&str> = n
            .children
            .as_ref()
            .unwrap()
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names, vec!["apps", "Users", "Windows"]);
    }

    #[test]
    fn push_child_mantiene_el_orden_con_muchas_carpetas_desordenadas() {
        let mut t = DirTree::from_drives(&drive_list());
        let c = Path::new("C:\\");
        t.begin_loading(c);
        for i in 0..2000u32 {
            let n = i * 7919 % 2000;
            let name = if n % 2 == 0 {
                format!("Dir{n:04}")
            } else {
                format!("dir{n:04}")
            };
            t.push_child(c, c.join(name));
        }
        let names: Vec<String> = t
            .node_at(c)
            .unwrap()
            .children
            .iter()
            .flatten()
            .map(|n| n.name.to_lowercase())
            .collect();
        let esperado: Vec<String> = (0..2000).map(|n| format!("dir{n:04}")).collect();
        assert_eq!(names, esperado);
    }

    #[test]
    fn expanded_paths_son_las_visibles_expandidas_y_node_at_las_encuentra() {
        let mut t = DirTree::from_folders_and_drives(
            &[(
                PathBuf::from("C:\\Users\\Docs"),
                "Docs".into(),
                "documents".into(),
            )],
            &drive_list(),
        );
        for (parent, child) in [
            ("C:\\", "C:\\Users"),
            ("C:\\Users", "C:\\Users\\Docs"),
            ("C:\\Users", "C:\\Users\\Fotos"),
            ("C:\\Users\\Fotos", "C:\\Users\\Fotos\\2026"),
        ] {
            if t.node_at(Path::new(parent)).unwrap().children.is_none() {
                t.begin_loading(Path::new(parent));
            }
            t.push_child(Path::new(parent), PathBuf::from(child));
        }
        let de_flat = |t: &DirTree| -> Vec<PathBuf> {
            t.flat_paths()
                .into_iter()
                .filter(|p| t.node_at(p).unwrap().expanded)
                .collect()
        };
        assert_eq!(t.expanded_paths(), de_flat(&t));
        assert_eq!(t.expanded_paths().len(), 3);
        assert!(t.node_at(Path::new("C:\\Users\\Fotos\\2026")).is_some());
        // Una rama cerrada oculta a sus descendientes expandidos.
        t.collapse(Path::new("C:\\Users"));
        assert_eq!(t.expanded_paths(), [PathBuf::from("C:\\")]);
    }

    #[test]
    fn finish_loading_con_hijos_queda_loaded() {
        let mut t = DirTree::from_drives(&drive_list());
        t.begin_loading(Path::new("C:\\"));
        t.push_child(Path::new("C:\\"), PathBuf::from("C:\\Users"));
        t.finish_loading(Path::new("C:\\"), NodeOutcome::Done);
        assert_eq!(
            t.node_at(Path::new("C:\\")).unwrap().state,
            NodeState::Loaded
        );
    }

    #[test]
    fn finish_loading_sin_hijos_queda_empty() {
        let mut t = DirTree::from_drives(&drive_list());
        t.begin_loading(Path::new("C:\\"));
        t.finish_loading(Path::new("C:\\"), NodeOutcome::Done);
        assert_eq!(
            t.node_at(Path::new("C:\\")).unwrap().state,
            NodeState::Empty
        );
    }

    #[test]
    fn finish_loading_error_queda_error() {
        let mut t = DirTree::from_drives(&drive_list());
        t.begin_loading(Path::new("C:\\"));
        t.finish_loading(Path::new("C:\\"), NodeOutcome::Error);
        assert_eq!(
            t.node_at(Path::new("C:\\")).unwrap().state,
            NodeState::Error
        );
    }

    #[test]
    fn flat_paths_y_parent_of() {
        let mut t = DirTree::from_drives(&drive_list());
        // Colapsado: solo las raíces.
        assert_eq!(
            t.flat_paths(),
            vec![PathBuf::from("C:\\"), PathBuf::from("D:\\")]
        );
        // Expandir C:\ con un hijo → aparece entre C:\ y D:\.
        t.begin_loading(Path::new("C:\\"));
        t.push_child(Path::new("C:\\"), PathBuf::from("C:\\Users"));
        t.finish_loading(Path::new("C:\\"), NodeOutcome::Done);
        assert_eq!(
            t.flat_paths(),
            vec![
                PathBuf::from("C:\\"),
                PathBuf::from("C:\\Users"),
                PathBuf::from("D:\\"),
            ]
        );
        // El padre de C:\Users es C:\; las raíces no tienen padre.
        assert_eq!(
            t.parent_of(Path::new("C:\\Users")),
            Some(PathBuf::from("C:\\"))
        );
        assert_eq!(t.parent_of(Path::new("C:\\")), None);
        // Colapsar C:\ esconde sus hijos del flat.
        t.collapse(Path::new("C:\\"));
        assert_eq!(
            t.flat_paths(),
            vec![PathBuf::from("C:\\"), PathBuf::from("D:\\")]
        );
    }

    #[test]
    fn collapse_conserva_hijos() {
        let mut t = DirTree::from_drives(&drive_list());
        t.begin_loading(Path::new("C:\\"));
        t.push_child(Path::new("C:\\"), PathBuf::from("C:\\Users"));
        t.finish_loading(Path::new("C:\\"), NodeOutcome::Done);
        t.collapse(Path::new("C:\\"));
        let n = t.node_at(Path::new("C:\\")).unwrap();
        assert!(!n.expanded);
        assert_eq!(n.children.as_ref().map(|c| c.len()), Some(1));
        assert_eq!(n.state, NodeState::Loaded);
    }

    #[test]
    fn set_active_fija_path_y_reveal() {
        let mut t = DirTree::from_drives(&drive_list());
        t.set_active(PathBuf::from("C:\\Users\\usuario"));
        assert_eq!(t.active_path, Some(PathBuf::from("C:\\Users\\usuario")));
        assert_eq!(t.reveal_to, Some(PathBuf::from("C:\\Users\\usuario")));
    }

    #[test]
    fn reveal_chain_devuelve_ancestros_desde_la_raiz() {
        let t = DirTree::from_drives(&drive_list());
        let chain = t.reveal_chain(Path::new("C:\\Users\\usuario\\Documents"));
        assert_eq!(
            chain,
            vec![
                PathBuf::from("C:\\"),
                PathBuf::from("C:\\Users"),
                PathBuf::from("C:\\Users\\usuario"),
            ]
        );
    }

    #[test]
    fn reveal_chain_de_una_raiz_es_vacia() {
        let t = DirTree::from_drives(&drive_list());
        let chain = t.reveal_chain(Path::new("C:\\"));
        assert!(chain.is_empty());
    }

    #[test]
    fn reveal_chain_sin_raiz_conocida_es_vacia() {
        let t = DirTree::from_drives(&drive_list());
        let chain = t.reveal_chain(Path::new("Z:\\algo"));
        assert!(chain.is_empty());
    }

    #[test]
    fn clear_reveal_borra_el_pendiente() {
        let mut t = DirTree::from_drives(&drive_list());
        t.set_active(PathBuf::from("C:\\Users"));
        t.clear_reveal();
        assert_eq!(t.reveal_to, None);
        assert_eq!(t.active_path, Some(PathBuf::from("C:\\Users")));
    }

    #[test]
    fn expand_loaded_reexpande_sin_borrar_hijos() {
        let mut t = DirTree::from_drives(&drive_list());
        t.begin_loading(Path::new("C:\\"));
        t.push_child(Path::new("C:\\"), PathBuf::from("C:\\Users"));
        t.finish_loading(Path::new("C:\\"), NodeOutcome::Done);
        t.collapse(Path::new("C:\\"));
        // Reabrir SIN re-listar: vuelve a expanded=true y conserva los hijos.
        t.expand_loaded(Path::new("C:\\"));
        let n = t.node_at(Path::new("C:\\")).unwrap();
        assert!(n.expanded, "vuelve a estar expandido");
        assert_eq!(
            n.children.as_ref().map(|c| c.len()),
            Some(1),
            "conserva hijos"
        );
        assert_eq!(n.state, NodeState::Loaded, "sigue Loaded, no Loading");
    }
}
