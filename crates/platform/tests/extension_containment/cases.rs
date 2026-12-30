// Naygo — casos de contención y el ejecutor que los corre de a uno.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::child;
use naygo_core::{preview_wire::Response, CancellationToken};
use naygo_platform::{
    extension_process::{self, Error, Launch},
    preview_process::{self, Output, MEMORY_LIMIT},
};
use std::{
    fs::File,
    io::{ErrorKind, Read},
    net::{TcpListener, TcpStream},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    sync::Barrier,
    time::{Duration, Instant},
};
use windows::Win32::Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT};

const NO_WINDOW: u32 = 0x0800_0000;

macro_rules! cases {
    ($($name:ident),* $(,)?) => { [$((stringify!($name), $name as fn())),*] };
}

/// Corre los casos cuyo nombre contiene el primer argumento que no sea una opción.
pub fn run_all(arguments: &[String]) -> ExitCode {
    let filter = arguments.iter().find(|a| !a.starts_with('-'));
    let cases = cases![
        child_is_contained,
        child_receives_the_module,
        child_reads_the_delivered_file,
        child_cannot_open_the_file_by_path,
        child_cannot_write_through_the_handle,
        child_cannot_connect_to_loopback,
        child_cannot_spawn,
        child_does_not_see_the_environment,
        memory_over_the_limit_fails,
        infinite_loop_is_a_timeout,
        cpu_limit_is_a_timeout,
        cancel_kills_the_child,
        cancel_kills_a_child_that_does_not_read,
        death_of_the_parent_kills_the_child,
        without_container_it_refuses,
        a_job_alone_is_not_enough,
        only_expected_handles_are_inherited,
        file_can_be_deleted_while_reading,
        parallel_launches_share_the_profile,
        readers_do_not_retain_the_pipes,
        large_image_arrives_complete,
        unexpected_answers_fail_with_a_reason,
        silent_death_reports_the_exit_code,
        child_that_dies_before_the_module_is_not_a_failure,
        child_that_never_gets_ready_is_not_a_timeout,
        a_slow_start_does_not_use_up_the_time_of_the_module,
        reasons_from_the_child_arrive_clean,
        unreadable_file_is_not_a_failure,
        message_that_imitates_a_reason_is_a_message,
        missing_executable_is_not_a_failure,
        profile_can_be_removed_twice,
    ];
    let mut failed = Vec::new();
    let mut ran = 0;
    for (name, case) in cases {
        if filter.is_some_and(|filter| !name.contains(filter.as_str())) {
            continue;
        }
        ran += 1;
        let started = Instant::now();
        let ok = std::panic::catch_unwind(case).is_ok();
        let result = if ok { "ok" } else { "FAILED" };
        println!(
            "test {name} ... {result} ({} ms)",
            started.elapsed().as_millis()
        );
        if !ok {
            failed.push(name);
        }
    }
    if ran > 0 {
        if let Err(error) = extension_process::remove_profile() {
            println!("no se pudo borrar el perfil: {error}");
            failed.push("remove_profile");
        }
    }
    println!("\n{ran} casos, {} con error {failed:?}", failed.len());
    ExitCode::from(u8::from(!failed.is_empty()))
}

/// Un archivo propio de la prueba, con su carpeta.
struct Scratch {
    dir: tempfile::TempDir,
    path: PathBuf,
}

impl Scratch {
    fn new(content: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ñandú propio.txt");
        std::fs::write(&path, content).unwrap();
        Self { dir, path }
    }

    fn open(&self) -> File {
        extension_process::open_file(&self.path, &CancellationToken::new())
            .unwrap()
            .0
    }

    /// Copia con nombre único, para encontrar al hijo en la lista de procesos.
    fn executable(&self) -> PathBuf {
        self.executable_named("naygo-ext-")
    }

    fn executable_named(&self, prefix: &str) -> PathBuf {
        let name = format!("{prefix}{}-{}.exe", std::process::id(), nanos());
        let path = self.dir.path().join(name);
        std::fs::copy(executable(), &path).unwrap();
        path
    }
}

fn nanos() -> u128 {
    let now = std::time::SystemTime::now();
    now.duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

fn executable() -> PathBuf {
    std::env::current_exe().unwrap()
}

fn launch(
    executable: &Path,
    request: &str,
    file: File,
    token: &CancellationToken,
) -> Result<Output, Error> {
    let launch = Launch {
        executable,
        request: request.as_bytes().to_vec(),
        module: vec![1],
        file,
    };
    extension_process::run(launch, token)
}

fn ask(request: &str, file: File) -> Result<Output, Error> {
    launch(&executable(), request, file, &CancellationToken::new())
}

fn answer(request: &str, file: File) -> String {
    text(ask(request, file).unwrap().response)
}

fn text(response: Response) -> String {
    match response {
        Response::Text { text, .. } => text,
        other => panic!("respuesta inesperada: {other:?}"),
    }
}

fn is_running(executable: &Path) -> bool {
    let name = executable.file_name().unwrap().to_str().unwrap();
    let output = Command::new("tasklist")
        .args(["/NH", "/FO", "CSV", "/FI", &format!("IMAGENAME eq {name}")])
        .creation_flags(NO_WINDOW)
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8_lossy(&output.stdout).contains(name)
}

fn wait_until(what: &str, limit: Duration, condition: impl Fn() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(started.elapsed() < limit, "no pasó a tiempo: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn child_is_contained() {
    assert_eq!(
        answer("containment", Scratch::new("x").open()),
        format!("accepted=true container=1 capabilities=0 memory={MEMORY_LIMIT} processes=1")
    );
}

fn child_receives_the_module() {
    let module = vec![3; naygo_core::extension_wire::MODULE_MAX];
    let expected = (3 * module.len()).to_string();
    let output = extension_process::run(
        Launch {
            executable: &executable(),
            request: b"module".to_vec(),
            module,
            file: Scratch::new("x").open(),
        },
        &CancellationToken::new(),
    );
    assert_eq!(text(output.unwrap().response), expected);
}

fn child_reads_the_delivered_file() {
    let content = "línea con ñ y 中\r\n".repeat(20_000);
    assert!(answer("read", Scratch::new(&content).open()) == content);
}

fn child_cannot_open_the_file_by_path() {
    let scratch = Scratch::new("secreto");
    let request = format!("open\n{}", scratch.path.display());
    // 5 es «acceso denegado»: otro motivo no probaría la barrera.
    assert_eq!(answer(&request, scratch.open()), "error 5");
}

fn child_cannot_write_through_the_handle() {
    let scratch = Scratch::new("intacto");
    // Se entrega con permiso de escritura a propósito: quitarlo es tarea del lanzador.
    let file = File::options()
        .read(true)
        .write(true)
        .open(&scratch.path)
        .unwrap();
    assert_eq!(answer("write", file), "error 5");
    assert_eq!(std::fs::read_to_string(&scratch.path).unwrap(), "intacto");
}

fn child_cannot_connect_to_loopback() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    TcpStream::connect_timeout(&address, Duration::from_secs(5)).expect("control desde afuera");
    listener.accept().expect("la conexión del control");
    listener.set_nonblocking(true).unwrap();
    let request = format!("connect\n{}", address.port());
    let result = answer(&request, Scratch::new("x").open());
    println!("  conexión: {result}");
    assert!(result.starts_with("error"), "{result}");
    let received = listener.accept();
    assert!(
        matches!(&received, Err(e) if e.kind() == ErrorKind::WouldBlock),
        "{received:?}"
    );
}

fn child_cannot_spawn() {
    assert!(
        child::shell().status().unwrap().success(),
        "control desde afuera"
    );
    // 1816 es la cuota del Job: cualquier otro motivo no probaría la barrera.
    assert_eq!(answer("spawn", Scratch::new("x").open()), "error 1816");
}

fn child_does_not_see_the_environment() {
    std::env::set_var("NAYGO_TEST_SECRET", "1");
    let names = answer("environment", Scratch::new("x").open());
    std::env::remove_var("NAYGO_TEST_SECRET");
    println!("  entorno: {names}");
    for name in ["NAYGO_TEST_SECRET", "USERPROFILE", "USERNAME", "PATH"] {
        let seen = names.split(',').any(|seen| seen.eq_ignore_ascii_case(name));
        assert!(!seen, "{name} en {names}");
    }
}

fn memory_over_the_limit_fails() {
    let output = ask("allocate", Scratch::new("x").open()).unwrap();
    let peak = output.peak_committed_bytes;
    assert_eq!(text(output.response), "sin memoria");
    assert!(peak > 0 && peak <= MEMORY_LIMIT, "{peak}");
}

fn infinite_loop_is_a_timeout() {
    let scratch = Scratch::new("x");
    let executable = scratch.executable();
    let started = Instant::now();
    let result = launch(
        &executable,
        "loop",
        scratch.open(),
        &CancellationToken::new(),
    );
    let elapsed = started.elapsed();
    assert!(matches!(result, Err(Error::Timeout)), "{result:?}");
    assert!(elapsed < Duration::from_secs(7), "{elapsed:?}");
    assert!(!is_running(&executable));
}

/// Con cuatro hilos, el tope de CPU del Job corta antes que el plazo.
fn cpu_limit_is_a_timeout() {
    let started = Instant::now();
    let result = ask("loop-in-threads", Scratch::new("x").open());
    println!("  corte de CPU: {} ms", started.elapsed().as_millis());
    assert!(matches!(result, Err(Error::Timeout)), "{result:?}");
}

fn cancel_kills_the_child() {
    let scratch = Scratch::new("x");
    let executable = scratch.executable();
    let token = CancellationToken::new();
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let result = launch(&executable, "sleep", scratch.open(), &token);
            (result, Instant::now())
        });
        wait_until("que el hijo arranque", Duration::from_secs(4), || {
            is_running(&executable)
        });
        let cancelled = Instant::now();
        token.cancel();
        let (result, ended) = worker.join().unwrap();
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        let elapsed = ended.duration_since(cancelled);
        println!("  cancelar: {} ms", elapsed.as_millis());
        assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    });
    assert!(!is_running(&executable));
}

/// Con un módulo que supera lo que la tubería guarda, y un hijo que sigue vivo sin contestar.
fn cancel_kills_a_child_that_does_not_read() {
    let scratch = Scratch::new("x");
    let executable = scratch.executable_named(child::DEAF);
    let token = CancellationToken::new();
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let launch = Launch {
                executable: &executable,
                request: b"read".to_vec(),
                module: vec![1; naygo_core::extension_wire::MODULE_MAX],
                file: scratch.open(),
            };
            (extension_process::run(launch, &token), Instant::now())
        });
        wait_until("que el hijo arranque", Duration::from_secs(4), || {
            is_running(&executable)
        });
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !worker.is_finished(),
            "el lanzamiento terminó antes de cancelar"
        );
        let cancelled = Instant::now();
        token.cancel();
        let (result, ended) = worker.join().unwrap();
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        let elapsed = ended.duration_since(cancelled);
        assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    });
    assert!(!is_running(&executable));
}

fn death_of_the_parent_kills_the_child() {
    let scratch = Scratch::new("x");
    let child = scratch.executable();
    let mut parent = Command::new(executable())
        .arg(child::SUPERVISE)
        .arg(&child)
        .creation_flags(NO_WINDOW)
        .spawn()
        .unwrap();
    let started = Instant::now();
    while !is_running(&child) && started.elapsed() < Duration::from_secs(4) {}
    let alive = is_running(&child);
    parent.kill().unwrap();
    parent.wait().unwrap();
    assert!(alive, "el hijo no alcanzó a arrancar");
    wait_until("que muera el hijo", Duration::from_secs(3), || {
        !is_running(&child)
    });
}

fn without_container_it_refuses() {
    // La entrada queda abierta y vacía: si el hijo intentara leer el pedido, no saldría.
    let mut child = Command::new(executable())
        .arg(extension_process::ARGUMENT)
        .creation_flags(NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > Duration::from_secs(10) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("el hijo se quedó esperando el pedido");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.code(), Some(i32::from(child::REFUSED)));
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut output)
        .unwrap();
    assert!(output.is_empty());
}

fn a_job_alone_is_not_enough() {
    let token = CancellationToken::new();
    let output = preview_process::run(&executable(), b"containment".to_vec(), &token).unwrap();
    assert_eq!(text(output.response), "job=true accepted=false");
}

fn only_expected_handles_are_inherited() {
    let other = Scratch::new("de otra parte de Naygo");
    let file = File::open(&other.path).unwrap();
    let handle = HANDLE(file.as_raw_handle());
    // SAFETY: `file` mantiene abierto el handle.
    unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }.unwrap();
    let value = (handle.0 as usize).to_string();

    let control = Command::new(executable())
        .args([child::READ_HANDLE, &value])
        .creation_flags(NO_WINDOW)
        .output()
        .unwrap();
    let control = String::from_utf8(control.stdout).unwrap();
    assert_eq!(control, "de otra parte de Naygo", "control sin aislamiento");

    let request = format!("handle\n{value}");
    let result = answer(&request, Scratch::new("propio").open());
    println!("  handle ajeno: {result}");
    assert!(!result.contains("otra parte"), "{result}");
}

fn file_can_be_deleted_while_reading() {
    let content = "0123456789".repeat(50_000);
    let scratch = Scratch::new(&content);
    let executable = scratch.executable();
    std::thread::scope(|scope| {
        let file = scratch.open();
        let token = CancellationToken::new();
        let executable = &executable;
        let worker =
            scope.spawn(move || launch(executable, "read-after-delete", file, &token).unwrap());
        // El hijo tiene el archivo desde que existe, y no sigue leyendo hasta verlo borrado.
        wait_until("que el hijo arranque", Duration::from_secs(4), || {
            is_running(executable)
        });
        std::fs::remove_file(&scratch.path).unwrap();
        assert!(text(worker.join().unwrap().response) == content);
    });
}

fn parallel_launches_share_the_profile() {
    // Sin perfil, para que además compitan por crearlo.
    extension_process::remove_profile().unwrap();
    let barrier = Barrier::new(4);
    std::thread::scope(|scope| {
        for n in 0..4 {
            let barrier = &barrier;
            scope.spawn(move || {
                let content = format!("archivo {n}");
                let scratch = Scratch::new(&content);
                barrier.wait();
                for _ in 0..5 {
                    assert_eq!(answer("read", scratch.open()), content);
                }
            });
        }
    });
}

/// Un lector lanzado a la vez no debe quedarse con la salida del hijo: este terminaría y aun así
/// habría que esperar al lector.
fn readers_do_not_retain_the_pipes() {
    let readers = CancellationToken::new();
    let slowest = std::thread::scope(|scope| {
        let spawner = scope.spawn(|| {
            for _ in 0..40 {
                scope.spawn(|| {
                    let _ = preview_process::run(&executable(), b"sleep".to_vec(), &readers);
                });
                std::thread::sleep(Duration::from_millis(25));
            }
        });
        let mut slowest = Duration::ZERO;
        while !spawner.is_finished() {
            let started = Instant::now();
            let result = ask("read", Scratch::new("x").open());
            slowest = slowest.max(started.elapsed());
            if result.is_err() {
                readers.cancel();
            }
            assert_eq!(text(result.unwrap().response), "x");
        }
        readers.cancel();
        slowest
    });
    println!("  el más lento: {} ms", slowest.as_millis());
    assert!(slowest < child::READER_SLEEP * 3 / 4, "{slowest:?}");
}

fn large_image_arrives_complete() {
    let started = Instant::now();
    let output = ask("large-image", Scratch::new("x").open()).unwrap();
    println!("  imagen de 16 MiB: {} ms", started.elapsed().as_millis());
    let Response::Image {
        width,
        height,
        rgba,
    } = output.response
    else {
        panic!("no es una imagen")
    };
    assert_eq!((width, height), (2048, 2048));
    assert!(rgba.len() == 2048 * 2048 * 4 && rgba.iter().all(|&byte| byte == 7));
}

fn failure(request: &str) -> String {
    match ask(request, Scratch::new("x").open()) {
        Err(Error::Failed(reason)) => reason,
        other => panic!("{request}: {other:?}"),
    }
}

fn unexpected_answers_fail_with_a_reason() {
    for (request, reason) in [
        ("styled", "respuesta de un tipo no permitido"),
        (
            "exit-after-answer",
            "respondió, pero terminó con código 0x1",
        ),
        ("garbage", "respuesta inválida; el proceso seguía en marcha"),
        (
            "huge-reason",
            "respuesta inválida; el proceso seguía en marcha",
        ),
    ] {
        assert_eq!(failure(request), reason, "{request}");
    }
}

fn silent_death_reports_the_exit_code() {
    // Varias veces: el código no puede ser a ratos el de quien lo termina.
    for _ in 0..10 {
        assert_eq!(
            failure("exit-silently"),
            "sin respuesta; el proceso terminó con código 0x7"
        );
    }
    assert_eq!(
        failure("abort"),
        "sin respuesta; el proceso terminó con código 0xc0000409"
    );
}

fn not_contained(result: Result<Output, Error>) -> String {
    match result {
        Err(Error::NotContained(reason)) => reason,
        other => panic!("{other:?}"),
    }
}

/// Como cuando a Windows le falta una DLL, o si `receive` se niega.
fn child_that_dies_before_the_module_is_not_a_failure() {
    let scratch = Scratch::new("x");
    let executable = scratch.executable_named(child::STILLBORN);
    // El segundo no cabe en la tubería: también falla el envío.
    for size in [1, naygo_core::extension_wire::MODULE_MAX] {
        let launch = Launch {
            executable: &executable,
            request: b"read".to_vec(),
            module: vec![1; size],
            file: scratch.open(),
        };
        let reason = not_contained(extension_process::run(launch, &CancellationToken::new()));
        assert!(reason.ends_with("código 0xc0000135"), "{size}: {reason}");
    }
    // `receive` rechaza lo que no es un archivo en disco.
    let reason = not_contained(ask("read", File::open(r"\\.\NUL").unwrap()));
    assert!(reason.ends_with("código 0x1"), "{reason}");

    // Con el módulo ya en marcha, el mismo código es una falla suya.
    assert_eq!(
        failure("exit-like-the-loader"),
        "sin respuesta; el proceso terminó con código 0xc0000135"
    );
}

fn child_that_never_gets_ready_is_not_a_timeout() {
    let scratch = Scratch::new("x");
    let executable = scratch.executable_named(child::DEAF);
    let token = CancellationToken::new();
    not_contained(launch(&executable, "read", scratch.open(), &token));
    assert!(!is_running(&executable));
}

fn a_slow_start_does_not_use_up_the_time_of_the_module() {
    let scratch = Scratch::new("x");
    let executable = scratch.executable_named(child::SLOW);
    let token = CancellationToken::new();
    let result = launch(&executable, "nap", scratch.open(), &token);
    assert_eq!(text(result.unwrap().response), "despertó");

    // Sigue habiendo un máximo: lo que tardó en partir y los 5 s del módulo.
    let started = Instant::now();
    let result = launch(&executable, "sleep", scratch.open(), &token);
    let elapsed = started.elapsed();
    println!(
        "  partida lenta y módulo sin fin: {} ms",
        elapsed.as_millis()
    );
    assert!(matches!(result, Err(Error::Timeout)), "{result:?}");
    let expected = child::NAP + preview_process::WALL_LIMIT;
    assert!(
        elapsed >= expected && elapsed < expected + Duration::from_secs(2),
        "{elapsed:?}"
    );
    assert!(!is_running(&executable));
}

fn reasons_from_the_child_arrive_clean() {
    assert_eq!(failure("reason"), "módulo inválido: ñ");
    // Escrito sin pasar por la limpieza del hijo.
    let reason = failure("hostile-reason");
    assert!(reason.starts_with("ab"), "{reason}");
    assert_eq!(reason.chars().count(), 200, "{reason}");
}

fn unreadable_file_is_not_a_failure() {
    let result = ask("unreadable", Scratch::new("x").open());
    assert!(
        matches!(&result, Err(Error::Unreadable(reason)) if reason == "red caída"),
        "{result:?}"
    );
}

fn message_that_imitates_a_reason_is_a_message() {
    let output = ask("imitation", Scratch::new("x").open()).unwrap();
    assert_eq!(
        output.response,
        Response::Message("NGXF\u{2}\u{4}\0\0\0hola".into())
    );
}

fn missing_executable_is_not_a_failure() {
    let scratch = Scratch::new("x");
    let missing = scratch.dir.path().join("no-existe.exe");
    let result = launch(&missing, "read", scratch.open(), &CancellationToken::new());
    assert!(matches!(result, Err(Error::NotContained(_))), "{result:?}");
}

fn profile_can_be_removed_twice() {
    ask("read", Scratch::new("x").open()).unwrap();
    extension_process::remove_profile().unwrap();
    extension_process::remove_profile().unwrap();
    assert_eq!(answer("read", Scratch::new("x").open()), "x");
}
