// Naygo — política de calidad y presupuesto compartido de contenido retenido del preview.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

/// Admission envelope per live preview job: isolated child (192 MiB) + largest IPC
/// scene (48 MiB) + pipe/protocol overhead. In-process render scratch is <=64 MiB.
/// This is a reservation, not a preallocation or a claim about application-wide RSS.
pub const WORKER_ALLOWANCE: usize = 256 * 1024 * 1024;
pub const WORKING_BUDGET: usize = 2 * WORKER_ALLOWANCE;

const MIB: usize = 1024 * 1024;

/// Hasta qué tamaño se decodifica una imagen en la vista previa. Lo elige la persona en
/// Configuración; «Cargar igual» usa `Maximum` solo para el archivo enfocado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ImageLimit {
    /// Prioriza el bajo consumo (equipos modestos y VMs).
    #[default]
    Standard,
    High,
    Maximum,
}

/// Topes concretos de un [`ImageLimit`]. `process_bytes` es el límite duro del lector aislado;
/// `decode_bytes`, el mapa de bits sin comprimir; `wall`, el tiempo máximo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageCaps {
    pub file_bytes: u64,
    pub pixels: u64,
    pub side: u32,
    pub decode_bytes: u64,
    pub process_bytes: usize,
    pub wall: std::time::Duration,
}

impl ImageLimit {
    /// Todas las opciones, en el orden en que se muestran.
    pub const ALL: [Self; 3] = [Self::Standard, Self::High, Self::Maximum];

    pub const fn caps(self) -> ImageCaps {
        use std::time::Duration;
        match self {
            Self::Standard => ImageCaps {
                file_bytes: crate::preview::IMAGE_MAX_BYTES,
                pixels: 16 * MIB as u64,
                side: 16_384,
                decode_bytes: 64 * MIB as u64,
                process_bytes: 192 * MIB,
                wall: Duration::from_secs(5),
            },
            Self::High => ImageCaps {
                file_bytes: 100 * MIB as u64,
                pixels: 64 * MIB as u64,
                side: 32_768,
                decode_bytes: 512 * MIB as u64,
                process_bytes: 768 * MIB,
                wall: Duration::from_secs(15),
            },
            Self::Maximum => ImageCaps {
                file_bytes: 300 * MIB as u64,
                pixels: 256 * MIB as u64,
                side: 65_535,
                decode_bytes: 1024 * MIB as u64,
                process_bytes: 1536 * MIB,
                wall: Duration::from_secs(30),
            },
        }
    }

    /// Reserva de trabajo. Un lector ampliado ocupa todo el presupuesto: corre solo, nunca a la
    /// vez que otro preview.
    pub const fn worker_allowance(self) -> usize {
        match self {
            Self::Standard => WORKER_ALLOWANCE,
            Self::High | Self::Maximum => WORKING_BUDGET,
        }
    }
}

/// Defaults compatibles: la opción económica sólo reduce salida/presentación, no altera
/// reglas, codificaciones ni el canvas necesario para componer una animación correctamente.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Quality {
    pub economical: bool,
    pub image_limit: ImageLimit,
}
impl Quality {
    pub fn animation_side(self) -> u32 {
        if self.economical {
            512
        } else {
            768
        }
    }
    pub fn interval_us(self) -> u64 {
        if self.economical {
            100_000
        } else {
            66_667
        }
    }
    pub fn image_side(self) -> u32 {
        if self.economical {
            1024
        } else {
            crate::preview::IMAGE_MAX_SIDE
        }
    }
    pub fn mesh_size(self) -> (u32, u32) {
        if self.economical {
            (512, 384)
        } else {
            (800, 600)
        }
    }
}

/// Contabilidad de buffers retenidos, NO del RSS total ni de los temporales del parser.
/// Todos los paneles Preview comparten un controlador/budget; los permisos siguen al
/// último propietario (incluidos workers retirados). Nunca espera en el hilo de UI.
#[derive(Clone, Debug)]
pub struct RetainedBudget {
    used: Arc<AtomicUsize>,
    limit: usize,
}
#[derive(Debug)]
pub struct Reservation {
    used: Arc<AtomicUsize>,
    bytes: usize,
}
impl RetainedBudget {
    pub fn new(limit: usize) -> Self {
        Self {
            used: Arc::new(AtomicUsize::new(0)),
            limit,
        }
    }
    pub fn reserve(&self, bytes: usize) -> Option<Reservation> {
        self.used
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(bytes).filter(|&total| total <= self.limit)
            })
            .ok()?;
        Some(Reservation {
            used: self.used.clone(),
            bytes,
        })
    }
    pub fn used(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.used.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quality_defaults_and_economy_are_bounded() {
        let normal = Quality::default();
        let economy = Quality {
            economical: true,
            ..Quality::default()
        };
        assert_eq!(
            (normal.animation_side(), normal.interval_us()),
            (768, 66_667)
        );
        assert_eq!(
            (economy.animation_side(), economy.interval_us()),
            (512, 100_000)
        );
        assert!(economy.image_side() <= normal.image_side());
        assert_eq!(economy.mesh_size(), (512, 384));
    }
    #[test]
    fn image_limits_grow_and_leave_room_for_file_and_bitmap() {
        let mut previous: Option<ImageCaps> = None;
        for limit in ImageLimit::ALL {
            let caps = limit.caps();
            // El lector tiene a la vez el archivo codificado y el mapa de bits.
            assert!(caps.file_bytes + caps.decode_bytes < caps.process_bytes as u64);
            if let Some(previous) = previous {
                assert!(caps.file_bytes > previous.file_bytes);
                assert!(caps.pixels > previous.pixels);
                assert!(caps.process_bytes > previous.process_bytes);
                assert!(caps.wall > previous.wall);
            }
            previous = Some(caps);
        }
        assert_eq!(ImageLimit::default(), ImageLimit::Standard);
    }
    #[test]
    fn shared_reservations_survive_owner_and_release_once() {
        let budget = RetainedBudget::new(100);
        let shared = budget.clone();
        let lease = Arc::new(budget.reserve(70).unwrap());
        let worker = lease.clone();
        drop(lease);
        assert!(shared.reserve(31).is_none());
        assert!(shared.reserve(usize::MAX).is_none());
        assert_eq!(shared.used(), 70);
        drop(worker);
        assert_eq!(shared.used(), 0);
        assert!(shared.reserve(100).is_some());
        assert!(RetainedBudget::new(0).reserve(1).is_none());
    }
}
