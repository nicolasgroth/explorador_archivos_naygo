# Barra horizontal: plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans (ejecución en la misma sesión).

**Goal:** discos y Configurar siempre a la derecha, hueco en medio, y plegado por pasos.

**Architecture:** `core::toolbar_fit::fit` decide con anchos y espacio; `ui-slint::toolbar_fit` la liga
al global `ToolbarFit`; `app-window.slint` calcula los anchos sin mirar el paso actual y dibuja.

**Tech Stack:** Rust, Slint 1.16 con renderer por software.

**Spec:** `docs/superpowers/specs/2026-12-30-barra-y-configuracion-design.md` (§3).

## Global Constraints

- Configurar, Refrescar, navegar, y buscar y ver nunca se esconden.
- «⋯» lleva solo lo escondido. Refrescar, discos y Configurar no van ahí.
- Los discos visibles son los primeros, en el orden de hoy.
- Quitar el texto por espacio no cambia la preferencia guardada.
- Textos por clave en los 10 idiomas. Sin I/O en el hilo de UI.
- `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=3`.

## Review Focus

1. Un disco que aparece o desaparece con «+N» abierto: la lista se actualiza y se cierra si no queda nada.
2. Agrandar la ventana con «⋯» o «+N» abiertos: el menú se cierra si su botón ya no está.
3. Catorce discos en una ventana baja: la lista tiene scroll.
4. Etiquetas largas (puntos de montaje en Linux): se recortan con «…» y no empujan a Configurar.
5. Expulsar una unidad que está dentro de «+N»: sigue siendo posible.

### Task 1: decisión de plegado

**Files:** Create `crates/core/src/toolbar_fit.rs`; Modify `crates/core/src/lib.rs`.

**Produces:** `fit(m: &Metrics, drives: &[f32], want_labels: bool, available: f32) -> Fit`, con
`Fit { labels: bool, drives: usize, folded: Folded }` y `Folded { None, Panels, All }`.

- [x] Pruebas: orden de los pasos, cero/uno/cuatro/seis/catorce discos, todos los anchos de 300 a 2400
  (lo elegido cabe, y agrandar nunca esconde algo).
- [x] Implementar; `cargo test -p naygo-core toolbar_fit`.

### Task 2: barra y menús

**Files:** Create `crates/ui-gen/ui/toolbar-parts.slint`, `crates/ui-slint/src/toolbar_fit.rs`;
Modify `app-window.slint`, `drive-button.slint`, `types.slint`, `main.rs`;
Test `crates/ui-slint/tests/toolbar_render.rs`.

**Consumes:** `core::toolbar_fit::fit`. **Produces:** `AppWindow.toolbar-fit: ToolbarFitVm`,
`toolbar-slack: length` (espacio libre medido de verdad), menús «+N» y «⋯».

- [x] Pruebas de dibujo: para cada ancho, `toolbar-slack` nunca es negativo y el borde derecho es Configurar;
  «+N» navega y expulsa; punto rojo; menús que se cierran al agrandar.
- [x] Implementar y revisar las capturas.

### Task 3: textos y documentación

- [x] Claves `slint.drive.all` y `slint.drive.more` en 10 idiomas; quitar `slint.toolbar.refresh_drives` si queda sin uso.
- [x] Guía de usuario §1, ARQUITECTURA, CHANGELOG, BACKLOG.
- [x] Pruebas completas, clippy, fmt, prueba en vivo, PR y versión de prueba.

Al probar en vivo: Windows no respeta un ancho mínimo de la barra, así que por debajo del último paso
(unos 500 px) se recorta la parte izquierda y Configurar sigue a la vista.
