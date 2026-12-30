# Validación: extensiones, etapa 1 (visores)

27 y 28 de diciembre de 2026. Rama `feat/extensiones-etapa1`.
Diseño: `docs/superpowers/specs/2026-12-27-extensiones-design.md`.

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
SPDX-License-Identifier: MIT

## Resumen

Medido el 28 de diciembre sobre el commit `1a6a741d` (0.5.11 más el PR 24 más extensiones). El tamaño se
volvió a medir el 29 sobre `c6a26861` (0.5.13 más extensiones), que saca las pantallas de la versión pública.

| Qué | Meta | Resultado |
|---|---|---|
| La versión interna muestra un `.obj` con una extensión instalada | se ve | se ve, con «Extensión de ISGroth» al pie |
| `naygo.exe` con la función contra la misma compilación sin ella | hasta 2 MiB más | **3,44 MiB más: no cumple** (ver [Tamaño](#tamaño)) |
| Arranque, CPU y memoria sin extensiones instaladas | sin diferencia | sin diferencia fuera de la dispersión |
| Procesos nuevos sin usar un visor | ninguno | ninguno |
| Volver a la 0.5.9 con una extensión instalada | conserva configuración y paneles | los conserva e ignora `extensions` |
| Leer un `.obj` típico de 1 MB | menos de 500 ms | 84 a 100 ms |
| Leer un `.obj` de 20 MB | menos de 5 s | 838 a 920 ms el típico; hasta 3.144 ms el más difícil |

## Tamaño

Al 29 de diciembre, sobre `c6a26861`:

| Ejecutable | Bytes | Diferencia |
|---|---|---|
| 0.5.12 publicada | 47.915.008 | |
| Rama, compilación pública (función apagada) | 48.331.264 | 0,40 MiB más que la 0.5.12 |
| Rama, compilación interna (función encendida) | 51.940.864 | 3,44 MiB más que la pública de la rama |

- **La pública ya no trae las pantallas de Extensiones**, ni el motor, la verificación de firmas o el
  protocolo del proceso aislado: se buscaron sus nombres en el ejecutable y no aparecen. Los 0,40 MiB incluyen
  los cambios de la 0.5.13 y los textos de extensiones en los diez idiomas (unos 84 KiB).
- **La función completa cuesta 3,44 MiB, sobre la meta de 2.** La medición anterior daba 1,73 porque las dos
  compilaciones llevaban las pantallas y no se contaban: Slint compila todo lo que se importa. Esa pública
  pesaba 50.023.936 bytes, 1,61 MiB más que ahora. El costo se verá recién al encender la función en las
  versiones públicas, en la etapa 3.

## Arranque, CPU y memoria

Mediana y rango de 5 lanzamientos por versión, rotando el orden y con una vuelta previa sin contar. Cada
versión corre en su propia carpeta, con su configuración. «Ventana» es el tiempo hasta que existe la
ventana, no hasta el primer dibujo. CPU y memoria se leen 3 s después (carpeta chica) o 4 s después (100.000).

| Carpeta con 1 archivo | Ventana (ms) | CPU (ms) | WS (MiB) | Privada (MiB) |
|---|---|---|---|---|
| 0.5.11 publicada | 447 (437–464) | 1375 (1359–1375) | 55,5 | 23,2 |
| Rama, pública | 470 (441–489) | 1375 (1328–1453) | 56,5 | 23,8 |
| Rama, interna sin extensiones | 452 (449–506) | 1438 (1328–1516) | 56,3 | 23,5 |

| Carpeta con 100.000 archivos | Ventana (ms) | CPU (ms) | WS (MiB) | Privada (MiB) |
|---|---|---|---|---|
| 0.5.11 publicada | 440 (421–446) | 7500 (7469–7781) | 148,2 | 123,4 |
| Rama, pública | 458 (430–486) | 7531 (7328–7703) | 148,8 | 126,7 |
| Rama, interna sin extensiones | 440 (430–468) | 7500 (7359–7656) | 148,8 | 125,6 |
| Rama, interna con el visor `.obj` instalado | 435 (406–459) | 7453 (7422–7562) | 149,1 | 125,1 |

Ninguna tuvo procesos hijos. El equipo estaba cargado por otro proyecto (CPU entre 80 y 85 %), así que los
valores sirven para comparar entre sí y no como cifras absolutas. No se midió el desplazamiento con teclado.

## Lectura de un `.obj`

Doce lecturas por archivo, en tres corridas, con archivos generados. Incluye lanzar el proceso aislado, leer
el archivo y recibir la escena. **No incluye el dibujo**, que tampoco es parte de la extensión.

| Archivo | Triángulos | Tiempo (ms) | Memoria máxima del proceso |
|---|---|---|---|
| Típico de 1 MB | 29.640 | 84 a 100 | 15 MiB |
| Típico de 5 MB | 129.692 | 259 a 295 | 39 MiB |
| Típico de 20 MB | 480.062 | 838 a 920 | 59 MiB |
| 20 MB con la escena más grande posible | 2.000.000 | 2.131 a 2.535 | 100 MiB |
| 20 MB de vértices con muchos decimales | 1 | 2.595 a 3.144 | 58 MiB |

Los dos últimos son casos armados para tardar lo máximo. Se midió con la CPU entre 80 y 100 % por otro
proyecto. En corridas anteriores, con más carga, el más difícil tardó de 3,8 a 4,5 s y a veces agotó los 5 s: en un
equipo lento puede pasar lo mismo, y por eso los 20 MB siguen siendo provisorios.

    cargo test --release --locked -p naygo-ui-slint --features extensions-dev --test extension_view heaviest_obj_files -- --ignored --nocapture


## Volver a una versión anterior

Se copió a la 0.5.9 la configuración que dejó la interna, con el visor instalado y un ajuste cambiado a
mano. La 0.5.9 abrió con los mismos paneles y no tocó la carpeta `extensions`. En `settings.json` solo
cambió `autostart`, que Naygo siempre copia del registro de Windows. El `.obj` quedó en «No previsualizable».

## Pruebas automáticas

Sobre `1a6a741d`, con clippy limpio en las tres variantes:

| Variante | Pasan | Fallan | Ignoradas |
|---|---|---|---|
| Con `extensions-dev` | 2.491 | 2 | 15 |
| Sin features (versión pública) | 2.247 | 8 | 14 |
| Workspace `extensions/` | 31 | 0 | 0 |

Las 10 fallas fueron de plazo agotado al lanzar procesos de Vista previa, con el equipo cargado. Los grupos
afectados se repitieron completos y pasaron: 169 y 10 pruebas sin features, 176 y 10 con ellas. No hubo una
corrida completa sin fallas sobre ese commit; sí sobre `54dd1526`, anterior a la unión con `main`.

Después, ya unida con la 0.5.12, la suite completa pasó en una sola corrida: 2.493 pruebas con
`extensions-dev`, 2.255 sin features y 31 en `extensions/`, sin fallas y con clippy limpio en las tres.
Sobre `c6a26861`, con la 0.5.13, también pasó en una sola corrida: 2.512, 2.273 y 31.
Con el PR 27 (diálogos y temas) unido, otra vez en una sola corrida: 2.526, 2.287 y 31.
Con la 0.5.16 unida, el 30 de diciembre, también: 2.553, 2.314 y 31.

## Sin probar

- Equipo lento o máquina virtual, y Windows 11.
- El instalador interno (se generó, no se instaló).
- Paso a paso en la ventana real. Nicolás hizo una prueba corta de la interna y le funcionó; no quedó
  registro de qué pasos cubrió. Importar, desactivar y desinstalar lo cubren pruebas automáticas.
- `.obj` reales de distintos programas: los medidos son generados.
- Una red que se cae durante la lectura, un archivo de OneDrive solo en línea y exFAT.

# Proceso aislado por ubicación

Medido el 27 de diciembre. Corresponde a la sección 6 del diseño.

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
  usó `naygo.exe`, que ese día todavía no tenía este modo.
- No se probaron una unidad de red, una carpeta de solo lectura ni Windows 11.

## Repetir la prueba

    cargo run --release -p naygo-platform --features extensions --example extension_location -- <carpeta> [--larga]

`--larga` agrega subcarpetas con espacios y tildes hasta pasar los 260 caracteres. Para igualar a
`naygo.exe` en ese caso, se guarda en un archivo el manifest que aparece en `crates/ui-slint/build.rs` y se
compila así, para después ejecutar `target\release\examples\extension_location.exe <carpeta> --larga`:

    cargo rustc --release -p naygo-platform --features extensions --example extension_location -- -C link-arg=/MANIFEST:EMBED -C link-arg=/MANIFESTINPUT:<manifest>
