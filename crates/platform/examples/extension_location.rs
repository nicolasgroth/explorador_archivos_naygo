// Naygo — comprueba el proceso aislado de extensiones desde una carpeta dada.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! `extension_location <carpeta> [--larga]`
//!
//! Se copia a la carpeta, lanza la copia aislada contra un archivo de prueba y la compara con el
//! lector actual, lanzado con `Command` desde la misma ruta. Con `--larga` agrega subcarpetas con
//! espacios y tildes hasta pasar los 260 caracteres. Informa sin mostrar rutas y borra lo que creó.
//!
//! Al terminar borra también el perfil de AppContainer de Naygo, que es uno solo para todo el
//! usuario, aunque existiera antes. Naygo lo vuelve a crear al usarlo; conviene cerrarlo antes.

#[cfg(not(windows))]
fn main() {
    eprintln!("Esta prueba requiere Windows.");
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use naygo_platform::{extension_process, preview_process};
    use std::process::ExitCode;

    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let texts: Vec<_> = arguments.iter().map(|a| a.to_string_lossy()).collect();
    let texts: Vec<&str> = texts.iter().map(|a| a.as_ref()).collect();
    match texts[..] {
        [extension_process::ARGUMENT] => child::contained(),
        [preview_process::ARGUMENT] => child::reader(),
        [_] => probe::run(arguments[0].as_ref(), false),
        [_, "--larga"] => probe::run(arguments[0].as_ref(), true),
        _ => {
            eprintln!("uso: extension_location <carpeta> [--larga]");
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
mod child {
    use naygo_core::preview_wire::{self, Response};
    use naygo_platform::{extension_process, preview_process};
    use std::{fs::File, io, io::Read, path::Path, process::ExitCode};

    pub fn contained() -> ExitCode {
        preview_process::silent_reader_errors();
        let Ok(mut received) = extension_process::receive() else {
            return ExitCode::FAILURE;
        };
        let path = String::from_utf8_lossy(&received.request).into_owned();
        // Solo la sonda conoce la ruta: quiere saber si el contenedor la bloquea en este disco.
        let by_path = match File::open(Path::new(&path)) {
            Ok(_) => "se pudo abrir".into(),
            Err(error) => format!("error {}", error.raw_os_error().unwrap_or(0)),
        };
        let mut content = String::new();
        match received.file.read_to_string(&mut content) {
            Ok(_) => answer(format!("{by_path}\n{content}")),
            Err(_) => ExitCode::FAILURE,
        }
    }

    pub fn reader() -> ExitCode {
        preview_process::silent_reader_errors();
        match preview_wire::read_request(&mut io::stdin().lock()) {
            Ok(request) => answer(String::from_utf8_lossy(&request).into_owned()),
            Err(_) => ExitCode::FAILURE,
        }
    }

    fn answer(text: String) -> ExitCode {
        let response = Response::Text {
            text,
            truncated: false,
            bytes_read: None,
        };
        match preview_wire::write_response(&mut io::stdout().lock(), &response) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        }
    }
}

#[cfg(windows)]
mod probe {
    use naygo_core::{preview_wire::Response, CancellationToken};
    use naygo_platform::{
        extension_process::{self, Launch},
        long_path::to_verbatim,
        preview_process::{self, Output},
    };
    use std::{
        fs, io,
        os::windows::ffi::OsStrExt,
        path::{Path, PathBuf},
        process::ExitCode,
        time::{Duration, Instant},
    };
    use windows::{
        core::PCWSTR,
        Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW, GetVolumePathNameW},
    };

    const CONTENT: &str = "contenido de prueba con ñ";
    const ROUNDS: usize = 11;

    pub fn run(folder: &Path, long: bool) -> ExitCode {
        // Los errores de `io` no incluyen la ruta.
        match try_location(folder, long) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(error) => {
                eprintln!("no se pudo preparar la prueba: {error}");
                ExitCode::FAILURE
            }
        }
    }

    fn try_location(folder: &Path, long: bool) -> io::Result<bool> {
        let (created, mut folder) = Created::inside(&std::path::absolute(folder)?)?;
        while long && length(&folder) <= 260 {
            folder.push("carpeta con espacios y tildes áéíóú ñ");
        }
        fs::create_dir_all(to_verbatim(&folder))?;
        let (executable, file) = (folder.join("sonda.exe"), folder.join("ñandú de prueba.txt"));
        fs::copy(std::env::current_exe()?, to_verbatim(&executable))?;
        fs::write(to_verbatim(&file), CONTENT)?;
        let (system, drive) = volume(&folder)?;
        println!(
            "disco: {system}, {drive}; ruta del ejecutable: {} caracteres",
            length(&executable)
        );

        let isolated = measure("aislado", || {
            let token = CancellationToken::new();
            let launch = Launch {
                executable: &executable,
                request: to_verbatim(&file).to_string_lossy().into_owned().into(),
                module: vec![1],
                file: extension_process::open_file(&file, &token)
                    .map_err(|e| format!("{e:?}"))?
                    .0,
            };
            text(extension_process::run(launch, &token))
        });
        let reader = measure("lector actual", || {
            let request = CONTENT.as_bytes().to_vec();
            text(preview_process::run(
                &executable,
                request,
                &CancellationToken::new(),
            ))
        });
        if let Some(answer) = &isolated {
            let (by_path, content) = answer.split_once('\n').unwrap_or_default();
            println!("archivo entregado: leído completo = {}", content == CONTENT);
            println!("el mismo archivo por su ruta, desde el contenedor: {by_path}");
        }
        drop(created);
        if let Err(error) = extension_process::remove_profile() {
            eprintln!("no se pudo borrar el perfil de AppContainer: {error}");
        }
        Ok(isolated.is_some_and(|answer| answer.ends_with(CONTENT)) && reader.is_some())
    }

    /// En unidades UTF-16, como cuenta Windows el límite de 260.
    fn length(path: &Path) -> usize {
        path.as_os_str().encode_wide().count()
    }

    fn text<E: std::fmt::Debug>(result: Result<Output, E>) -> Result<String, String> {
        match result.map_err(|e| format!("{e:?}"))?.response {
            Response::Text { text, .. } => Ok(text),
            _ => Err("respuesta inesperada".into()),
        }
    }

    /// Repite un lanzamiento, informa el primero y la mediana del resto, y devuelve la respuesta.
    fn measure(name: &str, launch: impl Fn() -> Result<String, String>) -> Option<String> {
        let mut times = Vec::new();
        let mut last = None;
        for _ in 0..ROUNDS {
            let started = Instant::now();
            match launch() {
                Ok(answer) => last = Some(answer),
                Err(error) => {
                    println!("{name}: {error}");
                    return None;
                }
            }
            times.push(started.elapsed());
        }
        let first = times.remove(0);
        times.sort();
        println!(
            "{name}: bien; primero {:.0} ms, mediana de {} {:.0} ms",
            first.as_secs_f64() * 1000.0,
            times.len(),
            times[times.len() / 2].as_secs_f64() * 1000.0
        );
        last
    }

    /// Lo que creó esta corrida, y lo único que borra.
    struct Created {
        /// Carpetas que faltaban hasta llegar a la propia, de la más externa a la más profunda.
        parents: Vec<PathBuf>,
        own: Option<PathBuf>,
    }

    impl Created {
        /// Crea una carpeta propia dentro de `parent`. Solo anota lo que ella misma creó.
        fn inside(parent: &Path) -> io::Result<(Self, PathBuf)> {
            let mut created = Self {
                parents: Vec::new(),
                own: None,
            };
            let ancestors: Vec<_> = parent.ancestors().collect();
            for folder in ancestors.into_iter().rev().map(to_verbatim) {
                match fs::create_dir(&folder) {
                    Ok(()) => created.parents.push(folder),
                    // La raíz de una unidad responde «acceso denegado» en vez de «ya existe».
                    Err(_) if folder.is_dir() => {}
                    Err(error) => return Err(error),
                }
            }
            let own = parent.join(format!("naygo-ubicacion-{}", std::process::id()));
            // Si ya existe es de otro: falla sin tocarla.
            fs::create_dir(to_verbatim(&own))?;
            created.own = Some(to_verbatim(&own));
            Ok((created, own))
        }
    }

    impl Drop for Created {
        fn drop(&mut self) {
            if let Some(own) = &self.own {
                if !removed(|| fs::remove_dir_all(own)) {
                    eprintln!("quedó sin borrar la carpeta de la prueba");
                }
            }
            for folder in self.parents.iter().rev() {
                // Sin recursión: si alguien dejó algo dentro, la carpeta se queda.
                if !removed(|| fs::remove_dir(folder)) {
                    eprintln!(
                        "quedó una carpeta creada por la prueba: no está vacía o está en uso"
                    );
                    return;
                }
            }
        }
    }

    /// Un antivirus puede retener el ejecutable un momento después de que terminó.
    fn removed(remove: impl Fn() -> io::Result<()>) -> bool {
        for _ in 0..20 {
            match remove() {
                Ok(()) => return true,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return true,
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        false
    }

    fn volume(path: &Path) -> io::Result<(String, &'static str)> {
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut root = vec![0; path.len() + 2];
        let mut system = [0; 64];
        // SAFETY: las cadenas terminan en cero y los búferes informan su tamaño real.
        let kind = unsafe {
            GetVolumePathNameW(PCWSTR(path.as_ptr()), &mut root)?;
            let root = PCWSTR(root.as_ptr());
            GetVolumeInformationW(root, None, None, None, None, Some(&mut system))?;
            GetDriveTypeW(root)
        };
        let end = system.iter().position(|&unit| unit == 0).unwrap_or(0);
        let kind = match kind {
            2 => "extraíble",
            3 => "fijo",
            4 => "de red",
            _ => "otro tipo",
        };
        Ok((String::from_utf16_lossy(&system[..end]), kind))
    }
}
