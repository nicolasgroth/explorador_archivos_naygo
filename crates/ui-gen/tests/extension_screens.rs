// Naygo — las pantallas de extensiones solo se compilan en las versiones que las traen.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

#[test]
fn only_builds_with_extensions_carry_their_screens() {
    let code = std::fs::read_to_string(env!("SLINT_INCLUDE_GENERATED")).unwrap();
    assert!(code.contains("InnerConfigWindow"));
    for screen in ["InnerExtensionCard", "InnerWarnIcon", "ExtensionSheetVm"] {
        assert_eq!(
            code.contains(screen),
            cfg!(feature = "extensions"),
            "{screen}"
        );
    }
}
