# Validación: proceso aislado de extensiones por ubicación

27 de diciembre de 2026. Rama `feat/extensiones-etapa1`.
Diseño: `docs/superpowers/specs/2026-12-27-extensiones-design.md`, sección 6.

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
SPDX-License-Identifier: MIT

## Resultado

El proceso aislado (AppContainer y Job a la vez) arranca y lee el archivo entregado en las tres
ubicaciones probadas, sin agregar permisos a ninguna carpeta. **Falta el USB.**

| Ubicación | Disco | Largo de la ruta del `.exe` | Aislado | Lector actual | Archivo por su ruta |
|---|---|---|---|---|---|
| Carpeta en `D:` | NTFS, fijo | 58 | bien, 46 a 47 ms | bien, 38 a 39 ms | bloqueado (error 5) |
| `%USERPROFILE%\…` en `C:` | NTFS, fijo | 69 | bien, 46 a 49 ms | bien, 38 a 41 ms | bloqueado (error 5) |
| Ruta larga en `D:`, con espacios y tildes | NTFS, fijo | 286 | bien, 45 a 47 ms | bien, 41 a 43 ms | bloqueado (error 5) |
| **USB en exFAT o FAT32** | | | **pendiente** | **pendiente** | **pendiente** |

- **Aislado:** la copia responde solo si comprueba que está contenida, y devuelve el contenido del
  archivo. En los tres casos llegó completo.
- **Lector actual:** la misma copia lanzada como lo hace hoy la Vista previa, para comparar.
- **Archivo por su ruta:** lo que pasa si el proceso aislado intenta abrir el mismo archivo por su ruta.
- **Tiempos:** mediana de 10 lanzamientos completos, en cuatro corridas. El primero de cada corrida tardó
  entre 237 y 258 ms: incluye crear el perfil de AppContainer y ejecutar por primera vez una copia
  recién escrita. No se midió cuánto aporta cada cosa.

## Rutas de más de 260 caracteres

Funcionan si se cumplen dos condiciones: el ejecutable declara `longPathAware`, como `naygo.exe`, y
Windows tiene activado `LongPathsEnabled`, como este equipo.

| Ejecutable de prueba, ruta de 286 caracteres | Aislado | Lector actual |
|---|---|---|
| Con el manifest de `naygo.exe` | bien | bien |
| Sin ese manifest | no arranca (`Failed`) | no arranca (`Failed`) |

Cuando falla, fallan ambos: **es un límite que Naygo ya tenía, no una regresión.** Es de esperar lo mismo
si Naygo está en una ruta así y Windows tiene `LongPathsEnabled` apagado; no se probó, porque exige
cambiar la configuración del equipo. El largo del archivo que se previsualiza no influye: se abre con
el prefijo `\\?\`.

## Pendiente: USB

No había ninguno conectado. Hace falta uno en exFAT o FAT32 con unos pocos MB libres; no se formatea y
la prueba borra lo que crea, y también el perfil de AppContainer, que Naygo vuelve a crear al usarlo. Desde la raíz del repositorio, cambiando `X:` por su letra:

    cargo run --release -p naygo-platform --features extensions --example extension_location -- X:\naygo-prueba

Se espera `aislado: bien` y `leído completo = true`. Hay que mirar también la última línea: exFAT y
FAT32 no guardan permisos por archivo, así que ahí el contenedor podría no bloquear la apertura por
ruta. Si dice `se pudo abrir`, el aislamiento de archivos depende en ese disco solo del motor de la
extensión, y Nicolás decide antes de integrar.

## Condiciones

- AMD Ryzen 7 1700X, 64 GB de RAM, Windows 10 Home 19045, Bitdefender activo, Rust 1.96.0, perfil `release`.
- Se usó `crates/platform/examples/extension_location.rs`, que llama al código real de Naygo. No se
  probó `naygo.exe`, que todavía no tiene este modo.
- No se probaron una unidad de red, una carpeta de solo lectura ni Windows 11.

## Repetir la prueba

    cargo run --release -p naygo-platform --features extensions --example extension_location -- <carpeta> [--larga]

`--larga` agrega subcarpetas con espacios y tildes hasta pasar los 260 caracteres. Para igualar a
`naygo.exe` en ese caso, se guarda en un archivo el manifest que aparece en `crates/ui-slint/build.rs` y se
compila así, para después ejecutar `target\release\examples\extension_location.exe <carpeta> --larga`:

    cargo rustc --release -p naygo-platform --features extensions --example extension_location -- -C link-arg=/MANIFEST:EMBED -C link-arg=/MANIFESTINPUT:<manifest>
