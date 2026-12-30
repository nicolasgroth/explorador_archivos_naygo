// Naygo — helpers de ventana Win32 (coordenadas, foco, barra de tareas). Aislado en platform.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Utilidades de ventana que tocan Win32, mantenidas en `platform` para respetar el
//! aislamiento de capas: la UI nunca llama a `windows::Win32::*` directo.
//!
//! Por ahora solo expone [`screen_to_client`]: convierte un punto de PANTALLA (físico) a
//! coordenadas de CLIENTE (físicas) de una ventana. Lo necesita el drag&drop OLE: el SO
//! entrega el punto del drop en coords de pantalla, pero el hit-testing de paneles trabaja
//! en coords de contenido (un sistema anclado al área de cliente). `ScreenToClient` descuenta
//! el marco y la barra de título nativos del SO de un solo golpe; restar manualmente el origen
//! exterior de la ventana (lo que devuelve `window().position()`) es incorrecto porque ese
//! origen incluye el borde/título nativos.

/// Consulta de estado de ventana, sin filesystem: una ventana minimizada conserva
/// WS_VISIBLE, por lo que hay que comprobar también IsIconic. No exige foreground.
#[cfg(windows)]
pub fn content_visible(hwnd: isize) -> bool {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{IsIconic, IsWindowVisible},
    };
    if hwnd == 0 {
        return false;
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
}

/// ¿Windows descartó parte de lo dibujado en `hwnd` y espera que se pinte de nuevo? Solo tiene
/// sentido al atender un `WM_PAINT`: un repintado pedido por la propia app no deja región.
#[cfg(windows)]
pub fn os_invalidated(hwnd: isize) -> bool {
    use windows::Win32::{Foundation::HWND, Graphics::Gdi::GetUpdateRect};
    hwnd != 0
        && unsafe { GetUpdateRect(HWND(hwnd as *mut core::ffi::c_void), None, false).as_bool() }
}

/// Convierte el punto de PANTALLA `(screen_x, screen_y)` (píxeles físicos) a coordenadas de
/// CLIENTE (píxeles físicos) de la ventana `hwnd` mediante `ScreenToClient`. El origen del
/// área de cliente queda bajo el marco y la barra de título nativos del SO, así que el
/// resultado ya no incluye ese desfase.
///
/// Devuelve `None` si `hwnd` es nulo o si la llamada al SO falla (p. ej. handle inválido) —
/// el llamador debe caer a un plan B, nunca paniquear (el filesystem y el SO son hostiles).
/// En no-Windows es un stub que siempre devuelve `None`.
#[cfg(windows)]
pub fn screen_to_client(hwnd: isize, screen_x: i32, screen_y: i32) -> Option<(i32, i32)> {
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::ScreenToClient;

    if hwnd == 0 {
        return None;
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let mut pt = POINT {
        x: screen_x,
        y: screen_y,
    };
    // ScreenToClient modifica `pt` in-place y devuelve FALSE si falla.
    let ok = unsafe { ScreenToClient(hwnd, &mut pt).as_bool() };
    if ok {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

/// Stub no-Windows: la conversión de coordenadas de ventana no existe fuera de Windows.
#[cfg(not(windows))]
pub fn screen_to_client(_hwnd: isize, _screen_x: i32, _screen_y: i32) -> Option<(i32, i32)> {
    None
}

/// Convierte el punto `(client_x, client_y)` del área de CLIENTE de `hwnd` (píxeles físicos) a
/// coordenadas de PANTALLA con `ClientToScreen`. Es la inversa de [`screen_to_client`]: suma el
/// marco y la barra de título nativos, que la posición exterior de la ventana no descuenta (un
/// menú anclado con esa posición quedaba unos 8 px a la izquierda y 31 px arriba a 100 %).
///
/// `None` si `hwnd` es nulo o la llamada falla; en no-Windows siempre `None`.
#[cfg(windows)]
pub fn client_to_screen(hwnd: isize, client_x: i32, client_y: i32) -> Option<(i32, i32)> {
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;

    if hwnd == 0 {
        return None;
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let mut pt = POINT {
        x: client_x,
        y: client_y,
    };
    let ok = unsafe { ClientToScreen(hwnd, &mut pt).as_bool() };
    if ok {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

/// Stub no-Windows: la conversión de coordenadas de ventana no existe fuera de Windows.
#[cfg(not(windows))]
pub fn client_to_screen(_hwnd: isize, _client_x: i32, _client_y: i32) -> Option<(i32, i32)> {
    None
}

/// Trae la ventana `hwnd` al frente y le da el foco del teclado de verdad. Lo necesita el flujo
/// de drag&drop: tras el bucle modal de `DoDragDrop` (OLE), la ventana de Naygo deja de ser la
/// *foreground window* del SO, así que el primer clic en un modal de operación solo REACTIVA la
/// ventana y no llega al botón. Llamando esto justo después de recibir el drop, la ventana ya
/// está activa cuando aparece el modal y el primer clic acciona el botón.
///
/// Windows niega `SetForegroundWindow` a un proceso que no posee el foco (regla anti-robo de
/// foco). El truco estándar para saltarla: ADJUNTAR temporalmente nuestra cola de entrada a la
/// del hilo que SÍ tiene el foreground (`AttachThreadInput`); mientras están adjuntas, el SO nos
/// trata como "el mismo input" y `SetForegroundWindow` sí toma efecto. Luego se desadjunta. Es lo
/// que hacen los gestores de ventanas para activar de verdad una ventana propia.
///
/// Tolerante por diseño (el SO es hostil): si `hwnd` es nulo no hace nada; todos los resultados
/// de las llamadas Win32 se ignoran a propósito — nunca paniquea. Si el foreground es nuestro
/// mismo hilo, o no hay foreground, se omite el attach. En no-Windows es un stub no-op.
#[cfg(windows)]
pub fn bring_to_front(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
    };

    if hwnd == 0 {
        return;
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    unsafe {
        // Hilo de la ventana que actualmente tiene el foreground, y el nuestro (el de la UI).
        let fg = GetForegroundWindow();
        let fg_thread = if fg.0.is_null() {
            0
        } else {
            // Sin necesitar el PID (segundo argumento None): solo queremos el id de hilo.
            GetWindowThreadProcessId(fg, None)
        };
        let our_thread = GetCurrentThreadId();

        // Solo adjuntamos si el foreground pertenece a OTRO hilo (adjuntar un hilo a sí mismo es
        // inválido). `fg_thread == 0` = no hay foreground válido: intentamos activar igual.
        let attach = fg_thread != 0 && fg_thread != our_thread;
        if attach {
            // El resultado (BOOL) se ignora: si el attach falla, el SetForegroundWindow de abajo
            // simplemente puede ser denegado, pero BringWindowToTop igual re-eleva la ventana.
            let _ = AttachThreadInput(our_thread, fg_thread, true);
        }

        let _ = SetForegroundWindow(hwnd);
        let _ = BringWindowToTop(hwnd);

        if attach {
            // Desadjuntar SIEMPRE que hayamos adjuntado, pase lo que pase con lo de arriba.
            let _ = AttachThreadInput(our_thread, fg_thread, false);
        }
    }
}

/// Stub no-Windows: traer la ventana al frente es específico de Win32.
#[cfg(not(windows))]
pub fn bring_to_front(_hwnd: isize) {}

/// ¿Es `hwnd` la ventana en primer plano (foreground) del SO ahora mismo? Lo usa el hotkey
/// global para decidir si Naygo ya está al frente (entonces el atajo la esconde) o no (entonces
/// la trae al frente), sin exponer `windows::Win32::*` fuera de esta capa.
///
/// `hwnd` nulo → `false` (nunca es la foreground). En no-Windows es un stub que siempre
/// devuelve `false`.
#[cfg(windows)]
pub fn is_foreground(hwnd: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    if hwnd == 0 {
        return false;
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    unsafe { GetForegroundWindow() == hwnd }
}

/// Stub no-Windows: no hay noción de foreground window fuera de Win32.
#[cfg(not(windows))]
pub fn is_foreground(_hwnd: isize) -> bool {
    false
}

/// Marca `hwnd` como "siempre encima" (topmost) sin moverla, redimensionarla ni robarle el foco.
/// Se usa para el splash de arranque: la ventana principal se muestra casi a la vez y, sin esto, el
/// splash quedaba DETRÁS y no se veía. Tolerante (hwnd nulo → no-op; resultado Win32 ignorado).
#[cfg(windows)]
pub fn set_topmost(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };

    if hwnd == 0 {
        return;
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Stub no-Windows: "topmost" es específico de Win32.
#[cfg(not(windows))]
pub fn set_topmost(_hwnd: isize) {}

/// Tiempo máximo entre los dos clics de un doble clic, según la configuración del mouse en Windows.
#[cfg(windows)]
pub fn double_click_time() -> std::time::Duration {
    // SAFETY: sin parámetros ni punteros; solo lee un valor de la sesión.
    let millis = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
    std::time::Duration::from_millis(u64::from(millis))
}

/// Fuera de Windows: el valor por defecto habitual.
#[cfg(not(windows))]
pub fn double_click_time() -> std::time::Duration {
    std::time::Duration::from_millis(500)
}

/// Tamaño en píxeles físicos de la pantalla primaria: (ancho, alto). Se usa para centrar
/// ventanas auxiliares (p. ej. el splash) — sin él, Win32 las coloca por defecto arriba a la
/// izquierda. Tolerante: ante cualquier fallo devuelve (1920, 1080).
#[cfg(windows)]
pub fn primary_screen_size() -> (i32, i32) {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    unsafe {
        let w = GetSystemMetrics(SM_CXSCREEN);
        let h = GetSystemMetrics(SM_CYSCREEN);
        if w > 0 && h > 0 {
            (w, h)
        } else {
            (1920, 1080)
        }
    }
}

/// Stub no-Windows.
#[cfg(not(windows))]
pub fn primary_screen_size() -> (i32, i32) {
    (1920, 1080)
}

/// Oculta o muestra el botón de la ventana en la BARRA DE TAREAS (no la bandeja del reloj). Se usa
/// para el arranque en bandeja por autostart: la ventana existe pero no debe tener botón en la
/// barra de tareas ni "flashear" al arrancar. Se logra alternando el estilo extendido
/// `WS_EX_TOOLWINDOW` (una *tool window* no aparece en la barra de tareas) frente a
/// `WS_EX_APPWINDOW` (fuerza la presencia normal). Cambiar el estilo extendido requiere ocultar y
/// re-mostrar la ventana para que el SO re-evalúe su presencia en la barra de tareas.
///
/// - `visible == false`: quita el botón y deja la ventana OCULTA (`SW_HIDE`) — el arranque en
///   bandeja quiere exactamente eso; la app sigue viva por el ícono del tray.
/// - `visible == true`: devuelve el botón y RE-MUESTRA la ventana (`SW_SHOW`). Idempotente: llamar
///   con `true` cuando ya era una ventana normal no rompe nada (solo re-afirma el estilo y muestra).
///
/// Tolerante por diseño (el SO es hostil): `hwnd` nulo → no-op; todos los resultados de las
/// llamadas Win32 se ignoran a propósito, nunca paniquea. En no-Windows es un stub no-op.
#[cfg(windows)]
pub fn set_taskbar_visible(hwnd: isize, visible: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, ShowWindow, GWL_EXSTYLE, SW_HIDE, SW_SHOW,
        WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    if hwnd == 0 {
        return;
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    unsafe {
        // Ocultar antes de cambiar el estilo: el SO solo re-evalúa la presencia en la barra de
        // tareas al re-mostrar, así que hay que ocultar y (si procede) volver a mostrar.
        let _ = ShowWindow(hwnd, SW_HIDE);
        let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if visible {
            // Ventana normal: fuera el flag de tool-window, dentro el de app-window.
            ex &= !(WS_EX_TOOLWINDOW.0 as isize);
            ex |= WS_EX_APPWINDOW.0 as isize;
        } else {
            // Tool-window (sin botón en la barra de tareas).
            ex |= WS_EX_TOOLWINDOW.0 as isize;
            ex &= !(WS_EX_APPWINDOW.0 as isize);
        }
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
        // Solo re-mostrar si queremos que sea visible; si la ocultamos para la bandeja, la dejamos
        // oculta (el SW_HIDE de arriba ya la escondió).
        if visible {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
    }
}

/// Stub no-Windows: mostrar/ocultar el botón de la barra de tareas es específico de Win32.
#[cfg(not(windows))]
pub fn set_taskbar_visible(_hwnd: isize, _visible: bool) {}

/// Pone en `hwnd` el ícono embebido en el `.exe` (título, Alt+Tab y barra de tareas). winit crea
/// la ventana sin ícono y Windows dibuja uno genérico en el título; el de la barra de tareas sí
/// salía porque se toma del ejecutable. Devuelve `false` si no hay ventana o el ejecutable no
/// trae ícono (los de pruebas, por ejemplo).
#[cfg(windows)]
pub fn set_app_icon(hwnd: isize) -> bool {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, ICON_BIG, ICON_SMALL, SM_CXICON, SM_CXSMICON, WM_SETICON,
    };

    // Un par de íconos por proceso: la ventana no toma posesión de ellos y viven hasta el cierre.
    static ICONS: std::sync::OnceLock<Option<(isize, isize)>> = std::sync::OnceLock::new();

    if hwnd == 0 {
        return false;
    }
    let icons =
        ICONS.get_or_init(|| Some((load_app_icon(SM_CXSMICON)?, load_app_icon(SM_CXICON)?)));
    let Some((small, big)) = *icons else {
        return false;
    };
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    for (kind, icon) in [(ICON_SMALL, small), (ICON_BIG, big)] {
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(kind as usize)),
                Some(LPARAM(icon)),
            );
        }
    }
    true
}

/// Carga el ícono del ejecutable en el tamaño que Windows usa para `metric`. El `.ico` trae varias
/// medidas, así que se elige la que corresponde en vez de achicar una grande.
#[cfg(windows)]
fn load_app_icon(
    metric: windows::Win32::UI::WindowsAndMessaging::SYSTEM_METRICS_INDEX,
) -> Option<isize> {
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, LoadImageW, IMAGE_ICON, LR_DEFAULTCOLOR,
    };

    /// Id del ícono de la app: el que asigna `winresource::set_icon` en `ui-slint/build.rs`.
    const APP_ICON_ID: usize = 1;

    unsafe {
        let module = GetModuleHandleW(PCWSTR::null()).ok()?;
        let size = GetSystemMetrics(metric);
        // Sin LR_SHARED: con él Windows devuelve el primer tamaño cargado aunque se pida otro.
        LoadImageW(
            Some(module.into()),
            PCWSTR(APP_ICON_ID as *const u16),
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        )
        .ok()
        .map(|handle| handle.0 as isize)
    }
}

/// Stub no-Windows: el ícono de la ventana lo define cada escritorio.
#[cfg(not(windows))]
pub fn set_app_icon(_hwnd: isize) -> bool {
    false
}

/// Estado del progreso sobre el botón de la ventana en la barra de tareas. Los porcentajes van
/// de 0 a 100. Es un valor plano (sin COM) para que la capa UI decida y compare estados sin
/// tocar Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskbarProgressState {
    /// Sin progreso (el botón normal).
    NoProgress,
    /// Barra animada sin porcentaje (se está planificando).
    Indeterminate,
    /// Barra verde con el porcentaje.
    Normal(u8),
    /// Barra amarilla con el porcentaje (todas las operaciones en pausa).
    Paused(u8),
    /// Barra roja con el porcentaje (una operación terminó con fallos).
    Error(u8),
}

/// Envoltorio de `ITaskbarList3` para el progreso en el botón de la barra de tareas. Se crea UNA
/// vez en el hilo de UI (el objeto COM es de apartamento: no es `Send` y no debe cruzar hilos).
/// Cada llamada es barata, pero todas devuelven `Result`: si el botón aún no existe (ventana
/// recién creada o escondida en la bandeja) la llamada falla y el llamador reintenta después.
#[cfg(windows)]
pub struct TaskbarList {
    list: windows::Win32::UI::Shell::ITaskbarList3,
}

#[cfg(windows)]
impl TaskbarList {
    /// Crea el objeto COM. Asegura COM en el hilo llamador (apartamento STA): el hilo de UI ya
    /// viene OLE-inicializado por winit, así que `CoInitializeEx` devuelve `S_FALSE` y solo suma
    /// una referencia que se conserva toda la vida del proceso (no se llama `CoUninitialize`: el
    /// objeto vive hasta el cierre). Si el hilo estuviera en MTA (`RPC_E_CHANGED_MODE`), COM
    /// igual está disponible y se sigue. Nunca paniquea: cualquier fallo vuelve como `Err`.
    pub fn new() -> Result<Self, String> {
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
        // SAFETY: inicialización COM estándar en el hilo actual; el resultado solo se registra.
        let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if init.is_err() {
            tracing::debug!("barra de tareas: CoInitializeEx devolvió {init:?}; se sigue");
        }
        // SAFETY: CLSID/IID oficiales de la barra de tareas; COM ya está disponible en el hilo.
        let list: ITaskbarList3 =
            unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| format!("CoCreateInstance(TaskbarList): {e}"))?;
        // SAFETY: `HrInit` es obligatorio antes de usar la interfaz.
        unsafe { list.HrInit() }.map_err(|e| format!("ITaskbarList::HrInit: {e}"))?;
        Ok(TaskbarList { list })
    }

    /// Aplica `state` sobre el botón de `hwnd`. `hwnd` nulo → `Err` sin tocar el SO.
    pub fn set(&self, hwnd: isize, state: TaskbarProgressState) -> Result<(), String> {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::{
            TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
        };
        if hwnd == 0 {
            return Err("HWND nulo".into());
        }
        let hwnd = HWND(hwnd as *mut core::ffi::c_void);
        let (flag, value) = match state {
            TaskbarProgressState::NoProgress => (TBPF_NOPROGRESS, None),
            TaskbarProgressState::Indeterminate => (TBPF_INDETERMINATE, None),
            TaskbarProgressState::Normal(p) => (TBPF_NORMAL, Some(p)),
            TaskbarProgressState::Paused(p) => (TBPF_PAUSED, Some(p)),
            TaskbarProgressState::Error(p) => (TBPF_ERROR, Some(p)),
        };
        // SAFETY: interfaz inicializada en `new`, en este mismo hilo; HWND de nuestra ventana.
        unsafe {
            // El valor primero: desde «sin progreso»/«indeterminado» `SetProgressValue` pasa a
            // normal; luego el estado fija el color definitivo (pausa amarilla, error rojo).
            if let Some(p) = value {
                self.list
                    .SetProgressValue(hwnd, u64::from(p.min(100)), 100)
                    .map_err(|e| format!("SetProgressValue: {e}"))?;
            }
            self.list
                .SetProgressState(hwnd, flag)
                .map_err(|e| format!("SetProgressState: {e}"))?;
        }
        Ok(())
    }
}

/// Stub no-Windows: no hay barra de tareas con progreso; crear el envoltorio siempre falla y la
/// UI simplemente no muestra progreso fuera del título.
#[cfg(not(windows))]
pub struct TaskbarList;

#[cfg(not(windows))]
impl TaskbarList {
    pub fn new() -> Result<Self, String> {
        Err("barra de tareas no disponible fuera de Windows".into())
    }

    pub fn set(&self, _hwnd: isize, _state: TaskbarProgressState) -> Result<(), String> {
        Err("barra de tareas no disponible fuera de Windows".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los ejecutables de prueba no llevan el ícono de la app: debe avisarlo, no fallar.
    #[test]
    fn sin_ventana_o_sin_icono_embebido_no_hace_nada() {
        assert!(!set_app_icon(0));
        assert!(!set_app_icon(-1));
    }

    /// HWND nulo → `None` (sin tocar el SO; evita pasar un handle inválido a Win32).
    #[test]
    fn screen_to_client_hwnd_nulo_es_none() {
        assert_eq!(screen_to_client(0, 100, 200), None);
    }

    /// HWND nulo → `Err` sin llamar al SO (el envoltorio nunca pasa un handle inválido).
    #[cfg(windows)]
    #[test]
    fn barra_de_tareas_con_hwnd_nulo_es_error() {
        // En un hilo de test sin ventana igual se puede crear el objeto COM; si el entorno no lo
        // permite (sesión sin shell), basta con que `new` devuelva `Err` sin paniquear.
        if let Ok(list) = TaskbarList::new() {
            assert!(list.set(0, TaskbarProgressState::Normal(50)).is_err());
        }
    }
}
