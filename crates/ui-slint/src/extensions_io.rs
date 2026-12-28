// Naygo — cambios al índice de extensiones, de a uno y fuera del hilo de UI.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Un solo hilo hace todos los cambios y entrega el índice de cada uno en el mismo orden, para que la
//! interfaz nunca se quede con uno viejo.

use naygo_core::extensions::store::{Index, Store};
use naygo_platform::dir_watch::Waker;
use std::sync::{
    mpsc::{self, Receiver, SyncSender},
    Arc,
};

const QUEUE: usize = 16;

pub(crate) enum ExtensionJob {
    /// Anota si un uso resultó. `sha256` es del paquete usado: si después se reemplazó, no se anota.
    Record {
        id: String,
        sha256: String,
        ok: bool,
    },
}

pub(crate) struct ExtensionIo {
    jobs: SyncSender<ExtensionJob>,
    /// Una respuesta por trabajo; `None` si no se pudo guardar.
    done: Receiver<Option<Index>>,
    pending: usize,
}

impl ExtensionIo {
    pub(crate) fn new(store: Arc<Store>, waker: Waker) -> std::io::Result<Self> {
        let (jobs, queue) = mpsc::sync_channel::<ExtensionJob>(QUEUE);
        // Sin tope: el hilo nunca espera a la interfaz, y cada índice viene de un trabajo ya acotado.
        let (tx, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("naygo-extensions".into())
            .spawn(move || {
                for job in queue {
                    if tx.send(run(&store, job)).is_err() {
                        break;
                    }
                    waker();
                }
            })?;
        Ok(Self {
            jobs,
            done,
            pending: 0,
        })
    }

    /// No espera: con la cola llena se pierde el trabajo y queda en el log.
    pub(crate) fn submit(&mut self, job: ExtensionJob) {
        match self.jobs.try_send(job) {
            Ok(()) => self.pending += 1,
            Err(_) => crate::logging::log_line("[extensión] cola llena: se descartó un cambio"),
        }
    }

    /// Queda algún cambio que `poll` todavía no entrega.
    pub(crate) fn has_pending(&self) -> bool {
        self.pending > 0
    }

    /// El índice más nuevo que haya llegado.
    pub(crate) fn poll(&mut self) -> Option<Index> {
        let mut newest = None;
        for index in self.done.try_iter() {
            self.pending -= 1;
            newest = index.or(newest);
        }
        newest
    }
}

fn run(store: &Store, job: ExtensionJob) -> Option<Index> {
    let ExtensionJob::Record { id, sha256, ok } = job;
    let result = store.update(|index| {
        let same = |one: &naygo_core::extensions::store::Installed| {
            one.manifest.id == id && one.sha256 == sha256
        };
        if index.extensions.iter().any(same) {
            index.record(&id, ok);
        }
    });
    result
        .map_err(|error| {
            crate::logging::log_line(&format!(
                "[extensión] {id}: no se pudo guardar el resultado de un uso: {error:?}"
            ));
        })
        .ok()
}
