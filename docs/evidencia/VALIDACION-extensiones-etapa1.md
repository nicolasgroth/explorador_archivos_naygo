# Validación: proceso aislado de extensiones por ubicación

27 de diciembre de 2026. Rama `feat/extensiones-etapa1`.
Diseño: `docs/superpowers/specs/2026-12-27-extensiones-design.md`, sección 6.

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
SPDX-License-Identifier: MIT

## Resultado

El proceso aislado (AppContainer y Job a la vez) arranca y lee el archivo entregado en las cuatro
ubicaciones probadas, un USB en FAT32 entre ellas, sin agregar permisos a ninguna carpeta. No se probó exFAT.

| Ubicación | Disco | Largo de la ruta del `.exe` | Aislado | Lector actual | Archivo por su ruta |
|---|---|---|---|---|---|
| Carpeta en `D:` | NTFS, fijo | 58 | bien, 46 a 47 ms | bien, 38 a 39 ms | bloqueado (error 5) |
| `%USERPROFILE%\…` en `C:` | NTFS, fijo | 69 | bien, 46 a 49 ms | bien, 38 a 41 ms | bloqueado (error 5) |
| Ruta larga en `D:`, con espacios y tildes | NTFS, fijo | 286 | bien, 45 a 47 ms | bien, 41 a 43 ms | bloqueado (error 5) |
| Carpeta en un USB | FAT32, extraíble | 47 | bien, 277 ms | bien, 279 ms | bloqueado (error 5) |

- **Aislado:** la copia responde solo si comprueba que está contenida, y devuelve el contenido del
  archivo. En los cuatro casos llegó completo.
- **Lector actual:** la misma copia lanzada como lo hace hoy la Vista previa, para comparar.
- **Archivo por su ruta:** lo que pasa si el proceso aislado intenta abrir el mismo archivo por su ruta.
- **Tiempos:** mediana de 10 lanzamientos completos, en cuatro corridas por ubicación (una en el USB). En
  disco fijo, el primero de las dos corridas iniciales tardó entre 237 y 258 ms: incluye crear el perfil de AppContainer y ejecutar por primera vez una copia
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

## USB en FAT32

Una corrida de 10 lanzamientos. El primero tardó 305 ms aislado y 274 ms con el lector actual.

- **Tiempo:** unos 280 ms por lanzamiento, contra unos 47 en disco fijo. El lector actual tarda lo mismo
  en ese USB, así que la demora no viene del aislamiento.
- **Permisos:** FAT32 no guarda permisos por archivo y se temía que el contenedor no bloqueara la
  apertura por ruta. La bloqueó. Se probó con el archivo que creó la propia prueba.
- **Estado del disco:** Windows lo informaba con el sistema de archivos por reparar. No se reparó, y la
  prueba no tuvo errores de lectura. La raíz quedó con los mismos elementos que antes.
- **Sin probar:** exFAT.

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
