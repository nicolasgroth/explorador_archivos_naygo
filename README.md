# Naygo

Un explorador de archivos rápido y liviano para Windows 10/11, estilo **Commander**
(inspirado en Directory Opus). Paneles dinámicos, navegación por teclado, diez idiomas
incluidos, temas y sets de íconos personalizables.

<p align="center">
  <img src="assets/screenshots/naygo-multipanel.png" alt="Naygo 0.5.4 con dos paneles de archivos y propiedades en tema dark-blue" width="100%">
</p>

<p align="center"><em>Captura real de Naygo 0.5.4: dos carpetas y propiedades en una ventana. Tema dark-blue, barra compacta y datos sintéticos.</em></p>

Las capturas se actualizaron el 2026-11-08 con el ejecutable 0.5.4 y una configuración aislada;
las rutas y nombres son ficticios. El procedimiento de captura está en
[capturas sintéticas](docs/CAPTURAS-SINTETICAS.md).

> **Estado:** UI en Slint (render por software, sin GPU). Funciona: multi-panel con
> redimensionado en vivo (mover un divisor solo afecta a sus dos vecinos; doble clic =
> 50/50), árbol de carpetas, columnas estilo planilla (orden + filtros), renombrado en
> línea y por lotes, plantillas de disposición (Layouts), búsqueda recursiva,
> previsualización (imágenes, SVG, PDF, texto/código, modelos STL/3MF y contenido de
> .zip/.tar/.tar.gz como árbol), sincronización de carpetas, bandeja temporal de archivos,
> conversión de texto, comprimir y extraer .zip, barra de unidades con espacio libre/usado y
> expulsión segura de USB, drag & drop (interno y con el sistema), abrir una terminal en
> la carpeta, configuración completa (incluido Acerca de + Avanzado), diez idiomas, sets
> de íconos personalizables, bandeja del sistema (la X esconde a la bandeja), atajo
> global Ctrl+Alt+Z para invocarlo, iniciar con Windows (directo a la bandeja)
> y navegación por teclado. La ventana recuerda su tamaño y posición.
>
> **Guía de uso:** [`docs/GUIA-DE-USUARIO.md`](docs/GUIA-DE-USUARIO.md) (o **F1** en la app).
> **Novedades por versión:** [`CHANGELOG.md`](CHANGELOG.md) (y la sección "Acerca de" muestra
> las de la versión instalada).

**Documentación del proyecto:** [índice](docs/README.md), [estado actual](docs/ESTADO-ACTUAL.md)
y [arquitectura](docs/ARQUITECTURA.md). El [plan de rutas y preview](docs/plans/2026-09-09-rutas-preview-y-configuracion.md)
separa avances locales por bloque de mejoras pendientes, sin anunciarlas como ya publicadas.
[Code signing policy (política de firma de código)](docs/POLITICA-DE-FIRMA.md) describe el estado de
la solicitud OSS y el procedimiento previsto para firmar las descargas.

## Novedades de 0.5.7

Es la primera versión publicada en GitHub desde la 0.3.0. Lo que trajeron las versiones 0.4.0 a
0.5.6 está en el [changelog](CHANGELOG.md).

- **Pestañas de paneles.** La «x» cierra la pestaña; el clic derecho (o Shift+F10) ofrece cerrarla
  o separarla; y cada pestaña tiene un asa de seis puntos para arrastrarla a otro lugar.
- **Deshacer más seguro.** Deshacer un movimiento de carpeta entre discos, o uno que fusionó con
  una carpeta existente, ya funciona y no se lleva lo que ya había en el destino. Restaurar desde
  la Papelera recupera la entrada exacta aunque haya otras con el mismo nombre, y si no puede
  confirmarla, avisa en vez de adivinar. Los motivos por los que algo no se puede deshacer salen en
  tu idioma.
- **Barra de ruta y paneles más limpios.** Una sola barra de ruta por panel, con breadcrumb, botón
  de copiar ruta y un menú «⋯» cuando el panel es angosto. Los archivos recién llegados se marcan
  con un punto discreto en vez de pintar la fila.
- **Progreso a la vista.** El título de la ventana y el ícono de la barra de tareas muestran el
  avance de las copias (verde, amarillo en pausa, rojo si algo falla). El panel de operaciones es
  más compacto.
- **Copiar y mover con enlaces.** Naygo ya no recorre junctions ni symlinks
  dentro de las carpetas que copia o mueve: no hay bucles ni se borra el contenido al que apunta
  un enlace. Ver [enlaces, nube y rutas largas](#enlaces-nube-y-rutas-largas).
- **Identidad real del archivo.** Antes de sobrescribir o mover se comprueba si origen y destino
  son el mismo archivo por otra ruta (hard link, mayúsculas, `\\?\`); si lo son, Naygo omite el
  paso y deja el original intacto.
- **Copias más fieles.** En Windows se conservan fechas, atributos y flujos alternativos
  (`Zone.Identifier`), y un mover entre volúmenes escribe la copia en disco antes de borrar el
  origen. Funcionan las rutas de más de 260 caracteres.
- **Carpetas problemáticas.** Una subcarpeta ilegible se informa como fallo sin detener la
  operación ni borrar su origen. Un recurso de red caído ya no bloquea los listados locales.
  Restaurar desde la Papelera no pisa un archivo que aparezca en el destino.
- **OneDrive.** La búsqueda por contenido y los puntos de comparación no descargan los archivos
  que están solo en línea.
- **Interfaz que no se congela.** Abrir archivos, la terminal o el Explorador corre en segundo
  plano. El menú «Más opciones de Windows…» muestra completos «Enviar a», «Abrir con» y los
  submenús de las extensiones instaladas, con sus íconos.
- **Menos CPU y memoria.** Medido en el PC de desarrollo ([benchmarks](docs/BENCHMARKS.md)):

  | Medida | 0.5.6 | 0.5.7 |
  |---|---|---|
  | CPU en reposo por cada 20 s, ventana abierta | 5,33 · 2,14 · 1,86 · 0 · 4,47 s | 0,66 · 0,72 · 0,02 · 0,02 · 0,64 s |
  | CPU en 12 s tras un cambio en una carpeta de 100.000 entradas | 8–12 s | 0,22 s |
  | Memoria tras ese cambio (working set / privada) | 256 / 249 MiB | 176 / 157 MiB |
  | Actualizar / agregar una fila con 100.000 entradas | 28,5 / 22,3 ms | 3,80 / 4,14 ms |

  En release (working set / privada), Naygo usa 47/21 MiB en la bandeja, 56–59 / 26–28 MiB con la ventana en reposo y
  ~185/167 MiB con una carpeta de 100.000 entradas abierta (≈1,4 KiB por fila), sin crecer en
  reposo.
- **Compilar cuesta menos.** El pico de RAM del build release bajó de 10,9 GiB a 6,7 GiB y el PDB
  de 473 MB a 177 MB. En desarrollo, recompilar tras tocar un `.rs` de la UI bajó de 1 min 01 s a
  18,9 s y `cargo check` de 41 s a 4,4 s. Salvedades: tocar un `.slint` quedó más lento
  (1 min 02 s → 1 min 27 s) y el build release completo tardó unos 10 minutos más que la línea
  base anterior, sin causa confirmada (esa línea base es de otro commit).

Los cambios completos están en el [changelog](CHANGELOG.md) y el estado del proyecto en el
[estado actual](docs/ESTADO-ACTUAL.md).

## Enlaces, nube y rutas largas

- **Enlaces (junctions y symlinks).** Un junction a carpeta se lista como carpeta y se abre con
  doble clic o Enter. Al copiar, si seleccionas un enlace a carpeta, se copia su contenido una vez;
  los enlaces a carpeta que hay *dentro* de lo copiado no se recorren y se informan como fallidos.
  Al mover, el enlace se traslada como enlace dentro del mismo volumen; entre volúmenes queda en
  el origen. Calcular el tamaño no entra en enlaces anidados.
- **OneDrive y otros proveedores de nube.** Los archivos "solo en línea" no se tratan como
  enlaces. La búsqueda por contenido los omite y los puntos de comparación los marcan como
  cobertura incompleta, para no descargarlos.
- **Rutas largas.** Copiar y mover usan rutas extendidas, por lo que funcionan con más de 260
  caracteres aunque la opción de rutas largas de Windows esté apagada.

Detalle en la [guía de usuario](docs/GUIA-DE-USUARIO.md).

## Objetivos

- **Rápido ante todo.** Navegar entre carpetas se siente instantáneo, incluso con decenas de
  miles de archivos o discos de red lentos (listado por streaming incremental).
- **Estilo Commander.** Paneles dinámicos acoplables, dos (o más) carpetas a la vez, atajos
  de teclado para todo.
- **Personalizable.** Diez idiomas incluidos (es, en, pt, fr, de, it, zh, ja, ko, hi;
  agregar otro = soltar un archivo), temas con *color sets* intercambiables en caliente y
  sets de íconos configurables objeto por objeto.
- **Cancelable.** Cualquier operación larga (copiar, mover, listar, calcular tamaño) se puede
  detener al instante.
- **Liviano y robusto.** Bajo consumo, y nunca se cae porque un disco de red se desconecte.

## Funcionalidades

- **Puntos de comparación** desde Disposiciones o Ctrl+P: guardar metadatos y SHA-256 opcional,
  comparar más tarde con cobertura explícita y enviar cambios presentes a bandeja/entregas.
  Sin restauración de bytes ni indexador. [Guía de puntos](docs/PUNTOS-DE-COMPARACION.md).
- **Consultas guardadas multiraíz** desde F3 o Ctrl+P: filtros de nombre/contenido, tamaño y
  fechas relativas, ejecución explícita cancelable, resultados seleccionables y envío a bandeja.
  Sin indexador residente. [Guía de consultas](docs/BUSQUEDAS-GUARDADAS.md).
- **Espacios por tarea** desde su botón en la barra o Ctrl+P: guardado explícito de paneles, rutas,
  columnas, filtros y bandeja; importar/exportar `.naygospace`, raíz portable y revisión antes
  de cambiar de tarea, sin interrumpir copias o movimientos. [Guía de espacios](docs/ESPACIOS.md).
- Navegación por paneles dual (o múltiples), con ir atrás/adelante (incluidos los botones
  laterales del mouse) y barra de ruta editable con favoritos.
- Árbol de carpetas con expansión incremental y revelado hasta la carpeta activa. Puede ser
  **común** para todos los paneles o **dedicado** a un Files; “Explorador enlazado” crea la
  pareja Árbol + Archivos ya agrupada y el vínculo se conserva al reiniciar.
- Columnas estilo planilla: ordenar, filtrar por tipo de columna y reordenar arrastrando.
- En Windows, íconos del sistema para archivos como opción configurable, desactivada por defecto.
- Operaciones entre paneles (copiar, mover, eliminar) con cola opcional, progreso y cancelación;
  los borrados grandes incluyen planificación y vista previa configurable.
- Asistente de sincronización recursiva entre dos paneles: izquierda→derecha,
  derecha→izquierda o bidireccional, con plan seleccionable y borrado de sobrantes
  desactivado por defecto.
- Bandeja temporal para reunir archivos de carpetas distintas y luego copiarlos, moverlos o
  enviarlos a la papelera como un solo lote. Ctrl/Shift y Ctrl+A marcan el conjunto; las acciones
  usan únicamente los marcados. Quitar referencias o vaciar no borra los archivos originales.
- **Preparar entrega** desde la bandeja o Ctrl+P: revisar los destinos, agrupar por origen,
  usar rutas relativas a una raíz explícita o archivos al mismo nivel, y publicar una carpeta
  nueva o un ZIP. Incluye manifiesto/lista sin rutas privadas y verificación SHA-256 opcional.
  Cancela desde Operaciones; deshacer retira únicamente el destino nuevo, no los originales.
  [Guía de entregas y límites](docs/ENTREGAS.md).
- **Recetas de operaciones** desde Disposiciones o Ctrl+P: reunir una selección o consulta,
  filtrar y preparar una carpeta/ZIP fechado. `.naygorecipe` guarda criterios reutilizables,
  con raíces/destino indicados por ejecución; nunca ejecuta al abrir ni modifica originales.
  [Guía de recetas](docs/RECETAS.md).
- Accesos físicos en el árbol a Escritorio, Documentos, Descargas, Imágenes, OneDrive y
  Dropbox; siguen funcionando aunque Windows o el proveedor los haya reubicado a otra unidad.
- Transformación segura de texto entre CRLF, LF y CR clásico; UTF-8/UTF-16, BOM, salto final
  y limpieza de espacios finales.
- Comprimir la selección en un `.zip` y extraer un `.zip` desde el menú contextual, en
  segundo plano, con progreso, cancelación y deshacer seguro.
- Renombrado en línea, en cadena y por lotes.
- Búsqueda F3 por nombre, patrón Windows (`*`, `?`) y texto dentro de archivos, con raíz
  editable, resultados incrementales y rutas relativas.
- Previsualización liviana: imágenes, SVG, PDF (texto y metadatos), texto/código, modelos
  3D STL/3MF rasterizados por CPU y contenido de archivos ZIP, TAR y TAR.GZ.
  Los modelos 3D ofrecen rotación con el mouse, tonos y vistas sólidas, con bordes o en malla;
  3MF admite colores de materiales básicos y puede usar la miniatura si no hay geometría usable.
  Imágenes/SVG/PDF/comprimidos usan lectores aislados cancelables con límites Windows.
  WebP/GIF/APNG animados con pausa/reanudación y repetición, decodificación secuencial
  acotada y reloj dedicado al preview; sin convertir Naygo en reproductor de audio/vídeo.
- Cálculo de tamaño de carpetas bajo demanda.
- Barra de unidades de disco con espacio libre/total y porcentaje usado; ícono propio para
  unidades USB y expulsión segura.
- Integración con Windows: menú contextual del shell (con sus submenús, como «Enviar a»), "Abrir con", ejecutar `.exe` como
  administrador con Shift o clic derecho, detección de cambios y de dispositivos, y drag & drop
  interno o externo desde Explorer y gestores de archivos. La recepción admite carpetas y archivos
  virtuales de aplicaciones como 7-Zip/WinRAR, conserva el árbol temporal y confirma la ruta
  completa del destino; si el panel cambia durante la preparación, exige elegir otro destino abierto.
  La confirmación puede omitirse por una sesión o desactivarse en Configuración; los conflictos
  siguen solicitando una decisión. La matriz de compatibilidad por aplicación sigue en validación.
  Incluye bandeja del sistema y
  arranque opcional con Windows.
- Sets de íconos: diez de fábrica (Lucide, Mono, Tabler, Material, Flat Color, Fluent,
  Outline, Tiles, Vivid y Pastel),
  cambio de ícono por objeto (o un PNG propio) y packs `.naygoset` para compartir.
- Atajo global **Ctrl+Alt+Z** (configurable) que muestra Naygo y lo trae al frente desde
  cualquier aplicación.
- La **X** esconde a la bandeja del sistema (salir de verdad: menú de la bandeja); la
  ventana recuerda tamaño, posición y maximizado entre sesiones.
- Configuración completa: apariencia, atajos, previsualización, plantilla de tabla, opciones
  avanzadas y sección "Acerca de".
- Tipografía por función en Apariencia: fuente del sistema para la interfaz, listados que
  heredan de ella y fuente monoespaciada para el preview. Cada grupo admite otra familia
  instalada; no se descargan ni distribuyen fuentes adicionales.
- Refresco local desde cada panel (F5 en el activo) y global desde la barra superior:
  paneles abiertos, ramas desplegadas y unidades, sin recorrer todo el disco.

## De simple a multipanel

Naygo no obliga a trabajar siempre con una interfaz compleja. Una plantilla puede dejar solo
la carpeta actual para navegar con la máxima claridad, y otra puede reunir árbol, varios
paneles de archivos y propiedades para operaciones más exigentes.

![Naygo 0.5.4 en disposición Minimalista, tema paper y archivos sintéticos](assets/screenshots/naygo-minimal.png)

<p align="center"><em>Disposición Minimalista en tema paper; solo muestra datos de demostración.</em></p>

Las disposiciones se pueden guardar y restaurar. El árbol puede ser común a todos los paneles
o estar enlazado a uno específico, para que cada zona de trabajo conserve su propio contexto.

## ¿Qué aporta Naygo?

| Necesidad | Naygo | Explorador de Windows | Gestores comerciales (en general) |
| --- | --- | --- | --- |
| Trabajar entre carpetas | Varios paneles dentro de una ventana | Pestañas o ventanas separadas | Habitualmente dos paneles |
| Adaptar el espacio de trabajo | Paneles dinámicos y disposiciones guardables | Disposición principalmente fija | Depende del producto |
| Árbol de directorios | Común o dedicado y enlazado a un panel | Un árbol por ventana | Depende del producto |
| Operaciones largas | Cola integrada, progreso, velocidad, cancelación y deshacer; también para borrados grandes | Diálogos separados del explorador | Habitualmente disponible |
| Confirmar un borrado grande | Planificación y vista previa opcional antes de ejecutar | Confirmación general | Depende del producto |
| Sincronizar dos carpetas | Plan previo, tres direcciones y eliminación opcional | Requiere operaciones manuales | Habitualmente disponible |
| Reunir archivos dispersos | Bandeja temporal entre carpetas | Selección limitada a la carpeta actual | Depende del producto |
| Revisar archivos de impresión 3D | Preview STL/3MF por CPU, sin abrir otra app | Sin preview STL/3MF nativo general | Depende de extensiones o del producto |
| Portabilidad y transparencia | Portable, código abierto MIT y sin telemetría | Integrado en Windows, código cerrado | Normalmente propietario y de pago |
| Equipos modestos y máquinas virtuales | Render por software, sin requerir GPU | Integrado con el sistema | Depende del producto |

Naygo no intenta reemplazar cada función especializada de las alternativas de pago. Su valor
está en concentrar el flujo cotidiano de navegar, comparar y operar archivos con rapidez, sin
suscripción, publicidad ni funciones que consuman recursos en segundo plano. Las prestaciones
de los gestores comerciales varían entre productos y versiones; la tabla resume categorías,
no pretende ser una comparativa exhaustiva.

## Stack

Rust + [Slint](https://slint.dev) (UI con renderizador por software, sin GPU) + el crate
oficial `windows` para la integración con el Shell de Windows. Open source, sin dependencias
de pago.

## Arquitectura

El workspace tiene cuatro crates:

| Crate | Paquete | Responsabilidad |
|---|---|---|
| `crates/core` | `naygo-core` | Lógica pura, sin UI ni Windows: listados, operaciones, búsqueda, configuración, i18n, temas. |
| `crates/platform` | `naygo-platform` | Todo lo que toca el sistema operativo: Shell, COM/OLE, Papelera, unidades, copia nativa. |
| `crates/ui-gen` | `naygo-ui-gen` | Los archivos `.slint` y el código Rust que Slint genera desde ellos. |
| `crates/ui-slint` | `naygo-ui-slint` (binario `naygo`) | La interfaz: controladores y puente entre `core` y Slint. |

Regla de diseño: el hilo de la interfaz no hace I/O de disco. Detalle en
[arquitectura](docs/ARQUITECTURA.md).

## Descargar

**[⬇ Descargar Naygo (portable)](https://github.com/nicolasgroth/explorador_archivos_naygo/releases/latest/download/Naygo-portable.zip)** — siempre apunta a la última versión publicada. También está el [instalador](https://github.com/nicolasgroth/explorador_archivos_naygo/releases/latest/download/Naygo-setup.exe).

Los enlaces entregan la última versión publicada en GitHub Releases (0.5.7). Cada descarga trae
`SHA256SUMS.txt` para verificarla.

## Instalación

- **Portable**: descarga `Naygo-<versión>-portable.zip`, descomprímelo y ejecuta `naygo.exe`.
  No instala nada.
- **Instalador**: ejecuta `Naygo-<versión>-setup.exe` y sigue el asistente (disponible en
  siete idiomas; incluye un paso para elegir el idioma inicial de Naygo entre los diez
  disponibles, preseleccionado según el idioma de Windows, y una casilla opcional "Iniciar
  Naygo al arrancar Windows"). Si ya tienes una versión instalada, el instalador la
  actualiza sin perder tu configuración.

La primera vez, Windows SmartScreen puede advertir "editor desconocido" (el `.exe` no está
firmado): haz clic en **"Más información" → "Ejecutar de todos modos"**.

## Compilar desde el código

Necesitas Rust (toolchain MSVC). Para compilar y empaquetar, consulta
[`docs/BUILD.md`](docs/BUILD.md) y [`docs/DISTRIBUTION.md`](docs/DISTRIBUTION.md).

Resumen:
- Compilar release: `cargo build --release` (el binario queda en `target/release/naygo.exe`).
- Empaquetar portable + instalador: `scripts\build-release.ps1`.
- Publicar una versión nueva: `scripts\bump.ps1` (sube la versión según los commits, mueve el
  CHANGELOG y crea el tag; agrega `-Push` para publicar).

## Uso por línea de comandos

`naygo.exe` acepta argumentos opcionales:

```
naygo.exe [<carpeta>] [--theme <id>] [--layout <nombre>] [--help] [--version]
```

- `<carpeta>`: abre Naygo en esa carpeta al iniciar (debe existir). Es lo que usa "Abrir en
  Naygo" del menú contextual del Explorador.
- `--theme <id>`: aplica un tema solo en esa sesión (no cambia tu configuración). Los ids son
  los temas de Configuración → Apariencia (p. ej. `dark-blue`, `winxp`, `paper`, `solarized-dark`).
- `--layout <nombre>`: aplica una plantilla de disposición de paneles (de las del menú Layouts,
  incluidas las tuyas).
- `--tray`: arranca minimizado en la bandeja (sin mostrar la ventana). Es el argumento que
  usa la entrada "Iniciar con Windows" cuando está activo "Iniciar minimizado en la
  bandeja"; si la bandeja está desactivada, se ignora sin efecto.
- `--help`, `--version`: muestran un cuadro con la ayuda o la versión.

Los valores que no existan se ignoran (la app abre igual y deja un aviso).

## Licencia

[MIT](LICENSE) © 2026 **Nicolás Groth / ISGroth**.

Libre de usar, modificar y distribuir. Si te sirve, se agradece mencionar a Nicolás Groth e
ISGroth.

Naygo usa software de terceros bajo sus propias licencias. La edición Windows mantiene MIT y
publica su inventario en [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md). La alfa Linux
requiere avisos específicos, incluida la excepción GPL-3 Linux-only para la bandeja; su estado
documental y los pendientes de validación están en
[`THIRD-PARTY-NOTICES-LINUX.md`](THIRD-PARTY-NOTICES-LINUX.md). La interfaz usa
[Slint](https://slint.dev) bajo la licencia *royalty-free* seleccionada por el proyecto.
