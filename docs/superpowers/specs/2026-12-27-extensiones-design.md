# Extensiones para Naygo

Diseño del 27 de diciembre de 2026. **Estado: aprobado por Nicolás el 27 de diciembre de
2026.** La fase 0 terminó y confirmó `wasmi`, 20 MB como tope provisorio del visor `.obj` y AppContainer
sin agregar permisos: [medición](../../evidencia/MEDICION-extensiones-fase0.md).

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
SPDX-License-Identifier: MIT

Cómo leerlo: **[N]** marca lo que decidió Nicolás en la conversación. **[P]** marca una propuesta
que aprobó junto con este documento.

## 1. Qué es y para qué

Un sistema para ampliar Naygo sin tocar su código: visores para tipos de archivo que hoy no abre y
paneles especiales, como uno que muestre las conexiones de red del equipo. ISGroth publica las
suyas y cualquier persona puede importar las propias o las de terceros.

La idea de seguridad viene de las extensiones de Chrome: cada una declara sus permisos, el usuario
los ve antes de instalar y Naygo los hace cumplir.

### Objetivos

- Cualquier persona puede escribir e importar una extensión. [N]
- Las de ISGroth son las confiables; las externas llevan una advertencia clara. [N]
- Cada extensión tiene sus propios permisos, tomados de un catálogo cerrado que define Naygo y que
  crece con el tiempo. [N]
- Cada extensión declara su licencia y si recopila información o interactúa hacia afuera. [N]
- Una actualización muestra qué cambió. [N]

### Lo que no entra en la primera versión

- Acceso a internet. [N]
- Modificar archivos, cerrar programas o cualquier otra acción sobre el equipo: las extensiones
  solo informan. [N]
- Correr en segundo plano. [N]
- Catálogo en línea o búsqueda de actualizaciones: solo se instala por archivo. [N]
- Sacar del núcleo los visores de STL/3MF y de comprimidos: se quedan donde están. [N]
- Campos propios en el panel Propiedades. Sus lectores corren hoy dentro del proceso principal
  (`crates/core/src/metadata/mod.rs`) y habría que aislarlos antes. Un panel que siga al archivo
  seleccionado cubre lo mismo. [P]
- Un servidor MCP (sección 11).

### Lo que lo haría fracasar aunque funcione

- Que Naygo navegue más lento, arranque más lento o consuma más cuando no hay extensiones en uso.
- Que una extensión pueda hacer algo que su ficha dice que no puede.
- Que una extensión se vea como parte de Naygo sin decir de quién es.

## 2. Punto de partida en el código

| Pieza actual | Qué aporta | Qué le falta |
|---|---|---|
| `platform/src/preview_process.rs` | Proceso aparte con tope de 192 MiB, 5 s y sin subprocesos (las imágenes usan topes mayores) | No impide leer otros archivos ni usar la red |
| `platform/src/preview_animation_process.rs` | Proceso que vive mientras se ve, con tope de CPU | Lo usan todas las imágenes, fijas y animadas: adaptarlo para paneles no debe alterar ese camino |
| `core/src/preview_wire.rs` | Respuestas con límites: texto, imagen, mensaje, escena 3D | No tiene tablas ni datos de panel |
| `PanePurpose` en `core/src/workspace/mod.rs` | Tipos de panel | Es una lista fija |
| `ui-slint/src/packs.rs`, `core/src/icon_pack.rs` | Importar paquetes ZIP validados | No hay firma ni permisos |

Naygo no tiene hoy código de red propio, y este diseño lo mantiene así.

## 3. Enfoques comparados

### Mecanismo

| | A. WebAssembly dentro del proceso aislado | B. Programa `.exe` dentro de AppContainer | C. Script (JavaScript o Lua) |
|---|---|---|---|
| Contención | Parte sin acceso a nada: solo puede llamar a lo que Naygo le ofrece | La impone Windows; hay que cerrar cada puerta | Parecida a A |
| Velocidad | Menor que nativo; depende del motor | Nativa | La más baja para leer formatos binarios |
| Para el autor | Rust, C, C++ y otros lenguajes que compilen a WASM | Cualquier lenguaje | Lo más fácil |
| Riesgos | Fallas del propio motor | Antivirus ante `.exe` desconocidos; permisos de carpeta en la versión portable | Motor grande y API propia que mantener |

Se descarta cargar DLL de terceros dentro de Naygo: no tiene contención y una falla bota la app.

**Elegido: A. [P]** Es el único que parte sin acceso a nada, así que la ficha de permisos dice la
verdad por construcción.

### Motor de WebAssembly

| | Intérprete (`wasmi`) | Compilador (`wasmtime` con Cranelift) |
|---|---|---|
| Velocidad | Bastante menor. Referencia: el intérprete del propio Wasmtime se declara unas 10 veces más lento que nativo. No encontré una cifra directa para `wasmi` | Cercana a nativo |
| Seguridad | No genera código máquina | En 2026 se publicaron fallas de Cranelift que permitían salir del aislamiento |
| Carga | Lee el módulo original | Para no compilar en cada uso hay que guardar código compilado, que solo es seguro si nadie lo alteró |
| Licencia | MIT o Apache-2.0 | Apache-2.0 con excepción LLVM |

**Elegido: el intérprete. [P]** Naygo no se actualiza solo: una falla del motor quedaría abierta en
cada equipo hasta que su dueño instale otra versión. Conviene el motor con menos superficie. La
velocidad pesa menos porque el STL, con archivos de cientos de MB, se queda en el núcleo.

El contrato no depende del motor. Si la medición de la fase 0 no alcanza, se cambia el motor sin
tocar las extensiones.

## 4. Qué puede agregar una extensión

**Visor.** Declara las extensiones de archivo que abre y aparece en la Vista previa. Devuelve una
de las piezas de abajo.

**Panel.** Se abre desde el mismo menú que los demás y se acopla igual. Puede ser independiente o
seguir al archivo seleccionado.

En ambos casos la extensión entrega datos y Naygo los dibuja con piezas propias: texto, lista de
datos (etiqueta y valor), tabla, imagen, escena 3D y gráfico simple de barras o líneas. Así
respetan el tema y funcionan con teclado. Una extensión no puede dibujar una interfaz propia. [P]

```text
┌ Conexiones de red ─────────────── ⟳ cada 5 s ┐
│ Filtrar: [chrome          ]                  │
│ Programa     Destino           Puerto Estado │
│ chrome.exe   142.250.0.14      443    Activa │
│ 1 conexión          [Copiar] [Ir al programa]│
└──────────────── extensión externa · J. Pérez ┘
```

Acciones disponibles, todas ejecutadas por Naygo y solo tras un clic del usuario [P]:

- ordenar, filtrar y refrescar (ordenar y filtrar no llaman a la extensión);
- copiar como texto plano;
- ir a una carpeta en el panel de archivos activo, solo en unidades locales. Se rechazan rutas UNC,
  de dispositivo y unidades de red, porque abrir `\\servidor\…` ya es una conexión hacia afuera y
  serviría para sacar datos.

El texto de una extensión se muestra como texto: sin HTML, sin enlaces activos y sin caracteres de
control ni de cambio de dirección que permitan disfrazar un nombre.

### Quién abre cada tipo

- Un tipo que Naygo no abre queda asignado a la extensión al instalarla.
- Un tipo que Naygo ya abre sigue con el visor de Naygo hasta que el usuario elija el otro.
- Si dos extensiones ofrecen el mismo tipo, sigue la que estaba y el usuario puede cambiarla.
- Desactivar un tipo en las reglas de Vista previa vale también para las extensiones.

## 5. Permisos

Sin permisos, una extensión solo puede calcular y devolver datos. Catálogo de la primera versión:

| Permiso | Lo que ve el usuario | Qué entrega |
|---|---|---|
| `selected-file` | «Leer el archivo que selecciones» | Nombre, tamaño, fecha y contenido de ese archivo. No entrega la ruta completa ni otros archivos de la carpeta |
| `network-connections` | «Ver las conexiones de red de este equipo» | Protocolo, direcciones y puertos, estado, programa y su ruta. Sin resolver nombres, porque eso consulta la red |

- Un visor necesita `selected-file`; un panel que sigue la selección, también.
- Los permisos se aceptan en bloque al instalar. Para quitar uno, se desactiva la extensión. [P]
- Un permiso que esta versión de Naygo no conoce hace que se rechace la instalación, con un mensaje
  que nombra el permiso y pide una versión más nueva.
- Agregar un permiso al catálogo exige su propio spec corto: qué entrega, qué riesgo trae y qué
  frase ve el usuario. [P]

Reservados para más adelante, sin implementar: internet por servidores declarados y con registro,
segundo plano, y acciones sobre archivos a través del motor de operaciones, con confirmación y
Deshacer.

### Qué se garantiza y qué no

- **Lo hace cumplir Naygo:** a qué datos accede y qué acciones existen.
- **Solo lo declara el autor:** para qué usa los datos. Naygo muestra la declaración entre comillas
  y con el nombre del autor, y no la presenta como verificada.
- En la primera versión una extensión no tiene cómo enviar datos ni guardar información entre usos.

## 6. Dónde corre y con qué límites

```text
Naygo (UI) ── worker supervisor ── proceso aislado (naygo.exe en modo interno)
                                     └ motor WASM ── extensión
                                          ▲ solo las funciones de sus permisos
```

- El módulo nunca se carga en el proceso principal. El modo interno sigue el patrón de
  `--naygo-preview-reader-v1` y se niega a trabajar si no está contenido.
- **Visor:** un proceso por archivo, con 192 MiB y 5 s, los límites del lector de texto, PDF y 3D. Usa las dos plazas de
  la Vista previa.
- **Panel:** un proceso que vive mientras el panel se ve y termina al ocultarlo, como las
  animaciones, con el mismo tope de CPU. Tiene dos plazas propias, para no frenar la Vista previa. Si
  hay más paneles visibles, los demás avisan que esperan. [P]
- Un panel declara cada cuánto se refresca, con mínimo de 2 s. No se pide otro refresco mientras el
  anterior no responda, y cada respuesta tiene 5 s. [P]
- Todo se cancela al cambiar de archivo, ocultar el panel o cerrar Naygo.
- Los datos que exige un permiso los obtiene Naygo en un worker, nunca en el hilo de UI.
- Topes de respuesta [P]: texto de 1 MiB, imagen de 2048 × 2048 y escena de 48 MiB, que son los
  actuales; tabla de 5.000 filas y 16 columnas dentro de 1 MiB; gráfico de 1.000 puntos. Se validan
  antes de reservar memoria.
- **Segunda barrera [P]:** correr ese proceso dentro de un AppContainer de Windows, sin disco ni red,
  por si falla el motor. Hay que comprobar en la fase 0 que arranque desde la carpeta de la versión
  portable. Si no es viable, se le presenta a Nicolás con alternativas antes de seguir.
- Funciona solo en Windows, igual que el lector aislado actual.

## 7. El paquete `.naygoext`

Es un ZIP con `manifest.json`, `module.wasm`, `LICENSE`, ícono y textos traducidos opcionales, y la
firma. Topes [P]: 16 MiB comprimido, 32 MiB descomprimido y 8 MiB para el módulo.

```json
{
  "schema": 1,
  "api": 1,
  "id": "cl.isgroth.conexiones",
  "version": "1.0.0",
  "name": "Conexiones de red",
  "author": { "name": "ISGroth", "url": "https://…" },
  "license": "MIT",
  "permissions": ["network-connections"],
  "runs": "visible",
  "panels": [{ "id": "main", "title": "Conexiones de red", "refresh_seconds": 5 }],
  "viewers": [],
  "privacy": { "collects_statistics": false, "servers": [], "statement": "No recopila datos." }
}
```

- Son obligatorios la licencia y la sección `privacy`. Sin ellas no se instala.
- `runs` solo acepta `visible`. Un valor desconocido se rechaza igual que un permiso desconocido.
- En la primera versión `servers` debe ir vacío, porque no existe el permiso de internet.
- `schema` es la versión del manifiesto y `api` la del contrato con el módulo. Naygo rechaza una
  mayor que la suya. Un cambio incompatible crea `api: 2` y Naygo sigue aceptando la 1. [P]
- El contrato son mensajes con largo y tipo validados, no estructuras de Rust, para que se pueda
  escribir en otros lenguajes.
- La página del autor se muestra como texto que se puede copiar.

### Firma

- Todo paquete va firmado con la clave de su autor; la herramienta para autores la genera. La firma
  cubre todos los archivos.
- El primer paquete instalado liga el `id` a esa clave. Una actualización con otra clave se rechaza.
- Si un autor pierde su clave, el usuario tiene que desinstalar y volver a instalar.
- Las de ISGroth se reconocen por una clave pública incluida en Naygo. La clave privada la guarda
  Nicolás fuera del repositorio y del CI: firma en su equipo y sube a mano los paquetes a
  la versión publicada. [P]
- Naygo incluye dos claves públicas de ISGroth, la vigente y una de reserva. Si la vigente se pierde
  o se filtra, se firma con la reserva y la versión siguiente de Naygo retira la otra. [P]
- Hay una clave de desarrollo, aceptada solo en compilaciones que no se distribuyen. [P]
- La firma prueba que el autor es el mismo de antes, no que sea buena persona. La ficha de una
  externa lo dice.

## 8. Instalar, actualizar y quitar

Se importa desde **Configuración → Extensiones**, una categoría nueva. Se valida en un worker antes
de mostrar la ficha:

```text
Instalar «Conexiones de red» 1.0.0
⚠ Extensión externa. ISGroth no la revisó ni responde por ella.

Autor     J. Pérez              Licencia  GPL-3.0
Podrá     · Ver las conexiones de red de este equipo
No podrá  · Leer tus archivos  · Conectarse a internet
          · Cambiar nada en tu equipo
El autor declara: «No recopila datos.»
                                   [Cancelar]  [Instalar]
```

- El foco parte en Cancelar. Las de ISGroth muestran la misma ficha sin la advertencia, y corren con
  los mismos límites: un archivo malicioso también puede explotar un error nuestro. [P]
- **Actualizar** es importar una versión más nueva. La ficha marca lo que cambió en permisos,
  licencia, autor y privacidad. La versión anterior sigue en uso hasta que el usuario acepta. [P]
- Importar una versión más antigua pide confirmación aparte. [P]
- La lista permite ver la ficha, activar o desactivar, elegir los tipos de archivo y desinstalar.
- **Desinstalar** borra sus archivos y asignaciones y cierra sus paneles. **Desactivar** conserva
  todo, y el panel muestra un aviso en su lugar.
- Se guardan en una carpeta `extensions` junto a la configuración de Naygo, con el hash y los
  permisos aceptados. Si el contenido no coincide con ese hash, no se ejecuta.
- Exportar o importar la configuración (`.naygoconf`) no incluye ni activa extensiones. [P]
- Naygo puede traer una lista de extensiones bloqueadas, que se actualiza con cada versión. [P]
- Los textos de Naygo van en los 10 idiomas. Los de la extensión los pone su autor.

### Compatibilidad con versiones anteriores de Naygo

Un tipo de panel o modo de vista desconocido hace fallar la lectura completa de `workspace.json` o
`settings.json`, y una versión anterior partiría con valores de fábrica. Por eso [P]:

- los paneles de extensiones van en un campo adicional de `workspace.json`, y en `purposes` figuran
  como un tipo que ya existe;
- las asignaciones de tipos de archivo van en un archivo propio, no en las reglas de Vista previa.

## 9. Cuando algo falla

| Situación | Qué ve el usuario |
|---|---|
| Se cae, tarda demasiado o responde mal | Aviso en ese panel con el nombre de la extensión y «Reintentar». Si Naygo también abre ese tipo, además «Usar el visor de Naygo» |
| Falla 3 veces seguidas | Queda en pausa hasta que el usuario la reactive [P] |
| Falta, está bloqueada o cambió en disco | Aviso en su lugar; la disposición de paneles se conserva |
| Paquete dañado, sin firma o incompatible | No se instala y se explica el motivo |

Los fallos quedan en el log de Naygo con el `id` y la versión, sin el contenido del archivo. Nunca
se reintenta fuera del proceso aislado.

## 10. Construcción

Es un proyecto por etapas; cada una termina con algo que se puede probar.

0. **Prueba desechable.** Un módulo mínimo en `wasmi` dentro del proceso aislado. Mide cuánto crece
   `naygo.exe`, cuánto demora un visor y cuánto cuesta un panel abierto, y comprueba el AppContainer
   desde la carpeta portable y la instalada. Mide también un `.obj` de 1, 5 y 20 MB. Nicolás ve las
   cifras antes de seguir y, si no alcanzan, decide entre otro motor, otro límite u otro visor.
1. **Visores.** Paquete, firma, ficha, Configuración → Extensiones y un visor de ISGroth para
   archivos 3D `.obj` de hasta 20 MB, que prueba la lectura de archivos y la escena 3D. Los más
   grandes muestran el aviso de archivo muy grande. [P]
2. **Paneles.** Paneles acoplables; tablas, listas de datos y gráficos, que desde aquí también pueden
   usar los visores; el permiso `network-connections` y el panel Conexiones de red de ISGroth.
3. **Apertura a terceros.** Guía para autores, la herramienta de empaquetar y firmar (interna desde
   la etapa 1) lista para publicarse, y un ejemplo
   completo: un panel de estadísticas del archivo seleccionado. Recién aquí se congela `api: 1`.

Las etapas 0 a 2 son internas: las versiones públicas de Naygo no muestran Extensiones ni aceptan
paquetes hasta terminar la 3. Así el contrato se puede corregir sin romperle nada a nadie. [P]

Las extensiones de ISGroth se publican como archivos `.naygoext` junto a cada versión de Naygo, no
dentro del instalador. [P]

### Criterios de aceptación

- Sin extensiones instaladas: ningún proceso nuevo y ninguna diferencia medible al arrancar o
  navegar, según [BENCHMARKS](../../BENCHMARKS.md).
- Metas para confirmar en la fase 0 [P]: `naygo.exe` crece como máximo 2 MiB; un visor muestra un
  archivo de 1 MB en menos de 500 ms y un `.obj` de 20 MB dentro de los 5 s; un panel que refresca
  cada 5 s usa menos de 1 % de CPU en promedio.
- Pruebas con extensiones hostiles: ciclo infinito, memoria sin fin, respuesta truncada o gigante,
  llamada a una función sin permiso, ruta UNC en «ir a la carpeta», texto disfrazado, ZIP con rutas
  que escapan y paquete alterado después de firmar.
- Cancelar u ocultar termina el proceso, y ningún camino hace I/O en el hilo de UI.
- Volver a la versión anterior de Naygo conserva configuración y paneles.
- Dependencias nuevas solo con licencias permisivas, anotadas en `THIRD-PARTY-NOTICES.md`.

### Queda a criterio de quien construya

La forma exacta de los mensajes, el algoritmo de firma y su biblioteca (dentro de lo estándar), si
el archivo se entrega como handle o por bloques, los nombres de módulos y el detalle visual de
Configuración → Extensiones, siguiendo las pantallas actuales.

## 11. MCP: aparte y después

No forma parte de este diseño. [P] Una extensión corre dentro de Naygo y le entrega datos; un MCP es
un programa externo que le da órdenes a Naygo. Son riesgos distintos y merece su propio spec. Punto
de partida para esa conversación: apagado por defecto, solo local, primero lectura (selección y
búsqueda) y después operaciones con confirmación y Deshacer.

## 12. Fuentes

- [Wasmtime: política de versiones](https://docs.wasmtime.dev/stability-release.html)
- [Wasmtime: carga de módulos compilados](https://docs.rs/wasmtime/latest/wasmtime/struct.Module.html)
- [Wasmtime: velocidad del intérprete Pulley](https://docs.wasmtime.dev/examples-pulley.html)
- [Avisos de seguridad de Wasmtime, abril de 2026](https://bytecodealliance.org/articles/wasmtime-security-advisories)
- [Fallas de Cranelift, octubre de 2026](https://corgea.com/research/cve-2026-115893-115889-115892-wasmtime-cranelift-sandbox-escape/):
  fuente secundaria vista solo en resultados de búsqueda; falta contrastarla con el aviso oficial.
- [wasmi: licencia y auditorías](https://docs.rs/crate/wasmi/latest/source/README.md)
- [Aislamiento AppContainer](https://learn.microsoft.com/en-us/windows/win32/secauthz/appcontainer-isolation)
