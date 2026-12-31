// Naygo — papelera de Windows (Win32 IFileOperation, COM, aislado).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! `move_to_trash` envía rutas a la Papelera de reciclaje vía la API COM moderna
//! `IFileOperation`. El borrado permanente NO vive aquí (lo hace `core::ops`).
//! Tolerante: errores se reportan en el `Result`, no tumban el proceso.

#[cfg(windows)]
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
#[cfg(windows)]
use std::sync::{Arc, Mutex, OnceLock};

/// Identidad de un ítem que el Shell acaba de enviar a Papelera. Al deshacer se
/// busca dentro de Papelera por su ubicación y nombre originales.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashReceipt {
    pub original: PathBuf,
    /// Ubicación exacta del elemento dentro de la Papelera: en Linux, el archivo en
    /// `Trash/files`; en Windows, el contenido físico `X:\$Recycle.Bin\<SID>\$R…` que informa
    /// el Shell al reciclar. Identifica la entrada sin ambigüedad aunque haya otras con el mismo
    /// nombre. `None` en recibos anteriores o si el Shell no la informó.
    pub trashed_path: Option<PathBuf>,
}

/// El enumerador de la Papelera puede estar desactualizado en sesiones sin Explorer (como los
/// runners alojados). `PostDeleteItem` sí entrega el elemento recién reciclado; conservamos su
/// nombre de parsing para que Deshacer no dependa de que la vista virtual se haya refrescado.
#[cfg(windows)]
static RECYCLE_ITEM_NAMES: OnceLock<Mutex<RecycleItemNames>> = OnceLock::new();

#[cfg(windows)]
const RECYCLE_ITEM_NAME_CAPACITY: usize = 1024;

/// Clave de la caché de identidades: la ruta física en Papelera si se conoce (única por
/// entrada, así dos borrados del mismo archivo no se pisan) y, si no, la ruta original.
#[cfg(windows)]
fn recycle_cache_key(receipt: &TrashReceipt) -> PathBuf {
    receipt
        .trashed_path
        .clone()
        .unwrap_or_else(|| receipt.original.clone())
}

/// Entrada de la caché de identidades.
#[cfg(windows)]
enum RecycleCacheEntry {
    /// Nombre de parsing del elemento reciclado.
    Name(std::ffi::OsString),
    /// Dos recibos de la sesión comparten la clave (sin ruta física, la clave es la ruta
    /// original: el mismo archivo borrado dos veces). No se puede saber cuál es cuál: la caché no
    /// responde por esa clave y la restauración pasa por la enumeración, que comprueba el `$I`.
    Ambiguous,
}

#[cfg(windows)]
#[derive(Default)]
struct RecycleItemNames {
    by_original: HashMap<PathBuf, RecycleCacheEntry>,
    insertion_order: VecDeque<PathBuf>,
}

#[cfg(windows)]
impl RecycleItemNames {
    fn get(&self, original: &PathBuf) -> Option<&std::ffi::OsString> {
        match self.by_original.get(original)? {
            RecycleCacheEntry::Name(name) => Some(name),
            RecycleCacheEntry::Ambiguous => None,
        }
    }

    fn insert(&mut self, original: PathBuf, parsing_name: std::ffi::OsString) {
        let entry = if self.by_original.contains_key(&original) {
            RecycleCacheEntry::Ambiguous
        } else {
            RecycleCacheEntry::Name(parsing_name)
        };
        if self.by_original.insert(original.clone(), entry).is_some() {
            self.insertion_order.retain(|path| path != &original);
        }
        self.insertion_order.push_back(original);
        while self.by_original.len() > RECYCLE_ITEM_NAME_CAPACITY {
            let Some(oldest) = self.insertion_order.pop_front() else {
                break;
            };
            self.by_original.remove(&oldest);
        }
    }

    /// Olvida la clave tras restaurar. Una clave ambigua se conserva: el otro recibo que la
    /// comparte sigue sin poder distinguirse por la caché.
    fn remove(&mut self, original: &PathBuf) {
        if matches!(
            self.by_original.get(original),
            Some(RecycleCacheEntry::Name(_))
        ) {
            self.by_original.remove(original);
            self.insertion_order.retain(|path| path != original);
        }
    }
}

#[cfg(windows)]
fn recycle_item_names() -> &'static Mutex<RecycleItemNames> {
    RECYCLE_ITEM_NAMES.get_or_init(|| Mutex::new(RecycleItemNames::default()))
}

/// Avance informado por `IFileOperation`. Las unidades son las que entrega el Shell y pueden
/// incluir trabajo interno de carpetas, por lo que sirven para una barra proporcional.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrashProgress {
    pub work_total: u32,
    pub work_done: u32,
}

pub type CancelProbe = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

/// Código estable para un origen ausente cuya identidad de Papelera no pudo confirmarse.
/// La UI lo traduce; no es una instrucción para reintentar ni una garantía de recuperación.
pub const TRASH_UNCONFIRMED_IDENTITY: &str = "naygo:trash-unconfirmed-identity";

/// Código estable para "la Papelera no está disponible en esta plataforma". La UI lo traduce.
pub const TRASH_NOT_SUPPORTED: &str = "naygo:trash-not-supported";

/// Prefijo estable del detalle "el destino apareció durante la restauración y el elemento quedó
/// con otro nombre". Le siguen, separadas por `DETAIL_SEPARATOR`, la ruta original y la ruta
/// donde quedó. La UI lo traduce con [`parse_restored_elsewhere`].
pub const TRASH_RESTORED_ELSEWHERE: &str = "naygo:trash-restored-elsewhere";

/// Prefijo estable del detalle "no se restauró porque no se pudo confirmar cuál entrada de la
/// Papelera es la del elemento" (varias entradas con la misma ruta original, o el `$I` de la
/// entrada registrada ya no declara ese original). Le sigue, tras `DETAIL_SEPARATOR`, la ruta
/// original. La UI lo traduce con [`parse_restore_uncertain`].
pub const TRASH_RESTORE_UNCERTAIN: &str = "naygo:trash-restore-uncertain";

/// Separador (US, no imprimible) entre los campos de un detalle estructurado: una ruta de
/// Windows nunca lo contiene.
const DETAIL_SEPARATOR: char = '\u{1f}';

/// Arma el detalle estructurado de una restauración que no se hizo por identidad incierta.
#[cfg(any(windows, test))]
fn restore_uncertain_detail(original: &std::path::Path) -> String {
    format!(
        "{TRASH_RESTORE_UNCERTAIN}{DETAIL_SEPARATOR}{}",
        original.display()
    )
}

/// Si `detail` es el detalle de [`TRASH_RESTORE_UNCERTAIN`], devuelve la ruta original.
pub fn parse_restore_uncertain(detail: &str) -> Option<&str> {
    let mut parts = detail.split(DETAIL_SEPARATOR);
    if parts.next()? != TRASH_RESTORE_UNCERTAIN {
        return None;
    }
    let original = parts.next()?;
    parts.next().is_none().then_some(original)
}

/// Arma el detalle estructurado de una restauración que cayó con otro nombre.
#[cfg(any(windows, test))]
fn restored_elsewhere_detail(original: &std::path::Path, restored: &std::path::Path) -> String {
    format!(
        "{TRASH_RESTORED_ELSEWHERE}{DETAIL_SEPARATOR}{}{DETAIL_SEPARATOR}{}",
        original.display(),
        restored.display()
    )
}

/// Si `detail` es el detalle de [`TRASH_RESTORED_ELSEWHERE`], devuelve (ruta original, ruta donde
/// quedó el elemento) para que la UI componga el texto traducido.
pub fn parse_restored_elsewhere(detail: &str) -> Option<(&str, &str)> {
    let mut parts = detail.split(DETAIL_SEPARATOR);
    if parts.next()? != TRASH_RESTORED_ELSEWHERE {
        return None;
    }
    let original = parts.next()?;
    let restored = parts.next()?;
    parts.next().is_none().then_some((original, restored))
}

/// Error al enviar a papelera.
#[derive(Debug)]
pub enum TrashError {
    /// La papelera no está disponible en esta plataforma.
    NotSupported,
    /// La operación COM/Shell falló; el mensaje describe el HRESULT.
    Failed(String),
    /// El Shell recicló algunos orígenes, pero no pudo completar el lote. Los recibos
    /// conservan el deshacer de los elementos que sí llegaron a la Papelera.
    Partial {
        receipts: Vec<TrashReceipt>,
        failures: Vec<TrashItemFailure>,
    },
}

/// Una restauración que no terminó entera: qué recibos sí volvieron (por índice, en el orden
/// recibido) y el error.
#[derive(Debug)]
pub struct RestoreFailure {
    pub restored: Vec<bool>,
    pub error: TrashError,
}

impl std::fmt::Display for TrashError {
    /// Texto de diagnóstico sin el formato de depuración. Los casos que el usuario ve llevan un
    /// código estable (`TRASH_NOT_SUPPORTED`, `TRASH_RESTORED_ELSEWHERE`) que la UI traduce.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TrashError::NotSupported => f.write_str(TRASH_NOT_SUPPORTED),
            TrashError::Failed(message) => f.write_str(message),
            TrashError::Partial { failures, .. } => {
                for (index, failure) in failures.iter().enumerate() {
                    if index > 0 {
                        f.write_str("; ")?;
                    }
                    write!(f, "{}: {}", failure.original.display(), failure.detail)?;
                }
                Ok(())
            }
        }
    }
}

/// Fallo asociado a un origen: puede seguir presente o haber salido sin identidad confirmada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashItemFailure {
    /// Posición del origen en el slice que recibió `move_to_trash_with_progress`.
    pub source_index: usize,
    pub original: PathBuf,
    pub detail: String,
}

#[cfg(windows)]
pub fn move_to_trash(paths: &[PathBuf]) -> Result<Vec<TrashReceipt>, TrashError> {
    let (tx, _rx) = std::sync::mpsc::channel();
    move_to_trash_with_progress(paths, tx, std::sync::Arc::new(|| false))
}

#[cfg(windows)]
fn recycle_operation_flags() -> windows::Win32::UI::Shell::FILEOPERATION_FLAGS {
    use windows::Win32::UI::Shell::{
        FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    };
    FOF_ALLOWUNDO | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING | FOFX_RECYCLEONDELETE
}

#[cfg(windows)]
pub fn move_to_trash_with_progress(
    paths: &[PathBuf],
    progress: std::sync::mpsc::Sender<TrashProgress>,
    cancelled: CancelProbe,
) -> Result<Vec<TrashReceipt>, TrashError> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem,
        SHCreateItemFromParsingName,
    };

    if paths.is_empty() {
        return Ok(Vec::new());
    }

    // `std::fs` acepta rutas dependientes de la unidad que `SHCreateItemFromParsingName` puede
    // rechazar. Convertir a absoluta ocurre en este worker, sin canonicalizar: canonicalize
    // sigue el reparse point final y haría que el Shell reciclase el destino de un symlink o
    // junction en vez del enlace solicitado.
    let paths = absolute_existing_paths(paths)?;

    // SAFETY: toda la secuencia COM se ejecuta dentro de un único bloque unsafe.
    // CoUninitialize SOLO se llama si CoInitializeEx realmente inicializó COM en este
    // hilo (S_OK o S_FALSE). Si el hilo ya estaba en OTRO apartment
    // (RPC_E_CHANGED_MODE), NO debe llamarse CoUninitialize: sería un balance
    // incorrecto que decrementaría el refcount de COM de otro componente del hilo
    // (relevante porque esto puede llamarse desde el hilo de UI ya inicializado por
    // Slint/winit). Los punteros (PCWSTR sobre buffers vivos) son válidos.
    unsafe {
        // En 0.62 devuelve HRESULT. `is_ok()` cubre S_OK y S_FALSE (ya inicializado en
        // este apartment); ambos requieren un CoUninitialize de cierre.
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let needs_uninit = hr.is_ok();

        let result = (|| -> Result<Vec<TrashReceipt>, TrashError> {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)
                .map_err(|e| TrashError::Failed(e.to_string()))?;

            // Pedir reciclaje y permitir que el Shell advierta si solo puede borrar de forma
            // permanente. No responder automáticamente «sí» a una eventual confirmación.
            op.SetOperationFlags(recycle_operation_flags())
                .map_err(|e| TrashError::Failed(e.to_string()))?;

            let recycled_items = Arc::new(Mutex::new(Vec::new()));
            let source_aliases = Arc::new(Mutex::new(HashMap::new()));
            let mut restore_paths = HashMap::new();
            let sink: IFileOperationProgressSink = ProgressSink {
                progress,
                cancelled,
                recycled_items: recycled_items.clone(),
                source_aliases: source_aliases.clone(),
            }
            .into();
            let cookie = op
                .Advise(&sink)
                .map_err(|e| TrashError::Failed(e.to_string()))?;

            for path in &paths {
                // Expandir el nombre antes de reciclarlo: el alias 8.3 desaparece al moverlo a
                // Papelera y usarlo como nombre de destino restauraría otro nombre. No resolver
                // el destino de junctions ni enlaces. Si no se puede consultar, no borrar.
                let restore_path = long_path_name(path).map_err(|error| {
                    TrashError::Failed(format!("no se pudo obtener el nombre original: {error}"))
                })?;
                restore_paths.insert(path.clone(), restore_path);
                let wide: Vec<u16> = path
                    .as_os_str()
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)
                    .map_err(|e| TrashError::Failed(e.to_string()))?;
                // El Shell puede expandir nombres 8.3 o variar la representación. Pedimos su
                // nombre ANTES de borrar y lo asociamos al origen exacto; no canonicalizamos ni
                // seguimos el último componente (que puede ser un junction o symlink).
                let shell_name =
                    shell_display_name(&item, windows::Win32::UI::Shell::SIGDN_FILESYSPATH)
                        .ok_or_else(|| {
                            TrashError::Failed(
                                "no se pudo obtener la identidad Shell del origen".to_string(),
                            )
                        })?;
                let shell_path = PathBuf::from(shell_name);
                let mut aliases = source_aliases.lock().map_err(|_| {
                    TrashError::Failed(
                        "no se pudo registrar la identidad Shell del origen".to_string(),
                    )
                })?;
                if aliases.insert(shell_path, path.clone()).is_some() {
                    return Err(TrashError::Failed(
                        "la selección contiene el mismo origen más de una vez".to_string(),
                    ));
                }
                drop(aliases);
                op.DeleteItem(&item, None)
                    .map_err(|e| TrashError::Failed(e.to_string()))?;
            }

            let performed = op.PerformOperations().map_err(|e| e.to_string());
            let _ = op.Unadvise(cookie);
            let aborted = op.GetAnyOperationsAborted().map(|value| value.as_bool());
            let callback_results = recycled_items
                .lock()
                .map(|items| items.clone())
                .unwrap_or_default();
            let mut inspection_failures = HashMap::new();
            let mut still_present = Vec::new();
            for path in &paths {
                match path_entry_exists(path) {
                    Ok(true) => still_present.push(path.clone()),
                    Ok(false) => {}
                    Err(error) => {
                        still_present.push(path.clone());
                        inspection_failures.entry(path.clone()).or_insert_with(|| {
                            format!("no se pudo comprobar el resultado de Papelera: {error}")
                        });
                    }
                }
            }
            // Diagnóstico de fixtures en CI: distingue callback Shell y
            // desaparición de ruta. No se compila en Naygo ni registra rutas de usuarios.
            #[cfg(test)]
            {
                let callback_facts: Vec<_> = callback_results
                    .iter()
                    .map(|item| {
                        (
                            item.original.as_ref().and_then(|original| {
                                paths
                                    .iter()
                                    .position(|path| windows_paths_equal(path, original))
                            }),
                            item.original_present,
                            item.newly_created_present,
                            item.parsing_name.is_some(),
                            item.hr_code,
                            item.failure.is_some(),
                        )
                    })
                    .collect();
                let remaining: Vec<_> = paths
                    .iter()
                    .map(|path| {
                        still_present
                            .iter()
                            .any(|item| windows_paths_equal(item, path))
                    })
                    .collect();
                eprintln!(
                    "trash-test callback_facts={callback_facts:?} inspection_failure_count={} still_present={remaining:?} performed_ok={} aborted={aborted:?}",
                    inspection_failures.len(), performed.is_ok()
                );
            }
            let global_failure = performed.err().or_else(|| match aborted {
                Ok(true) => Some("Windows canceló una o más eliminaciones".to_string()),
                Err(error) => Some(error.to_string()),
                Ok(false) => None,
            });
            let (mut receipts, failures) = classify_delete_results(
                &paths,
                &callback_results,
                &still_present,
                &inspection_failures,
                global_failure.as_deref(),
            );

            // El nombre de parsing proviene de `psiNewlyCreated` en PostDeleteItem y puede
            // resolver el ítem aunque la enumeración de FOLDERID_RecycleBinFolder esté vacía o
            // desactualizada. Solo se registran recibos cuya identidad fue confirmada.
            for receipt in &mut receipts {
                let item_name = callback_results
                    .iter()
                    .find(|item| {
                        item.original
                            .as_ref()
                            .is_some_and(|path| windows_paths_equal(path, &receipt.original))
                    })
                    .and_then(|item| item.parsing_name.as_ref());
                let restore_path = restore_paths
                    .get(&receipt.original)
                    .cloned()
                    .unwrap_or_else(|| receipt.original.clone());
                receipt.original = restore_path;
                if let (Some(item_name), Ok(mut cache)) = (item_name, recycle_item_names().lock()) {
                    cache.insert(recycle_cache_key(receipt), item_name.clone());
                }
            }
            if failures.is_empty() {
                Ok(receipts)
            } else {
                Err(TrashError::Partial { receipts, failures })
            }
        })();

        if needs_uninit {
            CoUninitialize();
        }
        result
    }
}

#[cfg(windows)]
fn long_path_name(path: &std::path::Path) -> std::io::Result<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetLongPathNameW;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // GetLongPathName expande componentes 8.3; no hace canonicalize del destino de un enlace.
    let required = unsafe { GetLongPathNameW(PCWSTR(wide.as_ptr()), None) };
    if required == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut buffer = vec![0u16; required as usize];
    let written = unsafe { GetLongPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buffer)) };
    if written == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if written as usize >= buffer.len() {
        return Err(std::io::Error::other("la ruta cambió durante la consulta"));
    }
    Ok(PathBuf::from(std::ffi::OsString::from_wide(
        &buffer[..written as usize],
    )))
}

/// Convierte rutas existentes a su forma absoluta para las API Shell, que no comparten la
/// tolerancia de `std::fs` a las rutas dependientes de unidad como `D:archivo.txt`.
#[cfg(windows)]
fn absolute_existing_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>, TrashError> {
    paths
        .iter()
        .map(|path| {
            std::path::absolute(path)
                .and_then(|absolute| std::fs::symlink_metadata(&absolute).map(|_| absolute))
                .map(shell_parsing_path)
                .map_err(|error| {
                    TrashError::Failed(format!(
                        "no se pudo resolver la ruta para Papelera ({}): {error}",
                        path.display()
                    ))
                })
        })
        .collect()
}

#[cfg(windows)]
fn path_entry_exists(path: &std::path::Path) -> Result<bool, std::io::Error> {
    path_entry_presence(std::fs::symlink_metadata(path).map(|_| ()))
}

#[cfg(any(windows, test))]
fn path_entry_presence(metadata: Result<(), std::io::Error>) -> Result<bool, std::io::Error> {
    match metadata {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(windows)]
#[derive(Clone, Debug)]
struct DeleteCallbackResult {
    original: Option<PathBuf>,
    parsing_name: Option<std::ffi::OsString>,
    /// Contenido físico del elemento ya reciclado (`…\$R…`), si el Shell lo informa.
    recycled_path: Option<PathBuf>,
    failure: Option<String>,
    #[cfg(test)]
    newly_created_present: bool,
    #[cfg(test)]
    original_present: bool,
    #[cfg(test)]
    hr_code: i32,
}

#[cfg(windows)]
fn classify_delete_results(
    paths: &[PathBuf],
    callback_results: &[DeleteCallbackResult],
    still_present: &[PathBuf],
    inspection_failures: &HashMap<PathBuf, String>,
    global_failure: Option<&str>,
) -> (Vec<TrashReceipt>, Vec<TrashItemFailure>) {
    let mut receipts = Vec::new();
    let mut failures = Vec::new();
    for (source_index, original) in paths.iter().enumerate() {
        let callback = callback_results.iter().find(|item| {
            item.original
                .as_ref()
                .is_some_and(|path| windows_paths_equal(path, original))
        });
        let present = still_present
            .iter()
            .any(|path| windows_paths_equal(path, original));
        let confirmed =
            callback.is_some_and(|item| item.failure.is_none() && item.parsing_name.is_some());
        if confirmed {
            receipts.push(TrashReceipt {
                original: original.clone(),
                trashed_path: callback.and_then(|item| item.recycled_path.clone()),
            });
            if !present {
                continue;
            }
        }
        let detail = if present {
            callback
                .and_then(|item| item.failure.as_deref())
                .or_else(|| {
                    inspection_failures
                        .iter()
                        .find(|(path, _)| windows_paths_equal(path, original))
                        .map(|(_, error)| error.as_str())
                })
                .or(global_failure)
                .unwrap_or("el elemento sigue presente después de la operación Shell")
        } else {
            TRASH_UNCONFIRMED_IDENTITY
        };
        failures.push(TrashItemFailure {
            source_index,
            original: original.clone(),
            detail: detail.to_string(),
        });
    }
    (receipts, failures)
}

#[cfg(windows)]
fn path_may_have_short_alias(path: &std::path::Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .any(|unit| unit == b'~' as u16)
}

/// Compara identidad de ruta Windows según reglas ordinales sin perder unidades UTF-16 inválidas.
/// Esto se usa para asociar callbacks del Shell, recibos y fallos con su origen; una conversión
/// lossy podría fusionar dos nombres distintos. También normaliza `/` y conserva comparación
/// insensible a caja como en el comportamiento previo.
///
/// Es PURAMENTE textual: no hace I/O. Se usa en bucles por pares (clasificación de resultados,
/// recibos), donde resolver nombres 8.3 con `GetLongPathNameW` sería O(N²). Para equiparar una
/// forma corta con su larga, normalizar cada ruta UNA vez con `long_form_of_original` antes de
/// comparar.
#[cfg(windows)]
fn windows_paths_equal(left: &std::path::Path, right: &std::path::Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};

    let normalize_separators = |path: &std::path::Path| {
        path.as_os_str()
            .encode_wide()
            .map(|unit| {
                if unit == b'/' as u16 {
                    b'\\' as u16
                } else {
                    unit
                }
            })
            .collect::<Vec<_>>()
    };
    let left_wide = normalize_separators(left);
    let right_wide = normalize_separators(right);
    if left_wide.is_empty() || right_wide.is_empty() {
        return left_wide.is_empty() && right_wide.is_empty();
    }

    // SAFETY: both slices remain alive for the call; CompareStringOrdinal takes explicit
    // slices and compares their UTF-16 code units without converting through UTF-8.
    unsafe { CompareStringOrdinal(&left_wide, &right_wide, true) == CSTR_EQUAL }
}

/// Recupera una cadena COM del Shell sin perder unidades UTF-16 ni filtrar su asignación.
#[cfg(windows)]
fn shell_display_name(
    item: &windows::Win32::UI::Shell::IShellItem,
    kind: windows::Win32::UI::Shell::SIGDN,
) -> Option<std::ffi::OsString> {
    let value = unsafe { item.GetDisplayName(kind) }.ok()?;
    take_shell_string(value)
}

/// Copia y libera un resultado LPWSTR asignado con el asignador de tareas COM.
#[cfg(windows)]
fn take_shell_string(value: windows::core::PWSTR) -> Option<std::ffi::OsString> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::CoTaskMemFree;
    if value.0.is_null() {
        return None;
    }
    // SAFETY: el Shell entrega una cadena UTF-16 terminada en NUL.
    let result = std::ffi::OsString::from_wide(unsafe { value.as_wide() });
    // SAFETY: GetDisplayName/GetString asignan el buffer con el asignador de tareas COM.
    unsafe { CoTaskMemFree(Some(value.0.cast())) };
    Some(result)
}

#[cfg(windows)]
fn find_original_alias(
    aliases: &HashMap<PathBuf, PathBuf>,
    shell_path: &std::path::Path,
) -> Option<PathBuf> {
    aliases.get(shell_path).cloned().or_else(|| {
        let mut matches = aliases
            .iter()
            .filter(|(alias, _)| windows_paths_equal(alias, shell_path));
        let (_, original) = matches.next()?;
        // Si el directorio distingue mayúsculas, una coincidencia ambigua no es identidad.
        matches.next().is_none().then(|| original.clone())
    })
}

/// Empareja un elemento enumerado de la Papelera con un recibo reconstruido. El Shell puede
/// devolver la carpeta original con otra capitalización o separadores equivalentes; comparar
/// `Path` directamente es sensible a caja y puede dejar un recibo válido sin restaurar.
///
/// Con "ocultar extensiones" el nombre para mostrar llega sin extensión (y a veces como ruta
/// completa): `...\informe` en vez de `informe.txt`. La extensión real sí está en la ruta
/// física del elemento (`$R….txt`, `item_fs_path`), así que se acepta también
/// `nombre_mostrado + "." + extensión_real`. Sin I/O extra: todo sale de cadenas ya leídas.
#[cfg(windows)]
fn recycle_bin_entry_matches(
    deleted_from: Option<&str>,
    display_name: Option<&str>,
    item_fs_path: Option<&str>,
    original_parent: &std::path::Path,
    original_name: &std::ffi::OsStr,
) -> bool {
    let folder_matches = deleted_from
        .is_some_and(|folder| windows_paths_equal(std::path::Path::new(folder), original_parent));
    if !folder_matches {
        return false;
    }
    let Some(shown) = display_name
        .and_then(|name| std::path::Path::new(name).file_name())
        .map(|name| name.to_os_string())
    else {
        return false;
    };
    let same_name = |candidate: &std::ffi::OsStr| {
        windows_paths_equal(
            std::path::Path::new(candidate),
            std::path::Path::new(original_name),
        )
    };
    if same_name(&shown) {
        return true;
    }
    // Extensión oculta: reconstruir el nombre con la extensión de la ruta física.
    let Some(extension) = item_fs_path
        .and_then(|path| std::path::Path::new(path).extension())
        .filter(|extension| !extension.is_empty())
    else {
        return false;
    };
    let mut rebuilt = shown;
    rebuilt.push(".");
    rebuilt.push(extension);
    same_name(&rebuilt)
}

/// Datos de una entrada enumerada de la Papelera, ya leídos, para elegir la de un recibo.
#[cfg(windows)]
#[derive(Clone, Debug)]
struct RecycleCandidate {
    /// Carpeta original según el Shell (`PKEY` "Deleted From").
    deleted_from: Option<String>,
    /// Nombre para mostrar (sin extensión si el usuario oculta las extensiones).
    display_name: Option<String>,
    /// Contenido físico `X:\$Recycle.Bin\<SID>\$R…`.
    fs_path: Option<String>,
    /// Ruta original y momento de borrado (FILETIME) leídos del `$I`; `None` si no se leyó.
    index: Option<(PathBuf, u64)>,
}

/// Lee y valida el `$I` hermano del contenido reciclado `recycled` (worker; nunca el hilo UI).
/// Cualquier problema (no es `$R…`, no se puede leer, formato desconocido) da `None`.
#[cfg(windows)]
fn read_recycle_index(recycled: &str) -> Option<(PathBuf, u64)> {
    use std::io::Read;
    use std::os::windows::ffi::OsStringExt;
    // Un `$I` v2 con la ruta más larga posible ocupa ~64 KiB: más que eso no es un `$I`.
    const MAX_INDEX_BYTES: u64 = 128 * 1024;
    let path = naygo_core::recycle_index::recycle_index_path(std::path::Path::new(recycled))?;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_INDEX_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let index = naygo_core::recycle_index::parse_recycle_index(&bytes)?;
    Some((
        PathBuf::from(std::ffi::OsString::from_wide(&index.original_path)),
        index.deleted_at,
    ))
}

/// Resultado de buscar la entrada de Papelera de un recibo.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecycleSelection {
    /// Exactamente una entrada: su posición.
    Found(usize),
    /// Ninguna entrada calza (se vació, se restauró por fuera).
    Missing,
    /// Varias entradas calzan igual de bien: no se adivina cuál.
    Uncertain,
}

/// Elige la entrada de Papelera de un recibo reconstruido (sin la caché de identidades):
/// - Con ruta física (`trashed_path`): esa entrada exacta o ninguna. No se cae a otra parecida:
///   si ya no está, se vació o se restauró por fuera. (Que su `$I` declare el original se
///   comprueba antes, en `restore_from_trash`.)
/// - Sin ruta física (recibo creado antes de registrarla): la entrada cuyo `$I` dice exactamente
///   la ruta original. Las entradas cuyo `$I` no se pudo leer usan la comparación previa por
///   carpeta y nombre visible, sólo si ninguna entrada coincide por `$I`.
/// - Si más de una entrada calza igual (el mismo archivo borrado varias veces), no se elige
///   ninguna: restaurar la equivocada traería un contenido que el usuario no pidió.
#[cfg(windows)]
fn select_recycle_entry_refs(
    candidates: &[&RecycleCandidate],
    original: &std::path::Path,
    trashed_path: Option<&std::path::Path>,
) -> RecycleSelection {
    fn single(mut matches: impl Iterator<Item = usize>) -> RecycleSelection {
        match (matches.next(), matches.next()) {
            (None, _) => RecycleSelection::Missing,
            (Some(position), None) => RecycleSelection::Found(position),
            (Some(_), Some(_)) => RecycleSelection::Uncertain,
        }
    }
    if let Some(trashed) = trashed_path {
        return single(
            candidates
                .iter()
                .enumerate()
                .filter_map(|(position, candidate)| {
                    candidate
                        .fs_path
                        .as_deref()
                        .is_some_and(|fs_path| {
                            windows_paths_equal(std::path::Path::new(fs_path), trashed)
                        })
                        .then_some(position)
                }),
        );
    }
    let exact = single(
        candidates
            .iter()
            .enumerate()
            .filter_map(|(position, candidate)| {
                candidate
                    .index
                    .as_ref()
                    .is_some_and(|(path, _)| same_original_path(path, original))
                    .then_some(position)
            }),
    );
    if exact != RecycleSelection::Missing {
        return exact;
    }
    let (Some(parent), Some(name)) = (original.parent(), original.file_name()) else {
        return RecycleSelection::Missing;
    };
    single(
        candidates
            .iter()
            .enumerate()
            .filter_map(|(position, candidate)| {
                (candidate.index.is_none()
                    && recycle_bin_entry_matches(
                        candidate.deleted_from.as_deref(),
                        candidate.display_name.as_deref(),
                        candidate.fs_path.as_deref(),
                        parent,
                        name,
                    ))
                .then_some(position)
            }),
    )
}

/// [`select_recycle_entry_refs`] sobre un slice de valores (tests).
#[cfg(all(windows, test))]
fn select_recycle_entry(
    candidates: &[RecycleCandidate],
    original: &std::path::Path,
    trashed_path: Option<&std::path::Path>,
) -> RecycleSelection {
    let refs: Vec<&RecycleCandidate> = candidates.iter().collect();
    select_recycle_entry_refs(&refs, original, trashed_path)
}

/// ¿Dos rutas originales son la misma? Compara su forma de parsing habitual (sin `\\?\` ni
/// `\\?\UNC\`): un recibo y el `$I` de su entrada pueden anotarla con o sin prefijo.
#[cfg(windows)]
fn same_original_path(left: &std::path::Path, right: &std::path::Path) -> bool {
    windows_paths_equal(
        &shell_parsing_path(left.to_path_buf()),
        &shell_parsing_path(right.to_path_buf()),
    )
}

/// El Shell necesita la forma de parsing habitual, no el prefijo extendido `\\?\\`; en UNC se
/// conserva el doble backslash de red.
#[cfg(windows)]
fn shell_parsing_path(path: PathBuf) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
    let device: Vec<u16> = r"\\?\".encode_utf16().collect();
    if let Some(rest) = wide.strip_prefix(unc.as_slice()) {
        let mut normalized = vec![b'\\' as u16, b'\\' as u16];
        normalized.extend_from_slice(rest);
        PathBuf::from(std::ffi::OsString::from_wide(&normalized))
    } else if wide.starts_with(&device)
        && wide.len() >= 7
        && matches!(wide[4], 65..=90 | 97..=122)
        && wide[5] == b':' as u16
        && wide[6] == b'\\' as u16
    {
        PathBuf::from(std::ffi::OsString::from_wide(&wide[4..]))
    } else {
        path
    }
}

#[cfg(windows)]
#[windows::core::implement(windows::Win32::UI::Shell::IFileOperationProgressSink)]
struct ProgressSink {
    progress: std::sync::mpsc::Sender<TrashProgress>,
    cancelled: CancelProbe,
    /// Resultado por ruta que informa `PostDeleteItem`; no se presupone que los callbacks
    /// lleguen en el mismo orden en que se encolaron las operaciones.
    recycled_items: Arc<Mutex<Vec<DeleteCallbackResult>>>,
    source_aliases: Arc<Mutex<HashMap<PathBuf, PathBuf>>>,
}

#[cfg(windows)]
#[allow(non_snake_case)]
impl windows::Win32::UI::Shell::IFileOperationProgressSink_Impl for ProgressSink_Impl {
    fn StartOperations(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, hrresult: windows_core::HRESULT) -> windows_core::Result<()> {
        hrresult.ok()
    }
    fn PreRenameItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
        hrresult: windows_core::HRESULT,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        hrresult.ok()
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
        _: windows_core::HRESULT,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
        _: windows_core::HRESULT,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreDeleteItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        if (self.cancelled)() {
            Err(windows_core::Error::from_hresult(windows_core::HRESULT(
                0x800704C7u32 as i32,
            )))
        } else {
            Ok(())
        }
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        item: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        hrresult: windows_core::HRESULT,
        newly_created: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        let original = item
            .as_ref()
            .and_then(|item| shell_display_name(item, windows::Win32::UI::Shell::SIGDN_FILESYSPATH))
            .and_then(|name| {
                self.source_aliases
                    .lock()
                    .ok()
                    .and_then(|aliases| find_original_alias(&aliases, &PathBuf::from(name)))
            });
        let parsing_name = newly_created.as_ref().and_then(|item| {
            shell_display_name(
                item,
                windows::Win32::UI::Shell::SIGDN_DESKTOPABSOLUTEPARSING,
            )
        });
        let recycled_path = newly_created
            .as_ref()
            .and_then(|item| shell_display_name(item, windows::Win32::UI::Shell::SIGDN_FILESYSPATH))
            .map(PathBuf::from);
        if let Ok(mut items) = self.recycled_items.lock() {
            items.push(DeleteCallbackResult {
                original,
                parsing_name,
                recycled_path,
                failure: hrresult
                    .is_err()
                    .then(|| format!("{}({hrresult})", naygo_core::ops::TRASH_DELETE_FAILED)),
                #[cfg(test)]
                newly_created_present: newly_created.as_ref().is_some(),
                #[cfg(test)]
                original_present: item.as_ref().is_some(),
                #[cfg(test)]
                hr_code: hrresult.0,
            });
        }
        Ok(())
    }
    fn PreNewItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
        _: &windows_core::PCWSTR,
        _: u32,
        _: windows_core::HRESULT,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, total: u32, done: u32) -> windows_core::Result<()> {
        let _ = self.progress.send(TrashProgress {
            work_total: total,
            work_done: done,
        });
        if (self.cancelled)() {
            Err(windows_core::Error::from_hresult(windows_core::HRESULT(
                0x800704C7u32 as i32,
            )))
        } else {
            Ok(())
        }
    }
    fn ResetTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
}

/// Forma larga de la ruta original de un recibo. El ítem ya no existe (está en la Papelera), así
/// que se resuelve la carpeta padre y se conserva el nombre. Si no hay alias posible (sin `~`) o
/// la carpeta no se puede resolver, se devuelve la ruta tal cual.
#[cfg(windows)]
fn long_form_of_original(original: &std::path::Path) -> PathBuf {
    if !path_may_have_short_alias(original) {
        return original.to_path_buf();
    }
    match (original.parent(), original.file_name()) {
        (Some(parent), Some(name)) => long_path_name(parent)
            .map(|long_parent| long_parent.join(name))
            .unwrap_or_else(|_| original.to_path_buf()),
        _ => original.to_path_buf(),
    }
}

/// Restaura ítems identificados durante `move_to_trash_with_progress` a sus ubicaciones
/// originales. Prioriza el `IShellItem` reportado por la operación y usa enumeración como
/// respaldo para recibos reconstruidos. Corre en un worker de Naygo; no toca el hilo UI.
#[cfg(windows)]
pub fn restore_from_trash(receipts: &[TrashReceipt]) -> Result<(), TrashError> {
    restore_from_trash_with_enumerator(receipts, enumerate_recycle_bin_items)
}

#[cfg(windows)]
fn restore_from_trash_with_enumerator(
    receipts: &[TrashReceipt],
    enumerate: impl FnMut() -> Result<Vec<windows::Win32::UI::Shell::IShellItem>, String>,
) -> Result<(), TrashError> {
    restore_counted(receipts, enumerate).map_err(|(_, error)| error)
}

/// Como [`restore_from_trash`], pero si falla informa qué recibos sí volvieron (por índice).
#[cfg(windows)]
pub fn restore_from_trash_reporting(receipts: &[TrashReceipt]) -> Result<(), RestoreFailure> {
    restore_counted(receipts, enumerate_recycle_bin_items).map_err(|(count, error)| {
        RestoreFailure {
            // Los recibos se restauran en orden y el primero que falla corta el lote.
            restored: (0..receipts.len()).map(|index| index < count).collect(),
            error,
        }
    })
}

/// Restaura en orden; si falla, devuelve cuántos recibos (los primeros) ya volvieron.
#[cfg(windows)]
fn restore_counted(
    receipts: &[TrashReceipt],
    mut enumerate: impl FnMut() -> Result<Vec<windows::Win32::UI::Shell::IShellItem>, String>,
) -> Result<(), (usize, TrashError)> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{Interface, GUID, PCSTR, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        BHID_SFUIObject, FileOperation, IContextMenu, IFileOperation, IFileOperationProgressSink,
        IShellItem, IShellItem2, SHCreateItemFromParsingName, CMF_NORMAL, CMINVOKECOMMANDINFO,
        FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_RENAMEONCOLLISION, FOF_SILENT, SIGDN_FILESYSPATH,
        SIGDN_NORMALDISPLAY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu};

    if receipts.is_empty() {
        return Ok(());
    }
    // Un recibo reconstruido puede traer un componente 8.3 (RUNNER~1) mientras la Papelera y la
    // caché de identidades guardan la forma larga. Se normaliza UNA vez aquí; las comparaciones
    // por entrada siguen siendo textuales (sin I/O por elemento de la Papelera).
    let normalized: Vec<TrashReceipt> = receipts
        .iter()
        .map(|receipt| TrashReceipt {
            original: long_form_of_original(&receipt.original),
            trashed_path: receipt.trashed_path.clone(),
        })
        .collect();
    let receipts = &normalized[..];
    let mut restored_count = 0usize;
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let needs_uninit = hr.is_ok();
        let result = (|| -> Result<(), TrashError> {
            // Resolver primero los recibos propios evita requerir el proveedor de la carpeta
            // virtual de Papelera, que puede faltar o no actualizarse en runners sin Explorer.
            // La enumeración se crea más abajo, únicamente como respaldo para recibos reconstruidos.
            let mut candidates = None;
            let mut enumeration_error = None;
            const DELETED_FROM: PROPERTYKEY = PROPERTYKEY {
                fmtid: GUID::from_u128(0x9b174b33_40ff_11d2_a27e_00c04fc30871),
                pid: 2,
            };
            for receipt in receipts {
                match path_entry_exists(&receipt.original) {
                    Ok(true) => {
                        return Err(TrashError::Failed(format!(
                            "el destino está ocupado: {}",
                            receipt.original.display()
                        )));
                    }
                    Ok(false) => {}
                    Err(error) => {
                        return Err(TrashError::Failed(format!(
                            "no se pudo comprobar si el destino está ocupado ({}): {error}",
                            receipt.original.display()
                        )));
                    }
                }
                let original_parent = receipt.original.parent().ok_or_else(|| {
                    TrashError::Failed(format!(
                        "ruta sin carpeta padre: {}",
                        receipt.original.display()
                    ))
                })?;
                let original_name = receipt.original.file_name().unwrap_or_default();
                // Entrada física registrada: su `$I` tiene que declarar este mismo original. Un
                // `$R…` puede reutilizarse tras vaciar la Papelera; si no se puede confirmar, no
                // se restaura nada.
                if let Some(trashed) = &receipt.trashed_path {
                    let confirmed = read_recycle_index(&trashed.to_string_lossy())
                        .is_some_and(|(path, _)| same_original_path(&path, &receipt.original));
                    if !confirmed {
                        return Err(TrashError::Failed(restore_uncertain_detail(
                            &receipt.original,
                        )));
                    }
                }
                let direct_item = recycle_item_names()
                    .lock()
                    .ok()
                    .and_then(|cache| cache.get(&recycle_cache_key(receipt)).cloned())
                    .and_then(|parsing_name| {
                        let wide: Vec<u16> = parsing_name.encode_wide().chain(Some(0)).collect();
                        SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()
                    });
                let item = if let Some(item) = direct_item {
                    item
                } else {
                    if candidates.is_none() && enumeration_error.is_none() {
                        match enumerate() {
                            Ok(items) => {
                                // Los `$I` sólo hacen falta para recibos sin ruta física.
                                let read_index = receipts
                                    .iter()
                                    .any(|receipt| receipt.trashed_path.is_none());
                                candidates = Some(
                                    items
                                        .into_iter()
                                        .map(|item| {
                                            let deleted_from = item
                                                .cast::<IShellItem2>()
                                                .ok()
                                                .and_then(|item2| {
                                                    item2.GetString(&DELETED_FROM).ok()
                                                })
                                                .and_then(take_shell_string)
                                                .and_then(|value| value.into_string().ok());
                                            let display_name =
                                                shell_display_name(&item, SIGDN_NORMALDISPLAY)
                                                    .and_then(|value| value.into_string().ok());
                                            let fs_path =
                                                shell_display_name(&item, SIGDN_FILESYSPATH)
                                                    .and_then(|value| value.into_string().ok());
                                            let index = if read_index {
                                                fs_path.as_deref().and_then(read_recycle_index)
                                            } else {
                                                None
                                            };
                                            (
                                                item,
                                                RecycleCandidate {
                                                    deleted_from,
                                                    display_name,
                                                    fs_path,
                                                    index,
                                                },
                                            )
                                        })
                                        .collect::<Vec<_>>(),
                                );
                            }
                            Err(error) => enumeration_error = Some(error),
                        }
                    }
                    let selection = candidates.as_ref().map(|items| {
                        let facts: Vec<&RecycleCandidate> =
                            items.iter().map(|(_, facts)| facts).collect();
                        select_recycle_entry_refs(
                            &facts,
                            &receipt.original,
                            receipt.trashed_path.as_deref(),
                        )
                    });
                    if selection == Some(RecycleSelection::Uncertain) {
                        return Err(TrashError::Failed(restore_uncertain_detail(
                            &receipt.original,
                        )));
                    }
                    let Some(RecycleSelection::Found(position)) = selection else {
                        let detail = enumeration_error
                            .as_deref()
                            .map(|error| format!("; tampoco se pudo enumerar la Papelera: {error}"))
                            .unwrap_or_default();
                        return Err(TrashError::Failed(format!(
                            "el elemento ya no está en Papelera: {}{detail}",
                            receipt.original.display(),
                        )));
                    };
                    // No reutilizar el mismo objeto lógico si una operación contiene
                    // nombres repetidos en rutas distintas o una restauración múltiple.
                    candidates
                        .as_mut()
                        .expect("la enumeración está disponible")
                        .remove(position)
                        .0
                };
                // Mover el IShellItem virtual de la Papelera conserva su identidad y permite
                // restaurarlo sin depender de la vista de Explorer ni de una asociación de
                // menú contextual (ausentes en runners Windows no interactivos).
                let landed_at = Arc::new(Mutex::new(None::<PathBuf>));
                let restored = (|| -> Result<(), String> {
                    let operation: IFileOperation =
                        CoCreateInstance(&FileOperation, None, CLSCTX_ALL)
                            .map_err(|error| error.to_string())?;
                    // FOF_NOCONFIRMATION equivale a «sí a todo»: sin FOF_RENAMEONCOLLISION, un
                    // destino que aparezca entre el chequeo previo y PerformOperations se
                    // REEMPLAZARÍA en silencio. Con él, una colisión nunca pisa nada.
                    operation
                        .SetOperationFlags(
                            FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_RENAMEONCOLLISION,
                        )
                        .map_err(|error| error.to_string())?;
                    let sink: IFileOperationProgressSink = RestoreSink {
                        landed_at: landed_at.clone(),
                    }
                    .into();
                    let cookie = operation.Advise(&sink).map_err(|error| error.to_string())?;
                    let parent_wide: Vec<u16> = original_parent
                        .as_os_str()
                        .encode_wide()
                        .chain(Some(0))
                        .collect();
                    let parent: IShellItem =
                        SHCreateItemFromParsingName(PCWSTR(parent_wide.as_ptr()), None)
                            .map_err(|error| error.to_string())?;
                    let name_wide: Vec<u16> = original_name.encode_wide().chain(Some(0)).collect();
                    operation
                        .MoveItem(&item, &parent, PCWSTR(name_wide.as_ptr()), None)
                        .map_err(|error| error.to_string())?;
                    #[cfg(test)]
                    RESTORE_RACE_HOOK.with(|hook| {
                        if let Some(hook) = hook.get() {
                            hook(&receipt.original);
                        }
                    });
                    let performed = operation
                        .PerformOperations()
                        .map_err(|error| error.to_string());
                    let _ = operation.Unadvise(cookie);
                    performed?;
                    if operation
                        .GetAnyOperationsAborted()
                        .map_err(|error| error.to_string())?
                        .as_bool()
                    {
                        return Err("Windows canceló la restauración".to_string());
                    }
                    match path_entry_exists(&receipt.original) {
                        Ok(true) => {}
                        Ok(false) => {
                            return Err("el Shell no devolvió el archivo a su ruta original".into())
                        }
                        Err(error) => {
                            return Err(format!(
                                "no se pudo comprobar el resultado de la restauración: {error}"
                            ));
                        }
                    }
                    Ok(())
                })();

                // Si el Shell resolvió una colisión renombrando, el ítem NO quedó en su ruta
                // original (la ocupa algo nuevo, que se conservó intacto): no es un éxito.
                let landed = landed_at.lock().ok().and_then(|slot| slot.clone());
                if let Some(landed) = landed {
                    if !windows_paths_equal(&landed, &receipt.original) {
                        return Err(TrashError::Failed(restored_elsewhere_detail(
                            &receipt.original,
                            &landed,
                        )));
                    }
                }

                if let Err(move_error) = restored {
                    match path_entry_exists(&receipt.original) {
                        Ok(true) => {}
                        Ok(false) => {
                            // Respaldo para proveedores Shell que exponen `undelete` pero no
                            // implementan MoveItem desde su carpeta virtual de Papelera.
                            let menu: IContextMenu = item
                            .BindToHandler(None, &BHID_SFUIObject)
                            .map_err(|error| {
                                TrashError::Failed(format!(
                                    "no se pudo restaurar con IFileOperation ({move_error}) ni abrir el menú Shell: {error}"
                                ))
                            })?;
                            let hmenu = CreatePopupMenu()
                                .map_err(|error| TrashError::Failed(error.to_string()))?;
                            let queried =
                                menu.QueryContextMenu(hmenu, 0, 1, 0x7fff, CMF_NORMAL).ok();
                            let _ = DestroyMenu(hmenu);
                            queried.map_err(|error| TrashError::Failed(error.to_string()))?;
                            const UNDELETE: &[u8] = b"undelete\0";
                            let command = CMINVOKECOMMANDINFO {
                                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                                lpVerb: PCSTR(UNDELETE.as_ptr()),
                                ..Default::default()
                            };
                            menu.InvokeCommand(&command)
                                .map_err(|error| TrashError::Failed(error.to_string()))?;
                        }
                        Err(error) => {
                            return Err(TrashError::Failed(format!(
                                "no se pudo comprobar el destino después del fallo de IFileOperation ({move_error}): {error}"
                            )));
                        }
                    }
                }
                match path_entry_exists(&receipt.original) {
                    Ok(true) => {}
                    Ok(false) => {
                        return Err(TrashError::Failed(format!(
                            "el Shell no restauró el archivo a su ruta original: {}",
                            receipt.original.display()
                        )));
                    }
                    Err(error) => {
                        return Err(TrashError::Failed(format!(
                            "no se pudo comprobar la ruta después de restaurar ({}): {error}",
                            receipt.original.display()
                        )));
                    }
                }
                if let Ok(mut cache) = recycle_item_names().lock() {
                    cache.remove(&recycle_cache_key(receipt));
                }
                restored_count += 1;
            }
            Ok(())
        })();
        if needs_uninit {
            CoUninitialize();
        }
        result.map_err(|error| (restored_count, error))
    }
}

// Hook solo de tests: se invoca entre el chequeo previo de destino ocupado y
// `PerformOperations`, para simular que algo aparece en la ruta original justo en esa ventana.
#[cfg(all(windows, test))]
thread_local! {
    static RESTORE_RACE_HOOK: std::cell::Cell<Option<fn(&std::path::Path)>> =
        const { std::cell::Cell::new(None) };
}

/// Sink de la restauración: solo registra dónde aterrizó realmente el ítem movido (si el Shell
/// resolvió una colisión renombrando, la ruta difiere de la original).
#[cfg(windows)]
#[windows::core::implement(windows::Win32::UI::Shell::IFileOperationProgressSink)]
struct RestoreSink {
    landed_at: Arc<Mutex<Option<PathBuf>>>,
}

#[cfg(windows)]
#[allow(non_snake_case)]
impl windows::Win32::UI::Shell::IFileOperationProgressSink_Impl for RestoreSink_Impl {
    fn StartOperations(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: windows_core::HRESULT) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
        _: windows_core::HRESULT,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
        _: windows_core::HRESULT,
        newly_created: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        let path = newly_created
            .as_ref()
            .and_then(|item| shell_display_name(item, windows::Win32::UI::Shell::SIGDN_FILESYSPATH))
            .map(PathBuf::from);
        if let (Some(path), Ok(mut slot)) = (path, self.landed_at.lock()) {
            *slot = Some(path);
        }
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
        _: windows_core::HRESULT,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreDeleteItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: windows_core::HRESULT,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreNewItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
        _: &windows_core::PCWSTR,
        _: &windows_core::PCWSTR,
        _: u32,
        _: windows_core::HRESULT,
        _: windows_core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows_core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
}

/// Enumera los elementos de Papelera solo para recibos que no conservan un nombre de parsing
/// directo. Algunos runners Windows no exponen el proveedor de la carpeta virtual, pero eso no
/// debe impedir restaurar un elemento cuya identidad entregó `PostDeleteItem`.
#[cfg(windows)]
fn enumerate_recycle_bin_items() -> Result<Vec<windows::Win32::UI::Shell::IShellItem>, String> {
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, FOLDERID_RecycleBinFolder, IEnumShellItems, SHGetKnownFolderItem,
        KF_FLAG_DEFAULT,
    };

    // SAFETY: COM se inicializó en el hilo llamador y las referencias/arrays viven durante cada
    // llamada. Todo el acceso ocurre antes de salir de ese mismo apartment.
    unsafe {
        let recycle_bin: windows::Win32::UI::Shell::IShellItem =
            SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)
                .map_err(|error| error.to_string())?;
        let enumerator: IEnumShellItems = recycle_bin
            .BindToHandler(None, &BHID_EnumItems)
            .map_err(|error| error.to_string())?;
        let mut candidates = Vec::new();
        loop {
            let mut next = [None];
            if enumerator.Next(&mut next, None).is_err() {
                break;
            }
            let Some(item) = next.into_iter().next().flatten() else {
                break;
            };
            candidates.push(item);
        }
        Ok(candidates)
    }
}

/// Backend Linux conforme a FreeDesktop Trash Specification.
#[cfg(target_os = "linux")]
mod linux_trash;

#[cfg(target_os = "linux")]
pub use linux_trash::{move_to_trash, move_to_trash_with_progress, restore_from_trash};

/// Como [`restore_from_trash`], pero si falla informa qué recibos sí volvieron (por índice).
#[cfg(not(windows))]
pub fn restore_from_trash_reporting(receipts: &[TrashReceipt]) -> Result<(), RestoreFailure> {
    restore_from_trash(receipts).map_err(|error| {
        let restored = match &error {
            TrashError::Partial { failures, .. } => (0..receipts.len())
                .map(|index| !failures.iter().any(|f| f.source_index == index))
                .collect(),
            _ => vec![false; receipts.len()],
        };
        RestoreFailure { restored, error }
    })
}

/// Stub para plataformas sin backend de papelera.
#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn move_to_trash(_paths: &[PathBuf]) -> Result<Vec<TrashReceipt>, TrashError> {
    Err(TrashError::NotSupported)
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn move_to_trash_with_progress(
    _paths: &[PathBuf],
    _progress: std::sync::mpsc::Sender<TrashProgress>,
    _cancelled: CancelProbe,
) -> Result<Vec<TrashReceipt>, TrashError> {
    Err(TrashError::NotSupported)
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn restore_from_trash(_receipts: &[TrashReceipt]) -> Result<(), TrashError> {
    Err(TrashError::NotSupported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_entry_presence_only_treats_not_found_as_absence() {
        assert!(path_entry_presence(Ok(())).unwrap());
        assert!(!path_entry_presence(Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "missing",
        )))
        .unwrap());
        let error = path_entry_presence(Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "inaccessible",
        )))
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[cfg(windows)]
    #[test]
    fn resultados_parciales_conservan_recibo_y_fallo_por_origen() {
        let succeeded = PathBuf::from(r"C:\temp\reciclado.txt");
        let failed = PathBuf::from(r"C:\temp\retenido.txt");
        let callbacks = vec![DeleteCallbackResult {
            original: Some(succeeded.clone()),
            parsing_name: Some("recycle-bin:item-1".into()),
            recycled_path: None,
            failure: None,
            newly_created_present: true,
            original_present: true,
            hr_code: 0,
        }];
        let mut fallback_failures = HashMap::new();
        fallback_failures.insert(failed.clone(), "acceso denegado".to_string());

        let (receipts, failures) = classify_delete_results(
            &[succeeded.clone(), failed.clone()],
            &callbacks,
            std::slice::from_ref(&failed),
            &fallback_failures,
            None,
        );

        assert_eq!(
            receipts,
            vec![TrashReceipt {
                original: succeeded,
                trashed_path: None,
            }]
        );
        assert_eq!(
            failures,
            vec![TrashItemFailure {
                source_index: 1,
                original: failed,
                detail: "acceso denegado".to_string(),
            }]
        );
    }

    #[cfg(windows)]
    #[test]
    fn origen_ausente_sin_identidad_confirmada_no_genera_recibo() {
        let no_callback = PathBuf::from(r"C:\temp\sin-callback.txt");
        let no_identity = PathBuf::from(r"C:\temp\sin-identidad.txt");
        let confirmed = PathBuf::from(r"C:\temp\confirmado.txt");
        let callbacks = vec![
            DeleteCallbackResult {
                original: Some(no_identity.clone()),
                parsing_name: None,
                recycled_path: None,
                failure: None,
                newly_created_present: false,
                original_present: true,
                hr_code: 0,
            },
            DeleteCallbackResult {
                original: Some(confirmed.clone()),
                parsing_name: Some("item-confirmado".into()),
                recycled_path: None,
                failure: None,
                newly_created_present: true,
                original_present: true,
                hr_code: 0,
            },
        ];
        let (receipts, failures) = classify_delete_results(
            &[no_callback, no_identity, confirmed.clone()],
            &callbacks,
            &[],
            &HashMap::new(),
            None,
        );
        assert_eq!(
            receipts,
            vec![TrashReceipt {
                original: confirmed,
                trashed_path: None
            }]
        );
        assert_eq!(failures.len(), 2);
        assert_eq!((failures[0].source_index, failures[1].source_index), (0, 1));
        assert!(failures
            .iter()
            .all(|failure| failure.detail == TRASH_UNCONFIRMED_IDENTITY));
    }

    #[cfg(windows)]
    #[test]
    fn reciclaje_no_confirma_automaticamente_una_eliminacion_permanente() {
        use windows::Win32::UI::Shell::{
            FOFX_RECYCLEONDELETE, FOF_NOCONFIRMATION, FOF_WANTNUKEWARNING,
        };
        let flags = recycle_operation_flags();
        assert_ne!(flags.0 & FOFX_RECYCLEONDELETE.0, 0);
        assert_ne!(flags.0 & FOF_WANTNUKEWARNING.0, 0);
        assert_eq!(flags.0 & FOF_NOCONFIRMATION.0, 0);
    }

    #[cfg(windows)]
    #[test]
    fn recibo_confirmado_se_conserva_si_la_ruta_vuelve_a_ocuparse() {
        let path = PathBuf::from(r"C:\temp\recreado.txt");
        let callbacks = vec![DeleteCallbackResult {
            original: Some(path.clone()),
            parsing_name: Some("reciclado".into()),
            recycled_path: None,
            failure: None,
            newly_created_present: true,
            original_present: true,
            hr_code: 0,
        }];
        let (receipts, failures) = classify_delete_results(
            std::slice::from_ref(&path),
            &callbacks,
            std::slice::from_ref(&path),
            &HashMap::new(),
            None,
        );
        assert_eq!(
            receipts,
            vec![TrashReceipt {
                original: path,
                trashed_path: None
            }]
        );
        assert_eq!(failures.len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn papelera_recicla_el_junction_sin_seguir_su_destino() {
        use std::os::windows::fs::MetadataExt;
        use std::process::Command;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("destino real");
        let junction = dir.path().join("enlace a destino");
        std::fs::create_dir(&target).unwrap();
        let sentinel = target.join("conservar.txt");
        std::fs::write(&sentinel, b"debe permanecer intacto").unwrap();
        let output = Command::new("cmd.exe")
            .args([
                "/C",
                "mklink",
                "/J",
                junction.to_str().expect("ruta Windows válida"),
                target.to_str().expect("ruta Windows válida"),
            ])
            .output()
            .expect("mklink debe estar disponible en Windows");
        assert!(
            output.status.success(),
            "no se pudo crear el junction: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_ne!(
            std::fs::symlink_metadata(&junction)
                .unwrap()
                .file_attributes()
                & 0x400,
            0,
            "el fixture debe ser un reparse point"
        );

        let absolute = absolute_existing_paths(std::slice::from_ref(&junction)).unwrap();
        assert_eq!(absolute[0], std::path::absolute(&junction).unwrap());
        assert_ne!(absolute[0], std::fs::canonicalize(&junction).unwrap());

        let receipts =
            move_to_trash(std::slice::from_ref(&junction)).expect("el junction debe ir a Papelera");
        assert_eq!(receipts.len(), 1);
        assert!(!junction.exists(), "debe retirarse el junction original");
        assert!(target.is_dir(), "el destino real debe conservarse");
        assert_eq!(
            std::fs::read(&sentinel).unwrap(),
            b"debe permanecer intacto",
            "el contenido del destino no debe tocarse"
        );

        restore_from_trash(&receipts).expect("el junction debe poder restaurarse");
        assert!(junction.is_dir());
        assert!(
            std::fs::symlink_metadata(&junction)
                .unwrap()
                .file_attributes()
                & 0x400
                != 0
        );
        assert_eq!(std::fs::read(sentinel).unwrap(), b"debe permanecer intacto");
    }

    #[cfg(windows)]
    #[test]
    fn path_entry_exists_detecta_junction_colgante() {
        use std::process::Command;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("destino ya eliminado");
        let junction = dir.path().join("junction colgante");
        std::fs::create_dir(&target).unwrap();
        let output = Command::new("cmd.exe")
            .args([
                "/C",
                "mklink",
                "/J",
                junction.to_str().expect("ruta Windows válida"),
                target.to_str().expect("ruta Windows válida"),
            ])
            .output()
            .expect("mklink debe estar disponible en Windows");
        assert!(
            output.status.success(),
            "no se pudo crear el junction: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        std::fs::remove_dir(&target).unwrap();
        assert!(
            !junction.exists(),
            "Path::exists sigue el destino y debe detectar el junction como colgante"
        );
        assert!(
            path_entry_exists(&junction).unwrap(),
            "symlink_metadata debe seguir viendo la entrada reparse ocupada"
        );
    }

    #[cfg(windows)]
    #[test]
    fn restore_rechaza_junction_colgante_como_destino_ocupado() {
        use std::process::Command;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("destino ya eliminado");
        let junction = dir.path().join("junction ocupado");
        std::fs::create_dir(&target).unwrap();
        let output = Command::new("cmd.exe")
            .args([
                "/C",
                "mklink",
                "/J",
                junction.to_str().expect("ruta Windows válida"),
                target.to_str().expect("ruta Windows válida"),
            ])
            .output()
            .expect("mklink debe estar disponible en Windows");
        assert!(
            output.status.success(),
            "no se pudo crear el junction: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::remove_dir(&target).unwrap();

        let receipt = TrashReceipt {
            original: junction.clone(),
            trashed_path: None,
        };
        let mut enumeration_calls = 0;
        let result = restore_from_trash_with_enumerator(std::slice::from_ref(&receipt), || {
            enumeration_calls += 1;
            Err("un destino ocupado no debe consultar la Papelera".to_string())
        });

        let Err(TrashError::Failed(message)) = result else {
            panic!("la restauración debe rechazar el junction colgante");
        };
        assert!(message.contains("el destino está ocupado"), "{message}");
        assert_eq!(enumeration_calls, 0);
        assert!(path_entry_exists(&junction).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn restaurar_con_fallo_informa_que_recibos_volvieron() {
        let dir = tempfile::tempdir().unwrap();
        // Como en el runner de CI (`RUNNER~1`): se trabaja bajo un alias 8.3 si el volumen lo
        // genera, y el Shell informa los recibos en forma larga.
        let folder = dir.path().join("Carpeta larga de restauracion");
        std::fs::create_dir(&folder).unwrap();
        let folder = short_alias_of(&folder).unwrap_or(folder);
        let first = folder.join("vuelve.txt");
        let second = folder.join("ocupado.txt");
        std::fs::write(&first, b"uno").unwrap();
        std::fs::write(&second, b"dos").unwrap();
        let receipts = match move_to_trash(&[first.clone(), second.clone()]) {
            Ok(receipts) => receipts,
            Err(error) => {
                eprintln!("OMITIDO: el volumen del temporal no tiene Papelera utilizable: {error}");
                return;
            }
        };
        // Pase lo que pase (también si una aserción falla), nada queda en la Papelera real.
        let mut cleanup = TrashFixtureCleanup(receipts.clone());
        assert_eq!(receipts.len(), 2);
        let second_index = receipts
            .iter()
            // El recibo viene en forma larga; `second` puede tener componentes 8.3.
            .position(|r| same_path_normalizing(&r.original, &second))
            .expect("recibo del segundo");
        let first_index = 1 - second_index;
        // El segundo tiene ahora otro archivo en su ruta: ése no vuelve. Se restaura primero el
        // que sí puede volver.
        let ordered = vec![
            receipts[first_index].clone(),
            receipts[second_index].clone(),
        ];
        std::fs::write(&second, b"ocupante").unwrap();
        let failure = restore_from_trash_reporting(&ordered).expect_err("el segundo falla");
        cleanup.0 = ordered
            .iter()
            .zip(&failure.restored)
            .filter(|(_, restored)| !**restored)
            .map(|(receipt, _)| receipt.clone())
            .collect();
        assert_eq!(failure.restored, vec![true, false]);
        assert_eq!(std::fs::read(&first).unwrap(), b"uno");
        assert_eq!(std::fs::read(&second).unwrap(), b"ocupante");
    }

    /// Recibos de un fixture que siguen en la Papelera real: al soltarse los devuelve a su ruta
    /// (dentro del temporal del test; lo que la ocupe es del propio test y se quita antes).
    #[cfg(windows)]
    struct TrashFixtureCleanup(Vec<TrashReceipt>);

    #[cfg(windows)]
    impl Drop for TrashFixtureCleanup {
        fn drop(&mut self) {
            for receipt in std::mem::take(&mut self.0) {
                let _ = std::fs::remove_file(&receipt.original);
                if let Err(error) = restore_from_trash(std::slice::from_ref(&receipt)) {
                    eprintln!(
                        "limpieza: no se pudo sacar {} de la Papelera: {error}",
                        receipt.original.display()
                    );
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn restore_no_pisa_un_destino_que_aparece_durante_la_operacion() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("carrera.txt");
        std::fs::write(&original, b"contenido original").unwrap();
        let receipts = move_to_trash(std::slice::from_ref(&original)).expect("reciclar el fixture");
        assert!(!original.exists());

        RESTORE_RACE_HOOK.with(|hook| {
            hook.set(Some(|path| {
                std::fs::write(path, b"recien llegado").unwrap();
            }));
        });
        let result = restore_from_trash_with_enumerator(&receipts, || {
            Err("el test no debe necesitar enumeración".to_string())
        });
        RESTORE_RACE_HOOK.with(|hook| hook.set(None));

        assert_eq!(
            std::fs::read(&original).unwrap(),
            b"recien llegado",
            "el recién llegado no puede ser reemplazado"
        );
        let Err(TrashError::Failed(message)) = result else {
            panic!("restaurar con colisión debe reportar fallo, no éxito");
        };
        let (reported_original, reported_landed) = parse_restored_elsewhere(&message)
            .unwrap_or_else(|| panic!("detalle estructurado esperado: {message}"));
        // %TEMP% puede traer componentes 8.3 (RUNNER~1) y el Shell informa la forma larga:
        // se compara por identidad de ruta, no por texto.
        assert!(
            same_path_normalizing(std::path::Path::new(reported_original), &original),
            "original informado: {reported_original}"
        );
        assert!(!same_path_normalizing(
            std::path::Path::new(reported_landed),
            &original
        ));
        // El ítem se conservó con un nombre alternativo en la misma carpeta.
        let copies: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| *path != original)
            .collect();
        assert_eq!(
            copies.len(),
            1,
            "debe existir la copia restaurada renombrada"
        );
        assert_eq!(std::fs::read(&copies[0]).unwrap(), b"contenido original");
        std::fs::remove_file(&copies[0]).unwrap();
    }

    /// Alias 8.3 de una ruta existente, si el volumen lo genera y es distinto de la ruta dada.
    #[cfg(windows)]
    fn short_alias_of(path: &std::path::Path) -> Option<PathBuf> {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;

        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let required = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), None) };
        if required == 0 {
            return None;
        }
        let mut output = vec![0u16; required as usize];
        let written = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut output)) };
        if written == 0 || written as usize >= output.len() {
            return None;
        }
        let short = PathBuf::from(std::ffi::OsString::from_wide(&output[..written as usize]));
        (!windows_paths_equal(&short, path)).then_some(short)
    }

    /// Equivalencia de rutas para tests: normaliza cada lado UNA vez (forma larga) y compara
    /// por texto, igual que hace el código de producción.
    #[cfg(windows)]
    fn same_path_normalizing(left: &std::path::Path, right: &std::path::Path) -> bool {
        let normalize = |path: &std::path::Path| {
            long_path_name(path).unwrap_or_else(|_| long_form_of_original(path))
        };
        windows_paths_equal(&normalize(left), &normalize(right))
    }

    #[cfg(windows)]
    #[test]
    fn clasificar_miles_de_rutas_con_tilde_es_textual_y_correcto() {
        // Carpeta inexistente con `~`: si la comparación resolviera nombres 8.3 haría I/O por
        // cada par (O(N²)). Aquí todo debe resolverse por texto y clasificar bien.
        let paths: Vec<PathBuf> = (0..2000)
            .map(|index| PathBuf::from(format!(r"C:\no_existe~1\Proyecto~v2\archivo-{index}.txt")))
            .collect();
        let callbacks: Vec<DeleteCallbackResult> = paths
            .iter()
            .map(|path| DeleteCallbackResult {
                original: Some(path.clone()),
                parsing_name: Some("recycle-bin:item".into()),
                recycled_path: None,
                failure: None,
                newly_created_present: true,
                original_present: false,
                hr_code: 0,
            })
            .collect();
        let (receipts, failures) =
            classify_delete_results(&paths, &callbacks, &[], &HashMap::new(), None);
        assert!(failures.is_empty());
        assert_eq!(receipts.len(), paths.len());
        assert_eq!(receipts[1999].original, paths[1999]);
    }

    #[cfg(windows)]
    #[test]
    fn comparacion_de_rutas_no_colapsa_utf16_invalido_distinto() {
        use std::os::windows::ffi::OsStringExt;

        let mut left = r"C:\temp\item".encode_utf16().collect::<Vec<_>>();
        left.push(0xD800);
        let mut right = r"C:\temp\item".encode_utf16().collect::<Vec<_>>();
        right.push(0xD801);

        let left = PathBuf::from(std::ffi::OsString::from_wide(&left));
        let right = PathBuf::from(std::ffi::OsString::from_wide(&right));
        assert_ne!(left, right);
        assert!(
            !windows_paths_equal(&left, &right),
            "rutas UTF-16 distintas no deben coincidir por una conversión con sustitución"
        );
        assert!(windows_paths_equal(&left, &left));
    }

    #[cfg(windows)]
    #[test]
    fn shell_parsing_path_preserva_utf16_invalido_y_rutas_de_dispositivo() {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        for (input, expected) in [
            (r"\\?\C:\temp\archivo", r"C:\temp\archivo"),
            (
                r"\\?\UNC\servidor\share\archivo",
                r"\\servidor\share\archivo",
            ),
        ] {
            let mut original: Vec<u16> = input.encode_utf16().collect();
            original.push(0xD800);
            let mut wanted: Vec<u16> = expected.encode_utf16().collect();
            wanted.push(0xD800);
            let path = PathBuf::from(std::ffi::OsString::from_wide(&original));
            assert_eq!(
                shell_parsing_path(path)
                    .as_os_str()
                    .encode_wide()
                    .collect::<Vec<_>>(),
                wanted
            );
        }
        let device = PathBuf::from(r"\\?\Volume{12345678-1234-1234-1234-123456789012}\file");
        assert_eq!(shell_parsing_path(device.clone()), device);
    }

    #[cfg(windows)]
    #[test]
    fn comparacion_de_rutas_iguala_forma_corta_y_larga_de_una_ruta_existente() {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;

        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Carpeta larga con espacios");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("archivo largo.txt");
        std::fs::write(&file, b"x").unwrap();
        let wide: Vec<u16> = file.as_os_str().encode_wide().chain(Some(0)).collect();
        let required = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), None) };
        assert!(
            required > 0,
            "GetShortPathNameW falló para fixture existente"
        );
        let mut output = vec![0u16; required as usize];
        let written = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut output)) };
        assert!(written > 0 && (written as usize) < output.len());
        let short = PathBuf::from(std::ffi::OsString::from_wide(&output[..written as usize]));
        if windows_paths_equal(&short, &file) {
            eprintln!("OMITIDO: el volumen no genera nombres 8.3 (fsutil 8dot3name); no hay alias que comparar");
            return;
        }
        // La comparación es textual; la equivalencia corta/larga se logra normalizando UNA vez.
        assert!(!windows_paths_equal(&short, &file));
        assert!(same_path_normalizing(&short, &file));
        assert!(same_path_normalizing(&file, &short));
        // Un hermano inexistente no se resuelve: se conserva el resultado textual (distinto).
        let missing_short = short.with_file_name("NOEXIS~1.TXT");
        assert!(!same_path_normalizing(&missing_short, &file));
    }

    #[cfg(windows)]
    #[test]
    fn restore_con_recibo_en_forma_corta_y_sin_ruta_en_papelera_encuentra_el_item() {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;

        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Carpeta larga para recibo corto");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("archivo largo de recibo.txt");
        std::fs::write(&file, b"recibo corto").unwrap();
        let wide: Vec<u16> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
        let required = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), None) };
        assert!(
            required > 0,
            "GetShortPathNameW falló para fixture existente"
        );
        let mut output = vec![0u16; required as usize];
        let written = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut output)) };
        assert!(written > 0 && (written as usize) < output.len());
        let short_folder =
            PathBuf::from(std::ffi::OsString::from_wide(&output[..written as usize]));
        if windows_paths_equal(&short_folder, &folder) {
            eprintln!("OMITIDO: el volumen no genera nombres 8.3; no hay recibo en forma corta que probar");
            return;
        }
        let receipts = move_to_trash(std::slice::from_ref(&file)).expect("reciclar el fixture");
        assert!(!file.exists());
        // Recibo reconstruido: carpeta en forma corta y sin identidad cacheada.
        let short_receipt = TrashReceipt {
            original: short_folder.join(file.file_name().unwrap()),
            trashed_path: None,
        };
        // Fuerza el camino de enumeración (recibo reconstruido, sin identidad cacheada).
        recycle_item_names()
            .lock()
            .unwrap()
            .remove(&recycle_cache_key(&receipts[0]));
        drop(receipts);
        restore_from_trash(&[short_receipt]).expect("restaurar con recibo en forma corta");
        assert_eq!(std::fs::read(&file).unwrap(), b"recibo corto");
    }

    #[cfg(windows)]
    #[test]
    fn comparacion_de_rutas_con_tilde_inexistente_sigue_siendo_textual() {
        let left = std::path::Path::new(r"C:\no_existe_naygo\RUNNER~1\a.txt");
        let right = std::path::Path::new(r"C:\no_existe_naygo\runneradmin\a.txt");
        assert!(!windows_paths_equal(left, right));
        assert!(windows_paths_equal(left, left));
    }

    #[cfg(windows)]
    #[test]
    fn comparacion_de_rutas_conserva_semantica_insensible_a_caja_y_separadores() {
        assert!(windows_paths_equal(
            std::path::Path::new(r"C:\Temp\MiArchivo.txt"),
            std::path::Path::new("c:/temp/miarchivo.txt")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn alias_shell_recupera_la_ruta_original_sin_resolver_junctions() {
        let original = PathBuf::from(r"C:\Users\RUNNER~1\Temp\enlace");
        let shell_name = PathBuf::from(r"C:\Users\runneradmin\Temp\enlace");
        let mut aliases = HashMap::new();
        aliases.insert(shell_name, original.clone());
        assert_eq!(
            find_original_alias(
                &aliases,
                std::path::Path::new("c:/USERS/RUNNERADMIN/temp/enlace")
            ),
            Some(original)
        );
        assert!(find_original_alias(
            &aliases,
            std::path::Path::new(r"C:\Users\runneradmin\Temp\otro")
        )
        .is_none());
        aliases.insert(PathBuf::from(r"C:\case\A"), PathBuf::from("first"));
        aliases.insert(PathBuf::from(r"c:\case\a"), PathBuf::from("second"));
        assert!(find_original_alias(&aliases, std::path::Path::new("C:/CASE/a")).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn ruta_corta_se_recicla_y_restaura_por_identidad_shell() {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;

        let dir = tempfile::tempdir().unwrap();
        let folder = dir
            .path()
            .join("Carpeta larga para prueba de nombres cortos");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("archivo largo de papelera.txt");
        std::fs::write(&file, b"contenido de prueba").unwrap();
        let wide: Vec<u16> = file.as_os_str().encode_wide().chain(Some(0)).collect();
        let required = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), None) };
        assert!(
            required > 0,
            "GetShortPathNameW falló para fixture existente"
        );
        let mut output = vec![0u16; required as usize];
        let written = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut output)) };
        assert!(written > 0 && (written as usize) < output.len());
        let short = PathBuf::from(std::ffi::OsString::from_wide(&output[..written as usize]));
        if windows_paths_equal(&short, &file) {
            eprintln!("el volumen no expuso un alias 8.3 distinto; el test de mapeo sintético cubre la asociación");
            return;
        }
        let receipts = move_to_trash(std::slice::from_ref(&short)).expect("reciclar alias corto");
        assert_eq!(receipts.len(), 1);
        assert!(recycle_item_names()
            .lock()
            .unwrap()
            .by_original
            .contains_key(&recycle_cache_key(&receipts[0])));
        restore_from_trash_with_enumerator(&receipts, || Err("no debe enumerar".to_string()))
            .expect("restaurar usando la identidad del Shell");
        assert_eq!(std::fs::read(&file).unwrap(), b"contenido de prueba");
    }

    #[cfg(windows)]
    #[test]
    fn recibo_reconstruido_empareja_carpeta_shell_con_caja_y_separadores_distintos() {
        assert_ne!(
            std::path::Path::new("c:/users/usuario/documentos"),
            std::path::Path::new(r"C:\Users\Usuario\Documentos"),
            "la igualdad léxica de Path es demasiado estricta para una ruta Windows"
        );
        assert!(recycle_bin_entry_matches(
            Some("c:/users/usuario/documentos"),
            Some("informe.txt"),
            None,
            std::path::Path::new(r"C:\Users\Usuario\Documentos"),
            std::ffi::OsStr::new("informe.txt"),
        ));
        assert!(!recycle_bin_entry_matches(
            Some(r"C:\Users\Usuario\Otra carpeta"),
            Some("informe.txt"),
            None,
            std::path::Path::new(r"C:\Users\Usuario\Documentos"),
            std::ffi::OsStr::new("informe.txt"),
        ));
        assert!(!recycle_bin_entry_matches(
            Some(r"C:\Users\Usuario\Documentos"),
            Some("otro.txt"),
            None,
            std::path::Path::new(r"C:\Users\Usuario\Documentos"),
            std::ffi::OsStr::new("informe.txt"),
        ));
    }

    #[cfg(windows)]
    #[test]
    fn entrada_de_papelera_con_extension_oculta_se_empareja_por_la_ruta_fisica() {
        let parent = std::path::Path::new(r"C:\Users\Usuario\Documentos");
        let folder = Some(r"C:\Users\Usuario\Documentos");
        let matches = |display: &str, fs_path: Option<&str>, name: &str| {
            recycle_bin_entry_matches(
                folder,
                Some(display),
                fs_path,
                parent,
                std::ffi::OsStr::new(name),
            )
        };
        // Nombre para mostrar como ruta completa y sin extensión (extensiones ocultas).
        let hidden = r"C:\Users\Usuario\Documentos\informe";
        let physical = Some(r"C:\$Recycle.Bin\S-1-5-21-1\$RABCDEF.txt");
        assert!(matches(hidden, physical, "informe.txt"));
        assert!(matches(
            hidden,
            Some(r"C:\$Recycle.Bin\S-1-5-21-1\$RABCDEF.TXT"),
            "Informe.txt"
        ));
        // Nombre con extensión visible: sigue funcionando sin ruta física.
        assert!(matches("informe.txt", None, "informe.txt"));
        // Entrada `a` con otra extensión real: no es `a.txt`.
        assert!(!matches(
            r"C:\Users\Usuario\Documentos\a",
            Some(r"C:\$Recycle.Bin\S-1-5-21-1\$R000001.dat"),
            "a.txt"
        ));
        // Entrada cuyo nombre real no tiene extensión: no es `a.txt`.
        assert!(!matches(
            r"C:\Users\Usuario\Documentos\a",
            Some(r"C:\$Recycle.Bin\S-1-5-21-1\$R000002"),
            "a.txt"
        ));
        assert!(!matches(r"C:\Users\Usuario\Documentos\a", None, "a.txt"));
        // Carpeta distinta: nunca coincide aunque el nombre reconstruido sea igual.
        assert!(!recycle_bin_entry_matches(
            Some(r"C:\Otra"),
            Some(hidden),
            physical,
            parent,
            std::ffi::OsStr::new("informe.txt"),
        ));
    }

    #[cfg(windows)]
    #[test]
    fn enviar_un_archivo_a_papelera() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("borrame.txt");
        std::fs::write(&f, b"x").unwrap();
        assert!(f.exists());
        let receipts = move_to_trash(std::slice::from_ref(&f)).expect("move_to_trash falló");
        assert_eq!(receipts.len(), 1, "debe capturar el ítem de Papelera");
        assert!(!f.exists(), "el archivo debería haber ido a la papelera");
        assert!(
            recycle_item_names()
                .lock()
                .unwrap()
                .by_original
                .contains_key(&recycle_cache_key(&receipts[0])),
            "PostDeleteItem debe entregar el ítem real de Papelera"
        );
        let mut enumeration_calls = 0;
        restore_from_trash_with_enumerator(&receipts, || {
            enumeration_calls += 1;
            Err("el test no debe necesitar enumeración".to_string())
        })
        .expect("el recibo directo debe restaurarse sin enumerar la Papelera");
        assert_eq!(
            enumeration_calls, 0,
            "el recibo directo no debe enumerar la Papelera"
        );
        assert!(f.exists(), "el archivo debe volver a su ruta original");
    }

    /// El mismo archivo borrado dos veces deja dos entradas en Papelera con el mismo nombre y la
    /// misma carpeta. Cada recibo tiene que restaurar SU entrada, no la última ni la primera
    /// enumerada.
    #[cfg(windows)]
    #[test]
    fn mismo_archivo_borrado_dos_veces_restaura_la_entrada_de_cada_recibo() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("repetido.txt");
        std::fs::write(&f, b"primero").unwrap();
        let first = move_to_trash(std::slice::from_ref(&f)).expect("primer borrado");
        std::fs::write(&f, b"segundo").unwrap();
        let second = move_to_trash(std::slice::from_ref(&f)).expect("segundo borrado");

        restore_from_trash_with_enumerator(&first, || {
            Err("el recibo directo no debe enumerar".to_string())
        })
        .expect("restaurar el primer borrado");
        let restored_first = std::fs::read(&f).unwrap();
        // Dejar libre la ruta para el segundo recibo (y limpiar la Papelera aunque falle el test).
        std::fs::rename(&f, dir.path().join("primero.txt")).unwrap();
        restore_from_trash_with_enumerator(&second, || {
            Err("el recibo directo no debe enumerar".to_string())
        })
        .expect("restaurar el segundo borrado");
        assert_eq!(
            restored_first, b"primero",
            "el primer recibo es la primera entrada"
        );
        assert_eq!(std::fs::read(&f).unwrap(), b"segundo");
    }

    /// Igual que el anterior pero tras "reiniciar" (sin la caché de identidades): la enumeración
    /// de la Papelera elige cada entrada por la ruta física del recibo.
    #[cfg(windows)]
    #[test]
    fn recibo_reconstruido_de_un_borrado_repetido_restaura_su_entrada_por_enumeracion() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("repetido-sin-cache.txt");
        std::fs::write(&f, b"primero").unwrap();
        let first = move_to_trash(std::slice::from_ref(&f)).expect("primer borrado");
        std::fs::write(&f, b"segundo").unwrap();
        let second = move_to_trash(std::slice::from_ref(&f)).expect("segundo borrado");
        for receipt in first.iter().chain(&second) {
            recycle_item_names()
                .lock()
                .unwrap()
                .remove(&recycle_cache_key(receipt));
        }
        if let Err(error) = restore_from_trash(&first) {
            // Sesiones sin Explorer (runners alojados) pueden no enumerar la Papelera.
            eprintln!("OMITIDO: la Papelera no se pudo enumerar en esta sesión: {error}");
            return;
        }
        let restored_first = std::fs::read(&f).unwrap();
        std::fs::rename(&f, dir.path().join("primero.txt")).unwrap();
        restore_from_trash(&second).expect("restaurar el segundo borrado");
        assert_eq!(restored_first, b"primero");
        assert_eq!(std::fs::read(&f).unwrap(), b"segundo");
    }

    /// El recibo de Windows guarda la ruta física de la entrada (`$R…`) y su `$I` describe el
    /// archivo original: es lo que permite identificarla sin ambigüedad tras reiniciar Naygo.
    #[cfg(windows)]
    #[test]
    fn recibo_de_windows_apunta_a_la_entrada_fisica_y_su_i_describe_el_original() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("con-indice.txt");
        std::fs::write(&f, b"12345").unwrap();
        let receipts = move_to_trash(std::slice::from_ref(&f)).expect("borrado");
        let trashed = receipts[0]
            .trashed_path
            .clone()
            .expect("el recibo conserva la ruta física en Papelera");
        let index_path =
            naygo_core::recycle_index::recycle_index_path(&trashed).expect("forma $R…");
        let index = naygo_core::recycle_index::parse_recycle_index(
            &std::fs::read(&index_path).expect("$I legible"),
        );
        restore_from_trash_with_enumerator(&receipts, || {
            Err("el recibo directo no debe enumerar".to_string())
        })
        .expect("restaurar");
        let index = index.expect("$I válido");
        use std::os::windows::ffi::OsStringExt;
        let original = PathBuf::from(std::ffi::OsString::from_wide(&index.original_path));
        assert!(windows_paths_equal(&original, &receipts[0].original));
        assert_eq!(index.original_size, 5);
    }

    /// La ruta original de un recibo puede venir con prefijo extendido (`\\?\`, `\\?\UNC\`) y la
    /// del `$I` sin él (o al revés): ambas se comparan en su forma de parsing habitual.
    #[cfg(windows)]
    #[test]
    fn el_original_del_i_se_compara_sin_prefijos_extendidos() {
        let same =
            |a: &str, b: &str| same_original_path(std::path::Path::new(a), std::path::Path::new(b));
        assert!(same(r"\\?\C:\Datos\informe.txt", r"C:\Datos\informe.txt"));
        assert!(same(r"c:\datos\INFORME.TXT", r"\\?\C:\Datos\informe.txt"));
        assert!(same(r"\\?\UNC\srv\share\a.txt", r"\\srv\share\a.txt"));
        assert!(!same(
            r"\\?\C:\Datos\informe.txt",
            r"C:\Datos\informe.txt.txt"
        ));
    }

    /// Sin ruta física, la clave de la caché es la ruta original: dos borrados del mismo archivo en
    /// la sesión comparten clave. La caché no puede decir cuál es cuál, así que deja de responder
    /// por esa clave (la restauración pasa por la enumeración, que comprueba el `$I`).
    #[cfg(windows)]
    #[test]
    fn cache_con_dos_recibos_de_la_misma_clave_no_elige_ninguno() {
        let mut cache = RecycleItemNames::default();
        let key = PathBuf::from(r"C:\Datos\informe.txt");
        cache.insert(key.clone(), "primero".into());
        assert_eq!(cache.get(&key), Some(&std::ffi::OsString::from("primero")));
        cache.insert(key.clone(), "segundo".into());
        assert_eq!(cache.get(&key), None, "clave ambigua");
        // Restaurar uno no la vuelve confiable: el otro recibo sigue compartiéndola.
        cache.remove(&key);
        assert_eq!(cache.get(&key), None);
        // Otras claves no se ven afectadas.
        let other = PathBuf::from(r"C:\Datos\otro.txt");
        cache.insert(other.clone(), "otro".into());
        assert_eq!(cache.get(&other), Some(&std::ffi::OsString::from("otro")));
    }

    /// Recibo reconstruido (sin la caché de identidades, p. ej. tras reiniciar): con la ruta
    /// física se elige esa entrada exacta; sin ella, la única del `$I` con la misma ruta original
    /// (si hay varias, ninguna). `informe.txt.txt` se ve como `informe.txt` con extensiones
    /// ocultas, pero su `$I` dice otra cosa.
    #[cfg(windows)]
    #[test]
    fn seleccion_de_entrada_usa_la_ruta_fisica_y_el_indice() {
        let folder = r"C:\Users\Ana\Documentos";
        let candidate = |display: &str, fs: &str, index: Option<(&str, u64)>| RecycleCandidate {
            deleted_from: Some(folder.to_string()),
            display_name: Some(display.to_string()),
            fs_path: Some(fs.to_string()),
            index: index.map(|(path, at)| (PathBuf::from(path), at)),
        };
        let candidates = vec![
            // Con extensiones ocultas se muestra igual que `informe.txt`.
            candidate(
                "informe.txt",
                r"C:\$Recycle.Bin\S-1\$RDOBLE.txt",
                Some((r"C:\Users\Ana\Documentos\informe.txt.txt", 50)),
            ),
            candidate(
                "informe.txt",
                r"C:\$Recycle.Bin\S-1\$RVIEJO.txt",
                Some((r"C:\Users\Ana\Documentos\informe.txt", 10)),
            ),
            candidate(
                "informe.txt",
                r"C:\$Recycle.Bin\S-1\$RNUEVO.txt",
                Some((r"c:\users\ana\documentos\INFORME.TXT", 30)),
            ),
        ];
        let original = std::path::Path::new(r"C:\Users\Ana\Documentos\informe.txt");
        // Ruta física conocida: esa entrada, aunque haya otra más reciente.
        assert_eq!(
            select_recycle_entry(
                &candidates,
                original,
                Some(std::path::Path::new(r"C:\$Recycle.Bin\S-1\$RVIEJO.txt"))
            ),
            RecycleSelection::Found(1)
        );
        // Ruta física que ya no está: no se cae a otra entrada parecida.
        assert_eq!(
            select_recycle_entry(
                &candidates,
                original,
                Some(std::path::Path::new(r"C:\$Recycle.Bin\S-1\$RVACIADO.txt"))
            ),
            RecycleSelection::Missing
        );
        // Recibo sin ruta física y DOS entradas cuyo `$I` dice exactamente la ruta original: no se
        // adivina cuál (nunca la `.txt.txt`, tampoco «la más reciente»).
        assert_eq!(
            select_recycle_entry(&candidates, original, None),
            RecycleSelection::Uncertain
        );
        let doble = std::path::Path::new(r"C:\Users\Ana\Documentos\informe.txt.txt");
        assert_eq!(
            select_recycle_entry(&candidates, doble, None),
            RecycleSelection::Found(0)
        );
        // Una sola coincidencia exacta: esa.
        assert_eq!(
            select_recycle_entry(&candidates[..2], original, None),
            RecycleSelection::Found(1)
        );

        // `$I` ilegible: se mantiene la comparación por carpeta y nombre visible.
        let unindexed = vec![candidate(
            "informe.txt",
            r"C:\$Recycle.Bin\S-1\$RX.txt",
            None,
        )];
        assert_eq!(
            select_recycle_entry(&unindexed, original, None),
            RecycleSelection::Found(0)
        );
        // Dos sin `$I` legible que calzan por carpeta y nombre: tampoco se adivina.
        let twice = vec![unindexed[0].clone(), unindexed[0].clone()];
        assert_eq!(
            select_recycle_entry(&twice, original, None),
            RecycleSelection::Uncertain
        );
        // Pero un `$I` legible que no coincide descarta la entrada.
        let other = vec![candidate(
            "informe.txt",
            r"C:\$Recycle.Bin\S-1\$RY.txt",
            Some((r"C:\Users\Ana\Documentos\informe.txt.txt", 1)),
        )];
        assert_eq!(
            select_recycle_entry(&other, original, None),
            RecycleSelection::Missing
        );
    }

    /// `$I` v2 de prueba: versión, tamaño, FILETIME, largo en caracteres (con NUL) y la ruta.
    #[cfg(windows)]
    fn fake_recycle_index(original: &str) -> Vec<u8> {
        let wide: Vec<u16> = original.encode_utf16().chain(Some(0)).collect();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&2u64.to_le_bytes());
        bytes.extend_from_slice(&5u64.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&(wide.len() as u32).to_le_bytes());
        for unit in wide {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    /// Defensa ante un `$R…` reutilizado: si el `$I` de la entrada física del recibo no declara
    /// el mismo original (o no se puede leer), no se restaura nada y se avisa.
    #[cfg(windows)]
    #[test]
    fn entrada_fisica_cuyo_i_no_declara_el_original_no_se_restaura() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("mio.txt");
        let recycled = dir.path().join("$RABC123.txt");
        std::fs::write(&recycled, b"otro").unwrap();
        std::fs::write(
            dir.path().join("$IABC123.txt"),
            fake_recycle_index(&dir.path().join("ajeno.txt").to_string_lossy()),
        )
        .unwrap();
        let receipt = TrashReceipt {
            original: original.clone(),
            trashed_path: Some(recycled.clone()),
        };
        let error = restore_from_trash_with_enumerator(std::slice::from_ref(&receipt), || {
            panic!("no debe buscar otra entrada")
        })
        .unwrap_err()
        .to_string();
        assert!(
            parse_restore_uncertain(&error).is_some(),
            "detalle estructurado: {error:?}"
        );
        assert!(recycled.exists() && !original.exists(), "no se tocó nada");

        // Sin `$I` legible tampoco se arriesga.
        std::fs::remove_file(dir.path().join("$IABC123.txt")).unwrap();
        let error = restore_from_trash_with_enumerator(std::slice::from_ref(&receipt), || {
            panic!("no debe buscar otra entrada")
        })
        .unwrap_err()
        .to_string();
        assert!(parse_restore_uncertain(&error).is_some(), "{error:?}");
        assert!(recycled.exists() && !original.exists());
    }

    #[cfg(windows)]
    #[test]
    fn recibo_reconstruido_reporta_si_falta_el_enumerador_de_papelera() {
        let dir = tempfile::tempdir().unwrap();
        let receipt = TrashReceipt {
            original: dir.path().join("ya-no-existe.txt"),
            trashed_path: None,
        };
        let mut enumeration_calls = 0;
        let result = restore_from_trash_with_enumerator(std::slice::from_ref(&receipt), || {
            enumeration_calls += 1;
            Err("proveedor de Papelera no disponible".to_string())
        });

        let Err(TrashError::Failed(message)) = result else {
            panic!("el recibo reconstruido debe propagar el fallo del enumerador");
        };
        assert_eq!(enumeration_calls, 1, "el respaldo se intenta una sola vez");
        assert!(message.contains("ya no está en Papelera"));
        assert!(message.contains("proveedor de Papelera no disponible"));
    }

    #[cfg(windows)]
    #[test]
    fn cache_de_recibos_conserva_los_mas_recientes_en_orden_fifo() {
        let mut cache = RecycleItemNames::default();
        let paths: Vec<_> = (0..=RECYCLE_ITEM_NAME_CAPACITY)
            .map(|index| PathBuf::from(format!("item-{index}")))
            .collect();

        for (index, path) in paths.iter().take(RECYCLE_ITEM_NAME_CAPACITY).enumerate() {
            cache.insert(path.clone(), format!("parsing-{index}").into());
        }
        // Reinsertar una clave la vuelve reciente antes de que se supere la capacidad (y ambigua:
        // dos recibos la comparten).
        cache.insert(paths[0].clone(), "parsing-0-new".into());
        cache.insert(
            paths[RECYCLE_ITEM_NAME_CAPACITY].clone(),
            format!("parsing-{}", RECYCLE_ITEM_NAME_CAPACITY).into(),
        );

        assert!(cache.by_original.contains_key(&paths[0]));
        assert!(cache.get(&paths[0]).is_none());
        assert!(cache.get(&paths[1]).is_none());
        assert!(cache.get(&paths[RECYCLE_ITEM_NAME_CAPACITY]).is_some());
        assert_eq!(cache.by_original.len(), RECYCLE_ITEM_NAME_CAPACITY);
    }

    #[cfg(windows)]
    #[test]
    fn cache_de_identidad_shell_preserva_utf16_no_valido() {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let original = PathBuf::from(r"C:\temp\original");
        let value = std::ffi::OsString::from_wide(&[b'X' as u16, 0xD800]);
        let mut cache = RecycleItemNames::default();
        cache.insert(original.clone(), value);
        assert_eq!(
            cache
                .get(&original)
                .unwrap()
                .encode_wide()
                .collect::<Vec<_>>(),
            [b'X' as u16, 0xD800]
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn papelera_no_windows_se_informa_como_no_soportada() {
        assert!(matches!(move_to_trash(&[]), Err(TrashError::NotSupported)));
        assert!(matches!(
            restore_from_trash(&[]),
            Err(TrashError::NotSupported)
        ));
    }
}
