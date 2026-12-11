# Lote visual 0.5.7 — plan de implementación

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.

> **Para agentes:** SUB-SKILL REQUERIDA: superpowers:subagent-driven-development. Pasos con casillas (`- [ ]`).

**Objetivo:** aplicar los puntos aprobados de la propuesta visual de la fase 5, con los ajustes que pidió
Nicolás el 2026-11-24, más un panel de operaciones compacto y el progreso en la barra de tareas.

**Arquitectura:** cambios en `.slint` (`crates/ui-gen/ui/`), su cableado en `crates/ui-slint/src/`, un
envoltorio Win32 nuevo en `crates/platform/src/window.rs` y lógica pura en `crates/core` cuando haga falta.
Ningún cambio de comportamiento de archivos.

**Stack:** Rust 1.96, Slint 1.16 (winit, render por software), crate `windows` 0.62.

**Spec:** la propuesta `docs/propuestas/propuesta-visual-0.5.7.html` más la respuesta de Nicolás del
2026-11-24 (resumida abajo). Donde chocan, manda la respuesta de Nicolás.

## Respuesta de Nicolás (fuente de autoridad)

- Toolbar agrupada y de un solo tono: aprobada.
- Asa de arrastre en lugar de «mover»: aprobada, "muy importante".
- Barra de ruta: la barra del panel **conserva** atrás, adelante, los historiales y subir. Se puede
  quitar la ruta de la toolbar solo si la del panel se puede editar escribiendo y sigue siendo
  clicable por segmentos, "con esa inteligencia". El botón **copiar ruta se queda**, con un ícono
  mejor; hoy el ícono queda "verde pegado" tras copiar: debe volver al ícono original y mostrar un
  aviso de que la ruta quedó en el portapapeles.
- Breadcrumb sin huecos y más inteligente: siempre se ve el disco y al menos las últimas carpetas;
  se pueden ver todas "en algún grado".
- Contraste: a criterio del implementador (versión acotada de la propuesta).
- Archivos nuevos: en vez de pintar toda la fila, un ícono pequeño que diga que es nuevo, con
  información al pasar el mouse. Ventana sugerida: copiados en los últimos 5 minutos, creados en
  los últimos 2–3; el criterio final queda al implementador.
- Propiedades: un valor cortado se expande al pasar el mouse o con un clic; copiar el valor es "muy
  buena idea".
- Panel de operaciones: hoy ocupa mucho; debe adaptarse al espacio. Etiqueta y valor en la misma
  línea ("Copiado 8,2 GB / 100 GB"), cajas más bajas, el historial no debe quedar escondido bajo un
  scroll que no se nota. Mostrar algo más útil sobre los archivos de la operación.
- Barra de tareas de Windows: el título debe mostrar la carpeta abierta y, mientras se copia o
  mueve, un porcentaje; idealmente el progreso sobre el ícono, como otras aplicaciones.

## Restricciones globales

- `CARGO_BUILD_JOBS=1`. Un solo proceso cargo a la vez en todo el equipo. Si un comando cargo
  pasa de 20 minutos sin salida nueva, se detiene y se reporta (el 2026-11-24 hubo que reiniciar el
  PC por procesos pegados).
- Gate al cerrar cada tarea: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
  -- -D warnings`, y los tests de los crates tocados. Gate completo (`scripts/test-all.ps1`) al final.
- `core` no conoce Windows ni Slint. El hilo de UI no hace I/O de disco.
- Ningún texto visible hardcodeado: claves i18n en los 10 idiomas (`crates/core/src/i18n/*.json`),
  español neutral sin voseo; `python scripts/check_i18n_lang.py <código>` para cada idioma.
- Cada archivo nuevo lleva el header Naygo + SPDX. Sin dependencias nuevas.
- Nunca lanzar, detener ni enviar entrada al Naygo instalado del autor (el de su carpeta de
  programas de usuario). Instancias de prueba: copia del exe en
  `target/bench-runtime/<carpeta>/` con `NAYGO_DEBUG_MULTI_INSTANCE=1`.
- **Evidencia visual obligatoria** en cada tarea que cambie la interfaz: un render headless del antes
  y del después (el patrón de `crates/ui-slint/tests/theme_render.rs` / `aux_panel_render.rs`) guardado
  como PNG en `target/agent-out/lote-visual/<tarea>/` y citado en el reporte, en al menos un tema
  oscuro (`dark-blue`) y uno claro (`isgroth-nieve`), y a dos anchos cuando la tarea sea responsive.
- Commits en español, sin push.

## Foco de revisión

1. Un panel angosto (≈ 280 px): ninguna barra, encabezado ni tarjeta debe recortar controles o
   texto esencial; lo que no cabe se colapsa de forma predecible.
2. Rutas largas, raíces de red (`\\servidor\recurso`) y rutas `\\?\`: el breadcrumb debe mostrar
   siempre la raíz y la carpeta actual.
3. Temas claros: todo color nuevo sale de tokens del tema, nunca de un literal.
4. Teclado: Ctrl+L, Esc y Enter en el editor de ruta del panel; el foco vuelve al listado al salir.
5. Una operación de miles de archivos pequeños: la barra de tareas y el panel no deben despertar
   el tick ni repintar más de lo que hoy hacen.

---

### Task V1: Copiar ruta del panel — ícono que vuelve y aviso

**Files:** `crates/ui-gen/ui/file-panel.slint` (~795-822, `CheckIcon` ~78), test de render.

- [ ] Causa conocida: `flash-timer` tiene `running: copy-box.flashed` y en `triggered` asigna
  `self.running = false`, lo que **rompe el binding**; desde el segundo clic el ✓ no se apaga. Usar el
  patrón del toast (`app-window.slint:937-946`): timer sin binding, reinicio explícito en el clic.
- [ ] Ícono: reemplazar el portapapeles por el ícono de "copiar" (dos hojas superpuestas), dibujado
  con `Path` en `Theme.text-dim`, igual que los demás de la barra. El ✓ dura 1,2 s.
- [ ] El aviso ya existe (`show-toast(Tr.pathbar-copied)` en `app-window.slint:1506`): comprobar que
  su texto diga que la ruta quedó en el portapapeles; si no, ajustar la clave en los 10 idiomas.
- [ ] Test que haga dos clics seguidos (con tiempo simulado o invocando el timer) y compruebe que el
  ✓ se apaga las dos veces.

### Task V2: Encabezado de panel — asa, maximizar y tooltips

**Files:** `crates/ui-gen/ui/app-window.slint` (~1288-1433), i18n.

- [ ] Quitar el Text «mover» y el espaciador de 50 px. Agregar a la izquierda del título un asa de
  6 puntos dibujada con `Path` (`Theme.text-dim`, 14 px), con cursor de mover. El arrastre sigue
  funcionando desde todo el encabezado, como hoy.
- [ ] Maximizar: fondo transparente (hover `Theme.hover-bg`), ícono dibujado (cuadrado / dos
  cuadrados) en lugar de los glifos «□»/«▣».
- [ ] Tooltips: asa «Arrastra para mover el panel»; maximizar «Maximizar o restaurar» con el atajo
  de `ToggleMaximizePane` (hoy Ctrl+Shift+M) por el mecanismo `tip(key, Action)` existente; cerrar
  «Cerrar panel». El clic derecho que cierra el panel se conserva y se menciona en el tooltip de
  cerrar ("clic derecho en el encabezado también lo cierra").
- [ ] Con pestañas (TabBar) el asa no aparece; el botón maximizar mantiene su posición actual.

### Task V3: Toolbar — sin campo de ruta, cinco grupos, un solo tono

**Files:** `app-window.slint` (~926-1281, 2370-2438), `toolbar-path.slint`, `callbacks_pathbar.rs`,
`sync.rs` (~1025-1037), `path_window_events.rs`, `icons.rs`, `callbacks_refresh.rs`, tests listados.

- [ ] Quitar el campo global `ToolbarPath` y su overlay de edición (`edit-toolbar`). Ctrl+L y el ✎
  del panel ya editan dentro de la barra del panel (`callbacks_pathbar.rs:72-97`, `input.rs:906`):
  ese pasa a ser el único editor. Quitar `toolbar-path-start`, `active-path*`,
  `toolbar-path-favorite` y su escritura por tick en `sync.rs`. `toolbar-path.slint` se borra si
  nada más lo usa. Actualizar o reemplazar los tests que lo usan:
  `tests/toolbar_path.rs`, `tests/theme_render.rs`, `tests/folder_focus.rs`,
  `callbacks_pathbar_tests.rs` (el comportamiento que cubrían —borrador, destino capturado,
  cancelación— se vuelve a probar sobre el editor del panel).
- [ ] Atrás, adelante, sus historiales, inicio y subir **se quedan** en la toolbar (actúan sobre el
  panel activo; Ruling del controlador, sujeto a veto de Nicolás).
- [ ] Separadores en cinco grupos, iguales en modo ancho y compacto: Navegar | Buscar y ver
  (buscar, ojo, historial, favoritos) | Paneles (dividir, panel, intercambiar, clonar, apilar,
  disposiciones, espacios) | Crear (nueva carpeta, terminal) | Sistema (refrescar, unidades,
  configuración). En compacto, lo que hoy va a «Más opciones» sigue yendo ahí.
- [ ] «Más opciones»: botón de 30 px con ícono de tres puntos dibujado con `Path`; el texto pasa al
  tooltip.
- [ ] Espacios: ícono propio de capas dibujado con `Path` en `Theme.text` (no se agrega un PNG a los
  10 sets).
- [ ] Un solo tono: los íconos `tb-*` de la toolbar se tiñen siempre con el color de toolbar
  (`theme_text_rgb` o `toolbar_glyph_color`), aunque el set sea multicolor. Los íconos de archivos y
  carpetas no cambian.
- [ ] Recalcular los umbrales de `toolbar-compact` (hoy 1060/1450 px) con el espacio que libera el
  campo de ruta, medido en el render; actualizar
  `main.rs::responsive_toolbar_breakpoint_tracks_width_and_icon_label_preference`.

### Task V4: Barra de ruta del panel — breadcrumb inteligente y edición

**Files:** `crates/ui-gen/ui/breadcrumb-bar.slint`, `file-panel.slint` (~690-964),
`crates/core/src/path_segments.rs`, wiring en `crates/ui-slint/src/`.

- [ ] La barra conserva, de izquierda a derecha: ‹ ⌄ › ⌄ ↑, breadcrumb, ✎ editar, ⟳ refrescar,
  ☆ favorito, copiar ruta (V1), vista profunda.
- [ ] Separador «›» como elemento propio de ancho fijo **entre** segmentos; sin separador antes del
  primero.
- [ ] Raíz como ficha con ícono de disco: «D:» para unidades, «servidor › recurso» para UNC (dos
  segmentos), y la forma sin prefijo `\\?\`. Para eso `split_segments` devuelve si el primer
  segmento es una raíz y de qué tipo; tests nuevos en `path_segments.rs` para `C:\`, `C:\a\b`,
  `\\srv\share\x`, `\\?\C:\x`, `\\?\UNC\srv\share\x`.
- [ ] Colapso: cuando no cabe, se ocultan los segmentos **del medio** y en su lugar aparece una
  ficha «…» que abre el menú de carpetas superiores que hoy abre el botón «…» (popup `ancestors`).
  Siempre visibles: la raíz, la carpeta actual y tantas carpetas finales como quepan. El botón «…»
  fijo de la izquierda desaparece. El cálculo de qué cabe se hace con anchos reales: Slint expone el
  `preferred-width` de cada segmento; si el cálculo en Slint resulta inviable, Rust recibe el ancho
  disponible y los anchos medidos y devuelve cuántos segmentos finales mostrar. Ningún segmento se
  corta a media letra.
- [ ] Carpeta actual en `font-weight: 600`. Cada segmento conserva tooltip con la ruta completa,
  clic para navegar y clic derecho para su menú.
- [ ] Clic en la zona vacía a la derecha del último segmento abre el editor del panel (el mismo de
  ✎ y Ctrl+L).
- [ ] Editor del panel: mientras edita, mantiene visibles copiar y favorito (hoy solo los tenía el
  editor de la toolbar). Esc cancela, Enter navega, el foco vuelve al listado.

### Task V5: Archivos nuevos — ícono en vez de fila pintada

**Files:** `file-panel.slint` (~1066-1095, celda de nombre), `types.slint`, `vm_builders.rs`,
`workspace_ctrl/listing.rs` (~928-934, 1417-1424, 1488-1515), `watch.rs`, `tick.rs`, config e i18n.

- [ ] La fila deja de pintarse con `Theme.highlight.with-alpha(0.22)`. Junto al nombre aparece un
  ícono pequeño de "nuevo" (punto o destello de 8–10 px en `Theme.icon-accent`, dibujado con `Path`)
  mientras la fila esté marcada. La prioridad de fondos del resto (selección, filtro, comparación,
  hover, cebra) no cambia.
- [ ] Duración: 5 minutos para todo lo que hoy marca la fila (vigilante de carpetas, creaciones
  propias, novedades desde la última visita). `highlight_secs()` pasa de 8 s a 300 s para el default.
  El tick sigue durmiendo hasta el próximo vencimiento: un ícono que solo aparece y desaparece no
  necesita despertar cada segundo.
- [ ] Tooltip al pasar el mouse sobre el ícono, calculado al momento del hover (callback puro de
  Rust, sin repintado periódico): «Nuevo · llegó hace 2 min» para el vigilante y creaciones propias,
  «Nuevo o modificado desde tu última visita» para el otro caso.
- [ ] Revisar el efecto de la ventana de 5 minutos sobre «Archivos nuevos al final del listado»
  (`file_pane.rs:1558`, `1612`) y sobre la selección de llegadas; el comportamiento visible del orden
  no debe cambiar respecto de hoy salvo que la posición al final dure lo mismo que el ícono —
  documentar la decisión en el reporte.
- [ ] Tests existentes de resaltado actualizados (lista en el reporte del levantamiento:
  `sync.rs:3235`, `workspace_ctrl/tests.rs:1636`, `tests_simular.rs:1320`, `watch.rs:367/380/413`,
  `file_pane.rs:1558/1612`, `theme_render.rs`).

### Task V6: Propiedades — valores completos y copiar

**Files:** `crates/ui-gen/ui/inspector-panel.slint`, `app-window.slint` (tooltip ~1870-1895,
montaje ~1588-1597), wiring.

- [ ] Clic en un valor cortado lo expande (ajuste de línea, hasta 6 líneas; una ruta se parte en
  cualquier carácter); otro clic lo vuelve a una línea. Solo se expande la fila clicada.
- [ ] Al pasar el mouse sobre un valor cortado, tooltip con el valor completo. El overlay de tooltip
  hoy mide 22 px fijos: pasa a admitir varias líneas con ancho máximo (≈ 420 px) y ajuste de línea,
  lo que de paso arregla el tooltip multilínea de Espacios.
- [ ] Al pasar el mouse por una fila aparece un ícono de copiar a la derecha; copia el valor por el
  callback existente `preview-copy-text` y muestra un aviso «Copiado al portapapeles».
- [ ] Columna de etiquetas: se mantiene en 84 px (no se midió en los otros idiomas).

### Task V7: Contraste acotado

**Files:** `file-panel.slint` (~1066-1075, 1271-1273), `theme.slint`, `crates/ui-slint/src/theme_apply.rs`,
`crates/core/src/theme/` (test).

- [ ] En filas seleccionadas, las columnas que usan `Theme.text-dim` pasan a `Theme.text`.
- [ ] Token nuevo `control-border`, calculado en Rust por tema: `text_dim` mezclado con el fondo de
  fila en la menor proporción que alcance contraste 3:1 contra `row_bg` y contra el fondo de
  encabezado. Se usa en los bordes de controles (botón Calcular, campo del editor de ruta, fichas del
  breadcrumb, botones con borde). Los separadores decorativos siguen con `divider`.
- [ ] Test en `core` que recorre los 15 temas de fábrica y exige: `text_dim` sobre `row_bg` y
  `row_alt_bg` ≥ 4,5:1; `text` sobre `selection_bg` ≥ 4,5:1; `control-border` calculado ≥ 3:1 sobre
  `row_bg`. La función de contraste WCAG 2.1 y la mezcla viven en `core` y la usan tanto el test como
  `theme_apply`.

### Task V8: Panel de operaciones compacto y adaptable

**Files:** `crates/ui-gen/ui/ops-panel.slint`, `types.slint` (`OpRowVm`), `crates/ui-slint/src/ops_ctrl/mod.rs`
(`ActiveOp`, `op_rows`), tests de render y de `ops_ctrl`.

- [ ] `DataCell` en una línea: etiqueta a la izquierda, valor a la derecha («Copiado  8,2 GB /
  100 GB»), alto ≈ 24 px, padding 4–6 px. Cinco métricas: copiado, velocidad, pico, transcurrido,
  restante.
- [ ] Disposición según el ancho del panel: ≥ 520 px, las cinco en una fila de fichas o en dos filas
  de 3 + 2; entre 320 y 520 px, dos columnas; < 320 px, una lista de líneas. Sin alturas fijas: la
  tarjeta en ejecución debe medir como máximo la mitad de lo que mide hoy a 600 px de ancho (comparar
  en el render).
- [ ] Encabezado de tarjeta en una línea: ícono, verbo, nombre del archivo actual (elide), porcentaje.
  Debajo: «Archivo N de M» y la carpeta relativa del archivo actual.
- [ ] Lista corta de archivos: los últimos 3 archivos terminados de la operación en curso. No hay
  dato en el motor: se deriva en `ActiveOp` cuando cambia `current` en `OpProgress` (el anterior
  pasa a terminado). Se rotulan "terminados" sin afirmar éxito (el resultado por archivo se conoce
  al final).
- [ ] «Saltar» no hace nada hoy (`skip_op` es un no-op intencional, `ops_ctrl/mod.rs:1665-1673`): se
  oculta hasta que exista, y se agrega al backlog.
- [ ] Historial: el encabezado «Historial reciente» muestra cuántas entradas hay y se puede
  plegar; con poco alto, la zona de operaciones y la del historial comparten el espacio en vez de
  empujar el historial fuera de la vista sin aviso. Si sigue habiendo scroll, que se note (barra
  visible o sombra inferior).
- [ ] Tests de `ops_ctrl` para la lista de terminados (cambio de `current`, repetición del mismo
  archivo, operación nueva). Tests de render del panel a 280, 420 y 640 px.

### Task V9: Barra de tareas — título y progreso

**Files:** `crates/platform/src/window.rs`, `crates/ui-slint/src/workspace_ctrl/layout_panes.rs`
(`window_title`), `sync.rs` (~335-338), `ops_ctrl/mod.rs`, `tick.rs`, `crates/core/src/config/mod.rs`.

- [ ] Modo de título nuevo `FolderAndApp`: «Documentos — Naygo» (nombre de la carpeta del panel
  activo; la raíz se muestra como «D:\»). Pasa a ser el default; migración de configuración
  (`CONFIG_VERSION` 6 → 7) que cambia `AppOnly` a `FolderAndApp` una sola vez, porque `AppOnly` era
  el default y no se distingue de una elección. Agregar la opción al selector de Configuración con
  su clave i18n.
- [ ] Mientras haya operaciones en curso, el título lleva delante el porcentaje global: «8 % ·
  Documentos — Naygo», en todos los modos.
- [ ] Porcentaje global = bytes hechos / bytes totales sumados de las operaciones en curso (las
  que están planificando cuentan como indeterminadas).
- [ ] Progreso sobre el ícono de la barra de tareas con `ITaskbarList3` (`SetProgressValue`,
  `SetProgressState`): normal mientras copia, pausado (amarillo) si todas están pausadas,
  indeterminado mientras solo se planifica, error (rojo) por 3 s si una operación termina con
  fallos, y sin estado al terminar. Envoltorio en `platform/window.rs` sobre el HWND de
  `naygo_hwnd`; el objeto COM se crea una vez en el hilo de UI. Se actualiza solo cuando el
  porcentaje entero cambia o cambia el estado.
- [ ] Ni el título ni la barra de tareas deben mantener despierto el tick cuando no hay
  operaciones.

---

## Cierre

- [ ] Gate completo, `check_i18n_lang.py` en los 9 idiomas, `graphify update .`.
- [ ] Actualizar `CHANGELOG.md` (`## [Sin publicar]`), `docs/GUIA-DE-USUARIO.md`, `docs/BACKLOG.md` y
  la propuesta visual (marcar qué se implementó).
- [ ] Regenerar `dist/` y entregar a Nicolás la lista de validación en vivo, con las capturas
  headless del antes y del después.
