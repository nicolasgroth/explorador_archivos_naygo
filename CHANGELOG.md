# Changelog

Todas las novedades de Naygo se documentan en este archivo.

El formato se basa en [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/)
y el proyecto sigue [Versionado Semántico](https://semver.org/lang/es/).

## [Sin publicar]

### Configuración
- **El buscador lleva hasta la opción**: muestra cada opción que coincide y en qué sección está. Al
  elegirla abre esa sección, baja hasta la opción y la destaca. Busca también en las ayudas y en los
  valores: «Dracula» encuentra el tema. Se abre con **Ctrl+F** y se recorre con las flechas, Intro y Esc.
- **Restaurar una sección**: al pie de cada una puedes volver solo esa a sus valores de fábrica, y
  **deshacerlo** si te arrepientes. No cambia el idioma, el inicio con Windows ni el atajo global, y
  conserva tus temas, íconos por objeto, reglas de vista previa y la tabla guardada.

## [0.5.18] - 2027-01-01

### Seguridad
- **Un PDF dañado a propósito ya no cierra Naygo.** Bastaba abrir la carpeta donde estaba.
- Los datos de PDF y Office que muestra Propiedades se leen en un proceso aparte, con tope de memoria y de
  tiempo: un archivo hostil deja el panel sin esos datos y Naygo sigue. Un PDF de cientos de MB puede quedar
  sin número de páginas ni autor.
- Naygo ya no abre cada archivo que recorres si Propiedades está cerrado.
- Se actualizaron las librerías que leen PDF, Office y configuraciones, por fallas conocidas.

### Operaciones
- **Si un archivo está en uso, Naygo dice qué programa lo tiene**: cuando borrar, mover, renombrar o
  copiar encima falla por eso, la fila del historial y «Elementos de la operación» muestran, por
  ejemplo, «En uso por Microsoft Word. Ciérralo y vuelve a intentarlo.» en vez del código de Windows.
  Con una carpeta, nombra a quien tiene abierto algo de adentro. Solo informa: no cierra programas ni
  consulta en unidades de red.
- Al borrar sin confirmación o sincronizar, la operación ahora se llama «Eliminar»; mostraba
  «ops.file_kind_delete».

### Teclado
- **Ctrl+Tab recorre todos los paneles**: al llegar a Propiedades, Historial o Recientes se quedaba ahí.

## [0.5.17] - 2027-01-01

### Configuración
- **Ventana de Configuración renovada**: menú con íconos en tres grupos, buscador siempre a la vista
  y opciones ordenadas en grupos. Sigue los colores del tema activo y se puede usar completa con el
  teclado.
- **Muestra en vivo en Apariencia**: ves cómo quedan el tema, las fuentes, la densidad y los formatos
  de fecha y tamaño en un panel de ejemplo.
- Los temas se eligen en miniaturas, primero los oscuros. **Eliminar un tema tuyo pide un segundo
  clic**; antes lo borraba al primero.
- Las listas largas (atajos, íconos por objeto y extensiones de la vista previa) tienen filtro.
- El buscador ya no distingue tildes: «boton» encuentra «botón».
- **Los íconos de los paneles y del árbol cambian al momento con el tema**: al pasar de claro a oscuro
  quedaban con el color anterior y casi no se veían. Lo mismo con el set de íconos y los formatos de
  fecha y tamaño.
- «Novedades» ya no muestra los asteriscos del formato.
- **Algunas opciones cambiaron de sección.** De Avanzado a General: archivos nuevos al final, carpeta
  de inicio, ícono en la bandeja y cerrar a la bandeja. De Avanzado a Operaciones: dónde se muestra el
  progreso. De Avanzado a Atajos: el atajo global. De Apariencia a Íconos: los íconos del sistema.

### Barra de herramientas
- **Las unidades y Configuración quedan siempre a la derecha**, junto a Refrescar; el resto sigue a la
  izquierda y el espacio libre queda al medio.
- **La barra se pliega de a poco al achicar la ventana.** Antes, bajo cierto ancho desaparecían de una vez
  las acciones de paneles, las unidades y Configuración. Ahora ceden primero los textos, después las
  unidades que sobran y al final las acciones menos usadas; Configuración no se esconde nunca.
- **Nuevo botón «+N» para las unidades que no caben**: muestra su ocupación, permite entrar en ellas y
  expulsar las extraíbles, y avisa con un punto rojo si a alguna le queda poco espacio.

### Enlaces al copiar y mover
- **Al copiar algo que tiene enlaces dentro, Naygo pregunta qué hacer con ellos**: recrearlos en la
  copia, omitirlos o copiar su contenido. El cuadro muestra a dónde apuntan, cuánto se copia en cada
  caso y cuántos no se podrán crear. Antes cada enlace a carpeta era un error.
- Un enlace recreado que apunta a algo de adentro queda apuntando a la copia; los demás, al mismo lugar.
- **Mover una carpeta a otra unidad ya se lleva sus enlaces**, sin tocar aquello a lo que apuntan. Antes
  quedaban en el origen.
- Si en el destino ya hay algo con el nombre de un enlace, se pregunta como con cualquier archivo.

### Idiomas
- **«Restablecer todo» e importar una configuración cambian el idioma por completo**: al restablecer,
  los textos seguían en el idioma anterior hasta volver a abrir Naygo; al importar, seguían así los de
  la Vista previa y los nombres de las pestañas.
- **Alemán, francés, italiano, portugués, japonés, coreano, chino e hindi quedan completos**: las
  ayudas de Configuración, las recetas, los puntos de comparación y los espacios de trabajo, unos 140
  textos por idioma, todavía aparecían en inglés.
- También siguen al idioma elegido los motivos de error al copiar, mover y usar la Papelera, los tipos
  de archivo de los cuadros Abrir y Guardar, la ayuda de `--help` y el aviso de cierre inesperado.
- El menú del ícono junto al reloj cambia de idioma y de atajos al momento, sin volver a abrir Naygo.

### Ícono junto al reloj
- **El menú muestra la versión de Naygo**: «Acerca de Naygo X.Y.Z…» abre esa sección de Configuración.

### Unidades de red
- **Una unidad de red caída ya no impide abrir archivos de tus discos**: las acciones sobre la red van
  por separado.
- Si algo no responde en 10 segundos, lo que pediste después se descarta con un aviso. Antes quedaba en
  espera y se abría todo junto cuando volvía la conexión.

## [0.5.16] - 2026-12-30

### Menú contextual
- **Nuevo submenú «Nuevo archivo»** al hacer clic derecho en un espacio vacío: ofrece los tipos que
  tus programas registran en Windows (texto, Word, Excel, ZIP…). Pide el nombre antes de crear, usa la
  plantilla del programa, deja el archivo seleccionado y se puede deshacer.
- Los submenús ya no se cierran solos al pasar de una fila a otra.

### Rendimiento
- **El árbol ya no congela la ventana en carpetas con miles de subcarpetas** (por ejemplo, la carpeta
  temporal de Windows) al abrirlas, al revelar la carpeta activa ni cuando algo cambia dentro.

### Diálogos
- **Los diálogos que piden un nombre reciben el teclado al abrirse**: con Ctrl+Shift+N, al comprimir o
  al renombrar en un conflicto se puede escribir de inmediato, sin hacer clic en el campo.
- Al crear un archivo con un nombre que ya existe, el cuadro lo avisa en vez de fallar sin mensaje. La
  validez del nombre se revisa con cada tecla: antes «Aceptar» podía seguir deshabilitado tras corregirlo.

### Operaciones
- **El avance de una copia se ve siempre, por chico que sea el panel**: la fila se llena de color a medida
  que avanza y el porcentaje va en grande. Antes, con poco alto, la barra quedaba escondida debajo del
  borde y el historial parecía montado encima.
- **El historial se guarda cuando falta espacio** y se muestra con el botón «Historial N». Con el panel
  alto, o sin nada en curso, aparece solo.
- **Con varias copias a la vez, cada una tiene su fila** con su porcentaje y sus botones; se achican para
  que se vean todas las posibles. Los demás datos aparecen según el espacio, y ya no se listan los
  últimos archivos terminados.
- **Si una operación está en pausa, espera una decisión o verifica la copia, su fila lo dice.**

## [0.5.15] - 2026-12-30

### Ventana
- **El título de Naygo y el de Configuración muestran el ícono de la app** en vez de uno genérico.

### Barra de herramientas
- **Los íconos de la barra salen con los colores del set elegido**, como los de los paneles: con un set
  de colores se veían grises. Los que se perderían contra el fondo se aclaran u oscurecen según el tema.
- **La barra se actualiza con cualquier cambio de tema**: al elegirlo en la paleta de comandos (Ctrl+P),
  editarlo o importarlo, los íconos conservaban el color del tema anterior.

## [0.5.14] - 2026-12-29

### Operaciones
- **La barra llega al 100 % aunque fallen archivos**: su tamaño sale del total, igual que lo saltado.
  Si nada tiene tamaño, avanza por archivos terminados. «Archivo N de M» también cuenta los fallidos
  y ya no se adelanta al duplicar. Los fallos se siguen viendo en el historial.
- **Si una copia falla después de elegir «Renombrar el existente», ese archivo recupera su nombre**;
  antes quedaba renombrado. Si no se puede (otro programa ocupó el nombre o la unidad se
  desconectó), el detalle dice cómo quedó llamado y por qué falló la copia.
- **«Reintentar» funciona aunque en el destino de un archivo haya una carpeta o un enlace**: antes
  rechazaba todos los demás; ahora pregunta por ese conflicto.

### Temas
- **Los diálogos se leen en los temas claros**: el título, la pregunta y los botones de la confirmación
  de borrado, los conflictos, «Nueva carpeta», los avisos y otros diálogos salían en blanco sobre fondo
  casi blanco. Ahora usan los colores del tema, con contraste suficiente en los 15 temas de fábrica. En
  los temas oscuros, el texto sobre botones de color de acento o rojos pasa a negro cuando se lee mejor.
- **Los campos de texto y las casillas siguen al tema de Naygo**: seguían el modo claro u oscuro de
  Windows, y con Windows en oscuro y un tema claro lo escrito no se veía (por ejemplo, en el buscador
  de Configuración).
- **En Windows XP vuelven a verse los nombres de Favoritos, el nombre nuevo al renombrar en lote y los
  conflictos de Sincronizar**: salían en amarillo claro sobre fondo claro. La estrella de favorito
  también se distingue ahora.
- **Lo que coincide con el filtro o la búsqueda se lee también en la fila seleccionada**, donde el color
  de acento se confundía con el fondo. Lo mismo para los errores de los paneles y el texto seleccionado
  en la vista previa.

### Interfaz
- **Vuelven a verse íconos y marcas que salían en blanco**: la ✕ para cerrar la Ayuda, Renombrar en lote
  y el filtro; el visto de las columnas y extensiones elegidas; el embudo de una columna filtrada; el
  botón para intercambiar lados en Sincronizar; la flecha de «Abrir» en el menú contextual y otros. La
  fuente de la interfaz no trae esos símbolos; ahora se dibujan.
- **La ✕ junto a una disposición guardada la borra**: el clic la aplicaba.
- **La paleta de comandos (Ctrl+P) ya no separa las letras** de lo que coincide con la búsqueda.
- **Renombrar en lote, Ayuda y Nueva carpeta se ajustan a una ventana chica** en vez de cortarse. En
  Renombrar en lote las columnas quedan alineadas.
- En Espacios se ve cuál es la opción elegida para los favoritos.

### Idiomas
- La pregunta de la confirmación de borrado estaba siempre en español; ahora sale en el idioma elegido.

## [0.5.13] - 2026-12-29

### Operaciones
- **Nuevo botón «Saltar» al copiar o mover varios archivos**: deja el archivo en curso y sigue con el
  siguiente, sin cancelar el resto. No queda una copia a medias; si iba a reemplazar un archivo, el
  anterior sigue intacto, y al mover, el saltado se queda en su carpeta. La barra descuenta lo
  saltado y el historial dice cuáles fueron. No aparece con un solo archivo ni al reemplazar una
  carpeta completa.
- **Cancelar una copia en que elegiste «Renombrar el existente» le devuelve su nombre a ese archivo**
  si la copia nueva no llegó a terminar; antes quedaba renombrado.
- **La lista «Elementos de la operación» vuelve a mostrar un archivo por fila**: aparecían todos
  encimados en la primera. También dice por qué se saltó cada uno.
- **La barra llega al 100 % aunque se omitan archivos por un conflicto**: su tamaño ya no cuenta en el
  total.

## [0.5.12] - 2026-12-28

### Operaciones
- **Retomar una operación interrumpida ya no congela la ventana**: la búsqueda al abrir Naygo y la
  revisión de cada archivo pendiente corren aparte. Mientras revisa se ve «Calculando…» y se puede
  cancelar; en ese caso la operación se conserva y se vuelve a ofrecer al abrir Naygo.
- **«Descartar» en el diálogo de Retomar ya no cierra Naygo**: la operación se descartaba, pero la
  ventana se cerraba enseguida.
- **Copiar o mover muchas carpetas a la vez ya no detiene la ventana al buscar cuáles existen en el
  destino**, algo que se notaba sobre todo en unidades de red.
- **Renombrar en lote desde la vista recursiva ya no congela la ventana al terminar**: buscaba cada
  archivo renombrado entre todas las filas.

## [0.5.11] - 2026-12-28

### Vista previa
- **Un texto con muchas líneas largas ya no deja la ventana pegada**: al ajustarlas al ancho del panel,
  el texto podía superar el alto que admite el dibujo y Naygo se detenía. Ahora se mide antes: si no
  cabe ajustado se muestra sin ajustar, y si no cabe de ninguna forma aparece un aviso.
- **Todos los saltos de línea cuentan para el tope de líneas**, incluidos los de archivos antiguos de
  Mac y los separadores Unicode.
- **Reintentar, Entrega y Recetas muestran hasta 200 archivos y cuántos faltan**: con cientos de rutas
  largas, la lista podía detener la ventana por la misma causa. La operación sigue usando todos.
  Con más de 200 orígenes, Entrega usa los nombres sugeridos en vez de abrir un editor para cada uno.

### Idiomas
- **Los errores al importar o exportar salen en el idioma elegido**: con un paquete dañado de idioma,
  tema, set de íconos o configuración, el motivo se mostraba siempre en español. También se traducen
  los avisos de `--theme`, `--layout` y de una carpeta de inicio que no existe.

### Diagnóstico
- **El log registra los avisos internos**: una configuración ilegible, un ajuste que no se pudo
  guardar o una carpeta que no se pudo vigilar no dejaban rastro en `naygo-AAAA-MM-DD.log`. Si un
  aviso se repite sin parar, se anotan hasta 60 por minuto y queda constancia de que se omitieron
  los demás; los errores se cuentan aparte. El archivo sigue siendo solo local.

### Operaciones
- **La ventana ya no se congela al lanzar una operación grande**: antes de copiar, mover o eliminar
  definitivamente, Naygo consultaba cada archivo desde el hilo de la interfaz. Con 10.000 archivos en
  un disco local eran unos 2 segundos sin responder, y más en una unidad de red. Ahora esa
  preparación corre junto con la operación y se puede cancelar.
- **Renombrar en lote ya no congela la ventana**: al renumerar en cadena (`foto1` pasa a `foto2`,
  `foto2` a `foto3`…), la vista previa y la preparación crecían con el cuadrado de la cantidad de
  archivos: con 1.000 podía ser cerca de un minuto sin responder. La preparación ahora se puede
  cancelar, y un lote que no se puede preparar queda en el historial, igual que al copiar o mover.
  Al terminar, el panel tampoco se detiene a buscar cada archivo renombrado; en la vista recursiva
  todavía puede haber una pausa con miles de archivos.
- **Una operación nueva ya no borra una pendiente de retomar**: si cerrabas el aviso de «Retomar» sin
  decidir, la siguiente operación usaba el mismo archivo de recuperación y la pendiente se perdía.

## [0.5.10] - 2026-12-27

### Ventana
- **Naygo vuelve dibujado de inmediato**: al traerlo de la bandeja, la ventana podía quedar en blanco
  y los paneles aparecían de a uno, a medida que cada uno cambiaba. Ahora se repinta entera cuando
  Windows descarta lo que ya estaba dibujado.

### Panel de archivos
- **Lo pegado queda seleccionado**: al pegar un archivo, un texto o una imagen, la selección pasa a lo
  recién llegado y aparece su punto de «nuevo». Antes podía quedar seleccionado lo anterior, según qué
  terminaba primero: el listado o el aviso de Windows.

### Deshacer
- **Aviso si la carpeta original ya existe**: antes de devolver una carpeta movida a una ruta donde
  hay otra con contenido, Naygo dice cuál es y pregunta. Puedes continuar (los archivos quedan junto
  a lo que ya hay, sin reemplazar nada) o cancelar y dejar todo como está. Antes se mezclaban sin
  avisar.

## [0.5.9] - 2026-12-27

### Discos
- **Datos de cada unidad al pasar el mouse** por su botón de la barra: etiqueta, tipo, sistema de
  archivos, capacidad, espacio usado y espacio libre. Se leen en segundo plano, una lectura por
  unidad: una unidad de red que no responde no atrasa a las demás.
- **Uso del disco como relleno del botón**, en un tono suave del tema. Pasa a rojo cuando queda
  libre menos del 10 %. En Configuración → General se apaga el relleno y se elige el porcentaje del
  aviso (nunca, 5, 10, 15 o 20 %).
- Cuando queda poco espacio, el tooltip de la unidad lo destaca en una franja roja con letra blanca
  y un signo de advertencia.
- El espacio libre se actualiza al terminar una operación, al navegar y al pasar el mouse por un
  disco.
- El **▾** de una unidad extraíble abre su menú de expulsión: el clic navegaba a la unidad y solo
  funcionaba el clic derecho.
- El panel Árbol ya no consulta el espacio de los discos en el hilo de la interfaz: una unidad de
  red caída podía congelar la ventana. Su texto de espacio sale ahora en el idioma elegido.

### Vista previa
- **Tamaño máximo de imagen configurable** (Configuración → Previsualización): Normal (20 MB y 16
  megapíxeles, el tope anterior), Alto (100 MB y 64, ahora el predeterminado) o Máximo (300 MB y
  256).
- **Cargar igual**: una imagen que supera el límite ofrece este botón, que la carga con el límite
  máximo solo para ese archivo. Reemplaza a «Reintentar», que en ese caso daba siempre el mismo
  resultado.
- Una imagen de más de 20 MB ya no dice «El lector se detuvo por un error o límite de recursos»:
  informa que es muy grande.
- **Modelos STL y 3MF**: al girarlos ya no se aplastan ni se ven en espejo, y mantienen su tamaño en
  pantalla. El giro es «de mesa»: el modelo da la vuelta sobre su eje vertical y siempre queda
  derecho; se puede mirar desde justo arriba hasta justo abajo.
- **3MF en colores**: los que trae el archivo se muestran de entrada. Se leen el filamento asignado
  a cada pieza y los triángulos pintados de Bambu Studio y OrcaSlicer, además de los materiales y
  grupos de colores del estándar.
- **3MF de Bambu Studio y OrcaSlicer**: se lee su geometría real, que se puede girar. Antes solo se
  veía la miniatura y al girarla aparecía un error. Si el proyecto es demasiado grande, se muestra
  la miniatura.
- Un 3MF malicioso, con miles de objetos anidados o repetidos, ya no puede colgar ni cerrar Naygo
  desde el panel de Propiedades.
- **STL grandes**: se previsualizan hasta 300 MB (antes, cerca de 50 MB). Los más densos se
  simplifican solo para la vista: la superficie queda completa, aunque pueden perderse detalles muy
  finos. Si aun así no se puede, el aviso habla del modelo y no de una imagen.

### Seguridad de datos
- **Deshacer con una unidad que no responde**: la comprobación ya no deja la fila en «Comprobando…»
  para siempre. Tras 20 segundos sin avanzar lo dice, el resto del Historial se comprueba igual y
  una respuesta tardía no deshace nada por su cuenta.
- **Deshacer una carpeta movida a una subcarpeta de su mismo panel** ya no mezcla su contenido con
  otra carpeta que ocupó la ruta original justo después de comprobar: queda donde está y la entrada
  sigue disponible.
- Deshacer detecta que en lugar de una carpeta movida hay ahora un archivo o un enlace, y que un
  enlace movido fue reemplazado por otro. Antes devolvía lo que encontrara.
- Un nombre que Windows no admite se informa antes de empezar a deshacer.
- **Preparar entrega** respeta «Verificar después de copiar»: si una copia no coincide con el
  original, no se entrega nada. El manifiesto indica cómo se verificó. Con SHA-256 no cambia: cada
  copia ya se comprobaba con su hash. En un ZIP se verifican las copias, no el ZIP ya armado.
- Un punto de comparación guardado en OneDrive o Dropbox se puede enviar a la Papelera.

## [0.5.8] - 2026-12-15

### Pestañas, sincronización y copias
- **Reabrir pestaña cerrada** (Ctrl+Shift+W, paleta y menú de la pestaña): vuelve a abrir, de más
  nueva a más antigua, las últimas 10 pestañas cerradas de la sesión, con su carpeta, vista,
  orden, columnas y filtros, en el grupo donde estaban (o en el panel activo si ya no existe).
- **Sincronizar con destino explícito**: el diálogo muestra origen y destino, permite elegir el
  panel destino en un desplegable e invertirlos con ⇄; cada cambio recalcula la comparación.
- **Verificar después de copiar** (Configuración → Operaciones, apagado por defecto): relee y
  compara byte a byte cada archivo copiado; en un Mover entre discos lo hace antes de borrar el
  origen. Una copia que no coincide falla con un motivo claro, se puede reintentar y no se borra
  el origen. Si la copia dudosa no se puede borrar (por ejemplo, otro programa la tiene abierta),
  se avisa que quedó en el destino en vez de dejarla en silencio. No garantiza el disco físico
  (Windows puede servir el destino desde caché).

### Barra de ruta
- Nuevo botón **Menú de Windows** (cuatro cuadros), a la derecha de la vista profunda: abre el
  menú contextual de Windows («Más opciones de Windows…») para la selección del panel, uno o
  varios elementos, o para la carpeta del panel si no hay nada seleccionado.
- La barra de ruta queda en tres zonas: atrás, adelante, sus historiales y subir a la izquierda,
  más compactos; favorito, copiar ruta, vista profunda y menú de Windows a la derecha, siempre
  visibles; la ruta ocupa el ancho del medio. Refrescar y editar ruta pasan al menú «⋯» (siguen
  F5, Ctrl+L y el clic en el hueco de la ruta). Los ⌄ de historial se dibujan de nuevo (el
  carácter no estaba en la fuente y dejaba un hueco), se ven atenuados cuando aún no hay
  historial y solo se ocultan en paneles de 300 px o menos.
- El menú nativo de Windows («Más opciones de Windows…» y el botón nuevo) se abre justo en el
  punto pedido: antes quedaba corrido unos 30 px hacia arriba y a la izquierda (más con escala de
  pantalla mayor que 100 %).

### Integridad
- Extraer un `.zip` sobre un archivo existente ya no lo destruye si la extracción se cancela o
  falla: cada archivo se escribe aparte y solo reemplaza al anterior cuando está completo. Si el
  destino aparece mientras se extrae, Naygo vuelve a preguntar antes de reemplazarlo.
- El diálogo de conflicto al extraer muestra el tamaño y la fecha del archivo que viene en el
  `.zip` (antes repetía los del archivo existente) y ofrece solo las opciones que la extracción
  cumple: Saltar, Mantener ambos y Sobrescribir.
- Sincronizar rechaza dos carpetas donde una está dentro de la otra. Antes, con «Eliminar
  sobrantes», el plan podía proponer mandar la carpeta de origen a la Papelera.
- Al sincronizar, los sobrantes se envían a la Papelera solo si la copia terminó bien. Si la
  copia falla o se cancela, no se borra nada y un aviso dice cuántos elementos quedaron sin
  enviar.
- Un plan de sincronización con más de 5000 acciones ya no se puede aplicar: el asistente solo
  muestra 5000 y Aplicar habría ejecutado acciones que no se vieron. Un aviso sugiere
  sincronizar una subcarpeta más pequeña.
- Retomar una operación interrumpida que reemplazaba una carpeta ya no publica una carpeta
  incompleta: si algún archivo de origen cambió o desapareció, esa carpeta de destino queda como
  estaba y sus elementos se informan como omitidos.
- Con las operaciones en modo «En cola», cancelar una operación que todavía espera su turno ya
  la cancela de verdad (antes arrancaba igual al llegarle el turno).
- Si el proceso interno de una operación se detiene de forma inesperada, la operación queda
  marcada como fallida (antes quedaba «en curso» para siempre) y se puede retomar al volver a
  abrir Naygo.
- El panel de Operaciones muestra el verbo e ícono reales al renombrar, crear, comprimir y
  extraer (antes decía «Copiar»), y sus textos de estado salen en el idioma elegido.

### Deshacer
- Deshacer una copia sobre una carpeta que ya existía ya no manda esa carpeta a la Papelera con
  tu contenido: solo se quita lo que la copia creó. Lo mismo con «Nueva carpeta» sobre una
  existente.
- Un archivo que la operación escribió sobre otro se deja como está (el anterior no se puede
  devolver). La vista previa del deshacer avisa cuántos archivos se dejan así.
- Si después de la operación modificaste un archivo u otro ocupó su lugar, deshacer no lo toca:
  ese elemento queda en el Historial con el motivo.
- Una carpeta copiada entera que sigue intacta va a la Papelera como un solo elemento, y las
  carpetas que quedan vacías se quitan al final. Deshacer un movimiento por pasos ya no deja
  carpetas vacías en el destino.
- Ctrl+Z deshace la operación más reciente y avisa «Deshaciendo: …». Si esa no se puede deshacer,
  avisa el motivo en vez de deshacer una anterior sin decirlo.
- Una entrada se marca deshecha solo cuando terminó. Si un paso falla o se cancela, queda en el
  Historial con lo que falta y un aviso dice cuántos pasos no se pudieron deshacer.
- El Historial comprueba en segundo plano qué se puede deshacer («Comprobando…»): abrirlo con
  muchas operaciones ya no frena la ventana. Antes de deshacer se vuelve a comprobar.
- Lo que hace Deshacer ya no aparece como una operación nueva en el Historial: un segundo Ctrl+Z
  ya no restaura desde la Papelera lo que el primero quitó.
- Si cancelas una extracción de `.zip`, lo que alcanzó a extraerse queda en el Historial y se
  puede deshacer.
- Deshacer nunca reemplaza nada: si algo ocupó la ruta a la que un elemento debía volver, ese
  elemento no se mueve, el panel dice «la ruta está ocupada» y queda pendiente en el Historial.
  Un enlace colgante en esa ruta también cuenta como ocupada. «Reintentar» sobre un paso fallido
  del deshacer tampoco reemplaza ni devuelve un archivo que editaste después del fallo, y no
  agrega entradas al Historial: lo que vuelve sale de la entrada del deshacer, que queda deshecha
  cuando ya no falta nada, también si el deshacer sigue corriendo. Si la entrada ya salió del
  Historial, el reintento tampoco agrega una nueva. El panel de la carpeta adonde vuelve el
  archivo se actualiza.
- Al deshacer, los paneles y la vista profunda muestran enseguida lo que volvió. Las carpetas a las
  que vuelve algo no aparecen en «Recientes» de Copiar a / Mover a.
- Si cancelas un deshacer a mitad, lo que faltaba queda en el Historial con sus carpetas (también
  las vacías) y se puede deshacer después. Las subcarpetas que quedaron vacías en el destino
  también se quitan.
- Deshacer un movimiento con «Renombrar el existente» devuelve también el archivo apartado a su
  nombre.
- Si en lugar de un archivo que debía volver ahora hay una carpeta, no se mueve ni ella ni su
  contenido. Tampoco se manda a la Papelera nada a través de un enlace puesto en lugar de una
  carpeta copiada.
- Lo que ya no existe se informa como «ya no existe» y no como «se modificó».
- Una carpeta que no se pudo devolver entera queda pendiente con lo que falta, en vez de marcarse
  deshecha. Lo mismo al restaurar desde la Papelera: lo restaurado sale de la entrada y lo demás
  queda.
- Renombrar una carpeta (también en un renombrado por lotes) se puede deshacer.
- Un enlace movido (junction o symlink), solo o dentro de una carpeta, se deshace devolviendo el
  enlace mismo: no se toca lo enlazado ni se reemplaza nada. También vuelve si lo enlazado se
  borró después.
- Las carpetas de OneDrive o Dropbox con archivos solo en la nube ya no se tratan como enlaces al
  deshacer una copia.
- Si una carpeta vuelve a medias, al terminar lo que falta se quitan las carpetas que quedaron
  vacías en el destino.
- Si la comprobación de una entrada se interrumpe, la fila lo dice en vez de quedar en
  «Comprobando…».
- Deshacer muchas carpetas copiadas ya no frena la ventana al terminar la copia.

## [0.5.7] - 2026-12-12

### Operaciones de archivos
- Copiar y mover ya no recorren enlaces (junctions y symlinks) dentro de las carpetas.
  No hay bucles ni se borra nada a través de un enlace. Copiar un enlace a carpeta que el usuario
  seleccionó copia su contenido una sola vez; un enlace a carpeta que está dentro de lo copiado se
  informa como fallido. Mover traslada el enlace como enlace dentro del mismo volumen; entre
  volúmenes, el enlace queda en el origen y el paso se informa como fallido.
- Sobrescribir o mover sobre el mismo archivo escrito con otra ruta ya no borra el original.
  Naygo compara la identidad real del archivo (hard links, rutas `\\?\`, mayúsculas y minúsculas,
  incluidas las no ASCII) y omite el paso.
- En Windows las copias conservan fechas, atributos y flujos alternativos.
  Se usa `CopyFile2`: se conservan oculto, sistema y solo lectura, y flujos como `Zone.Identifier`.
  Cancelar no deja archivos temporales. Como las fechas se conservan, copiar dos veces con
  «Saltar idénticos» omite todo en la segunda pasada.
- Mover entre volúmenes escribe la copia en disco antes de borrar el origen.
  Si la copia o la aplicación de atributos falla, el origen no se borra.
- Copiar y mover funcionan con rutas de más de 260 caracteres.
  Las operaciones propias usan rutas extendidas aunque la opción de rutas largas de Windows esté
  apagada, y el ejecutable declara compatibilidad con rutas largas.
- Una subcarpeta ilegible ya no detiene una copia o un movimiento.
  Se informa como «No se pudo leer la carpeta» y el resto continúa. Al mover, esa subcarpeta y las
  carpetas que la contienen se quedan en el origen (salvo que la carpeta entera se mueva con un
  solo renombrado dentro del mismo volumen: entonces viaja completa, sin borrar nada). Si la carpeta seleccionada misma no se puede
  leer, la operación no empieza, como antes. Reemplazar una carpeta que contiene una subcarpeta
  ilegible no publica nada: el destino anterior y el origen quedan intactos.
- Copiar otra vez con «Sobrescribir» sobre archivos de solo lectura ya funciona.
  Como las copias ahora conservan el solo lectura, la segunda copia de una carpeta `.git` o de un
  disco óptico fallaba con «Acceso denegado». Con la sobrescritura autorizada, Naygo reemplaza el
  archivo; sin esa autorización no lo toca.
- «Reintentar» ya no queda bloqueado por los enlaces que no se copiaron.
  Antes, una carpeta con un junction hacía que la revisión de reintento rechazara todo, incluso los
  archivos que sí se podían reintentar; ahora los enlaces quedan fuera y el resto se ofrece.
- Los avisos de enlace no copiado, enlace no movido y copia que no se pudo guardar se muestran en el idioma de la interfaz.
- Si no se puede comprobar si el origen y el destino son el mismo archivo, el paso falla sin tocar nada.
- Restaurar desde la Papelera ya no pisa un elemento que aparece en el destino durante la operación.
  El elemento restaurado queda con otro nombre y el aviso indica dónde.
- Deshacer un movimiento de carpeta entre discos, o un Mover con «Reemplazar» o fusionando con una
  carpeta que ya existía, ya no queda bloqueado. Cada archivo vuelve a su carpeta de origen, que se
  vuelve a crear; las carpetas del destino se quedan donde estaban, así que lo que ya tenían (por
  ejemplo, una subcarpeta tuya con el mismo nombre que una vacía del origen) no se mueve. Un archivo
  que entró con otro nombre por un conflicto vuelve a su carpeta con su nombre original, también
  entre discos (antes ese paso fallaba siempre). Mover a la
  misma carpeta dos carpetas con el mismo nombre desde lugares distintos (vista profunda o
  búsqueda) también se deshace bien: cada origen recupera exactamente lo suyo.
- «Reintentar» ya no ofrece los archivos que ya quedaron en el destino con el origen conservado
  (por ejemplo, un Mover con «Reemplazar» que publicó la carpeta pero no pudo retirar el origen).
  Reintentarlos solo chocaba con su propia copia; el resto de los fallos se sigue ofreciendo.
- Guardar la configuración o el registro de una operación ya no avisa un error falso cuando un
  antivirus revisa el archivo justo después de reemplazarlo. Un bloqueo de un instante se
  reintenta y el guardado sigue siendo seguro ante cortes de luz.
- Deshacer un envío a la Papelera restaura la entrada exacta aunque haya otras con el mismo
  nombre: el mismo archivo borrado dos veces, o `informe.txt.txt` frente a `informe.txt` con las
  extensiones ocultas. Naygo guarda dónde quedó cada elemento en la Papelera y comprueba con la
  ruta original que Windows anota ahí que la entrada sea la correcta. Si no se puede confirmar (por
  ejemplo, hay varias entradas con la misma ruta), no restaura nada y avisa para hacerlo a mano.
- El historial de deshacer explica en tu idioma por qué no se puede deshacer una operación (destino
  ocupado, algo que ya no existe, carpeta de destino que desapareció…). Antes esos motivos salían
  siempre en español.
- Deshacer ya no recrea una carpeta o un nombre con otro nombre. Si el nombre original tiene
  caracteres que no son Unicode válido, el deshacer se bloquea con el motivo en vez de crear una
  carpeta con «�» y darse por bueno.

### Usabilidad
- Un junction a carpeta se lista como carpeta y se puede abrir con doble clic o Enter.
  Conserva sus propios atributos: un junction oculto de sistema sigue oculto, también al
  actualizarse la carpeta en vivo y en la vista profunda.
- Una carpeta con un enlace a un recurso de red apagado se lista al instante.
  El listado ya no sigue el enlace para saber si es carpeta, así que no espera el timeout de la
  red ni deja sin turno a los demás listados locales.
- La búsqueda por contenido y los puntos de comparación ya no descargan los archivos de OneDrive que están solo en línea.
  La búsqueda los cuenta como omitidos y el punto de comparación, como cobertura incompleta.
- Calcular el tamaño de un junction seleccionado mide la carpeta a la que apunta.
- Abrir archivos, abrir con, ejecutar como administrador, terminal y Explorador ya no congelan la ventana.
  Las órdenes al Shell corren en un hilo propio; si fallan, el aviso llega cuando el Shell
  responde. Pedir dos veces lo mismo mientras espera no lo encola de nuevo.
- Un recurso de red caído ya no deja sin turno a los listados de discos locales.
  Las carpetas locales y las remotas tienen cupos separados (8 y 4).
- La vista profunda avisa cuando el recorrido queda incompleto.
  Pasa si la carpeta ya no existe o si una subcarpeta no se puede leer; antes no se notaba.
- El menú «Más opciones de Windows…» reenvía al Shell los mensajes de sus submenús, para que «Enviar a», «Abrir con» y los submenús de extensiones se muestren completos y con íconos (implementado; pendiente de validación manual).
  «Nuevo» todavía no aparece en este menú.
- Al renombrar en línea, el cursor ya no salta al final si aparece un archivo en la misma carpeta.
- Se tradujeron a los 10 idiomas textos que faltaban.
  Incluye el subtítulo de la pantalla de inicio, las etiquetas del selector de colores, los errores
  al guardar o borrar un tema o crear un ZIP de packs, la Papelera no disponible, el elemento
  restaurado con otro nombre y la carpeta ilegible.

### Apariencia y barra de ruta (lote visual 0.5.7)
- **Copiar ruta:** el botón de la barra de ruta tiene un ícono de copiar (dos hojas). Tras copiar
  muestra un ✓ durante 1,2 s y vuelve al ícono original, también en el segundo y los siguientes
  clics (antes se quedaba en verde). Un aviso confirma que la ruta quedó en el portapapeles, y solo
  aparece si la copia se hizo de verdad.
- **Asa de arrastre:** en el encabezado de cada panel, el texto «mover» se reemplazó por un asa de
  seis puntos. Se arrastra desde todo el encabezado, como antes. El botón de maximizar dibuja su
  ícono y todos los botones del encabezado tienen tooltip (el de maximizar con su atajo).
- **Toolbar agrupada y de un solo tono:** cinco grupos con separadores (navegar; buscar y ver;
  paneles; crear; sistema), iguales en modo ancho y compacto. Los íconos de la toolbar se tiñen con
  el color de la barra aunque el set de íconos sea multicolor; los íconos de archivos y carpetas no
  cambian. «Más opciones» pasó a tres puntos y Espacios tiene ícono propio. Atrás, adelante,
  inicio y subir se quedan en la toolbar.
- **Una sola barra de ruta:** se quitó el campo de ruta de la toolbar. La ruta se edita en la barra
  del panel (lápiz, **Ctrl+L**, **F4** o clic en la zona vacía a la derecha de la ruta) y mantiene
  favorito y copiar mientras escribes. **Esc** cancela, **Enter** navega y el foco vuelve al listado.
- **Breadcrumb sin huecos:** los segmentos se separan con un «›» de ancho fijo, la raíz es una ficha
  con ícono de disco («D:», o «servidor › recurso» en rutas de red) y la carpeta actual va en
  negrita. Cuando no cabe todo, se agrupan las carpetas del medio en una ficha «…» que abre el menú
  de carpetas superiores. Siempre se ven la raíz y la carpeta actual, y ningún nombre se corta a
  media letra. Las rutas `\?\` se muestran sin el prefijo.
- **Panel angosto:** a unos 280 px, refrescar, vista profunda y editar se pliegan en un menú «⋯».
  El menú muestra si la vista profunda está activa.
- **Ícono de «nuevo»:** los archivos nuevos ya no pintan toda la fila. Un punto pequeño junto al
  nombre indica que el archivo es nuevo; al pasar el mouse un tooltip dice cuánto hace que llegó
  («Nuevo · llegó hace 2 min») o que es nuevo o modificado desde tu última visita. Dura 5 minutos
  para todos los orígenes (antes eran 8 segundos). **Archivos nuevos al final del listado** conserva
  su funcionamiento. El color «Fondo de archivos recién añadidos» ya no pinta nada, por eso se
  quitó del editor de temas (los temas que lo traen siguen cargando sin problema).
- **Contraste:** en las filas seleccionadas el texto secundario usa el color de texto principal, y
  los bordes de botones, campos y fichas se calculan por tema para llegar a contraste 3:1. Vale para
  los 15 temas de fábrica.
- **Propiedades:** un valor cortado se expande con un clic (hasta 6 líneas; un segundo clic lo
  vuelve a una línea) y al pasar el mouse muestra un tooltip con el valor completo. Al pasar por una
  fila aparece un ícono de copiar que copia el valor y avisa «Copiado al portapapeles». Los
  tooltips ahora admiten varias líneas (también el de Espacios).
- **Panel de operaciones compacto:** la tarjeta de una operación en curso mide menos de la mitad
  que antes (de 236 a 102 px a 600 px de ancho). Cada dato va en una línea («Copiado  8,2 GB /
  100 GB»), se reparte según el ancho del panel (una fila, dos columnas o lista) y muestra «Archivo
  N de M» con la carpeta actual y los últimos tres archivos terminados. El historial se pliega con
  un encabezado «Historial reciente (N)» y siempre deja visibles al menos unas filas. Pausar y
  Cancelar son botones de ícono con tooltip. El botón «Saltar» se ocultó porque todavía no hace
  nada; vuelve cuando el motor sepa saltar el archivo en curso.
- **Título de la ventana y barra de tareas:** el título por defecto pasó a «Carpeta — Naygo»
  (carpeta del panel activo, como «Documentos — Naygo»; en la raíz de un disco, «D:\ — Naygo»).
  Mientras se copia o mueve, el título lleva delante el porcentaje total («42 % · Documentos —
  Naygo») y el botón de Naygo en la barra de tareas de Windows muestra el progreso: verde mientras
  avanza, amarillo si todas las operaciones están en pausa, indeterminado mientras se planifica
  y rojo durante 3 s si una operación termina con fallos. El título tiene una opción nueva en
  *Configuración → Avanzado → Título de la ventana*.

### Actualización y regreso a versiones anteriores
- Los ajustes pasan a la versión de configuración 7. Para quien tenía el título «Naygo» (el valor
  anterior por defecto) el título cambia una sola vez a «Carpeta — Naygo». Quien lo eligió a
  propósito deberá volver a elegirlo en *Configuración → Avanzado*. Los demás modos de título se
  respetan. La disposición de paneles y los espacios de trabajo guardados se conservan.
- Volver a la 0.5.6 o anterior después de actualizar: esa versión no reconoce la configuración 7 y
  arranca con los ajustes y la disposición de paneles por defecto. Los espacios de trabajo guardados
  se rechazan, pero no se borran: al volver a 0.5.7 siguen ahí. Conviene exportar la configuración
  (*Configuración → Importar/Exportar*) antes de bajar de versión.
- Tras actualizar, las reglas de preview por defecto que falten se agregan una vez; no se borra nada.

### Pestañas de paneles
- La «x» de una pestaña vuelve a cerrar esa pestaña (antes el clic lo tomaba la pestaña y solo la
  seleccionaba). Las demás pestañas del grupo siguen abiertas.
- Cada pestaña lleva la misma asa de seis puntos que el encabezado de un panel: arrastrarla saca
  ese panel del grupo y lo acopla donde se suelte (un borde lo divide, el centro de otro panel lo
  apila ahí, el borde de su propio grupo lo separa a ese lado). Soltar sobre la barra de pestañas
  de otro grupo lo suma a ese grupo; sobre la barra del propio grupo no hace nada. Con un panel
  maximizado las pestañas no se arrastran (hay que restaurarlo primero).
- Clic derecho en una pestaña (o la tecla Menú / Shift+F10 con el foco en la barra) abre un menú
  con «Cerrar pestaña» y «Separar pestaña», con los colores del tema y operable con ↑/↓, Enter y
  Esc. Separar deja el panel junto al grupo, del lado más
  largo: a la derecha si el grupo es más ancho que alto, debajo si es más alto.
- Quitar una pestaña anterior a la activa ya no cambia cuál pestaña se ve.
- Tras elegir una pestaña con el mouse, la barra conserva el foco: ←/→, Menú y Shift+F10 siguen
  funcionando sin otro clic.
- Un doble clic en la «x» ya no cierra dos pestañas: tras cerrar una, la «x» de la siguiente (que
  queda bajo el puntero) ignora clics durante un instante.

### Correcciones (lote visual 0.5.7)
- Expulsar un USB con éxito ya no cierra Naygo de golpe. El mismo error caía al fallar un pegado
  o una orden al Shell (abrir, terminal, Explorador).
- Un error al leer el portapapeles o al comprobar el pegado ya no cierra la aplicación.
- Los avisos de «copiado» (ruta, valor de Propiedades) solo aparecen si la copia salió bien.
- Con muchos archivos nuevos llegando a una carpeta (miles seguidos) el vigilante ya no consume CPU
  de más: la búsqueda de archivos recientes dejó de depender de cuántos hay.
- El progreso en la barra de tareas se vuelve a aplicar cuando la ventana reaparece desde la bandeja.
- Los espacios de trabajo guardados con la versión anterior no aparecen como «sin guardar».

### Rendimiento
- Un cambio en una carpeta abierta ya no repinta la ventana entera durante el resaltado.
  Con la ventana en reposo, el CPU por cada 20 s pasó de 5,33 · 2,14 · 1,86 · 0 · 4,47 s a
  0,66 · 0,72 · 0,02 · 0,02 · 0,64 s.
- Un cambio dentro de una carpeta de 100.000 entradas ya no reconstruye todas las filas.
  El CPU de los 12 s siguientes bajó de 8–12 s a 0,22 s y la memoria tras el evento, de
  256/249 MiB a 176/157 MiB (working set / privada). Actualizar o agregar una fila con 100.000
  cuesta 3,80 / 4,14 ms en lugar de 28,5 / 22,3 ms.
- La detección de Windows Terminal y WSL se hace una vez, en segundo plano, al arrancar.
- Memoria medida en release (working set / privada): bandeja 47/21 MiB, ventana en reposo 56–59 / 26–28 MiB y carpeta de 100.000 entradas ~185/167 MiB.
  Son unos 1,4 KiB por fila. No crece en reposo.

### Construcción
- El código Slint generado vive en su propio crate (`naygo-ui-gen`).
  Recompilar tras tocar un `.rs` de la UI baja de 1 min 01 s a 18,9 s en desarrollo y
  `cargo check` de 41 s a 4,4 s. Tocar un `.slint` quedó más lento (1 min 02 s → 1 min 27 s).
- El release usa `debug = "line-tables-only"`: el pico de RAM del build baja de 10,9 GiB a 6,7 GiB y el PDB de 473 MB a 177 MB.
  El build release completo tardó ~10 min más que la línea base anterior, sin causa confirmada
  (la línea base es de otro commit).
- Las builds de desarrollo muestran la versión `X.Y.Z+build.dev`; solo el empaquetador fija el número de build.
- `NAYGO_DEBUG_MULTI_INSTANCE=1` permite correr una instancia de prueba junto a otra abierta (solo desarrollo).

## [0.5.6] — 2026-11-20

### Usabilidad
- Al pulsar «Reintentar» cuando vuelve una carpeta, el listado y el árbol recuperan la ruta
  sin iniciar otra visita en el historial.
- El árbol deja de esperar una carpeta ausente cuando terminan los listados de sus ramas,
  preservando la ruta y el aviso del panel de archivos.
- Arrastrar un archivo o carpeta a una subcarpeta del mismo panel usa la fila que está bajo el
  punto de soltado. Con un destino libre en el mismo volumen, Deshacer puede devolver la
  carpeta completa y los archivos del mismo lote a sus ubicaciones originales.
- Los botones de las operaciones recuperan el foco al cerrar un diálogo si su operación y
  el panel siguen activos. El selector de carpeta de inicio vuelve a Configuración.
- Al expandir o contraer una rama del árbol, se conserva la posición de las carpetas visibles
  que permanecen en el listado. Un arrastre externo pide confirmar otro destino si el panel
  salió de la carpeta durante la preparación, aunque después vuelva a ella.
- La vista profunda aplica filtros de columna y ordena cada carpeta por separado. Las filas
  visibles son las mismas al navegar con teclado, seleccionar, arrastrar y exportar.
- F2 y el renombrado por lotes conservan la posición, el foco y la selección de los elementos
  renombrados. En el listado normal, F5 u ordenar por una columna aplica el orden actual.
- Los archivos nuevos se agregan al final por defecto y conservan esa posición al vencer el
  resaltado. La opción «Archivos nuevos al final del listado» sigue disponible en Avanzado.
- El enlace de detalle de archivos del historial de Operaciones se puede enfocar con Tab y abrir
  con Enter o espacio. Recupera el foco al cerrar el detalle si sigue siendo la misma operación.
- En vista profunda, cambios acotados de foco y selección actualizan las marcas afectadas sin
  reconstruir todas las filas; cambios de contenido o presentación usan la reconciliación completa.
- El botón «Cancelar todo» del panel Operaciones recupera el foco al cerrar su confirmación,
  siempre que ese panel continúe activo; espera a que se cierren los demás overlays.
- La vista profunda reutiliza los contadores del pie mientras no cambien sus entradas,
  selección o visibilidad, evitando recorrer el listado repetidamente.
- La vista profunda evita recorrer todas las entradas para detectar si cambió el contenido de
  sus filas, conservando la invalidación cuando se modifica o reemplaza el recorrido.
- La navegación por flechas en vista profunda evita recorrer varias veces el listado para mover
  y seleccionar una fila; conserva la identidad por ruta y el comportamiento de los rangos.
- Los arrastres externos pueden dirigirse a una carpeta de vista profunda. El destino se captura
  antes de preparar los archivos y se comprueba nuevamente; una fila o panel cambiado no se usa
  como destino supuesto.
- La compresión de vista profunda admite selecciones de distintas carpetas y conserva sus rutas
  relativas a la raíz del panel. El destino ZIP se crea exclusivamente para no sobrescribir un
  archivo creado por otro proceso después de escoger el nombre.
- La exportación del listado normal también prepara la instantánea en fragmentos y genera el
  CSV en un worker cancelable, conservando el orden y el formato de la vista. Si cambia el menú,
  la selección o el listado durante la preparación, evita guardar un resultado distinto.
- La vista profunda exporta a CSV o portapapeles las filas seleccionadas, o las visibles si no
  hay selección. La captura es incremental y el CSV se genera en un worker cancelable; el
  archivo se reemplaza solo al completar la escritura temporal.
- La transformación de texto admite lotes seleccionados en vista profunda, incluso entre
  carpetas. La vista se vuelve a recorrer al terminar o al concluir una cancelación.
- La vista profunda admite renombrar en lote elementos de distintas carpetas tras completar el
  recorrido. La vista previa identifica cada carpeta y comprueba colisiones por ruta; el foco y
  las marcas siguen los destinos realmente renombrados, incluso ante una operación parcial.
- En vista profunda se puede soltar un arrastre interno de Naygo sobre una carpeta; la ruta
  se comprueba al soltar y se conserva el flujo de confirmación y conflictos.
- La vista profunda admite selección múltiple por clic, Ctrl, Shift, teclado y rectángulo,
  con marcas ancladas a rutas y conteo propio. Copiar, cortar, borrar, duplicar, transferir,
  agregar a Bandeja, comprimir elementos de una carpeta y extraer un ZIP usan el lote profundo.
  El menú contextual conserva las rutas y las acciones no compatibles se ocultan. Una selección
  incompleta por filtros o que contiene una carpeta y su descendiente se rechaza completa.
- El Inspector, la vista previa y el cálculo de tamaño usan el foco profundo; un cambio de panel
  cierra el menú contextual para impedir que una acción reutilice rutas de otro panel.
- Al crear carpetas en vista profunda, Enter espera el resultado y el nuevo recorrido; una
  selección explícita posterior conserva prioridad sobre el foco automático.
- F2 renombra la fila enfocada en vista profunda. El editor sigue la ruta al cambiar las filas;
  al terminar, un worker vuelve a recorrer la carpeta para reflejar también los descendientes.
- En vista profunda, un clic o las flechas sitúan un cursor propio, seguido por el desplazamiento;
  Inicio, Fin y avance de página lo mueven y Enter abre el elemento enfocado. Su identidad se
  conserva por ruta al cambiar el orden; los elementos filtrados no se pueden abrir con Enter.
- El cuadro para crear o renombrar grupos y cambiar alias en Favoritos enfoca el campo de
  nombre al abrirse, permitiendo escribir y confirmar con Enter sin hacer clic adicional.
- En vista profunda se bloquea el destino de arrastre si no se acredita la fila; el doble clic
  y el clic central resuelven la fila visible, incluso con ocultos.
- La Bandeja temporal recupera el foco de su lista o botón de acciones al cerrar los diálogos,
  siempre que siga siendo el panel activo y no quede otro overlay abierto.
- Durante F2 en una lista normal, el editor sigue la ruta del archivo si cambian el orden o las
  filas. Si un listado parcial aún no contiene esa ruta, conserva temporalmente la vista y el
  borrador; al terminar la edición actualiza las filas pendientes.
- F2 repetido conserva el borrador y selecciona nombre, extensión o todo sobre el texto actual.
- Al volver a un F2 suspendido en una pestaña agrupada, Naygo muestra la pestaña y conserva el
  borrador. Si el panel navega a otra carpeta, cancela la edición; refrescar la misma la conserva.
- Si cambia el panel activo mientras F2 está suspendido por un diálogo, el otro panel acepta
  navegación; solicitar otro F2 devuelve el foco al editor pendiente sin reemplazar el borrador.
- Al cerrar el panel que contiene un renombrado F2 pendiente, se cancela esa edición y el teclado
  vuelve a quedar disponible para los demás paneles, sin confirmar un nombre tardíamente.
- Un diálogo superpuesto ya no confirma por pérdida de foco un renombrado en línea; al cerrarlo,
  el editor activo recupera el teclado. Enter y el clic deliberado fuera siguen confirmando.
- Un clic derecho sobre un elemento seleccionado conserva la selección múltiple completa;
  sobre un elemento no seleccionado la reemplaza por ese elemento. «Más opciones de Windows…»
  rechaza el lote con un aviso si faltan elementos o si pertenecen a carpetas Shell distintas,
  evitando ofrecer comandos sobre un subconjunto o una carpeta equivocada.
- Si se abre y cierra un diálogo sobre un editor de ruta, el editor del panel o de la barra
  superior recupera el foco sin reemplazar el texto ni mover la posición del cursor.
- La paleta, reintento y otros diálogos de la ventana coordinan el foco con los paneles: al cerrar
  el último, vuelve el teclado al panel activo. El detalle de operación también recibe Escape al abrir.
- Al cerrar confirmaciones de operaciones o avisos, el panel activo de archivos o árbol vuelve a
  recibir el teclado cuando no queda otro de esos diálogos abierto.
- El submenú contextual «Abrir» recibe clics al pasar el puntero y se despliega hacia la izquierda
  si falta espacio a la derecha.
- Abrir terminal o Explorador valida y solicita la carpeta capturada en segundo plano. Si la ruta
  ya no existe se informa el error sin escoger otra; una sola solicitud puede estar en curso.
- Abrir el menú contextual de la zona vacía ya no consulta el disco en la interfaz; la ruta
  del panel se conserva aunque la carpeta haya desaparecido.
- El árbol deja de recentrar la carpeta activa cuando cambia su índice sin cambiar la ruta;
  la navegación a otra ruta sigue revelándola. La validación nativa del caso OneDrive está pendiente.
- Al cerrar el cuadro de carpetas, el foco de teclado vuelve al panel de archivos o árbol activo.
  El atajo configurable de creación en el árbol usa la carpeta de su cursor, y se evita activar la
  fila anterior inmediatamente después de solicitar la creación. Aceptación instalada pendiente.
- Durante la creación y el refresco, Enter no activa una fila restaurada automáticamente. Una
  selección explícita permite continuar trabajando; Enter no queda en cola y un aviso indica la espera.
- Una selección explícita se conserva frente a resultados de la última creación y a los avisos del
  watcher asociados. Se siguen resaltando las carpetas y las llegadas externas no relacionadas
  conservan su comportamiento habitual. El seguimiento se acota a 4.096 destinos; si se excede,
  se protege conservadoramente la selección ante las llegadas hasta navegar o iniciar otra creación.
- Abrir el diálogo desde un panel Files ya no consulta el disco en la UI. El worker comprueba la
  carpeta base antes de crear y vuelve a observar la cancelación al retornar de esa consulta; el
  filesystem puede cambiar entre la comprobación y la escritura.
- Crear desde el menú contextual de árbol o breadcrumb conserva el destino capturado aunque este
  haya desaparecido: no redirige la operación al panel de archivos activo.

## [0.5.5] (build local instalada el 2026-11-08)

### Windows
- La confirmación de arrastres desde aplicaciones externas permite omitir el aviso solo durante
  la sesión o desactivarlo de forma persistente. Ambas opciones se pueden volver a cambiar en
  Configuración; los conflictos de archivos y la validación del destino siguen activos.

## [0.5.4] (build local instalada el 2026-11-08)

### Linux (experimental; aceptación nativa pendiente)
- La instancia única usa un lock por usuario y Unix socket dentro de un `XDG_RUNTIME_DIR` validado;
  las rutas llegan como bytes POSIX acotados y el listener trabaja fuera de la UI. La compilación
  cruzada pasa, pero WSL no puede arrancar en este equipo; no se anuncia el backend como validado
  hasta ejecutar la matriz nativa Ubuntu.
- El core incorpora un codec puro para `text/uri-list`, con rutas locales absolutas y bytes POSIX
  no UTF-8 preservados. Aún no conecta Nautilus/Dolphin ni habilita portapapeles de archivos.
- El core codifica y decodifica los metadatos copy/cut de Nautilus (`x-special/gnome-copied-files`)
  y el indicador de corte de Dolphin (`application/x-kde-cutselection`). Es preparación de
  interoperabilidad; el clipboard Linux aún no está integrado. La entrada está acotada a 16 MiB,
  100.000 elementos y 64 KiB por ruta.

### Plataforma Windows
- El receptor OLE usa un STA separado, conserva carpetas temporales y captura el panel de destino
  antes de consultar al origen; exige confirmar su ruta completa y permite elegir otro si cambió. Las
  preparaciones notifican progreso antes de consultar al origen y admiten solicitar cancelación.
- El destino válido de un arrastre se marca con un borde de acento, también en paneles con
  pestañas y en la bandeja temporal, sin cambiar el foco del teclado.
- El arrastre entrante no comunica un movimiento completado al origen antes de la confirmación:
  Naygo ejecuta el movimiento solicitado después de que el usuario lo aprueba. Las fuentes que
  solo admiten mover se rechazan; si solo admiten copiar, se conserva el origen.
- El historial distingue archivos, carpetas y elementos de tipo desconocido usando la información
  del plan, sin consultar el disco al presentar el detalle. Cuando hay muchas entradas evita
  construir nombres que no se muestran en el resumen.
- Los paneles auxiliares usan el fondo activo del tema sin ocultar la señal de foco. Bandeja,
  Favoritos, Vista previa y Operaciones no se duplican al abrirlos; las disposiciones previas se
  conservan. Operaciones recuerda su ubicación y puede ocultarse al terminar sin errores.
- Los errores fatales de operaciones se muestran como fallidos con su detalle, sin ofrecer un
  reintento automático cuando el estado parcial es desconocido.
- Papelera: asocia cada callback con la identidad del Shell obtenida antes de eliminar, para
  conservar recibos con rutas cortas y largas sin seguir junctions. Libera nombres COM y conserva
  UTF-16 no válido. Ya no usa el fallback clásico que solo intentaba reciclar si era posible ni
  confirma automáticamente una eliminación permanente; si no puede confirmar la identidad del
  elemento reciclado, lo informa en el historial. Consulta el nombre largo antes de reciclar
  para restaurarlo y detiene la operación si no puede obtenerlo. Validación remota y build pendientes.
- El visor agrega la opción de usar `displaycolor` de materiales básicos 3MF por objeto y cara;
  conserva los tonos uniformes y usa azul para propiedades no compatibles. La transparencia se
  aproxima sobre el fondo; texturas, extensiones de materiales y colores propietarios siguen pendientes.
- El empaquetador impide mezclar un setup previo con un portable recién generado si falta Inno
  Setup y registra en checksums solo los artefactos generados en la ejecución actual.
- El preview 3MF intenta mostrar primero la geometría compatible y recurre a la miniatura
  incorporada cuando no puede interpretarla; conserva los límites y la cancelación del lector.
  Las referencias a componentes externos aún no se interpretan: se rechazan para evitar confundir
  sus identificadores con objetos locales y mostrar una figura incorrecta.
- El pie de los paneles de archivos usa un matiz derivado del tema para distinguirlo del título,
  sin agregar campos obligatorios a los temas personalizados existentes. Sus leyendas usan el
  texto principal del tema para mejorar la legibilidad sobre ese matiz.
- Mejorado el contraste de texto en seis temas de fábrica, incluidos Dracula y Solarized Dark,
  sobre paneles, filas, selección y barra de herramientas.
- El preview STL/3MF incorpora controles para alternar tonos uniformes azul, blanco o cálido y
  vistas sólida, con bordes o en malla. Reutiliza la geometría retenida; no interpreta materiales
  propios del 3MF. El render por defecto conserva el aspecto anterior.
- La vista previa automática reconoce `.sif` como texto y agrega esa extensión a la configuración
  existente sin sobrescribir preferencias previas. La lectura de `.sh` ya estaba habilitada; un
  error «No se pudo leer» en una unidad mapeada apunta a un fallo de apertura/lectura del origen,
  que no puede confirmarse sin acceso a ese equipo.
- La lectura de texto del preview se puede ajustar entre 64 KiB y 1 MiB desde Configuración; el
  valor inicial es 256 KiB. La vista informa bytes leídos y caracteres/líneas mostrados. El worker
  sigue aislado y mantiene los límites de líneas y caracteres por línea para proteger equipos modestos.
- Al pegar, la consulta de contenido del portapapeles y la decisión de destino ahora se ejecutan
  juntas en el worker. Un proveedor externo lento de clipboard ya no bloquea el hilo de interfaz.
- Las lecturas y escrituras del portapapeles ahora pasan por un worker serial con cola acotada:
  Copiar/Cortar, pegar en la Cesta, copiar rutas/texto, exportar CSV y copiar texto de preview ya no
  acceden al clipboard desde callbacks. Los resultados actualizan el indicador de corte después de
  confirmar la escritura; los errores se registran y muestran sin bloquear la UI.
- La asociación entre rutas de origen, resultados parciales y recibos de Papelera compara UTF-16
  ordinal directamente. Nombres distintos con secuencias sustitutas inválidas ya no se fusionan al
  convertirlos a texto de reemplazo; se conserva la comparación sin distinción de caja y con `/` o `\`.
- La búsqueda de recibos reconstruidos compara también el origen del elemento del Shell con las
  reglas de ruta de Windows; diferencias de caja o separadores ya no impiden encontrar el elemento.
- Guardar temas personalizados se hace de forma atómica en el worker, evitando que un fallo de
  escritura deje un JSON truncado; borrar y actualizar el catálogo también permanecen fuera del hilo UI.
- Linux incorpora un backend inicial de Papelera FreeDesktop con recibos exactos para deshacer,
  nombres no UTF-8, destinos por filesystem y rechazo de rutas de Papelera inseguras. La validación
  de runtime Ubuntu y la matriz completa de permisos, conflictos y fallos parciales siguen abiertas.
- La enumeración de unidades y la consulta USB pasan a workers; actualizar la tira o construir/restaurar
  árboles ya no llama a Win32 desde la UI. El árbol conserva ramas expandidas de unidades que siguen
  conectadas y reconcilia las raíces cuando cambia el hardware.
- La expulsión segura reenumera y valida la unidad en un worker antes de actuar; la confirmación,
  liberación de watchers, actualización de paneles y resultado visible siguen coordinados por la UI.
- Linux enumera desde `/proc/self/mountinfo` los puntos de montaje de sistemas de archivos y red,
  conserva sus rutas POSIX en bytes y omite pseudofs de la tira rápida. Los tipos desconocidos no
  ofrecen expulsión. La integración compila cruzada; la aceptación nativa Ubuntu y detección de
  removibles siguen pendientes.

## [0.5.3] — 2026-10-19

### Usabilidad
- El doble clic nativo de Slint recibe Ctrl/Shift del gesto actual del mouse. Si un modal o un
  arrastre pierde el evento de liberación de Ctrl, el siguiente doble clic normal navega en el
  panel actual en vez de abrir accidentalmente la carpeta en otro panel.

### Plataforma
- El callback y los enums de la bandeja Linux usan ahora los tipos exactos de GLib 2.88 (`GUnixFDSourceFunc`, `GIOCondition` y `GConnectFlags`), contrastados con los headers de Ubuntu 26.04.
- El footer Linux consulta mediante `statvfs` el volumen de la carpeta abierta. La consulta ocurre en un worker; la caché queda acotada a 128 carpetas y ocho consultas simultáneas para evitar crecimiento o ráfagas al recorrer montajes lentos.

### Operaciones de archivos
- Renombrar y renombrar por lotes publican cada destino sin reemplazo atómico. Si otro proceso
  crea el nuevo nombre durante la operación, Naygo conserva el origen y el archivo externo; los
  cambios de mayúsculas/minúsculas siguen funcionando en Windows.
- «Renombrar antiguo» aparta el destino con publicación atómica sin reemplazo; si otro proceso
  ocupa el nombre de respaldo elegido, la operación falla conservando intactos el destino original,
  el archivo entrante y el archivo externo.

### Rendimiento
- El listado reutiliza la misma `PathBuf` para filtrar nombres internos y construir la fila, evitando
  materializar una segunda ruta completa por entrada. La medición de disco local no fue concluyente.

### Usabilidad
- Los botones compactos de la bandeja temporal, las operaciones y las opciones de carpeta perdida
  exponen su acción accesible y activación por teclado mediante los mismos callbacks visuales; los
  controles deshabilitados siguen protegidos. Maximizar/cerrar panel y las categorías de ajustes
  también anuncian y ejecutan sus acciones por UI Automation y teclado.
- Los controles de «Subir carpeta», recientes y menús de contexto/filtro declaran rol, nombre y
  acción accesibles ligados a sus callbacks visuales. Las filas de tipos en el filtro informan su
  estado marcado.
- Las filas de los paneles de archivos se anuncian como elementos seleccionables, con nombre, tipo,
  estado e índice; su acción predeterminada abre el elemento usando el flujo de activación existente.
  «Subir» en la fila `..` se anuncia con su acción, y las acciones del Inspector para calcular tamaño,
  copiar y quitar la marca de procedencia exponen nombres y acciones para lectores de pantalla.
- Al abrir o confirmar el modal de nuevas carpetas, Naygo limpia modificadores cuyo evento de
  liberación pudo quedar dentro del diálogo. Además, los clics sincronizan Ctrl/Shift desde el
  gesto real antes de resolver un doble clic; un doble clic normal ya no hereda Ctrl ni abre una
  carpeta en otro panel por accidente.
- Los botones personalizados de la barra principal y de unidades ahora exponen a UI Automation y
  lectores de pantalla su rol, nombre y acción; el control de expulsión de unidades extraíbles
  queda anunciado por separado.
- El editor seleccionable de texto del preview tiene ahora un nombre accesible localizado para
  lectores de pantalla. La etiqueta identifica el control sin usar el contenido ni la ruta del archivo.
- El campo de nombre compartido por los diálogos de crear, renombrar y comprimir ahora expone como
  nombre accesible el mismo propósito localizado que muestra su título.
- Las acciones del preview, los resultados de Ctrl+P y el árbol de carpetas declaran roles, nombres
  y acciones accesibles. La paleta anuncia la etiqueta visible y el atajo, nunca su payload; las
  filas del árbol activan la navegación existente.
- Los campos editables de configuración, búsqueda, favoritos, recetas, consultas guardadas y diálogos
  ahora declaran nombres accesibles explícitos. Los textos de entrada y las rutas siguen siendo
  privados; las etiquetas identifican el propósito del control.
- El selector de Espacios ofrece acceso a los espacios recientes; Naygo conserva hasta diez
  referencias en `settings.json` y las carga con el worker de inicio, sin explorar carpetas.
  Si el espacio actual está limpio, el seleccionado se aplica al terminar de leerlo; si hay cambios,
  Naygo abre la revisión existente y exige guardar, descartar o cancelar antes del cambio. Limpiar
  recientes solo elimina las referencias, nunca los archivos `.naygospace`.
- La barra de herramientas agrupa navegación/ruta, búsqueda y visibilidad, paneles,
  acciones, unidades y configuración; la ruta queda junto a los controles de navegación,
  Configuración al extremo derecho y separadores con más aire para distinguir grupos.
- Espacios tiene ahora un acceso propio separado de Disposiciones. En ventanas angostas la barra
  conserva navegación, ruta, búsqueda, favoritos, Espacios y Disposiciones; las acciones secundarias,
  unidades y Configuración pasan a «Más» en la misma fila.
- El menú de favoritos de la barra muestra a la derecha la ruta abreviada de cada carpeta,
  con texto atenuado, para identificar la unidad y ubicación antes de navegar.
- Al guardar un espacio por tarea se puede elegir entre Favoritos globales compartidos o una lista
  propia guardada dentro del archivo .naygospace. Los espacios v1 siguen usando Favoritos globales.

### Portabilidad POSIX
- Se prepararon avisos Linux separados para el runtime Ayatana AppIndicator GLib, incluyendo el
  texto GPL-3 completo, atribuciones, hashes y procedencia autenticada. Los avisos Windows ahora se
  identifican como tales; la revisión e inventario final Linux siguen pendientes de validación nativa.
- En Linux, abrir un archivo con Enter o doble clic usa `xdg-open` con la aplicación predeterminada
  del escritorio. Naygo pasa la ruta absoluta como un único argumento sin shell, conserva los bytes
  POSIX y no canonicaliza symlinks; el entorno de escritorio puede delegar la apertura en un portal.
  La operación de «Abrir con» y las terminales configurables siguen pendientes para Linux.
- En Linux no se ofrece la acción Windows «Ejecutar como administrador» para archivos `.exe` o
  `.com`; Naygo no la sustituye por una invocación silenciosa de `sudo`.
- Las rutas no UTF-8 ahora se preservan de forma reversible en favoritos, cestas y referencias de
  espacios de trabajo, búsquedas guardadas y puntos de comparación. Las rutas UTF-8 conservan el
  formato JSON existente; el lector acepta cadenas antiguas y rechaza codificaciones etiquetadas
  desconocidas o mal formadas. La representación visible sigue escapada y nunca reconstruye la ruta.
- El backend de fuentes Linux carga Fontconfig dinámicamente mediante Fontique; el check cruzado de
  la UI ya no requiere `pkg-config` ni headers Linux. Si falta `libfontconfig.so.1`, Fontique usa su
  fallback de fuentes. Runtime y escritorio nativos aún requieren validación en Ubuntu.

### Preview de modelos 3D
- En STL/3MF, los arrastres horizontales y verticales orbitan sobre los ejes de la cámara aunque
  el modelo ya esté inclinado. El rasterizador calcula los pesos de triángulo incrementalmente por
  fila y píxel; una medición sintética release de 96.800 triángulos mostró cerca de 30 % menos
  tiempo de raster en este equipo. La carga y el raster siguen cancelables y fuera del hilo de UI.

### Apariencia en Windows
- Se puede activar opcionalmente el uso de iconos asociados por Windows para archivos. Está
  desactivado por defecto; las consultas se hacen en un worker, por extensión (sin abrir archivos),
  con caché acotada a 512 tipos y fallback a los iconos habituales de Naygo. Las filas se refrescan
  en una tanda al terminar las consultas pendientes para evitar reconstrucciones por resultado.

### Bandeja del sistema y cierre
- «Cerrar a bandeja» ahora requiere una vía de retorno activa (bandeja o atajo global registrado).
  Si ambos fallan o no están disponibles, cerrar la ventana guarda la sesión y termina Naygo en
  vez de dejar un proceso oculto e inaccesible; esto también mantiene segura la ruta Linux, donde
  el atajo global aún no está implementado.
- El worker de bandeja Linux conserva el source GLib hasta salir del loop antes de retirarlo, para
  evitar que un cierre por HUP/EOF/error lo destruya en el callback y vuelva a quitar el mismo ID.

### Windows — operaciones de archivos
- Si falla la enumeración de una carpeta durante la planificación de copiar/mover, Naygo cancela
  antes de ejecutar la transferencia y señala el origen afectado; ya no descarta errores individuales
  de `ReadDir` y crea un plan incompleto.
- Corregido un cierre inesperado al soltar desde 7-Zip: el tick ahora libera el controlador antes
  de sincronizar filas y layout. El archivo sigue su flujo normal de copia en segundo plano.
- La columna **Extensión** y su filtro ahora agrupan todas las carpetas como **Carpeta**, aunque el
  nombre incluya puntos (por ejemplo, `1.The Buddha` o `2.3DBenchy`). Los archivos sin extensión
  siguen en su categoría propia; ordenar ascendente/descendente y exportar el listado respetan el
  tipo de carpeta. Los elementos `Other` conservan la extensión cuando existe.
- Las copias se escriben primero en un temporal junto al destino y sólo se publican al terminar.
  Cancelar o fallar durante la copia conserva tanto el origen como cualquier versión anterior del
  destino; la publicación sin sobrescritura también rechaza un destino creado durante la copia.
  En el fallback de movimiento entre volúmenes, el origen se retira sólo después de publicar.
  Al mover una carpeta se procesan primero los descendientes y luego se retiran únicamente sus
  directorios vacíos; carpetas con archivos omitidos, fallidos o cambios concurrentes se conservan.
  El movimiento rápido de archivos recibe el renombrado no-clobber desde `platform`; en Windows
  usa `MoveFileExW` sin flags de reemplazo ni copia entre volúmenes, así un destino creado entre la
  planificación y el rename se conserva y el motor mantiene su fallback cancelable cross-volume.
  El fallback nativo autónomo del core sigue siendo best-effort en Windows.
  Se conserva el modo POSIX del archivo copiado. Se validó el adaptador con pruebas Win32 y las
  regresiones de flujos UI; el gate completo pasó y la distribución Windows 0.5.2 fue regenerada.
  Al elegir Reemplazar una carpeta, el motor prepara el árbol completo en un temporal junto al
  destino y lo publica sólo después de terminar. Cancelar/fallar durante la preparación conserva
  el árbol anterior; si falla la publicación intenta restaurarlo y mantiene un respaldo recuperable
  cuando otra ruta ocupa el nombre. En Move retira el origen sólo tras publicar y revalidar el
  contenido copiado. La publicación de directorios en Windows usa dos renames y no es un intercambio
  atómico ante crash; requiere espacio para staging. La aceptación manual y limpieza de un respaldo
  retenido siguen pendientes cuando haya un error de permisos o colisión externa. Cada reemplazo
  ahora persiste un registro antes de cambiar rutas y deja una marca en el árbol staged; al reiniciar,
  listar la carpeta padre restaura el árbol anterior si aún no se publicó el nuevo, o termina de
  limpiar el respaldo si ya se publicó. La recuperación valida sentinels y componentes de ruta,
  respeta cancelación y no pisa destinos concurrentes. Se probaron cierres de proceso justo después
  de cada rename en un proceso hijo; no se afirma durabilidad ante pérdida de energía.

### Windows — accesibilidad
- Las listas de archivos exponen filas seleccionables con nombre, tipo, estado e índice accesibles; la fila `..` se anuncia como «Subir». El Inspector anuncia las acciones de calcular tamaño, copiar y quitar la marca de procedencia. Estas acciones reutilizan los callbacks de los controles visuales. La aceptación con Narrador/UI Automation sobre la distribución queda pendiente.
- Se habilitó la exportación del árbol de controles Slint a las APIs de accesibilidad del sistema
  para W-13, y se añadió `scripts/inspect-naygo-uia.ps1` para comprobar de forma repetible que
  la ventana exponga controles UI Automation. Esta comprobación estructural no sustituye una
  sesión real de Narrador ni la aceptación manual de W-13. Se regeneró el inventario Windows de
  avisos de terceros a 404 paquetes; AccessKit y sus dependencias Windows son MIT/Apache-2.0.
- Las pestañas de panel ahora exponen roles `tab-list`/`tab`, estado seleccionado, nombres localizados
  y acción accesible para activar/cerrar. Con foco en la barra, ←/→ recorre sin cambiar de panel;
  Enter/Espacio activa la pestaña y un borde indica el foco. La prueba headless cubre navegación,
  límites y activación; Narrador y orden de foco siguen pendientes de aceptación manual.

### Linux — core en preparación
- Importar una configuración entre plataformas conserva los ajustes compartidos y omite con aviso localizado las rutas de inicio y recientes incompatibles, el autoinicio y el atajo global cuando Linux aún no los implementa. Los keybindings portables se mantienen; el pack actual no contiene preferencias de terminal.
- L-02 parcial: los nuevos sets de íconos y PNG de usuario usan `XDG_DATA_HOME/naygo/icons`;
  los catálogos y exportaciones consultan también la ubicación antigua bajo XDG config y prefieren
  data cuando hay duplicados. Los imports de packs separan PNG (data) de JSON (config), y no migran
  ni borran archivos existentes. En Windows ambos directorios siguen coincidiendo y las rutas
  portables no cambian. Pasan 13 tests core y 8 tests de packs UI; el check/Clippy Linux del core
  pasa. Se regeneró ZIP/setup Windows bajo supervisor (1.408 tests de workspace); quedan el check de
  UI y la ejecución nativa Linux. Esto no anuncia Linux disponible.
- L-02 parcial: el arranque resuelve XDG sin I/O; Linux guarda configuración bajo
  `XDG_CONFIG_HOME` y logs bajo `XDG_STATE_HOME`, crea directorios desde workers y toma Home de
  `$HOME`. El inicio, la recuperación de rutas perdidas y los paneles de respaldo ya resuelven
  Home mediante la preferencia del usuario y el entorno de plataforma, sin caer en `C:/` en Linux.
  Windows conserva la configuración portable junto al EXE. Los tests dirigidos pasan;
  falta compilación y ejecución nativa Linux. El helper privado de ocupación de Papelera se limita
  a Windows/tests para mantener limpio Clippy del target Linux. Esto no anuncia una versión Linux disponible.
- El core valida nombres con reglas POSIX en builds Unix: backslash, espacios y puntos finales se
  conservan; `relative_components` sólo interpreta `/` como separador. `dedup_name` preserva bytes
  no UTF-8 al elegir un nombre de conflicto. El plan de duplicados también crea nombres ` - copia`
  con componentes nativos y conserva bytes inválidos al resolver colisiones. Esto no habilita UI ni
  operaciones Linux: falta compilar y ejecutar la edición en un entorno Linux nativo.
- La compresión ZIP de core conserva el backslash como carácter literal en nombres POSIX. Los
  componentes de ruta que no sean UTF-8 se rechazan antes de crear o truncar el archivo destino, en
  vez de sustituirse silenciosamente. Los dos tests Unix están compilados para Linux; falta correrlos
  en un host Linux nativo. Se regeneró la distribución Windows con gate completo y build supervisado;
  hashes y firma pendiente constan en `docs/evidencia/VALIDACION-BUILD-2026-10-15.md`. Esto no habilita
  operaciones Linux.
- Las plantillas conservan rutas fijas como `PathBuf` y rechazan explícitamente una ruta POSIX no
  UTF-8 antes de cambiar el catálogo, ya que el JSON vigente sólo representa texto. La UI muestra el
  motivo en diez idiomas; las rutas UTF-8 conservan el JSON existente. Gate completo y distribución
  Windows supervisada pasan. Esto todavía no habilita UI ni operaciones Linux.
- El workspace mantiene su JSON histórico para rutas UTF-8 y codifica rutas POSIX no UTF-8 en una
  forma etiquetada/versionada reversible; el fingerprint de sesión compara bytes nativos y evita
  confundir rutas distintas por texto sustituto. Los tests Windows y el check cruzado compilan; falta
  el round-trip nativo Linux. Esto no anuncia compatibilidad Linux ya disponible.
- El inicio usa `args_os()` para que una carpeta POSIX con bytes no UTF-8 no haga panic antes de
  abrir Naygo. La ruta se conserva en `PathBuf` y se escapa al construir avisos; flags y valores de
  tema/plantilla siguen siendo UTF-8. Los tests POSIX compilan en check/Clippy cruzados; falta su
  ejecución Linux nativa. El gate Windows y el build supervisado pasan; artefactos y hashes en
  [`docs/evidencia/VALIDACION-BUILD-2026-10-15.md`](docs/evidencia/VALIDACION-BUILD-2026-10-15.md).
- L-01A: el listado, el árbol y las búsquedas de core muestran bytes POSIX no UTF-8 como `\\xNN`,
  y duplican el backslash literal para que no se confunda con un escape. Buscar por el mismo texto
  visible encuentra el nombre original; la ruta operativa sigue en `PathBuf`. El check y Clippy
  cruzados compilan los tests Unix; falta ejecutarlos en Linux nativo.
- El inventario L-00 confirma en Ubuntu 26.04 el runtime GLib 2.0.1-1build1, sus dependencias directas
  (libc y GLib >= 2.80), soname `.so.2` y licencia GPL-3 del C runtime según `debian/copyright` de la
  fuente hash-verificada. No habilita la bandeja ni cierra L-00; faltan binding/degradación, notices
  del paquete binario y pruebas Linux nativas.

### Windows — rendimiento y CI
- W-10C registra los lotes append-only del streaming y extiende el modelo Slint solo cuando la
  vista demuestra que las filas previas siguen siendo un prefijo idéntico. Así convierte y agrega
  únicamente las filas nuevas; inserciones que cambian el orden, refreshes y mutaciones conservan
  la reconciliación existente. Tres corridas release headless midieron 21,279 ms de mediana al
  añadir una fila a 100k, frente a 561,367 ms en el harness previo. Gate y distribución 0.5.2
  supervisados pasan; ZIP, setup y EXE sin firma Authenticode y sus hashes están en
  `docs/evidencia/VALIDACION-BUILD-2026-10-16.md`.
- W-07 añade spans opt-in para duración de callbacks de teclado, navegación por filas y ordenamiento.
  No capturan entradas ni rutas; separan el callback del tick/renderer y no sustituyen las mediciones
  de interacción extremo a extremo.
- Restaurar desde Papelera detecta entradas reparse ocupadas cuyo destino desapareció (junctions o
  symlinks colgantes); sólo `NotFound` representa ausencia y errores de metadata como
  `PermissionDenied` detienen la operación sin recibos falsos ni fallback inseguro. La regresión
  tiene pruebas Windows dedicadas; gate completo y distribución 0.5.2 regenerada con hashes
  verificados. Aceptación manual y runner remoto siguen pendientes.
- La captura pasiva W-07 muestrea el proceso raíz y sus descendientes durante cada ventana, registra
  identidades observadas y picos de recursos para detectar lectores breves de preview; el intervalo
  configurable y la sobrecarga/limitaciones quedan documentados.
- CI, benchmark y release fijan las acciones de terceros a SHA completos verificados para
  `actions/checkout`, `actions/upload-artifact`, `Swatinem/rust-cache` y `dtolnay/rust-toolchain`.
  CI comprueba que esos pins sigan siendo inmutables, exige digest SHA-256 en acciones Docker y limita
  explícitamente el token a `contents: read`; la release mantiene `contents: write` para publicar.
  CI prueba también las guardas de identidad y estado Authenticode de W-14 con certificados
  sintéticos. No se publicó ni ejecutó.
- La sincronización de filas Files compara el contenido visible de `RowData` y sus celdas, no la
  identidad de los modelos anidados que Slint crea en cada conversión. Esto evita que una sola alta
  emita 100.000 eliminaciones y 100.001 inserciones. El watcher ahora propaga deltas para
  modificaciones estables y `sync_rows` construye solo las filas afectadas; en tres mediciones
  headless a 100.000 filas, modificar una fila bajó de 353,568 ms a una mediana de 31,874 ms (~91 %).
  El append tuvo mediana de 403,996 ms frente a la muestra previa de 366,762 ms; requiere una
  comparación controlada antes de atribuir esa variación al cambio. Gate Windows completo y build
  supervisado pasan; los nuevos hashes están en la validación 2026-10-15. Falta validar
  interacción/renderer real.
- La Papelera de Windows ya conserva los recibos de los elementos reciclados si falla otro ítem
  del mismo lote; el resumen señala cada origen fallido por separado y mantiene disponible su
  deshacer. Cada fallo se asocia al índice del origen y a su ruta para admitir entradas relativas.
  El fallback del Shell clásico se ejecuta por ruta y no se activa al cancelar.
- El resumen parcial tiene una prueba UI que verifica atribución por índice cuando la entrada es
  relativa y el fallo trae una ruta absoluta.
- El envío a Papelera convierte rutas a absolutas sin `canonicalize`, para que un symlink o
  junction se recicle como enlace y no se resuelva hasta su destino. Un test de junction real
  verifica reciclaje, restauración y conservación del contenido destino. Pasaron 5/5 tests
  dirigidos de Papelera, 1.389 tests del workspace, Clippy `-D warnings`, formato y checks cruzados
  Windows de platform/UI. La distribución 0.5.2 se regeneró bajo supervisor y sus hashes se
  verificaron en `docs/evidencia/VALIDACION-BUILD-2026-10-15.md`.
- Se añadió `scripts/capture-w07-process.ps1` para recoger en JSON memoria, CPU, handles y threads
  del proceso Windows en ventanas configurables, más los mapeos SMB cuando están disponibles. No
  interactúa con Naygo ni sustituye las métricas internas opt-in o la matriz real de navegación.
- Nueva observación pasiva de 90 s de la instancia instalada tras el reinicio: 41,6 MiB working set,
  40,1 MiB privados, 349 handles, 17 threads y sin mapeos SMB. No hubo interacción ni control de
  inactividad; la muestra no cierra W-07. Registro en `docs/BENCHMARKS.md`.
- La captura opt-in separa el costo de sincronización de filas Slint en firma, construcción,
  conversión y actualización del modelo estable; sigue pendiente recopilar muestras de uso real.
- Se repitió tres veces el benchmark sintético W-07 en Windows 10 sobre el mismo Ryzen 7 1700X.
  Las medianas a 100.000 filas variaron +1,0–9,4 % frente a la base del 13 de octubre, por debajo
  del umbral orientativo de 15 %. Esto no mide la UI completa ni cierra W-07; resultados en
  `docs/BENCHMARKS.md`.
- Se volvió a verificar el gate completo Windows y se regeneraron portable ZIP e instalador 0.5.2
  bajo el supervisor de memoria; ambos siguen sin firma Authenticode y sus hashes están en
  `docs/evidencia/VALIDACION-BUILD-2026-10-14.md`.
- El restore de Papelera usa primero el nombre de parsing capturado por `PostDeleteItem` y ahora
  difiere por completo la enumeración de la carpeta virtual hasta necesitar el respaldo. Esto cubre
  runners sin enumerador Shell. El caché de hasta 1.024 identidades ahora expulsa FIFO para conservar
  los recibos más recientes y refresca el orden cuando se reemplaza una ruta. El round-trip integrado
  inyecta un enumerador fallido y confirma cero llamadas para recibos directos; otra prueba cubre
  el error explícito del respaldo para recibos reconstruidos. También pasan la prueba FIFO y el gate
  local; el build 0.5.2 final está verificado. El ZIP, el setup y sus hashes coinciden;
  queda correr GitHub Actions en Windows Server 2025.
- Se regeneraron los artefactos 0.5.2 después de la corrección de Papelera. ZIP e instalador siguen
  sin firma; hashes y límite de memoria constan en `docs/evidencia/VALIDACION-BUILD-2026-10-14.md`.

### Distribución
- El build supervisado aísla los módulos PowerShell 7 heredados al lanzar Windows PowerShell 5.1.
  Esto resuelve el conflicto de `ExtendedTypeData` que impedía cargar la verificación Authenticode;
  la regeneración de W-10B terminó correctamente con ese entorno.
- El README y las próximas notas de release enlazan la política con el rótulo requerido “Code
  signing policy”. La única release pública existente, `v0.3.0`, aún no contiene el enlace; el
  repositorio local no modifica releases ya publicadas.
- Preparado el empaquetado para firmar/verificar `naygo.exe` antes de crear portable/setup y
  firmar/verificar el instalador final. El workflow puede enviar ambos artefactos a SignPath
  Foundation; W-14 sigue abierto hasta que aprueben el proyecto, se configure la cuenta y se
  complete una ejecución real. La verificación remota exige estado `Valid` y publicador
  `SignPath Foundation` en ambos artefactos, y conserva en el log los datos del certificado. El build
  local aborta si detecta una firma Authenticode inválida;
  sin certificado sólo acepta archivos `NotSigned` o con firma `Valid`. La distribución 0.5.2
  existente permanece sin firma.
- Las configuraciones SignPath validan ahora `ProductName=Naygo` y `ProductVersion` contra la
  versión de Cargo que el workflow pasa como parámetro. Se añadió un borrador enlazado desde README
  con responsabilidades, privacidad, alcance y estado pendiente; aún debe revisarse/publicarse y
  la solicitud OSS debe ser aceptada antes de distribuir artefactos firmados. Inno Setup incluye
  padding al final de los campos de texto PE del instalador; falta confirmar que SignPath lo normalice
  al evaluar sus restricciones en la primera solicitud real.

### Linux (sin publicar)
- Nicolás aprobó conservar la bandeja en la primera alfa y aceptar GTK 3/AppIndicator. La revisión
  confirma GTK 3 LGPL-2.1-or-later y wrappers Rust MIT/Apache; quedan pendientes el copyright y los
  notices del paquete Ubuntu concreto. Hallazgo adicional: `libappindicator-sys 0.9.0` hace `panic!`
  al inicializar si no encuentra biblioteca AppIndicator, por lo que Linux debe detectar/desactivar
  esa capacidad o declarar la dependencia en el paquete antes de exponerla.
- Nicolás autorizó una excepción sólo para Linux para GTK LGPL, con enlace dinámico y notices; no
  cambia la política de Windows ni otras dependencias. Queda revisar el paquete Ubuntu exacto.
- El 15 de octubre Nicolás autorizó distribuir la edición Linux de la alfa bajo GPL-3 si la
  migración al backend GLib lo requiere; Windows mantiene MIT. Falta cerrar derechos/contribuciones,
  fuente correspondiente, notices y validación del paquete; el trabajo Linux sigue pospuesto por
  prioridad Windows.
- La consulta del catálogo oficial encontró el runtime GLib de Ayatana en Ubuntu 26.04, mientras
  Noble 24.04 muestra la implementación GTK antigua. Nicolás fijó Ubuntu 26.04 LTS x86_64 como
  mínimo de la alfa; no habrá backport a Noble en esta fase. Validación de entorno/licencias y matriz
  de escritorios siguen pendientes; fuentes y alcance en el
  [plan Linux](docs/plans/2026-10-13-linux-ubuntu-luna.md).
- El parser compartido de ruta ahora conserva en POSIX espacios iniciales/finales, comillas y
  backslash, y no aplica el límite de 32.767 unidades UTF-16 de Windows. Esto es un subpaso de L-01A;
  la UI Linux y sus operaciones aún no están habilitadas.
- La planificación de copy/move y la guarda previa a borrar comparan igualdad y pertenencia de
  rutas con las reglas de cada sistema: Windows conserva su comparación case-insensitive; Unix
  distingue mayúsculas, componentes y bytes nativos. Esto permite planificar operaciones entre
  directorios POSIX `A` y `a` sin confundirlos; no habilita por sí solo las operaciones Linux.
- Las claves de identidad léxica usadas por guards de rename/duplicate/undo, sync, task spaces,
  búsquedas guardadas, devolución de selección, cesta, planificación de entregas y radar de destinos
  preservan case y bytes de ruta en Unix. El plan de entregas detecta solapamientos por componentes.
  Windows conserva el criterio previo. No implica que las operaciones Linux estén habilitadas ni
  resuelve symlinks o transporte de bytes arbitrarios por la UI.
- El preview de renombrado por lotes conserva nombres UTF-8 POSIX válidos y muestra bytes no UTF-8
  escapados, marcando esas filas como no editables para evitar que un nombre se sustituya
  silenciosamente por texto `U+FFFD`. La UI general y los formatos serializados todavía requieren
  una política común de transporte para rutas con bytes arbitrarios.
- L-01A: las propuestas de nombres de grupo para entregas muestran bytes POSIX no UTF-8 como `\xNN` mediante la
  representación compartida de rutas; así no convierten silenciosamente el nombre de origen en
  `U+FFFD`. Un test Unix diferencia bytes inválidos de backslashes literales; compila en el check
  cruzado Linux, pero requiere ejecución nativa.
- `naygo-core` y `naygo-platform` pasan `cargo check --tests` cruzado a Linux y Clippy con
  `-D warnings`; los stubs explicitan que espacio, carpetas conocidas y Papelera no están disponibles.
  Los recursos/helpers propios de Windows ya no generan warnings al compilar la variante Linux.
  La suite Windows, Clippy, formato y diff pasaron, y se regeneró la distribución 0.5.2 bajo supervisor;
  los hashes figuran en `docs/evidencia/VALIDACION-BUILD-2026-10-14.md`. Build y ejecución nativos Ubuntu siguen
  pendientes.
- La distribución Windows 0.5.2 se volvió a generar después de los cambios de parser e identidad de
  rutas: el build supervisado
  terminó dentro del tope de 12 GiB. EXE y setup siguen sin firma Authenticode; hashes y límites en
  `docs/evidencia/VALIDACION-BUILD-2026-10-14.md`.

### CI
- El test de ida/vuelta de Papelera vuelve a ejecutarse en CI. El runner Windows no refrescaba de
  forma fiable la enumeración virtual del Recycle Bin y tampoco tenía disponible el verbo de menú
  `undelete`; ahora el callback `PostDeleteItem` conserva el `IShellItem` recién reciclado y la
  restauración prioriza `IFileOperation::MoveItem`, con las rutas anteriores como respaldo. El test
  comprueba que Shell entregó un elemento reciclado y lo restaura a su ruta temporal. Pasó aislado y
  en el gate local completo (1.381 tests aprobados, 6 ignorados; Clippy limpio); falta el run remoto
  para confirmar el comportamiento en Windows Server 2025.

### Rendimiento
- La inspección de canvas SVG ahora examina los bytes de la etiqueta raíz sin crear dos copias
  temporales del documento completo. El máximo de entrada y de bitmap renderizado no cambia.
- El preview ZIP/TAR/TAR.GZ limita registros e índice ZIP, bytes leídos/comprimidos/expandidos,
  rutas internas y suma de tamaños. Mantiene hasta 500 filas, sin extraer contenido; los límites
  conservan una salida parcial o muestran el aviso de recursos existente. Suite workspace, Clippy
  y distribución supervisada pasaron; hashes en `docs/evidencia/VALIDACION-BUILD-2026-10-13.md`.
- El preview PDF carga el documento una vez, obtiene las páginas y reutiliza el parser para extraer
  texto con el formato previo. Un writer detiene la extracción al llegar a 8.000 caracteres y el
  lector recorre hasta 500 páginas de contenido; conserva el aislamiento, timeout y cancelación
  existentes. No renderiza páginas. Suite completa, Clippy y build supervisado pasaron; hashes de
  distribución registrados en `docs/evidencia/VALIDACION-BUILD-2026-10-13.md`.
- El acceso cacheado a índices de vista comparte un `Arc<[usize]>` con el render y la comparación
  de filas, sin copiar el vector entero en cada hit. En el microbenchmark a 100.000 filas bajó de
  0,021924 ms con copia a 0,000061 ms compartido; el resultado no mide el frame completo. Suite
  workspace, Clippy global, formato, diff y Graphify pasaron. La distribución 0.5.2 se regeneró
  bajo supervisor y sus hashes coinciden con el manifiesto; evidencia y límites en
  `docs/BENCHMARKS.md` y `docs/evidencia/VALIDACION-BUILD-2026-10-13.md`.
- Files, árbol y el diagnóstico de carpetas comparten un máximo de ocho workers. Cuando no hay
  plaza, Files conserva sólo la última ruta por panel, el árbol deduplica ramas y el probe conserva
  el último ámbito. Los permisos se liberan al terminar el hilo; los probes de navegación consultan
  sólo el panel pedido y descartan revisiones obsoletas.
- El listado ahora usa un canal acotado de 1.024 entradas. Si la UI deja de drenar, el worker
  espera con reintentos cancelables sin un `send` bloqueante; el resultado terminal usa un canal
  aparte y se entrega después de las filas anteriores. Las suites core/UI, Clippy y build
  supervisado pasaron. El tick comparte 1.024 filas/3 ms entre paneles y árbol, con cuotas y
  rotación entre listados. Suite completa, Clippy y distribución supervisada pasaron; la comparación
  de latencia y tiempo total continúa pendiente.
- Agregadas métricas locales opt-in (`NAYGO_PERF_METRICS=1`) para tick, actualización de UI,
  listado y construcción de previews. La cola y las muestras están limitadas; el event loop usa
  envío no bloqueante. El log al cierre contiene solo tipos estáticos y duraciones, sin rutas ni
  nombres de archivo. La distribución 0.5.2 se regeneró bajo supervisor; hashes y limitaciones
  figuran en `docs/evidencia/VALIDACION-BUILD-2026-10-13.md`. La matriz de rendimiento W-07 continúa pendiente.
- Los mismos logs opt-in informan inicio, término, rechazos, trabajos activos y pico simultáneo
  de workers de preview y validación de rutas, usando los permisos reales que limitan esos hilos.
  El worker serial de packs también registra envíos, rechazos, espera de cola y duración. Una prueba
  del cierre integrado verifica el drenaje de muestras antes de unir al colector. Las mediciones
  reales de rendimiento siguen pendientes.

### Corregido
- Si el tope de 64 KiB del preview cae dentro de un carácter UTF-8/UTF-16, se omite sólo la unidad
  incompleta del final; el resto del archivo conserva su decodificación correcta.
- La ventana ya no explora temas ni sets de íconos de usuario durante su construcción. Arranca con
  assets embebidos y aplica los catálogos externos al recibir la respuesta del worker. Lecturas de
  PNG externos, packs, copia de íconos, guardado/borrado de temas, logging ordinario, verificación
  de pegado y reintentos de carpetas perdidas corren fuera de los callbacks de UI.
- Settings en el arranque conservan el ID de un set de íconos propio sin consultar el directorio;
  la resolución se completa al aplicar el catálogo cargado por el worker.
- Los listados distinguen éxito completo, cancelación, fallo y lectura parcial. Un resultado
  incompleto ya no actualiza snapshots de visitas ni recientes; el fallo del worker cierra el
  polling y muestra un aviso. Permisos y errores de red no se confunden con carpetas ausentes.
- El resaltado de cambios de visita consulta rutas completas una sola vez por comparación;
  archivos homónimos de otra carpeta ya no reciben una marca falsa.
- Los snapshots de visita conservan solo ruta, tipo, tamaño y modificación, con LRU y límites
  provisionales de 32 MiB estimados / 100.000 entradas. La expulsión inicia una comparación nueva
  y no se presenta como eliminación.
- El nombre inicial del diálogo de renombrado de conflictos se calcula sin consultar el disco en
  el hilo de UI; el motor mantiene la revalidación y desambiguación al ejecutar.
- La preconsulta de colisiones de arrastre ahora corre en un worker acotado. Los errores de acceso
  no se tratan como destino libre, el staging vive hasta el resultado y el motor revalida al
  ejecutar; copiar/mover ya no consulta `exists()` desde el controlador de operaciones.
- Generada nuevamente la distribución 0.5.2 con W-01–W-06C; ver checksums y límites en
  [validación del build del 13 de octubre](docs/evidencia/VALIDACION-BUILD-2026-10-13.md).
- Los cambios de ajustes, atajos y sesión se coalescen por archivo en un worker JSON único;
  al salir, Naygo espera las escrituras finales fuera del hilo de UI con plazo acotado.
- La carga inicial de settings, idioma, atajos, sesión, favoritos y plantillas corre en un worker;
  la ventana parte con recursos embebidos y conserva las ediciones que ocurran mientras carga.
  El cierre se difiere hasta recibir el snapshot. Si el worker falla, no se guardan defaults encima
  de datos existentes. Las escrituras de favoritos y plantillas también son asíncronas.
- La escritura atómica crea el directorio padre cuando aún no existe, para que una instalación
  nueva pueda guardar favoritos o plantillas desde el primer uso.

## [0.5.2] — 2026-09-10

### Construcción de menor consumo — 2026-09-14

- Distribución con ThinLTO, 16 unidades de código y un solo trabajo Cargo; conserva
  optimización de tamaño, CRT estático y símbolos completos de diagnóstico en PDB.
- Supervisor opcional de compilación con límites de memoria, prioridad baja y parada
  por margen insuficiente. Retiradas dos declaraciones de dependencias sin consumidores;
  sin quitar funciones ni modificar las dependencias efectivas del producto.

### Lecturas de texto/3D y memoria temporal — 2026-09-14

- Texto, resaltado de código y carga STL/3MF pasan al lector auxiliar con cancelación,
  límite de tiempo y memoria. Un bloqueo de lectura ya no queda alojado en el proceso de UI.
- Se conservan las reglas de lenguaje, copia parcial y truncado. El transporte valida que
  los segmentos coloreados reconstruyan exactamente el texto visible.
- La geometría 3D vuelve por un protocolo binario limitado a 48 MiB; las rotaciones
  posteriores siguen trabajando en memoria, sin releer ni iniciar procesos por gesto.
- Admisión de trabajo temporal compartida y rasterizador con scratch máximo de 64 MiB;
  elimina una copia de vértices durante la proyección. Los límites no equivalen al RSS
  total de Naygo. Sin nuevas dependencias de producto ni cambios de configuración.

### Preview económico y retención acotada

- Previsualización incorpora «Modo económico», persistente y desactivado por defecto:
  imágenes/SVG hasta 1024 px, animaciones hasta 512 px / 10 presentaciones por segundo
  y raster 3D de 512 × 384. Conserva proporciones, composición y preferencias existentes.
- La imagen Slint se construye una vez por resultado; todos los paneles comparten su handle
  en vez de copiar RGBA en cada refresco del listado.
- Presupuesto compartido de 64 MiB para contenido retenido del preview, con reservas
  conservadoras de imagen/texto y geometría 3D. Las escenas conservan su reserva mientras
  un renderer retirado siga usándolas. No es un límite del consumo total del proceso.
- Cambiar calidad cancela la generación anterior; los errores de admisión son terminales
  con reintento explícito. Diez idiomas; sin nuevas dependencias ni cambio de esquema.

### Navegación, creación y refresco
- Al subir al padre por teclado o botón, la carpeta de origen queda seleccionada y visible.
  El árbol acompaña la carpeta abierta; al crear carpetas actualiza la rama correspondiente.
- Las carpetas creadas se seleccionan tras terminar la operación y el listado, no antes.
  El cuadro de creación se abre vacío y con foco, sin conservar el texto anterior.
- Refrescar mantiene selección/foco por ruta. Los cambios que llegan durante un listado
  fuerzan reconciliación al terminar; las operaciones terminadas también actualizan sus paneles.
  El registro del watcher y los avisos de resincronización cierran ventanas de cambios perdidos.
- Resaltado de búsqueda continuo dentro del nombre, sin espacios artificiales entre fragmentos.
- Pegados de texto e imagen: `{fecha}` usa `YYYY-MM-DD HH.MM.SS` (UTC, como antes).
  Las escrituras simultáneas reservan nombres únicos y conservan ambos resultados.

### Incluido desde los builds locales de 0.5.1

### Preview: imágenes animadas bajo demanda — 2026-09-09
- WebP, GIF y APNG (`.png`/`.apng`) animados, con Pausar/Reanudar y Repetir al terminar.
  Se conservan ajuste/1:1, transparencias, composición de frames parciales y repeticiones.
- Decodificación secuencial en el mismo EXE aislado, sin cargar todos los frames. Salida
  hasta 768 px y 15 presentaciones/s; canvas animado hasta cuatro millones de píxeles.
  Los delays menores de 10 ms se normalizan; se descartan presentaciones, no composición.
- Reloj propio que actualiza sólo el preview. Pausa sin nuevos pedidos, sin reloj residual
  para imágenes estáticas; ocultar/cambiar archivo cancela y libera el lector.
- En animación el límite de 5 s se aplica por pedido sin respuesta, no a pausas ni al ciclo
  completo. Job de 192 MiB con tasa CPU máxima del 20 %, prioridad baja y sin corte de 60 s.
  No equivale a memoria global ni a consumo habitual. Sin nuevas dependencias de producción.

### Preview: lectores pesados aislados — 2026-09-09
- Imágenes, SVG, PDF y listados de comprimidos usan un modo interno del mismo EXE,
  anterior a UI/configuración/instancia única. Cancelar termina el lector aun bloqueado;
  las plazas se conservan hasta confirmar su salida y liberar los canales.
- Límites Windows por lector: 192 MiB de memoria comprometida, 5 segundos de CPU y
  5 segundos de tiempo total. Fallos/límites requieren Reintentar; sin fallback ilimitado.
  No son un presupuesto global de memoria ni un sandbox de seguridad.
- Protocolo con versión, tipos/dimensiones/longitudes comprobados antes de reservar memoria.
  SVG con canvas enorme queda acotado a 2048 px y no resuelve imágenes de archivos externos.
- En esta primera entrega WebP/GIF eran estáticos. Animación, lecturas bloqueadas de texto/3D y presupuestos
  globales permanecen pendientes; se conserva selección, scroll, escala y cámara.

### Preview: cancelación y concurrencia acotada — 2026-09-09
- Cancelar disponible desde el debounce, durante espera y sobre miniaturas con trabajo 3D.
  Cancelaciones/errores son terminales hasta Reintentar o seleccionar otro archivo.
- Máximo dos workers de preview, incluidos los cancelados que aún no terminan; las nuevas
  selecciones conservan sólo el último objetivo. Sin join ni espera de I/O en la interfaz.
- Ocultar/minimizar, cambiar pestaña visible o maximizar otro panel suspende el preview y
  libera contenido/escena. Al volver se carga el objetivo actual, sin reintentos implícitos.
- Gestos 3D agrupados en la última cámara pendiente, resultados aislados por solicitud y consulta
  de cancelación durante proyección y relleno de triángulos. Sin dependencias nuevas.
- Límite de esta entrega: cancelación cooperativa; aislamiento de lectores no cooperativos,
  límites globales de memoria y animaciones continúan pendientes.

### Temas y organización de Configuración — 2026-09-09
- Seis paletas claras adicionales: Nieve, Perla, Arena, Salvia, Bruma y Grafito claro.
  Se mantienen los nueve temas previos, el tema por defecto y las preferencias elegidas.
- Énfasis de íconos/texto separado del fondo de archivos recién añadidos; nuevo token
  editable y exportable, con respaldo compatible para los temas antiguos.
- Un único catálogo de sets en Íconos. Apariencia conserva temas, fuentes y densidad,
  con acceso directo a los ajustes de íconos que no cambia el set seleccionado.
- Editor de colores agrupado por función, con índices anteriores conservados, y parser
  de colores que rechaza entradas Unicode inválidas sin provocar un cierre.

### Ruta superior — 2026-09-09
- Clic en la ruta superior o en su lápiz abre el editor compartido, expandido al ancho
  de la barra, con sugerencias, validación sin bloquear y cancelación con Esc.
- Destino capturado al abrir: cambiar de panel no redirige la confirmación. Cerrar o
  navegar el destino invalida el borrador; copiar/favorito usan la carpeta confirmada.
- Acciones con íconos vectoriales, tooltips y nombres accesibles; sin dependencias ni
  cambios de preferencias. Ctrl+L/F4 conservan la edición del panel.

### Rutas de panel — 2026-09-09
- Acceso directo con lápiz y editor nativo compartido; conserva cursor, selección y
  deshacer, incluido el separador `\` insertado en medio y caracteres con AltGr.
- Enter comprueba carpetas fuera de la interfaz: errores y timeout conservan el borrador
  y la carpeta anterior; Escape cancela. Rutas relativas se resuelven respecto del panel.
- Validación ligada a panel/carpeta/revisión, con dos workers como máximo, incluidos
  los cancelados que siguen esperando al SO. Timeout lógico de cinco segundos.
- Autocompletado asíncrono también al abrir y escoger sugerencias (incluida búsqueda),
  un worker por campo y descarte por generación; A → B → A no recupera resultados antiguos.
- Documentación consolidada de estado, arquitectura, pruebas y ampliaciones pendientes.

## [0.5.1] - 2026-09-05

### Revisión de usabilidad — 2026-09-07
- Tipografía configurable en Apariencia: interfaz con fuente del sistema por defecto,
  listados que heredan de ella y vista previa monoespaciada. Sugerencias y nombre de fuente
  instalada, muestra en vivo y persistencia; sin distribuir fuentes ni agregar dependencias.
- Refresco por panel y botón global para paneles abiertos, ramas desplegadas y unidades.
  F5 conserva su alcance local. El refresco también rearma la vigilancia de la carpeta.
  El árbol restaura sus ramas de padre a hijo y respeta colapsos manuales durante la carga.
- Corregida la carrera del watcher: se despierta la UI después de resolver metadata y
  publicar el lote final. Generaciones descartan eventos de una navegación anterior.
  Alta y liberación del watcher nativo fuera del hilo UI.
- Selección y arrastre de bandeja conservan sus filas durante las actualizaciones de foco.
- Íconos de pausa, reanudación, salto, cancelación y unidades centrados verticalmente.

### Añadido — revisión posterior al respaldo en GitHub
- Bandeja con etiquetas al desactivar «Solo íconos» y acciones secundarias desplegables.
- Acceso a los diez espacios recientes de la sesión, con revisión previa y opción de limpiar.
- Filtro de fallidos en historial/detalle y reintento revisado de archivos de copiar/mover.
  Excluye éxitos, saltados, carpetas y otras operaciones; revalida antes de ejecutar, consulta
  conflictos y advierte que no registra deshacer. Sin nuevas dependencias.

### Corregido
- Rutas de panel con ancho natural de cada segmento, sin repartir huecos entre carpetas.
  Conservan el extremo actual cuando falta ancho y todos los ancestros en el menú de ruta.
- Acciones de la bandeja arriba, en una sola fila cuando caben y ajuste a varias filas sólo
  al estrechar el panel. Vaciar permanece separado abajo; se conservan tooltips y teclado.
- Texto MIT completo, seleccionable y desplazable en Acerca de, embebido desde LICENSE.
  Copyright actualizado con el correo del autor, sin cambiar los términos de la licencia.

## [0.5.0] - 2026-09-05

### Añadido
- Recetas declarativas (.naygorecipe) desde Disposiciones/Ctrl+P: selección o consulta,
  filtros, nombres fechados y carpeta/ZIP nuevo mediante revisión y ejecución explícitas.
  Parámetros de raíces/destino separados del documento portable, referencias en espacios,
  guardado protegido por revisión y resultado en Operaciones. Sin scripts ni tareas residentes.
- Filtro «Este mes» en consultas y recetas, resuelto con el calendario local al preparar.
- Puntos de comparación locales (.naygopoint) desde Disposiciones/Ctrl+P: captura cancelable,
  alcance y exclusiones explícitos, SHA-256 opcional, comparación conservadora con cobertura
  parcial, selección de archivos presentes para bandeja, exportación y retirada del punto a papelera.
  No son respaldos ni copian/eliminan los archivos enumerados.
- Búsquedas guardadas multiraíz (.naygosearch): criterios por nombre/contenido, tamaño y fecha
  relativa, carga sin ejecución, streaming cancelable y cobertura parcial explícita. Selección
  por teclado con Preview/Propiedades y envío a bandeja; accesos Ctrl+P y referencias en espacios.
- Espacios por tarea desde Disposiciones o Ctrl+P: guardar/actualizar y abrir archivos
  `.naygospace` con rutas, columnas, filtros, disposición, panel activo y referencias de bandeja.
  Revisión antes de cambiar, raíz portable opcional y protección frente a documentos corruptos
  o modificados externamente. La cola de operaciones continúa con sus destinos originales.
- Entregas: nombres de grupo editables, revisión conjunta de homónimos y propuesta explícita de
  sufijos únicos en modo plano. Resultado no modal con abrir carpeta de salida, copiar ubicación
  y recuperar las fuentes marcadas en la bandeja; los fallos conservan su error en el historial.
- Configuración: el buscador encuentra secciones por las etiquetas de sus ajustes, además del
  nombre de categoría. Navegación lateral con foco visible y activación Enter/Espacio.
- Preparar entregas desde la selección o la bandeja (también desde Ctrl+P): revisión previa,
  grupos por origen, estructura plana o raíz relativa explícita, carpeta nueva o ZIP, manifiesto
  JSON y lista legible sin rutas privadas. SHA-256 opcional, cancelación y deshacer del destino.
- Selección múltiple en la bandeja con Ctrl/Shift, Ctrl+A, flechas y arrastre del grupo marcado.
  Las acciones usan solo los marcados; quitar referencias no borra originales.
- Maximización temporal de paneles (Ctrl+Shift+M) sin cambiar la disposición guardada.
- Indicador por sesión de archivos nuevos, modificados y desaparecidos desde la visita anterior.
- Radar de destinos para copiar/mover: permite elegir con 1–9 entre paneles, favoritos, recientes
  y destinos de operaciones sin navegar antes a la carpeta.
- Atrás/Adelante restaura foco, selección, scroll y filtros de cada visita durante la sesión.
- Historial interno de portapapeles con `Ctrl+Shift+V`: conserva hasta 10 conjuntos de rutas
  copiados/cortados durante la sesión y permite elegir cuál pegar.
- Exportación del listado visible o seleccionado al portapapeles/CSV, con columnas actuales,
  ruta completa, separador `;` o `,` y BOM UTF-8 para Excel.
- **Buscador F3 ampliado**: raíz editable desde el panel activo, coincidencia opcional sensible
  a mayúsculas, comodines Windows `*`/`?`, recorrido recursivo configurable y texto dentro de
  archivos de texto. Los resultados llegan en vivo con ruta relativa y acción para abrir su
  carpeta contenedora.
- El árbol muestra accesos directos a las carpetas conocidas de Windows (Escritorio,
  Documentos, Descargas, Imágenes, Música y Videos), además de las ubicaciones físicas de
  OneDrive y Dropbox, incluso cuando fueron reubicadas a otra unidad.

### Corregido
- Cambiar de panel conserva las marcas de la bandeja sin robar el contexto del preview.
  Sus atajos ya no operan por accidente sobre un panel Files anterior; borrar confirma
  los originales concretos y no vacía las referencias si se cancela o falla.
- Rutas largas mantienen disponibles sus acciones laterales; la columna ordenada recibe un
  tinte discreto exclusivamente en el panel activo, sin tapar selección ni alertas.
- Los archivos arrastrados directamente desde 7-Zip, WinRAR y otras fuentes OLE virtuales
  ahora se extraen en segundo plano y entran al flujo normal de copia. Naygo valida sus rutas,
  no bloquea la interfaz y limpia el staging temporal al terminar o cancelar.
- Marcar un panel de archivos ahora revela y selecciona inmediatamente su carpeta en el árbol
  común o dedicado correspondiente.
- Soltar archivos sobre la Bandeja temporal ya no parpadea ni crea movimientos vacíos: agrega
  las referencias al instante y resalta la Bandeja como destino válido durante el arrastre.
- Enviar a la papelera con la confirmación desactivada ya no pierde la lista de rutas; el panel
  informa el número real de elementos y detecta cancelaciones/errores del Shell de Windows.
- Las instalaciones actualizadas reciben las reglas STL/3MF sin sobrescribir preferencias de
  preview existentes. Los 3MF de slicers con geometría externa usan su miniatura incrustada,
  más fiel y liviana que descomprimir cientos de MB para rasterizarlos.

## [0.4.0] - 2026-08-16

### Añadido
- **Asistente de sincronización entre paneles**: compara dos carpetas en segundo plano,
  presenta un plan seleccionable y ejecuta izquierda→derecha, derecha→izquierda o
  bidireccional. El borrado de sobrantes es opcional y parte desactivado.
- **Bandeja temporal de selección**: reúne rutas de carpetas distintas sin copiar datos y
  permite copiarlas, moverlas o enviarlas a la papelera como un lote.
- **Transformación de archivos de texto**: CRLF, LF y CR clásico; UTF-8/UTF-16 con o sin
  BOM, control del salto final y limpieza de espacio final. Trabaja fuera del hilo de UI,
  con cancelación y reemplazo transaccional.
- **Preview 3D STL/3MF por CPU**: vista isométrica estática sin depender de GPU, junto con
  dimensiones, cantidad de triángulos y unidad declarada en 3MF. Respeta el `build`,
  componentes anidados y sus matrices de transformación, con protección ante ciclos.
- **Exploradores enlazados Árbol + Archivos**: desde el menú Panel se crea una pareja
  visual 28/72 cuyo árbol navega exclusivamente su panel de archivos. Cada árbol puede
  alternarse en caliente entre modo **común** (sigue al último panel Files activo) y
  **dedicado**; los enlaces sobreviven al reinicio y al guardar una plantilla.
- El borrado de lotes grandes muestra planificación, cantidad/tamaño, archivos en curso,
  velocidad, progreso y cancelación en el panel de Operaciones. La confirmación puede incluir
  una vista previa paginada y desactivarse desde Configuración.
- Los ejecutables pueden abrirse **como administrador** manteniendo Shift o desde el menú
  contextual, con elevación nativa de Windows.
- Comparación rápida entre paneles y mejoras visuales inspiradas en exploradores tipo
  Commander/Directory Opus, manteniendo el renderer por software y el bajo consumo.
- **Más temas de fábrica** (9 en total): **Commander** (look tipo Total Commander: fondo
  negro, carpetas en cian, fechas en teal), **Solarized Dark**, **Paper** (claro) y
  **Dracula**, todos con contraste cuidado para legibilidad.
- **Set de íconos Fluent** (Microsoft Fluent UI Emoji, MIT): sexto set de fábrica,
  colorido, generado desde los SVG originales con `gen_icons`.
- **Filtro visual por tipeo**: al escribir en un panel de archivos, las filas cuyo nombre
  **contiene** el texto se tiñen con el acento del tema y el propio tramo coincidente se
  resalta dentro del nombre (sin distinguir mayúsculas ni tildes: «cancion» encuentra
  «canción»). El foco salta a la primera aparición (con la vista desplazándose hasta ella),
  **↓/↑ recorren las coincidencias** (F3/Shift+F3 también), y el marcado persiste hasta Esc
  o navegar. Una **mini-barra** sobre el pie del panel muestra `filtro: "texto" · N
  coincidencias` con botón ✕ para limpiarlo.
- **Barra de desplazamiento** en los paneles de archivos: delgada, visible solo cuando el
  contenido excede lo visible, con manija arrastrable que refleja el tamaño de la carpeta.
- **Título de ventana configurable** (Configuración → General): solo «Naygo», «Naygo —
  ruta del panel activo», o solo la ruta.
- Splash de arranque **centrado** en la pantalla; los avisos (toast) ahora también salen
  **centrados** y duran ~6 segundos.
- Los atajos de teclado quedan registrados en el log de diagnóstico («última acción» ante
  una caída), y el backtrace de los panics sale **simbolizado** (el `naygo.pdb` se incluye
  en el instalador y en el portable).

### Corregido
- **Renombrar inline (F2) funcionaba mal de múltiples formas encadenadas**: la app se caía
  («Recursion detected» de Slint al enfocar el editor dentro del layout), el texto se
  reemplazaba solo al tipear ciertos caracteres, el cursor saltaba al inicio o al final, y
  las flechas/Home/End/Backspace no actuaban dentro del editor. Causas raíz corregidas:
  foco diferido con Timer y sesiones de rename, teclas de edición ya no se las traga el
  panel, el texto del editor ya no se reescribe por tecla, y el modelo de columnas deja de
  re-montar las celdas en cada sincronización (el «pestañeo» al presionar Shift).
- **La vista no seguía al foco** al tipear para buscar ni al navegar con el teclado: la
  propiedad `focused-row` nunca llegaba del controlador al panel. Ahora el desplazamiento
  automático revela siempre la fila enfocada.
- El borrado permanente de carpetas grandes ahora es **cancelable** a mitad de camino.
- Las escrituras de configuración y del journal de operaciones son **atómicas** (tmp +
  rename): un corte a mitad ya no los corrompe.
- Pegar imagen/texto desde el portapapeles ya no escribe en el hilo de UI y **avisa si
  falla** (antes el error se tragaba en silencio). Varios puntos de I/O síncrono en el hilo
  de UI movidos a workers (navegación, autocompletado de ruta, metadata del watcher,
  detalle de archivos de una operación).
- El resaltado de arrastrar-y-soltar podía quedar «pegado» tras un drop fallido.
- `CHANGELOG.md` estaba doble-codificado (se veía «AÃ±adido» en Novedades).

### Cambios
- La UI principal quedó dividida en módulos (`main.rs` pasó de ~5.900 a ~850 líneas:
  `callbacks_*`, `tick`, `vm_builders`, `wire`), y el modelo de filas ahora se actualiza
  de forma **incremental** (quita/inserta solo el tramo que cambió al entrar o salir
  archivos, en vez de reconstruir toda la lista).
- `lopdf` unificado a una sola versión; `image`/`zip`/`tempfile`/`serde_json` centralizados
  en el workspace. El prototipo `proto-slint` se retiró del workspace.
- Releases con **SHA256SUMS**; CI verifica paridad de idiomas; `rust-toolchain.toml`
  añadido; documentación actualizada al stack real (Slint).

## [0.3.0] - 2026-07-01

### Añadido
- Comprimir y descomprimir `.zip`: con archivos o carpetas seleccionados, el menú contextual
  ofrece **«Comprimir en .zip»** (pide el nombre del archivo); con un `.zip` seleccionado,
  **«Extraer aquí»**. Ambas operaciones corren en segundo plano con progreso y cancelación en
  el panel de Operaciones (cancelar una compresión borra el archivo parcial), los conflictos
  al extraer usan el diálogo de conflicto lado a lado, y las dos se pueden **deshacer** de
  forma segura: a la papelera va solo lo que la operación creó, nunca algo preexistente.
  Comprimir jamás pisa un `.zip` que ya exista: desambigua el nombre con «(2)».
- Ocho idiomas nuevos, además de español e inglés: **portugués, francés, alemán, italiano,
  chino, japonés, coreano e hindi** (los cuatro últimos marcados como experimentales). El
  selector de *Configuración → General* muestra cada idioma con su nombre nativo.
- **Íconos personalizables**: cinco sets de fábrica (Lucide, Mono, Tabler, Material y Flat
  Color) que se eligen en una galería de tarjetas en *Configuración → Apariencia*, y una
  pestaña **Íconos** con la grilla de objetos para cambiar el ícono de cualquier objeto
  (carpetas, discos, acciones de la barra…) por el de otro set o por un **PNG propio**. Los
  sets monocromos se tiñen con el color del tema, la barra de herramientas se actualiza en
  caliente, y un set personalizado se comparte como pack `.naygoset`.
- **Importar/Exportar por tópicos**: Idioma, Temas, Íconos y Configuración se exportan e
  importan por separado desde *Configuración → Importar/Exportar*, con extensiones propias
  (`.naygolang`, `.naygotheme`, `.naygoset`, `.naygoconf`).
- La **vista previa de comprimidos** muestra el contenido como un **árbol** con carpetas,
  archivos, tamaños y totales; ahora también para `.tar` y `.tar.gz`, además de `.zip`. Si el
  archivo está dañado, muestra lo que se pudo leer y lo indica («… y más entradas»).
- **Expulsar una unidad USB con paneles abiertos**: el aviso de expulsión indica cuántos
  paneles tienen carpetas de ese disco, Naygo suelta sus vigilancias antes de expulsar y los
  paneles afectados quedan con el aviso «disco expulsado». Si Windows no puede expulsar la
  unidad, el error se informa con claridad.
- Configuración: **iconos de ayuda (?)** con explicación en todas las opciones, y un
  **buscador** que filtra las pestañas por nombre.
- **Divisores de paneles inteligentes**: mover una barra divisoria redimensiona solo sus
  **dos paneles vecinos** (el resto no se mueve), y al cambiar el tamaño de la ventana todos
  los paneles escalan proporcionalmente. Dividir un panel en la misma dirección crea una fila
  pareja (ya no anida cajas dentro de cajas). **Doble clic en una barra divisoria** reparte el
  espacio **50/50** entre sus dos vecinos.
- La ventana **recuerda su tamaño, posición y estado maximizado** entre sesiones. Si el
  monitor donde estaba ya no está conectado, vuelve a una posición visible.
- **Cerrar a la bandeja por defecto**: la **X** ahora esconde Naygo en la bandeja del sistema
  en vez de salir (la próxima apertura es instantánea). Para salir de verdad: clic derecho en
  el ícono de la bandeja → **Salir**. Se puede volver al comportamiento clásico desactivando
  *Configuración → Avanzado → «Cerrar a la bandeja (no salir)»*.
- **Iniciar minimizado en la bandeja**: si Naygo inicia con Windows, puede arrancar directo
  en la bandeja sin mostrar la ventana (*Configuración → General*; requiere «Iniciar con
  Windows» y el ícono de bandeja). El instalador usa el nuevo argumento `--tray`.
- **Atajo global Ctrl+Alt+Q** (configurable en *Configuración → Avanzado*, activado de
  fábrica): muestra Naygo y lo trae al frente **desde cualquier aplicación**; si ya está al
  frente, lo esconde (esconder requiere el ícono de bandeja). La tecla Windows no se puede
  usar en la combinación (la reserva el sistema); si Windows rechaza una combinación —por
  ejemplo porque otra aplicación ya la usa—, Naygo avisa y **conserva la anterior**.
- Instalador: el asistente está en **siete idiomas** (inglés, español, alemán, francés,
  italiano, portugués y japonés) y agrega un paso para elegir el **idioma inicial de Naygo**
  entre los diez disponibles, preseleccionado según el idioma de Windows. Nueva casilla
  opcional «**Iniciar Naygo al arrancar Windows**».

### Cambiado
- Configuración reorganizada: pestañas agrupadas por afinidad (General, Apariencia, Íconos,
  Previsualización, Operaciones, Pegado, Atajos, Avanzado, Importar/Exportar, Acerca de) y el
  **idioma** ahora vive en **General**, con sección propia.
- La pestaña **Pegado** concentra todo lo del portapapeles: nombre del archivo de imagen
  pegada, **formato (PNG/JPG)** —que antes estaba en Avanzado— y **calidad JPG** (escala
  1–100 consistente en toda la aplicación).
- El set de íconos por defecto pasa a ser **Lucide**; las configuraciones existentes se
  migran automáticamente al set equivalente.
- Español neutral en toda la interfaz (se eliminaron los voseos).
- Menos consumo con carpetas grandes: las filas del panel no se reconstruyen si nada cambió,
  la selección y los íconos se resuelven sin copias por fila, y el tipeo rápido, la vista
  profunda y los ordenamientos trabajan sin reservar memoria en cada pulsación.

### Corregido
- Al **actualizar desde una versión anterior ya no se pierde la sesión guardada**
  (disposición de paneles y carpetas abiertas): el cambio interno de versión de la
  configuración descartaba la disposición al primer arranque tras actualizar.
- Blindaje contra archivos de configuración corruptos: una geometría de ventana con
  coordenadas inválidas o una disposición de paneles degenerada ya no afectan el arranque
  (se descartan y se usa el valor por defecto).
- Los modificadores **Shift/Ctrl ya no quedan «pegados»** tras un arrastre: cada clic usa los
  modificadores reales del momento (era la raíz de selecciones que se extendían solas).
- El **menú contextual** actúa sobre el panel donde hiciste clic derecho (antes las acciones
  podían caer en otro panel).
- **Arrastrar archivos** toma como origen el panel donde empezó el gesto, no el panel activo.
- **Deshacer un movimiento** devuelve cada archivo a su carpeta de origen correcta.
- Cerrar una pestaña o un panel **cancela sus listados en curso** (antes seguían trabajando
  de fondo), y los nombres terminados en espacio o punto se manejan bien.
- Traducciones: el panel de operaciones, las pestañas de panel (que además se re-rotulan al
  cambiar de idioma), la barra de estado, los encabezados de la vista previa de PDF y los
  textos de exportación ya siguen el idioma elegido (quedaban fijos en español o inglés).
- La vista previa muestra los archivos **desde el inicio** y respeta las **reglas por
  extensión** definidas por el usuario también para extensiones que Naygo no conoce.
- Los rótulos largos de menús y de los botones del diálogo de conflicto se recortan con «…»
  en vez de desbordar, y los botones de los diálogos **crecen con el texto** (las
  traducciones largas ya no se cortan).
- El tooltip de ayuda de Configuración se ajusta a su texto (ocupaba toda la ventana).
- Las guardas que impiden borrar un origen al copiar o mover comparan las rutas sin
  distinguir mayúsculas/minúsculas (más seguro en Windows).

## [0.2.0] — 2026-06-27
### Añadido
- Diálogo de conflicto de archivo estilo Directory Opus: cuando una copia o movimiento va a pisar un
  archivo que ya existe, se muestran lado a lado el archivo **Existente** y el **Nuevo** con su nombre,
  tamaño, fecha y tipo, para compararlos de un vistazo. Botones directos: Saltar, Mantener ambos
  (renombra el nuevo), Sobrescribir; y un desplegable «Más opciones» con Renombrar, **Renombrar el
  existente**, **Saltar idénticos** (salta sin preguntar los archivos iguales en tamaño y fecha) y
  Sobrescribir/Saltar todos.
- El historial de operaciones muestra **qué archivos** se movieron o copiaron: los nombres en la propia
  fila si son uno o dos, y un enlace «Ver N archivos» que abre un popup con la lista completa (con la
  ruta relativa, el tamaño y el estado de cada archivo, más el origen, destino y estadísticas de la
  operación). El popup aprovecha el tamaño de la ventana.
- Botón «Cancelar todo» en el panel de Operaciones para abortar de una vez todas las operaciones en
  curso, con confirmación previa.
- Atajos de teclado configurables para los botones de la barra de herramientas que no los tenían
  (abrir terminal, dividir panel, refrescar discos, mostrar ocultos, favoritos, configuración,
  disposiciones). El tooltip de cada botón muestra el atajo real asignado.
- Al arrastrar archivos entre paneles, Naygo puede pedir confirmación («¿Copiar/Mover X a «carpeta»?»,
  nombrando los archivos). La confirmación es opcional (Configuración → General → «Preguntar al
  arrastrar entre paneles»). Si el archivo ya existe en el destino, se va directo al diálogo de
  conflicto sin preguntar dos veces.
- Editor de temas: nuevo color «fila de panel inactivo» y casilla «paneles inactivos planos» para
  atenuar o aplanar los paneles que no están activos, de modo que el panel activo resalte más.
- Al copiar o mover una carpeta que ya existe en el destino, Naygo pregunta una sola vez qué hacer:
  **Fusionar** (copia dentro, preguntando solo por los archivos que choquen), **Reemplazar** (deja la
  carpeta destino con el contenido del origen), **Saltar** o **Cancelar**. Con varias carpetas en
  conflicto, una casilla aplica la misma decisión a todas.
- El cálculo previo de una copia grande (recorrer la carpeta para saber cuánto pesa) ahora ocurre en
  segundo plano: la aplicación ya no se congela. Mientras tanto, el panel de Operaciones muestra
  «Calculando…» con los archivos y el tamaño contados hasta el momento, y se puede cancelar desde ahí.
- Menú de visibilidad en la barra de herramientas (botón con un ojo): muestra u oculta los
  archivos y carpetas marcados como ocultos, los de sistema, y los que empiezan con punto (estilo
  Linux). Cada interruptor es global, se aplica al instante a todos los paneles y al árbol, y se
  recuerda. Por defecto Naygo los muestra todos.
- Favoritos organizables en grupos (carpetas) anidados. Un botón con una estrella en la barra de
  herramientas despliega el árbol de favoritos para saltar rápido a cualquiera. Desde el panel de
  Favoritos se gestionan con clic derecho: crear un grupo, renombrarlo, eliminarlo, y mover un
  favorito o grupo a otro grupo. La estrella ★ de la barra de ruta sigue agregando a la raíz.
- Editor de temas: crea tu propio tema duplicando uno existente y ajustando cada uno de sus colores
  con un selector tipo paleta (presets, colores estándar y «Más colores…» con valores R/G/B y hex),
  viendo el cambio aplicado a toda la aplicación en vivo. Guardar lo conserva como tema tuyo y
  Cancelar revierte. Los temas de fábrica quedan intactos; los temas propios se pueden editar o
  eliminar.
- Panel de Operaciones: muestra la copia o el movimiento en curso con todos los datos —archivo
  actual, barra de progreso, copiado X de Y, velocidad media y pico, tiempo transcurrido y
  restante— más los botones Pausar/Reanudar y Cancelar, la cola de operaciones pendientes y un
  historial reciente. Aparece solo al iniciar una operación. Se puede agregar también desde el
  menú «Panel ▾».
- Pausar y reanudar una copia o movimiento en curso (sin perder lo ya copiado).
- Arrastrar archivos de un panel a otro: dentro del mismo disco mueve, a otro disco copia;
  Ctrl fuerza copiar y Shift fuerza mover. Los archivos arrastrados desde el Explorador de
  Windows también caen en el panel sobre el que se sueltan.
- Paleta de comandos (Ctrl+P): un buscador rápido que filtra acciones, archivos de la carpeta
  actual, carpetas recientes, favoritos y temas con coincidencia aproximada (fuzzy), resaltando
  las letras que coinciden. Se navega con las flechas, Enter ejecuta y Esc cierra. El atajo es
  configurable en Configuración → Atajos.
- Menú de historial en los botones Atrás y Adelante: un triángulo ▾ junto a cada uno despliega
  las carpetas visitadas en esa dirección para saltar directo a una.
- Pie de panel (footer): cada panel de archivos muestra al pie sus propios datos —archivos
  seleccionados sobre el total, bytes marcados, y espacio libre/total del disco de su unidad—.
  La plantilla es global y se elige en Configuración → Avanzado entre varias predefinidas
  (Compacta, Completa, Solo disco, Solo selección) o una personalizada con tokens
  (`{sel} {total} {marked} {free} {disk_total} {pct} {items} {files} {dirs}`), con vista previa
  en vivo. Se puede ocultar.
- Botones Atrás, Adelante e Inicio en la barra de herramientas, al estilo de un navegador.
  Atrás/Adelante se atenúan cuando no hay a dónde ir. El botón Inicio (atajo Alt+Inicio) navega
  a la carpeta de inicio, configurable en Avanzado (vacío = carpeta personal del usuario).
- Resaltado automático de código en la Vista previa: las extensiones de código conocidas se
  resaltan solas en modo Automático. Se puede desactivar con un interruptor en
  Configuración → Previsualización; las reglas por extensión siguen mandando sobre el ajuste global.
- La Vista previa de texto permite seleccionar y copiar el contenido: el texto plano siempre es
  seleccionable, y el código resaltado tiene un botón que alterna a una vista seleccionable
  (selección con el mouse y Ctrl+C).
- La Vista previa resalta el código por colores (XML, JSON, HTML, CSS, JavaScript, C/C++, Java,
  Python, Rust, SQL, Bash, Markdown, YAML, TOML, INI). En Configuración → Previsualización se
  puede forzar el modo de vista por extensión: Automático, ver como texto, ver como imagen, o
  ver como código eligiendo el lenguaje.
- Botón en la Vista previa para abrir el archivo con el programa predeterminado del sistema.
- Avisos de software de terceros: archivo `THIRD-PARTY-NOTICES.md` con las licencias de todas
  las dependencias (todas permisivas; la interfaz usa Slint bajo su licencia *royalty-free*).
  La sección "Acerca de" lo menciona y el archivo se incluye en el portable y el instalador.
- Vista profunda: un modo del panel que lista, de forma plana y con sangría por
  profundidad, todo el contenido de la carpeta actual y sus subcarpetas (recursivo).
  Se activa con el botón de la barra del panel; aparece por streaming y se puede
  cancelar. El doble clic en una carpeta sale del modo y navega a ella.
- Ícono de historial de carpetas en la barra de herramientas: despliega un menú con
  las carpetas visitadas recientemente y, al elegir una, navega el panel activo.
- La cantidad de carpetas recientes recordadas ahora es configurable (1–100, por
  defecto 50) en la sección Avanzado de la configuración.
- Tooltips explicativos en todos los botones de la barra de herramientas y de los paneles.
- Guía para agregar idiomas (`docs/AGREGAR-IDIOMA.md`): basta soltar un `.json` en `lang/`.
- Registro (log) con más contexto para diagnosticar caídas: marca de tiempo en hora local
  legible, "migas de pan" de las acciones recientes, y al ocurrir un error se vuelca el
  estado (carpetas abiertas, tema, idioma, entorno). Todo local, sin telemetría.
- Seis temas de color nuevos con más personalidad: Windows XP, macOS, Verde sobre azul,
  Solarized Dark, Terminal ámbar y Ciruela.
- En la primera ejecución, Naygo arranca con la disposición clásica (árbol + dos paneles de
  archivos + Propiedades + Vista previa) en vez de un solo panel.
- Argumentos de línea de comandos: `naygo.exe <carpeta>` abre esa carpeta al iniciar, y
  `--theme`/`--layout` aplican un tema o una disposición solo para esa sesión. `--help` y
  `--version` muestran la información correspondiente. Útil para accesos directos y para
  "Abrir en Naygo".
### Cambiado
- Barra de herramientas reordenada por función y con íconos redibujados a mano (dividir panel, apilar,
  clonar, intercambiar, panel auxiliar, refrescar discos), más representativos y consistentes.
- Los diálogos de operación (eliminar, conflicto, pegar) tienen un borde sutil, el botón con el foco se
  resalta con un anillo del color de acento (ya no en rojo), TAB mueve el resaltado entre botones, cada
  botón muestra su atajo de teclado, y los botones se reparten a lo ancho del diálogo por igual.
- Los temas de fábrica se redujeron a cinco (Dark Blue, Windows XP, Verde sobre azul, High Contrast
  y Neón Retro). El resto se puede recrear a gusto con el nuevo editor de temas.
- Los avisos y confirmaciones internos (confirmar expulsar una unidad USB, errores al
  importar/exportar packs) ahora usan un diálogo con el tema de Naygo en vez del cuadro
  nativo del sistema. El mensaje de cierre por error inesperado es más claro y el detalle
  técnico queda en el registro.
- El registro de diagnóstico ahora se guarda por día: `naygo-AAAA-MM-DD.log` (antes un único
  `naygo.log`), para no mezclar las corridas y diagnosticar más fácil.
- El aviso de "carpeta no encontrada" ahora refresca el panel al instante al pulsar cualquier
  opción (antes había que redimensionar); "Subir un nivel" solo aparece si hay una carpeta
  superior a la que ir; y al volver atrás a una unidad ausente se ven de nuevo las opciones.
- Los paneles de Propiedades y Vista previa se marcan como panel activo al hacer clic en
  cualquier parte de su cuerpo, no solo en la barra de título.
- El menú de plantillas de disposición aparece junto a su botón en la barra (antes salía lejos).
### Corregido
- Refrescar un panel con F5 ya no **duplica** las filas: antes, re-listar la misma carpeta acumulaba
  los archivos sobre los que ya estaban; ahora reemplaza la lista de forma limpia.
- El popup de confirmación al arrastrar entre paneles ya responde **al primer clic** (antes requería
  dos). El modal no tomaba el foco al aparecer, así que el primer clic se gastaba en enfocarlo.
- Los tooltips de los íconos de la barra de ruta del panel (favorito ★, copiar ruta 📋, vista profunda)
  ahora aparecen **junto al ícono**, no arriba en la barra de herramientas.
- Los menús desplegables de la barra de herramientas aparecen alineados **bajo el botón** que los abre
  (algunos salían desplazados, sobre todo los abiertos por atajo de teclado).
- El botón «Deshacer» del historial de acciones distingue ahora cuando una acción **ya fue deshecha**
  (muestra «Deshecho») en vez de quedar igual; y se diferencia de las acciones que no son deshacibles.
- «Saltar idénticos» en un conflicto nunca sobrescribe sin confirmar: si los archivos difieren, vuelve
  a preguntar en vez de pisar el del destino.
- El nombre del archivo en el diálogo de conflicto es legible también en temas claros.
- El diálogo «Ya existe…» que aparece al copiar sobre un archivo existente ahora permite **cancelar
  toda la operación** (botón «Cancelar todo», además de Escape). Antes el aviso atrapaba: solo dejaba
  Saltar/Renombrar/Sobrescribir y su fondo tapaba el botón Cancelar del panel. Cerrar el aviso por
  fuera (Escape o clic afuera) salta solo ese archivo y continúa.
- Arrastrar las filas de archivos entre paneles vuelve a funcionar (la lista capturaba mal el gesto
  del mouse). También se recuperó la selección por rectángulo arrastrando sobre la lista.
- Copiar o mover archivos grandes ya muestra el avance real (antes la copia en curso parecía
  detenerse): el progreso se actualiza por bytes con velocidad y tiempo restante. Resuelve el caso
  en que pegar y sobrescribir un archivo grande parecía copiar solo unos megas.
- El doble clic en una carpeta vuelve a navegar dentro del panel aunque antes se haya usado un
  atajo con Ctrl (los modificadores ya no quedan "pegados").
- Temas claros (Light, macOS, Windows XP, Citrus Glow): mejor legibilidad. El texto atenuado de
  las columnas (extensión, tamaño, fecha) tiene más contraste, y los fondos blanco-puro pasaron a
  grises/cremas suaves para que no "laven" la vista (se veían demasiado brillantes).
- Aviso "carpeta no encontrada": "Subir un nivel" / "Elegir otra" / "Reintentar" ahora refrescan
  el panel al instante. Antes el panel sí navegaba pero el aviso seguía tapando el contenido.
- Vista previa de código: las líneas largas ya no se cortan; el código se desplaza en horizontal
  como en un editor (conservando los colores y la indentación).
- Al confirmar el borrado de un archivo, pulsar Enter ahora activa "Eliminar" en vez de abrir
  el archivo de fondo. (El teclado del panel se suspende mientras hay un diálogo abierto.)
- Hacer clic en el panel de Vista previa (o Propiedades) ya no pierde la selección del archivo:
  la previsualización sigue al último panel de archivos activo.
- Tras pegar un texto o imagen y crear el archivo, ya se puede seleccionar otro de inmediato
  (antes había que clicar primero el archivo recién creado).
- Caída (o cuelgue con la ventana en blanco) al previsualizar archivos de texto con líneas muy
  largas, frecuente en logs: el renderizador por software no podía posicionar glifos tan a la
  derecha y la app se cerraba con un error. Ahora la Vista previa ajusta las líneas a la columna
  y recorta las larguísimas (igual para el texto extraído de PDF).
- Mayor robustez en equipos y máquinas virtuales sin GPU: Naygo fuerza el renderizador por
  software desde el arranque, sin depender de una GPU acelerada.

## [0.1.0] — 2026-06-18
### Añadido
- Navegación de archivos tipo Commander: paneles dinámicos acoplables, dual-pane,
  ir atrás/adelante (incluidos los botones laterales del mouse).
- Árbol de carpetas con expansión incremental, revelado hasta la carpeta activa y
  navegación por teclado.
- Listado por streaming incremental y cancelable; el filesystem hostil (red caída,
  permisos, rutas que desaparecen) no tumba la app.
- Columnas dinámicas estilo planilla: ordenar, filtrar por tipo de columna y
  reordenar arrastrando.
- Operaciones de archivo entre paneles (copiar, mover, eliminar) con cola opcional,
  progreso y cancelación.
- Renombrado en línea y en cadena, y ventana de renombrado por lotes.
- Búsqueda recursiva por nombre en la carpeta y sus subcarpetas.
- Previsualización liviana: imágenes, SVG (rasterizado), PDF (texto y metadatos),
  texto/código y listado de contenido de archivos ZIP.
- Cálculo de tamaño de carpetas bajo demanda.
- Barra de unidades de disco con espacio libre/total y porcentaje usado; ícono
  propio para unidades USB y expulsión segura desde un menú.
- Detección de discos duros externos USB como extraíbles (por tipo de bus).
- Integración con Windows: menú contextual del shell, "Abrir con", watcher de
  carpeta, detección de dispositivos, arrastrar y soltar, ícono de bandeja y
  arranque opcional con el sistema.
- Internacionalización (español e inglés) y temas intercambiables en caliente, con
  galería de selección y packs de usuario.
- Configuración como ventana nativa: apariencia, atajos, previsualización, plantilla
  de tabla, opciones avanzadas y sección "Acerca de".
- Distribución como ejecutable portable e instalador (Inno Setup) con CRT estático.
