# Ventana de Configuración — plan (PR 2)

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
SPDX-License-Identifier: MIT

**Objetivo:** la ventana de Configuración con menú lateral agrupado, grupos con borde y las opciones
reubicadas, sin perder ninguna.

**Diseño:** `docs/superpowers/specs/2026-12-30-barra-y-configuracion-design.md`, sección 4 (llega con el
PR de la barra). Aprobado por Nicolás el 31 de diciembre de 2026.

**Cómo:** el estado y las acciones de la ventana pasan a un global interno (`Cfg`). `ConfigWindow`
conserva los mismos nombres hacia Rust, como alias. Cada sección es un archivo que lee `Cfg`.

## Reglas

- Los índices `cat` no cambian (`8` = Acerca de, `9` = Íconos, `10` = Extensiones).
- Solo existe la sección abierta. Sin animaciones nuevas, sombras ni recorte redondeado.
- El hilo de UI no hace I/O. Todo texto por clave en los 10 idiomas.
- No cambia el formato de la configuración guardada.
- Textos ≥ 4,5:1 y bordes de control ≥ 3:1 en los 15 temas.

## Casos que hay que cuidar

1. Ventana angosta (560 px): menú de solo íconos, y ninguna etiqueta ni control cortado.
2. Idiomas largos (alemán, francés): las etiquetas se acortan con «…», los controles no.
3. Muchos temas del usuario: la galería crece y no tapa lo que sigue.
4. Filtro sin resultados en una lista: lo dice, y al borrarlo vuelve la lista completa.
5. Fuente que no está entre las sugeridas: se ve su nombre y se puede cambiar.

## Tareas

- [x] **1. Red de seguridad.** `crates/ui-slint/tests/config_options.rs` recorre a clics cada sección
      de la ventana de hoy y compara las acciones que se disparan con una lista. Otra prueba exige que
      toda acción declarada esté en esa lista. Debe pasar **antes** de mover nada.
- [x] **2. Colores.** `core::theme::settings_colors(&Theme) -> SettingsColors` (`page`, `group`, `menu`,
      `menu_active`, `menu_hover`, `hover`, `dim`, `accent_text`, `error_text`, `control_border`, `hairline`) con prueba en los
      15 temas. `theme_apply` los pasa a `Theme.cfg-*`.
- [x] **3. Filtros.** `core::text_match`: sin mayúsculas ni tildes. `config_filter.rs`
      los liga a las listas de atajos, reglas e íconos.
- [x] **4. Piezas y estado.** `cfg-state.slint` (global `Cfg`), `cfg-widgets.slint` (grupo, fila,
      interruptor, botón, combo), `cfg-nav.slint` (menú lateral). Los controles se usan con el teclado.
- [x] **5. Secciones.** Un archivo por sección, según la tabla del diseño. Se actualiza la lista de la
      tarea 1 con la sección nueva de cada opción; la unión no cambia.
- [x] **6. Muestra y miniaturas.** Las filas de muestra salen de Rust con los formatos reales; las
      miniaturas van oscuros, claros y del usuario.
- [x] **7. Textos y documentos.** 10 idiomas, guía, CHANGELOG, BACKLOG y arquitectura.
- [x] **8. Comprobar.** Pruebas completas, clippy, fmt, capturas a 560 y 860 px en claro y oscuro, copia
      en vivo, PR y versión de prueba.
