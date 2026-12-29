// Naygo — token de cancelación compartido para operaciones largas.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! `CancellationToken` es un estado compartido entre el hilo de UI (que puede
//! pedir cancelar o pausar) y un worker (que lo chequea entre cada paso). Clonar
//! el token comparte el mismo estado interno.
//!
//! Además de cancelar, el token soporta **pausa real**: el worker llama a
//! [`CancellationToken::wait_if_paused`] entre pasos y, si está pausado, se
//! suspende sin quemar CPU (espera sobre una condvar) hasta que se reanude o se
//! cancele.
//!
//! También permite **saltar el elemento en curso** sin cancelar lo demás: el worker abre cada
//! elemento con [`CancellationToken::begin_item`], que le da un número irrepetible, y la UI pide
//! saltar ESE número. Un pedido que llega tarde (el elemento ya terminó) no afecta al siguiente.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// Token de cancelación + pausa compartido. Barato de clonar (Arc).
#[derive(Clone, Debug, Default)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    // Para despertar al worker cuando se reanuda o se cancela (sin sondear con sleep).
    waker: Arc<(Mutex<()>, Condvar)>,
    // Saltar el elemento en curso (ver `begin_item`).
    items: ItemSkip,
}

/// Estado de «saltar el elemento en curso». El `0` significa «ninguno» en los tres números.
#[derive(Clone, Debug, Default)]
struct ItemSkip {
    disabled: bool,
    /// Último número entregado: crece siempre, nunca se repite en la vida del token.
    last: Arc<AtomicU64>,
    /// Elemento en curso que se puede saltar.
    current: Arc<AtomicU64>,
    /// Elemento más reciente que alguien pidió saltar.
    requested: Arc<AtomicU64>,
}

impl CancellationToken {
    /// Crea un token nuevo, no cancelado y no pausado.
    pub fn new() -> Self {
        Self::default()
    }

    /// Marca el token como cancelado. Idempotente.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.waker.1.notify_all();
    }

    /// `true` si alguien ya pidió cancelar.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Marca el token como pausado. El worker se suspenderá en su próximo
    /// `wait_if_paused`.
    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }

    /// Reanuda: el worker pausado continúa.
    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.waker.1.notify_all();
    }

    /// `true` si alguien pidió pausar (y aún no se reanudó).
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// El mismo token (cancelar y pausar se comparten), pero sin admitir saltos: `begin_item`
    /// entrega `0`. Lo usa quien necesita todos los elementos o ninguno.
    pub fn without_item_skip(&self) -> Self {
        Self {
            items: ItemSkip {
                disabled: true,
                ..Default::default()
            },
            ..self.clone()
        }
    }

    /// El worker empieza un elemento que se puede saltar. Devuelve su número, que viaja a la UI
    /// con el progreso; `0` si este token no admite saltos.
    pub fn begin_item(&self) -> u64 {
        if self.items.disabled {
            return 0;
        }
        let id = self.items.last.fetch_add(1, Ordering::SeqCst) + 1;
        self.items.current.store(id, Ordering::SeqCst);
        id
    }

    /// El elemento en curso terminó, o llegó a un punto en que saltarlo ya no es seguro: a partir
    /// de aquí un pedido de saltarlo no tiene efecto.
    pub fn end_item(&self) {
        self.items.current.store(0, Ordering::SeqCst);
    }

    /// Pide saltar el elemento `id` (el que entregó [`begin_item`](Self::begin_item)). No hace
    /// nada si ese elemento ya terminó. Despierta al worker aunque esté en pausa.
    pub fn request_skip(&self, id: u64) {
        // `fetch_max`: un pedido viejo que llega después no borra uno más nuevo.
        self.items.requested.fetch_max(id, Ordering::SeqCst);
        self.waker.1.notify_all();
    }

    /// `true` si alguien pidió saltar el elemento en curso.
    pub fn is_item_skipped(&self) -> bool {
        let current = self.items.current.load(Ordering::SeqCst);
        current != 0 && self.items.requested.load(Ordering::SeqCst) == current
    }

    /// `true` si hay que abandonar el elemento en curso: se canceló todo o se pidió saltarlo.
    pub fn is_item_interrupted(&self) -> bool {
        self.is_cancelled() || self.is_item_skipped()
    }

    /// Si está pausado, BLOQUEA hasta que se reanude, se cancele o se salte el elemento en curso.
    /// No quema CPU (condvar). Retorna de inmediato si no está pausado o si ya hay que abandonar.
    pub fn wait_if_paused(&self) {
        if !self.is_paused() || self.is_item_interrupted() {
            return;
        }
        // `into_inner` recupera el guard aunque otro hilo haya paniqueado con el lock
        // tomado: el estado protegido es solo una barrera de condvar (sin invariantes
        // que romper) y un panic ajeno no debe tumbar en cascada a todos los workers.
        let mut guard = self.waker.0.lock().unwrap_or_else(|e| e.into_inner());
        while self.is_paused() && !self.is_item_interrupted() {
            let (g, _timeout) = self
                .waker
                .1
                .wait_timeout(guard, std::time::Duration::from_millis(200))
                // Mismo criterio: ignorar el poisoning, el estado sigue siendo válido.
                .unwrap_or_else(|e| e.into_inner());
            guard = g;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_nuevo_no_esta_cancelado() {
        let token = CancellationToken::new();
        assert!(!token.is_cancelled());
    }

    #[test]
    fn cancelar_se_propaga_a_los_clones() {
        let token = CancellationToken::new();
        let clon = token.clone();
        token.cancel();
        assert!(clon.is_cancelled(), "el clon comparte el estado");
    }

    #[test]
    fn pausar_y_reanudar() {
        let t = CancellationToken::new();
        assert!(!t.is_paused());
        t.pause();
        assert!(t.is_paused());
        t.resume();
        assert!(!t.is_paused());
    }

    #[test]
    fn pausa_se_comparte_entre_clones() {
        let t = CancellationToken::new();
        let c = t.clone();
        t.pause();
        assert!(c.is_paused(), "el clon comparte el estado de pausa");
    }

    #[test]
    fn wait_if_paused_retorna_si_cancelado_estando_pausado() {
        let t = CancellationToken::new();
        t.pause();
        t.cancel();
        // No debe colgar: si está pausado pero cancelado, wait_if_paused retorna en seguida.
        t.wait_if_paused();
        assert!(t.is_cancelled());
    }

    #[test]
    fn mutex_envenenado_no_tumba_al_worker() {
        // Si un hilo paniquea con el lock tomado (mutex envenenado), wait_if_paused
        // NO debe paniquear en cascada: recupera el guard con into_inner.
        let t = CancellationToken::new();
        let c = t.clone();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _g = c.waker.0.lock().unwrap();
            panic!("boom con el lock tomado");
        }));
        assert!(
            r.is_err(),
            "el hilo efectivamente paniqueó (lock envenenado)"
        );
        // Pausar y esperar en otro hilo: toma el lock envenenado y espera en la condvar.
        t.pause();
        let t2 = t.clone();
        let h = std::thread::spawn(move || t2.wait_if_paused());
        // Dar tiempo a que tome el lock; luego reanudar para que despierte y salga.
        std::thread::sleep(std::time::Duration::from_millis(50));
        t.resume();
        // Si wait_if_paused hubiera paniqueado por el poisoning, join devuelve Err.
        assert!(h.join().is_ok(), "el worker sobrevivió al mutex envenenado");
    }

    #[test]
    fn saltar_solo_afecta_al_elemento_pedido() {
        let t = CancellationToken::new();
        assert!(!t.is_item_skipped(), "sin elemento en curso");
        t.request_skip(0);
        assert!(!t.is_item_skipped(), "el 0 no es un elemento");

        let first = t.begin_item();
        t.clone().request_skip(first);
        assert!(t.is_item_skipped() && t.is_item_interrupted());
        assert!(!t.is_cancelled(), "saltar no cancela lo demás");
        t.end_item();
        assert!(!t.is_item_skipped());

        // El clic que llega tarde no salta el elemento siguiente.
        let second = t.begin_item();
        assert_ne!(first, second);
        t.request_skip(first);
        assert!(!t.is_item_skipped());
        t.request_skip(second);
        t.request_skip(first);
        assert!(t.is_item_skipped(), "un pedido viejo no borra el nuevo");
    }

    #[test]
    fn sin_saltos_comparte_cancelar_y_pausar() {
        let t = CancellationToken::new();
        let whole = t.without_item_skip();
        assert_eq!(whole.begin_item(), 0);
        t.request_skip(1);
        assert!(!whole.is_item_interrupted());
        t.pause();
        assert!(whole.is_paused());
        t.cancel();
        assert!(whole.is_item_interrupted());
    }

    #[test]
    fn saltar_despierta_a_un_worker_pausado_y_sigue_en_pausa() {
        let t = CancellationToken::new();
        let id = t.begin_item();
        t.pause();
        let worker = t.clone();
        let handle = std::thread::spawn(move || {
            worker.wait_if_paused();
            worker.is_item_skipped()
        });
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(!handle.is_finished(), "sigue esperando");
        t.request_skip(id);
        assert!(handle.join().unwrap());
        assert!(t.is_paused());
    }
}
