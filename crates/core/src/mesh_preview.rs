// Naygo — parseo y rasterización por CPU de previews STL/3MF.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Produce una imagen RGBA estática sin GPU ni tipos de UI. Diseñado para ejecutarse en el
//! worker cancelable de preview.

use crate::CancellationToken;
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub const MESH_MAX_BYTES: u64 = 300 * 1024 * 1024;
/// Triángulos que puede declarar un 3MF. Un STL no tiene este tope: se lee por tramos y la malla
/// que se retiene está acotada (ver `mesh_weld.rs`).
pub const MESH_MAX_TRIANGLES: usize = 2_000_000;

#[path = "mesh_3mf.rs"]
mod package_3mf;
#[path = "mesh_scene_wire.rs"]
mod scene_wire;
#[path = "mesh_stl.rs"]
mod stl;
#[path = "mesh_weld.rs"]
mod weld;
pub use scene_wire::SCENE_MAX_BYTES;
/// Scratch del rasterizador local; no incluye la escena retenida ni el frame entregado.
pub const RENDER_WORK_MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Triangle([u32; 3]);

#[derive(Clone, Debug, PartialEq)]
pub struct MeshInfo {
    /// Triángulos del archivo; la malla retenida puede tener menos.
    pub triangle_count: usize,
    pub dimensions: [f32; 3],
    pub unit: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshPreview {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub info: MeshInfo,
}

/// Presentation of retained geometry. `Source` uses supported embedded 3MF colors where present.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeshColor {
    #[default]
    Blue,
    White,
    Warm,
    Source,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeshSurface {
    #[default]
    Solid,
    Edges,
    Wireframe,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshAppearance {
    pub color: MeshColor,
    pub surface: MeshSurface,
}

/// Geometría ya leída de un STL/3MF. Mantenerla separada de la rasterización permite que la UI
/// rote o acerque el modelo sin volver a tocar el disco por cada movimiento del mouse.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshScene {
    mesh: Mesh,
    pub info: MeshInfo,
}

impl MeshScene {
    /// Si el archivo traía colores.
    pub fn has_colors(&self) -> bool {
        !self.mesh.colors.is_empty()
    }

    /// Capacidades realmente retenidas (no sólo longitudes). No estima temporales de parseo.
    pub fn retained_bytes(&self) -> Option<usize> {
        self.mesh
            .vertices
            .capacity()
            .checked_mul(std::mem::size_of::<Vec3>())?
            .checked_add(
                self.mesh
                    .triangles
                    .capacity()
                    .checked_mul(std::mem::size_of::<Triangle>())?,
            )?
            .checked_add(
                self.mesh
                    .colors
                    .capacity()
                    .checked_mul(std::mem::size_of::<Option<[u8; 4]>>())?,
            )?
            .checked_add(self.mesh.unit.capacity())?
            .checked_add(self.info.unit.capacity())
    }
}

/// Cámara ortográfica del preview 3D, «de mesa»: el modelo gira sobre su eje vertical (Z) y la
/// vista se inclina entre justo desde arriba y justo desde abajo. El eje vertical del modelo
/// queda siempre derecho en pantalla, así una pieza nunca termina ladeada.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshCamera {
    /// Giro sobre el eje vertical del modelo, en grados, en `[0, 360)`.
    turn: f32,
    /// Altura desde la que se mira, en grados: 90 = desde arriba, -90 = desde abajo.
    elevation: f32,
    pub zoom: f32,
}

/// Altura de la vista isométrica que entrega `project`: atan(1 / √2).
const ISOMETRIC_ELEVATION: f32 = 35.264_39;

impl Default for MeshCamera {
    fn default() -> Self {
        Self {
            turn: 0.0,
            elevation: ISOMETRIC_ELEVATION,
            zoom: 1.0,
        }
    }
}

impl MeshCamera {
    /// Gira el modelo con el arrastre, en grados: el delta horizontal sobre su eje vertical y el
    /// vertical inclinando la vista. Ignora entradas no finitas.
    pub fn orbit(&mut self, horizontal_degrees: f32, vertical_degrees: f32) {
        if !horizontal_degrees.is_finite() || !vertical_degrees.is_finite() {
            return;
        }
        self.turn = (self.turn + horizontal_degrees).rem_euclid(360.0);
        self.elevation = (self.elevation + vertical_degrees).clamp(-90.0, 90.0);
    }

    /// Orientación que se aplica después de `project`: primero el giro sobre el eje vertical del
    /// modelo tal como quedó en la vista isométrica, luego la inclinación sobre el eje X de
    /// pantalla.
    fn orientation(self) -> [f32; 4] {
        let (turn_sin, turn_cos) = (self.turn.to_radians() * 0.5).sin_cos();
        let (tilt_sin, tilt_cos) =
            ((self.elevation - ISOMETRIC_ELEVATION).to_radians() * 0.5).sin_cos();
        let up = project(Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        });
        let turn = [
            turn_cos,
            turn_sin * up[0],
            turn_sin * up[1],
            turn_sin * up[2],
        ];
        let tilt = [tilt_cos, tilt_sin, 0.0, 0.0];
        quaternion_normalize(quaternion_multiply(tilt, turn))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshError {
    Unsupported,
    Unreadable,
    Invalid,
    TooLarge,
    TooManyTriangles,
    Empty,
    Cancelled,
    /// El supervisor terminó un lector por tiempo, memoria o respuesta inválida.
    ReaderStopped,
}

#[derive(Clone, Debug, PartialEq)]
struct Mesh {
    vertices: Vec<Vec3>,
    triangles: Vec<Triangle>,
    // Empty for uncolored models; otherwise exactly one optional RGBA value per triangle.
    colors: Vec<Option<[u8; 4]>>,
    unit: String,
}

/// Matriz de cámara compartida por todo el frame; la conversión de orientación cuesta una vez por
/// raster y se reutiliza para vértices y normales.
#[derive(Clone, Copy, Debug)]
struct Rotation {
    matrix: [[f32; 3]; 3],
}

impl Rotation {
    fn new(camera: MeshCamera) -> Self {
        let [w, x, y, z] = camera.orientation();
        Self {
            matrix: [
                [
                    1.0 - 2.0 * (y * y + z * z),
                    2.0 * (x * y - w * z),
                    2.0 * (x * z + w * y),
                ],
                [
                    2.0 * (x * y + w * z),
                    1.0 - 2.0 * (x * x + z * z),
                    2.0 * (y * z - w * x),
                ],
                [
                    2.0 * (x * z - w * y),
                    2.0 * (y * z + w * x),
                    1.0 - 2.0 * (x * x + y * y),
                ],
            ],
        }
    }

    fn apply(self, point: Vec3) -> Vec3 {
        Vec3 {
            x: self.matrix[0][0] * point.x
                + self.matrix[0][1] * point.y
                + self.matrix[0][2] * point.z,
            y: self.matrix[1][0] * point.x
                + self.matrix[1][1] * point.y
                + self.matrix[1][2] * point.z,
            z: self.matrix[2][0] * point.x
                + self.matrix[2][1] * point.y
                + self.matrix[2][2] * point.z,
        }
    }
}

fn quaternion_multiply(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let [aw, ax, ay, az] = a;
    let [bw, bx, by, bz] = b;
    [
        aw * bw - ax * bx - ay * by - az * bz,
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
    ]
}

fn quaternion_normalize(q: [f32; 4]) -> [f32; 4] {
    let length = q.iter().map(|value| value * value).sum::<f32>().sqrt();
    if length.is_finite() && length > f32::EPSILON {
        q.map(|value| value / length)
    } else {
        [1.0, 0.0, 0.0, 0.0]
    }
}

/// Formatos que se previsualizan.
enum Format {
    Stl,
    Package3mf,
}

/// Comprueba tamaño y extensión antes de abrir el archivo.
fn admitted(path: &Path) -> Result<Format, MeshError> {
    let metadata = std::fs::metadata(path).map_err(|_| MeshError::Unreadable)?;
    if metadata.len() > MESH_MAX_BYTES {
        return Err(MeshError::TooLarge);
    }
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("stl") {
        Ok(Format::Stl)
    } else if extension.eq_ignore_ascii_case("3mf") {
        Ok(Format::Package3mf)
    } else {
        Err(MeshError::Unsupported)
    }
}

/// Lee el archivo hacia `welder` y devuelve su unidad.
fn read_into(
    path: &Path,
    welder: &mut weld::Welder,
    token: &CancellationToken,
) -> Result<String, MeshError> {
    match admitted(path)? {
        Format::Stl => stl::read(path, welder, token).map(|()| "sin unidad".to_string()),
        Format::Package3mf => package_3mf::read(path, welder, token),
    }
}

pub fn render_file(
    path: &Path,
    width: u32,
    height: u32,
    token: &CancellationToken,
) -> Result<MeshPreview, MeshError> {
    // Priorizar geometría para que la vista inicial corresponda al modelo manipulable. Si no se
    // puede leer, la miniatura del 3MF permite verlo igual. Nunca convertir una cancelación en
    // éxito.
    let scene = match load_scene(path, token) {
        Ok(scene) => scene,
        Err(MeshError::Cancelled) => return Err(MeshError::Cancelled),
        Err(error) => {
            return match admitted(path) {
                Ok(Format::Package3mf) => match render_3mf_thumbnail(path, width, height, token) {
                    Ok(Some(preview)) => Ok(preview),
                    Err(MeshError::Cancelled) => Err(MeshError::Cancelled),
                    _ => Err(error),
                },
                _ => Err(error),
            }
        }
    };
    let appearance = MeshAppearance {
        // Sin colores propios equivale al azul de siempre.
        color: MeshColor::Source,
        ..MeshAppearance::default()
    };
    let mut preview = render_scene_with_appearance(
        &scene,
        width,
        height,
        MeshCamera::default(),
        appearance,
        token,
    )?;
    preview.info = scene.info;
    Ok(preview)
}

/// Carga la geometría real de un STL/3MF sin recurrir a su miniatura embebida: al interactuar
/// el usuario necesita los triángulos reales para
/// poder rotar el objeto. Debe ejecutarse en un worker cancelable.
pub fn load_scene(path: &Path, token: &CancellationToken) -> Result<MeshScene, MeshError> {
    let mut welder = weld::Welder::new();
    let unit = read_into(path, &mut welder, token)?;
    welder.finish(&unit)
}

/// Rasteriza una escena ya cargada con la cámara indicada. No realiza I/O.
pub fn render_scene(
    scene: &MeshScene,
    width: u32,
    height: u32,
    camera: MeshCamera,
    token: &CancellationToken,
) -> Result<MeshPreview, MeshError> {
    render_scene_with_appearance(
        scene,
        width,
        height,
        camera,
        MeshAppearance::default(),
        token,
    )
}

/// Renders a retained scene with a presentation choice without reading or changing the source.
pub fn render_scene_with_appearance(
    scene: &MeshScene,
    width: u32,
    height: u32,
    camera: MeshCamera,
    appearance: MeshAppearance,
    token: &CancellationToken,
) -> Result<MeshPreview, MeshError> {
    rasterize(
        &scene.mesh,
        width.clamp(64, 1024),
        height.clamp(64, 1024),
        camera,
        appearance,
        token,
    )
}

/// Solo la miniatura incrustada de un 3MF, sin leer su geometría: para cuando el modelo agotó el
/// tiempo o la memoria del lector.
pub fn render_thumbnail(
    path: &Path,
    width: u32,
    height: u32,
    token: &CancellationToken,
) -> Result<MeshPreview, MeshError> {
    match admitted(path)? {
        Format::Package3mf => {
            render_3mf_thumbnail(path, width, height, token)?.ok_or(MeshError::Unsupported)
        }
        Format::Stl => Err(MeshError::Unsupported),
    }
}

fn render_3mf_thumbnail(
    path: &Path,
    width: u32,
    height: u32,
    token: &CancellationToken,
) -> Result<Option<MeshPreview>, MeshError> {
    let file = File::open(path).map_err(|_| MeshError::Unreadable)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| MeshError::Invalid)?;
    let mut best: Option<(u8, usize)> = None;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|_| MeshError::Invalid)?;
        let name = entry.name().replace('\\', "/").to_ascii_lowercase();
        let score = if name == "auxiliaries/.thumbnails/thumbnail_3mf.png" {
            Some(0)
        } else if name == "metadata/plate_1.png" {
            Some(1)
        } else if name.contains("thumbnail")
            && matches!(
                Path::new(&name).extension().and_then(|ext| ext.to_str()),
                Some("png" | "jpg" | "jpeg" | "webp")
            )
        {
            Some(2)
        } else {
            None
        };
        if let Some(score) = score {
            if best.map(|(old, _)| score < old).unwrap_or(true) {
                best = Some((score, index));
            }
        }
    }
    let Some((_, index)) = best else {
        return Ok(None);
    };
    if token.is_cancelled() {
        return Err(MeshError::Cancelled);
    }
    let mut entry = zip.by_index(index).map_err(|_| MeshError::Invalid)?;
    const THUMBNAIL_MAX_BYTES: u64 = 24 * 1024 * 1024;
    if entry.size() > THUMBNAIL_MAX_BYTES {
        return Ok(None);
    }
    let mut encoded = Vec::with_capacity(entry.size() as usize);
    entry
        .read_to_end(&mut encoded)
        .map_err(|_| MeshError::Invalid)?;
    if token.is_cancelled() {
        return Err(MeshError::Cancelled);
    }
    let decoded = image::load_from_memory(&encoded).map_err(|_| MeshError::Invalid)?;
    let resized = decoded.thumbnail(width.clamp(64, 1024), height.clamp(64, 1024));
    let rgba = resized.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(Some(MeshPreview {
        rgba: rgba.into_raw(),
        width,
        height,
        info: MeshInfo {
            triangle_count: 0,
            dimensions: [0.0; 3],
            unit: "millimeter".to_string(),
        },
    }))
}

/// Mide el modelo sin retener su geometría. Lo usa el Inspector en su worker.
pub fn inspect_file(path: &Path, token: &CancellationToken) -> Result<MeshInfo, MeshError> {
    let mut welder = weld::Welder::measuring();
    let unit = read_into(path, &mut welder, token)?;
    welder.info(&unit)
}

fn rasterize(
    mesh: &Mesh,
    width: u32,
    height: u32,
    camera: MeshCamera,
    appearance: MeshAppearance,
    token: &CancellationToken,
) -> Result<MeshPreview, MeshError> {
    let (min, max) = bounds(&mesh.vertices);
    if token.is_cancelled() {
        return Err(MeshError::Cancelled);
    }
    let dimensions = [max.x - min.x, max.y - min.y, max.z - min.z];
    let (center, radius) = bounding_sphere(&mesh.vertices);
    let rotation = Rotation::new(camera);
    // Admission before allocation. A retained scene cannot create unbounded scratch on
    // each camera gesture. Transform in place instead of keeping two vertex projections.
    let pixels = width as usize * height as usize;
    let scratch = mesh
        .vertices
        .len()
        .checked_mul(12)
        .and_then(|n| n.checked_add(pixels * 8))
        .ok_or(MeshError::TooLarge)?;
    if scratch > RENDER_WORK_MAX_BYTES {
        return Err(MeshError::TooLarge);
    }
    let mut projected = Vec::new();
    projected
        .try_reserve_exact(mesh.vertices.len())
        .map_err(|_| MeshError::TooLarge)?;
    for (index, point) in mesh.vertices.iter().enumerate() {
        if index % 1024 == 0 && token.is_cancelled() {
            return Err(MeshError::Cancelled);
        }
        projected.push(orient_projected(sub(*point, center), rotation));
    }
    let scale = fit_scale(radius, width, height, camera.zoom);
    for (index, point) in projected.iter_mut().enumerate() {
        if index % 1024 == 0 && token.is_cancelled() {
            return Err(MeshError::Cancelled);
        }
        point[0] = point[0] * scale + width as f32 * 0.5;
        point[1] = point[1] * -scale + height as f32 * 0.5;
    }
    let screen = projected;
    let mut rgba = vec![0_u8; width as usize * height as usize * 4];
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.copy_from_slice(&[28, 31, 36, 255]);
    }
    let mut depth = vec![f32::NEG_INFINITY; width as usize * height as usize];
    // La malla retenida ya está acotada: se dibuja completa. El token se consulta durante el
    // trabajo para que cancelar desde la UI responda en pocos milisegundos.
    for (ordinal, triangle) in mesh.triangles.iter().enumerate() {
        if ordinal % 256 == 0 && token.is_cancelled() {
            return Err(MeshError::Cancelled);
        }
        let [a, b, c] = triangle.0;
        let Some((&pa, &pb, &pc)) = screen
            .get(a as usize)
            .zip(screen.get(b as usize))
            .zip(screen.get(c as usize))
            .map(|((a, b), c)| (a, b, c))
        else {
            continue;
        };
        // Normal en los mismos ejes de pantalla: la luz queda fija respecto de quien mira.
        let [nx, ny, nz] = orient_projected(
            cross(
                sub(mesh.vertices[b as usize], mesh.vertices[a as usize]),
                sub(mesh.vertices[c as usize], mesh.vertices[a as usize]),
            ),
            rotation,
        );
        let length = (nx * nx + ny * ny + nz * nz).sqrt();
        let light = if length > 0.0 {
            ((nx * 0.35 + ny * 0.25 + nz * 0.9) / length)
                .abs()
                .clamp(0.15, 1.0)
        } else {
            0.2
        };
        let color = match appearance.color {
            MeshColor::Source if mesh.colors.get(ordinal).copied().flatten().is_some() => {
                let [r, g, b, alpha] = mesh.colors[ordinal].unwrap();
                // Approximate translucency against the preview background; depth remains opaque.
                // Con un mínimo: un filamento transparente (alfa 0) debe verse igual.
                let opacity = (alpha as f32 / 255.0).max(0.35);
                let shade = 0.45 + 0.5 * light;
                // Un filamento negro se perdería contra el fondo oscuro: los colores apagados
                // reciben un brillo propio que sigue la luz y deja ver las caras.
                let glow = (1.0 - r.max(g).max(b) as f32 / 255.0) * 70.0 * light;
                let blend = |c: u8, background: u8| {
                    ((c as f32 * shade + glow) * opacity + background as f32 * (1.0 - opacity))
                        as u8
                };
                [blend(r, 28), blend(g, 31), blend(b, 36), 255]
            }
            MeshColor::Blue | MeshColor::Source => [
                (66.0 + 66.0 * light) as u8,
                (132.0 + 78.0 * light) as u8,
                (174.0 + 64.0 * light) as u8,
                255,
            ],
            MeshColor::White => {
                let shade = (125.0 + 115.0 * light) as u8;
                [shade, shade, shade, 255]
            }
            MeshColor::Warm => [
                (136.0 + 88.0 * light) as u8,
                (101.0 + 80.0 * light) as u8,
                (62.0 + 68.0 * light) as u8,
                255,
            ],
        };
        fill_triangle(
            pa,
            pb,
            pc,
            (color, appearance.surface),
            [width, height],
            (&mut rgba, &mut depth),
            token,
        )?;
    }
    Ok(MeshPreview {
        rgba,
        width,
        height,
        info: MeshInfo {
            triangle_count: mesh.triangles.len(),
            dimensions,
            unit: mesh.unit.clone(),
        },
    })
}

fn fill_triangle(
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
    presentation: ([u8; 4], MeshSurface),
    size: [u32; 2],
    buffers: (&mut [u8], &mut [f32]),
    token: &CancellationToken,
) -> Result<(), MeshError> {
    let (color, surface) = presentation;
    let (rgba, depth) = buffers;
    if token.is_cancelled() {
        return Err(MeshError::Cancelled);
    }
    let [width, height] = size;
    let area = edge(a, b, c[0], c[1]);
    if area.abs() < 0.0001 {
        return Ok(());
    }
    let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as u32;
    let max_x = a[0].max(b[0]).max(c[0]).ceil().min(width as f32 - 1.0) as u32;
    let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as u32;
    let max_y = a[1].max(b[1]).max(c[1]).ceil().min(height as f32 - 1.0) as u32;
    let inverse_area = 1.0 / area;
    // Barycentric coordinates multiplied by triangle heights give distances in pixels.
    // Computing them only for edge modes avoids extra work for the default solid preview.
    let heights = if surface == MeshSurface::Solid {
        [0.0; 3]
    } else {
        let length = |p: [f32; 3], q: [f32; 3]| {
            ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2))
                .sqrt()
                .max(0.0001)
        };
        [
            area.abs() / length(b, c),
            area.abs() / length(c, a),
            area.abs() / length(a, b),
        ]
    };
    let start_x = min_x as f32 + 0.5;
    let mut row_w0 = edge(b, c, start_x, min_y as f32 + 0.5) * inverse_area;
    let mut row_w1 = edge(c, a, start_x, min_y as f32 + 0.5) * inverse_area;
    let step_w0_x = (c[1] - b[1]) * inverse_area;
    let step_w1_x = (a[1] - c[1]) * inverse_area;
    let step_w0_y = -(c[0] - b[0]) * inverse_area;
    let step_w1_y = -(a[0] - c[0]) * inverse_area;
    for y in min_y..=max_y {
        // Un único triángulo puede cubrir todo el canvas. Consultar también durante
        // el relleno, no sólo cada 256 triángulos, acota la retirada cooperativa.
        if y % 16 == 0 && token.is_cancelled() {
            return Err(MeshError::Cancelled);
        }
        let mut w0 = row_w0;
        let mut w1 = row_w1;
        for x in min_x..=max_x {
            let w2 = 1.0 - w0 - w1;
            if w0 >= -0.0001 && w1 >= -0.0001 && w2 >= -0.0001 {
                let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                let index = y as usize * width as usize + x as usize;
                if z > depth[index] {
                    depth[index] = z;
                    let edge_pixel = surface != MeshSurface::Solid
                        && (w0 * heights[0]).min(w1 * heights[1]).min(w2 * heights[2]) <= 0.85;
                    let pixel = match (surface, edge_pixel) {
                        (MeshSurface::Wireframe, false) => [28, 31, 36, 255],
                        (MeshSurface::Wireframe, true) => color,
                        (MeshSurface::Edges, true) => [25, 28, 32, 255],
                        _ => color,
                    };
                    rgba[index * 4..index * 4 + 4].copy_from_slice(&pixel);
                }
            }
            w0 += step_w0_x;
            w1 += step_w1_x;
        }
        row_w0 += step_w0_y;
        row_w1 += step_w1_y;
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn cancelled_triangle_does_not_touch_output_buffers() {
    let token = CancellationToken::new();
    token.cancel();
    let mut rgba = vec![0; 16 * 16 * 4];
    let mut depth = vec![f32::NEG_INFINITY; 16 * 16];
    let result = fill_triangle(
        [0., 0., 0.],
        [15., 0., 0.],
        [0., 15., 0.],
        ([255; 4], MeshSurface::Solid),
        [16, 16],
        (&mut rgba, &mut depth),
        &token,
    );
    assert!(matches!(result, Err(MeshError::Cancelled)));
    assert!(rgba.iter().all(|byte| *byte == 0));
    assert!(depth.iter().all(|value| *value == f32::NEG_INFINITY));
}

#[cfg(test)]
#[test]
fn wireframe_hides_edges_behind_a_nearer_surface() {
    let token = CancellationToken::new();
    let mut rgba = vec![0; 32 * 32 * 4];
    let mut depth = vec![f32::NEG_INFINITY; 32 * 32];
    let far = [[2., 10., 0.], [29., 10., 0.], [15., 28., 0.]];
    let near = [[2., 2., 1.], [29., 2., 1.], [15., 29., 1.]];
    for points in [far, near] {
        fill_triangle(
            points[0],
            points[1],
            points[2],
            ([240; 4], MeshSurface::Wireframe),
            [32, 32],
            (&mut rgba, &mut depth),
            &token,
        )
        .unwrap();
    }
    let pixel = (10 * 32 + 15) * 4;
    assert_eq!(&rgba[pixel..pixel + 4], &[28, 31, 36, 255]);
}

fn edge(a: [f32; 3], b: [f32; 3], x: f32, y: f32) -> f32 {
    (x - a[0]) * (b[1] - a[1]) - (y - a[1]) * (b[0] - a[0])
}

/// Vista isométrica inicial: X a la derecha, Y hacia arriba y Z hacia quien mira. Los tres ejes
/// son perpendiculares y de largo 1 (una rotación pura): si dejaran de serlo, girar la cámara
/// mezclaría altura con profundidad y el modelo se vería aplastado o en espejo.
fn project(point: Vec3) -> [f32; 3] {
    [
        (point.x - point.y) * 0.707_106_77,
        (point.x + point.y) * 0.408_248_3 + point.z * 0.816_496_6,
        (point.z - point.x - point.y) * 0.577_350_26,
    ]
}

fn orient_projected(point: Vec3, rotation: Rotation) -> [f32; 3] {
    let projected = project(point);
    let view = rotation.apply(Vec3 {
        x: projected[0],
        y: projected[1],
        z: projected[2],
    });
    [view.x, view.y, view.z]
}

fn bounds(vertices: &[Vec3]) -> (Vec3, Vec3) {
    let mut min = Vec3 {
        x: f32::INFINITY,
        y: f32::INFINITY,
        z: f32::INFINITY,
    };
    let mut max = Vec3 {
        x: f32::NEG_INFINITY,
        y: f32::NEG_INFINITY,
        z: f32::NEG_INFINITY,
    };
    for point in vertices {
        min.x = min.x.min(point.x);
        min.y = min.y.min(point.y);
        min.z = min.z.min(point.z);
        max.x = max.x.max(point.x);
        max.y = max.y.max(point.y);
        max.z = max.z.max(point.z);
    }
    (min, max)
}

/// Centro de la caja que contiene al modelo y distancia máxima de un vértice a ese centro.
fn bounding_sphere(vertices: &[Vec3]) -> (Vec3, f32) {
    let (min, max) = bounds(vertices);
    let center = Vec3 {
        x: (min.x + max.x) * 0.5,
        y: (min.y + max.y) * 0.5,
        z: (min.z + max.z) * 0.5,
    };
    let radius = vertices
        .iter()
        .map(|point| {
            let offset = sub(*point, center);
            offset.x * offset.x + offset.y * offset.y + offset.z * offset.z
        })
        .fold(0.0_f32, f32::max)
        .sqrt();
    (center, radius)
}

/// Píxeles por unidad para que la esfera del modelo quepa en el lado menor, en cualquier giro.
fn fit_scale(radius: f32, width: u32, height: u32, zoom: f32) -> f32 {
    width.min(height) as f32 * 0.48 / radius.max(0.0001) * zoom.clamp(0.25, 4.0)
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
    }
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn ascii_stl_rasteriza_y_mide() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("tri.stl");
        std::fs::write(&path, b"solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 10 0 0\nvertex 0 20 0\nendloop\nendfacet\nendsolid\n").unwrap();
        let preview = render_file(&path, 128, 96, &CancellationToken::new()).unwrap();
        assert_eq!(preview.info.triangle_count, 1);
        assert_eq!(preview.info.dimensions, [10.0, 20.0, 0.0]);
        assert!(preview
            .rgba
            .chunks_exact(4)
            .any(|pixel| pixel != [28, 31, 36, 255]));
    }

    #[test]
    fn binary_stl_minimo_se_lee() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("tri.stl");
        let mut bytes = vec![0_u8; 84];
        bytes[80..84].copy_from_slice(&1_u32.to_le_bytes());
        let values = [
            0.0_f32, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0,
        ];
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        File::create(&path).unwrap().write_all(&bytes).unwrap();
        assert_eq!(
            render_file(&path, 64, 64, &CancellationToken::new())
                .unwrap()
                .info
                .triangle_count,
            1
        );
    }

    #[test]
    fn xml_3mf_base_se_parsea() {
        let xml = br#"<model unit="millimeter"><resources><object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object></resources></model>"#;
        let mesh = package_3mf::read_xml(xml, &CancellationToken::new())
            .unwrap()
            .mesh;
        assert_eq!(mesh.triangles.len(), 1);
        assert!(mesh.colors.is_empty());
        assert_eq!(mesh.unit, "millimeter");
    }

    #[test]
    fn materiales_base_respetan_default_por_objeto_y_override_por_triangulo() {
        let xml = br##"<model><resources>
          <basematerials id="4"><base name="red" displaycolor="#FF0000"/><base name="green" displaycolor="#00FF0080"></base></basematerials>
          <basematerials id="5"><base name="blue" displaycolor="#0000FFFF"/><base name="bad" displaycolor="#ff00GG"/><base name="short" displaycolor="#123"/></basematerials>
          <object id="1" pid="4" pindex="0"><mesh><vertices>
            <vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/>
          </vertices><triangles><triangle v1="0" v2="1" v3="2"/>
            <triangle v1="0" v2="1" v3="2" p1="1"/>
            <triangle v1="0" v2="1" v3="2" pid="5" p1="0"/>
            <triangle v1="0" v2="1" v3="2" pid="99" p1="0"/>
            <triangle v1="0" v2="1" v3="2" pid="5" p1="1"/><triangle v1="0" v2="1" v3="2" pid="5" p1="2"/>
          </triangles></mesh></object></resources><build><item objectid="1"/><item objectid="1"/></build></model>"##;
        let mesh = package_3mf::read_xml(xml, &CancellationToken::new())
            .unwrap()
            .mesh;
        let expected = [
            Some([255, 0, 0, 255]),
            Some([0, 255, 0, 128]),
            Some([0, 0, 255, 255]),
            None,
            None,
            None,
        ];
        assert_eq!(mesh.colors, expected.repeat(2));
        assert_eq!(mesh.colors.len(), mesh.triangles.len());
    }

    #[test]
    fn raster_con_color_de_archivo_y_respaldo_para_material_no_soportado() {
        let xml = br##"<model><resources><basematerials id="4"><base name="red" displaycolor="#FF0000"/></basematerials>
          <object id="1" pid="4" pindex="0"><mesh><vertices>
            <vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/>
          </vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object></resources></model>"##;
        let mut mesh = package_3mf::read_xml(xml, &CancellationToken::new())
            .unwrap()
            .mesh;
        let token = CancellationToken::new();
        let appearance = MeshAppearance {
            color: MeshColor::Source,
            surface: MeshSurface::Solid,
        };
        let source = rasterize(&mesh, 80, 80, MeshCamera::default(), appearance, &token).unwrap();
        let blue = rasterize(
            &mesh,
            80,
            80,
            MeshCamera::default(),
            MeshAppearance::default(),
            &token,
        )
        .unwrap();
        assert!(source
            .rgba
            .chunks_exact(4)
            .any(|p| p[0] > 60 && p[1] == 0 && p[2] == 0));
        assert_ne!(source.rgba, blue.rgba);
        mesh.colors[0] = Some([255, 0, 0, 128]);
        let translucent =
            rasterize(&mesh, 80, 80, MeshCamera::default(), appearance, &token).unwrap();
        assert!(translucent
            .rgba
            .chunks_exact(4)
            .any(|p| p[0] > 60 && p[1] > 0 && p[2] > 0));
        assert_ne!(translucent.rgba, source.rgba);
        mesh.colors[0] = Some([255, 0, 0, 0]);
        let clear = rasterize(&mesh, 80, 80, MeshCamera::default(), appearance, &token).unwrap();
        assert!(clear.rgba.chunks_exact(4).any(|p| p != [28, 31, 36, 255]));
        mesh.colors.clear();
        let fallback = rasterize(&mesh, 80, 80, MeshCamera::default(), appearance, &token).unwrap();
        assert_eq!(fallback.rgba, blue.rgba);
    }

    #[test]
    fn build_3mf_aplica_transformacion_y_omite_objetos_no_instanciados() {
        let xml = br#"<model unit="inch"><resources>
            <object id="1"><mesh><vertices>
              <vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/>
            </vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>
            <object id="99"><mesh><vertices>
              <vertex x="0" y="0" z="0"/><vertex x="100" y="0" z="0"/><vertex x="0" y="100" z="0"/>
            </vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>
          </resources><build><item objectid="1" transform="2 0 0 0 3 0 0 0 1 10 20 30"/></build></model>"#;
        let mesh = package_3mf::read_xml(xml, &CancellationToken::new())
            .unwrap()
            .mesh;
        let (min, max) = bounds(&mesh.vertices);
        assert_eq!(mesh.unit, "inch");
        assert_eq!(
            mesh.triangles.len(),
            1,
            "el build controla qué se instancia"
        );
        assert_eq!(
            min,
            Vec3 {
                x: 10.0,
                y: 20.0,
                z: 30.0
            }
        );
        assert_eq!(
            max,
            Vec3 {
                x: 12.0,
                y: 23.0,
                z: 30.0
            }
        );
    }

    #[test]
    fn componentes_3mf_componen_transformaciones_anidadas() {
        let xml = br#"<model><resources>
            <object id="1"><mesh><vertices>
              <vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/>
            </vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>
            <object id="2"><components><component objectid="1" transform="1 0 0 0 1 0 0 0 1 5 0 0"/></components></object>
          </resources><build><item objectid="2" transform="1 0 0 0 1 0 0 0 1 10 0 0"/></build></model>"#;
        let mesh = package_3mf::read_xml(xml, &CancellationToken::new())
            .unwrap()
            .mesh;
        let (min, max) = bounds(&mesh.vertices);
        assert_eq!(mesh.triangles.len(), 1);
        assert_eq!(min.x, 15.0);
        assert_eq!(max.x, 16.0);
    }

    #[test]
    fn ciclo_de_componentes_3mf_se_rechaza_sin_recursion_infinita() {
        let xml = br#"<model><resources>
            <object id="1"><components><component objectid="2"/></components></object>
            <object id="2"><components><component objectid="1"/></components></object>
          </resources><build><item objectid="1"/></build></model>"#;
        assert_eq!(
            package_3mf::read_xml(xml, &CancellationToken::new()).unwrap_err(),
            MeshError::Invalid
        );
    }

    #[test]
    fn indices_fuera_del_objeto_3mf_se_rechazan() {
        let xml = br#"<model><resources><object id="1"><mesh><vertices>
            <vertex x="0" y="0" z="0"/>
          </vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles>
          </mesh></object></resources><build><item objectid="1"/></build></model>"#;
        assert_eq!(
            package_3mf::read_xml(xml, &CancellationToken::new()).unwrap_err(),
            MeshError::Invalid
        );
    }

    #[test]
    fn parseo_3mf_cancelado_no_produce_malla_parcial() {
        let token = CancellationToken::new();
        token.cancel();
        assert_eq!(
            package_3mf::read_xml(b"<model/>", &token).unwrap_err(),
            MeshError::Cancelled
        );
    }

    #[test]
    fn archivo_3mf_zip_ejercita_el_flujo_publico_completo() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("pieza.3mf");
        let xml = br#"<model unit="centimeter"><resources><object id="7"><mesh><vertices>
            <vertex x="0" y="0" z="0"/><vertex x="4" y="0" z="0"/><vertex x="0" y="2" z="1"/>
          </vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>
          </resources><build><item objectid="7"/></build></model>"#;
        {
            let file = File::create(&path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("3D/3dmodel.model", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(xml).unwrap();
            zip.finish().unwrap();
        }
        let info = inspect_file(&path, &CancellationToken::new()).unwrap();
        assert_eq!(info.triangle_count, 1);
        assert_eq!(info.dimensions, [4.0, 2.0, 1.0]);
        assert_eq!(info.unit, "centimeter");
        let preview = render_file(&path, 96, 96, &CancellationToken::new()).unwrap();
        assert_eq!((preview.width, preview.height), (96, 96));
    }

    #[test]
    fn geometria_3mf_tiene_prioridad_sobre_miniatura() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("pieza.3mf");
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            32,
            16,
            image::Rgba([10, 120, 220, 255]),
        ))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        let file = File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("3D/3dmodel.model", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"<model><resources><object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="4" y="0" z="0"/><vertex x="0" y="2" z="1"/></vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object></resources><build><item objectid="1"/></build></model>"#).unwrap();
        zip.start_file(
            "Metadata/thumbnail.png",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(png.get_ref()).unwrap();
        zip.finish().unwrap();
        let preview = render_file(&path, 160, 120, &CancellationToken::new()).unwrap();
        assert_eq!((preview.width, preview.height), (160, 120));
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert_eq!(
            render_file(&path, 160, 120, &cancelled).unwrap_err(),
            MeshError::Cancelled
        );
    }

    #[test]
    fn componente_externo_no_se_confunde_con_id_local() {
        let xml = br#"<model xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06"><resources>
        <object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>
        <object id="2"><components><component p:path="/3D/Objects/otro.model" objectid="1"/></components></object>
        </resources><build><item objectid="2"/></build></model>"#;
        assert_eq!(
            package_3mf::read_xml(xml, &CancellationToken::new()).unwrap_err(),
            MeshError::Invalid
        );
    }

    #[test]
    fn thumbnail_incrustado_permite_preview_de_3mf_de_produccion() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("slicer.3mf");
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            320,
            200,
            image::Rgba([10, 120, 220, 255]),
        ))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        {
            let file = File::create(&path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("3D/3dmodel.model", zip::write::SimpleFileOptions::default())
                .unwrap();
            // Un modelo raíz con partes externas no soportadas por el parser geométrico base.
            zip.write_all(br#"<model><resources><object id="1"><components><component p:path="/3D/Objects/a.model" objectid="2"/></components></object></resources><build><item objectid="1"/></build></model>"#).unwrap();
            zip.start_file(
                "Auxiliaries/.thumbnails/thumbnail_3mf.png",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(png.get_ref()).unwrap();
            zip.finish().unwrap();
        }

        let preview = render_file(&path, 160, 120, &CancellationToken::new()).unwrap();
        assert_eq!((preview.width, preview.height), (160, 100));
        assert_eq!(preview.rgba.len(), 160 * 100 * 4);
    }

    #[test]
    fn la_camara_cambia_el_raster_sin_volver_a_leer_el_archivo() {
        let mesh = Mesh {
            vertices: vec![
                Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                Vec3 {
                    x: 4.0,
                    y: 0.0,
                    z: 0.0,
                },
                Vec3 {
                    x: 0.0,
                    y: 1.0,
                    z: 3.0,
                },
            ],
            triangles: vec![Triangle([0, 1, 2])],
            colors: Vec::new(),
            unit: "millimeter".into(),
        };
        let scene = MeshScene {
            info: MeshInfo {
                triangle_count: 1,
                dimensions: [4.0, 1.0, 3.0],
                unit: "millimeter".into(),
            },
            mesh,
        };
        let plain = render_scene(
            &scene,
            128,
            128,
            MeshCamera::default(),
            &CancellationToken::new(),
        )
        .unwrap();
        let white = render_scene_with_appearance(
            &scene,
            128,
            128,
            MeshCamera::default(),
            MeshAppearance {
                color: MeshColor::White,
                surface: MeshSurface::Solid,
            },
            &CancellationToken::new(),
        )
        .unwrap();
        let wire = render_scene_with_appearance(
            &scene,
            128,
            128,
            MeshCamera::default(),
            MeshAppearance {
                color: MeshColor::Blue,
                surface: MeshSurface::Wireframe,
            },
            &CancellationToken::new(),
        )
        .unwrap();
        assert_ne!(plain.rgba, white.rgba);
        assert_ne!(plain.rgba, wire.rgba);
        assert_eq!(plain.info, white.info);
        assert_eq!(plain.info, wire.info);
        let mut camera = MeshCamera::default();
        camera.orbit(38.0, 16.0);
        let rotated = render_scene(&scene, 128, 128, camera, &CancellationToken::new()).unwrap();
        assert_ne!(plain.rgba, rotated.rgba);
    }

    fn view_of(point: Vec3, camera: MeshCamera) -> [f32; 3] {
        orient_projected(point, Rotation::new(camera))
    }

    #[test]
    fn la_vista_es_rigida_y_no_aplasta_el_modelo() {
        // Una vista ortográfica solo gira: conserva las distancias. Si los ejes de pantalla y de
        // profundidad no son perpendiculares, el modelo se achata al inclinarlo.
        let points = [
            Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            Vec3 {
                x: 0.4,
                y: -0.7,
                z: 1.2,
            },
        ];
        let mut camera = MeshCamera::default();
        for step in 0..12 {
            for point in points {
                let expected = (point.x * point.x + point.y * point.y + point.z * point.z).sqrt();
                let view = view_of(point, camera);
                let actual = view.iter().map(|v| v * v).sum::<f32>().sqrt();
                assert!(
                    (actual - expected).abs() < 0.0001,
                    "paso {step}: {actual} en vez de {expected}"
                );
            }
            camera.orbit(11.0, 17.0);
        }
    }

    #[test]
    fn la_vista_inicial_mira_desde_arriba_y_no_refleja_el_modelo() {
        let x = view_of(
            Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            MeshCamera::default(),
        );
        let y = view_of(
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            MeshCamera::default(),
        );
        let z = view_of(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            MeshCamera::default(),
        );
        // Mayor profundidad = más cerca: la cara de arriba queda hacia quien mira.
        assert!(z[1] > 0.0 && z[2] > 0.0);
        // Determinante +1: rotación pura, sin espejo.
        let determinant = x[0] * (y[1] * z[2] - y[2] * z[1]) - y[0] * (x[1] * z[2] - x[2] * z[1])
            + z[0] * (x[1] * y[2] - x[2] * y[1]);
        assert!((determinant - 1.0).abs() < 0.0001, "{determinant}");
    }

    #[test]
    fn el_arrastre_mueve_la_cara_visible_en_la_direccion_del_mouse() {
        let mut tilted = MeshCamera::default();
        tilted.orbit(38.0, 24.0);
        for start in [MeshCamera::default(), tilted] {
            // Punto del modelo que está justo al frente (hacia quien mira), en el centro.
            let front = [
                Vec3 {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
                Vec3 {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
                Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 1.0,
                },
            ]
            .map(|axis| view_of(axis, start)[2]);
            let front = Vec3 {
                x: front[0],
                y: front[1],
                z: front[2],
            };
            let before = view_of(front, start);
            assert!((before[2] - 1.0).abs() < 0.0001);

            let mut right = start;
            right.orbit(13.0, 0.0);
            let after = view_of(front, right);
            assert!(after[0] > 0.1 && after[1].abs() < 0.03, "{after:?}");

            // El eje Y de la vista crece hacia arriba: arrastrar hacia abajo lo baja.
            let mut down = start;
            down.orbit(0.0, 13.0);
            let after = view_of(front, down);
            assert!(after[1] < -0.2 && after[0].abs() < 0.0001, "{after:?}");
        }
    }

    #[test]
    fn el_giro_de_mesa_mantiene_el_modelo_derecho_y_no_lo_da_vuelta() {
        let up = Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        };
        let mut camera = MeshCamera::default();
        for step in 0..200 {
            camera.orbit(37.0, if step % 40 < 20 { 13.0 } else { -13.0 });
            let view = view_of(up, camera);
            assert!(
                view[0].abs() < 0.0001,
                "ladeado en el paso {step}: {view:?}"
            );
            assert!(view[1] > -0.0001, "de cabeza en el paso {step}: {view:?}");
        }
        // Los topes son justo arriba y justo abajo: también se puede revisar la base.
        camera.orbit(0.0, 500.0);
        assert!((view_of(up, camera)[2] - 1.0).abs() < 0.0001);
        camera.orbit(0.0, -500.0);
        assert!((view_of(up, camera)[2] + 1.0).abs() < 0.0001);

        // Una vuelta completa vuelve al mismo lugar.
        let mut around = MeshCamera::default();
        for _ in 0..8 {
            around.orbit(45.0, 0.0);
        }
        assert_eq!(around, MeshCamera::default());
    }

    #[test]
    fn el_tamano_en_pantalla_no_cambia_al_girar() {
        // Encajar el contorno en cada cuadro hacía que el modelo «respirara» al girar. La escala
        // sale de la esfera que lo contiene, igual para toda orientación, y nada se sale.
        let corners = (0..8).map(|i| Vec3 {
            x: if i & 1 == 0 { 0.0 } else { 10.0 },
            y: if i & 2 == 0 { 0.0 } else { 4.0 },
            z: if i & 4 == 0 { 0.0 } else { 1.0 },
        });
        let vertices: Vec<Vec3> = corners.collect();
        let (center, radius) = bounding_sphere(&vertices);
        let scale = fit_scale(radius, 800, 600, 1.0);
        let mut camera = MeshCamera::default();
        for _ in 0..24 {
            for &corner in &vertices {
                let view = view_of(sub(corner, center), camera);
                assert!(view[0].abs() * scale <= 400.0 && view[1].abs() * scale <= 300.0);
            }
            camera.orbit(15.0, 7.0);
        }
        assert!(radius * scale > 250.0, "aprovecha el panel");
    }

    #[test]
    fn incremental_raster_matches_reference_pixel_coverage_and_depth() {
        let triangles = [
            ([8.0, 9.0, 0.2], [91.0, 16.0, 0.8], [30.0, 88.0, 0.4]),
            ([10.25, 70.5, 0.7], [80.0, 61.0, 0.1], [74.0, 11.0, 0.6]),
            ([-4.0, 18.0, 0.3], [45.0, -7.0, 0.6], [98.0, 80.0, 0.5]),
        ];
        let color = [66, 132, 174, 255];
        let mut expected_rgba = vec![0; 96 * 96 * 4];
        let mut expected_depth = vec![f32::NEG_INFINITY; 96 * 96];
        let mut actual_rgba = expected_rgba.clone();
        let mut actual_depth = expected_depth.clone();
        let token = CancellationToken::new();

        for (a, b, c) in triangles {
            fill_triangle_reference(
                a,
                b,
                c,
                color,
                [96, 96],
                (&mut expected_rgba, &mut expected_depth),
            );
            fill_triangle(
                a,
                b,
                c,
                (color, MeshSurface::Solid),
                [96, 96],
                (&mut actual_rgba, &mut actual_depth),
                &token,
            )
            .unwrap();
        }

        assert_eq!(actual_rgba, expected_rgba);
        for (actual, expected) in actual_depth.iter().zip(expected_depth) {
            assert!(actual == &expected || (actual - expected).abs() < 0.00001);
        }
    }

    fn fill_triangle_reference(
        a: [f32; 3],
        b: [f32; 3],
        c: [f32; 3],
        color: [u8; 4],
        size: [u32; 2],
        buffers: (&mut [u8], &mut [f32]),
    ) {
        let (rgba, depth) = buffers;
        let [width, height] = size;
        let area = edge(a, b, c[0], c[1]);
        if area.abs() < 0.0001 {
            return;
        }
        let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as u32;
        let max_x = a[0].max(b[0]).max(c[0]).ceil().min(width as f32 - 1.0) as u32;
        let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as u32;
        let max_y = a[1].max(b[1]).max(c[1]).ceil().min(height as f32 - 1.0) as u32;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let w0 = edge(b, c, x as f32 + 0.5, y as f32 + 0.5) / area;
                let w1 = edge(c, a, x as f32 + 0.5, y as f32 + 0.5) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 >= -0.0001 && w1 >= -0.0001 && w2 >= -0.0001 {
                    let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                    let index = y as usize * width as usize + x as usize;
                    if z > depth[index] {
                        depth[index] = z;
                        rgba[index * 4..index * 4 + 4].copy_from_slice(&color);
                    }
                }
            }
        }
    }
}
