// Naygo — unión de vértices y simplificación acotada de mallas para la vista previa.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Recibe triángulos sueltos, de a uno, y arma una malla indexada de tamaño acotado.
//!
//! Primero une los vértices idénticos (un STL repite cada uno unas seis veces). Si la malla aún
//! supera el tope, agrupa los vértices en una grilla cada vez más gruesa: los triángulos que
//! caben en una celda desaparecen y los demás se estiran hasta tocarse. A diferencia de tomar uno
//! de cada N triángulos, la superficie no queda perforada; solo se pierden los detalles más finos
//! que una celda. Nunca retiene más que el tope, sea cual sea el tamaño del archivo.

use super::{Mesh, MeshError, MeshInfo, MeshScene, Triangle, Vec3};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// Tope de triángulos y de vértices retenidos.
pub(super) const RETAINED_MAX: usize = 1_000_000;
/// Celdas por lado de la primera grilla: más fina que los píxeles de la vista.
const FIRST_GRID: f32 = 1024.0;

type Color = Option<[u8; 4]>;
type Cell = [i32; 3];

/// Mezcla rápida para claves de tres enteros. No necesita resistir claves hostiles: el lector
/// corre aislado, con tope de tiempo y de memoria.
#[derive(Default)]
struct CellHasher(u64);

impl Hasher for CellHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u32(u32::from(*byte));
        }
    }
    fn write_u32(&mut self, value: u32) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(value)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_i32(&mut self, value: i32) {
        self.write_u32(value as u32);
    }
}

pub(super) struct Welder {
    /// Lado de la celda; `None` mientras solo se unen vértices idénticos.
    cell: Option<f32>,
    /// Esquina desde la que se cuentan las celdas; se fija con la primera grilla.
    origin: Vec3,
    index: HashMap<Cell, u32, BuildHasherDefault<CellHasher>>,
    vertices: Vec<Vec3>,
    triangles: Vec<Triangle>,
    /// Vacío hasta que llega el primer color; después, uno por triángulo.
    colors: Vec<Color>,
    limit: usize,
    measure_only: bool,
    source_triangles: usize,
    min: Vec3,
    max: Vec3,
}

impl Welder {
    pub(super) fn new() -> Self {
        Self::with_limit(RETAINED_MAX)
    }

    /// Solo cuenta triángulos y mide, sin retener geometría (panel de Propiedades).
    pub(super) fn measuring() -> Self {
        Self {
            measure_only: true,
            ..Self::new()
        }
    }

    pub(super) fn with_limit(limit: usize) -> Self {
        let far = |value| Vec3 {
            x: value,
            y: value,
            z: value,
        };
        Self {
            cell: None,
            origin: Vec3::default(),
            index: HashMap::default(),
            vertices: Vec::new(),
            triangles: Vec::new(),
            colors: Vec::new(),
            limit,
            measure_only: false,
            source_triangles: 0,
            min: far(f32::INFINITY),
            max: far(f32::NEG_INFINITY),
        }
    }

    pub(super) fn is_measuring(&self) -> bool {
        self.measure_only
    }

    /// Cuenta y mide un triángulo del archivo.
    pub(super) fn measure(&mut self, points: [Vec3; 3]) {
        self.source_triangles += 1;
        for point in points {
            self.min.x = self.min.x.min(point.x);
            self.min.y = self.min.y.min(point.y);
            self.min.z = self.min.z.min(point.z);
            self.max.x = self.max.x.max(point.x);
            self.max.y = self.max.y.max(point.y);
            self.max.z = self.max.z.max(point.z);
        }
    }

    /// Triángulo del archivo: lo mide y lo agrega.
    pub(super) fn push(&mut self, points: [Vec3; 3], color: Color) {
        self.measure(points);
        self.add(points, color);
    }

    /// Agrega un triángulo a la malla sin contarlo: los trozos en que se divide un triángulo
    /// pintado no son triángulos del archivo.
    pub(super) fn add(&mut self, points: [Vec3; 3], color: Color) {
        if self.measure_only {
            return;
        }
        // Antes de agregar: un triángulo sin área no se guarda, pero sus vértices sí ocupan.
        if self.triangles.len() >= self.limit || self.vertices.len() + 3 > self.limit {
            self.coarsen();
        }
        let ids = points.map(|point| self.vertex(point));
        if degenerate(ids) {
            return;
        }
        if color.is_some() && self.colors.is_empty() {
            self.colors.resize(self.triangles.len(), None);
        }
        // Con el primer triángulo coloreado `colors` sigue vacío tras `resize(0)`: el largo de
        // `triangles` distingue ese caso del de una malla sin colores.
        if color.is_some() || !self.colors.is_empty() {
            self.colors.push(color);
        }
        self.triangles.push(Triangle(ids));
    }

    fn key(&self, point: Vec3) -> Cell {
        match self.cell {
            // `+ 0.0` iguala el cero negativo con el positivo.
            None => [point.x, point.y, point.z].map(|value| (value + 0.0).to_bits() as i32),
            Some(cell) => [
                point.x - self.origin.x,
                point.y - self.origin.y,
                point.z - self.origin.z,
            ]
            .map(|value| (value / cell).floor() as i32),
        }
    }

    /// El primer punto que cae en una celda la representa: es un punto real de la superficie.
    fn vertex(&mut self, point: Vec3) -> u32 {
        let next = self.vertices.len() as u32;
        let id = *self.index.entry(self.key(point)).or_insert(next);
        if id == next {
            self.vertices.push(point);
        }
        id
    }

    /// Deja una sola de las caras que ocupan los mismos vértices con la misma orientación.
    fn drop_repeated(&mut self) {
        let mut seen: HashSet<[u32; 3], BuildHasherDefault<CellHasher>> = HashSet::default();
        let mut kept = 0;
        for position in 0..self.triangles.len() {
            let triangle = self.triangles[position];
            let [a, b, c] = triangle.0;
            // Empezar por el menor iguala las tres formas de escribir la misma cara.
            let face = match a.min(b).min(c) {
                least if least == a => [a, b, c],
                least if least == b => [b, c, a],
                _ => [c, a, b],
            };
            if !seen.insert(face) {
                continue;
            }
            self.triangles[kept] = triangle;
            if !self.colors.is_empty() {
                self.colors[kept] = self.colors[position];
            }
            kept += 1;
        }
        self.triangles.truncate(kept);
        self.colors.truncate(kept);
    }

    /// Quita las caras repetidas y, si no basta, engruesa la grilla hasta dejar holgura bajo el
    /// tope. En ese orden: agrandar las celdas por caras repetidas borraría la figura entera.
    fn coarsen(&mut self) {
        let target = self.limit / 4 * 3;
        loop {
            self.drop_repeated();
            if self.triangles.len() <= target && self.vertices.len() <= target {
                return;
            }
            let extent = (self.max.x - self.min.x)
                .max(self.max.y - self.min.y)
                .max(self.max.z - self.min.z)
                .max(f32::MIN_POSITIVE);
            self.cell = Some(match self.cell {
                None => {
                    self.origin = self.min;
                    extent / FIRST_GRID
                }
                Some(cell) => cell * 2.0,
            });
            let vertices = std::mem::take(&mut self.vertices);
            self.index.clear();
            let ids: Vec<u32> = vertices.iter().map(|point| self.vertex(*point)).collect();
            let mut kept = 0;
            for position in 0..self.triangles.len() {
                let moved = self.triangles[position].0.map(|id| ids[id as usize]);
                if degenerate(moved) {
                    continue;
                }
                self.triangles[kept] = Triangle(moved);
                if !self.colors.is_empty() {
                    self.colors[kept] = self.colors[position];
                }
                kept += 1;
            }
            self.triangles.truncate(kept);
            self.colors.truncate(kept);
        }
    }

    pub(super) fn info(&self, unit: &str) -> Result<MeshInfo, MeshError> {
        if self.source_triangles == 0 {
            return Err(MeshError::Empty);
        }
        Ok(MeshInfo {
            triangle_count: self.source_triangles,
            dimensions: [
                self.max.x - self.min.x,
                self.max.y - self.min.y,
                self.max.z - self.min.z,
            ],
            unit: unit.to_string(),
        })
    }

    pub(super) fn finish(self, unit: &str) -> Result<MeshScene, MeshError> {
        let info = self.info(unit)?;
        if self.triangles.is_empty() {
            return Err(MeshError::Empty);
        }
        drop(self.index);
        Ok(MeshScene {
            mesh: Mesh {
                vertices: self.vertices,
                triangles: self.triangles,
                colors: self.colors,
                unit: unit.to_string(),
            },
            info,
        })
    }
}

fn degenerate([a, b, c]: [u32; 3]) -> bool {
    a == b || b == c || a == c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3 { x, y, z }
    }

    /// Superficie ondulada de `side`² cuadrados, con los vértices repetidos como en un STL.
    fn sheet(welder: &mut Welder, side: usize, color: Color) {
        let at = |x: usize, y: usize| {
            let (x, y) = (x as f32 / side as f32, y as f32 / side as f32);
            point(x * 100.0, y * 100.0, (x * 6.0).sin() * 8.0)
        };
        for y in 0..side {
            for x in 0..side {
                welder.push([at(x, y), at(x + 1, y), at(x, y + 1)], color);
                welder.push([at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)], color);
            }
        }
    }

    #[test]
    fn une_los_vertices_repetidos_sin_perder_triangulos() {
        let mut welder = Welder::new();
        sheet(&mut welder, 20, None);
        let scene = welder.finish("mm").unwrap();
        assert_eq!(scene.mesh.vertices.len(), 21 * 21);
        assert_eq!(scene.mesh.triangles.len(), 800);
        assert!(scene.mesh.colors.is_empty());
        assert_eq!(scene.info.triangle_count, 800);
    }

    #[test]
    fn sobre_el_tope_simplifica_sin_agujeros_y_conserva_las_medidas() {
        let red = Some([255, 0, 0, 255]);
        let mut welder = Welder::with_limit(2_000);
        sheet(&mut welder, 200, red);
        let scene = welder.finish("mm").unwrap();
        assert!(scene.mesh.triangles.len() < 2_000);
        assert!(scene.mesh.triangles.len() > 200, "conserva la forma");
        assert_eq!(scene.mesh.colors.len(), scene.mesh.triangles.len());
        assert!(scene.mesh.colors.iter().all(|color| *color == red));
        // Cuenta y medidas son las del archivo, no las de la malla simplificada.
        assert_eq!(scene.info.triangle_count, 80_000);
        assert_eq!(scene.info.dimensions[0], 100.0);
        // Vista de planta: el área cubierta sigue siendo casi toda la hoja.
        let area: f32 = scene
            .mesh
            .triangles
            .iter()
            .map(|triangle| {
                let [a, b, c] = triangle.0.map(|id| scene.mesh.vertices[id as usize]);
                ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)) * 0.5
            })
            .sum();
        assert!(area > 9_000.0, "área cubierta {area} de 10000");
    }

    #[test]
    fn un_modelo_lejos_del_origen_y_los_triangulos_sin_area_respetan_el_tope() {
        let mut welder = Welder::with_limit(2_000);
        for index in 0..60_000 {
            let x = 900_000.0 + (index % 300) as f32;
            let y = -900_000.0 + (index / 300) as f32;
            let (a, b) = (point(x, y, 0.0), point(x + 1.0, y, 0.0));
            welder.push([a, a, b], None);
            assert!(welder.vertices.len() <= 2_000);
            welder.push([a, b, point(x, y + 1.0, 0.0)], None);
        }
        assert!(welder.finish("mm").unwrap().mesh.triangles.len() > 200);
    }

    #[test]
    fn miles_de_caras_repetidas_no_borran_la_figura() {
        let red = Some([255, 0, 0, 255]);
        let corners = [
            point(0.0, 0.0, 0.0),
            point(1.0, 0.0, 0.0),
            point(0.0, 1.0, 0.0),
        ];
        let mut welder = Welder::with_limit(100);
        for turn in 0..10_000 {
            let [a, b, c] = [0, 1, 2].map(|corner| corners[(corner + turn) % 3]);
            welder.push([a, b, c], red);
        }
        let scene = welder.finish("mm").unwrap();
        assert!((1..=100).contains(&scene.mesh.triangles.len()));
        assert_eq!(scene.mesh.colors.len(), scene.mesh.triangles.len());
        assert_eq!(scene.mesh.vertices.len(), 3);
        assert_eq!(scene.info.triangle_count, 10_000);
    }

    #[test]
    fn un_color_tardio_deja_sin_color_a_los_anteriores() {
        let triangle = |x| {
            [
                point(x, 0.0, 0.0),
                point(x + 1.0, 0.0, 0.0),
                point(x, 1.0, 0.0),
            ]
        };
        let mut welder = Welder::new();
        welder.push(triangle(0.0), None);
        welder.push(triangle(5.0), Some([1, 2, 3, 255]));
        welder.push(triangle(9.0), None);
        let scene = welder.finish("mm").unwrap();
        assert_eq!(scene.mesh.colors, [None, Some([1, 2, 3, 255]), None]);
    }

    #[test]
    fn medir_no_retiene_geometria() {
        let mut welder = Welder::measuring();
        sheet(&mut welder, 10, None);
        assert!(welder.vertices.is_empty() && welder.triangles.is_empty());
        assert_eq!(welder.info("mm").unwrap().triangle_count, 200);
        assert_eq!(
            Welder::measuring().info("mm").unwrap_err(),
            MeshError::Empty
        );
    }
}
