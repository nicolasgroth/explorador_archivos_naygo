// Naygo — restaurar una sección de Configuración a sus valores de fábrica, y deshacerlo.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Qué valores tiene cada sección lo decide `naygo_core::config::section`. Aquí se agrega lo que no
// está en `Settings`: el mapa de atajos y la preferencia que dura solo la sesión.

use crate::config_ctrl::ConfigCtrl;
use naygo_core::{
    config::{section::Section, Settings},
    keymap::KeyMap,
};

/// Los valores de un momento dado.
#[derive(Clone, PartialEq)]
struct Values {
    settings: Settings,
    keymap: KeyMap,
    skip_external_drop_session: bool,
}

/// Una restauración que todavía se puede deshacer.
pub(crate) struct Restored {
    section: Section,
    before: Values,
    after: Values,
}

impl ConfigCtrl {
    fn values(&self) -> Values {
        let mut settings = self.settings.clone();
        // Cambian solos mientras se usa Naygo: no cuentan como cambiar una opción.
        settings.window = None;
        settings.task_space_recents.clear();
        Values {
            settings,
            keymap: self.keymap.clone(),
            skip_external_drop_session: self.skip_external_drop_confirmation_session,
        }
    }

    fn copy_section(&mut self, from: &Values, section: Section) {
        self.settings.copy_section(&from.settings, section);
        if section == Section::Operations {
            self.skip_external_drop_confirmation_session = from.skip_external_drop_session;
        }
        if section == Section::Shortcuts {
            self.keymap = from.keymap.clone();
            self.save_keymap();
        } else {
            self.save();
        }
    }

    /// Deja una sección con sus valores de fábrica y los guarda.
    pub fn restore_section(&mut self, section: Section) {
        let before = self.values();
        let mut keymap = self.keymap.clone();
        keymap.reset_all();
        let factory = Values {
            settings: Settings::default(),
            keymap,
            skip_external_drop_session: false,
        };
        self.copy_section(&factory, section);
        self.restored = Some(Restored {
            section,
            before,
            after: self.values(),
        });
    }

    /// Devuelve a la sección recién restaurada lo que tenía. `None` si ya no se puede.
    pub fn undo_restore(&mut self) -> Option<Section> {
        if !self.can_undo_restore() {
            return None;
        }
        let restored = self.restored.take()?;
        self.copy_section(&restored.before, restored.section);
        Some(restored.section)
    }

    /// ¿Se restauró una sección y desde entonces no cambió ninguna opción? Si cambió alguna, olvida
    /// la restauración: volver atrás pisaría esa elección.
    pub fn can_undo_restore(&mut self) -> bool {
        if let Some(restored) = &self.restored {
            if restored.after != self.values() {
                self.restored = None;
            }
        }
        self.restored.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naygo_core::keymap::Action;

    fn ctrl() -> (tempfile::TempDir, ConfigCtrl) {
        let dir = tempfile::tempdir().unwrap();
        let ctrl = ConfigCtrl::new(dir.path().to_path_buf());
        (dir, ctrl)
    }

    #[test]
    fn restaurar_solo_cambia_su_seccion_y_se_deshace() {
        let (_dir, mut c) = ctrl();
        c.set_confirm_trash(true);
        c.set_skip_external_drop_confirmation_session(true);
        c.set_paste_text_name("mío".into());
        let before = c.values();

        c.restore_section(Section::Operations);
        assert!(!c.settings.confirm_trash);
        assert!(!c.skip_external_drop_confirmation_session);
        assert_eq!(c.settings.paste_text_name, "mío");

        assert_eq!(c.undo_restore(), Some(Section::Operations));
        assert!(c.values() == before);
        // Deshacer no se ofrece dos veces.
        assert_eq!(c.undo_restore(), None);
    }

    #[test]
    fn restaurar_los_atajos_no_toca_el_global() {
        let (_dir, mut c) = ctrl();
        let factory = c.chord_text_for(Action::Copy);
        let global = c.settings.global_hotkey;
        c.keymap
            .unbind(Action::Copy, &c.keymap.chords_for(Action::Copy)[0].clone());
        c.settings.global_hotkey_enabled = false;
        let changed = c.chord_text_for(Action::Copy);
        assert_ne!(changed, factory);

        c.restore_section(Section::Shortcuts);
        assert_eq!(c.chord_text_for(Action::Copy), factory);
        assert_eq!(c.settings.global_hotkey, global);
        assert!(!c.settings.global_hotkey_enabled);

        assert_eq!(c.undo_restore(), Some(Section::Shortcuts));
        assert_eq!(c.chord_text_for(Action::Copy), changed);
    }

    /// Mover la ventana no es cambiar una opción; elegir otra cosa, sí.
    #[test]
    fn deshacer_dura_hasta_cambiar_otra_opcion() {
        let (_dir, mut c) = ctrl();
        c.set_paste_confirm(true);
        c.restore_section(Section::Paste);
        c.settings.task_space_recents.push("a".into());
        assert!(c.can_undo_restore());
        c.set_paste_jpg_quality(50);
        assert!(!c.can_undo_restore());
        assert_eq!(c.undo_restore(), None);
        assert!(!c.settings.paste_confirm);
        assert_eq!(c.settings.paste_jpg_quality, 50);
    }
}
