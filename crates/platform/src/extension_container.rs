// Naygo — perfil de AppContainer y lanzamiento de un proceso que nace dentro de él y de un Job.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::{Error, ARGUMENT, PROFILE_NAME};
use crate::preview_process::{Job, Supervised, SPAWN_LOCK};
use std::{
    ffi::{c_void, OsStr, OsString},
    fs::File,
    io::{self, PipeReader, PipeWriter},
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};
use windows::{
    core::{Error as WinError, HRESULT, PCWSTR, PWSTR},
    Win32::{
        Foundation::{
            DuplicateHandle, DUPLICATE_HANDLE_OPTIONS, DUPLICATE_SAME_ACCESS, ERROR_ALREADY_EXISTS,
            ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND, ERROR_PATH_NOT_FOUND, GENERIC_READ, HANDLE,
            WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Security::{
            FreeSid, GetTokenInformation,
            Isolation::{
                CreateAppContainerProfile, DeleteAppContainerProfile,
                DeriveAppContainerSidFromAppContainerName,
            },
            TokenCapabilities, TokenIsAppContainer, PSID, SECURITY_CAPABILITIES,
            TOKEN_INFORMATION_CLASS,
        },
        Storage::FileSystem::{GetFileType, FILE_TYPE_DISK},
        System::Threading::{
            CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess,
            InitializeProcThreadAttributeList, TerminateProcess, UpdateProcThreadAttribute,
            WaitForSingleObject, BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW,
            CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, STARTF_USESTDHANDLES, STARTUPINFOEXW,
        },
    },
};

/// Un proceso puede tardar en morir si el sistema no suelta una lectura suya. Pasado este plazo
/// ya no se lo espera: el Job se encarga.
const STOP_WAIT_MS: u32 = 500;

/// Lo único del entorno que ve el hijo. Windows cambia las tres rutas del usuario por las del
/// contenedor.
const ENVIRONMENT: [&str; 5] = ["LOCALAPPDATA", "SystemDrive", "SystemRoot", "TEMP", "TMP"];

/// Evita que el perfil se borre entre que se obtiene y que el hijo nace.
static PROFILE: Mutex<()> = Mutex::new(());

pub(super) struct Child {
    pub process: Process,
    pub input: PipeWriter,
    pub output: PipeReader,
    /// Valor, dentro del hijo, del handle del archivo.
    pub file_handle: u64,
}

pub(super) struct Process(OwnedHandle);

impl Process {
    /// Para consultar cómo terminó aunque otro sea dueño del proceso.
    pub fn exit_watch(&self) -> io::Result<ExitWatch> {
        self.0.try_clone().map(ExitWatch)
    }
}

pub(super) struct ExitWatch(OwnedHandle);

impl ExitWatch {
    /// El código de salida, o `None` si sigue corriendo al cabo de `wait_ms`.
    pub fn code(&self, wait_ms: u32) -> io::Result<Option<u32>> {
        exit_code(&self.0, wait_ms)
    }
}

fn exit_code(process: &OwnedHandle, wait_ms: u32) -> io::Result<Option<u32>> {
    let mut code = 0;
    // SAFETY: handle propio del hijo, con permiso para esperar y consultar.
    unsafe {
        match WaitForSingleObject(raw(process), wait_ms) {
            WAIT_TIMEOUT => return Ok(None),
            WAIT_OBJECT_0 => GetExitCodeProcess(raw(process), &mut code)?,
            _ => return Err(io::Error::last_os_error()),
        }
    }
    Ok(Some(code))
}

impl Supervised for Process {
    fn exited(&mut self) -> io::Result<Option<bool>> {
        Ok(exit_code(&self.0, 0)?.map(|code| code == 0))
    }

    fn stop(self) -> bool {
        // SAFETY: handle propio del hijo.
        unsafe {
            let _ = TerminateProcess(raw(&self.0), 1);
            WaitForSingleObject(raw(&self.0), STOP_WAIT_MS) == WAIT_OBJECT_0
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: handle propio del hijo; si ya terminó, falla sin efecto.
        unsafe {
            let _ = TerminateProcess(raw(&self.0), 1);
        }
    }
}

/// Crea al hijo dentro del AppContainer y del Job. Solo hereda su entrada, su salida, un `NUL`
/// para los errores y el archivo.
pub(super) fn spawn(executable: &Path, job: &Job, file: File) -> Result<Child, Error> {
    let (child_input, input) = io::pipe().map_err(failed)?;
    let (output, child_output) = io::pipe().map_err(failed)?;
    let child_errors = File::options()
        .write(true)
        .open(r"\\.\NUL")
        .map_err(failed)?;

    let _profile = lock(&PROFILE);
    let sid = Sid::of_profile().map_err(not_contained)?;
    let capabilities = SECURITY_CAPABILITIES {
        AppContainerSid: sid.0,
        ..Default::default()
    };
    let jobs = [job.handle()];

    // Mientras existan los duplicados heredables no se lanza ningún otro proceso. `inherited` se
    // declara después, así que se cierra antes de soltar el candado.
    let _spawn = lock(&SPAWN_LOCK);
    let same = DUPLICATE_SAME_ACCESS;
    let inherited = [
        inheritable(&child_input, 0, same).map_err(failed)?,
        inheritable(&child_output, 0, same).map_err(failed)?,
        inheritable(&child_errors, 0, same).map_err(failed)?,
        inheritable(&file, GENERIC_READ.0, DUPLICATE_HANDLE_OPTIONS(0)).map_err(failed)?,
    ];
    let handles = [
        raw(&inherited[0]),
        raw(&inherited[1]),
        raw(&inherited[2]),
        raw(&inherited[3]),
    ];

    let mut attributes = Attributes::new(3).map_err(not_contained)?;
    // SAFETY: los tres valores siguen vivos y en su lugar hasta después de `CreateProcessW`.
    unsafe { attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles) }
        .map_err(not_contained)?;
    // SAFETY: igual que arriba.
    unsafe { attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &capabilities) }
        .map_err(not_contained)?;
    // SAFETY: igual que arriba.
    unsafe { attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs) }.map_err(not_contained)?;

    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = handles[0];
    startup.StartupInfo.hStdOutput = handles[1];
    startup.StartupInfo.hStdError = handles[2];
    startup.lpAttributeList = attributes.list();

    let application = wide(executable.as_os_str());
    let mut command_line = wide(&command_line(executable));
    let environment = environment();
    // La carpeta actual puede ser del usuario: no se la hereda ni se la retiene.
    let directory = std::env::var_os("SystemRoot").map(|root| wide(&root));
    let mut created = PROCESS_INFORMATION::default();
    // SAFETY: las cadenas terminan en cero y todo lo apuntado sigue vivo.
    unsafe {
        CreateProcessW(
            PCWSTR(application.as_ptr()),
            Some(PWSTR(command_line.as_mut_ptr())),
            None,
            None,
            true,
            CREATE_NO_WINDOW
                | BELOW_NORMAL_PRIORITY_CLASS
                | CREATE_UNICODE_ENVIRONMENT
                | EXTENDED_STARTUPINFO_PRESENT,
            Some(environment.as_ptr().cast()),
            directory
                .as_ref()
                .map_or(PCWSTR::null(), |path| PCWSTR(path.as_ptr())),
            &startup.StartupInfo,
            &mut created,
        )
    }
    .map_err(|error| {
        let missing = [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND].map(|code| code.to_hresult());
        if missing.contains(&error.code()) {
            failed(error)
        } else {
            not_contained(error)
        }
    })?;
    // SAFETY: `CreateProcessW` entregó ambos handles y este es su único dueño.
    let process = unsafe {
        drop(OwnedHandle::from_raw_handle(created.hThread.0));
        Process(OwnedHandle::from_raw_handle(created.hProcess.0))
    };
    Ok(Child {
        process,
        input,
        output,
        file_handle: handles[3].0 as u64,
    })
    // `file` se cierra aquí: el hijo ya tiene su copia, y al morir cerrará la última. Así un
    // servidor que no contesta no retiene a este hilo.
}

pub(super) fn remove_profile() -> io::Result<()> {
    let _profile = lock(&PROFILE);
    let name = wide(PROFILE_NAME.as_ref());
    // SAFETY: la cadena termina en cero y vive durante la llamada.
    match unsafe { DeleteAppContainerProfile(PCWSTR(name.as_ptr())) } {
        Err(error)
            if ![ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND]
                .map(|code| code.to_hresult())
                .contains(&error.code()) =>
        {
            Err(error.into())
        }
        _ => Ok(()),
    }
}

/// Si este proceso corre en un AppContainer sin capacidades.
pub(super) fn token_is_contained() -> bool {
    // Ambos datos comienzan con un `u32`: la respuesta y la cantidad de capacidades.
    token_u32(TokenIsAppContainer).is_ok_and(|container| container != 0)
        && token_u32(TokenCapabilities).is_ok_and(|count| count == 0)
}

/// Toma el handle heredado, si es de un archivo en disco.
pub(super) fn received_file(value: u64) -> io::Result<File> {
    let handle = HANDLE(value as usize as *mut c_void);
    // SAFETY: con un valor que no es un handle la consulta falla o Windows termina este proceso;
    // en ambos casos no se ejecuta nada.
    if unsafe { GetFileType(handle) } != FILE_TYPE_DISK {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // SAFETY: es el handle que el supervisor hizo heredar para esto; nadie más lo usa.
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

/// SID del contenedor; Windows lo entrega y se libera con `FreeSid`.
struct Sid(PSID);

impl Sid {
    /// Crea el perfil si falta. Hay que tener tomado [`PROFILE`].
    fn of_profile() -> windows::core::Result<Self> {
        let name = wide(PROFILE_NAME.as_ref());
        let name = PCWSTR(name.as_ptr());
        // SAFETY: la cadena termina en cero y vive durante las llamadas.
        unsafe {
            CreateAppContainerProfile(name, name, name, None).or_else(|error| {
                if error.code() == ERROR_ALREADY_EXISTS.to_hresult() {
                    DeriveAppContainerSidFromAppContainerName(name)
                } else {
                    Err(error)
                }
            })
        }
        .map(Self)
    }
}

impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: el SID vino de `of_profile` y no se usa más.
        unsafe {
            FreeSid(self.0);
        }
    }
}

/// Lista de atributos de `CreateProcessW`. Guarda punteros a los valores, no copias.
struct Attributes {
    // En `u64` para que quede alineada.
    buffer: Vec<u64>,
}

impl Attributes {
    fn new(count: u32) -> windows::core::Result<Self> {
        let mut size = 0;
        // SAFETY: sin búfer solo informa el tamaño; el error esperado se ignora.
        unsafe {
            let _ = InitializeProcThreadAttributeList(None, count, None, &mut size);
        }
        let mut buffer = vec![0u64; size.div_ceil(8)];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast());
        // SAFETY: el búfer tiene al menos `size` bytes.
        unsafe { InitializeProcThreadAttributeList(Some(list), count, None, &mut size)? };
        Ok(Self { buffer })
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.buffer.as_mut_ptr().cast())
    }

    /// # Safety
    /// `value` debe seguir vivo y sin moverse hasta que se cree el proceso.
    unsafe fn set<T: ?Sized>(&mut self, attribute: u32, value: &T) -> windows::core::Result<()> {
        // SAFETY: la lista está inicializada; la vigencia de `value` la garantiza quien llama.
        unsafe {
            UpdateProcThreadAttribute(
                self.list(),
                0,
                attribute as usize,
                Some(std::ptr::from_ref(value).cast::<c_void>()),
                size_of_val(value),
                None,
                None,
            )
        }
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: se inicializó en `new`.
        unsafe { DeleteProcThreadAttributeList(self.list()) }
    }
}

fn inheritable(
    source: &impl AsRawHandle,
    access: u32,
    options: DUPLICATE_HANDLE_OPTIONS,
) -> windows::core::Result<OwnedHandle> {
    let mut copy = HANDLE::default();
    // SAFETY: `source` está abierto; el duplicado queda con un solo dueño.
    unsafe {
        let this = GetCurrentProcess();
        DuplicateHandle(this, raw(source), this, &mut copy, access, true, options)?;
        Ok(OwnedHandle::from_raw_handle(copy.0))
    }
}

/// Los primeros 4 bytes de un dato del token de este proceso.
fn token_u32(class: TOKEN_INFORMATION_CLASS) -> windows::core::Result<u32> {
    // Seudohandle del token del proceso: no se cierra.
    let token = HANDLE(-4isize as *mut c_void);
    let mut size = 0;
    // SAFETY: sin búfer solo informa el tamaño; el error esperado se ignora.
    unsafe {
        let _ = GetTokenInformation(token, class, None, 0, &mut size);
    }
    // En `u64` para que las estructuras con punteros queden alineadas.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8).max(1)];
    let bytes = (buffer.len() * 8) as u32;
    // SAFETY: `bytes` es el tamaño real del búfer.
    unsafe {
        GetTokenInformation(
            token,
            class,
            Some(buffer.as_mut_ptr().cast()),
            bytes,
            &mut size,
        )?;
    }
    Ok(buffer[0] as u32)
}

/// Una ruta de Windows no puede contener comillas, y el argumento es fijo.
fn command_line(executable: &Path) -> OsString {
    let mut line = OsString::from("\"");
    line.push(executable);
    line.push("\" ");
    line.push(ARGUMENT);
    line
}

fn environment() -> Vec<u16> {
    let mut block = Vec::new();
    for name in ENVIRONMENT {
        if let Some(value) = std::env::var_os(name) {
            block.extend(name.encode_utf16());
            block.push(u16::from(b'='));
            block.extend(value.encode_wide().chain([0]));
        }
    }
    // El segundo cero cubre también el bloque vacío.
    block.extend([0, 0]);
    block
}

fn lock(mutex: &'static Mutex<()>) -> MutexGuard<'static, ()> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn raw(handle: &impl AsRawHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn failed(error: impl Into<io::Error>) -> Error {
    let error = error.into();
    tracing::warn!(%error, "extensión: no se pudo lanzar el proceso");
    Error::Failed(format!("no se pudo lanzar el proceso: {error}"))
}

fn not_contained(error: WinError) -> Error {
    let HRESULT(code) = error.code();
    tracing::warn!(code, %error, "extensión: no se pudo aislar el proceso");
    Error::NotContained
}
