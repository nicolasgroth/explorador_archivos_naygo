// Naygo — datos de una unidad y texto que se muestra al pasar el mouse por su botón.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use naygo_core::disk::DiskUsage;
use naygo_core::format::{format_size, SizeFormat};
use naygo_core::icon_kind::DriveKind;

/// Lo que el worker leyó de una unidad. Los campos quedan vacíos si la unidad no responde.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DriveDetails {
    pub(crate) usage: Option<DiskUsage>,
    pub(crate) volume: naygo_platform::drive_space::VolumeInfo,
}

impl DriveDetails {
    /// Lee la unidad. Bloquea (red, óptico): solo desde un worker.
    pub(crate) fn read(root: &std::path::Path) -> Self {
        naygo_platform::drive_space::silence_drive_dialogs();
        Self {
            usage: naygo_platform::drive_space::read_space(root)
                .map(|(total, free)| DiskUsage { total, free })
                .filter(|usage| usage.total > 0),
            volume: naygo_platform::drive_space::read_volume(root).unwrap_or_default(),
        }
    }
}

/// ¿El botón debe avisar poco espacio? Un disco óptico siempre está lleno: nunca avisa.
pub(crate) fn is_low(kind: DriveKind, details: Option<&DriveDetails>, percent: u8) -> bool {
    kind != DriveKind::Optical
        && details
            .and_then(|details| details.usage)
            .is_some_and(|usage| usage.free_below(percent))
}

/// Fracción ocupada (0..1) a pintar en el botón, o -1 si no corresponde relleno. El aviso de
/// poco espacio se pinta aunque el relleno normal esté apagado.
pub(crate) fn fill(
    kind: DriveKind,
    details: Option<&DriveDetails>,
    show_usage: bool,
    low: bool,
) -> f32 {
    match details.and_then(|details| details.usage) {
        Some(usage) if kind != DriveKind::Optical && (show_usage || low) => {
            (usage.used() as f64 / usage.total as f64) as f32
        }
        _ => -1.0,
    }
}

/// Texto del tooltip: una línea por dato, sin líneas vacías.
pub(crate) fn text(
    root: &str,
    kind: DriveKind,
    details: Option<&DriveDetails>,
    low: bool,
    size: SizeFormat,
    t: &dyn Fn(&str) -> String,
) -> String {
    let kind = t(match kind {
        DriveKind::Fixed => "drive.kind.fixed",
        DriveKind::Removable => "drive.kind.removable",
        DriveKind::Network => "drive.kind.network",
        DriveKind::Optical => "drive.kind.optical",
        DriveKind::Unknown => "drive.kind.unknown",
    });
    let Some(details) = details else {
        return [root.to_string(), kind, t("drive.tip.loading")].join("\n");
    };
    let mut lines = vec![if details.volume.label.is_empty() {
        root.to_string()
    } else {
        format!("{} ({root})", details.volume.label)
    }];
    lines.push(if details.volume.file_system.is_empty() {
        kind
    } else {
        format!("{kind} · {}", details.volume.file_system)
    });
    match details.usage {
        Some(usage) => {
            let used_percent = usage.percent_used();
            let line = |key: &str, bytes: u64, percent: u8| {
                t(key)
                    .replace("{v}", &format_size(bytes, size))
                    .replace("{pct}", &percent.to_string())
            };
            lines.push(line("drive.tip.total", usage.total, 100));
            lines.push(line("drive.tip.used", usage.used(), used_percent));
            lines.push(line("drive.tip.free", usage.free, 100 - used_percent));
            if low {
                lines.push(t("drive.tip.low"));
            }
        }
        None => lines.push(t("drive.tip.no_data")),
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn details(total: u64, free: u64, label: &str) -> DriveDetails {
        DriveDetails {
            usage: Some(DiskUsage { total, free }),
            volume: naygo_platform::drive_space::VolumeInfo {
                label: label.into(),
                file_system: "NTFS".into(),
            },
        }
    }

    fn t(key: &str) -> String {
        match key {
            "drive.tip.total" => "T {v}",
            "drive.tip.used" => "U {v} {pct}",
            "drive.tip.free" => "F {v} {pct}",
            other => other,
        }
        .into()
    }

    #[test]
    fn texto_con_etiqueta_muestra_todos_los_datos() {
        let drive = details(100 * GIB, 25 * GIB, "Datos");
        let text = text(
            "D:",
            DriveKind::Fixed,
            Some(&drive),
            false,
            SizeFormat::Auto,
            &t,
        );
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "Datos (D:)");
        assert_eq!(lines[1], "drive.kind.fixed · NTFS");
        assert!(lines[2].starts_with("T 100"));
        assert!(lines[3].starts_with("U 75") && lines[3].ends_with(" 75"));
        assert!(lines[4].starts_with("F 25") && lines[4].ends_with(" 25"));
        assert_eq!(lines.len(), 5);
    }

    #[test]
    fn texto_sin_datos_no_inventa_cifras() {
        let loading = text("Z:", DriveKind::Network, None, false, SizeFormat::Auto, &t);
        assert_eq!(loading, "Z:\ndrive.kind.network\ndrive.tip.loading");
        let empty = DriveDetails::default();
        let text = text(
            "E:",
            DriveKind::Optical,
            Some(&empty),
            false,
            SizeFormat::Auto,
            &t,
        );
        assert_eq!(text, "E:\ndrive.kind.optical\ndrive.tip.no_data");
    }

    #[test]
    fn aviso_y_relleno_respetan_los_ajustes() {
        let low = details(100, 5, "");
        let roomy = details(100, 60, "");
        assert!(is_low(DriveKind::Fixed, Some(&low), 10));
        assert!(!is_low(DriveKind::Fixed, Some(&low), 0), "aviso apagado");
        assert!(!is_low(DriveKind::Fixed, Some(&roomy), 10));
        assert!(!is_low(DriveKind::Optical, Some(&low), 10), "óptico");
        assert!(!is_low(DriveKind::Fixed, None, 10), "sin datos todavía");

        assert!((fill(DriveKind::Fixed, Some(&roomy), true, false) - 0.4).abs() < 1e-6);
        assert_eq!(fill(DriveKind::Fixed, Some(&roomy), false, false), -1.0);
        assert!(fill(DriveKind::Fixed, Some(&low), false, true) > 0.9);
        assert_eq!(fill(DriveKind::Optical, Some(&low), true, false), -1.0);
        assert_eq!(fill(DriveKind::Fixed, None, true, false), -1.0);
    }
}
