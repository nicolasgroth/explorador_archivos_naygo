// Naygo — supervisor de lectores no cooperativos; sólo se invoca desde workers.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use naygo_core::{
    preview_wire::{self, Response},
    CancellationToken,
};
use std::{
    io,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

pub const ARGUMENT: &str = "--naygo-preview-reader-v1";
pub const ANIMATION_ARGUMENT: &str = "--naygo-preview-animation-v1";
#[path = "preview_animation_process.rs"]
mod animation;
pub use animation::{run as run_animation, run_with_limits as run_animation_with_limits};
pub const WALL_LIMIT: Duration = Duration::from_secs(5);
pub const MEMORY_LIMIT: usize = 192 * 1024 * 1024;

/// Memoria comprometida y espera máxima de un lector de imágenes.
#[derive(Clone, Copy, Debug)]
pub struct ReaderLimits {
    pub memory: usize,
    pub wall: Duration,
}

impl Default for ReaderLimits {
    fn default() -> Self {
        Self {
            memory: MEMORY_LIMIT,
            wall: WALL_LIMIT,
        }
    }
}

impl From<naygo_core::preview_policy::ImageCaps> for ReaderLimits {
    fn from(caps: naygo_core::preview_policy::ImageCaps) -> Self {
        Self {
            memory: caps.process_bytes,
            wall: caps.wall,
        }
    }
}

/// Called by the internal dispatcher only; suppresses OS fault dialogs, not user UI.
pub fn silent_reader_errors() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Diagnostics::Debug::*;
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    }
}

/// Verify containment after reading the bounded request, before parsing a file. A manually
/// launched internal mode without a supervisor must fail closed too.
pub fn reader_is_contained() -> bool {
    reader_contained(false, MEMORY_LIMIT)
}

/// `memory` es el tope que corresponde a este pedido: un Job más amplio no lo contiene.
pub fn animation_reader_is_contained(memory: usize) -> bool {
    reader_contained(true, memory)
}

fn reader_contained(animation: bool, memory: usize) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::System::JobObjects::*;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        let valid = unsafe {
            QueryInformationJobObject(
                None,
                JobObjectExtendedLimitInformation,
                &mut info as *mut _ as _,
                std::mem::size_of_val(&info) as u32,
                None,
            )
        }
        .is_ok();
        let required = JOB_OBJECT_LIMIT_PROCESS_MEMORY
            | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let cpu_valid = if animation {
            let mut rate = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION::default();
            unsafe {
                QueryInformationJobObject(
                    None,
                    JobObjectCpuRateControlInformation,
                    &mut rate as *mut _ as _,
                    std::mem::size_of_val(&rate) as u32,
                    None,
                )
                .is_ok()
                    && rate.ControlFlags
                        == (JOB_OBJECT_CPU_RATE_CONTROL_ENABLE
                            | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP)
                    && rate.Anonymous.CpuRate > 0
                    && rate.Anonymous.CpuRate <= 2000
            }
        } else {
            info.BasicLimitInformation
                .LimitFlags
                .contains(JOB_OBJECT_LIMIT_PROCESS_TIME)
                && info.BasicLimitInformation.PerProcessUserTimeLimit > 0
                && info.BasicLimitInformation.PerProcessUserTimeLimit <= 50_000_000
        };
        valid
            && cpu_valid
            && (info.BasicLimitInformation.LimitFlags & required) == required
            && info.ProcessMemoryLimit > 0
            && info.ProcessMemoryLimit <= memory
            && info.BasicLimitInformation.ActiveProcessLimit == 1
    }
    #[cfg(not(windows))]
    {
        let _ = animation;
        false
    }
}

#[derive(Debug)]
pub enum Error {
    Cancelled,
    Timeout,
    Failed,
}

/// Owns the child through confirmed exit, including every error path. Killing/reaping and
/// pipe joins occur on this supervisor worker, NEVER on the UI thread. Parent-owned Windows
/// Job kills the child if Naygo exits/crashes; no inherited job handle and no descendants.
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Lo que el ciclo de espera necesita de un hijo, sea cual sea la forma en que se lanzó.
pub(crate) trait Supervised {
    /// `None` mientras corre; al salir, si terminó con código 0.
    fn exited(&mut self) -> io::Result<Option<bool>>;
    /// Lo termina e informa si su salida quedó confirmada.
    fn stop(self) -> bool;
}

impl Supervised for Process {
    fn exited(&mut self) -> io::Result<Option<bool>> {
        Ok(self.0.try_wait()?.map(|status| status.success()))
    }
    fn stop(self) -> bool {
        drop(self);
        true
    }
}

/// Un lanzamiento con `Command` hereda todo handle heredable del proceso. Quien cree uno lo hace
/// y lo cierra con este candado tomado, para que no llegue a un hijo ajeno.
pub(crate) static SPAWN_LOCK: Mutex<()> = Mutex::new(());

fn spawn(command: &mut Command) -> io::Result<Child> {
    let _guard = SPAWN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    command.spawn()
}

#[derive(Debug)]
pub struct Output {
    pub response: Response,
    pub peak_committed_bytes: usize,
}

pub fn run(
    executable: &Path,
    request: Vec<u8>,
    token: &CancellationToken,
) -> Result<Output, Error> {
    run_with_limit(executable, &[ARGUMENT], request, token, WALL_LIMIT)
}

fn run_with_limit(
    executable: &Path,
    arguments: &[&str],
    request: Vec<u8>,
    token: &CancellationToken,
    limit: Duration,
) -> Result<Output, Error> {
    if token.is_cancelled() {
        return Err(Error::Cancelled);
    }
    if request.is_empty() || request.len() > preview_wire::REQUEST_MAX {
        return Err(Error::Failed);
    }
    let started = Instant::now();
    let mut command = Command::new(executable);
    command
        .args(arguments)
        .env("RAYON_NUM_THREADS", "1") // Decoder pools must not compete with navigation on every core.
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS. Preview is subordinate to navigation.
        command.creation_flags(0x08000000 | 0x00004000);
    }
    let mut process = Process(spawn(&mut command).map_err(|_| Error::Failed)?);
    // The child blocks reading its request until AFTER the limits are applied. Failure to
    // attach is fail-closed, not a silent fallback to unbounded in-process decoding.
    let job = Job::attach(&process.0).map_err(|_| Error::Failed)?;
    let mut input = process.0.stdin.take().ok_or(Error::Failed)?;
    // Geometry uses small scalar fields: buffer the pipe, not a second whole scene.
    let output =
        io::BufReader::with_capacity(64 * 1024, process.0.stdout.take().ok_or(Error::Failed)?);
    let send = move || preview_wire::write_request(&mut input, &request);
    supervise(process, &job, send, output, token, started, limit)
}

/// Envía el pedido, espera una única respuesta con salida limpia y termina al hijo en todos los
/// casos. `send` es dueño de la entrada del hijo: al terminar, la cierra.
pub(crate) fn supervise(
    mut process: impl Supervised,
    job: &Job,
    send: impl FnOnce() -> io::Result<()> + Send + 'static,
    mut output: impl io::Read + Send + 'static,
    token: &CancellationToken,
    started: Instant,
    limit: Duration,
) -> Result<Output, Error> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let pipe = std::thread::Builder::new()
        .name("naygo-preview-pipe".into())
        .spawn(move || {
            let result = (|| {
                send()?;
                let response = preview_wire::read_response(&mut output)?;
                // Exactly one response and EOF. Truncated/extra output is not accepted as success.
                let mut extra = [0];
                if output.read(&mut extra)? != 0 {
                    return Err(io::Error::other("extra preview output"));
                }
                Ok(response)
            })();
            let _ = tx.send(result);
        })
        .map_err(|_| Error::Failed)?;
    let result = loop {
        if token.is_cancelled() {
            break Err(Error::Cancelled);
        }
        if started.elapsed() >= limit {
            break Err(Error::Timeout);
        }
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(Ok(response)) => {
                // EOF precedes process exit by a short interval: still honor cancellation/deadline.
                loop {
                    match process.exited() {
                        Ok(Some(_)) => break,
                        Ok(None) if !token.is_cancelled() && started.elapsed() < limit => {
                            std::thread::sleep(Duration::from_millis(5));
                            continue;
                        }
                        _ => break,
                    }
                }
                if token.is_cancelled() {
                    break Err(Error::Cancelled);
                }
                if started.elapsed() >= limit {
                    break Err(Error::Timeout);
                }
                break match process.exited() {
                    Ok(Some(true)) => Ok(Output {
                        response,
                        peak_committed_bytes: job.peak(),
                    }),
                    _ => Err(Error::Failed),
                };
            }
            Ok(Err(_)) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                break Err(Error::Failed)
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    // Kill before join: neither a full stdin/stdout pipe nor a stuck parser can postpone Cancel.
    // Si el sistema no confirma la salida, el hilo queda suelto y termina junto con el hijo.
    if process.stop() {
        let _ = pipe.join();
    }
    result
}

/// Tiempo de CPU de un lector, en unidades de 100 ns.
#[cfg(windows)]
const CPU_LIMIT_100NS: i64 = 5 * 10_000_000;

#[cfg(windows)]
pub(crate) struct Job(windows::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Job {
    fn attach(child: &Child) -> io::Result<Self> {
        Self::attach_mode(child, false, MEMORY_LIMIT)
    }
    fn attach_mode(child: &Child, animation: bool, memory: usize) -> io::Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::HANDLE, System::JobObjects::AssignProcessToJobObject};
        let job = Self::create(animation, memory)?;
        // SAFETY: owned job handle and valid borrowed child handle.
        unsafe { AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle())) }
            .map_err(io::Error::other)?;
        Ok(job)
    }
    /// El Job con sus límites, todavía sin procesos.
    pub(crate) fn create(animation: bool, memory: usize) -> io::Result<Self> {
        use windows::Win32::System::JobObjects::*;
        // SAFETY: owned job handle, initialized limits and exact sizes.
        unsafe {
            let job = Self(CreateJobObjectW(None, None).map_err(io::Error::other)?);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            if !animation {
                info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_TIME;
            }
            info.BasicLimitInformation.ActiveProcessLimit = 1;
            info.BasicLimitInformation.PerProcessUserTimeLimit = CPU_LIMIT_100NS;
            info.ProcessMemoryLimit = memory;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                &info as *const _ as _,
                std::mem::size_of_val(&info) as u32,
            )
            .map_err(io::Error::other)?;
            if animation {
                // No cumulative CPU/wall cutoff for valid loops or pauses. Bound CPU rate instead;
                // the supervisor still kills a requested frame after five seconds without progress.
                let rate = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
                    ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE
                        | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
                    Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 { CpuRate: 2000 },
                };
                SetInformationJobObject(
                    job.0,
                    JobObjectCpuRateControlInformation,
                    &rate as *const _ as _,
                    std::mem::size_of_val(&rate) as u32,
                )
                .map_err(io::Error::other)?;
            }
            Ok(job)
        }
    }
    #[cfg(feature = "extensions")]
    pub(crate) fn handle(&self) -> windows::Win32::Foundation::HANDLE {
        self.0
    }
    /// Si los procesos del Job ya gastaron el tiempo de CPU permitido.
    #[cfg(feature = "extensions")]
    pub(crate) fn cpu_time_exhausted(&self) -> bool {
        use windows::Win32::System::JobObjects::*;
        let mut used = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: owned job handle, initialized output and exact size.
        unsafe {
            QueryInformationJobObject(
                Some(self.0),
                JobObjectBasicAccountingInformation,
                &mut used as *mut _ as _,
                std::mem::size_of_val(&used) as u32,
                None,
            )
        }
        .is_ok()
            && used.TotalUserTime >= CPU_LIMIT_100NS
    }
    fn peak(&self) -> usize {
        use windows::Win32::System::JobObjects::*;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        unsafe {
            QueryInformationJobObject(
                Some(self.0),
                JobObjectExtendedLimitInformation,
                &mut info as *mut _ as _,
                std::mem::size_of_val(&info) as u32,
                None,
            )
        }
        .map(|_| info.PeakProcessMemoryUsed)
        .unwrap_or(0)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    fn powershell() -> std::path::PathBuf {
        std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe")
    }
    fn probe(
        script: &str,
        bytes: Vec<u8>,
        token: &CancellationToken,
        limit: Duration,
    ) -> Result<Output, Error> {
        run_with_limit(
            &powershell(),
            &[
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                script,
            ],
            bytes,
            token,
            limit,
        )
    }
    #[test]
    fn timeout_kills_reader_even_with_full_stdin_pipe() {
        let started = Instant::now();
        let result = probe(
            "Start-Sleep -Seconds 30",
            vec![0; preview_wire::REQUEST_MAX],
            &CancellationToken::new(),
            Duration::from_millis(350),
        );
        assert!(matches!(result, Err(Error::Timeout)), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(4));
    }
    #[test]
    fn cancellation_kills_blocked_reader_and_releases_pipe() {
        let token = CancellationToken::new();
        let cancel = token.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            cancel.cancel();
        });
        let started = Instant::now();
        let result = probe(
            "Start-Sleep -Seconds 30",
            vec![0; preview_wire::REQUEST_MAX],
            &token,
            WALL_LIMIT,
        );
        thread.join().unwrap();
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(4));
    }
    /// Un hijo que Windows no logra terminar retiene su salida: el supervisor no lo espera.
    #[test]
    fn unconfirmed_exit_does_not_wait_for_the_pipe() {
        struct Immortal;
        impl Supervised for Immortal {
            fn exited(&mut self) -> io::Result<Option<bool>> {
                Ok(None)
            }
            fn stop(self) -> bool {
                false
            }
        }
        struct Blocked(std::sync::mpsc::Receiver<()>);
        impl io::Read for Blocked {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                // Con tope, para que un error se vea como falla y no como una prueba colgada.
                let _ = self.0.recv_timeout(Duration::from_secs(10));
                Ok(0)
            }
        }
        for cancel in [true, false] {
            let token = CancellationToken::new();
            let (release, blocked) = std::sync::mpsc::channel();
            let canceller = token.clone();
            let send = move || {
                if cancel {
                    canceller.cancel();
                }
                Ok(())
            };
            let job = Job::create(false, MEMORY_LIMIT).unwrap();
            let started = Instant::now();
            let limit = Duration::from_millis(if cancel { 5000 } else { 200 });
            let output = Blocked(blocked);
            let result = supervise(Immortal, &job, send, output, &token, started, limit);
            let elapsed = started.elapsed();
            // El hilo suelto sigue leyendo, y termina cuando la salida se cierra.
            assert!(release.send(()).is_ok());
            if cancel {
                assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
            } else {
                assert!(matches!(result, Err(Error::Timeout)), "{result:?}");
            }
            assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
        }
    }
    #[test]
    fn crash_and_truncated_response_fail_without_retry_loop() {
        for script in [
            "exit 7",
            "[Console]::OpenStandardOutput().Write([byte[]]@(78,71,80,49),0,4)",
        ] {
            let result = probe(script, vec![1], &CancellationToken::new(), WALL_LIMIT);
            assert!(matches!(result, Err(Error::Failed)), "{result:?}");
        }
    }
    #[test]
    fn job_limits_are_applied_and_closing_job_terminates_child() {
        use std::os::windows::process::CommandExt;
        use windows::Win32::System::JobObjects::*;
        let mut process = Process(
            Command::new(powershell())
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "Start-Sleep -Seconds 30",
                ])
                .creation_flags(0x08000000)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let job = Job::attach(&process.0).unwrap();
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        unsafe {
            QueryInformationJobObject(
                Some(job.0),
                JobObjectExtendedLimitInformation,
                &mut info as *mut _ as _,
                std::mem::size_of_val(&info) as u32,
                None,
            )
        }
        .unwrap();
        assert_eq!(info.ProcessMemoryLimit, MEMORY_LIMIT);
        assert_eq!(info.BasicLimitInformation.ActiveProcessLimit, 1);
        assert_eq!(
            info.BasicLimitInformation.PerProcessUserTimeLimit,
            50_000_000
        );
        drop(job);
        let deadline = Instant::now() + Duration::from_secs(3);
        while process.0.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn rejects_cancelled_or_oversized_requests_without_spawning() {
        let token = CancellationToken::new();
        token.cancel();
        assert!(matches!(
            run(Path::new("missing.exe"), vec![1], &token),
            Err(Error::Cancelled)
        ));
        assert!(matches!(
            run(
                Path::new("missing.exe"),
                vec![0; preview_wire::REQUEST_MAX + 1],
                &CancellationToken::new()
            ),
            Err(Error::Failed)
        ));
    }

    #[test]
    fn memory_limit_rejects_large_allocation_in_real_child() {
        // A valid response is emitted ONLY when allocation fails under the job limit.
        // No baseline allocates 384 MiB without containment and no user file is touched.
        let script = "try { $a = [byte[]]::new(402653184); exit 9 } catch { [Console]::OpenStandardOutput().Write([byte[]]@(78,71,80,49,4,0,0,0,0,0,0,0,0,7,0,0,0,108,105,109,105,116,101,100),0,24) }";
        let output = probe(script, vec![1], &CancellationToken::new(), WALL_LIMIT).unwrap();
        assert_eq!(output.response, Response::Message("limited".into()));
        assert!(output.peak_committed_bytes > 0 && output.peak_committed_bytes <= MEMORY_LIMIT);
    }

    #[test]
    fn cpu_budget_terminates_busy_reader_before_wall_deadline() {
        let started = Instant::now();
        let result = probe(
            "while ($true) {}",
            vec![1],
            &CancellationToken::new(),
            Duration::from_secs(20),
        );
        assert!(matches!(result, Err(Error::Failed)), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}
#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(not(windows))]
pub(crate) struct Job;
#[cfg(not(windows))]
impl Job {
    // Naygo's isolated decoder currently requires Windows resource containment.
    fn attach_mode(child: &Child, _: bool, _: usize) -> io::Result<Self> {
        Self::attach(child)
    }
    fn attach(_: &Child) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Windows preview job required",
        ))
    }
    fn peak(&self) -> usize {
        0
    }
}
