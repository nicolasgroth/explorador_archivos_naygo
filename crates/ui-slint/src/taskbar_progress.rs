// Naygo — progreso global de las operaciones: porcentaje del título y estado de la barra de tareas.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Dos piezas puras (sin COM ni Slint) y un adaptador fino:
//!
//! - [`aggregate`]: resume las operaciones activas en un [`GlobalProgress`] (porcentaje global =
//!   bytes hechos / bytes totales sumados de las que transfieren; las que planifican cuentan como
//!   indeterminadas).
//! - [`TaskbarProgressCtrl`]: máquina de estados del progreso sobre el ícono de la barra de
//!   tareas. Decide el estado deseado, recuerda el último APLICADO y solo llama al SO cuando el
//!   porcentaje entero o el estado cambian. El SO queda detrás del trait [`TaskbarSink`] para
//!   probar la máquina sin COM.
//! - [`ComTaskbar`] (Windows): crea `ITaskbarList3` perezosamente en el hilo de UI y lo usa como
//!   sumidero sobre el HWND de la ventana principal.

use naygo_platform::window::TaskbarProgressState;
use std::time::{Duration, Instant};

/// Cuánto dura la barra roja cuando una operación termina con fallos.
pub(crate) const ERROR_FLASH: Duration = Duration::from_secs(3);

/// Re-aplicación extra tras volver a mostrarse la ventana. Explorer crea el botón de la barra de
/// tareas de forma asíncrona (avisa con el mensaje registrado `TaskbarButtonCreated`, que winit no
/// expone sin subclasificar la ventana); una llamada hecha antes puede «tener éxito» sin efecto.
/// En vez de escuchar ese mensaje se programa UN despertar ~1 s después del flanco de visibilidad.
pub(crate) const REAPPLY_AFTER_SHOW: Duration = Duration::from_secs(1);

/// Fase de una operación activa, vista desde el progreso global.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpPhase {
    /// Recorriendo el árbol o esperando la decisión de carpetas: aún no hay bytes que contar.
    Planning,
    /// El motor ya trabaja (copiando, moviendo, borrando, comprimiendo…).
    Transferring,
}

/// Muestra de una operación activa (no terminada ni en cola).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OpSample {
    pub phase: OpPhase,
    pub paused: bool,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub files_done: u64,
    pub files_total: u64,
}

/// Resumen de las operaciones activas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GlobalProgress {
    /// ¿Hay alguna operación activa (transfiriendo o planificando)?
    pub active: bool,
    /// Porcentaje entero global (0-100); `None` si no se puede calcular todavía (solo hay
    /// operaciones planificando o ninguna informó tamaño aún).
    pub percent: Option<u8>,
    /// ¿Todas las operaciones activas están en pausa?
    pub all_paused: bool,
}

/// Porcentaje entero (truncado: 100 solo cuando de verdad terminó) de `done / total`.
fn percent_of(done: u64, total: u64) -> u8 {
    let done = done.min(total);
    ((u128::from(done) * 100) / u128::from(total)) as u8
}

/// Resume las operaciones activas. El porcentaje se calcula con los bytes sumados de las que
/// transfieren; si ninguna aporta bytes (p. ej. un borrado a la papelera, que no mide tamaño) se
/// usa el recuento de archivos. Las que planifican no aportan nada (indeterminadas).
pub(crate) fn aggregate(samples: impl IntoIterator<Item = OpSample>) -> GlobalProgress {
    let (mut active, mut all_paused) = (false, true);
    let (mut bytes_done, mut bytes_total, mut files_done, mut files_total) =
        (0u64, 0u64, 0u64, 0u64);
    for sample in samples {
        active = true;
        all_paused &= sample.paused;
        if sample.phase == OpPhase::Transferring {
            bytes_done = bytes_done.saturating_add(sample.bytes_done.min(sample.bytes_total));
            bytes_total = bytes_total.saturating_add(sample.bytes_total);
            files_done = files_done.saturating_add(sample.files_done.min(sample.files_total));
            files_total = files_total.saturating_add(sample.files_total);
        }
    }
    let percent = if bytes_total > 0 {
        Some(percent_of(bytes_done, bytes_total))
    } else if files_total > 0 {
        Some(percent_of(files_done, files_total))
    } else {
        None
    };
    GlobalProgress {
        active,
        percent,
        all_paused: active && all_paused,
    }
}

/// Sumidero del progreso de la barra de tareas (el SO en producción, un registro en las pruebas).
pub(crate) trait TaskbarSink {
    /// Aplica `state`; `true` si quedó aplicado (si falla, la máquina reintenta en otro tick).
    fn apply(&mut self, state: TaskbarProgressState) -> bool;
}

/// Máquina de estados del progreso en la barra de tareas.
pub(crate) struct TaskbarProgressCtrl {
    /// Último estado aplicado con éxito; `None` = desconocido (hay que re-aplicar).
    applied: Option<TaskbarProgressState>,
    /// Fin de la barra roja de «terminó con fallos», si está vigente.
    error_until: Option<Instant>,
    /// Ids de operaciones terminadas con fallos ya vistas, para avisar solo una vez por cada una.
    failed_seen: Vec<u64>,
    /// ¿Se veía la ventana en la vuelta anterior? (para detectar el flanco «vuelve a mostrarse»).
    was_visible: bool,
    /// Re-aplicación única pendiente tras volver a mostrarse (ver [`REAPPLY_AFTER_SHOW`]).
    reapply_at: Option<Instant>,
    /// ¿Había operaciones activas en la vuelta anterior? (flanco «empieza una operación»).
    was_active: bool,
}

impl Default for TaskbarProgressCtrl {
    fn default() -> Self {
        TaskbarProgressCtrl {
            // Al arrancar el botón no tiene progreso: no hace falta tocar el SO (ni crear el
            // objeto COM) hasta que haya algo que mostrar.
            applied: Some(TaskbarProgressState::NoProgress),
            error_until: None,
            failed_seen: Vec::new(),
            was_visible: false,
            reapply_at: None,
            was_active: false,
        }
    }
}

impl TaskbarProgressCtrl {
    /// Registra los ids de las operaciones terminadas con fallos que siguen en el historial. Un
    /// id nuevo arranca la barra roja por [`ERROR_FLASH`]. Se guarda el conjunto ACTUAL (no se
    /// acumula), así que no crece más allá del historial.
    pub fn note_failed(&mut self, failed_ids: &[u64], now: Instant) {
        if failed_ids.iter().any(|id| !self.failed_seen.contains(id)) {
            self.error_until = Some(now + ERROR_FLASH);
        }
        self.failed_seen.clear();
        self.failed_seen.extend_from_slice(failed_ids);
    }

    /// Registra si hay operaciones activas. `true` en el flanco «no había → hay» (empieza una
    /// operación): el único momento en que se reintenta crear el objeto COM si falló antes.
    pub fn note_activity(&mut self, global: &GlobalProgress) -> bool {
        let started = global.active && !self.was_active;
        self.was_active = global.active;
        started
    }

    /// Registra la visibilidad de la ventana principal. Al volver a mostrarse (desde la bandeja o
    /// tras un arranque `--tray`) Windows recrea el botón y pierde el progreso: si hay algo que
    /// mostrar se re-aplica ya y UNA vez más a [`REAPPLY_AFTER_SHOW`]. En reposo no hace nada
    /// (no crea COM ni programa despertares).
    pub fn note_visibility(&mut self, visible: bool, global: &GlobalProgress, now: Instant) {
        let showing = self.desired(global, now) != TaskbarProgressState::NoProgress;
        if visible && !self.was_visible && showing {
            self.invalidate();
            self.reapply_at = Some(now + REAPPLY_AFTER_SHOW);
        }
        self.was_visible = visible;
        if self.reapply_at.is_some_and(|at| now >= at) {
            self.reapply_at = None;
            if showing {
                self.invalidate();
            }
        }
    }

    /// Estado que debería verse ahora. La barra roja manda durante sus 3 s; después, el estado
    /// de las operaciones activas (o ninguno).
    pub fn desired(&self, global: &GlobalProgress, now: Instant) -> TaskbarProgressState {
        if self.error_until.is_some_and(|until| now < until) {
            return TaskbarProgressState::Error(100);
        }
        if !global.active {
            return TaskbarProgressState::NoProgress;
        }
        match (global.percent, global.all_paused) {
            (Some(p), true) => TaskbarProgressState::Paused(p),
            (None, true) => TaskbarProgressState::Paused(0),
            (Some(p), false) => TaskbarProgressState::Normal(p),
            (None, false) => TaskbarProgressState::Indeterminate,
        }
    }

    /// Olvida el último estado aplicado: el próximo `update` lo vuelve a mandar (p. ej. tras
    /// volver a mostrar la ventana desde la bandeja, cuando Windows recrea el botón).
    pub fn invalidate(&mut self) {
        self.applied = None;
    }

    /// `true` si `update` tendría que llamar al SO (el estado deseado difiere del aplicado).
    pub fn needs_apply(&self, global: &GlobalProgress, now: Instant) -> bool {
        self.applied != Some(self.desired(global, now))
    }

    /// Lleva el SO al estado deseado si cambió. `sink == None` (sin HWND todavía) no aplica
    /// nada y lo deja pendiente. Devuelve el estado deseado.
    pub fn update(
        &mut self,
        global: &GlobalProgress,
        now: Instant,
        sink: Option<&mut dyn TaskbarSink>,
    ) -> TaskbarProgressState {
        if self.error_until.is_some_and(|until| now >= until) {
            self.error_until = None;
        }
        let desired = self.desired(global, now);
        if self.applied != Some(desired) {
            if let Some(sink) = sink {
                if sink.apply(desired) {
                    self.applied = Some(desired);
                }
            }
        }
        desired
    }

    /// Cuánto falta para el próximo vencimiento propio (fin de la barra roja o la re-aplicación
    /// única tras mostrarse), para dormir el tick hasta ese instante en vez de seguir a 30 ms.
    /// `None` sin nada pendiente: entonces la barra de tareas no tiene motivo para despertarlo.
    pub fn wake_after(&self, now: Instant) -> Option<Duration> {
        [self.error_until, self.reapply_at]
            .into_iter()
            .flatten()
            .filter(|at| now < *at)
            .map(|at| at - now)
            .min()
    }
}

/// Lo que el tick mantiene entre vueltas: la máquina de estados y el objeto COM perezoso.
#[derive(Default)]
pub(crate) struct TaskbarDriver {
    state: TaskbarProgressCtrl,
    com: ComTaskbar,
}

impl TaskbarDriver {
    /// Una vuelta del tick: registra fallos nuevos y, solo si el estado deseado difiere del
    /// aplicado, crea (una vez) el objeto COM y llama al SO. Sin operaciones ni barra roja no
    /// hace nada (ni siquiera crea el objeto COM). `hwnd == None` (los ~1 s iniciales sin HWND)
    /// deja el cambio pendiente para una vuelta posterior, sin bloquear ni paniquear.
    pub fn drive(
        &mut self,
        global: &GlobalProgress,
        failed_ids: &[u64],
        now: Instant,
        hwnd: Option<isize>,
        visible: bool,
    ) {
        self.state.note_failed(failed_ids, now);
        if self.state.note_activity(global) {
            self.com.allow_retry();
        }
        self.state.note_visibility(visible, global, now);
        if !self.state.needs_apply(global, now) {
            // Nada que mandar al SO; igual se purga una barra roja ya vencida.
            self.state.update(global, now, None);
            return;
        }
        let mut sink = hwnd.and_then(|hwnd| self.com.sink(hwnd));
        self.state.update(
            global,
            now,
            sink.as_mut().map(|sink| sink as &mut dyn TaskbarSink),
        );
    }

    /// Ver [`TaskbarProgressCtrl::wake_after`].
    pub fn wake_after(&self, now: Instant) -> Option<Duration> {
        self.state.wake_after(now)
    }
}

/// Sumidero real (Windows): `ITaskbarList3` creado una sola vez, la primera vez que hace falta,
/// en el hilo de UI. Si la creación falla no se reintenta en cada tick (se registra una vez):
/// solo al empezar la próxima operación ([`ComTaskbar::allow_retry`]).
#[derive(Default)]
pub(crate) struct ComTaskbar {
    list: Option<naygo_platform::window::TaskbarList>,
    failed: bool,
    /// La última llamada al SO falló (botón aún sin crear, o Explorer reiniciado y el objeto
    /// quedó desconectado).
    apply_failed: bool,
}

impl ComTaskbar {
    /// Al empezar una operación: si la creación falló o la última llamada falló, se descarta el
    /// objeto para crearlo de nuevo (recupera un `HrInit` fallido o un Explorer reiniciado). Una
    /// vez por operación, nunca por tick.
    pub fn allow_retry(&mut self) {
        if self.failed || self.apply_failed {
            self.list = None;
            self.failed = false;
            self.apply_failed = false;
        }
    }

    /// Sumidero sobre `hwnd`, creando el objeto COM si aún no existe. `None` si no se pudo crear.
    pub fn sink(&mut self, hwnd: isize) -> Option<ComSink<'_>> {
        if self.list.is_none() && !self.failed {
            match naygo_platform::window::TaskbarList::new() {
                Ok(list) => self.list = Some(list),
                Err(error) => {
                    self.failed = true;
                    crate::logging::log_line(&format!(
                        "progreso en la barra de tareas no disponible: {error}"
                    ));
                }
            }
        }
        let list = self.list.as_ref()?;
        Some(ComSink {
            list,
            hwnd,
            apply_failed: &mut self.apply_failed,
        })
    }
}

/// Sumidero de un tick: el objeto COM más el HWND de la ventana principal.
pub(crate) struct ComSink<'a> {
    list: &'a naygo_platform::window::TaskbarList,
    hwnd: isize,
    apply_failed: &'a mut bool,
}

impl TaskbarSink for ComSink<'_> {
    fn apply(&mut self, state: TaskbarProgressState) -> bool {
        // Un fallo es normal mientras el botón no existe (arranque, ventana en la bandeja): no se
        // registra para no llenar el log en cada tick; la máquina reintenta.
        let ok = self.list.set(self.hwnd, state).is_ok();
        *self.apply_failed = !ok;
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transferring(done: u64, total: u64) -> OpSample {
        OpSample {
            phase: OpPhase::Transferring,
            paused: false,
            bytes_done: done,
            bytes_total: total,
            files_done: 0,
            files_total: 0,
        }
    }

    fn planning() -> OpSample {
        OpSample {
            phase: OpPhase::Planning,
            paused: false,
            bytes_done: 0,
            bytes_total: 0,
            files_done: 0,
            files_total: 0,
        }
    }

    fn paused(sample: OpSample) -> OpSample {
        OpSample {
            paused: true,
            ..sample
        }
    }

    #[test]
    fn sin_operaciones_no_hay_progreso() {
        assert_eq!(aggregate([]), GlobalProgress::default());
    }

    #[test]
    fn porcentaje_es_bytes_sumados_de_las_que_transfieren() {
        // 10 de 100 + 70 de 900 = 80 de 1000 → 8 %.
        let g = aggregate([transferring(10, 100), transferring(70, 900)]);
        assert_eq!(g.percent, Some(8));
        assert!(g.active && !g.all_paused);
        // Truncado: 99,9 % no se muestra como 100 %.
        assert_eq!(aggregate([transferring(999, 1000)]).percent, Some(99));
        assert_eq!(aggregate([transferring(1000, 1000)]).percent, Some(100));
        // Bytes hechos por encima del total (redondeos del motor) no pasan de 100.
        assert_eq!(aggregate([transferring(1200, 1000)]).percent, Some(100));
    }

    #[test]
    fn planificando_cuenta_como_indeterminada() {
        let solo_plan = aggregate([planning(), planning()]);
        assert!(solo_plan.active);
        assert_eq!(solo_plan.percent, None);
        // Mezcla: el porcentaje sale solo de las que transfieren.
        let mezcla = aggregate([planning(), transferring(50, 200)]);
        assert_eq!(mezcla.percent, Some(25));
    }

    #[test]
    fn pausa_global_solo_si_todas_estan_pausadas() {
        let todas = aggregate([paused(transferring(1, 4)), paused(planning())]);
        assert!(todas.all_paused);
        assert_eq!(todas.percent, Some(25));
        let una = aggregate([paused(transferring(1, 4)), transferring(3, 4)]);
        assert!(!una.all_paused);
        assert_eq!(una.percent, Some(50));
    }

    #[test]
    fn sin_bytes_usa_el_recuento_de_archivos() {
        let borrado = OpSample {
            files_done: 3,
            files_total: 12,
            ..transferring(0, 0)
        };
        assert_eq!(aggregate([borrado]).percent, Some(25));
        // Aún sin progreso informado: indeterminada.
        assert_eq!(aggregate([transferring(0, 0)]).percent, None);
    }

    /// Sumidero de prueba: registra cada llamada; puede simular fallos.
    #[derive(Default)]
    struct Recorder {
        calls: Vec<TaskbarProgressState>,
        fail: bool,
    }

    impl TaskbarSink for Recorder {
        fn apply(&mut self, state: TaskbarProgressState) -> bool {
            self.calls.push(state);
            !self.fail
        }
    }

    fn active(percent: Option<u8>, all_paused: bool) -> GlobalProgress {
        GlobalProgress {
            active: true,
            percent,
            all_paused,
        }
    }

    #[test]
    fn estados_segun_las_operaciones() {
        let ctrl = TaskbarProgressCtrl::default();
        let now = Instant::now();
        assert_eq!(
            ctrl.desired(&GlobalProgress::default(), now),
            TaskbarProgressState::NoProgress
        );
        assert_eq!(
            ctrl.desired(&active(Some(8), false), now),
            TaskbarProgressState::Normal(8)
        );
        assert_eq!(
            ctrl.desired(&active(Some(8), true), now),
            TaskbarProgressState::Paused(8)
        );
        assert_eq!(
            ctrl.desired(&active(None, false), now),
            TaskbarProgressState::Indeterminate
        );
        assert_eq!(
            ctrl.desired(&active(None, true), now),
            TaskbarProgressState::Paused(0)
        );
    }

    #[test]
    fn sin_operaciones_no_toca_el_so() {
        let mut ctrl = TaskbarProgressCtrl::default();
        let mut sink = Recorder::default();
        let now = Instant::now();
        for _ in 0..5 {
            ctrl.update(&GlobalProgress::default(), now, Some(&mut sink));
        }
        assert!(
            sink.calls.is_empty(),
            "el estado inicial ya es «sin progreso»"
        );
        assert_eq!(ctrl.wake_after(now), None);
    }

    #[test]
    fn solo_actualiza_cuando_cambia_el_porcentaje_entero_o_el_estado() {
        let mut ctrl = TaskbarProgressCtrl::default();
        let mut sink = Recorder::default();
        let now = Instant::now();
        for g in [
            active(None, false),
            active(None, false),
            active(Some(8), false),
            active(Some(8), false),
            active(Some(8), false),
            active(Some(9), false),
            active(Some(9), true),
            active(Some(9), true),
            GlobalProgress::default(),
            GlobalProgress::default(),
        ] {
            ctrl.update(&g, now, Some(&mut sink));
        }
        assert_eq!(
            sink.calls,
            vec![
                TaskbarProgressState::Indeterminate,
                TaskbarProgressState::Normal(8),
                TaskbarProgressState::Normal(9),
                TaskbarProgressState::Paused(9),
                TaskbarProgressState::NoProgress,
            ]
        );
    }

    #[test]
    fn sin_hwnd_o_con_fallo_queda_pendiente_y_reintenta() {
        let mut ctrl = TaskbarProgressCtrl::default();
        let now = Instant::now();
        let g = active(Some(40), false);
        // Sin HWND todavía: nada aplicado, sigue pendiente.
        ctrl.update(&g, now, None);
        assert!(ctrl.needs_apply(&g, now));
        // El SO rechaza (botón aún no creado): se reintenta en el próximo tick.
        let mut failing = Recorder {
            fail: true,
            ..Default::default()
        };
        ctrl.update(&g, now, Some(&mut failing));
        ctrl.update(&g, now, Some(&mut failing));
        assert_eq!(failing.calls.len(), 2);
        let mut sink = Recorder::default();
        ctrl.update(&g, now, Some(&mut sink));
        ctrl.update(&g, now, Some(&mut sink));
        assert_eq!(sink.calls, vec![TaskbarProgressState::Normal(40)]);
        // Invalidar (ventana vuelta a mostrar) fuerza una re-aplicación.
        ctrl.invalidate();
        ctrl.update(&g, now, Some(&mut sink));
        assert_eq!(sink.calls.len(), 2);
    }

    #[test]
    fn error_rojo_dura_tres_segundos_y_luego_sin_progreso() {
        let mut ctrl = TaskbarProgressCtrl::default();
        let mut sink = Recorder::default();
        let t0 = Instant::now();
        ctrl.update(&active(Some(50), false), t0, Some(&mut sink));
        // La operación termina con fallos: ya no hay activas.
        ctrl.note_failed(&[7], t0);
        let idle = GlobalProgress::default();
        assert_eq!(
            ctrl.update(&idle, t0, Some(&mut sink)),
            TaskbarProgressState::Error(100)
        );
        assert_eq!(ctrl.wake_after(t0), Some(ERROR_FLASH));
        // A mitad de la barra roja: no se repite la llamada y el tick duerme lo que falta.
        let t1 = t0 + Duration::from_millis(1500);
        ctrl.update(&idle, t1, Some(&mut sink));
        assert_eq!(ctrl.wake_after(t1), Some(Duration::from_millis(1500)));
        // Vencida: vuelve a «sin progreso» y ya no pide despertar el tick.
        let t2 = t0 + ERROR_FLASH;
        assert_eq!(
            ctrl.update(&idle, t2, Some(&mut sink)),
            TaskbarProgressState::NoProgress
        );
        assert_eq!(ctrl.wake_after(t2), None);
        assert_eq!(
            sink.calls,
            vec![
                TaskbarProgressState::Normal(50),
                TaskbarProgressState::Error(100),
                TaskbarProgressState::NoProgress,
            ]
        );
    }

    #[test]
    fn el_mismo_fallo_no_reenciende_el_rojo() {
        let mut ctrl = TaskbarProgressCtrl::default();
        let t0 = Instant::now();
        ctrl.note_failed(&[7], t0);
        let later = t0 + ERROR_FLASH + Duration::from_secs(1);
        // La op fallida sigue en el historial: no es un fallo nuevo.
        ctrl.note_failed(&[7], later);
        assert_eq!(ctrl.wake_after(later), None);
        // Otra op con fallos sí lo enciende de nuevo.
        ctrl.note_failed(&[7, 9], later);
        assert_eq!(ctrl.wake_after(later), Some(ERROR_FLASH));
        // Y una poda del historial (el id 7 desaparece) no enciende nada.
        let much_later = later + ERROR_FLASH * 2;
        ctrl.note_failed(&[9], much_later);
        assert_eq!(ctrl.wake_after(much_later), None);
    }

    #[test]
    fn al_mostrarse_reaplica_ya_y_una_vez_mas_al_segundo() {
        let mut ctrl = TaskbarProgressCtrl::default();
        let mut sink = Recorder::default();
        let t0 = Instant::now();
        let g = active(Some(30), true);
        // Ventana escondida en la bandeja (arranque --tray) con una op pausada.
        ctrl.note_visibility(false, &g, t0);
        ctrl.update(&g, t0, Some(&mut sink));
        assert_eq!(sink.calls, vec![TaskbarProgressState::Paused(30)]);
        // Se muestra: re-aplica en esta vuelta y programa UN despertar a 1 s.
        let t1 = t0 + Duration::from_secs(5);
        ctrl.note_visibility(true, &g, t1);
        ctrl.update(&g, t1, Some(&mut sink));
        assert_eq!(sink.calls.len(), 2);
        assert_eq!(ctrl.wake_after(t1), Some(REAPPLY_AFTER_SHOW));
        // Vueltas intermedias: nada nuevo.
        let t2 = t1 + Duration::from_millis(500);
        ctrl.note_visibility(true, &g, t2);
        ctrl.update(&g, t2, Some(&mut sink));
        assert_eq!(sink.calls.len(), 2);
        // Al segundo: una re-aplicación más y ningún despertar adicional.
        let t3 = t1 + REAPPLY_AFTER_SHOW;
        ctrl.note_visibility(true, &g, t3);
        ctrl.update(&g, t3, Some(&mut sink));
        assert_eq!(sink.calls.len(), 3);
        assert_eq!(sink.calls[2], TaskbarProgressState::Paused(30));
        assert_eq!(ctrl.wake_after(t3), None);
        let t4 = t3 + REAPPLY_AFTER_SHOW;
        ctrl.note_visibility(true, &g, t4);
        ctrl.update(&g, t4, Some(&mut sink));
        assert_eq!(sink.calls.len(), 3, "no es periódico");
    }

    #[test]
    fn mostrarse_en_reposo_no_toca_el_so_ni_despierta() {
        let mut ctrl = TaskbarProgressCtrl::default();
        let mut sink = Recorder::default();
        let t0 = Instant::now();
        let idle = GlobalProgress::default();
        ctrl.note_visibility(false, &idle, t0);
        ctrl.note_visibility(true, &idle, t0);
        ctrl.update(&idle, t0, Some(&mut sink));
        assert!(sink.calls.is_empty());
        assert_eq!(ctrl.wake_after(t0), None);
    }

    #[test]
    fn flanco_de_actividad_solo_al_empezar_una_operacion() {
        let mut ctrl = TaskbarProgressCtrl::default();
        let idle = GlobalProgress::default();
        let busy = active(Some(1), false);
        assert!(!ctrl.note_activity(&idle));
        assert!(ctrl.note_activity(&busy), "empieza una operación");
        assert!(!ctrl.note_activity(&busy), "sigue: no es flanco");
        assert!(!ctrl.note_activity(&idle));
        assert!(ctrl.note_activity(&busy), "otra operación nueva");
    }

    #[test]
    fn el_rojo_manda_aunque_sigan_otras_operaciones() {
        let mut ctrl = TaskbarProgressCtrl::default();
        let t0 = Instant::now();
        ctrl.note_failed(&[3], t0);
        let g = active(Some(20), false);
        assert_eq!(ctrl.desired(&g, t0), TaskbarProgressState::Error(100));
        assert_eq!(
            ctrl.desired(&g, t0 + ERROR_FLASH),
            TaskbarProgressState::Normal(20)
        );
    }
}
