// Naygo — motor de módulos de extensiones: límites de memoria y permisos sobre `wasmi`.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! El módulo es ajeno: solo ve las funciones que sus permisos conceden.
//!
//! Los topes de [`Limits`] rigen al instanciar y ejecutar. Compilar no tiene un tope de memoria
//! propio: los de `EnforcedLimits::strict` cortan algunas formas de inflarla, pero no todas (por
//! ejemplo, millones de bloques anidados). Por eso [`run`] solo se llama en el proceso aislado, cuyo
//! Job acota la memoria, y [`check`] en `naygo-ext`, con el módulo de su autor. Nunca dentro de
//! `naygo.exe`.
//!
//! No se mide el tiempo: un ciclo infinito lo corta el supervisor del proceso aislado.
//! Los textos de [`EngineError`] son para el log, nunca para el usuario. Pueden venir del módulo, así
//! que salen limpios y recortados.

use std::fmt::{self, Display};
use std::io;
use std::ops::Range;

use wasmi::errors::ErrorKind;
use wasmi::{
    Caller, Config, EnforcedLimits, Engine, Extern, ExternType, FuncType, Instance, Linker, Module,
    Store, StoreLimits, StoreLimitsBuilder, TypedFunc, ValType,
};

use super::manifest::Permission;
use super::text::excerpt;

/// Memoria lineal máxima del módulo.
pub const MODULE_MEMORY: usize = 128 * 1024 * 1024;

/// Salida más larga que se copia: la escena más grande y los bytes de su encabezado.
const OUTPUT_MAX: usize = crate::mesh_preview::SCENE_MAX_BYTES + 16;

/// Módulo de wasm del que se importan las funciones del anfitrión.
const IMPORT_MODULE: &str = "naygo";

/// La memoria no basta como tope: una tabla enorme también reserva en el anfitrión.
const MAX_TABLE_ELEMENTS: usize = 10_000;

/// Topes de una instancia.
#[derive(Clone, Copy)]
pub struct Limits {
    pub memory: usize,
}

/// Lo único que el módulo puede pedirle a la aplicación.
pub trait Host {
    fn file_size(&mut self) -> u64;
    /// `Err` es solo que el sistema no pudo leer. Pedir más allá del final no es un error.
    fn file_read(&mut self, offset: u64, out: &mut [u8]) -> io::Result<usize>;
}

#[derive(Debug)]
pub enum EngineError {
    Invalid(String),
    MissingImport(String),
    Trap(String),
    BadOutput,
    /// El sistema no pudo leer el archivo. No es culpa del módulo, que se detiene ahí mismo.
    Unreadable(String),
}

impl Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => write!(f, "módulo inválido: {reason}"),
            Self::MissingImport(name) => write!(f, "el módulo pide algo no concedido: {name}"),
            Self::Trap(reason) => write!(f, "el módulo se detuvo: {reason}"),
            Self::BadOutput => f.write_str("la salida del módulo no es un rango válido"),
            Self::Unreadable(reason) => write!(f, "no se pudo leer el archivo: {reason}"),
        }
    }
}

/// El error de lectura mientras cruza el intérprete. Con tipo propio, porque un módulo elige sus
/// trampas y hasta podría imitar un texto, pero no esto.
#[derive(Debug)]
struct ReadFailed(io::Error);

impl Display for ReadFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl wasmi::errors::HostError for ReadFailed {}

struct State {
    host: Box<dyn Host>,
    limits: StoreLimits,
}

fn compile(wasm: &[u8]) -> Result<Module, EngineError> {
    let mut config = Config::default();
    config
        .enforced_limits(EnforcedLimits::strict())
        .ignore_custom_sections(true);
    Module::new(&Engine::new(&config), wasm).map_err(invalid)
}

/// Si [`run`] podría partir: el módulo compila, importa solo lo concedido y exporta lo que pide el
/// contrato. No lo ejecuta, así que los topes de memoria y de tiempo no se ven aquí.
pub fn check(wasm: &[u8], granted: &[Permission]) -> Result<(), EngineError> {
    use ValType::{I32, I64};
    let module = compile(wasm)?;
    check_imports(&module, granted)?;
    if !matches!(module.get_export("memory"), Some(ExternType::Memory(_))) {
        return Err(invalid("no exporta la memoria `memory`"));
    }
    for (name, expected) in [
        ("alloc", FuncType::new([I32], [I32])),
        ("run", FuncType::new([I32, I32], [I64])),
    ] {
        let found = module.get_export(name);
        if found.as_ref().and_then(ExternType::func) != Some(&expected) {
            return Err(invalid(format!(
                "no exporta la función `{name}` con la firma del contrato"
            )));
        }
    }
    Ok(())
}

/// Instancia el módulo, le entrega `input` y copia su salida.
pub fn run(
    wasm: &[u8],
    granted: &[Permission],
    host: Box<dyn Host>,
    input: &[u8],
    limits: Limits,
) -> Result<Vec<u8>, EngineError> {
    let module = compile(wasm)?;

    check_imports(&module, granted)?;
    let mut linker = Linker::new(module.engine());
    register(&mut linker, granted)?;

    let state = State {
        host,
        limits: StoreLimitsBuilder::new()
            .memory_size(limits.memory)
            .table_elements(MAX_TABLE_ELEMENTS)
            .instances(1)
            .memories(1)
            .tables(1)
            .build(),
    };
    let mut store = Store::new(module.engine(), state);
    store.limiter(|state| &mut state.limits);

    let instance = linker
        .instantiate_and_start(&mut store, &module)
        .map_err(|e| match e.kind() {
            // La función `start` corre aquí: un trap suyo o un error del anfitrión.
            ErrorKind::TrapCode(_) | ErrorKind::Message(_) | ErrorKind::Host(_) => stopped(e),
            _ => invalid(e),
        })?;
    let memory = instance
        .get_memory(&store, "memory")
        .ok_or_else(|| invalid("no exporta `memory`"))?;
    let alloc: TypedFunc<u32, u32> = export(&instance, &store, "alloc")?;
    let entry: TypedFunc<(u32, u32), u64> = export(&instance, &store, "run")?;

    let len = u32::try_from(input.len()).map_err(invalid)?;
    let ptr = alloc.call(&mut store, len).map_err(stopped)?;
    memory
        .write(&mut store, ptr as usize, input)
        .map_err(|_| EngineError::BadOutput)?;
    let packed = entry.call(&mut store, (ptr, len)).map_err(stopped)?;

    // Puntero en los 32 bits altos, largo en los bajos.
    let output = guest_range((packed >> 32) as u32, packed as u32)
        .filter(|range| range.len() <= OUTPUT_MAX)
        .and_then(|range| memory.data(&store).get(range))
        .ok_or(EngineError::BadOutput)?;
    let mut copy = Vec::new();
    copy.try_reserve_exact(output.len())
        .map_err(|_| EngineError::BadOutput)?;
    copy.extend_from_slice(output);
    Ok(copy)
}

/// Las funciones que conceden los permisos: las mismas que [`register`]. `NetworkConnections` todavía no
/// concede ninguna.
fn granted_functions(granted: &[Permission]) -> Vec<(&'static str, FuncType)> {
    use ValType::{I32, I64};
    if !granted.contains(&Permission::SelectedFile) {
        return Vec::new();
    }
    vec![
        ("file_size", FuncType::new([], [I64])),
        ("file_read", FuncType::new([I64, I32, I32], [I32])),
    ]
}

fn check_imports(module: &Module, granted: &[Permission]) -> Result<(), EngineError> {
    let functions = granted_functions(granted);
    for import in module.imports() {
        let name = import.name();
        let known = functions
            .iter()
            .find(|(own, _)| import.module() == IMPORT_MODULE && *own == name);
        let Some((name, expected)) = known else {
            return Err(EngineError::MissingImport(match import.module() {
                IMPORT_MODULE => excerpt(name),
                from => excerpt(&format!("{from}.{name}")),
            }));
        };
        if import.ty().func() != Some(expected) {
            return Err(invalid(format!("importa `{name}` con otra firma")));
        }
    }
    Ok(())
}

fn register(linker: &mut Linker<State>, granted: &[Permission]) -> Result<(), EngineError> {
    if !granted.contains(&Permission::SelectedFile) {
        return Ok(());
    }
    linker
        .func_wrap(IMPORT_MODULE, "file_size", file_size)
        .map_err(trapped)?;
    linker
        .func_wrap(IMPORT_MODULE, "file_read", file_read)
        .map_err(trapped)?;
    Ok(())
}

fn file_size(mut caller: Caller<'_, State>) -> u64 {
    caller.data_mut().host.file_size()
}

fn file_read(
    mut caller: Caller<'_, State>,
    offset: u64,
    ptr: u32,
    len: u32,
) -> Result<u32, wasmi::Error> {
    let memory = caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| wasmi::Error::new("el módulo no exporta memoria"))?;
    let (data, state) = memory.data_and_store_mut(&mut caller);
    // Se lee directo en la memoria del módulo: el anfitrión no reserva según `len`.
    let out = guest_range(ptr, len)
        .and_then(|range| data.get_mut(range))
        .ok_or_else(|| wasmi::Error::new("acceso fuera de la memoria del módulo"))?;
    let read = state
        .host
        .file_read(offset, out)
        .map_err(|e| wasmi::Error::host(ReadFailed(e)))?;
    Ok(read.min(out.len()) as u32)
}

fn guest_range(ptr: u32, len: u32) -> Option<Range<usize>> {
    let start = ptr as usize;
    start.checked_add(len as usize).map(|end| start..end)
}

fn export<P: wasmi::WasmParams, R: wasmi::WasmResults>(
    instance: &Instance,
    store: &Store<State>,
    name: &str,
) -> Result<TypedFunc<P, R>, EngineError> {
    instance.get_typed_func(store, name).map_err(invalid)
}

fn invalid(reason: impl Display) -> EngineError {
    EngineError::Invalid(excerpt(&reason.to_string()))
}

/// Por qué el módulo no llegó al final.
fn stopped(error: wasmi::Error) -> EngineError {
    match error.downcast_ref::<ReadFailed>() {
        Some(ReadFailed(cause)) => EngineError::Unreadable(excerpt(&cause.to_string())),
        None => trapped(error),
    }
}

fn trapped(error: impl Display) -> EngineError {
    EngineError::Trap(excerpt(&error.to_string()))
}

#[cfg(test)]
mod tests;
