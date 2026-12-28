// Naygo — visor .obj: interpreta los vértices y las caras y entrega la escena 3D.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Contrato `api: 1`: el módulo exporta `memory`, `alloc` y `run`, y su salida parte con un byte de
//! tipo ([`SCENE`] o [`MESSAGE`]). La escena lleva tres `u32` (vértices, triángulos y largo de la
//! unidad), los vértices como tres `f32` y los triángulos como tres `u32`, todo en little-endian.

// Fuera de WebAssembly solo lo usan las pruebas.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

const SCENE: u8 = 3;
const MESSAGE: u8 = 4;

/// Tamaño de cada lectura del archivo.
const CHUNK: usize = 64 * 1024;
/// Una línea más larga no es de un modelo escrito como texto.
const LINE_MAX: usize = 1024 * 1024;
/// Topes de la escena que acepta Naygo.
const SCENE_BYTES_MAX: u64 = 48 * 1024 * 1024;
const TRIANGLES_MAX: u32 = 2_000_000;
/// Tipo y los tres `u32`.
const HEADER: usize = 13;
/// Lo que ocupa un vértice, y también un triángulo.
const ITEM: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Problem {
    BadVertex,
    BadIndex,
    ShortFace,
    NoFaces,
    TooBig,
    NotText,
}

impl Problem {
    fn text(self, spanish: bool) -> &'static str {
        let (es, en) = match self {
            Self::BadVertex => (
                "El archivo tiene un vértice inválido.",
                "The file has an invalid vertex.",
            ),
            Self::BadIndex => (
                "Una cara usa un vértice que no existe.",
                "A face uses a vertex that does not exist.",
            ),
            Self::ShortFace => (
                "Una cara tiene menos de tres vértices.",
                "A face has fewer than three vertices.",
            ),
            Self::NoFaces => (
                "El archivo no tiene caras que mostrar.",
                "The file has no faces to show.",
            ),
            Self::TooBig => (
                "El modelo es demasiado grande para mostrarlo.",
                "The model is too large to show.",
            ),
            Self::NotText => (
                "El archivo no parece un modelo OBJ de texto.",
                "The file does not look like a text OBJ model.",
            ),
        };
        if spanish {
            es
        } else {
            en
        }
    }
}

/// La escena ya en su forma de salida, para no guardarla dos veces: los vértices avanzan desde el
/// principio del búfer y los triángulos retroceden desde el final.
struct Geometry {
    output: Vec<u8>,
    vertices_end: usize,
    triangles_start: usize,
    vertex_count: u32,
    triangle_count: u32,
    /// El mayor índice usado, desde 0. Se revisa al final: una cara puede ir antes que sus vértices.
    highest_index: u32,
}

/// Interpreta las líneas `v` y `f`; el resto se ignora. `read` llena un búfer con lo que sigue del
/// archivo, que mide `size`, y devuelve cuánto leyó: cero al final.
fn view(size: u64, spanish: bool, read: impl FnMut(&mut [u8]) -> usize) -> Vec<u8> {
    read_geometry(size, read)
        .and_then(Geometry::finish)
        .unwrap_or_else(|problem| {
            let mut output = vec![MESSAGE];
            output.extend_from_slice(problem.text(spanish).as_bytes());
            output
        })
}

fn read_geometry(size: u64, mut read: impl FnMut(&mut [u8]) -> usize) -> Result<Geometry, Problem> {
    // Guarda el bloque leído precedido por la línea que quedó a medias en el anterior. Se reserva
    // entero y antes que la escena: si la memoria del módulo creciera después de ella, el proceso
    // necesitaría por un momento el triple de lo que ocupa.
    let mut buffer = Vec::with_capacity(LINE_MAX + CHUNK);
    let mut geometry = Geometry::for_file(size);
    let mut first = true;
    loop {
        let pending = buffer.len();
        if pending > LINE_MAX {
            return Err(Problem::NotText);
        }
        buffer.resize(pending + CHUNK, 0);
        let count = read(&mut buffer[pending..]);
        buffer.truncate(pending + count);
        // Es UTF-16 o binario: seguir podría mostrar una geometría equivocada.
        if buffer[pending..].contains(&0) {
            return Err(Problem::NotText);
        }
        let end = if count == 0 {
            buffer.push(b'\n');
            Some(buffer.len())
        } else {
            // Lo pendiente no termina ninguna línea: basta buscar en lo recién leído.
            (pending..buffer.len())
                .rfind(|&at| ends_line(&buffer, at))
                .map(|at| at + 1)
        };
        if let Some(end) = end {
            let mut lines = &buffer[..end];
            // Varios editores de Windows anteponen el BOM; pegado a `v`, se perdería el vértice.
            if std::mem::take(&mut first) {
                lines = lines.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(lines);
            }
            geometry.lines(Cursor {
                bytes: lines,
                at: 0,
            })?;
            buffer.drain(..end);
        }
        if count == 0 {
            return Ok(geometry);
        }
    }
}

impl Geometry {
    /// Reserva todo de una vez: crecer de a poco copia la memoria del módulo entera cada vez.
    fn for_file(size: u64) -> Self {
        // Lo que más rinde es agregar un vértice a una cara: con dos bytes suma un triángulo.
        let most = size.saturating_mul(ITEM as u64 / 2);
        let output = vec![0; HEADER + most.min(SCENE_BYTES_MAX - ITEM as u64) as usize];
        Self {
            vertices_end: HEADER,
            triangles_start: output.len(),
            output,
            vertex_count: 0,
            triangle_count: 0,
            highest_index: 0,
        }
    }

    fn lines(&mut self, mut cursor: Cursor) -> Result<(), Problem> {
        while cursor.at < cursor.bytes.len() {
            cursor.skip_blanks();
            let kind = cursor.peek();
            if matches!(kind, b'v' | b'f') {
                cursor.at += 1;
                // `vt`, `vn` y otros siguen con una letra.
                if is_separator(cursor.peek()) {
                    if kind == b'v' {
                        self.vertex(&mut cursor)?;
                    } else {
                        self.face(&mut cursor)?;
                    }
                }
            }
            cursor.skip_line();
        }
        Ok(())
    }

    /// Solo las tres primeras componentes; `w` o el color se ignoran.
    fn vertex(&mut self, cursor: &mut Cursor) -> Result<(), Problem> {
        let mut point = [[0; 4]; 3];
        for bytes in &mut point {
            *bytes = cursor
                .number()
                // Hasta la mitad del máximo, para que el ancho del modelo también sea finito.
                .filter(|value| value.abs() <= f32::MAX / 2.0)
                .ok_or(Problem::BadVertex)?
                .to_le_bytes();
        }
        let end = self.vertices_end + ITEM;
        if end > self.triangles_start {
            return Err(Problem::TooBig);
        }
        self.output[self.vertices_end..end].copy_from_slice(point.as_flattened());
        self.vertices_end = end;
        self.vertex_count += 1;
        Ok(())
    }

    /// Divide la cara en abanico desde su primer vértice.
    fn face(&mut self, cursor: &mut Cursor) -> Result<(), Problem> {
        let count = self.vertex_count;
        let mut highest = self.highest_index;
        let mut corner = || {
            let index = cursor.index(count)?;
            highest = highest.max(index.unwrap_or(0));
            Ok(index)
        };
        let (Some(first), Some(mut previous), Some(mut current)) =
            (corner()?, corner()?, corner()?)
        else {
            return Err(Problem::ShortFace);
        };
        loop {
            let start = self.triangles_start.saturating_sub(ITEM);
            if start < self.vertices_end || self.triangle_count == TRIANGLES_MAX {
                return Err(Problem::TooBig);
            }
            let triangle = [first, previous, current].map(u32::to_le_bytes);
            self.output[start..self.triangles_start].copy_from_slice(triangle.as_flattened());
            self.triangles_start = start;
            self.triangle_count += 1;
            previous = current;
            match corner()? {
                Some(next) => current = next,
                None => break,
            }
        }
        self.highest_index = highest;
        Ok(())
    }

    fn finish(self) -> Result<Vec<u8>, Problem> {
        if self.triangle_count == 0 {
            return Err(Problem::NoFaces);
        }
        if self.highest_index >= self.vertex_count {
            return Err(Problem::BadIndex);
        }
        let mut output = self.output;
        output[0] = SCENE;
        output[1..5].copy_from_slice(&self.vertex_count.to_le_bytes());
        output[5..9].copy_from_slice(&self.triangle_count.to_le_bytes());
        // Los cuatro bytes del largo de la unidad quedan en cero: sin unidad.
        let (triangles, _) = output[self.triangles_start..].as_chunks_mut::<ITEM>();
        triangles.reverse();
        output.copy_within(self.triangles_start.., self.vertices_end);
        output.truncate(self.vertices_end + self.triangle_count as usize * ITEM);
        Ok(output)
    }
}

/// Recorre líneas completas en una sola pasada: el intérprete de Naygo cobra cada instrucción, y un
/// archivo de 20 MB tiene que caber en su plazo.
struct Cursor<'a> {
    /// Termina en un salto de línea.
    bytes: &'a [u8],
    at: usize,
}

fn is_separator(byte: u8) -> bool {
    byte <= b' '
}

/// Si en `at` hay un salto que termina la línea: después de `\` la une con la siguiente.
fn ends_line(bytes: &[u8], at: usize) -> bool {
    let before = &bytes[..at];
    bytes[at] == b'\n'
        && !before
            .strip_suffix(b"\r")
            .unwrap_or(before)
            .ends_with(b"\\")
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> u8 {
        self.bytes.get(self.at).copied().unwrap_or(b'\n')
    }

    /// Lo que mide la unión con la línea siguiente, `\` y su salto, o 0 si aquí no hay una.
    fn joint(&self) -> usize {
        match self.bytes[self.at..] {
            [b'\\', b'\n', ..] => 2,
            [b'\\', b'\r', b'\n', ..] => 3,
            _ => 0,
        }
    }

    fn at_word_end(&self) -> bool {
        is_separator(self.peek()) || self.joint() > 0
    }

    /// La unión vale como espacio.
    fn skip_blanks(&mut self) {
        loop {
            while self.peek() != b'\n' && is_separator(self.peek()) {
                self.at += 1;
            }
            match self.joint() {
                0 => return,
                length => self.at += length,
            }
        }
    }

    /// Hasta el próximo salto, aunque esté unido: lo que sigue de un vértice o una cara ya no
    /// importa, y en un comentario que termina en `\` se perdería una línea buena.
    fn skip_line(&mut self) {
        while self.peek() != b'\n' {
            self.at += 1;
        }
        self.at += 1;
    }

    /// Avanza hasta la próxima palabra; `false` si la línea o lo que no es comentario se acabó.
    fn next_word(&mut self) -> bool {
        self.skip_blanks();
        !matches!(self.peek(), b'\n' | b'#')
    }

    fn end_word(&mut self) {
        while !self.at_word_end() {
            self.at += 1;
        }
    }

    /// Acumula las cifras que siguen e informa cuántas eran. Con más de 18 el valor no sirve.
    fn digits(&mut self, value: &mut u64) -> u32 {
        let start = self.at;
        while let digit @ 0..=9 = self.peek().wrapping_sub(b'0') {
            *value = value.wrapping_mul(10).wrapping_add(u64::from(digit));
            self.at += 1;
        }
        (self.at - start) as u32
    }

    /// Una coordenada; `None` si falta o no es un número.
    fn number(&mut self) -> Option<f32> {
        const POWERS: [f64; 16] = [
            1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
        ];
        if !self.next_word() {
            return None;
        }
        let start = self.at;
        let negative = self.peek() == b'-';
        self.at += usize::from(negative);
        let mut digits = 0;
        let whole = self.digits(&mut digits);
        let mut decimals = 0;
        if self.peek() == b'.' {
            self.at += 1;
            decimals = self.digits(&mut digits);
        }
        // Lo habitual. Hasta 15 cifras un `f64` las guarda exactas.
        if (1..=15).contains(&(whole + decimals)) && self.at_word_end() {
            let value = (digits as f64 / POWERS[decimals as usize]) as f32;
            return Some(if negative { -value } else { value });
        }
        self.end_word();
        let word = std::str::from_utf8(&self.bytes[start..self.at]).ok()?;
        word.parse().ok()
    }

    /// De `a`, `a/b`, `a//c` o `a/b/c` usa `a`: desde 1, o negativo desde el último vértice leído.
    /// Entrega la posición desde 0, o `None` si la cara se acabó. Una positiva puede no existir aún.
    fn index(&mut self, vertex_count: u32) -> Result<Option<u32>, Problem> {
        if !self.next_word() {
            return Ok(None);
        }
        let negative = self.peek() == b'-';
        self.at += usize::from(negative);
        let mut number = 0;
        let count = self.digits(&mut number);
        let complete = self.peek() == b'/' || self.at_word_end();
        let most = if negative { vertex_count } else { u32::MAX };
        if !complete || count > 18 || !(1..=u64::from(most)).contains(&number) {
            return Err(Problem::BadIndex);
        }
        self.end_word();
        let number = number as u32;
        Ok(Some(if negative {
            vertex_count - number
        } else {
            number - 1
        }))
    }
}

/// `input` es el pedido en JSON, sin espacios entre sus partes. Ante cualquier duda, inglés.
///
/// Basta buscar la clave: dentro de un texto, como el nombre del archivo, las comillas van escapadas.
fn wants_spanish(input: &[u8]) -> bool {
    let key = br#""language":"es"#;
    input.windows(key.len()).any(|part| part == key)
}

#[cfg(target_arch = "wasm32")]
mod guest {
    #[link(wasm_import_module = "naygo")]
    extern "C" {
        fn file_size() -> u64;
        fn file_read(offset: u64, ptr: *mut u8, len: usize) -> usize;
    }

    #[no_mangle]
    extern "C" fn alloc(len: usize) -> *mut u8 {
        Vec::with_capacity(len).leak().as_mut_ptr()
    }

    /// Devuelve el puntero de la salida en los 32 bits altos y su largo en los bajos.
    ///
    /// # Safety
    /// `ptr` y `len` son los del pedido que el anfitrión escribió en lo que entregó `alloc`.
    #[no_mangle]
    unsafe extern "C" fn run(ptr: *const u8, len: usize) -> u64 {
        // SAFETY: lo garantiza quien llama.
        let input = unsafe { std::slice::from_raw_parts(ptr, len) };
        // SAFETY: no recibe punteros.
        let size = unsafe { file_size() };
        let mut offset = 0;
        let output = super::view(size, super::wants_spanish(input), |buffer| {
            // SAFETY: el anfitrión escribe a lo sumo `buffer.len()` bytes en `buffer`.
            let count = unsafe { file_read(offset, buffer.as_mut_ptr(), buffer.len()) };
            offset += count as u64;
            count
        })
        .leak();
        (output.as_ptr() as u64) << 32 | output.len() as u64
    }
}

#[cfg(test)]
mod tests;
