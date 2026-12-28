# Backlog — pendientes de Naygo

Lista corta y priorizada de lo que falta. La bitácora completa hasta el 2026-11-24 está en el
[backlog histórico](evidencia/backlog-historico-2026.md). Al cerrar un ítem, se borra de aquí y
el detalle va al CHANGELOG o a `docs/evidencia/`.

## 1. Validaciones manuales pendientes (Nicolás)

0.5.7 se publicó el 2026-12-12 tras validar en vivo la instalación, las pestañas y los menús (ver
[VALIDACION-0.5.7](evidencia/VALIDACION-0.5.7.md)). Lo de esta sección sigue abierto para la
versión siguiente.

- **Menú contextual nativo ("Más opciones de Windows…").** Validado en lo general el 2026-12-12:
  funciona completo y tarda más con muchas extensiones instaladas. Quedan los puntos finos. Con una build de desarrollo
  (`cargo build -p naygo-ui-slint --bin naygo`) lanzada con `$env:NAYGO_DEBUG_MULTI_INSTANCE="1"`
  para no chocar con la instancia instalada:
  1. Clic derecho sobre un archivo (por ejemplo un `.txt`) → "Más opciones de Windows…".
  2. "Enviar a": debe listar destinos (Escritorio, Documentos, carpeta comprimida, unidades) con
     íconos. Antes salía vacío o con un solo ítem.
  3. "Abrir con": debe listar aplicaciones con sus íconos y "Elegir otra aplicación".
  4. Si están instalados 7-Zip, Git o TortoiseGit: sus submenús muestran entradas e íconos.
  5. Teclado: la letra subrayada de un ítem de extensión funciona dentro del menú.
  6. "Enviar a → Escritorio (crear acceso directo)" se ejecuta de verdad.
- **Barra de ruta en tres zonas y botón «Menú de Windows»** (rama `feat/menu-windows-barra`),
  en la build instalada:
  1. Marcar dos o tres archivos y pulsar el botón de cuatro cuadros: el menú de Windows es el de
     esos archivos (por ejemplo, 7-Zip ofrece comprimir los marcados) y se abre justo bajo el botón.
  2. Sin nada marcado: el menú es el de la carpeta del panel, aunque haya una fila con el cursor.
  3. En vista profunda, con archivos marcados de subcarpetas distintas: el menú de Windows no se
     abre y aparece el aviso «El menú de Windows requiere elementos de una misma carpeta.» (el
     Shell no arma un menú con elementos de carpetas distintas).
  4. Clic derecho → «Más opciones de Windows…»: el menú aparece donde se hizo el clic (antes
     quedaba corrido unos 30 px hacia arriba y a la izquierda), también con escala de pantalla
     de 125 % o 150 %.
  5. Achicar un panel de a poco: ‹ ⌄ › ⌄ ↑ a la izquierda y ☆, copiar, vista profunda y menú de
     Windows a la derecha siguen visibles; los ⌄ desaparecen a los 300 px y la ruta cede el ancho.
  6. «⋯» → Refrescar y «⋯» → Editar ruta funcionan; el ⌄ se ve atenuado sin historial y abre la
     lista cuando lo hay.
- **Lote A de integridad** (rama `fix/integridad-lote-a`), en la build instalada:
  1. Extraer un ZIP sobre una carpeta que ya tiene un archivo con el mismo nombre: el aviso de
     conflicto dice «Extraer», muestra tamaño y fecha de la entrada del ZIP y solo ofrece
     Sobrescribir, Saltar y Mantener ambos. Elegir Sobrescribir y cancelar a mitad: el archivo
     original sigue intacto.
  2. Sincronizar una carpeta con su carpeta padre: aparece el aviso de carpetas anidadas y no se
     propone ninguna acción.
  3. Con las operaciones en modo «En cola» (Configuración), lanzar una copia larga y luego otra; cancelar la
     segunda mientras espera: nunca arranca.
  4. El panel de Operaciones muestra el verbo e ícono reales al renombrar, crear, comprimir y
     extraer, y los textos de estado salen en el idioma elegido.
- **Copia hacia un USB FAT32/exFAT** de un archivo descargado de internet (tiene el flujo
  alternativo `Zone.Identifier`): confirmar que la copia termina bien y no falla por el flujo.
- **Política EFS → FAT.** Hoy un archivo cifrado con EFS copiado a un volumen sin EFS sale
  descifrado sin aviso (igual que antes del lote). Decidir si eso se mantiene o se avisa.
- **Tamaño de carpeta en OneDrive.** Calcular el tamaño de una carpeta de OneDrive (con archivos
  solo en línea) y confirmar que entra en ella y que no descarga los archivos.
- **Resaltado de cambios en vivo.** Ver en pantalla que el resaltado de un archivo nuevo aparece y
  se apaga a los 8 s, y que un renombrado en curso sobrevive a un archivo que aparece en la misma
  carpeta. Hoy solo lo cubren tests headless.
- **Abrir archivos desde el hilo del Shell (`ShellExecuteExW` + `SEE_MASK_NOASYNC`).** En el build
  instalado, con la aplicación destino CERRADA antes de cada caso, doble clic sobre: `.txt`,
  `.pdf`, `.docx` (Word, asociación DDE), un `.lnk`, un `.jpg` (Fotos, app de la Store) y un
  `.exe`; luego "Ejecutar como administrador" (aceptar y cancelar el UAC), "Abrir con…", una
  extensión sin asociación, y abrir carpeta en Explorer y en cada terminal. Cada documento debe
  abrirse cargado y sin esperas; la terminal, en la carpeta correcta.
- **Lote visual 0.5.7, en la build instalada** (los tests headless no lo cubren): progreso verde,
  amarillo, indeterminado y rojo en la barra de tareas de Windows (también tras sacar la ventana de
  la bandeja); clic en las filas del menú «⋯» y del menú «…» del breadcrumb; el punto de «nuevo»
  con su tooltip tras copiar archivos a una carpeta abierta; tooltips de Propiedades y del
  historial plegable del panel de Operaciones con el mouse real.
- **Memoria en ejecución, escenarios 5 y 6** de la línea base de
  [BENCHMARKS.md](BENCHMARKS.md): tras 20 previews (medición solo indicativa) y con el panel de
  operaciones con historial (no medido).

## 2. Pendientes del lote 0.5.7

Primero lo que nota el usuario:

- **"Nuevo" en el menú contextual.** Solo existe en el menú de *fondo* de carpeta
  (`IShellFolder::CreateViewObject`). Naygo arma el menú sobre ítems, incluso al hacer clic en
  zona vacía. Requiere un modo "fondo" en `crates/platform/src/context_menu.rs`: tarea aparte.
- **Enlaces al copiar/mover.**
  - Copiar un árbol con junctions o symlinks a carpeta informa un fallo por cada enlace. Falta la
    opción de recrear el enlace en el destino (los symlinks exigen privilegio o Modo de
    desarrollador).
  - Mover un enlace cuyo destino ya existe informa "no se pudo mover el enlace" en vez de un
    conflicto, y no aplica la política de conflictos.
- **Mismo archivo por otra ruta.** El aviso de conflicto de carpetas (`ops/mod.rs`,
  `folder_conflicts`) sigue comparando por texto: puede pedir conflicto para el mismo archivo y,
  con Reemplazar, abortar el plan. Con la política de conflicto "Renombrar", copiar sobre el
  mismo archivo ahora se omite en vez de crear "x (1)": confirmar que es lo deseado.
- **Acciones del Shell.** Hay un único hilo para abrir archivos, terminal y Explorador: un
  manejador colgado retrasa las acciones siguientes (la UI no se congela). Posible timeout o pool.
- **Shares caídos.** Hasta que llega la primera tabla de unidades, los listados con letra usan el
  cupo remoto.
- **Cola de acciones del Shell sin límite de edad.** Un manejador colgado (archivo en un share
  caído) retiene las órdenes siguientes y todas se ejecutan juntas al destrabarse, quizá un minuto
  después. Falta descartar las órdenes viejas con un aviso, o separar local y remoto.
- **Papelera.** Si el Shell no informa la ruta de aterrizaje, una restauración con colisión se
  informa como éxito (sin pérdida). Comparar por identidad y no por texto evitaría falsos "otro
  nombre" con rutas 8.3, `subst` o `\\?\`.
- **Metadatos de copia.** La copia por defecto de core (hoy solo la usan los tests y los
  consumidores fuera de Windows: las entregas ya usan el copiador de plataforma) aplica todos los
  bits de atributo del origen (incluidos OFFLINE/PINNED de OneDrive); conviene limitarla a solo
  lectura, oculto, sistema y archivo. La creación no se conserva igual en todos los caminos.
- **Textos sin clave i18n:** los detalles técnicos de `TrashError::Failed` y "worker de listado
  desconectado" (`listing.rs`). Los demás `Failed` del motor siguen en español (deuda previa); los
  de enlace, publicación e identidad ya tienen código y clave. En una entrega fallida esos motivos
  todavía salen en español aunque la interfaz esté en otro idioma.
- **Progreso de una operación con un fallo planificado de archivo:** el total de archivos lo
  cuenta pero el contador de hechos nunca lo suma, así que la barra no llega al total.
- **«Saltar» el archivo en curso.** El botón se ocultó del panel de operaciones (V8) porque
  `skip_op` es un no-op: el motor no sabe abortar el archivo actual y seguir con el siguiente.
  Volver a mostrarlo cuando exista una señal "saltar actual" en el motor (análoga a pausar/cancelar).
- **Reemplazar una carpeta que contiene un enlace o una subcarpeta ilegible** copia todo el árbol
  a la carpeta temporal y después lo descarta (no publica nada, no se pierde nada). Rechazarlo
  antes de copiar se implementó y se revirtió, porque el primer intento tenía tres defectos que
  el rediseño debe evitar: «Reintentar» ofrecía el enlace y nunca se podía confirmar (el fallo
  debe registrarse sobre la carpeta raíz, no sobre el enlace); el rechazo abortaba toda la
  operación y los demás elementos seleccionados no aparecían ni como fallidos ni como omitidos
  (debe rechazarse solo ese destino); y la revisión previa hacía un `stat` por archivo sin
  atender Cancelar. Falta además un test de Mover + Reemplazar con un enlace anidado que
  compruebe que el origen y el destino anterior sobreviven.
- **Mismo archivo, cuando no se puede comprobar.** Si el destino existe y no se puede abrir para
  leer (otro programa lo tiene en exclusiva, por ejemplo un `.pst`), el paso falla con cualquier
  política de conflicto, sin preguntar; antes «Saltar» lo omitía y «Conservar ambos» copiaba con
  otro nombre. Si es un elemento seleccionado, además no se ofrece en «Reintentar». Afinar:
  comprobar la identidad solo cuando la acción resuelta sea sobrescribir o renombrar el
  existente, y tratar el caso raíz como un paso fallido normal.
- **Enlaces a archivo en el listado:** como el listado ya no sigue enlaces, un enlace a archivo
  aparece sin tamaño, se ordena como 0, queda fuera de un filtro por rango de tamaño y la
  comparación de paneles lo marca distinto de un archivo igual. Su fecha es la del enlace.
- **Entrar a un junction cuyo destino es un recurso de red caído** todavía ocupa un cupo local
  mientras dura el intento: la ruta se clasifica por su letra de unidad.
- **Sobrescribir un destino de solo lectura que tiene otro hard link:** quitar el atributo afecta
  a todos los nombres del archivo, así que el otro nombre queda con el contenido antiguo y sin
  solo lectura. Si el reintento falla y tampoco se puede restaurar el atributo, no se informa.
- **Propuestas de rendimiento (decide Nicolás).**
  - Filas perezosas: guardar solo las claves y armar la fila al pedirla; ~100 MiB menos por cada
    100.000 filas.
  - Campos fijos de fila en vez de `cells: [string]` (toca `.slint`: es visual).
  - Índice por nombre en core para quitar el recorrido O(n) por evento.
  - Bajar de ~3,8 ms por evento con 100.000 filas: índice ruta→posición (~1,6 MiB por 100.000),
    índice de la entrada modificada desde core, o holgura de capacidad en `RowsModel`.
- **Instalador.** Pesa 32,6 MiB contra 14,3 MiB del portable (antes 65,8 MiB): la diferencia es el
  PDB, que va como componente opcional de símbolos. Decidir si se sigue incluyendo o se publica
  aparte.

Técnico (sin efecto visible):
- **Handles del proceso:** la medición final dio 357–366 handles con ventana, contra 333–342 en
  la medición anterior del mismo lote. Sin investigar; no crece en reposo. La medición final
  tampoco capturó el pico de memoria ni el CPU del listado inicial de 100.000 entradas.
- **Restos de la ola de arreglos del review final:** `copy_with_junction`
  (`ui-slint/src/ops_ctrl/mod.rs`, helper de tests) no tiene `cfg(windows)` y rompe el clippy
  opcional de Linux por `dead_code`; el test `shell_execute_ex_pide_noasync_y_sin_ui` compara una
  constante consigo misma; el comentario "Las cuatro claves" de `vm_builders.rs` quedó corto;
  mover con «Sobrescribir» sobre un destino de solo lectura en el mismo volumen funciona como
  copia + borrado y no tiene test propio.

- Medir un Mover durable de 5.000 archivos pequeños a un USB (`FlushFileBuffers` +
  `MOVEFILE_WRITE_THROUGH` por archivo) y dejar la cifra en BENCHMARKS.
- Retomar una operación interrumpida todavía hace I/O en el hilo de UI: `journal::scan` al arrancar y
  `resume_plan` (un `stat` por paso) al aceptar. Lanzar una operación ya no (`JournalSeed`), salvo
  `folder_conflicts` al terminar de planificar un Copiar o Mover (un `stat` por origen).
- Renombrar en lote desde la vista recursiva recorre todas las filas (dos veces) y la selección por
  cada archivo renombrado, en el hilo de UI (`deep_renames` en `listing.rs`). El panel normal ya no.
  Sin medir.

- Tests inestables bajo carga: `platform::preview_process` (timeout de procesos hijo).
- Build: medir A/B el tiempo del release (`line-tables-only` contra `debug = true` en el mismo
  commit, ~10 min más sin causa confirmada); verificar que el backtrace de la build `diag`
  conserva nombres de función; el clippy Linux de CI con `-p naygo-ui-slint` no cubre
  `naygo-ui-gen`; el `pub use naygo_ui_gen::*` puede sombrear nombres en silencio.
- Scripts de medición: `capture-w07-process.ps1` suma PIDs reutilizados en los campos `tree_*`;
  `measure-build.ps1` mide con ±0,5 s y no fija `CARGO_BUILD_JOBS`.
- Listados: un cambio de revisión de íconos cambia todas las claves de fila (n avisos);
  `update_rows` duplica bucles de puntos y resultados de búsqueda; `search_many::contains` hace un
  `symlink_metadata` extra por archivo.
- Operaciones: un `planned_failure` temprano levanta la barrera del journal (más
  `skipped_changed` al retomar); `create_dir_all` del padre descarta su error antes del rename de
  un enlace; un `stat` extra por archivo en red; `TempGuard` sin log si falla
  `symlink_metadata`; `Advise` sin `Unadvise` en errores tempranos de la restauración.
- Tests: identidad en `plan_transfer_with` sin test propio; el test de hard link no ejercita
  rename-falla→copia→borrado; los tests de textos usan claves, no las cadenas de los 10 idiomas;
  falta un test de extremo a extremo de una entrega con subcarpeta ilegible real.
- Menores: `eq_ignore_case_ntfs` aproxima `$UpCase`; `sync_file` pierde el error; `to_verbatim`
  usa `to_string_lossy` en UNC; el comentario "rename durable" exagera `WRITE_THROUGH`; doc
  duplicado de `fs_lister` (`sizing.rs:88-91`); `PostMoveItem` no mira `hrMove` y la caché de
  nombres queda vieja; `measure-build.ps1` no lista `rust-lld` y el quoting de `cmd /c`.
- Código: `return` redundante de `--shutdown` con `NAYGO_DEBUG_MULTI_INSTANCE`; el log de
  `batch_delete.rs` escribe el detalle crudo; helper de test duplicado en `config_ctrl.rs`.

## 3. Pendientes tras el lote visual 0.5.7

La propuesta visual quedó implementada (ver el CHANGELOG y
[`propuestas/propuesta-visual-0.5.7.html`](propuestas/propuesta-visual-0.5.7.html), que marca qué
punto se hizo). Quedan estos pendientes, de mayor a menor importancia.

Vista previa y discos:
- 3MF: faltan los colores propios de PrusaSlicer (`slic3rpe:mmu_segmentation` y los rangos de
  `Slic3r_PE_model.config`) y las texturas. La pintura de Bambu/Orca (`paint_color`) se probó solo
  con archivos sintéticos: falta un proyecto pintado real.
- Con el límite de imágenes en Alto (predeterminado) o Máximo, el lector ocupa todo el cupo de
  trabajo: si otro lector queda atascado en una unidad de red, la imagen espera hasta que termine
  su plazo (los reintentos ya se espacian a 250 ms).

Seguridad de datos y operaciones:
- Una entrega en ZIP verifica las copias, pero no relee el ZIP ya armado.
- El motor escribe el journal dos veces de más (dos flushes redundantes).
- «Reintentar» reconoce los fallos «ya publicado / origen conservado» por prefijos de texto en
  español (`PUBLISHED_TREE_SOURCE_KEPT`, `COPIED_SOURCE_KEPT`); migrarlos a `coded_failure`.
- Restaurar recibos viejos (sin ruta física) lee el `$I` de cada entrada de la Papelera: con una
  Papelera muy grande puede tardar segundos (corre en un worker, pero el deshacer espera).
- `restore_from_trash` corta en el primer recibo incierto y no intenta los siguientes del lote.
- Restaurar desde Papelera (`platform/src/trash.rs`) todavía manda sus motivos en español al panel
  de operaciones. La clave `undo.invalid` quedó sin uso.
- Deshacer: la comprobación ya tiene plazo (20 s sin avanzar), pero las operaciones mismas
  (planificar y mover) no: con una unidad colgada se cancelan a mano.
- Deshacer: una carpeta que volvió a medias queda como un `MoveBack` por archivo pendiente, sin
  huella (la carpeta original tampoco la tenía). No se pisa nada (la vuelta nunca reemplaza), pero
  no se detecta si ese archivo se editó después.
- Deshacer: la pregunta antes de volver a una carpeta con contenido no distingue una ajena de la que
  dejó un deshacer a medias (aparece en ambos casos).
- Deshacer: un nombre no recreable bloquea la entrada completa, no sólo ese elemento.
- Deshacer: en Windows un enlace movido se reconoce por su fecha de creación; si alguien lo borra y
  crea otro con el mismo nombre en unos segundos, NTFS puede repetir la fecha y no se detecta.
- Deshacer: una carpeta movida entera que alguien reemplazó por OTRA carpeta con el mismo nombre se
  devuelve igual (sólo se comprueba que siga siendo una carpeta: su fecha de creación no es fiable
  en algunos servidores). Nunca pisa nada en el origen.
- Deshacer: que un marcador de nube (OneDrive/Dropbox) no cuente como enlace no tiene test
  aislado (no se puede construir sin el proveedor); symlinks y junctions sí.
- Reintentar: `is_dir_source_kept_failure` reconoce «carpeta creada pero el origen no se pudo
  retirar» por un prefijo de texto, no por un código estructurado (`OpFailure`). Si cambia el
  mensaje, la oferta de reintento vuelve a excluir esos hijos en silencio (solo lo detecta el
  test). Pasarlo a un código.
- Papelera (Windows): `restore_counted` no cuenta como restaurado un recibo que sí volvió si la
  comprobación posterior da un error de E/S. Esa entrada queda bloqueada como «ocupado» (falla
  hacia el lado seguro).
- Papelera (Linux): `restore_from_trash_reporting` marca todo como no restaurado ante cualquier
  error que no sea `Partial`, aunque parte del lote haya vuelto.
- Deshacer: con `MoveBack` anidados (sólo se arman desde la vista profunda), `moved_under` podría
  dar por vuelto el contenido del padre cuando sólo volvió un hijo.
- `copy_file.rs` devuelve `AlreadyExists` al agotar los 8 nombres temporales: el usuario vería
  «ruta ocupada» en vez del motivo real.
- Historial: el botón «Deshacer» (86 px) corta el texto en alemán e hindi.
- Historial: `has_purpose(History)` cuenta también pestañas ocultas; en ese caso se comprueban
  todas las entradas aunque el panel no se vea.

Operaciones y barra de tareas:
- **«Saltar» el archivo en curso** (ver sección 2): el botón está oculto hasta que el motor lo soporte.
- **Barra de tareas sin el aviso `TaskbarButtonCreated`**: si Explorer se reinicia con una operación
  en curso, el progreso no reaparece solo (se reaplica al mostrar la ventana). Falta un hook en winit.
- **El porcentaje global excluye las operaciones en cola** y no entiende rutas `\\?\Volume{GUID}\` ni `\\.\`.
- `PREVIEW_RULES_REVISION` se sube a mano: olvidarlo no re-agrega reglas de preview nuevas.
- Panel de Operaciones: las carpetas vacías cuentan como «terminadas»; el plegado del historial no
  persiste y su encabezado no se alcanza con Tab; bajo 200 px de alto se recorta; a 520 px con
  idiomas largos no hay render de prueba.

Interfaz:
- **La tarjeta de la galería de temas** todavía muestra la muestra del color de resaltado, que ya
  no pinta nada (el campo salió del editor de temas).
- **El tooltip de la insignia «nuevo»** requiere salir y volver a entrar con el mouse cuando cambia
  el texto sin cambiar la cantidad (reorden con el mismo conteo).
- Propiedades: el tooltip puede parpadear si la información se actualiza sin parar (por ejemplo
  mientras avanza «Calcular tamaño»); cerrar el panel entero con el mouse encima no limpia el tip.
- El tooltip de maximizar dice «Maximizar/restaurar panel» (clave compartida con el atajo) y no
  «Maximizar o restaurar».
- Toolbar: las marcas ▾ de historial y de menús usan el color de texto general y no el de la
  toolbar; con tres grupos plegados a ancho 0 el modo compacto suma ~3 px de espaciado.
Tras el lote A de integridad (revisión externa del 2026-12-13):

- Al bloquear un reemplazo interrumpido, lanzar la recuperación del destino apartado (hoy se
  recupera al listar la carpeta padre).
- Sobrescribir al extraer reemplaza el archivo (rename): ya no conserva ACL, atributos, fecha de
  creación ni flujos alternativos del anterior. Documentarlo en la guía.
- Temporales `.<nombre>.naygo-part-<n>` huérfanos si la app cae a media extracción: nadie los limpia.
- Sincronizar `\\localhost\C$\carpeta` contra `C:\carpeta\sub` no se detecta como anidado.

- Breadcrumb: el piso del servidor en rutas UNC angostas muestra «ser…»; falta test del menú «…» en
  UNC y del foco tras elegir una fila del menú «⋯».

Salieron de paso, sin confirmar: los ajustes `toolbar_icon_style` y
`bar_position` se guardan pero la interfaz no los lee; `path-bar.slint` se importa y no se usa;
los colores por defecto de `theme.slint` ya no coinciden con `dark-blue.json`.

## 4. Extensiones

Diseño aprobado el 2026-12-27; por etapas y sin publicar hasta terminar la 3. Lo que ya existe está en
[ARQUITECTURA](ARQUITECTURA.md#extensiones-solo-en-la-compilación-interna).

**Para cerrar la etapa 1 (visores)**

- Medir: tamaño de `naygo.exe` con y sin extensiones, arranque y navegación, y un `.obj` de 1, 5 y 20 MB,
  también en un equipo lento.
- Con esas cifras, fijar el máximo del visor `.obj` (20 MB es provisorio) y confirmar los 5 s.
- Comprobar que la versión pública anterior conserva configuración y paneles con una extensión
  instalada.
- Validación de Nicolás con la versión interna.

**Etapa 2: paneles**

- Paneles acoplables de extensiones, con sus dos plazas y su tope de CPU.
- Tablas, listas de datos y gráficos simples, que también podrán usar los visores.
- Permiso `network-connections` y el panel Conexiones de red de ISGroth.

**Etapa 3: apertura a terceros**

- Las dos claves públicas de ISGroth, la vigente y la de reserva. Hoy la lista está vacía.
- Publicar `naygo-ext` y completar la [guía para autores](EXTENSIONES.md), con un panel de estadísticas del
  archivo como segundo ejemplo.
- Fijar el contrato `api: 1` y encender la feature en las versiones públicas.

**Detalles**

- El máximo de 10.000 funciones viene de `wasmi` y no se puede ajustar: podría rechazar un módulo
  legítimo muy grande.
- El texto de un visor se corta tras 200 letras tailandesas sin ningún espacio.
- «Restablecer todo» e importar una configuración aplican idioma y tema al instante; el set de íconos y
  otros ajustes visuales pueden necesitar reabrir Naygo. Falta comprobar cuáles.
- Dos procesos de Naygo sobre la misma carpeta pueden pisarse el índice de extensiones: falta un archivo
  de bloqueo en `extensions/`.
- Dibujar una escena 3D muy pesada no tiene plazo. También les pasa a los `.stl`.
- El perfil de AppContainer es el mismo para todas las versiones de Naygo y no se borra al desinstalar
  Naygo.
- Si el equipo se suspende mientras corre un visor, al volver cuenta como que se le acabó el tiempo.
- El arranque puede esperar hasta unos 0,4 s si un antivirus retiene el índice de extensiones.
- Dos nombres con letras parecidas de otro alfabeto («Naygo» con una «а» cirílica) se siguen viendo
  iguales en el selector de visores.

## 5. Deuda estructural (lotes propios, después de 0.5.7)

- Dividir `WorkspaceCtrl` (131 campos) en subcontroladores con un trait `poll() -> Changed`, para
  que el tick en reposo sea `all(idle)`. Uno por lote: ops, portapapeles, preview, árbol.
- Mover a `core` el parseo de ZIP/TAR de `preview.rs` y la máquina de deshacer/journal de
  `ops_ctrl`.
- Separar preview/metadata (3D, syntect, PDF) en un crate `naygo-preview` usado solo por el
  proceso de preview.
- Tests: módulo `test_support` compartido y `recv_timeout` en vez de sleeps.

## 6. Abierto en el backlog histórico

Las etiquetas (T-4, RP-…, E-…, secciones A, B, D y E) son las del
[backlog histórico](evidencia/backlog-historico-2026.md).

- **Firma de código del instalador (T-4).** El script ya firma si recibe `SignToolPath` y
  `CertificateThumbprint`; falta que ISGroth obtenga y autorice un certificado.
- **Aceptación nativa de rutas editables (RP-1/RP-2):** AltGr/IME, DPI/Narrador y UNC lenta o
  caída.
- **Aceptación de preview responsable (RP-4/RP-5):** instalación, RSS global y escenarios de
  escritorio y red. **RP-6/RP-7** (lectores e instrumentación) pendientes.
- **Visor STL/3MF:** aceptación manual del gesto de órbita.
- **Arrastre real desde la ventana de 7-Zip (E-2)** y WinRAR: archivo y carpeta, contenido y hash,
  conflicto y cancelación. La fixture existe (`scripts/prepare-e2-7zip-fixture.ps1`).
- **Aceptación visual pendiente:** selector de Espacios con rutas ausentes o remotas (E-4), orden de la toolbar (E-5) y toolbar adaptable en ancho
  compacto/amplio, con UIA/Narrador (E-6).

### Por confirmar con Nicolás

- **Menú de favoritos con ruta (E-3):** el histórico se contradice (una entrada dice que ya tuvo
  aceptación instalada y otra que sigue pendiente).
- **Plan de usabilidad 2026-09-04, etapas 0–7:** el histórico las deja sin marcar, casi todas con
  "validación instalada pendiente" (DPI, Narrador, red caída, cancelación de archivos grandes). No
  hay evidencia de su cierre ni de que sigan vigentes.
- **Traducción editorial** de las claves que se agregaron con respaldo en inglés en ocho idiomas
  (entregas de septiembre). El lote 0.5.7 tradujo sus claves nuevas en los 10 idiomas, pero no
  revisó las anteriores.
- Fuera de las secciones A, B, D y E, el histórico deja abiertos W-07, W-12 remoto, W-13–W-14
  ([plan](plans/2026-10-13-mejoras-y-ejecucion-luna.md)) y el port a Linux L-00–L-14
  ([plan](plans/2026-10-13-linux-ubuntu-luna.md)).

---

Histórico: [backlog hasta el 2026-11-24](evidencia/backlog-historico-2026.md).
