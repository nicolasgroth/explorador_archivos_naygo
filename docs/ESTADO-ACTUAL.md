# Naygo — estado actual

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.

SPDX-License-Identifier: MIT

Solo lo vigente. El historial de entregas, gates y hashes anteriores está en el
[estado histórico](evidencia/estado-historico-2026.md); lo pendiente, en el [backlog](BACKLOG.md).

## Versión

- **Publicada:** 0.5.18 (tag `v0.5.18`, 2027-01-01), en GitHub Releases. Las versiones 0.4.0 a 0.5.6
  fueron builds locales; sus novedades están en el [CHANGELOG](../CHANGELOG.md).
- **En desarrollo:** lo nuevo va a `## [Sin publicar]` del CHANGELOG. La versión siguiente se crea
  con `scripts\bump.ps1 -Level patch` (sin `-Level`, el script infiere el nivel desde el último
  tag). Después se suben solo `main` y el tag nuevo (`git push origin main v<versión>`): `-Push`
  también subiría los tags locales `archive/*`.
- Rama única: `main`. Los PR #2 a #37 y #39 están fusionados.
- **Extensiones, etapa 1 (PR #25):** hechos el paquete firmado, el proceso aislado, el
  visor `.obj`, la Vista previa y Configuración → Extensiones. Solo van en la
  [versión interna](BUILD.md#versión-interna-con-extensiones); las públicas no las traen. Está
  [medida](evidencia/VALIDACION-extensiones-etapa1.md); Nicolás probó la interna el 30 de
  diciembre. Falta un equipo lento ([backlog](BACKLOG.md#4-extensiones)).

## Resumen del lote 0.5.7

1. Copiar y mover ya no atraviesan enlaces (junctions, symlinks) al planificar: no hay bucles ni
   borrado del contenido apuntado. Un enlace se mueve como enlace; entre volúmenes queda en el
   origen y el paso se informa como fallido.
2. Antes de sobrescribir o mover se comprueba la identidad real del archivo (mismo archivo por
   otra ruta, hard links, mayúsculas y minúsculas).
3. En Windows la copia usa `CopyFile2`: conserva fechas, atributos y flujos alternativos, y un
   mover entre volúmenes es durable antes de borrar el origen. Rutas de más de 260 caracteres.
4. Los placeholders de nube (OneDrive solo en línea) no se tratan como enlaces; la búsqueda por
   contenido y los puntos de comparación no los descargan. Restaurar desde la Papelera ya no pisa un destino que aparece
   durante la operación.
5. Una subcarpeta ilegible dentro de una copia o un movimiento se informa como fallo y no se borra
   su origen. Un recurso de red caído no bloquea los listados locales (cupos de 8 locales y
   4 remotos).
6. Abrir archivos, terminal y Explorador corre en un hilo propio: ya no bloquea la interfaz.
7. Menú contextual nativo completo ("Enviar a", "Abrir con", íconos de extensiones; implementado,
   pendiente de validación manual). "Nuevo" no aparece ahí: desde 0.5.16 está el submenú propio
   «Nuevo archivo».
8. Rendimiento: modelos persistentes en la sincronización de la UI y `RowsModel` por tramos en
   listados grandes. Build: el código Slint generado vive en el crate `naygo-ui-gen` y el release
   usa `debug = "line-tables-only"`.
9. Textos que faltaban por traducir, en los 10 idiomas.
10. Lote visual: una sola barra de ruta por panel (breadcrumb, copiar ruta, menú «⋯» en paneles
    angostos), punto de archivos nuevos, panel de operaciones compacto y progreso en el título y
    en la barra de tareas.
11. Pestañas de paneles: la «x» cierra, menú contextual con cerrar y separar, asa para arrastrar y
    foco de teclado estable.
12. Deshacer y Papelera: deshacer un Move de carpeta por pasos, «Reintentar» sin lo ya publicado,
    restauración por el `$I` de la Papelera (sin adivinar si hay duplicados), `write_atomic`
    tolerante al antivirus y motivos de bloqueo traducidos.

## Cifras del lote

Medidas en el PC de desarrollo; detalle y método en [BENCHMARKS.md](BENCHMARKS.md) (secciones
de compilación, "Memoria en ejecución — línea base", "T12" y "T13").

| Medida | Antes | Después |
|---|---|---|
| Pico de RAM del build release | 10,9 GiB | 6,7 GiB |
| Tamaño del PDB | 473 MB | 177 MB |
| Recompilar tras tocar un `.rs` de UI (dev) | 1 min 01 s | 18,9 s |
| `cargo check` tras tocar un `.rs` de UI | 41 s | 4,4 s |
| CPU en reposo por cada 20 s (ventana abierta) | 5,33 · 2,14 · 1,86 · 0 · 4,47 s | 0,66 · 0,72 · 0,02 · 0,02 · 0,64 s |
| CPU en 12 s tras un cambio en carpeta de 100.000 | 8–12 s | 0,22 s |
| Memoria tras ese evento (WS / privada) | 256 / 249 MiB | 176 / 157 MiB |
| Actualizar / agregar una fila con 100.000 | 28,5 / 22,3 ms | 3,80 / 4,14 ms |

Memoria en ejecución (release, WS / privada): bandeja 47/21 MiB; ventana en reposo 56–59 /
26–28 MiB; carpeta de 100.000 entradas ~185/167 MiB (≈1,4 KiB por fila). Sin crecimiento en
reposo.

Salvedades: tocar un `.slint` en dev quedó más lento (1 min 02 s → 1 min 27 s). El build release
completo tardó ~10 min más que la línea base anterior, sin causa confirmada (la línea base es de
otro commit). El pico de 10,9 GiB es la cifra del build supervisado de 0.5.6, probablemente
medida como compromiso del Job y no como working set.

## Gate

`scripts/test-all.ps1` sobre el árbol de `main` en `36668cfa` (PR #8), 2026-12-12: 1972 tests
pasaron, 0 fallaron y 12 quedaron ignorados; clippy sin warnings y formato correcto. El CI de
GitHub (`gate`) pasó en los PR #6, #7 y #8.

## Distribución

- **Publicación:** los artefactos de 0.5.7 los genera `release.yml` al subir el tag `v0.5.7`:
  portable, instalador y `SHA256SUMS.txt`. Van sin firma Authenticode (SignPath no está activado
  en el repositorio).
- **Build local validada:** `dist/` generado el 2026-12-12 con `scripts/build-release-guarded.ps1`
  desde el mismo árbol (todavía con el número 0.5.6). Nicolás lo instaló sobre su versión anterior
  y validó en vivo:
  - las pestañas (cerrar, menú, separar);
  - los menús, incluido «Más opciones de Windows…», que tarda más con muchas extensiones
    instaladas;
  - las pruebas rápidas de la [lista de validación](evidencia/VALIDACION-0.5.7.md).

  Queda pendiente la copia grande con pausa y la barra de tareas.

## Medición final y decisiones

La medición de memoria y CPU sobre este mismo binario está en `BENCHMARKS.md`, sección "Cierre del
lote — medición final": no hay regresión respecto de las mediciones intermedias del lote. Las
decisiones que se tomaron sin consultar al autor, con su motivo y su costo si resultan
equivocadas, están en [`evidencia/decisiones-lote-0.5.7.md`](evidencia/decisiones-lote-0.5.7.md).
