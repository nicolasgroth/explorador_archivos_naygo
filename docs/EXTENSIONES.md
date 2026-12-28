# Extensiones de Naygo — guía para autores

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.

SPDX-License-Identifier: MIT

> **En construcción.** Hoy las extensiones solo funcionan en la compilación interna de Naygo. Las
> versiones públicas no traen Configuración → Extensiones ni aceptan paquetes. El contrato `api: 1` es
> provisorio y puede cambiar hasta que se abra a terceros.

Una extensión le agrega a Naygo un **visor**: muestra en la Vista previa un tipo de archivo que Naygo
no abre, o lo muestra de otra forma. Es un módulo de WebAssembly dentro de un paquete firmado
(`.naygoext`). El código vive en `crates/core/src/extensions/` y el ejemplo completo es el visor de
archivos `.obj`, en [`extensions/obj/`](../extensions/obj/).

## Qué puede y qué no puede

| Puede | No puede |
|---|---|
| Leer el archivo que la persona selecciona | Leer otros archivos, ni saber la ruta de ese |
| Saber su nombre, tamaño y fecha, y el idioma de Naygo | Conectarse a internet |
| Devolver texto, una imagen, una escena 3D o un mensaje | Dibujar una interfaz propia |
| | Escribir archivos, abrir programas o cambiar algo del equipo |
| | Correr en segundo plano, ni guardar datos entre un uso y otro |

El módulo solo puede llamar a las funciones que le da Naygo. Además corre en un proceso aparte, sin
acceso a los archivos de la persona ni a la red, y ese proceso termina al mostrar el archivo o al
cambiar a otro.

## La carpeta de una extensión

Lleva exactamente tres archivos. Cualquier otro hace que no se arme el paquete.

| Archivo | Qué es | Máximo |
|---|---|---|
| `manifest.json` | La descripción de la extensión | 64 KiB |
| `module.wasm` | El módulo compilado | 8 MiB |
| `LICENSE` | El texto de su licencia | 1 MiB |

El paquete es un ZIP con esos tres y `signature.json`, que agrega la herramienta. Comprimido puede
medir hasta 16 MiB.

## El manifiesto

Este es el del visor `.obj`:

```json
{
  "schema": 1,
  "api": 1,
  "id": "cl.isgroth.visor-obj",
  "version": "1.0.0",
  "name": "Visor de archivos OBJ",
  "author": { "name": "ISGroth", "url": "https://github.com/nicolasgroth/explorador_archivos_naygo" },
  "license": "MIT",
  "permissions": ["selected-file"],
  "runs": "visible",
  "panels": [],
  "viewers": [{ "id": "obj", "extensions": ["obj"], "max_file_mb": 20 }],
  "privacy": { "collects_statistics": false, "servers": [], "statement": "No recopila datos." }
}
```

Todos los campos son obligatorios y uno desconocido se rechaza.

| Campo | Qué se acepta |
|---|---|
| `schema`, `api` | `1` |
| `id` | Hasta 64 caracteres, en partes separadas por puntos: `a-z` y `0-9`, y guiones desde la segunda parte. No cambia nunca: identifica a tu extensión |
| `version` | `mayor.menor.parche`, sin ceros a la izquierda |
| `name`, `license` | De 1 a 60 caracteres |
| `author` | `name`, de 1 a 60; `url`, hasta 200 o vacía. La dirección se muestra como texto, no como enlace |
| `permissions` | `["selected-file"]`. Un visor lo necesita |
| `runs` | `"visible"` |
| `panels` | `[]`. Los paneles todavía no existen |
| `viewers` | De 1 a 8, cada uno con `id`, `extensions` y `max_file_mb` |
| `id` de un visor | Hasta 32 caracteres: `a-z`, `0-9` y guiones. No se repite entre los visores |
| `extensions` | De 1 a 16 tipos de archivo, sin el punto. Cada uno, hasta 16 caracteres de `a-z` y `0-9`. Un tipo va en un solo visor |
| `max_file_mb` | De 1 a 64, en MiB. Un archivo más grande no se abre: Naygo muestra un aviso |
| `privacy` | `collects_statistics`, `servers` vacío, porque no hay acceso a internet, y `statement`, de 1 a 400 caracteres |

Un texto que no cumple esto también hace que se rechace el paquete:

- Va en una sola línea, sin caracteres de control ni de cambio de dirección.
- No parte ni termina con un espacio.
- Lleva al menos una letra o un número.
- No lleva caracteres que no se ven, como el espacio de ancho cero o el guion opcional. Se aceptan los
  que hacen falta para escribir bien: los de unión del persa y de los emojis, y los que eligen la forma
  de un carácter.

Naygo no traduce lo que escribes tú, y lo muestra entre comillas y a tu nombre.

## El contrato con el módulo

El módulo exporta:

| Exporta | Para qué |
|---|---|
| `memory` | Su memoria |
| `alloc(largo: u32) -> u32` | Entrega dónde escribir el pedido |
| `run(puntero: u32, largo: u32) -> u64` | Hace el trabajo. Devuelve el puntero de la respuesta en los 32 bits altos y su largo en los bajos |

Y puede importar, desde `naygo`:

| Importa | Qué hace |
|---|---|
| `file_size() -> u64` | El tamaño del archivo |
| `file_read(desde: u64, puntero: u32, largo: u32) -> u32` | Copia un trozo del archivo en tu memoria y devuelve cuánto copió. Puede ser menos de lo pedido; `0` es el final |

Si importa otra cosa, no se ejecuta. Si el sistema falla al leer el archivo, el módulo se detiene ahí
mismo y la falla no se le cobra a la extensión.

El pedido es un JSON:

```json
{ "api": 1, "viewer": "obj", "language": "es",
  "file": { "name": "pieza.obj", "size": 1234, "modified": 1767225600 } }
```

`viewer` es el `id` del visor en el manifiesto. `modified` va en segundos Unix y puede ser `null`.
Conviene ignorar los campos que no conozcas.

La respuesta parte con un byte que dice qué es. Los números van en little-endian:

| Byte | Contenido | Máximo |
|---|---|---|
| `1` | Texto UTF-8 | 1 MiB. Se muestran hasta 250 líneas de 1.000 caracteres |
| `2` | Imagen: ancho y alto (`u32`) y los píxeles RGBA | 2048 × 2048 |
| `3` | Escena 3D, en el formato de abajo | 48 MiB y 2.000.000 de triángulos |
| `4` | Un mensaje para la persona, en UTF-8. Por ejemplo, por qué no se puede mostrar el archivo | 600 caracteres y 12 líneas; el resto se corta |

Un texto o un mensaje con letras muy anchas o muy altas se puede cortar antes, para que quepa en lo que
Naygo puede dibujar. Lo cortado termina en «…» o se avisa bajo el texto.

La escena lleva, en orden:

1. Cantidad de vértices, cantidad de triángulos y largo de la unidad: tres `u32`. Si la cantidad de
   triángulos tiene encendido el bit más alto, la escena trae colores.
2. Los vértices, con tres `f32` cada uno. Todos tienen que ser finitos.
3. Los triángulos, con tres `u32` cada uno: la posición de sus vértices, desde 0.
4. Si trae colores, cinco bytes por triángulo: `1` y el color RGBA, o cinco ceros si no tiene.
5. La unidad de medida en UTF-8, hasta 128 bytes. Puede ir vacía.

No puede sobrar ni faltar nada: Naygo revisa la respuesta completa antes de mostrarla.

## Los límites

| Qué | Máximo |
|---|---|
| Tiempo del módulo por archivo | 5 s. Lo que tarda en partir el proceso aislado no se descuenta |
| Memoria del módulo | 128 MiB |
| Funciones | 10.000. Si el código suma 1.000 bytes o más, cada función debe medir en promedio al menos 40 |
| Variables globales | 1.000 |
| Segmentos de datos, y de elementos | 1.000 de cada uno |
| Parámetros por función, y resultados | 32 de cada uno |
| Tablas, y elementos de la tabla | 1, con 10.000 |
| Memorias | 1 |

`naygo-ext pack` compila el módulo con el mismo motor de Naygo, sin ejecutarlo, y no arma el paquete si
Naygo no lo podría cargar, si importa algo que no se le concede, o si le falta `memory`, `alloc` o
`run`. Los límites de memoria y de tiempo, y el de la tabla, recién se ven al ejecutarlo.

- **Pide de una vez la memoria grande.** Crecer copia todo lo anterior, y el proceso completo tiene
  192 MiB. Creciendo de a poco solo se llega a unos 64 a 67 MiB. El visor `.obj` calcula lo que
  necesita con el tamaño del archivo y lo reserva al partir.
- **Naygo interpreta el módulo**, así que corre bastante más lento que un programa normal. Compila
  para velocidad, no para tamaño.
- **No hay hilos ni SIMD.**
- **20 MB es el tamaño de archivo con el que se está probando el visor `.obj`.** Es provisorio.

## Armar y firmar

Necesitas Rust y el código de Naygo. Los comandos se escriben desde la carpeta `extensions/`.

**1. Crea tu clave, una sola vez.** Guárdala fuera del repositorio:

```bash
cargo run --locked -p naygo-ext -- keygen <archivo-de-tu-clave>
```

Muestra también tu clave pública. No reemplaza un archivo que ya exista.

**2. Compila el módulo.** Con el visor `.obj`:

```bash
rustup target add wasm32-unknown-unknown
cargo build --locked --profile guest --target wasm32-unknown-unknown -p visor-obj
```

Queda en `target/wasm32-unknown-unknown/guest/visor_obj.wasm`. Tu proyecto tiene que ser una
biblioteca `cdylib`, como [la del ejemplo](../extensions/obj/Cargo.toml).

**3. Junta los tres archivos** en una carpeta nueva: `manifest.json`, `LICENSE` y el módulo, con el
nombre `module.wasm`.

**4. Arma el paquete.** La salida tiene que terminar en `.naygoext`:

```bash
cargo run --locked -p naygo-ext -- pack <carpeta> <salida.naygoext> --key <archivo-de-tu-clave>
```

**5. Revísalo.** Muestra el manifiesto, el origen, la clave pública y el SHA-256:

```bash
cargo run --locked -p naygo-ext -- inspect <salida.naygoext>
```

Un paquete firmado con tu clave aparece como de origen `externa`.

Para hacer pruebas también existe `--dev`, en vez de `--key`. Firma con una clave de desarrollo que
es pública: no protege nada y no sirve para publicar. `scripts/build-extensions.sh` hace los pasos 2 a
4 con ella para las extensiones de ISGroth, y deja los paquetes en `extensions/dist/`.

### Cuida tu clave privada

- El archivo que creó `keygen` **es** tu clave, sin contraseña. Quien lo tenga puede publicar
  actualizaciones a tu nombre.
- No la subas a un repositorio ni la compartas.
- Guarda una copia en otro lugar seguro. El primer paquete que instala una persona liga tu `id` a tu
  clave: si la pierdes, ya no puedes actualizar esa extensión, y quien la tenga deberá desinstalarla
  antes de instalar otra firmada con una clave nueva.

## Probarla en Naygo

1. Usa la compilación interna (ver [BUILD.md](BUILD.md#versión-interna-con-extensiones)).
2. En **Configuración → Extensiones** elige **Importar…** y abre el paquete. La ficha muestra lo que
   verá quien la instale.
3. Selecciona un archivo de ese tipo con la Vista previa abierta. Si Naygo ya lo abría, elige tu visor
   en **Tipos de archivo…**.

Si algo falla, la Vista previa muestra un aviso y el motivo queda en el registro de Naygo
(`naygo-<fecha>.log`, junto a `naygo.exe`), en una línea con `[extensión]` después de la fecha y la hora.
Después de tres fallas seguidas la extensión queda en pausa, y se reactiva en la misma página.

Para probar la lógica sin Naygo, sepárala de lo que habla con el anfitrión. En el visor `.obj`, `view`
recibe una función que lee, y sus pruebas corren con `cargo test -p visor-obj`.

## El visor `.obj` por dentro

- `mod guest`, al final de [`lib.rs`](../extensions/obj/src/lib.rs), es todo el contrato: las dos
  funciones que importa, `alloc` y `run`.
- `view` lee el archivo por bloques de 64 KiB, sin cargarlo entero.
- `Geometry` arma la escena directamente en su formato de salida, para no tenerla dos veces en
  memoria.
- Ante un archivo que no puede mostrar devuelve un mensaje, en español o en inglés según `language`.
  Un mensaje no cuenta como falla.
