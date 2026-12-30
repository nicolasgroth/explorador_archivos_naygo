// Naygo — lo que intenta el proceso aislado en las pruebas de contención.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use naygo_core::{
    extension_wire::{self, Failure},
    preview_wire,
    preview_wire::Response,
    CancellationToken,
};
use naygo_platform::{extension_process, preview_process};
use std::{
    fs::File,
    hint::black_box,
    io::{self, Read, Seek, Write},
    net::{Ipv4Addr, TcpStream},
    os::windows::{
        io::{AsRawHandle, FromRawHandle},
        process::CommandExt,
    },
    path::Path,
    process::{Command, ExitCode, Stdio},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HANDLE, STATUS_INVALID_HANDLE},
    Security::{
        GetTokenInformation, TokenCapabilities, TokenIsAppContainer, TOKEN_INFORMATION_CLASS,
    },
    Storage::FileSystem::{FileStandardInfo, GetFileInformationByHandleEx, FILE_STANDARD_INFO},
    System::{
        Diagnostics::Debug::{
            AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
            EXCEPTION_POINTERS,
        },
        JobObjects::{
            JobObjectExtendedLimitInformation, QueryInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        },
    },
};

/// Salida del hijo cuando `receive` se niega.
pub const REFUSED: u8 = 3;
/// Lanza un hijo aislado que no termina, para probar qué pasa si este proceso muere.
pub const SUPERVISE: &str = "--supervise";
/// Lee por un handle heredado, sin aislamiento: el control de `only_expected_handles…`.
pub const READ_HANDLE: &str = "--read-handle";
/// Si su nombre empieza así, el ejecutable aislado nunca lee su entrada.
pub const DEAF: &str = "naygo-deaf-";
/// Y si empieza así, termina sin recibir nada, con el código de una DLL que falta.
pub const STILLBORN: &str = "naygo-stillborn-";
/// Y si empieza así, tarda en recibir el pedido, como con un antivirus que revisa el ejecutable.
pub const SLOW: &str = "naygo-slow-";
/// Lo que tarda ese, y lo que tarda el módulo de «nap»: juntos no caben en el plazo de uno. Cada uno deja
/// tiempo de sobra para lanzar el ejecutable en un equipo cargado.
pub const NAP: Duration = Duration::from_millis(2600);
const DLL_NOT_FOUND: u32 = 0xc000_0135;
/// Cuánto vive un lector normal que no contesta.
pub const READER_SLEEP: Duration = Duration::from_secs(3);

/// `None` si los argumentos no son de un hijo.
pub fn dispatch(arguments: &[String]) -> Option<ExitCode> {
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    preview_process::silent_reader_errors();
    match arguments[..] {
        [extension_process::ARGUMENT] => Some(contained()),
        [preview_process::ARGUMENT] => Some(reader()),
        [SUPERVISE, executable] => Some(supervise(Path::new(executable))),
        [READ_HANDLE, value] => {
            print!("{}", read_handle(value));
            Some(ExitCode::SUCCESS)
        }
        _ => None,
    }
}

fn contained() -> ExitCode {
    let executable = std::env::current_exe().unwrap();
    let name = executable.file_name().unwrap().to_str().unwrap();
    if name.starts_with(STILLBORN) {
        std::process::exit(DLL_NOT_FOUND as i32);
    }
    if name.starts_with(DEAF) {
        std::thread::sleep(Duration::from_secs(60));
        return ExitCode::FAILURE;
    }
    if name.starts_with(SLOW) {
        std::thread::sleep(NAP);
    }
    let received = match extension_process::receive() {
        Ok(received) => received,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return REFUSED.into(),
        Err(_) => return ExitCode::FAILURE,
    };
    let request = String::from_utf8(received.request).unwrap();
    let (case, value) = request.split_once('\n').unwrap_or((&request, ""));
    match case {
        "large-image" => answer(&Response::Image {
            width: 2048,
            height: 2048,
            rgba: vec![7; 2048 * 2048 * 4],
        }),
        "styled" => answer(&Response::StyledText {
            text: String::new(),
            truncated: false,
            bytes_read: None,
            lines: vec![],
        }),
        "exit-after-answer" => {
            answer(&text("bien"));
            return ExitCode::FAILURE;
        }
        "exit-silently" => return 7.into(),
        "exit-like-the-loader" => std::process::exit(DLL_NOT_FOUND as i32),
        "abort" => std::process::abort(),
        "garbage" => raw_and_wait(b"NGP1\x63 basura de sobra"),
        "huge-reason" => raw_and_wait(b"NGXF\x01\xff\xff\xff\xff"),
        "reason" => fail(&Failure::Extension("módulo inválido: ñ\n".into())),
        "unreadable" => fail(&Failure::Unreadable("red caída\n".into())),
        "hostile-reason" => {
            let reason = format!("a\n\u{202e}b{}", "x".repeat(1000));
            let mut bytes = b"NGXF\x01".to_vec();
            bytes.extend((reason.len() as u32).to_le_bytes());
            bytes.extend(reason.as_bytes());
            io::stdout().write_all(&bytes).unwrap();
        }
        "imitation" => answer(&Response::Message("NGXF\u{2}\u{4}\0\0\0hola".into())),
        _ => answer(&text(attempt(case, value, received.file, &received.module))),
    }
    ExitCode::SUCCESS
}

/// Escribe algo que no es una respuesta y sigue vivo.
fn raw_and_wait(bytes: &[u8]) {
    let mut output = io::stdout().lock();
    output.write_all(bytes).unwrap();
    output.flush().unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

fn attempt(case: &str, value: &str, mut file: File, module: &[u8]) -> String {
    match case {
        "containment" => containment(),
        "module" => module
            .iter()
            .map(|&b| u64::from(b))
            .sum::<u64>()
            .to_string(),
        "environment" => std::env::vars()
            .map(|(name, _)| name)
            .collect::<Vec<_>>()
            .join(","),
        "read" => read_all(&mut file),
        "open" => outcome(File::open(value)),
        "write" => outcome(file.write_all(b"alterado")),
        "connect" => {
            let port = value.parse().unwrap();
            let address = (Ipv4Addr::LOCALHOST, port).into();
            outcome(TcpStream::connect_timeout(&address, Duration::from_secs(1)))
        }
        "spawn" => outcome(shell().status()),
        "allocate" => allocate(384 << 20),
        "handle" => {
            survive_invalid_handles();
            read_handle(value)
        }
        "read-after-delete" => read_after_delete(file),
        "loop" => burn(),
        "loop-in-threads" => {
            for _ in 0..3 {
                std::thread::spawn(|| -> String { burn() });
            }
            burn()
        }
        "nap" => {
            std::thread::sleep(NAP);
            "despertó".into()
        }
        "sleep" => {
            std::thread::sleep(Duration::from_secs(60));
            String::new()
        }
        _ => panic!("caso desconocido: {case}"),
    }
}

/// Un lector normal, con Job y sin AppContainer.
fn reader() -> ExitCode {
    let request = preview_wire::read_request(&mut io::stdin().lock()).unwrap();
    if request == b"sleep" {
        std::thread::sleep(READER_SLEEP);
        return ExitCode::FAILURE;
    }
    let in_job = preview_process::reader_is_contained();
    let accepted = extension_process::is_contained();
    answer(&text(format!("job={in_job} accepted={accepted}")));
    ExitCode::SUCCESS
}

fn supervise(executable: &Path) -> ExitCode {
    let _ = extension_process::run(
        extension_process::Launch {
            executable,
            request: b"sleep".to_vec(),
            module: vec![1],
            file: File::open(executable).unwrap(),
        },
        &CancellationToken::new(),
    );
    ExitCode::SUCCESS
}

/// El mismo programa que intenta lanzar el hijo; afuera funciona.
pub fn shell() -> Command {
    let root = std::env::var_os("SystemRoot").unwrap();
    let mut command = Command::new(Path::new(&root).join(r"System32\cmd.exe"));
    command
        .args(["/d", "/c", "exit 0"])
        .creation_flags(0x0800_0000)
        // Sin `Stdio::null`: abrir `NUL` ya falla en el contenedor y taparía el motivo real.
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    command
}

fn answer(response: &Response) {
    preview_wire::write_response(&mut io::stdout().lock(), response).unwrap();
}

fn fail(failure: &Failure) {
    extension_wire::write_failure(&mut io::stdout().lock(), failure).unwrap();
}

fn text(text: impl Into<String>) -> Response {
    Response::Text {
        text: text.into(),
        truncated: false,
        bytes_read: None,
    }
}

/// `ok`, o el código de Windows que lo impidió.
fn outcome<T>(result: io::Result<T>) -> String {
    match result {
        Ok(_) => "ok".into(),
        Err(error) => match error.raw_os_error() {
            Some(code) => format!("error {code}"),
            None => format!("error {:?}", error.kind()),
        },
    }
}

fn read_all(file: &mut File) -> String {
    let mut text = String::new();
    match file.read_to_string(&mut text) {
        Ok(_) => text,
        Err(error) => outcome::<()>(Err(error)),
    }
}

/// En un AppContainer, usar un handle inválido termina el proceso. Aquí se necesita el error.
fn survive_invalid_handles() {
    unsafe extern "system" fn resume(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows entrega punteros válidos durante el aviso.
        let code = unsafe { (*(*info).ExceptionRecord).ExceptionCode };
        if code == STATUS_INVALID_HANDLE {
            EXCEPTION_CONTINUE_EXECUTION
        } else {
            EXCEPTION_CONTINUE_SEARCH
        }
    }
    // SAFETY: `resume` vive tanto como el proceso.
    let handler = unsafe { AddVectoredExceptionHandler(1, Some(resume)) };
    assert!(!handler.is_null());
}

/// Lo que se alcanza por un valor de handle que nadie anunció.
fn read_handle(value: &str) -> String {
    let value: usize = value.parse().unwrap();
    // SAFETY: si el valor no es de este proceso, leer solo falla; no se cierra algo ajeno.
    let mut file = std::mem::ManuallyDrop::new(unsafe { File::from_raw_handle(value as _) });
    match file.rewind() {
        Ok(()) => read_all(&mut file),
        Err(error) => outcome::<()>(Err(error)),
    }
}

fn read_after_delete(mut file: File) -> String {
    let mut start = vec![0; 1000];
    file.read_exact(&mut start).unwrap();
    let started = Instant::now();
    while !deleted(&file) {
        if started.elapsed() > Duration::from_secs(4) {
            return "nadie lo borró".into();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    String::from_utf8(start).unwrap() + &read_all(&mut file)
}

fn deleted(file: &File) -> bool {
    let mut info = FILE_STANDARD_INFO::default();
    // SAFETY: handle abierto y búfer del tamaño exacto.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileStandardInfo,
            (&mut info as *mut FILE_STANDARD_INFO).cast(),
            size_of::<FILE_STANDARD_INFO>() as u32,
        )
    }
    .unwrap();
    info.DeletePending || info.NumberOfLinks == 0
}

fn allocate(bytes: usize) -> String {
    let mut memory: Vec<u8> = Vec::new();
    if memory.try_reserve_exact(bytes).is_err() {
        return "sin memoria".into();
    }
    memory.resize(bytes, 1);
    black_box(&memory);
    "reservó".into()
}

fn burn() -> ! {
    let mut n = 0u64;
    loop {
        n = black_box(n.wrapping_add(1));
    }
}

/// Lee las barreras del propio proceso sin pasar por el código que se prueba.
fn containment() -> String {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: búfer inicializado y del tamaño exacto.
    unsafe {
        QueryInformationJobObject(
            None,
            JobObjectExtendedLimitInformation,
            (&mut limits as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
            None,
        )
    }
    .unwrap();
    format!(
        "accepted={} container={} capabilities={} memory={} processes={}",
        extension_process::is_contained(),
        token(TokenIsAppContainer),
        token(TokenCapabilities),
        limits.ProcessMemoryLimit,
        limits.BasicLimitInformation.ActiveProcessLimit,
    )
}

fn token(class: TOKEN_INFORMATION_CLASS) -> u32 {
    let mut buffer = [0u64; 64];
    let mut size = 0;
    // SAFETY: -4 es el seudohandle del token propio; el tamaño informado es el del búfer.
    unsafe {
        GetTokenInformation(
            HANDLE(-4isize as _),
            class,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut size,
        )
    }
    .unwrap();
    buffer[0] as u32
}
