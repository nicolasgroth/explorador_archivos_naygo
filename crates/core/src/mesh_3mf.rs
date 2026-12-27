// Naygo — lectura de modelos 3MF: geometría, piezas externas y colores.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Colores que reconoce, de mayor a menor prioridad:
//!
//! 1. Triángulos pintados en Bambu Studio u OrcaSlicer (`paint_color`).
//! 2. Los del estándar 3MF: materiales básicos y grupos de colores, por triángulo u objeto.
//! 3. El filamento asignado a cada pieza en Bambu Studio u OrcaSlicer.
//!
//! Las texturas no se leen. Un triángulo sin color conocido queda en `None`.

use super::{weld::Welder, MeshError, Triangle, Vec3, MESH_MAX_TRIANGLES};
use crate::CancellationToken;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek};
use std::path::Path;

/// XML sin comprimir que se acepta leer, sumando todas las piezas del paquete.
const MODEL_MAX_BYTES: u64 = 192 * 1024 * 1024;
/// Archivos de configuración del laminador.
const SETTINGS_MAX_BYTES: u64 = 8 * 1024 * 1024;
/// Una sola etiqueta, comentario o texto del XML: el lector lo retiene completo.
const EVENT_MAX_BYTES: usize = 4 * 1024 * 1024;
/// Un atributo que se copia (ruta, color, número); los del estándar son mucho más cortos.
const ATTRIBUTE_MAX_BYTES: usize = 1024;
/// Unidades que define el estándar.
const UNITS: [&str; 6] = [
    "micron",
    "millimeter",
    "centimeter",
    "inch",
    "foot",
    "meter",
];
/// Texto de pintura retenido; lo que lo exceda se dibuja con el color de la pieza.
const PAINT_MAX_BYTES: usize = 24 * 1024 * 1024;
/// Triángulos que se recorren al armar el modelo: una pieza puede repetirse muchas veces.
const INSTANCED_MAX_TRIANGLES: usize = 8_000_000;
/// Lo que descuenta de ese total colocar un objeto, aunque esté vacío.
const VISIT_COST: usize = 16;
/// Divisiones sucesivas de un triángulo pintado. OrcaSlicer divide hasta trozos de 0,05 mm: una
/// cara de 250 mm necesita 13.
const PAINT_MAX_DEPTH: usize = 20;
/// Trozos de un solo triángulo pintado.
const PAINT_MAX_PIECES: usize = 200_000;
/// Vértices de todo el paquete.
const MAX_VERTICES: usize = 2 * MESH_MAX_TRIANGLES;
/// Objetos, colores, componentes y colocaciones de todo el paquete. Sin este tope, un archivo de
/// pocos KB comprimidos podría declarar millones y agotar la memoria: el panel de Propiedades mide
/// el modelo dentro de Naygo, no en el lector aislado.
const MAX_NODES: usize = 200_000;
/// Objetos anidados uno dentro de otro.
const MAX_NESTING: usize = 32;
const ROOT: &str = "3d/3dmodel.model";

type Color = Option<[u8; 4]>;

#[derive(Clone, Copy, Debug)]
struct Transform([[f32; 4]; 4]);

impl Transform {
    const IDENTITY: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    fn apply(self, point: Vec3) -> Vec3 {
        let row = |row: [f32; 4]| row[0] * point.x + row[1] * point.y + row[2] * point.z + row[3];
        Vec3 {
            x: row(self.0[0]),
            y: row(self.0[1]),
            z: row(self.0[2]),
        }
    }

    fn then(self, child: Self) -> Self {
        let mut out = [[0.0; 4]; 4];
        for (row, values) in out.iter_mut().enumerate() {
            for (column, value) in values.iter_mut().enumerate() {
                *value = (0..4)
                    .map(|inner| self.0[row][inner] * child.0[inner][column])
                    .sum();
            }
        }
        Self(out)
    }
}

/// Referencia a un objeto, quizás de otro archivo del paquete (extensión de producción).
#[derive(Clone, Debug)]
struct Reference {
    path: Option<String>,
    id: u32,
    transform: Transform,
}

#[derive(Debug, Default)]
struct Object {
    vertices: Vec<Vec3>,
    triangles: Vec<Triangle>,
    /// Vacío, o un color por triángulo.
    colors: Vec<Color>,
    default_property: Option<(u32, u32)>,
    /// Pintura por número de triángulo, en orden.
    paint: Vec<(u32, Box<[u8]>)>,
    components: Vec<Reference>,
}

#[derive(Debug, Default)]
struct Document {
    objects: HashMap<u32, Object>,
    build: Vec<Reference>,
    unit: Option<String>,
}

/// Lo que Bambu Studio y OrcaSlicer guardan aparte de la geometría.
#[derive(Debug, Default)]
struct Settings {
    filaments: Vec<Color>,
    /// Filamento por objeto del plato (desde 1).
    objects: HashMap<u32, usize>,
    /// Por (objeto del plato, pieza).
    parts: HashMap<(u32, u32), Part>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Part {
    filament: usize,
    /// Modificadores, vacíos y bloqueadores de soporte: el laminador no los imprime.
    hidden: bool,
}

impl Settings {
    fn color(&self, filament: usize) -> Color {
        *self.filaments.get(filament.checked_sub(1)?)?
    }
}

/// Cuotas compartidas por todos los archivos del paquete.
#[derive(Default)]
struct Usage {
    triangles: usize,
    vertices: usize,
    nodes: usize,
    paint: usize,
    /// Solo se mide: la pintura no se retiene.
    skip_paint: bool,
}

impl Usage {
    fn node(&mut self) -> Result<(), MeshError> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(MeshError::TooLarge);
        }
        Ok(())
    }
}

/// Entrega como máximo `left` bytes antes de fallar. Se repone con cada evento del XML.
struct EventLimit<R> {
    inner: R,
    left: usize,
}

impl<R: BufRead> Read for EventLimit<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let mut available = self.fill_buf()?;
        let count = available.read(out)?;
        self.consume(count);
        Ok(count)
    }
}

impl<R: BufRead> BufRead for EventLimit<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.left == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let available = self.inner.fill_buf()?;
        Ok(&available[..available.len().min(self.left)])
    }

    fn consume(&mut self, count: usize) {
        self.left -= count;
        self.inner.consume(count);
    }
}

struct Package {
    documents: HashMap<String, Document>,
    settings: Settings,
}

/// Lee el paquete y entrega sus triángulos ya colocados. Devuelve la unidad declarada.
pub(super) fn read(
    path: &Path,
    welder: &mut Welder,
    token: &CancellationToken,
) -> Result<String, MeshError> {
    let file = File::open(path).map_err(|_| MeshError::Unreadable)?;
    read_package(file, MODEL_MAX_BYTES, welder, token)
}

fn read_package<R: Read + Seek>(
    reader: R,
    max_bytes: u64,
    welder: &mut Welder,
    token: &CancellationToken,
) -> Result<String, MeshError> {
    let mut zip = zip::ZipArchive::new(reader).map_err(|_| MeshError::Invalid)?;
    let names: HashMap<String, usize> = (0..zip.len())
        .filter_map(|index| Some((normalized(zip.name_for_index(index)?), index)))
        .collect();
    let mut usage = Usage {
        skip_paint: welder.is_measuring(),
        ..Usage::default()
    };
    let mut remaining = max_bytes;
    let mut load = |name: &str, zip: &mut zip::ZipArchive<R>| {
        let index = *names.get(name).ok_or(MeshError::Invalid)?;
        let entry = zip.by_index(index).map_err(|_| MeshError::Invalid)?;
        // El tamaño declarado permite rechazar antes de gastar tiempo; `take` cubre si miente.
        remaining = remaining
            .checked_sub(entry.size())
            .ok_or(MeshError::TooLarge)?;
        let limit = entry.size();
        parse_document(
            BufReader::with_capacity(64 * 1024, entry.take(limit)),
            &mut usage,
            token,
        )
    };
    let root = load(ROOT, &mut zip)?;
    let mut external: Vec<String> = root
        .objects
        .values()
        .flat_map(|object| &object.components)
        .chain(&root.build)
        .filter_map(|reference| reference.path.clone())
        .collect();
    external.sort_unstable();
    external.dedup();
    let mut documents = HashMap::from([(ROOT.to_string(), root)]);
    // Rechazar por tamaño sumado antes de leer la primera pieza.
    let total = external
        .iter()
        .filter_map(|name| {
            zip.by_index(*names.get(name)?)
                .ok()
                .map(|entry| entry.size())
        })
        .try_fold(0_u64, u64::checked_add);
    if total.is_none_or(|total| total > max_bytes) {
        return Err(MeshError::TooLarge);
    }
    for name in external {
        if name != ROOT {
            let document = load(&name, &mut zip)?;
            documents.insert(name, document);
        }
    }
    let mut text = |name: &str| -> Option<Vec<u8>> {
        let entry = zip.by_index(*names.get(name)?).ok()?;
        let mut bytes = Vec::new();
        entry
            .take(SETTINGS_MAX_BYTES)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    };
    // Al medir no hacen falta los colores, pero sí saber qué piezas no se imprimen.
    let project = (!welder.is_measuring())
        .then(|| text("metadata/project_settings.config"))
        .flatten();
    let settings = parse_settings(
        project.as_deref(),
        text("metadata/model_settings.config").as_deref(),
    );
    Package {
        documents,
        settings,
    }
    .flatten(welder, token)
}

/// Nombre de una entrada o referencia del paquete, comparable entre sí.
fn normalized(name: &str) -> String {
    name.replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase()
}

fn parse_document(
    input: impl BufRead,
    usage: &mut Usage,
    token: &CancellationToken,
) -> Result<Document, MeshError> {
    let mut reader = Reader::from_reader(EventLimit {
        inner: input,
        left: EVENT_MAX_BYTES,
    });
    let mut buffer = Vec::new();
    let mut document = Document::default();
    // El estándar exige definir cada recurso antes de usarlo: los colores ya están resueltos
    // cuando llega el triángulo que los nombra.
    let mut materials: HashMap<u32, Vec<Color>> = HashMap::new();
    let mut group: Option<u32> = None;
    let mut current: Option<(u32, Object)> = None;
    for events in 0_usize.. {
        if events.is_multiple_of(4096) && token.is_cancelled() {
            return Err(MeshError::Cancelled);
        }
        buffer.clear();
        reader.get_mut().left = EVENT_MAX_BYTES;
        let event = reader
            .read_event_into(&mut buffer)
            .map_err(|_| MeshError::Invalid)?;
        let (event, empty) = match &event {
            Event::Start(event) => (event, false),
            Event::Empty(event) => (event, true),
            Event::End(event) => {
                match event.local_name().as_ref() {
                    b"object" => finish_object(&mut current, &mut document)?,
                    b"basematerials" | b"colorgroup" => group = None,
                    _ => {}
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        match event.local_name().as_ref() {
            b"model" => {
                document.unit =
                    attribute(event, b"unit").filter(|unit| UNITS.contains(&unit.as_str()));
            }
            b"basematerials" | b"colorgroup" => {
                usage.node()?;
                let id = required(event, b"id")?;
                if materials.insert(id, Vec::new()).is_some() {
                    return Err(MeshError::Invalid);
                }
                group = (!empty).then_some(id);
            }
            name @ (b"base" | b"color") => {
                if let Some(colors) = group.and_then(|id| materials.get_mut(&id)) {
                    usage.node()?;
                    let key: &[u8] = if name == b"base" {
                        b"displaycolor"
                    } else {
                        b"color"
                    };
                    colors.push(attribute(event, key).and_then(|value| parse_color(&value)));
                }
            }
            b"object" => {
                usage.node()?;
                let id = required(event, b"id")?;
                if current.is_some() || document.objects.contains_key(&id) {
                    return Err(MeshError::Invalid);
                }
                current = Some((
                    id,
                    Object {
                        default_property: optional(event, b"pid").zip(optional(event, b"pindex")),
                        ..Object::default()
                    },
                ));
                if empty {
                    finish_object(&mut current, &mut document)?;
                }
            }
            b"vertex" => {
                let (_, object) = current.as_mut().ok_or(MeshError::Invalid)?;
                usage.vertices += 1;
                if usage.vertices > MAX_VERTICES {
                    return Err(MeshError::TooLarge);
                }
                object.vertices.push(parse_vertex(event)?);
            }
            b"triangle" => {
                let (_, object) = current.as_mut().ok_or(MeshError::Invalid)?;
                usage.triangles += 1;
                if usage.triangles > MESH_MAX_TRIANGLES {
                    return Err(MeshError::TooManyTriangles);
                }
                parse_triangle(event, object, &materials, usage)?;
            }
            b"component" => {
                usage.node()?;
                let (_, object) = current.as_mut().ok_or(MeshError::Invalid)?;
                object.components.push(parse_reference(event)?);
            }
            b"item" => {
                usage.node()?;
                document.build.push(parse_reference(event)?);
            }
            _ => {}
        }
    }
    Ok(document)
}

fn finish_object(
    current: &mut Option<(u32, Object)>,
    document: &mut Document,
) -> Result<(), MeshError> {
    let (id, object) = current.take().ok_or(MeshError::Invalid)?;
    let vertices = object.vertices.len();
    if object
        .triangles
        .iter()
        .any(|triangle| triangle.0.iter().any(|index| *index as usize >= vertices))
    {
        return Err(MeshError::Invalid);
    }
    document.objects.insert(id, object);
    Ok(())
}

/// Un solo recorrido por los atributos, sin reservar memoria: hay uno por vértice del modelo.
fn parse_vertex(event: &BytesStart<'_>) -> Result<Vec3, MeshError> {
    let mut values = [None; 3];
    for attribute in event.attributes().with_checks(false).flatten() {
        let slot = match attribute.key.as_ref() {
            b"x" => 0,
            b"y" => 1,
            b"z" => 2,
            _ => continue,
        };
        values[slot] = parse::<f32>(&attribute.value).filter(|value| value.is_finite());
    }
    let [Some(x), Some(y), Some(z)] = values else {
        return Err(MeshError::Invalid);
    };
    Ok(Vec3 { x, y, z })
}

fn parse_triangle(
    event: &BytesStart<'_>,
    object: &mut Object,
    materials: &HashMap<u32, Vec<Color>>,
    usage: &mut Usage,
) -> Result<(), MeshError> {
    let mut corners = [None; 3];
    let mut pid = None;
    let mut indices = [None; 3];
    for attribute in event.attributes().with_checks(false).flatten() {
        let value = || parse::<u32>(&attribute.value);
        match attribute.key.as_ref() {
            b"v1" => corners[0] = value(),
            b"v2" => corners[1] = value(),
            b"v3" => corners[2] = value(),
            b"pid" => pid = value(),
            b"p1" => indices[0] = value(),
            b"p2" => indices[1] = value(),
            b"p3" => indices[2] = value(),
            b"paint_color" if !usage.skip_paint && !attribute.value.is_empty() => {
                usage.paint += attribute.value.len();
                if usage.paint <= PAINT_MAX_BYTES {
                    object
                        .paint
                        .push((object.triangles.len() as u32, attribute.value[..].into()));
                }
            }
            _ => {}
        }
    }
    let [Some(a), Some(b), Some(c)] = corners else {
        return Err(MeshError::Invalid);
    };
    let color = match (pid.or(object.default_property.map(|p| p.0)), indices[0]) {
        (Some(pid), Some(first)) => {
            let at = |index: u32| -> Color { *materials.get(&pid)?.get(index as usize)? };
            let corners = [
                at(first),
                at(indices[1].unwrap_or(first)),
                at(indices[2].unwrap_or(first)),
            ];
            average(corners)
        }
        _ => object
            .default_property
            .and_then(|(pid, index)| *materials.get(&pid)?.get(index as usize)?),
    };
    if color.is_some() && object.colors.is_empty() {
        object.colors.resize(object.triangles.len(), None);
    }
    if color.is_some() || !object.colors.is_empty() {
        object.colors.push(color);
    }
    object.triangles.push(Triangle([a, b, c]));
    Ok(())
}

/// El visor pinta cada triángulo de un color: un degradado entre vértices queda en su promedio.
fn average(corners: [Color; 3]) -> Color {
    let [Some(a), Some(b), Some(c)] = corners else {
        return corners[0];
    };
    Some(std::array::from_fn(|channel| {
        ((u16::from(a[channel]) + u16::from(b[channel]) + u16::from(c[channel])) / 3) as u8
    }))
}

fn parse_reference(event: &BytesStart<'_>) -> Result<Reference, MeshError> {
    // `path` lleva prefijo de la extensión de producción (`p:path`).
    let path = event
        .attributes()
        .with_checks(false)
        .flatten()
        .find(|attribute| attribute.key.local_name().as_ref() == b"path")
        .map(|attribute| {
            if attribute.value.len() > ATTRIBUTE_MAX_BYTES {
                return Err(MeshError::Invalid);
            }
            let raw = String::from_utf8_lossy(&attribute.value);
            quick_xml::escape::unescape(&raw)
                .map(|name| normalized(&name))
                .map_err(|_| MeshError::Invalid)
        })
        .transpose()?;
    Ok(Reference {
        path,
        id: required(event, b"objectid")?,
        transform: parse_transform(event)?,
    })
}

fn parse_transform(event: &BytesStart<'_>) -> Result<Transform, MeshError> {
    let Some(raw) = event
        .attributes()
        .with_checks(false)
        .flatten()
        .find(|attribute| attribute.key.as_ref() == b"transform")
    else {
        return Ok(Transform::IDENTITY);
    };
    let raw = std::str::from_utf8(&raw.value).map_err(|_| MeshError::Invalid)?;
    let mut numbers = raw.split_whitespace();
    let mut values = [0.0_f32; 12];
    for value in &mut values {
        *value = numbers
            .next()
            .and_then(|number| number.parse().ok())
            .filter(|number: &f32| number.is_finite())
            .ok_or(MeshError::Invalid)?;
    }
    if numbers.next().is_some() {
        return Err(MeshError::Invalid);
    }
    // 3MF serializa una matriz afín de 3x4 por filas de vectores; se transpone a la
    // convención columna usada internamente para que parent * child componga naturalmente.
    Ok(Transform([
        [values[0], values[3], values[6], values[9]],
        [values[1], values[4], values[7], values[10]],
        [values[2], values[5], values[8], values[11]],
        [0.0, 0.0, 0.0, 1.0],
    ]))
}

// Los atributos del estándar no llevan prefijo: uno con prefijo de otro fabricante no los reemplaza.
fn attribute(event: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    event
        .attributes()
        .with_checks(false)
        .flatten()
        .find(|attribute| attribute.key.as_ref() == key)
        .filter(|attribute| attribute.value.len() <= ATTRIBUTE_MAX_BYTES)
        .map(|attribute| String::from_utf8_lossy(&attribute.value).into_owned())
}

fn optional(event: &BytesStart<'_>, key: &[u8]) -> Option<u32> {
    attribute(event, key).and_then(|value| value.parse().ok())
}

fn required(event: &BytesStart<'_>, key: &[u8]) -> Result<u32, MeshError> {
    optional(event, key).ok_or(MeshError::Invalid)
}

fn parse<T: std::str::FromStr>(value: &[u8]) -> Option<T> {
    std::str::from_utf8(value).ok()?.trim().parse().ok()
}

/// `#RRGGBB` o `#RRGGBBAA`.
fn parse_color(value: &str) -> Color {
    let digits = value.strip_prefix('#')?;
    if !matches!(digits.len(), 6 | 8) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some([
        channel(0)?,
        channel(2)?,
        channel(4)?,
        if digits.len() == 8 { channel(6)? } else { 255 },
    ])
}

/// Lo único que interesa del proyecto; el resto del JSON se descarta sin guardarlo.
#[derive(serde::Deserialize)]
struct ProjectSettings {
    #[serde(default)]
    filament_colour: Vec<Option<String>>,
}

/// Filamentos y piezas del proyecto. Son opcionales: si faltan o no se entienden, el modelo se
/// muestra sin esos colores.
fn parse_settings(project: Option<&[u8]>, model: Option<&[u8]>) -> Settings {
    let mut settings = Settings::default();
    if let Some(project) =
        project.and_then(|bytes| serde_json::from_slice::<ProjectSettings>(bytes).ok())
    {
        settings.filaments = project
            .filament_colour
            .iter()
            .map(|value| value.as_deref().and_then(parse_color))
            .collect();
    }
    let Some(model) = model else {
        return settings;
    };
    let mut reader = Reader::from_reader(model);
    let mut object = None;
    let mut part = None;
    loop {
        if settings.parts.len() + settings.objects.len() >= MAX_NODES {
            return settings;
        }
        match reader.read_event() {
            Ok(Event::Start(event) | Event::Empty(event)) => match event.local_name().as_ref() {
                b"object" => {
                    object = optional(&event, b"id");
                    part = None;
                }
                b"part" => {
                    part = object.zip(optional(&event, b"id"));
                    if let Some(key) = part {
                        settings.parts.entry(key).or_default().hidden =
                            attribute(&event, b"subtype").is_some_and(|kind| kind != "normal_part");
                    }
                }
                b"metadata" if attribute(&event, b"key").as_deref() == Some("extruder") => {
                    let filament = optional(&event, b"value").unwrap_or(0) as usize;
                    match (object, part) {
                        (_, Some(key)) => {
                            settings.parts.entry(key).or_default().filament = filament
                        }
                        (Some(id), None) => {
                            settings.objects.insert(id, filament);
                        }
                        _ => {}
                    }
                }
                _ => {}
            },
            Ok(Event::End(event)) => match event.local_name().as_ref() {
                b"object" => (object, part) = (None, None),
                b"part" => part = None,
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => return settings,
            _ => {}
        }
    }
}

/// Dónde va un objeto y con qué color, si no trae uno propio.
#[derive(Clone, Copy)]
struct Placement {
    transform: Transform,
    /// Objeto del plato del que cuelga: sus piezas se buscan bajo este número.
    plate_object: u32,
    color: Color,
}

impl Package {
    fn flatten(&self, welder: &mut Welder, token: &CancellationToken) -> Result<String, MeshError> {
        let root = &self.documents[ROOT];
        let implicit: Vec<Reference>;
        let items = if root.build.is_empty() {
            let used: HashSet<u32> = root
                .objects
                .values()
                .flat_map(|object| &object.components)
                .filter(|component| component.path.is_none())
                .map(|component| component.id)
                .collect();
            implicit = root
                .objects
                .keys()
                .filter(|id| !used.contains(id))
                .map(|id| Reference {
                    path: None,
                    id: *id,
                    transform: Transform::IDENTITY,
                })
                .collect();
            &implicit
        } else {
            &root.build
        };
        let mut visited = Vec::new();
        let mut budget = INSTANCED_MAX_TRIANGLES;
        for item in items {
            let filament = self.settings.objects.get(&item.id).copied();
            let placement = Placement {
                transform: item.transform,
                plate_object: item.id,
                // 0 = el filamento por defecto, que es el primero.
                color: filament.and_then(|filament| self.settings.color(filament.max(1))),
            };
            self.place(
                item.path.as_deref().unwrap_or(ROOT),
                item.id,
                placement,
                &mut visited,
                &mut budget,
                welder,
                token,
            )?;
        }
        Ok(root
            .unit
            .clone()
            .unwrap_or_else(|| "millimeter".to_string()))
    }

    #[allow(clippy::too_many_arguments)]
    fn place<'a>(
        &'a self,
        document: &'a str,
        id: u32,
        placement: Placement,
        visited: &mut Vec<(&'a str, u32)>,
        budget: &mut usize,
        welder: &mut Welder,
        token: &CancellationToken,
    ) -> Result<(), MeshError> {
        if token.is_cancelled() {
            return Err(MeshError::Cancelled);
        }
        if visited.len() >= MAX_NESTING || visited.contains(&(document, id)) {
            return Err(MeshError::Invalid);
        }
        visited.push((document, id));
        let object = self
            .documents
            .get(document)
            .and_then(|document| document.objects.get(&id))
            .ok_or(MeshError::Invalid)?;
        // Visitar también cuesta: objetos vacíos que se incluyen dos veces unos a otros
        // multiplican las visitas sin sumar un solo triángulo. Los componentes se cobran aquí
        // porque uno oculto se recorre pero no se visita.
        *budget = budget
            .checked_sub(object.triangles.len() + object.components.len() + VISIT_COST)
            .ok_or(MeshError::TooManyTriangles)?;
        self.push_triangles(object, placement, welder, token)?;
        for component in &object.components {
            // Solo el archivo raíz puede apuntar a otros: así lo define el estándar.
            if component.path.is_some() && document != ROOT {
                return Err(MeshError::Unsupported);
            }
            let part = self
                .settings
                .parts
                .get(&(placement.plate_object, component.id))
                .copied()
                .unwrap_or_default();
            if part.hidden {
                continue;
            }
            self.place(
                component.path.as_deref().unwrap_or(document),
                component.id,
                Placement {
                    transform: placement.transform.then(component.transform),
                    color: self.settings.color(part.filament).or(placement.color),
                    ..placement
                },
                visited,
                budget,
                welder,
                token,
            )?;
        }
        visited.pop();
        Ok(())
    }

    fn push_triangles(
        &self,
        object: &Object,
        placement: Placement,
        welder: &mut Welder,
        token: &CancellationToken,
    ) -> Result<(), MeshError> {
        let mut paint = object.paint.iter().peekable();
        let mut pieces = Vec::new();
        for (ordinal, triangle) in object.triangles.iter().enumerate() {
            if ordinal.is_multiple_of(4096) && token.is_cancelled() {
                return Err(MeshError::Cancelled);
            }
            let points = triangle
                .0
                .map(|index| placement.transform.apply(object.vertices[index as usize]));
            if points
                .iter()
                .any(|point| !(point.x.is_finite() && point.y.is_finite() && point.z.is_finite()))
            {
                return Err(MeshError::Invalid);
            }
            let color = object
                .colors
                .get(ordinal)
                .copied()
                .flatten()
                .or(placement.color);
            let painted = paint
                .next_if(|(painted, _)| *painted as usize == ordinal)
                .map(|(_, code)| code);
            match painted {
                Some(code) if !welder.is_measuring() => {
                    welder.measure(points);
                    pieces.clear();
                    if split_paint(points, code, &mut pieces).is_none() {
                        // Código que no se entiende: el triángulo conserva el color de su pieza.
                        pieces.clear();
                        pieces.push((points, 0));
                    }
                    for (points, filament) in &pieces {
                        welder.add(*points, self.settings.color(*filament).or(color));
                    }
                }
                _ => welder.push(points, color),
            }
        }
        Ok(())
    }
}

/// Divide un triángulo pintado en sus trozos, cada uno con su filamento (0 = el de la pieza).
///
/// El código es un árbol en dígitos hexadecimales que se lee de atrás hacia adelante. Los dos
/// bits bajos de cada dígito dicen cuántos lados se dividen; si es 0 es una hoja y los dos altos
/// son el filamento (3 = sigue en el dígito siguiente). Si se divide, los altos son el lado de
/// referencia y siguen los hijos, del último al primero.
fn split_paint(points: [Vec3; 3], code: &[u8], out: &mut Vec<([Vec3; 3], usize)>) -> Option<()> {
    let mut digits = code
        .iter()
        .rev()
        .map(|digit| (*digit as char).to_digit(16).map(|digit| digit as usize));
    split_node(points, &mut digits, 0, out)?;
    digits.next().is_none().then_some(())
}

fn split_node(
    points: [Vec3; 3],
    digits: &mut impl Iterator<Item = Option<usize>>,
    depth: usize,
    out: &mut Vec<([Vec3; 3], usize)>,
) -> Option<()> {
    let digit = digits.next()??;
    let (sides, high) = (digit & 3, digit >> 2);
    if sides == 0 {
        let filament = if high < 3 {
            high
        } else {
            let mut filament = 3;
            loop {
                let more = digits.next()??;
                filament += more;
                if more < 15 {
                    break filament;
                }
            }
        };
        out.push((points, filament));
        return Some(());
    }
    if depth == PAINT_MAX_DEPTH || high == 3 || out.len() >= PAINT_MAX_PIECES {
        return None;
    }
    let [a, b, c] = [0, 1, 2].map(|corner| points[(high + corner) % 3]);
    let middle = |p: Vec3, q: Vec3| Vec3 {
        x: (p.x + q.x) * 0.5,
        y: (p.y + q.y) * 0.5,
        z: (p.z + q.z) * 0.5,
    };
    let (ab, bc, ca) = (middle(a, b), middle(b, c), middle(c, a));
    let mut children = |triangles: &[[Vec3; 3]]| {
        triangles
            .iter()
            .rev()
            .try_for_each(|triangle| split_node(*triangle, digits, depth + 1, out))
    };
    match sides {
        1 => children(&[[a, b, bc], [bc, c, a]]),
        2 => children(&[[a, ab, ca], [ab, b, ca], [b, c, ca]]),
        _ => children(&[[a, ab, ca], [ab, b, bc], [bc, c, ca], [ab, bc, ca]]),
    }
}

/// Un modelo suelto, sin paquete ni ajustes del laminador.
#[cfg(test)]
pub(super) fn read_xml(
    xml: &[u8],
    token: &CancellationToken,
) -> Result<super::MeshScene, MeshError> {
    let root = parse_document(xml, &mut Usage::default(), token)?;
    let mut welder = Welder::new();
    let unit = Package {
        documents: HashMap::from([(ROOT.to_string(), root)]),
        settings: Settings::default(),
    }
    .flatten(&mut welder, token)?;
    welder.finish(&unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    fn package(files: &[(&str, &str)]) -> Result<super::super::MeshScene, MeshError> {
        package_up_to(MODEL_MAX_BYTES, files)
    }

    fn package_up_to(
        max_bytes: u64,
        files: &[(&str, &str)],
    ) -> Result<super::super::MeshScene, MeshError> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut bytes);
        for (name, text) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        let mut welder = Welder::new();
        let unit = read_package(bytes, max_bytes, &mut welder, &CancellationToken::new())?;
        welder.finish(&unit)
    }

    fn part(id: u32, paint: &str) -> String {
        format!(
            r#"<model><resources><object id="{id}"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="4" y="0" z="0"/><vertex x="0" y="4" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2"{paint}/></triangles></mesh></object></resources><build/></model>"#
        )
    }

    const PROJECT: &str = r##"{"filament_colour": ["#FF0000", "#00FF00FF", "#0000FF"]}"##;

    #[test]
    fn piezas_externas_de_bambu_toman_el_color_de_su_filamento() {
        let root = r#"<model unit="millimeter" xmlns:p="x"><resources>
            <object id="8"><components>
              <component p:path="/3D/Objects/Pieza uno &amp; dos.model" objectid="1"/>
              <component p:path="/3D/Objects/b.model" objectid="2" transform="1 0 0 0 1 0 0 0 1 10 0 0"/>
              <component p:path="/3D/Objects/b.model" objectid="2" transform="1 0 0 0 1 0 0 0 1 20 0 0"/>
              <component p:path="/3D/Objects/c.model" objectid="3"/>
            </components></object></resources>
            <build><item objectid="8" transform="1 0 0 0 1 0 0 0 1 100 0 0"/></build></model>"#;
        let model = r#"<config><object id="8"><metadata key="extruder" value="2"/>
            <part id="1" subtype="normal_part"><metadata key="extruder" value="3"/></part>
            <part id="2" subtype="normal_part"><metadata key="name" value="x"/></part>
            <part id="3" subtype="modifier_part"><metadata key="extruder" value="1"/></part>
            </object></config>"#;
        let scene = package(&[
            ("3D/3dmodel.model", root),
            ("3D/Objects/Pieza uno & dos.model", &part(1, "")),
            ("3D/Objects/b.model", &part(2, "")),
            ("3D/Objects/c.model", &part(3, "")),
            ("Metadata/project_settings.config", PROJECT),
            ("Metadata/model_settings.config", model),
        ])
        .unwrap();
        // La pieza 1 usa su filamento; la 2 hereda el del objeto; el modificador no se dibuja.
        assert_eq!(scene.mesh.colors, [Some(BLUE), Some(GREEN), Some(GREEN)]);
        assert_eq!(scene.info.dimensions, [24.0, 4.0, 0.0]);
        assert_eq!(scene.mesh.vertices[0].x, 100.0);
    }

    #[test]
    fn sin_ajustes_del_laminador_las_piezas_externas_quedan_sin_color() {
        let root = r#"<model xmlns:p="x"><resources><object id="8"><components><component p:path="/3D/Objects/a.model" objectid="1"/></components></object></resources><build><item objectid="8"/></build></model>"#;
        let files = [("3D/3dmodel.model", root)];
        assert_eq!(package(&files).unwrap_err(), MeshError::Invalid);
        let external = part(1, "");
        let scene = package(&[files[0], ("3D/Objects/a.model", &external)]).unwrap();
        assert_eq!(scene.mesh.triangles.len(), 1);
        assert!(scene.mesh.colors.is_empty());
        let scene = package(&[
            files[0],
            ("3D/Objects/a.model", &external),
            ("Metadata/project_settings.config", "no es json"),
            ("Metadata/model_settings.config", "<config><object"),
        ])
        .unwrap();
        assert!(scene.mesh.colors.is_empty());
    }

    #[test]
    fn pintura_de_un_triangulo_completo_y_dividido() {
        let root = |paint: &str| {
            part(1, &format!(r#" paint_color="{paint}""#))
                .replace("<build/>", r#"<build><item objectid="1"/></build>"#)
        };
        let model =
            r#"<config><object id="1"><metadata key="extruder" value="1"/></object></config>"#;
        let paint = |code: &str| {
            package(&[
                ("3D/3dmodel.model", &root(code)),
                ("Metadata/project_settings.config", PROJECT),
                ("Metadata/model_settings.config", model),
            ])
            .unwrap()
        };
        assert_eq!(paint("8").mesh.colors, [Some(GREEN)]);
        assert_eq!(paint("0C").mesh.colors, [Some(BLUE)]);
        // Tres lados divididos; hijos del último al primero: centro, tercero, segundo, primero.
        let split = paint("08403");
        assert_eq!(split.info.triangle_count, 1, "sigue siendo un triángulo");
        assert_eq!(
            split.mesh.colors,
            [Some(RED), Some(RED), Some(GREEN), Some(RED)]
        );
        // Áreas: el triángulo mide 8 y cada trozo, 2.
        let area = |scene: &super::super::MeshScene, index: usize| {
            let [a, b, c] = scene.mesh.triangles[index]
                .0
                .map(|id| scene.mesh.vertices[id as usize]);
            ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)) * 0.5
        };
        assert!((0..4).all(|index| area(&split, index) == 2.0));
        // Un lado (medios) y dos lados (1/4, 1/4 y 1/2), con otro lado de referencia.
        let half = paint("485");
        assert_eq!(half.mesh.colors, [Some(GREEN), Some(RED)]);
        assert_eq!((area(&half, 0), area(&half, 1)), (4.0, 4.0));
        let two = paint("4802");
        assert_eq!(two.mesh.colors.len(), 3);
        assert_eq!((0..3).map(|index| area(&two, index)).sum::<f32>(), 8.0);
        // Códigos rotos: cortado, con sobrantes o con otro alfabeto.
        for broken in ["3", "88", "zz"] {
            assert_eq!(paint(broken).mesh.colors, [Some(RED)], "{broken}");
        }
    }

    #[test]
    fn un_grupo_de_colores_pinta_por_triangulo_y_promedia_los_vertices() {
        let xml = br##"<model xmlns:m="x"><resources>
          <m:colorgroup id="3"><m:color color="#FF0000"/><m:color color="#0000FF"></m:color></m:colorgroup>
          <object id="1"><mesh><vertices>
            <vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/>
          </vertices><triangles><triangle v1="0" v2="1" v3="2" pid="3" p1="1"/>
            <triangle v1="0" v2="1" v3="2" pid="3" p1="0" p2="0" p3="1"/><triangle v1="0" v2="1" v3="2"/>
          </triangles></mesh></object></resources></model>"##;
        let scene = read_xml(xml, &CancellationToken::new()).unwrap();
        assert_eq!(
            scene.mesh.colors,
            [Some(BLUE), Some([170, 0, 85, 255]), None]
        );
    }

    #[test]
    fn un_paquete_hostil_se_rechaza_sin_agotar_pila_tiempo_ni_memoria() {
        let token = CancellationToken::new();
        let model = |resources: &str, build: &str| {
            format!("<model><resources>{resources}</resources><build>{build}</build></model>")
        };
        let object = |id: usize, components: &str| {
            format!(r#"<object id="{id}"><components>{components}</components></object>"#)
        };
        let item = r#"<item objectid="1"/>"#;
        // Cadena larga: cada objeto contiene al siguiente.
        let chain: String = (1..5_000)
            .map(|id| object(id, &format!(r#"<component objectid="{}"/>"#, id + 1)))
            .collect();
        assert_eq!(
            read_xml(model(&chain, item).as_bytes(), &token).unwrap_err(),
            MeshError::Invalid
        );
        // Cada objeto incluye dos veces al siguiente: 2^30 visitas sin un triángulo.
        let double: String = (1..=30)
            .map(|id| {
                object(
                    id,
                    &format!(r#"<component objectid="{}"/>"#, id + 1).repeat(2),
                )
            })
            .chain([object(31, "")])
            .collect();
        assert_eq!(
            read_xml(model(&double, item).as_bytes(), &token).unwrap_err(),
            MeshError::TooManyTriangles
        );
        // Millones de colocaciones en pocos KB comprimidos.
        assert_eq!(
            read_xml(
                model(&object(1, ""), &item.repeat(MAX_NODES)).as_bytes(),
                &token
            )
            .unwrap_err(),
            MeshError::TooLarge
        );
    }

    #[test]
    fn las_piezas_ocultas_tambien_gastan_el_presupuesto() {
        // 1000 colocaciones de un objeto con 10 000 piezas ocultas: 10 millones de vueltas.
        let root = format!(
            r#"<model><resources><object id="2"/><object id="1"><components>{}</components></object></resources><build>{}</build></model>"#,
            r#"<component objectid="2"/>"#.repeat(10_000),
            r#"<item objectid="1"/>"#.repeat(1_000)
        );
        let settings =
            r#"<config><object id="1"><part id="2" subtype="modifier_part"/></object></config>"#;
        assert_eq!(
            package(&[
                ("3D/3dmodel.model", &root),
                ("Metadata/model_settings.config", settings),
            ])
            .unwrap_err(),
            MeshError::TooManyTriangles
        );
    }

    #[test]
    fn los_textos_enormes_no_se_copian_ni_se_retienen() {
        let token = CancellationToken::new();
        let unit = |unit: &str| {
            read_xml(triangle_with_unit(unit).as_bytes(), &token)
                .unwrap()
                .info
                .unit
        };
        assert_eq!(unit("inch"), "inch");
        assert_eq!(unit(&"x".repeat(100_000)), "millimeter");
        let item = format!(
            r#"<model><build><item objectid="1" p:path="{}"/></build></model>"#,
            "x".repeat(ATTRIBUTE_MAX_BYTES + 1)
        );
        assert_eq!(
            read_xml(item.as_bytes(), &token).unwrap_err(),
            MeshError::Invalid
        );
        let comment = format!("<model><!--{}--></model>", "x".repeat(EVENT_MAX_BYTES));
        assert_eq!(
            read_xml(comment.as_bytes(), &token).unwrap_err(),
            MeshError::Invalid
        );
    }

    fn triangle_with_unit(unit: &str) -> String {
        format!(
            r#"<model unit="{unit}"><resources><object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object></resources><build><item objectid="1"/></build></model>"#
        )
    }

    #[test]
    fn sin_build_un_componente_externo_no_oculta_al_objeto_local_del_mismo_numero() {
        let root = part(1, "").replace(
            "</resources><build/>",
            r#"<object id="8"><components><component p:path="/a.model" objectid="1"/></components></object></resources>"#,
        );
        let scene = package(&[("3D/3dmodel.model", &root), ("a.model", &part(1, ""))]).unwrap();
        assert_eq!(scene.info.triangle_count, 2);
    }

    #[test]
    fn un_paquete_demasiado_grande_se_rechaza_antes_de_leer_sus_piezas() {
        let root = r#"<model xmlns:p="x"><resources><object id="8"><components><component p:path="/a.model" objectid="1"/></components></object></resources><build><item objectid="8"/></build></model>"#;
        // Comprime a pocos KB: el tope mira el tamaño sin comprimir.
        let external = part(1, &" ".repeat(20_000));
        let files = [("3D/3dmodel.model", root), ("a.model", external.as_str())];
        assert_eq!(
            package_up_to(20_000, &files).unwrap_err(),
            MeshError::TooLarge
        );
        assert!(package_up_to(30_000, &files).is_ok());
    }
}
