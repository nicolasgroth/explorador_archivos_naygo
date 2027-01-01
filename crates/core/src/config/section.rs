// Naygo — qué valores guardados pertenecen a cada sección de Configuración, para restaurar una sola.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use super::Settings;

/// Secciones de Configuración con valores propios.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    General,
    Operations,
    Paste,
    Appearance,
    /// Sus valores no están en `Settings`: son el mapa de atajos.
    Shortcuts,
    Advanced,
    Preview,
    Icons,
}

impl Section {
    /// Por el índice interno de la ventana. `None` en las que no tienen valores propios.
    pub fn from_index(index: i32) -> Option<Self> {
        Some(match index {
            0 => Self::General,
            1 => Self::Operations,
            2 => Self::Paste,
            3 => Self::Appearance,
            4 => Self::Shortcuts,
            6 => Self::Advanced,
            7 => Self::Preview,
            9 => Self::Icons,
            _ => return None,
        })
    }
}

/// Copia los campos nombrados, sin tocar los demás.
macro_rules! take {
    ($to:ident, $from:ident: $($field:ident),+ $(,)?) => {{
        $($to.$field = $from.$field.clone();)+
    }};
}

impl Settings {
    /// Copia de `from` solo los valores de `section`.
    ///
    /// Quedan fuera, aunque se vean en la sección: el idioma (cambiaría los textos de golpe), el
    /// inicio con Windows y su forma de iniciar (viven en el registro), el atajo global, y lo que armó
    /// el usuario (tabla guardada, reglas de vista previa e íconos por objeto).
    pub fn copy_section(&mut self, from: &Settings, section: Section) {
        match section {
            Section::General => take!(self, from:
                show_parent_entry, size_no_subdirs, new_items_at_end, home_dir, icon_only,
                bar_position, show_drive_usage, drive_low_percent, window_title_mode, tray_enabled,
                close_to_tray),
            Section::Operations => take!(self, from:
                ops_mode, verify_after_copy, confirm_trash, confirm_drop_between_panes,
                confirm_external_drops, ops_display, show_op_summary, auto_hide_operations,
                animations_enabled),
            Section::Paste => take!(self, from:
                paste_confirm, paste_text_name, paste_text_ext, paste_image_name, paste_image_fmt,
                paste_jpg_quality),
            Section::Appearance => take!(self, from:
                theme, fonts, row_density, date_format, size_format),
            Section::Shortcuts => {}
            Section::Advanced => take!(self, from:
                low_power_mode, recent_limit, frequent_dirs_limit, footer_enabled, footer_preset,
                footer_custom_template),
            Section::Preview => take!(self, from:
                preview_economical, preview_text_max_bytes, preview_image_limit,
                auto_highlight_code),
            Section::Icons => take!(self, from: icon_set, use_system_file_icons),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        BarPosition, LowPowerMode, OpsDisplay, OpsMode, RowDensity, WindowTitleMode,
    };
    use std::collections::BTreeSet;

    const SECTIONS: [Section; 8] = [
        Section::General,
        Section::Operations,
        Section::Paste,
        Section::Appearance,
        Section::Shortcuts,
        Section::Advanced,
        Section::Preview,
        Section::Icons,
    ];

    /// Lo que ninguna sección restaura.
    const LEFT_OUT: &[&str] = &[
        // Se ven en la ventana, pero no se restauran con su sección.
        "autostart",
        "autostart_minimized",
        "default_table",
        "global_hotkey",
        "global_hotkey_enabled",
        "icon_overrides",
        "language",
        "preview_rules",
        // No tienen control en la ventana.
        "cache_max_dirs",
        "column_width_mode",
        "hide_dotfiles",
        "highlight_duration",
        "show_hidden",
        "show_system",
        "task_space_recents",
        "toolbar_glyph_color",
        "toolbar_icon_style",
        "version",
        "window",
    ];

    /// Todo lo restaurable, con un valor distinto del de fábrica.
    fn changed() -> Settings {
        let d = Settings::default();
        Settings {
            show_parent_entry: !d.show_parent_entry,
            size_no_subdirs: !d.size_no_subdirs,
            new_items_at_end: !d.new_items_at_end,
            home_dir: "otra".into(),
            icon_only: !d.icon_only,
            bar_position: BarPosition::Side,
            show_drive_usage: !d.show_drive_usage,
            drive_low_percent: 20,
            window_title_mode: WindowTitleMode::PathOnly,
            tray_enabled: !d.tray_enabled,
            close_to_tray: !d.close_to_tray,
            ops_mode: OpsMode::Parallel,
            verify_after_copy: !d.verify_after_copy,
            confirm_trash: !d.confirm_trash,
            confirm_drop_between_panes: !d.confirm_drop_between_panes,
            confirm_external_drops: !d.confirm_external_drops,
            ops_display: OpsDisplay::Modal,
            show_op_summary: !d.show_op_summary,
            auto_hide_operations: !d.auto_hide_operations,
            animations_enabled: !d.animations_enabled,
            paste_confirm: !d.paste_confirm,
            paste_text_name: "a".into(),
            paste_text_ext: "b".into(),
            paste_image_name: "c".into(),
            paste_image_fmt: crate::clipboard::ImageFmt::Jpg,
            paste_jpg_quality: 10,
            theme: crate::theme::ThemeId::new("otro"),
            fonts: crate::config::fonts::FontPreferences {
                interface: "Arial".into(),
                ..Default::default()
            },
            row_density: RowDensity::Comfortable,
            date_format: crate::format::DateFormat::DmyDate,
            size_format: crate::format::SizeFormat::Kb,
            low_power_mode: LowPowerMode::Always,
            recent_limit: 7,
            frequent_dirs_limit: 7,
            footer_enabled: !d.footer_enabled,
            footer_preset: crate::footer::FooterPreset::Full,
            footer_custom_template: "{sel}".into(),
            preview_economical: !d.preview_economical,
            preview_text_max_bytes: d.preview_text_max_bytes + 1,
            preview_image_limit: crate::preview_policy::ImageLimit::Maximum,
            auto_highlight_code: !d.auto_highlight_code,
            icon_set: "fluent".into(),
            use_system_file_icons: !d.use_system_file_icons,
            ..d
        }
    }

    /// Nombres de los campos en que difieren.
    fn differences(a: &Settings, b: &Settings) -> BTreeSet<String> {
        let (a, b) = (
            serde_json::to_value(a).unwrap(),
            serde_json::to_value(b).unwrap(),
        );
        a.as_object()
            .unwrap()
            .iter()
            .filter(|(name, value)| b[name.as_str()] != **value)
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Un valor nuevo de `Settings` obliga a decidir si alguna sección lo restaura.
    #[test]
    fn cada_valor_es_de_una_sola_seccion_o_queda_fuera() {
        let (default, changed) = (Settings::default(), changed());
        let mut seen: BTreeSet<String> = LEFT_OUT.iter().map(|name| name.to_string()).collect();
        for section in SECTIONS {
            let mut settings = changed.clone();
            settings.copy_section(&default, section);
            let restored = differences(&settings, &changed);
            assert_eq!(restored.is_empty(), section == Section::Shortcuts);
            for name in restored {
                assert!(seen.insert(name.clone()), "{name} está en dos lugares");
            }
        }
        // Las tareas recientes solo se guardan si hay alguna.
        let with_recents = Settings {
            task_space_recents: vec!["a".into()],
            ..default
        };
        let all: BTreeSet<String> = serde_json::to_value(&with_recents)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(seen, all);
    }

    #[test]
    fn copiar_de_vuelta_devuelve_lo_que_habia() {
        let before = changed();
        for section in SECTIONS {
            let mut settings = before.clone();
            settings.copy_section(&Settings::default(), section);
            settings.copy_section(&before, section);
            assert_eq!(settings, before);
        }
    }

    #[test]
    fn solo_las_secciones_con_valores_propios() {
        let with_values: Vec<i32> = (-1..12)
            .filter(|index| Section::from_index(*index).is_some())
            .collect();
        assert_eq!(with_values, [0, 1, 2, 3, 4, 6, 7, 9]);
    }
}
