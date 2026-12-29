// Naygo — cableado de Configuración → Extensiones: lo que pide la persona y lo que se muestra.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use crate::{
    extensions_vm::{kind, Action, Texts, TypeRow},
    wire::WireCtx,
    workspace_ctrl::{extensions::Dialog, WorkspaceCtrl},
    ConfigWindow, DeferredCallback, ExtensionDialogVm, ExtensionRowVm, ExtensionSheetVm,
    ExtensionTypeVm, ExtensionsUi,
};
use naygo_core::extensions::store::Index;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

#[cfg(test)]
#[path = "callbacks_extensions_tests.rs"]
mod tests;

/// Los modelos viven lo mismo que la ventana: recrearlos en cada cambio le quitaría el foco al control
/// que la persona está usando.
struct Page {
    rows: Rc<VecModel<ExtensionRowVm>>,
    types: RefCell<Rc<VecModel<ExtensionTypeVm>>>,
    /// Lo que elige cada opción de `types`.
    choices: RefCell<Vec<Choice>>,
    shown: RefCell<ExtensionDialogVm>,
}

struct Choice {
    ext: String,
    ids: Vec<Option<String>>,
}

/// Muestra el selector de archivos. Bloquea como cualquier diálogo del sistema.
pub(crate) fn pick_package(window: &ConfigWindow, config: &PickerTexts) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_parent(&window.window().window_handle())
        .set_title(&config.title)
        .add_filter(&config.filter, &["naygoext"])
        .pick_file()
}

/// Los textos del selector, ya traducidos: mientras está abierto no se retiene el controlador.
pub(crate) struct PickerTexts {
    title: String,
    filter: String,
}

pub(crate) fn wire_extensions(
    cfg_win: &Rc<ConfigWindow>,
    ctx: &WireCtx,
    extension_refresh: &DeferredCallback,
    pick: impl Fn(&ConfigWindow, &PickerTexts) -> Option<PathBuf> + 'static,
) {
    let ui = cfg_win.global::<ExtensionsUi>();
    let page = Rc::new(Page {
        rows: Default::default(),
        types: Default::default(),
        choices: Default::default(),
        shown: Default::default(),
    });
    ui.set_available(true);
    ui.set_rows(page.rows.clone().into());

    let ctrl = ctx.ctrl.clone();
    let refresh: Rc<dyn Fn()> = Rc::new({
        let (ctrl, page, window) = (ctrl.clone(), page.clone(), cfg_win.as_weak());
        move || {
            if let Some(window) = window.upgrade() {
                page.refresh(&window.global::<ExtensionsUi>(), &ctrl.borrow());
            }
        }
    });
    *extension_refresh.borrow_mut() = Some(refresh.clone());

    // Cada pedido va al controlador; después se muestra cómo quedó y el tick espera la respuesta.
    let ask = {
        let (ctrl, start) = (ctrl.clone(), ctx.start_timer.clone());
        let refresh = refresh.clone();
        move |request: &dyn Fn(&mut WorkspaceCtrl)| {
            request(&mut ctrl.borrow_mut());
            refresh();
            start();
        }
    };
    ui.on_enter({
        let ask = ask.clone();
        move || ask(&WorkspaceCtrl::load_extensions)
    });
    ui.on_forget_lost({
        let ask = ask.clone();
        move || ask(&WorkspaceCtrl::ask_forget_lost_extensions)
    });
    ui.on_open_types({
        let ask = ask.clone();
        move || ask(&WorkspaceCtrl::open_extension_types)
    });
    ui.on_open_sheet({
        let ask = ask.clone();
        move |id| ask(&|ctrl| ctrl.open_extension_sheet(&id))
    });
    ui.on_ask_uninstall({
        let ask = ask.clone();
        move |id| ask(&|ctrl| ctrl.ask_extension_uninstall(&id))
    });
    ui.on_set_enabled({
        let ask = ask.clone();
        move |id, enabled| ask(&|ctrl| ctrl.set_extension_enabled(&id, enabled))
    });
    ui.on_confirm({
        let ask = ask.clone();
        move || ask(&WorkspaceCtrl::confirm_extension_dialog)
    });
    ui.on_cancel({
        let ask = ask.clone();
        move || ask(&WorkspaceCtrl::cancel_extension_dialog)
    });
    ui.on_leave({
        let ask = ask.clone();
        move || ask(&WorkspaceCtrl::close_extension_dialogs)
    });
    ui.on_set_viewer({
        let (ask, page) = (ask.clone(), page.clone());
        move |row, option| {
            let choice = page.choice(row, option);
            if let Some((ext, id)) = choice {
                ask(&|ctrl| ctrl.set_extension_viewer(&ext, id.clone()));
            }
        }
    });
    ui.on_copy({
        let ctrl = ctrl.clone();
        let start = ctx.start_timer.clone();
        move |text| {
            let sent = ctrl.borrow_mut().copy_preview_text(&text, None);
            start();
            sent
        }
    });
    ui.on_import({
        let window = cfg_win.as_weak();
        move || {
            let Some(window) = window.upgrade() else {
                return;
            };
            let texts = {
                let ctrl = ctrl.borrow();
                PickerTexts {
                    title: ctrl.config.t("extensions.import"),
                    filter: ctrl.config.t("extensions.file_filter"),
                }
            };
            if let Some(path) = pick(&window, &texts) {
                ask(&|ctrl| ctrl.inspect_extension(path.clone()));
            }
        }
    });
}

impl Page {
    fn refresh(&self, ui: &ExtensionsUi, ctrl: &WorkspaceCtrl) {
        let translate = |key: &str| ctrl.config.t(key);
        let texts = Texts(&translate);
        let none = Index::default();
        let index = ctrl.extension_index().unwrap_or(&none);

        let (state, title, body) = match ctrl.extensions_loaded() {
            None => (0, String::new(), String::new()),
            Some(Ok(())) => (1, String::new(), String::new()),
            Some(Err(refusal)) => (2, texts.refusal_title(Action::Load), texts.refusal(refusal)),
        };
        ui.set_state(state);
        ui.set_failure_title(title.into());
        ui.set_failure(body.into());
        ui.set_damaged(ctrl.extensions_damaged());
        update(&self.rows, texts.rows(index), |a, b| a.id == b.id);

        let (dialog, sheet) = self.dialog(&texts, index, ctrl);
        let is_types = dialog.kind == kind::TYPES;
        let opened = *self.shown.borrow() != dialog;
        if is_types {
            let naygo_opens = ctrl.naygo_opens();
            let rules = &ctrl.config.settings.preview_rules;
            self.show_types(ui, texts.type_rows(index, rules, &*naygo_opens), opened);
        }
        ui.set_sheet(sheet);
        ui.set_dialog(dialog.clone());
        if opened {
            *self.shown.borrow_mut() = dialog;
            ui.set_dialog_serial(ui.get_dialog_serial() + 1);
        }
    }

    fn dialog(
        &self,
        texts: &Texts<'_>,
        index: &Index,
        ctrl: &WorkspaceCtrl,
    ) -> (ExtensionDialogVm, ExtensionSheetVm) {
        let only = |dialog| (dialog, ExtensionSheetVm::default());
        match ctrl.extension_dialog() {
            None => Default::default(),
            Some(Dialog::Reading(..)) => only(texts.wait_dialog(true)),
            Some(Dialog::Saving(_)) => only(texts.wait_dialog(false)),
            Some(Dialog::ForgetLost) => only(texts.forget_dialog()),
            Some(Dialog::Types) => only(texts.types_dialog()),
            Some(Dialog::Refused(action, refusal)) => only(texts.refusal_dialog(*action, refusal)),
            Some(Dialog::Sheet(one)) => {
                texts.install_dialog(&one.package, &one.plan, one.previous.as_ref(), one.again)
            }
            Some(Dialog::Downgrade(one)) => only(texts.downgrade_dialog(&one.package, &one.plan)),
            Some(Dialog::Installed(id)) => index
                .get(id)
                .map(|one| texts.installed_dialog(one))
                .unwrap_or_default(),
            Some(Dialog::Uninstall(id)) => index
                .get(id)
                .map(|one| only(texts.uninstall_dialog(index, one, &*ctrl.naygo_opens())))
                .unwrap_or_default(),
        }
    }

    /// `opened`: el diálogo se acaba de abrir. El selector deja de seguir a su fila cuando la persona
    /// elige, así que parte de un modelo nuevo: si el cambio no se guardó, muestra lo que rige.
    fn show_types(&self, ui: &ExtensionsUi, rows: Vec<TypeRow>, opened: bool) {
        let (vms, choices): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .map(|row| {
                let TypeRow { ext, ids, vm } = row;
                (vm, Choice { ext, ids })
            })
            .unzip();
        self.choices.replace(choices);
        if opened {
            self.types.replace(Rc::new(VecModel::from(vms)));
        } else {
            update(&self.types.borrow(), vms, |a, b| a.ext == b.ext);
        }
        ui.set_types(ModelRc::from(self.types.borrow().clone()));
    }

    fn choice(&self, row: i32, option: i32) -> Option<(String, Option<String>)> {
        let choices = self.choices.borrow();
        let choice = choices.get(usize::try_from(row).ok()?)?;
        let id = choice.ids.get(usize::try_from(option).ok()?)?;
        Some((choice.ext.clone(), id.clone()))
    }
}

/// Deja `model` con `items`, sin tocar las filas que siguen iguales.
fn update<T: Clone + PartialEq + 'static>(
    model: &VecModel<T>,
    items: Vec<T>,
    same: impl Fn(&T, &T) -> bool,
) {
    let kept = model.row_count() == items.len()
        && model.iter().zip(&items).all(|(old, new)| same(&old, new));
    if !kept {
        model.set_vec(items);
        return;
    }
    for (at, item) in items.into_iter().enumerate() {
        if model.row_data(at).as_ref() != Some(&item) {
            model.set_row_data(at, item);
        }
    }
}
