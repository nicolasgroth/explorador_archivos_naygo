// Naygo — encabezado del diálogo de conflicto según el tipo de operación.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// El controlador entrega `op-kind` (0=Copiar 1=Mover 2=Eliminar 3=Comprimir 4=Extraer); aquí se
// comprueba el texto que el diálogo pinta para cada código, con textos i18n de prueba.

use slint::{
    platform::{software_renderer::MinimalSoftwareWindow, Platform, WindowAdapter},
    ComponentHandle,
};
use std::rc::Rc;

slint::slint! {
    import { ConflictText } from "../../ui-gen/ui/op-dialogs.slint";
    import { Tr } from "../../ui-gen/ui/i18n.slint";
    export { Tr }
    export component ConflictHeadlineProbe inherits Window {
        width: 10px; height: 10px;
        in property <int> op-kind;
        out property <string> headline: ConflictText.headline(root.op-kind, "a.txt");
    }
}

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

#[test]
fn el_encabezado_nombra_la_operacion_real() {
    let w = MinimalSoftwareWindow::new(Default::default());
    slint::platform::set_platform(Box::new(Headless(w))).unwrap();
    let ui = ConflictHeadlineProbe::new().unwrap();
    let tr = ui.global::<Tr>();
    tr.set_ops_file_kind_copy("T-COPY".into());
    tr.set_ops_file_kind_move("T-MOVE".into());
    tr.set_dlg_delete("T-DELETE".into());
    tr.set_ops_kind_compress("T-COMPRESS".into());
    tr.set_ops_kind_extract("T-EXTRACT".into());
    tr.set_ops_file_kind_other("T-OTHER".into());
    tr.set_dlg_conflict_question("T-Q".into());
    for (kind, verb) in [
        (0, "T-COPY"),
        (1, "T-MOVE"),
        (2, "T-DELETE"),
        (3, "T-COMPRESS"),
        (4, "T-EXTRACT"),
        (5, "T-OTHER"),
    ] {
        ui.set_op_kind(kind);
        assert_eq!(
            ui.get_headline(),
            format!("{verb} — «a.txt» — T-Q"),
            "op-kind {kind}"
        );
    }
}
