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
    changed: Receiver<Index>,
}

impl ExtensionIo {
    pub(crate) fn new(store: Arc<Store>, waker: Waker) -> std::io::Result<Self> {
        let (jobs, queue) = mpsc::sync_channel::<ExtensionJob>(QUEUE);
        // Sin tope: el hilo nunca espera a la interfaz, y cada índice viene de un trabajo ya acotado.
        let (tx, changed) = mpsc::channel();
        std::thread::Builder::new()
            .name("naygo-extensions".into())
            .spawn(move || {
                for job in queue {
                    let Some(index) = run(&store, job) else {
                        continue;
                    };
                    if tx.send(index).is_err() {
                        break;
                    }
                    waker();
                }
            })?;
        Ok(Self { jobs, changed })
    }

    /// No espera: con la cola llena se pierde el trabajo y queda en el log.
    pub(crate) fn submit(&self, job: ExtensionJob) {
        if self.jobs.try_send(job).is_err() {
            crate::logging::log_line("[extensión] cola llena: se descartó un cambio");
        }
    }

    /// El índice más nuevo que haya llegado.
    pub(crate) fn poll(&self) -> Option<Index> {
        self.changed.try_iter().last()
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
