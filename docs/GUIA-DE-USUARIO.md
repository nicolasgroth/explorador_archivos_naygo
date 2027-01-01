# Guía de usuario — Naygo

Naygo es un explorador de archivos rápido y liviano para Windows 10/11, estilo
*Commander* (inspirado en Directory Opus / Total Commander / XYplorer). Esta guía
explica cada sección de la app y cómo usarla, sobre todo **por teclado**, que es
la forma más rápida de trabajar.

> **Atajo de ayuda:** dentro de la app, **F1** abre una ayuda rápida con esta
> orientación de uso y la lista de atajos activos; no es una copia de este documento.

Esta guía describe la base 0.5.4 en preparación. Las mejoras futuras se mantienen separadas en el
[plan de rutas, preview y configuración](plans/2026-09-09-rutas-preview-y-configuracion.md).

Al iniciar, Naygo muestra primero sus recursos integrados y aplica después la configuración,
idioma, atajos y workspace guardados en un worker. Esto evita que la lectura inicial de esos datos
detenga la ventana; las opciones que cambies mientras termina la carga se conservan.

Los controles de navegación, carpetas recientes, árbol, acciones del preview y resultados de la
paleta Ctrl+P declaran nombres y acciones para UI Automation. Los menús de contexto y filtros también
exponen sus opciones a lectores de pantalla. La validación completa con Narrador y los diálogos sigue
pendiente de una sesión interactiva.

---

Al usar **Atrás** o **Adelante**, Naygo recupera durante la sesión la selección, el archivo
enfocado, los filtros y la posición que tenía el listado en esa visita. Los archivos que ya no
existen se omiten. Este contexto no se guarda al cerrar Naygo.

Al **subir a la carpeta padre**, mediante teclado o botón, queda seleccionada y visible la
carpeta de donde venías. El árbol señala la carpeta actualmente abierta. **Crear carpetas**
actualiza la rama y selecciona el resultado después de completar la operación; si creas una
ruta anidada, se selecciona su primer nivel en el panel. La siguiente apertura del cuadro
empieza vacía. Se respetan los filtros de visibilidad configurados.
Ctrl/Shift en un doble clic se toma del gesto del mouse; si se pierde el evento de liberación de
una tecla al cerrar un modal, el siguiente doble clic sin modificadores abre la carpeta en el
panel actual.

El resaltado de búsqueda colorea la coincidencia dentro del nombre sin agregar espacios.
El resaltado de los cambios de una visita sigue la ruta del archivo; un archivo con el mismo
nombre en otra carpeta no hereda esa marca.
**Refrescar** conserva la selección por ruta, aunque se inserten o desaparezcan filas.
Los cambios durante un listado se reconcilian al terminar y las operaciones de Naygo
solicitan actualización aunque el sistema no haya notificado el cambio. En ubicaciones
que no admiten vigilancia, usa el refresco del panel o el global; no se sondea todo el disco.

Al pegar texto o una imagen como archivo, `{fecha}` genera `YYYY-MM-DD HH.MM.SS`, con
segundos y hora UTC como en versiones anteriores. Las plantillas personalizadas se conservan.
Si dos pegados coinciden en el mismo segundo/nombre, se añade un sufijo como `(2)` sin
sobrescribir el primero, incluso cuando ambas escrituras están en curso.

Si una carpeta no se puede leer por completo, Naygo muestra los elementos disponibles y un
aviso discreto. Ese resultado parcial no se usa para marcar archivos como eliminados en la
comparación de visitas. Pulsa **F5** para reintentar; si falla el acceso, las filas anteriores de
esa misma carpeta se conservan cuando no llegó ningún resultado nuevo.

La comparación entre visitas se guarda solo durante la sesión y tiene un presupuesto de memoria
limitado. Si la carpeta es demasiado grande o su snapshot fue expulsado por antigüedad, la próxima
visita comienza una comparación nueva; Naygo no marca por ello archivos como eliminados.

Al copiar o mover a otro panel, aparece el **radar de destinos**. Pulsa **1–9** para elegir
rápidamente entre paneles, favoritos, destinos recientes y carpetas frecuentes; **Esc** cancela.
Al mover una carpeta, Naygo procesa primero sus elementos y retira del origen sólo las carpetas
que quedan vacías; si un archivo se omite o falla, su carpeta se conserva junto con el archivo.
En Windows, si otro proceso ocupa el destino durante un movimiento, Naygo conserva ambos archivos
y reporta el conflicto; entre volúmenes usa copia cancelable y retira el origen sólo después de
publicar correctamente el destino.

Al elegir **Reemplazar** una carpeta, Naygo prepara primero el árbol completo en un temporal junto
al destino. El árbol anterior permanece hasta terminar la copia; cancelar o fallar durante esa
preparación conserva el destino y el origen. Para un Move se necesita espacio temporal para otra
copia del árbol, y el origen se retira sólo después de publicar el nuevo árbol y verificar que sus
archivos no hayan cambiado. En Windows la publicación requiere apartar el destino anterior y luego
renombrar el temporal, así que puede haber un instante breve en que la ruta no exista. Si otro
proceso ocupa esa ruta en ese intervalo, Naygo no lo reemplaza y conserva el árbol anterior en un
respaldo `.naygo-backup-*`; un error de limpieza también informa la ubicación del respaldo.
Si Naygo termina entre los renames, al volver a listar esa carpeta o su padre recupera el intento:
restaura el árbol anterior si el nuevo aún estaba en staging, o completa la limpieza si el nuevo ya
se publicó. Si otra aplicación ocupó la ruta, conserva el respaldo y presenta el error. Esta
recuperación cubre la terminación del proceso; no se ha validado pérdida de energía ni fallo del disco.

## 1. La ventana

La ventana se divide en:

- **Barra de herramientas** (arriba), en dos partes con un hueco al medio. A la izquierda, cuatro
  grupos con separadores finos: navegar (atrás, adelante, inicio, subir); buscar y ver (búsqueda,
  visibilidad, recientes y favoritos); paneles (dividir, intercambiar, clonar, apilar,
  disposiciones y Espacios); y crear (nueva carpeta, terminal). A la derecha, siempre a la vista:
  refrescar, unidades y Configuración, al extremo. Los íconos de la barra usan los colores del set elegido;
  los que no se distinguirían del fondo se aclaran u oscurecen según el tema. La barra ya no tiene campo de ruta: la
  ruta se ve y se edita en la barra de cada panel (ver §3). En modo de solo iconos, los tooltips
  conservan el nombre y la función de cada botón.
- **Paneles**: el área principal. Empieza con un panel de archivos; puedes dividir
  en varios (dual-pane y más).
- **Barra de estado** (abajo): ruta del panel activo y conteo de elementos.

El **panel activo** lleva un borde de color de acento. Casi todo (teclado,
operaciones) actúa sobre el panel activo.

**Título de la ventana y barra de tareas:** por defecto el título muestra la carpeta del panel
activo y el nombre de la aplicación, por ejemplo «Documentos — Naygo» (en la raíz de un disco,
«D:\ — Naygo»). En *Configuración → General → Título de la ventana* puedes elegir otro modo:
solo Naygo, Naygo + ruta del panel, solo la ruta o carpeta + Naygo.
Mientras copias o mueves, el título lleva delante el porcentaje total («42 % · Documentos —
Naygo») y el botón de Naygo en la barra de tareas de Windows muestra el progreso sobre el ícono:

| Estado de la barra de tareas | Cuándo |
|------------------------------|--------|
| Verde, con el avance | Hay operaciones en curso. |
| Amarilla | Todas las operaciones en curso están en pausa. |
| Indeterminada (animación) | Se está planificando o calculando y aún no hay porcentaje. |
| Roja, 3 segundos | Una operación terminó con fallos; luego la barra se apaga. |

El porcentaje sale de los bytes (o, si no hay bytes, de los archivos) de las operaciones activas;
no cuenta las que esperan en cola. Si actualizaste desde una versión anterior que usaba «Naygo»
como título, Naygo lo cambió una sola vez al nuevo valor por defecto; si prefieres el anterior,
vuelve a elegir «Solo Naygo».

**Tamaño y posición:** Naygo recuerda el tamaño, la posición y el estado
maximizado de la ventana entre sesiones, así la próxima vez arranca tal como
la dejaste. Si el monitor donde estaba la ventana ya no está conectado (por
ejemplo, cambiaste de notebook a monitor externo), Naygo la abre en una
posición visible en vez de dejarla fuera de pantalla.

**Cerrar a la bandeja:** con la opción activada, el botón **X** oculta Naygo si
hay una vía activa para volver a mostrarlo: el ícono de bandeja o, en Windows,
el atajo global registrado. Para salir desde la bandeja, haz **clic derecho**
en el ícono y elige **Salir**. Si no existe una vía de retorno (por ejemplo,
porque el tray no pudo crearse y no hay atajo global), la X guarda la sesión y
cierra Naygo para no dejar un proceso oculto inaccesible. Puedes cambiar esta
opción en *Configuración → General → "Cerrar a la bandeja (no salir)"*.

**Atajo global (Ctrl+Alt+Z):** funciona **desde cualquier aplicación**, no
solo con Naygo en primer plano: siempre muestra la ventana y la trae al
frente (para esconderla, cierra con la X con «cerrar a la bandeja» activo).
La combinación se puede cambiar o desactivar en
*Configuración → Atajos*. La tecla Windows no se puede usar (la reserva el
sistema); si al capturar una combinación nueva Windows la rechaza —por
ejemplo porque otra aplicación ya la tiene tomada—, Naygo te avisa y conserva
la combinación anterior.

---

## 2. Paneles

Cada panel puede ser de un **tipo**:

| Tipo | Para qué sirve |
|------|----------------|
| **Archivos** | Lista navegable de una carpeta. Es el panel principal. |
| **Árbol** | Árbol de carpetas; puede seguir al último panel de archivos activo o quedar enlazado a uno específico. |
| **Propiedades** | Datos del ítem enfocado (nombre, tipo, tamaño, fechas). Un valor cortado se expande con un clic (ver abajo). |
| **Historial de acciones** | Operaciones hechas, con botón de deshacer. |
| **Favoritos** | Carpetas ancladas + recientes. |
| **Vista previa** | Vista liviana del archivo enfocado: texto, imagen, …o el contenido de un comprimido (`.zip`, `.tar`, `.tar.gz`) como árbol con totales. |
| **Operaciones** | Copias y movimientos en curso, en cola y recién terminados (ver §5). Aparece solo al iniciar una operación. |

En cada espacio hay una sola Bandeja temporal, Favoritos, Vista previa y Operaciones: el menú
deshabilita agregar otro mientras exista. Si una disposición anterior ya contiene duplicados,
puedes cerrarlos sin que Naygo elimine automáticamente ninguno.

**Propiedades — valores largos.** Cuando un valor no cabe (una ruta larga, por ejemplo) aparece
cortado con «…». Tienes tres formas de verlo completo:

- **Clic en el valor:** se expande en varias líneas (hasta 6; una ruta se parte donde haga falta).
  Otro clic lo vuelve a una línea. Solo se expande la fila en la que hiciste clic, y la expansión
  se reinicia al cambiar de ítem.
- **Pasar el mouse:** un tooltip muestra el valor completo, en varias líneas si hace falta.
- **Ícono de copiar:** al pasar el mouse por una fila aparece a la derecha un ícono de copiar; copia
  el valor al portapapeles y avisa «Copiado al portapapeles».

**Dividir y reorganizar:**

- El botón **＋** divide el panel activo (elige dirección: derecha/abajo/izq/arriba).
  Dividir varias veces en la misma dirección crea una fila pareja de paneles (no cajas
  anidadas), así los divisores se comportan de forma predecible.
- El botón **Panel ▾** agrega un panel especial (árbol, propiedades, etc.) o un
  **Explorador enlazado**, que crea Árbol + Archivos como una pareja 28/72. En la cabecera
  del árbol, `○ Árbol común` / `● ↔ carpeta` alterna entre seguir al último panel usado y
  quedar dedicado a ese panel.
- El árbol comienza con accesos a las carpetas conocidas de Windows y a las cuentas de
  **OneDrive/Dropbox** detectadas. Cada acceso navega su carpeta física real —también si fue
  reubicada a otra unidad— y al marcar un panel de archivos el árbol revela esa ubicación.
  Si las filas cambian mientras la ruta activa sigue siendo la misma, el árbol evita volver a
  centrarla automáticamente; al navegar a otra ruta intenta mostrarla.
  Si un proveedor ya no muestra un tramo de la ruta al terminar de listar, el árbol deja de
  esperarlo y el panel conserva la carpeta solicitada y su aviso, desde donde puedes reintentar.
  Cuando vuelva a estar disponible, el panel y el árbol recuperan la carpeta al pulsar **Reintentar**.
- El menú contextual de la zona vacía utiliza la ruta del panel incluso si la carpeta deja de
  estar disponible. Las acciones pueden informar un error si ya no es posible operar en ella.
- **Arrastra el encabezado** de un panel (tiene un **asa de seis puntos** a la izquierda del
  título; se puede agarrar desde cualquier punto del encabezado) sobre otro para reacomodar (los bordes
  dividen; el centro apila como pestaña).
- **Arrastra las barras divisorias** para redimensionar: mientras arrastras verás una
  barra-fantasma de acento que marca dónde quedará el borde; al soltar se aplica. Mover
  una barra solo redimensiona sus **dos paneles vecinos**: el resto de los paneles no se
  mueve. Al cambiar el tamaño de la ventana, todos escalan proporcionalmente.
- **Doble clic en una barra divisoria** reparte el espacio **50/50** entre sus dos
  paneles vecinos.
- **Swap / Clonar / Tabs** (toolbar): intercambiar carpetas de dos paneles, abrir la
  carpeta actual en otro panel, o apilar el panel como pestaña sobre otro.
- Cuando la barra de pestañas recibe el foco, **←/→** recorre las pestañas sin cambiar
  el panel activo; **Enter** o **Espacio** activa la enfocada.
- Cada **pestaña** tiene su propia **asa de seis puntos**: arrástrala para sacar ese panel
  del grupo y acoplarlo en otro lugar (igual que un encabezado; sobre la barra de pestañas de
  otro grupo se suma a ese grupo). La **x** cierra solo esa
  pestaña. **Clic derecho** en la pestaña (o **Menú** / **Shift+F10** con el foco en la barra)
  ofrece **Cerrar pestaña**, **Separar pestaña** y **Reabrir pestaña cerrada** (se elige con
  **↑/↓** y **Enter**); separar la deja como panel propio junto al
  grupo, a la derecha o debajo según el lado más largo.
- **Reabrir pestaña cerrada** (**Ctrl+Shift+W**, también en la paleta **Ctrl+P**) recupera, de más
  nueva a más antigua, las últimas **10** pestañas que cerraste en esta sesión (no se guardan al
  salir). Vuelve con su carpeta, vista, orden, columnas y filtros, al grupo de pestañas donde
  estaba; si ese grupo ya no existe, se apila sobre el panel activo. Si la carpeta ya no existe
  se abre igual y el panel muestra el aviso normal de carpeta no disponible. La opción del menú
  aparece atenuada cuando no hay nada que reabrir. (**Ctrl+Shift+T** sigue siendo «agregar un
  panel».)

**Pie de panel (footer):** cada panel de archivos muestra al pie una barra con
información de **ese** panel: archivos seleccionados sobre el total, bytes marcados, y
espacio libre/total del disco de su unidad. Se muestra u oculta y se da formato desde
**Configuración → Avanzado**, sección *Pie de panel* (ver §9). El formato es **global**
(igual en todos los paneles), pero cada panel muestra **sus propios** datos.

**Vista previa de código y texto:**

- Los archivos `.sif` se tratan como texto en modo **Automático**, igual que `.sh`; la actualización
  agrega la regla a configuraciones existentes sin cambiar los modos o habilitaciones que ya
  guardaste para otras extensiones.

- **Seleccionar y copiar:** TXT, XML y los demás contenidos textuales usan un editor
  de sólo lectura seleccionable. Marca un fragmento y pulsa **Ctrl+C**; el botón de
  cabecera copia todo el contenido cargado, no necesariamente el archivo completo.
  No hay que alternar de modo para copiar XML/código. La presentación seleccionable
  actual es de un solo color, aunque el motor conserve reglas y preparación de resaltado.
  Los lectores de pantalla reciben el campo como «Contenido de la vista previa de texto»;
  la etiqueta identifica el control sin usar el nombre ni el contenido del archivo.
- **Scroll y límites:** rueda/barra recorren el fragmento cargado; al cambiar de archivo
  se reinician selección y viewport. **Configuración → Previsualización → Lectura máxima de texto**
  permite elegir 64 KiB, 256 KiB, 512 KiB o 1 MiB por archivo (256 KiB por defecto). El preview
  informa los bytes leídos y los caracteres/líneas mostrados. Se mantienen topes de 250 líneas y
  1.000 caracteres por línea para proteger el renderizador; un borde rasgado indica que se alcanzó
  algún límite. XML/SIF minificados en una sola línea pueden recortarse por el tope de línea aunque
  se aumente el límite de bytes. Si el corte cae dentro del último carácter UTF-8/UTF-16, se omite
  ese carácter parcial sin cambiar la codificación del resto. Esta opción solo afecta la lectura del
  preview y nunca modifica el archivo original.
- **Imágenes:** un conmutador alterna ajuste al panel y `1:1`, conservando el modo al
  cambiar de imagen. El modo natural usa la imagen preparada por el preview y permite
  scroll si excede el panel; imágenes grandes pueden haberse reducido por sus límites.
  WebP, GIF y APNG (`.png` o `.apng`) animados se reproducen automáticamente si su regla
  de imagen está habilitada. **Pausar / Reanudar** conserva el punto actual; **Repetir**
  aparece al terminar un ciclo finito. Las repeticiones infinitas siguen hasta pausar,
  cancelar o cambiar/ocultar el preview; no existe un corte arbitrario de 60 segundos.
  Se prepara una salida de hasta 768 px y 15 presentaciones/s, sin ampliar imágenes pequeñas.
  **Configuración → Previsualización → Modo económico del preview** reduce las animaciones
  a 512 px / 10 presentaciones/s, imágenes estáticas/SVG a 1024 px y el render 3D a
  512 × 384. Está desactivado por defecto; se guarda y actualiza el preview actual.
  No modifica originales, reglas por extensión ni el modo ajuste/`1:1`.
  Existe un presupuesto compartido para contenido retenido; un modelo demasiado grande
  puede omitirse con un aviso y reintento. Puedes abrirlo con su aplicación externa.
  `1:1` se refiere a esa imagen preparada, no al canvas original si tuvo que reducirse.
  Los delays inferiores a 10 ms se normalizan para evitar bucles de consumo excesivo.
  El canvas animado admite hasta cuatro millones de píxeles; un archivo dañado muestra un
  error con **Reintentar** o apertura externa.
- **Imágenes muy grandes:** **Configuración → Previsualización → Tamaño máximo de imagen**
  define hasta dónde se muestra una imagen. Un límite mayor usa más memoria mientras carga:

  | Opción | Archivo | Resolución | Memoria del lector | Tiempo |
  |---|---|---|---|---|
  | Normal | 20 MB | 16 megapíxeles | 192 MB | 5 s |
  | Alto (por defecto) | 100 MB | 64 megapíxeles | 768 MB | 15 s |
  | Máximo | 300 MB | 256 megapíxeles | 1,5 GB | 30 s |

  Si una imagen supera el límite, el botón **Cargar igual** la abre con el límite máximo, solo ese
  archivo y sin cambiar tu configuración. La memoria se devuelve al terminar de cargar. Una
  animación dañada o que excede sus topes se muestra como imagen fija.
  Pausar no decodifica en segundo plano salvo el único pedido que ya estuviera en curso.
  En una configuración antigua puede faltar la regla `.apng`: agrégala en Previsualización
  como imagen. No se reemplazan tus reglas guardadas; APNG con extensión `.png` usa la regla PNG.
- **Cancelar:** disponible desde el inicio, también mientras espera capacidad o carga
  geometría detrás de una miniatura 3D. El preview no vuelve a arrancar solo tras cancelar
  o fallar: usa **Reintentar** o selecciona otro archivo.
- **Preview oculto:** cambiar su pestaña, maximizar otro panel o minimizar/ocultar Naygo
  cancela el trabajo y libera la vista/escena. Al volver sólo carga la selección vigente.
  Hay hasta dos workers, contando los cancelados que aún no terminan; mientras ambos
  siguen ocupados, la nueva selección espera y también se puede cancelar. Con el límite de imagen
  en Alto o Máximo, una imagen carga sola: espera a que termine el lector anterior.
  En imágenes/SVG/PDF/comprimidos y también texto/código/STL/3MF, Cancelar termina el lector
  auxiliar incluso si una lectura queda bloqueada.
  Cada lector tiene un tope de 192 MiB de memoria comprometida y cinco segundos de ejecución
  (salvo las imágenes con un límite mayor, ver arriba);
  al exceder un límite aparece un aviso, con Reintentar o abrir externamente como alternativas.
  El resaltado, copia parcial y truncado de texto se conservan. Una vez cargada la geometría
  3D, girarla no relee el archivo: su rasterización en memoria sigue siendo cancelable y
  tiene un límite propio. Los modelos que superan los recursos disponibles pueden abrirse
  externamente. Estos límites no representan el consumo total de Naygo.
  El preview PDF muestra texto, nunca renderiza páginas; su extracción se detiene a los
  8.000 caracteres o 500 páginas de contenido y marca el resultado como truncado.
  Los previews ZIP/TAR/TAR.GZ muestran hasta 500 entradas y no extraen archivos. El índice ZIP
  está limitado a 10.000 registros, 6 MiB de directorio central y 8 MiB de lectura; TAR recorre
  hasta 32 MiB, y TAR.GZ hasta 16 MiB comprimidos / 32 MiB expandidos. Se omiten rutas internas
  mayores a 1 KiB o 64 niveles. Si el límite corta el recorrido, se marca parcial o aparece un
  aviso para reintentar/abrir externamente.
  SVG admite imágenes incrustadas, pero no carga imágenes de archivos externos referenciados.
- **Modelos de impresión 3D:** los archivos **STL** (binario o ASCII) y **3MF** muestran
  una vista estática sin requerir GPU. Se aceptan archivos de hasta 300 MB; sobre un millón de
  triángulos la malla se simplifica solo para la vista, sin tocar el archivo, y pueden perderse
  detalles muy finos. En 3MF se intenta
  primero dibujar la geometría, incluidos los proyectos de Bambu Studio y OrcaSlicer con varias
  piezas; si no se puede leer o es demasiado grande (más de 192 MB de geometría sin comprimir o 2
  millones de triángulos), se utiliza la miniatura incrustada cuando existe.
  El panel de propiedades informa dimensiones X/Y/Z, triángulos y, para 3MF, la unidad declarada.
  Cuando la geometría está disponible, arrastrar hacia los lados hace girar el modelo sobre
  su eje vertical y arrastrar hacia arriba o abajo inclina la vista, desde justo arriba hasta
  justo abajo; el modelo siempre queda derecho. La rueda cambia el zoom y restaurar reinicia la cámara. En
  un 3MF que utiliza la miniatura de respaldo, el primer arrastre intenta cargar la geometría
  interactiva; si el archivo no lo permite, la miniatura queda fija. Los botones del encabezado alternan el tono
  uniforme (azul, blanco, cálido), el color del archivo y la presentación (sólido, bordes o malla);
  un 3MF parte con el color del archivo: materiales básicos y grupos de colores del estándar, el
  filamento de cada pieza y los triángulos pintados de Bambu Studio y OrcaSlicer. Lo que no tiene
  un color conocido se ve azul. De un STL no se leen colores, así que esa opción no aparece. La transparencia se aproxima sobre el fondo del preview y
  no muestra capas transparentes. Las texturas y los colores propios de PrusaSlicer aún no se
  interpretan; la miniatura puede representar información visual adicional. Los botones cargan la
  geometría si se estaba mostrando una miniatura. Al seleccionar otro modelo vuelven al valor
  inicial. La ayuda aparece al pasar el mouse por el
  modelo. No es un editor ni un laminador.

---

## 3. Navegar

- **Doble clic** en una carpeta entra; **Enter** entra a la enfocada.
- **Backspace** o **←** suben un nivel.
- **Alt+←** / **Alt+→**: atrás / adelante en el historial (como un navegador).
- **F5**: refresca el panel activo. **«⋯» → Refrescar** de la barra refresca su panel;
  el botón global refresca todos los paneles, ramas abiertas y unidades.
- Tras renombrar uno o varios elementos, cada uno conserva su posición y sus marcas en la
  lista. El teclado sigue en la fila enfocada. **F5** u ordenar por una columna integra los
  nombres nuevos en el orden de la vista.
- **Ícono de «nuevo».** Un archivo que llega a la carpeta (copiado, creado o detectado por el
  vigilante) o que es nuevo desde tu última visita muestra un **punto de acento junto al nombre**;
  la fila no cambia de color. Al pasar el mouse sobre el punto, un tooltip dice cuánto hace que
  llegó («Nuevo · llegó hace 2 min») o «Nuevo o modificado desde tu última visita». El punto dura
  **5 minutos** y se apaga solo, sin consumir CPU mientras tanto.
- **Lo que llega queda seleccionado.** Al pegar, copiar o mover algo a la carpeta, la selección pasa a
  los elementos nuevos. Si reemplazas un archivo que ya existía, la selección no cambia.
- Los elementos nuevos se agregan al final en el orden en que Naygo los detecta. Siguen ahí
  cuando desaparece el resaltado, hasta que actualices u ordenes la lista. Puedes desactivar
  **Archivos nuevos al final del listado** en **Configuración → General**.
- **Tab**: cambia el panel de archivos activo.
- **Tipeo rápido (typeahead):** escribe las primeras letras de un nombre y el foco
  salta a ese ítem. Si haces una pausa (~½ segundo), empieza una búsqueda nueva.
- **Esc**: cancela un listado en curso (útil en discos de red lentos).
- **Abrir un archivo:** Enter o doble clic usa la aplicación predeterminada del escritorio. En Linux,
  Naygo delega la apertura en la integración XDG; no interpreta ni edita el contenido dentro de la app.

En compilaciones Unix, los nombres que contienen bytes no válidos en UTF-8 se muestran con escapes
`\\xNN`; el backslash literal se duplica. La búsqueda por nombre usa esa misma forma visible. Es sólo
una representación: las acciones sobre una fila conservan la ruta nativa original. El texto escapado
no es una sintaxis para pegar en la barra de ruta.

**Botones Atrás / Adelante / Inicio (estilo navegador):** la barra de herramientas
tiene tres botones de navegación que actúan sobre el panel activo:

- **Atrás** (**Alt+←**) y **Adelante** (**Alt+→**) recorren el historial de carpetas
  del panel. Se **atenúan** (se deshabilitan) cuando no hay a dónde ir hacia atrás o
  hacia adelante.
- **Inicio** (ícono de casa, **Alt+Inicio**) lleva a la carpeta de inicio. Esa carpeta
  se define en **Configuración → General → "Carpeta de inicio (Home)"**; si la dejas
  vacía, se usa tu carpeta personal (la de tu perfil de usuario).

**Barra de ruta (breadcrumbs):** cada panel de archivos tiene su barra de ruta en tres zonas. A
la izquierda, **atrás ‹**, su historial **⌄**, **adelante ›**, su historial **⌄** y **subir ↑**.
A la derecha, **«⋯»** (refrescar y editar ruta), **favorito ☆**, **copiar ruta**, **vista
profunda** y **menú de Windows**. Los botones de los extremos están siempre visibles; la ruta
ocupa el ancho que queda al medio. Un ⌄ atenuado indica que todavía no hay historial en esa
dirección.

- *Segmentos.* Cada carpeta es un botón: clic para ir ahí, clic derecho para su menú y tooltip con
  la ruta completa. Un «›» de ancho fijo separa los segmentos. La primera ficha es la raíz, con
  ícono de disco: «D:» para una unidad o «servidor › recurso» para una ruta de red (las rutas
  `\\?\` se muestran sin ese prefijo). La carpeta actual va en negrita.
- *Cuando no cabe.* Se agrupan las carpetas del medio en una ficha **«…»**: al abrirla ves las
  carpetas superiores y puedes saltar a cualquiera. Siempre quedan visibles la raíz, la carpeta
  actual y tantas carpetas finales como quepan; ningún nombre se corta a media letra.
- *Menú de Windows.* El último botón (cuatro cuadros) abre el menú contextual de Windows, el mismo
  de **clic derecho → Más opciones de Windows…**: con 7-Zip, «Abrir con», «Enviar a» y las demás
  entradas que instalan tus programas. Actúa sobre lo marcado en ese panel (uno o varios
  elementos); si no hay nada marcado, sobre la carpeta del panel, como el Explorador (el cursor
  solo, sin marcar, no cuenta). En vista profunda usa la selección completa, y avisa si la
  selección todavía no se puede resolver.
  Windows tarda un poco en armar este menú la primera vez, igual que en el Explorador.
- *Panel angosto.* La ruta cede el ancho: agrupa carpetas en «…» y, al final, deja la raíz y la
  carpeta actual. Con 300 px de ancho o menos se ocultan además los dos **⌄** de historial; el
  historial sigue a mano con un **clic sostenido** o un **clic derecho** sobre ‹ o ›. Bajo unos
  270 px la ruta solo alcanza a mostrar la raíz (la carpeta actual sigue en el título del panel),
  y en un panel de menos de unos 180 px los últimos botones de la derecha quedan recortados.
- *Editar la ruta.* Haz clic en la **zona vacía** a la derecha del último segmento, en
  **«⋯» → Editar ruta**, o presiona **Ctrl+L** / **F4** (atajos predeterminados). Es el
  único editor de ruta: ya no hay campo de ruta en la toolbar. Puedes editar en medio, seleccionar,
  pegar y deshacer sin perder la posición del cursor. **Enter** comprueba la carpeta sin bloquear
  la interfaz: si falla, conserva el texto y muestra el motivo bajo el campo, y si funciona el foco
  vuelve al listado. **Esc** (tecla o botón) descarta el borrador; la **×** interna del campo sólo
  vacía el texto. Las rutas relativas parten desde la carpeta de ese panel; se admiten rutas
  pegadas entre comillas. El autocompletado aparece al pausar la escritura; ↑/↓ y Enter permiten
  elegir sugerencias. Si una carpeta de red no responde, la espera visible vence a los cinco
  segundos.
- *Favorito y copiar, también al editar.* Mientras escribes siguen a la derecha **★** (favorito) y
  el botón de **copiar la ruta**; actúan sobre la carpeta confirmada, no sobre el borrador. Al
  copiar, el ícono muestra un ✓ durante 1,2 s, vuelve a ser el ícono de copiar y un aviso confirma
  que la ruta quedó en el portapapeles.
- El destino de la edición queda fijado al panel donde empezaste: seleccionar otro no lo cambia.
  Si cierras ese panel o navegas su carpeta por otra vía, se cancela la edición pendiente.

La actualización automática depende de notificaciones de Windows/proveedor. Si una ruta
de red no se actualiza o se reconecta, usa refresco manual; no hay sondeo global.

**Unidades de disco:** la tira C:/D:/… de la toolbar navega el panel activo a esa unidad.
Al pasar el mouse por una unidad se ven su etiqueta, tipo, sistema de archivos, capacidad, espacio
usado y espacio libre. El fondo del botón se rellena según el espacio ocupado y pasa a rojo cuando
queda libre menos del 10 %; en ese caso los datos incluyen una franja roja de advertencia. En **Configuración → General** puedes apagar el relleno y elegir el
porcentaje del aviso, o que nunca avise. Los discos ópticos no se rellenan: siempre están llenos.
Si no caben todas, las que sobran quedan en un botón **«+N»**: ábrelo para ver su ocupación, entrar en
ellas o expulsar las extraíbles. Un punto rojo en ese botón avisa que alguna tiene poco espacio.

**Barra adaptable:** al reducir el ancho, la barra se pliega de a poco, siempre en una sola fila:

1. Los botones con texto quedan solo con su ícono. Tu preferencia no cambia: el texto vuelve al
   agrandar la ventana.
2. Las unidades pasan de a una a **«+N»**, hasta dejar cuatro a la vista.
3. Las acciones de paneles, nueva carpeta y terminal pasan a **«⋯»** (Más opciones), y las unidades
   siguen reduciéndose hasta quedar en un solo botón con el total.
4. **Disposiciones** y **Espacios** también pasan a **«⋯»**.

Navegación, búsqueda, visibilidad, recientes, favoritos, refrescar y Configuración nunca se esconden.
**Espacios** abre el selector de perfiles de trabajo y mantiene sus recientes; **Disposiciones**
contiene las plantillas de paneles.

**Historial de carpetas:** el ícono de reloj en la barra de herramientas despliega un
menú con las carpetas visitadas recientemente; al elegir una, el panel activo navega a
ella. En **Configuración → Avanzado** puedes ajustar cuántas carpetas recordar (1–1000,
por defecto 200).

**Vista profunda (recursiva):** el botón de la barra del panel (tres líneas
escalonadas) activa un modo que muestra, en una sola lista, todo el contenido de la
carpeta actual y de sus subcarpetas, a cualquier profundidad. Cada fila se sangra
según su nivel para ver de dónde viene. Los resultados aparecen mientras se recorre el
árbol (streaming) y puedes cancelar volviendo a pulsar el botón. La visibilidad de ocultos y
archivos de sistema se aplica a la lista. El doble clic en una carpeta
sale de la vista profunda y navega a ella; en un archivo, lo abre.

El encabezado ordena las entradas dentro de cada carpeta y mantiene las ramas juntas.
El orden de la vista profunda se elige por separado del listado normal. Los filtros de
columna se comparten entre ambos modos y también se aplican al exportar.

Puedes seleccionar con clic, Ctrl+clic, Shift+clic, rectángulo o teclado, y usar Ctrl+A para
marcar las filas visibles. Se puede copiar, cortar, borrar, duplicar, transferir a otra carpeta
o panel y agregar a la Bandeja temporal. El clic derecho conserva el lote si pulsas sobre una
fila marcada; «Más opciones de Windows…» exige que todos los elementos compartan padre Shell.
Si una marca queda oculta o el lote contiene una carpeta junto a un descendiente, la acción se
rechaza completa: vuelve a seleccionar los elementos que necesitas. Durante un relistado se
espera a que las rutas seleccionadas reaparezcan; un recorrido incompleto no habilita un subconjunto.
Al crear una carpeta, Enter espera su creación y el nuevo listado; si eliges otra fila durante
ese proceso, se respeta tu elección.

La compresión propia crea el ZIP en la carpeta raíz del panel. Si eliges elementos de carpetas
distintas, conserva dentro del ZIP sus rutas relativas a esa raíz; si comparten carpeta, conserva
el formato habitual con sus nombres. En la selección entre carpetas se rechazan enlaces simbólicos
y errores al recorrer una carpeta, para no crear un ZIP incompleto. «Extraer aquí» usa
la carpeta que contiene el ZIP. El arrastre puede comenzar desde filas profundas. Un arrastre
interno de Naygo puede soltarse sobre una carpeta profunda, con confirmación; si la fila cambia
antes de soltar, se rechaza para evitar elegir otra carpeta. También puedes soltar un arrastre
externo sobre una carpeta profunda: si no se puede identificar con seguridad la fila bajo el
puntero, se rechaza el destino. Si cambias de carpeta durante la preparación, Naygo pide elegir
destino nuevamente aunque hayas vuelto a la carpeta inicial. El renombrado en lote admite elementos de distintas
carpetas cuando el recorrido profundo terminó sin errores; comprueba nombres ocupados en cada
directorio. La transformación de texto admite selecciones de distintas carpetas. La exportación
de listado a CSV o al portapapeles usa la selección o, si está vacía, todas las filas visibles;
en vista profunda requiere que el recorrido termine sin errores. En ambas vistas la captura y
generación son cancelables; si el listado cambia antes de terminar la captura, vuelve a intentarlo. Al
exportar a archivo, cancelar antes de terminar conserva el destino anterior.

Puedes enfocar con clic, flechas, Inicio, Fin o avance de página, abrir con Enter o doble clic,
y renombrar con F2. Las flechas conservan el foco y la selección por ruta aunque el recorrido
cambie el orden de las filas. Las actualizaciones conservan la identidad de los elementos mientras
el recorrido crece y los contadores del pie siguen la selección visible. Tras renombrar, la vista
conserva las filas y verifica el resultado en segundo plano. Los cambios pequeños de selección conservan las filas
existentes cuando el contenido de la vista no ha cambiado.
Si al encadenar con flechas el siguiente elemento está dentro de la carpeta recién renombrada,
el editor se cierra para evitar editar una ruta anterior; espera a que reaparezca y usa F2.

**Menú de historial en Atrás / Adelante:** junto a los botones **Atrás** y **Adelante**
de la barra de herramientas hay un pequeño triángulo **▾**. Al pulsarlo se despliega la
lista de carpetas visitadas en esa dirección (las de "atrás" o las de "adelante" según
el botón), de modo que puedes saltar directo a cualquiera sin pulsar el botón varias
veces. El **▾** se atenúa cuando no hay historial en esa dirección.

**Paleta de comandos (Ctrl+P):** un buscador rápido que aparece centrado en la parte
superior, por encima del resto de la interfaz. Lo abres con **Ctrl+P** (atajo
configurable en *Configuración → Atajos*). Escribes y la lista se filtra con
**coincidencia aproximada** (*fuzzy*): las letras que tecleas aparecen en ese orden
aunque no estén seguidas, y se resaltan las que coinciden. La paleta busca en:

- **Acciones** (Copiar, Renombrar, Calcular tamaño, Refrescar, etc.), mostrando su
  atajo asociado.
- **Archivos de la carpeta actual** del panel activo: escribe el nombre y saltas a él.
- **Carpetas recientes** y **favoritos**.
- **Temas**.

Navegas con las flechas **↑ / ↓**, **Enter** ejecuta el elemento seleccionado y **Esc**
cierra. La paleta **no** busca archivos recorriendo subcarpetas del disco; para eso
está **F3** (búsqueda recursiva).

**Buscar archivos (F3):** abre el panel de búsqueda tomando la carpeta del último panel de
archivos activo como raíz. La ruta es editable. Puedes buscar una parte del nombre o activar
comodines Windows (`*` y `?`), distinguir mayúsculas, limitarte a la carpeta raíz o incluir
subcarpetas. El campo opcional **Texto dentro del archivo** combina ambas condiciones, por
ejemplo `*cosa*.txt` y `AQUÍ`. Los resultados llegan en vivo, muestran la ruta relativa y
permiten abrir el elemento o navegar a su carpeta contenedora. Para mantener la aplicación
ágil, el contenido se revisa solo en archivos UTF-8 de texto de hasta 16 MiB; binarios y
archivos mayores se omiten de esa condición.

**Mostrar u ocultar archivos (menú del ojo):** el botón con un **ojo** en la barra de
herramientas despliega tres interruptores:

- **Mostrar archivos ocultos** (los marcados con el atributo *oculto* de Windows).
- **Mostrar archivos de sistema** (atributo *de sistema*).
- **Ocultar los que empiezan con punto** (`.algo`, al estilo de Linux).

Cada interruptor es **global** (vale para todos los paneles y el árbol), se aplica **al
instante** y se recuerda entre sesiones. Por defecto Naygo **muestra todo**; usa el menú
para esconder lo que no quieras ver.

**Favoritos con grupos:** el botón con una **estrella** en la barra de herramientas
despliega tus favoritos como un árbol para saltar rápido a cualquiera (clic en un favorito
navega el panel activo; a su derecha aparece la ruta abreviada en texto atenuado y los grupos
se expanden y contraen). Para **organizarlos** usa el
**panel de Favoritos** (agrégalo desde *Panel ▾*): con **clic derecho** sobre una fila
puedes crear un **Nuevo grupo**, **Renombrar** un grupo, **Eliminar**, o **Mover a…** otro
grupo (o a la raíz). La estrella **★** de la barra de ruta sigue anclando la carpeta actual
a la raíz de favoritos; luego la reorganizas en grupos desde el panel. Al crear o renombrar
un grupo, o cambiar el alias de un favorito, puedes escribir inmediatamente y confirmar con Enter.

---

## 4. Seleccionar

- **Clic** selecciona uno; **clic+arrastre** sobre filas no seleccionadas hace
  selección por rectángulo.
- **Ctrl+A**: seleccionar todo.
- **Espacio**: marcar/desmarcar el ítem enfocado.
- **Shift+↑/↓**, **Shift+Inicio/Fin**, **Shift+RePág/AvPág**: extender la selección.
- **Ctrl+↑/↓**: mover el foco sin tocar la selección; **Ctrl+Espacio**: marcar el
  enfocado dejando el resto.

---

## 5. Operaciones de archivo

El botón «Cancelar todo» del panel Operaciones vuelve a recibir el teclado al cerrar su
confirmación si el panel sigue activo. Si cambiaste de panel, se respeta el nuevo foco.
En el historial de Operaciones, Tab permite llegar a «Ver archivos» y Enter o espacio abre el
detalle; al cerrarlo, el foco vuelve al enlace si sigue siendo la misma operación.

| Atajo | Acción |
|-------|--------|
| **Ctrl+C / Ctrl+X / Ctrl+V** | Copiar / cortar / pegar |
| **Ctrl+Shift+V** | Elegir entre los últimos 10 conjuntos copiados/cortados en Naygo |
| **Ctrl+D** | Duplicar en la misma carpeta (` - copia`, ` - copia (2)`, …) |
| **Supr** | Enviar a la papelera |
| **Shift+Supr** | Eliminar permanente |
| **F2** | Renombrar (en línea) |
| **Shift+F2** | Renombrar por lotes (ventana) |
| **F6** | Mover la selección al otro panel |
| **Ctrl+N / Ctrl+Shift+N** | Nueva carpeta / nuevo archivo |
| **Ctrl+Z** | Deshacer la última operación |

Si un diálogo interrumpe la Bandeja temporal, al cerrarlo se recupera el foco de su lista o del
botón de acciones que lo tenía, siempre que la Bandeja siga siendo el panel activo.

Toda operación larga es **cancelable** y queda en el **Historial de acciones** con
opción de deshacer. Pegar un **texto** o una **imagen** del portapapeles crea un
archivo (formato y nombre configurables en *Configuración → Pegado*).
El panel de Operaciones abierto automáticamente recupera su ubicación anterior cuando la
disposición no cambió y se oculta al terminar sin errores ni elementos omitidos. Puedes desactivar
este cierre en **Configuración → Operaciones**; los paneles abiertos manualmente y los resultados
que necesitan revisión permanecen visibles.
Renombrar nunca reemplaza otro archivo: si un proceso externo crea el nuevo nombre mientras
Naygo ejecuta la operación, el renombre falla y conserva ambos archivos.
Si aparece un diálogo mientras editas un nombre con F2, el borrador permanece pendiente y el
editor activo recupera el teclado al cerrar el diálogo. Enter o un clic fuera confirman; Escape cancela.
Si el panel donde está el editor se cierra con una edición aún pendiente, esa edición se cancela.
Si un diálogo deja activo otro panel, puedes navegar en él; al pedir F2 vuelves al renombrado
pendiente para confirmarlo o cancelarlo antes de empezar otro.
F2 dentro del editor alterna la selección entre nombre, extensión y nombre completo sin borrar lo
que escribiste. Si el panel navega a otra carpeta, la edición pendiente se cancela; refrescar la
misma carpeta no la cancela.
Si cambia el orden de la lista durante F2, el editor sigue al archivo original. Mientras un
refresco parcial aún no muestra ese archivo, el panel conserva temporalmente las filas anteriores;
al terminar la edición se actualizan. Si encadenas con flechas justo cuando falta el archivo en el
listado, se intenta confirmar la edición y no se inicia otra hasta que elijas una fila.
Si un borrado por lote no puede enviar todos los orígenes a la Papelera, el historial conserva el
deshacer de los que sí se reciclaron e identifica por separado los que fallaron.
Si una operación falla antes de producir su resumen, el historial muestra el error en sus detalles;
no se ofrece un reintento automático cuando no se conoce el estado parcial.
Al arrastrar desde otra aplicación, Naygo confirma con ella la recepción sin pedirle que borre el
origen; si eliges mover, Naygo realiza el movimiento tras tu confirmación. Una fuente que solo
permita mover no puede entregar sus elementos a Naygo; una que solo permita copiar se copia.
En un arrastre externo se confirma la ruta completa del panel donde se soltó; si el panel
cambió durante la preparación se pide elegir explícitamente uno abierto;
para apuntar a una subcarpeta, navega primero a ella. Puede solicitarse cancelar la preparación,
pero una llamada COM en curso termina antes de que se aplique la cancelación.
Durante el arrastre, un borde de acento señala el panel de archivos o la bandeja bajo el cursor;
este resaltado es visual y no cambia el foco del teclado.
El enlace de detalle distingue archivos y carpetas cuando el plan conoce su tipo; en otros casos
indica «elementos» sin asumir que todos sean archivos.
Los resúmenes grandes no construyen listas completas de nombres que no se muestran.
Naygo solo registra como recuperable un elemento cuya identidad en la Papelera pudo confirmar.
En la vista **Papelera de reciclaje**, Windows muestra el nombre del elemento. Si abres la
carpeta interna `$Recycle.Bin`, puedes ver nombres de almacenamiento como `$R…`. Al restaurar
desde el historial de Naygo, el destino usa el nombre y la ruta originales. Si otro elemento
aparece en esa ruta mientras se restaura, no se reemplaza: el restaurado queda con otro nombre y
el aviso indica dónde.
Si el origen desapareció pero esa identidad no se pudo confirmar, el historial lo indica: revisa
la Papelera antes de actuar. Windows puede pedir confirmación si solo ofrece borrado permanente.
Antes de reciclar, Naygo consulta el nombre largo para poder restaurarlo; si Windows no permite
obtenerlo, la operación se detiene y muestra el error.
Al deshacer, la ruta original debe estar libre; cualquier entrada existente, incluso un junction
colgante, se considera ocupada para evitar reemplazarla.

**Qué se puede deshacer.** Deshacer nunca borra archivos de forma permanente: los archivos y las
carpetas con contenido que se quitan van a la Papelera. Las carpetas que quedaron vacías se
eliminan directamente, sin pasar por la Papelera (no hay nada que recuperar en ellas).

| Operación | Al deshacer |
|---|---|
| Copiar, duplicar, Preparar entrega | Lo que la operación creó va a la Papelera. Una carpeta creada entera que sigue intacta va como un solo elemento. Una carpeta que ya existía (fusión) no se toca, ni su contenido. |
| Mover | Cada elemento vuelve a su origen. Las carpetas que el movimiento creó en el destino se quitan solo si quedan vacías. Si elegiste «Renombrar el existente», el archivo apartado vuelve a su nombre. Un enlace movido (junction o symlink) vuelve como enlace, sin tocar lo enlazado. |
| Renombrar (también por lotes) | Cada elemento, archivo o carpeta, vuelve a su nombre anterior. |
| Nueva carpeta, nuevo archivo | El archivo creado va a la Papelera. La carpeta creada se quita solo si sigue vacía, sin pasar por la Papelera; si le metiste algo, se queda. Si la carpeta ya existía, no hay nada que deshacer. |
| Enviar a la Papelera | Se restaura desde la Papelera a su ruta original, si está libre. Eliminar de forma permanente no se puede deshacer. |
| Comprimir | El `.zip` creado va a la Papelera; los originales no se tocan. |
| Extraer | Igual que copiar. Si cancelaste la extracción, lo que alcanzó a extraerse también se puede deshacer. |
| Sincronizar | La copia no se puede deshacer (pudo reemplazar archivos). Los sobrantes enviados a la Papelera se pueden restaurar. |
| Transformar texto | No se puede deshacer. |

- **Lo sobrescrito se queda.** Un archivo que reemplazó a otro no vuelve atrás: el anterior ya no
  existe. La vista previa del deshacer avisa cuántos archivos se dejan así.
- **Lo que cambió después no se toca.** Si modificaste un archivo después de la operación, o otro
  archivo ocupó su lugar, ese elemento no se manda a la Papelera ni se devuelve. Lo demás sí se
  deshace y el elemento queda en el Historial con el motivo.
- **Nunca reemplaza.** Si algo ocupó la ruta a la que un elemento debía volver, ese elemento no se
  mueve: el panel dice que la ruta está ocupada y la entrada queda en el Historial. Lo mismo si en
  lugar del archivo ahora hay una carpeta, o si una carpeta copiada fue reemplazada por un enlace:
  no se toca nada a través de él. Una carpeta que se movió de un solo paso a una subcarpeta de su
  mismo panel no vuelve si apareció otra en su lugar. En los demás casos, si en la ruta original ya
  hay una carpeta con contenido, Naygo avisa cuál es y pregunta antes de mover nada: **Continuar**
  deja los archivos junto a lo que ya hay ahí, sin reemplazar nada, y **Cancelar** deja todo como
  está, con la entrada disponible en el Historial. También pregunta al retomar un deshacer que
  quedó a medias, porque la carpeta ya tiene lo que alcanzó a volver. «Reintentar»
  sobre un paso fallido del deshacer sigue estas mismas reglas.
- **Por pasos.** Deshacer corre en orden: primero devuelve y manda a la Papelera, y al final quita
  las carpetas que quedaron vacías. Si un paso falla o lo cancelas, la entrada queda en el
  Historial con lo que falta y un aviso dice cuántos pasos no se pudieron deshacer. La entrada
  aparece como deshecha solo cuando todo terminó.
- **Ctrl+Z** deshace la operación más reciente y avisa qué deshace. Si esa no se puede deshacer,
  avisa el motivo y no toca ninguna anterior: para una anterior, usa el panel Historial.
- **Comprobando…** El Historial comprueba en segundo plano qué se puede deshacer. Mientras tanto,
  la fila dice «Comprobando…» y su botón queda inactivo. Antes de deshacer se vuelve a comprobar.
  Si la comprobación se interrumpe, la fila lo dice y no se deshace; vuelve a intentarlo. Si una
  unidad (por ejemplo, de red) pasa 20 segundos sin responder, su fila lo dice y el resto del
  Historial se comprueba igual; al recuperar la unidad, vuelve a abrir el Historial.
El historial de `Ctrl+Shift+V` vive solo durante la sesión y guarda rutas de archivos;
no incorpora textos ni imágenes del portapapeles de Windows.

**Exportar listados:** en el menú contextual elige exportar al portapapeles o a CSV, con
separador punto y coma o coma. Si hay selección exporta solo esa selección; si no, exporta la
vista filtrada completa. Usa las columnas visibles en su orden actual, agrega la ruta completa
y los archivos CSV incluyen BOM UTF-8 para abrir correctamente en Excel.

**Clic derecho con selección múltiple:** al hacer clic derecho sobre un elemento seleccionado,
el menú conserva todo el lote. Si haces clic derecho sobre un elemento que no estaba seleccionado,
el menú usa solo ese elemento. **Más opciones de Windows…** entrega el lote al Shell cuando todos
los elementos siguen disponibles y pertenecen a una misma carpeta del Shell; si no, muestra un
aviso en vez de operar sobre una parte. Las opciones visibles dependen de Windows y de las
extensiones instaladas. Naygo reenvía al Shell los mensajes de los submenús para que
**Enviar a**, **Abrir con** y los submenús de extensiones se muestren con sus entradas e íconos
(implementado; pendiente de validación manual). El submenú **Nuevo** de Windows no aparece en
este menú: Naygo tiene el suyo, **Nuevo archivo**, en el menú de la zona vacía (ver más abajo).

**Enlaces (junctions y symlinks):** un junction o symlink a carpeta se lista como carpeta y se
abre con doble clic o Enter; conserva sus propios atributos, así que un enlace oculto de sistema
sigue oculto. Al copiar o mover, Naygo no recorre los enlaces que hay dentro de las carpetas,
para no entrar en bucles ni borrar el contenido al que apuntan:

- Si seleccionas un enlace a carpeta y lo copias, se copia el contenido de la carpeta apuntada
  una vez.
- Si hay enlaces *dentro* de lo que copias, Naygo muestra cuántos son y a dónde apuntan los primeros, y
  pregunta antes de copiar:
  - **Recrear los enlaces** (R): la copia tiene sus propios enlaces. Los que apuntan a algo de adentro
    apuntan a la copia; los demás, al mismo lugar que el original. Los symlinks exigen ser administrador
    o tener el Modo de desarrollador de Windows: el cuadro dice cuántos no se podrán crear. Las junctions
    no piden permisos, pero solo pueden apuntar a discos locales. Un pendrive en FAT32 o exFAT no
    admite ninguno.
  - **Omitir los enlaces** (O): se copia todo lo demás.
  - **Copiar su contenido** (C): en vez de cada enlace queda una copia de lo que hay detrás. Se puede
    elegir cuando termina de calcularse el tamaño total. Los enlaces rotos o que se contienen a sí
    mismos quedan fuera y figuran como fallidos.
- Al mover no se pregunta: el enlace se traslada como enlace. A otra unidad, Naygo lo recrea allá y quita
  el original; si no se puede crear, queda en el origen y figura como fallido.
- Calcular el tamaño de una carpeta no entra en los enlaces anidados; sobre un junction
  seleccionado, mide la carpeta a la que apunta.

**Mismo archivo por otra ruta:** antes de sobrescribir o mover, Naygo comprueba si el origen y el
destino son en realidad el mismo archivo (un hard link, otra combinación de mayúsculas o una ruta
`\\?\`). En ese caso omite el paso y el original queda intacto.

**Copias fieles:** en Windows la copia conserva fechas, atributos (oculto, sistema, solo lectura)
y flujos alternativos como la marca de descarga `Zone.Identifier`. Al mover a otro volumen, la
copia se escribe en disco antes de borrar el origen; si algo falla, el origen se conserva.

**OneDrive y archivos solo en línea:** los archivos que OneDrive guarda solo en la nube no se
tratan como enlaces. Para no descargarlos, la búsqueda por contenido los cuenta como omitidos y
un punto de comparación los marca como cobertura incompleta.

**Rutas largas:** copiar y mover funcionan con rutas de más de 260 caracteres, aunque la opción
de rutas largas de Windows esté apagada.

**Carpetas que no se pueden leer:** si una subcarpeta no se puede leer (por ejemplo, por permisos)
durante una copia o un movimiento, el resto continúa y el detalle de la operación la muestra como
«No se pudo leer la carpeta: …». Al mover, esa subcarpeta y las carpetas que la contienen se
quedan en el origen, con todo su contenido (salvo que la carpeta entera se mueva con un solo
renombrado dentro del mismo volumen: entonces viaja completa, sin borrar nada). Si no se puede leer la carpeta que seleccionaste, la
operación no empieza. Si reemplazas una carpeta existente y la nueva tiene una subcarpeta
ilegible, no se reemplaza nada. La vista profunda también avisa cuando su recorrido queda
incompleto.

**Unidades de red:** una unidad de red o un recurso compartido que no responde no deja esperando
a los listados de los discos locales; sus carpetas esperan turno aparte. Abrir un archivo de tus
discos tampoco espera a la red. Si algo de la red no responde en 10 segundos, lo que pediste después no
se abre y Naygo lo avisa.

**Abrir terminal aquí:** clic derecho → *Abrir PowerShell / CMD / Windows Terminal
aquí* (abre en la carpeta seleccionada o, si no hay, la del panel). Desde la
**barra de herramientas**, el botón **Terminal** abre el mismo combo
(PowerShell / CMD y, si están instalados, Windows Terminal y WSL) en la carpeta
del panel con foco.
La solicitud conserva la carpeta elegida aunque cambies de panel, y se procesa en segundo plano.
Si la carpeta no está disponible se informa el error. Solo se admite una solicitud de terminal o
Explorador a la vez: si una está esperando al sistema, vuelve a intentar cuando termine.

**Menú de carpeta (zona vacía):** clic derecho en el **espacio vacío** de un panel
(donde no hay archivos) abre un menú de la *carpeta*: *Abrir en Explorador de
Windows*, *Nueva carpeta…*, *Nuevo archivo*, *Pegar* y las terminales. Un clic en esa zona también
le da el **foco** al panel, así las acciones de la toolbar usan su carpeta.
Los submenús **Abrir** y **Nuevo archivo** aparecen al pasar el puntero por esa opción; se abren
hacia la izquierda si están cerca del borde derecho. Al cerrar una confirmación de operación o un aviso, el panel activo
recupera el teclado cuando no hay otro de esos diálogos abierto.
La paleta y los diálogos de destinos, consultas, espacios, recetas, comparaciones, entregas y
reintentos también devuelven el teclado al panel activo al cerrarse. El detalle de una operación
se puede cerrar con Escape y recupera el foco tras cerrar un reintento superpuesto.
Si estabas editando una ruta en el panel o en la barra superior, al cerrar el diálogo vuelve el
foco al editor y se conserva lo escrito y la posición del cursor.

**Nuevo archivo:** el submenú *Nuevo archivo* del menú de carpeta ofrece *Archivo vacío…* (lo mismo
que `Ctrl+Shift+N`) y los tipos que tus programas registran en Windows: documento de texto, Word,
Excel, carpeta comprimida y otros. Al elegir uno, Naygo pide el nombre con la extensión ya puesta y
crea el archivo con la plantilla de ese programa.

- Si borras la extensión, Naygo la repone; si escribes otra, usa la tuya.
- Nunca reemplaza un archivo: si el nombre ya existe en la carpeta, el cuadro lo avisa y no deja
  aceptar. El nombre propuesto evita los que ya se ven en la carpeta.
- El archivo creado queda seleccionado. Deshacer (`Ctrl+Z`) lo manda a la Papelera, salvo que lo hayas
  modificado.
- Un programa recién instalado aparece al volver a abrir el menú, a más tardar un minuto después.
- No aparecen los tipos que abren un asistente o un programa para crearse, como *Acceso directo* o
  *Contacto*. Los tipos sin traducción propia muestran el nombre que les da Windows.

**Nueva(s) carpeta(s):** el botón **Carpeta** de la toolbar (o *Nueva carpeta…* del
menú de carpeta) abre un cuadro donde puedes crear **varias a la vez**: una carpeta
por línea, y usando `\` se anidan (p. ej. `proyecto\src\bin` crea las tres). Las
líneas inválidas se avisan y se omiten; las válidas se crean.
`Enter` agrega otra línea y dos `Enter` seguidos confirman la creación; `Ctrl+Enter` confirma de
inmediato. Al volver al panel, un clic o doble clic usa los modificadores de ese gesto, para que
Ctrl no quede activo por haber cerrado el cuadro.

En el árbol de carpetas, el atajo configurado para **Nueva carpeta** (por defecto `Ctrl+N`)
usa la carpeta señalada por el cursor del árbol. También puedes abrir el menú contextual de una
carpeta del árbol y elegir *Nueva carpeta…*. Al cerrar el cuadro, el foco vuelve al panel activo;
tras completarse la creación, la carpeta creada se selecciona si el panel aún muestra su destino.
Mientras la creación y su refresco están pendientes, Enter no abre automáticamente la fila que
estaba enfocada antes y no queda en cola: presiónalo de nuevo al terminar. Puedes seleccionar
deliberadamente otra fila con mouse, flechas o tipeo. Esa elección se conserva cuando llega el
resultado de la creación y ante sus avisos de actualización tardíos. Si Enter se bloquea durante
la espera, Naygo muestra un aviso breve.
Al abrir el cuadro desde el panel de archivos, Naygo no espera una comprobación de disco; si el
destino dejó de existir o no es una carpeta, el resultado de la operación informa el error.
Al crear desde el menú del árbol o breadcrumb se conserva la carpeta elegida, incluso si deja de
estar disponible; Naygo no reemplaza ese destino por la carpeta de otro panel.

**Panel de Operaciones:** muestra las copias y movimientos en curso. Aparece solo al
iniciar una operación (también se puede agregar a mano desde el menú **Panel ▾**). Arriba resume
cuántas hay («1 calculando… · 3 en curso · 2 en espera») y se adapta al espacio que tenga:

- **En curso:** la fila **se llena de color a medida que avanza** y el **porcentaje** va en grande; los
  dos se ven a cualquier tamaño del panel. Con una sola operación la cifra crece con el alto; con
  varias, cada una ocupa su fila. Los botones de ícono (con tooltip) son **Pausar/Reanudar**,
  **Saltar** y **Cancelar**. Según el espacio se agregan el tamaño copiado, la velocidad y lo que falta;
  después **«Archivo N de M»** con la carpeta donde está trabajando, la velocidad máxima y el tiempo
  transcurrido. Si está pausada, espera una decisión o verifica la copia, lo dice ahí mismo.
  Al copiar o mover varios archivos, **Saltar** deja el archivo en curso y sigue con el siguiente: no
  queda una copia a medias, el archivo que iba a reemplazar sigue intacto y, al mover, el saltado se
  queda en su carpeta. No aparece con un solo archivo ni al reemplazar una carpeta completa. Lo saltado
  y lo que falla sale del total, así que el avance llega al final igual; los fallos se ven en el
  historial. Si elegiste «Renombrar el existente» y la copia se cancela, se salta o falla, ese archivo
  recupera su nombre.
- **Calculando…:** antes de copiar una carpeta, Naygo la recorre para saber cuánto pesa, **en segundo
  plano** (la aplicación no se congela), y muestra cuántos archivos y cuánto tamaño lleva, con su
  propio **Cancelar**. Si el sistema impide enumerar una entrada, la operación se detiene antes de
  copiar o mover elementos y señala la carpeta afectada; así no se omiten archivos de forma silenciosa.
- **En espera:** las operaciones que aguardan su turno. Si no caben, desplázate con la rueda.
- **Historial N:** el botón con el reloj muestra u oculta las últimas operaciones terminadas con su
  resultado (cuántos archivos se copiaron, se saltaron o fallaron). El historial aparece solo cuando el
  panel tiene alto de sobra o no hay nada en curso; con poco alto queda detrás del botón, para no
  quitarle espacio a la copia. Si lo abres ahí, la operación se achica pero sigue a la vista, y cada
  registro ocupa una línea. **Solo fallidos** filtra las que tuvieron errores (con poco alto y algo en
  curso, el filtro no se muestra).

Cómo se muestra el progreso (panel, ventana modal o ambos) también depende de
*Configuración → Operaciones → Progreso* (ver §9).
Si aparece un diálogo mientras usas un botón de Operaciones, el botón recupera el teclado al
cerrarlo cuando la misma operación continúa visible y el panel sigue activo.

**Pausar y reanudar:** una copia o movimiento en curso se puede **pausar** con el botón
del panel de Operaciones (se detiene sin perder lo ya copiado) y **reanudar** desde
donde quedó.

**Arrastrar archivos entre paneles:** puedes arrastrar los archivos seleccionados de un
panel a otro. Dentro del **mismo disco** la operación **mueve**; hacia **otro disco**
**copia**. Mantener **Ctrl** mientras arrastras **fuerza copiar**; mantener **Shift**
**fuerza mover**. (Arrastrar archivos **fuera** de Naygo, al Explorador de Windows,
sigue funcionando como antes.) Naygo comprueba los conflictos en segundo plano; si no puede
consultar el destino, cancela la acción y muestra un aviso para que puedas volver a intentarlo.

También puedes soltar sobre una fila de **subcarpeta del mismo panel**, incluso si
arrastraste otra carpeta. Naygo muestra la ruta destino antes de mover o copiar.
Para devolver al lugar original archivos y carpetas movidos a un destino libre del mismo
volumen, usa **Deshacer** en Historial o presiona **Ctrl+Z**.

También puedes arrastrar archivos directamente desde una ventana de **7-Zip**, **WinRAR** u
otra aplicación que entregue contenido virtual. Naygo lo prepara en segundo plano y lo copia
al panel de destino; el contenido temporal se elimina automáticamente al terminar o cancelar.
La copia aparece en **Operaciones**, donde puedes seguir su progreso o cancelarla.

**Comprimir y extraer (.zip):** con uno o más archivos o carpetas seleccionados, el menú
contextual ofrece **«Comprimir en .zip»** (pide el nombre del archivo; si ya existe un
`.zip` con ese nombre, Naygo nunca lo pisa: desambigua agregando «(2)»). Con un `.zip`
seleccionado, el menú ofrece **«Extraer aquí»**. Ambas operaciones corren en **segundo
plano** con progreso y **cancelación** desde el panel de Operaciones (cancelar una
compresión en curso borra el archivo `.zip` parcial). Si al extraer algún archivo choca
con uno existente, se abre el **diálogo de conflicto lado a lado**: compara el archivo existente
con el que viene en el `.zip` (tamaño y fecha guardados en el `.zip`) y ofrece **Saltar**,
**Mantener ambos** (el extraído entra con «(2)») o **Sobrescribir**. Cada archivo se extrae
aparte y solo reemplaza al existente cuando está completo: si cancelas o la extracción falla, el
archivo que ya tenías queda intacto. Si el archivo aparece en el destino mientras se extrae,
Naygo vuelve a preguntar antes de reemplazarlo. Las dos operaciones se pueden **deshacer** de
forma segura: a la papelera va solo lo que la operación creó, nunca algo que ya existía antes.

**Verificar después de copiar:** en *Configuración → Operaciones*, apagado por defecto. Con él
encendido, al terminar de copiar cada archivo (Copiar, Preparar entrega, y Mover entre discos, que
copia y luego borra) Naygo vuelve a leer origen y destino y los compara **byte a byte**, con la misma
cancelación de la operación; la fila de la operación muestra «verificando…». En un Mover entre
discos la verificación ocurre **antes** de borrar el origen: si la copia no coincide, el origen
no se toca. Un archivo que no coincide queda como fallo («La copia no coincide con el original»),
se puede **reintentar**, y el destino se borra solo si lo creó esa operación; si la copia había
reemplazado un archivo existente, ese reemplazo ya se hizo al publicar y el destino queda como
está (con el fallo avisado, con un texto propio: la copia dudosa quedó publicada y el archivo
reemplazado ya no está; con «Renombrar el existente» el anterior queda apartado como «nombre (N)»).
Si cancelas durante la verificación de una copia que reemplazó un archivo, esa copia queda
publicada. Si no se puede releer origen o destino, el fallo dice «No se pudo verificar la copia»
con el motivo. Un origen que cambia mientras se copia, o un antivirus que bloquea la relectura,
pueden dar un falso positivo (el origen siempre queda intacto). En **Preparar entrega**,
si una copia no coincide no se entrega nada; con SHA-256 no se repite la comparación, porque cada
copia ya se comprueba con su hash, y en un ZIP se verifican las copias, no el ZIP ya armado.
Verificar es más lento, porque lee todo dos veces. **Limitación:** Windows puede servir el destino desde su caché de archivos, así que la comparación no garantiza lo que hay
grabado en el disco físico (detecta copias truncadas o corruptas en el camino, no fallos del
medio que aún no se escribió).

**Sincronizar carpetas:** abre el menú contextual sobre el fondo de un panel y elige
**Sincronizar con otro panel**. El diálogo muestra el **origen** (el panel activo) y el
**destino** con sus rutas. Por defecto el destino es el primer otro panel de archivos, pero un
**desplegable** lista los demás paneles abiertos para que elijas cuál; el botón **⇄** invierte
origen y destino. Cada cambio cancela la comparación en curso y la recalcula con las nuevas rutas.
Naygo compara ambos árboles en segundo plano y muestra el plan antes de tocar datos. Puedes elegir
izquierda → derecha, derecha → izquierda o bidireccional y desmarcar acciones individuales.
**Eliminar sobrantes** parte apagado; al activarlo, esas entradas se envían a la papelera, pero
solo después de que la copia del mismo plan termina bien: si la copia falla o la cancelas, no se
borra nada y un aviso dice cuántos elementos quedaron sin enviar.
Los conflictos donde ambos lados cambiaron se muestran, pero no se eligen automáticamente.
No se pueden sincronizar dos carpetas donde una está dentro de la otra. El asistente muestra
hasta 5000 acciones; si el plan tiene más, no se puede aplicar y conviene sincronizar una
subcarpeta más pequeña.

**Bandeja temporal:** agrega el panel **Bandeja** desde **Panel ▾**. En cualquier panel de
archivos, selecciona elementos y usa **Agregar a la bandeja** en el menú contextual. La
bandeja acepta rutas de carpetas distintas, elimina duplicados y permite copiarlas o moverlas
a una carpeta elegida, enviarlas a la papelera, quitarlas o limpiar la lista. Solo guarda las
rutas durante la sesión: no duplica el contenido ni se persiste al cerrar Naygo.

**Transformar texto:** selecciona uno o varios archivos y elige **Transformar texto…** en el
menú contextual. El diagnóstico distingue Windows CRLF, Unix/macOS LF, Mac clásico CR y
mezclas. Como destino puedes conservar o convertir la codificación entre UTF-8, UTF-8 con
BOM y UTF-16 LE/BE, asegurar o quitar el salto final y limpiar espacios al final de cada
línea. El reemplazo es transaccional y cancelable; cancelar no revierte los archivos ya
transformados y esta operación no se puede deshacer con Ctrl+Z. Los binarios, textos inválidos
y archivos mayores a 128 MiB se rechazan para evitar corrupción o picos de memoria.

**Cuando algo ya existe en el destino:**

- **Un archivo** que choca abre el aviso *"Ya existe «…»"* con **Saltar**, **Renombrar**,
  **Renombrar antiguo**, **Sobrescribir** y **Cancelar todo** (este último aborta la operación
  entera). **Renombrar antiguo** conserva el que ya estaba bajo un nombre con sufijo y deja el
  entrante en la ruta original; si otro proceso ocupa ese nombre de respaldo, Naygo conserva los
  tres archivos y reporta el fallo. La casilla
  *"Aplicar a todos los conflictos"* repite tu elección para los demás archivos. Cerrar el
  aviso con **Escape** o un clic afuera **salta** ese archivo y sigue.
- **Una carpeta** que ya existe pregunta una sola vez qué hacer:
  - **Fusionar:** copia dentro de la carpeta existente; si algún archivo choca, pregunta por él.
  - **Reemplazar:** deja la carpeta destino con **solo** el contenido del origen (borra lo que
    había). Es una acción destructiva, por eso el botón está marcado en rojo.
  - **Saltar:** no copia esa carpeta y continúa con el resto.
  - **Cancelar:** aborta toda la operación.

  Con varias carpetas en conflicto, *"Aplicar a todas las carpetas"* repite la decisión.

---

## 6. Columnas (estilo Excel)

El encabezado de la tabla:

- **Clic** en una columna ordena por ella; otro clic invierte (▲/▼).
- **Arrastra el borde derecho** de una columna para cambiar su ancho.
- **Botón ≡** (al final del encabezado): mostrar/ocultar columnas.
- **Clic derecho** en una columna abre su menú: **ordenar** asc/desc, **filtrar…**,
  **quitar filtro**, **mover ←/→**, **ocultar**.

**Filtros por columna:**

- **Nombre**: contiene un texto (con opción de distinguir mayúsculas).
- **Extensión**: marca los tipos a mostrar (con su conteo). Las carpetas se agrupan bajo
  **Carpeta** aunque sus nombres contengan uno o varios puntos; los archivos conservan su extensión
  y los que no tienen muestran «(sin extensión)». Los enlaces y otros elementos no clasificados como
  archivo/carpeta conservan su extensión si la tienen.
- **Tamaño**: rango mínimo/máximo (acepta `2 KB`, `1.5 M`, `3 GB`, o bytes).
- **Fecha** (modificado/creado): rango `AAAA-MM-DD`.

Las columnas con filtro muestran un embudo. Si un filtro deja la vista vacía, aparece
el aviso **"Sin coincidencias"**.

---

## 7. Renombrar por lotes (Shift+F2)

Renombra varios archivos a la vez con una vista previa en vivo.

- **Plantilla** con comodines: `{nombre}`, `{ext}`, `{n}` (contador), `{n:3}`
  (contador con ceros), y de la fecha de modificación: `{año}/{anio}/{year}`,
  `{mes}/{month}`, `{dia}/{day}`, `{hora}/{hour}`, `{min}`, `{seg}/{sec}`.
- **Buscar/Reemplazar** (con regex opcional; grupos `$1`, `$2`…).
- **Mayúsculas**: sin cambio / minúsculas / MAYÚSCULAS / Título.
- **Contador**: valor inicial y paso.
- **Incluir extensión**: si está activo, la plantilla produce el nombre completo.

La tabla **Antes → Después** colorea cada fila: verde = se renombra, atenuado = sin
cambio, rojo = inválido o colisión. **Aplicar** se habilita solo si no hay problemas;
es **una sola operación deshacible**.

En vista profunda, si el lote abarca varias carpetas, la columna «Antes» muestra la carpeta
relativa de cada elemento. El contador sigue el orden del lote y las colisiones se comprueban
en la carpeta de cada destino. Se requiere un recorrido profundo completo y sin errores.

---

## 8. Plantillas de disposición (Layouts)

El botón **Layouts** de la toolbar guarda y aplica disposiciones de paneles:

- **Integradas**: Minimalista, Clásico, Dual-pane, Power-user.
- **Guardar disposición actual…**: guarda tu layout con un nombre.
- Tus plantillas se pueden **borrar** (✕). Todo persiste entre sesiones.

---

## 9. Configuración

Se abre con el botón **Configurar** de la barra. Es una ventana aparte: puedes moverla,
agrandarla y dejarla abierta mientras usas Naygo. Los cambios se aplican al momento.

A la izquierda está el **menú**, con las secciones en tres grupos (Interfaz, Archivos y Sistema) y
**Acerca de** abajo, junto a la versión. En una ventana angosta quedan solo los íconos y su nombre
aparece al pasar el mouse. El **?** junto a una opción explica qué hace.

**Buscar una opción:** escribe en el campo de arriba, o pulsa **Ctrl+F**. Aparecen las opciones que
coinciden por su nombre, su ayuda, su grupo o sus valores, sin distinguir mayúsculas ni tildes; puedes
escribir varias palabras en cualquier orden. Cada resultado dice en qué sección está. Con un clic, o con
las flechas e **Intro**, se abre esa sección con la opción a la vista y destacada; **Tab** pasa a su
control. **Esc** borra la búsqueda. Si la opción depende de otra que está apagada (por ejemplo, la
calidad JPG cuando el formato es PNG), te lleva a la que la muestra.

**Restaurar una sección:** al final de cada sección con valores propios, **Restaurar los valores de…**
vuelve solo esa sección a sus valores de fábrica. **Deshacer** queda disponible hasta que cambies otra
opción, pases a otra sección o cierres la ventana. No cambia el idioma, «Iniciar con Windows» (ni si
parte minimizado) ni el atajo global, y conserva lo que creaste: temas, íconos por objeto, reglas de
vista previa y la tabla guardada. Con el editor de temas abierto no aparece, para no perder lo que
estás editando.

Todo se puede usar con el teclado: **Tab** pasa al siguiente control, **Espacio** o **Intro** lo
activa, y las flechas cambian el valor de las listas.

- **General**
  - *Paneles:* fila «..», tamaño sin subcarpetas, archivos nuevos al final, **carpeta de inicio**
    (destino del botón Inicio y de **Alt+Inicio**; vacía = tu carpeta personal) y tabla
    predeterminada para los paneles nuevos.
  - *Barra y discos:* solo íconos, posición de la barra, uso de los discos y aviso de poco espacio.
  - *Ventana e inicio:* título de la ventana, iniciar con Windows, iniciar minimizado (requiere
    «iniciar con Windows» y el ícono de bandeja), **ícono en la bandeja** y **cerrar a la bandeja**.
  - *Idioma:* **diez idiomas** de fábrica, cada uno con su nombre nativo.
- **Apariencia**
  - Arriba, una **muestra** con un panel y una vista previa: cambia al elegir tema, fuente, densidad
    o formato.
  - *Tema:* **quince temas de fábrica**, primero los oscuros; después, los tuyos. El activo lleva
    borde y una marca. **Personalizar** abre el editor (ver abajo). Tus temas pueden aparecer unos
    instantes después de abrir la ventana, mientras Naygo termina de buscarlos.
  - *Fuentes:* interfaz, listados (heredan la de la interfaz) y vista previa (Consolas). Elige una de
    la lista o **Escribir otra…** para poner el nombre de cualquier fuente instalada. Naygo no
    descarga fuentes; si no existe, usa otra disponible.
  - *Listado:* densidad de las filas y formatos de fecha y tamaño.
- **Íconos**
  - Diez **sets**: Lucide, Fluent, Tabler, Material, Flat Color, Mono, Outline, Tiles, Vivid y
    Pastel. **Importar** y **Exportar** usan packs `.naygoset`.
  - En Windows, **Usar íconos del sistema para archivos** muestra el ícono asociado a cada extensión.
    Viene apagado. Las asociaciones se consultan en segundo plano y se recuerdan hasta 512 tipos; si
    Windows no entrega un ícono, se usa el de Naygo.
  - *Íconos por objeto:* cambia uno solo por el de otro set o por un **PNG propio**. El filtro
    encuentra el objeto por su nombre.
- **Previsualización**
  - *Rendimiento:* modo económico, lectura máxima de texto, tamaño máximo de imagen y **Resaltar
    código automáticamente** (la presentación seleccionable actual prioriza la copia parcial; ver §2).
  - *Por extensión:* si se previsualiza y cómo se muestra cada tipo. Estas reglas tienen prioridad
    sobre el resaltado automático.
- **Operaciones**
  - *Copiar y mover:* en cola o en paralelo, y verificar después de copiar.
  - *Confirmaciones:* al enviar a la Papelera, al soltar entre paneles y al soltar desde otros
    programas.
  - *Progreso:* dónde se muestra (panel, ventana o siempre visible), resumen al terminar, ocultar el
    panel al terminar y animaciones.
- **Pegado:** confirmar el nombre; nombre y extensión del texto pegado; nombre, **formato (PNG/JPG)**
  y **calidad JPG** (1 a 100) de la imagen pegada.
- **Atajos:** el **atajo global** para traer Naygo desde cualquier programa (ver §1) y los de dentro
  de Naygo, con filtro. Cada uno se puede cambiar o restablecer, y hay aviso de conflictos.
- **Importar / Exportar:** idioma, temas, íconos y configuración, **por separado**, cada uno con su
  extensión (`.naygolang`, `.naygotheme`, `.naygoset`, `.naygoconf`). Al importar ajustes creados en
  otro sistema, Naygo conserva los atajos y las rutas compatibles; en Linux omite las rutas de inicio
  o recientes que no sean absolutas POSIX, el autoinicio y el atajo global si venían activados, y
  muestra cuáles omitió. El pack no guarda preferencias de terminal.
- **Avanzado:** modo de bajo consumo, historial de carpetas (cuántas recordar, de 1 a 1000, y cuántas
  frecuentes, de 1 a 50), **pie de panel** (ver abajo), la carpeta donde Naygo guarda sus datos y
  **Restablecer todo**, que pide un segundo clic.
- **Acerca de:** versión, autoría, licencia, novedades y enlace al repositorio (y una pequeña
  sorpresa).

**Menú del ícono junto al reloj:** clic derecho ofrece Abrir, Nuevo panel, Configuración, Centrar
ventana, **Acerca de Naygo** con la versión instalada, y Salir.

**Pie de panel (en Avanzado):** controla la barra de información al pie de cada panel
(ver §2):

- Un **interruptor** para mostrarlo u ocultarlo.
- Un **combo de plantilla** con formatos predefinidos: *Compacta*, *Completa*,
  *Solo disco*, *Solo selección* y **"Personalizada…"**.
- Si eliges **"Personalizada…"**, aparece un campo para escribir tu plantilla con
  *tokens*, la lista de tokens disponibles y una **vista previa en vivo**. Tokens:
  `{sel}` (seleccionados), `{total}` (total visible), `{marked}` (bytes marcados),
  `{free}` (espacio libre), `{disk_total}` (capacidad del disco), `{pct}` (% usado),
  `{items}` (elementos), `{files}` (archivos), `{dirs}` (carpetas).
- La plantilla es **global**: vale para todos los paneles, pero cada panel rellena los
  tokens con **sus propios** datos.

**Editor de temas (en Apariencia):** crea un tema a tu medida sin tocar los de fábrica.

- **Personalizar**, junto al título *Tema*, crea una copia editable del tema activo; el de fábrica
  queda intacto. Si el tema activo es tuyo, ahí mismo aparecen **Editar** y **Eliminar**. Eliminar
  pide un segundo clic, porque borra el archivo del tema.
- El editor se abre bajo las miniaturas, con los colores por grupos: superficies, filas, texto,
  interacción y alertas. Al tocar uno se abre un **selector**: una grilla de presets, una fila de
  colores estándar y **«Más colores…»** para ajustar el valor exacto con tres barras **R/G/B**
  (0–255) y ver el **hex**.
- **Énfasis de íconos y texto** es un color aparte. Los temas antiguos que no lo incluyen usan su
  color de resaltado anterior.
- El cambio se **aplica a toda la aplicación en vivo** mientras editas, así ves el
  resultado real. **Guardar** conserva el tema (queda activo y disponible en la galería),
  **Cancelar** revierte al tema que tenías, y **Restaurar de fábrica** vuelve los colores
  a los del tema original del que partiste.

---

## 10. Atajos de teclado (resumen)

Todos son configurables en *Configuración → Atajos*. Por defecto:

Los controles de pestañas, los botones de la barra principal y de unidades, las filas de archivos y
las acciones del Inspector exponen nombres y acciones para lectores de pantalla. Las filas anuncian
nombre, tipo y selección; su acción predeterminada abre el archivo o entra a la carpeta. Cada unidad
anuncia su ruta de destino; los campos anuncian su función sin leer automáticamente el texto que
contienen. La comprobación con Narrador de la distribución actual sigue pendiente.

| Tecla | Acción |
|-------|--------|
| ↑ / ↓ | Mover foco |
| Enter | Abrir / entrar |
| Backspace, ← | Subir un nivel |
| Alt+← / Alt+→ | Atrás / adelante |
| Alt+Inicio | Ir a la carpeta de inicio |
| Tab | Cambiar panel activo |
| Ctrl+P | Abrir la paleta de comandos |
| F1 | Ayuda |
| F2 / Shift+F2 | Renombrar / renombrar por lotes |
| F3 / Ctrl+F | Buscar archivos |
| F5 | Refrescar |
| F6 | Mover al otro panel |
| Esc | Cancelar listado |
| Ctrl+C / X / V | Copiar / cortar / pegar |
| Ctrl+Shift+V | Historial interno del portapapeles |
| Ctrl+D | Duplicar la selección en su misma carpeta |
| Supr / Shift+Supr | Papelera / eliminar permanente |
| Ctrl+N / Ctrl+Shift+N | Nueva carpeta / archivo |
| Ctrl+A | Seleccionar todo |
| Espacio / Ctrl+Espacio | Marcar / marcar dejando el resto |
| Ctrl+L, F4 | Editar la ruta |
| Ctrl+Z | Deshacer |
| Ctrl+Shift+W | Reabrir la última pestaña cerrada |
| Ctrl+1..9 | Ir al favorito N |
| Ctrl+Alt+Z (global) | Mostrar Naygo y traerlo al frente desde cualquier aplicación (se configura en Avanzado, no en Atajos) |

---

## 11. Personalización avanzada (packs)

Naygo guarda su configuración junto al ejecutable (modo portable). Puedes agregar:

- **Idiomas**: suelta un `.json` de traducción en la carpeta `lang/`; aparece en el
  selector. **Diez idiomas** vienen de fábrica (es, en, pt, fr, de, it, zh, ja, ko, hi).
  Guía paso a paso: [`AGREGAR-IDIOMA.md`](AGREGAR-IDIOMA.md).

**Lanzar desde un acceso directo o terminal:** `naygo.exe "D:\carpeta"` abre Naygo en esa
carpeta; además acepta `--theme <id>` y `--layout <nombre>` (solo para esa sesión) y
`--help`/`--version`. Detalle en el README.
- **Temas**: *color sets* intercambiables en caliente.
- **Sets de íconos**: empaquetados o propios.

Cada tópico se importa y exporta **por separado** desde *Configuración →
Importar/Exportar*, con su propia extensión: idioma (`.naygolang`), temas
(`.naygotheme`), íconos (`.naygoset`) y configuración (`.naygoconf`).

---

© 2026 **Nicolás Groth / ISGroth** — Licencia MIT.
