# Medición: fase 0 del sistema de extensiones

27 de diciembre de 2026. Rama desechable `spike/extensiones-fase0`, creada desde `18572371` (0.5.9).
Diseño: `docs/superpowers/specs/2026-12-27-extensiones-design.md`.

## Resultado

Las cuatro metas se cumplen con `wasmi`, y una copia de `naygo.exe` arranca dentro de AppContainer
sin cambiar permisos.

| Meta | Medido | Resultado |
|---|---|---|
| `naygo.exe` crece como máximo 2 MiB | 961.536 bytes (0,92 MiB) | cumple |
| Archivo de 1 MB en menos de 500 ms | 197 ms | cumple |
| `.obj` de 20 MB dentro de 5 s | 2,45 s | cumple |
| Panel cada 5 s con menos de 1 % de CPU (sin el dibujo) | 0,16 % a 0,31 % de un núcleo | cumple |

## Condiciones

- AMD Ryzen 7 1700X (8 núcleos, 16 hilos), 64 GB de RAM, Windows 10 Home 19045, Bitdefender activo.
- Rust 1.96.0, `wasmi` 2.0.6, perfil `release` de Naygo (`opt-level = "s"`, `lto = "thin"`). Los
  módulos se compilan con `opt-level = 3`.
- **El equipo no estaba libre:** otros programas usaban entre 30 % y 49 % de la CPU. Los tiempos
  probablemente bajen en un equipo desocupado.
- **Ejecutable:** los tiempos del visor, del panel y del arranque en AppContainer se midieron con el
  programa de prueba `ext-probe`, más chico que `naygo.exe`. El visor usa el supervisor real de Naygo.
  Con `naygo.exe` solo se midieron el tamaño, el lector actual y si arranca en AppContainer.
- Los tiempos son medianas. Se descarta la primera vuelta de cada caso.

## Visor `.obj`

Tiempo total: abrir el proceso aislado, cargar el módulo, leer el archivo, validar la escena y
dibujarla a 1024 × 1024. Se guardan 6 vueltas en 1 y 5 MB, y 3 en 20 MB. Primera corrida:

| Archivo | Triángulos | WASM con `fuel` | WASM sin `fuel` | Nativo aislado | Nativo sin aislar |
|---|---|---|---|---|---|
| 1 MB | 29.700 | 197 ms | 181 ms | 69 ms | 20 ms |
| 5 MB | 138.942 | 735 ms | 661 ms | 118 ms | 64 ms |
| 20 MB | 521.954 | 2.450 ms | 2.145 ms | 263 ms | 200 ms |

- **Segunda corrida, con `fuel`:** 185, 675 y 2.405 ms. El máximo de ambas con 20 MB fue 2.468 ms.
- **Costo de WebAssembly:** con 20 MB, entre 8 y 9 veces el tiempo total del nativo aislado, y cerca de
  11 veces si se descuenta el dibujo. La comparación favorece un poco a WASM, porque el nativo va con `opt-level = "s"`.
- **Costo de `fuel`:** entre 8 % y 14 %, según el tamaño y la corrida.
- **Memoria máxima del proceso:** 55 MB con 20 MB de archivo, de un tope de 192 MiB.
- **`wasmi` con `opt-level = 3`:** 168, 611 y 2.211 ms, entre 8 % y 17 % menos, según con qué corrida
  se compare. No se midió cuánto
  crecería `naygo.exe` con ese ajuste.
- **Margen:** el lector corta a los 5 s. En un equipo dos veces más lento, 20 MB quedarían al borde.
  No se probó en una máquina virtual ni en un equipo modesto.
- **Archivos de prueba:** son mallas generadas, solo con vértices y triángulos, y probablemente ya
  estaban en la caché de disco. No se midieron `.obj` reales ni un disco lento o de red. El lector
  también rechaza más de 2.000.000 de triángulos.

## Panel de conexiones

12 refrescos en 60 s (el plan decía 2 minutos), con cerca de 290 filas. Cuenta solo el proceso de la
extensión, ya cargado: no incluye enviar la tabla a Naygo ni dibujarla.

| | WASM | Nativo |
|---|---|---|
| CPU de un núcleo, por ciclos | 0,16 % | 0,11 % |
| CPU de un núcleo, por `GetProcessTimes` | 0,31 % | 0,16 % |
| Tiempo por refresco, mediana (máximo) | 7,7 ms (9,1) | 5,4 ms (6,8) |
| De eso, la consulta a Windows | 5,0 ms | 4,8 ms |
| Memoria máxima | 4,8 MB | 2,3 MB |

Los dos contadores no coinciden. El de Windows avanza en pasos de 15,6 ms, muy gruesos para tan poco
consumo. Con cualquiera de los dos se cumple la meta.

## Tamaño y arranque de `naygo.exe`

- Sin motor: 47.699.968 bytes. Con motor: 48.661.504. La diferencia incluye el código de la prueba,
  así que es una cota superior para el motor con este ajuste. De la meta quedan 1,08 MiB para la firma,
  los paquetes y la interfaz.
- No se vio que el lector actual sea más lento con el motor (20 vueltas por ejecutable, intercaladas): imagen de
  1,2 KB, 27,0 ms sin motor y 26,3 con motor; texto, 32,7 y 28,0. El ejecutable sin
  motor siempre corrió primero en cada vuelta, lo que pudo influir; no se investigó la diferencia en
  texto.
- No se midió el arranque de la ventana de Naygo.

## AppContainer

Una copia de `naygo.exe` compilada en `release`, con el módulo de prueba:

| Ubicación | Permiso agregado | Arranca y ejecuta WASM | Archivo del usuario | Conexión a 127.0.0.1 | Su propio `.exe` |
|---|---|---|---|---|---|
| Portable en `D:` | no | sí | bloqueado (error 5) | no conecta (2 s) | no lo puede leer |
| Portable en `D:` | sí | sí | bloqueado (error 5) | no conecta (2 s) | lo puede leer |
| Perfil del usuario en `C:` | no | sí | bloqueado (error 5) | no conecta (2 s) | no lo puede leer |
| Perfil del usuario en `C:` | sí | sí | bloqueado (error 5) | no conecta (2 s) | lo puede leer |

- El archivo del usuario estaba en `D:/tmp` en todos los casos.
- Sin AppContainer, el mismo programa sí pudo hacer todo: el bloqueo viene del contenedor.
- **Costo (con `ext-probe`, sin Job):** entre 5 y 6 ms más por proceso (45,8 contra 39,6 ms en `D:`; 44,3 contra 39,5 en `C:`).
  Crear el perfil toma unos 20 ms.
- El proceso puede escribir en una carpeta temporal y todavía puede leer las carpetas del sistema
  que Windows abre a todas las aplicaciones (según Windows; no se probó).
- **Red:** no se probó internet ni otros equipos de la red. El bloqueo se deduce de que el proceso tiene cero capacidades,
  que es como Windows niega la red.

### Lo que no se probó

- USB en FAT32 o exFAT, y la instalación real de Naygo. La copia estuvo en una carpeta del perfil
  sin permisos para AppContainer, igual que la instalada.
- AppContainer junto con el Job que impone 192 MiB y 5 s. Aquí se probaron por separado.
- Pasarle al proceso un archivo ya abierto. Dentro del contenedor no puede abrir los del usuario, así
  que Naygo tendrá que entregarle el handle o los datos por bloques.
- Un corte de tiempo absoluto para el proceso en AppContainer. El de la prueba (10 s) puede fallar si
  el proceso abre otro; la etapa 1 necesita un Job que los cierre a todos.
- Windows 11.

## Límites del motor

Las 19 pruebas del motor pasan, incluidas ciclo infinito, memoria sin fin, respuesta fuera de rango,
módulo inválido y funciones sin permiso. El motor no limita el tamaño de la respuesta: lo debe hacer
Naygo al recibirla. `fuel` acota el trabajo, pero no una llamada de Naygo que se
quede esperando: para eso sigue haciendo falta el corte de 5 s del supervisor.

## Licencias

`wasmi` agrega siete paquetes: `wasmi`, `wasmi_collections`, `wasmi_core`, `wasmi_ir` y
`string-interner` (MIT/Apache-2.0), `wasmparser` 0.228.0 (Apache-2.0 con excepción LLVM, Apache-2.0 o
MIT) y `spin` (MIT). Todas son permisivas y ninguna dependencia existente cambió de versión.

## Recomendación por decisión

1. **Motor: seguir con `wasmi`.** Cumple las metas, así que no se midió `wasmtime`. `fuel` es
   opcional: cuesta cerca de 10 % y corta un ciclo infinito si el límite es bajo. El visor se midió con
   un límite tan alto que siempre cortarían antes los 5 s del supervisor; falta elegir un valor útil.
2. **Visor `.obj`: mantener el tope de 20 MB como provisorio**, con un mensaje claro si se acaba el tiempo. Antes de
   fijarlo, medir con archivos reales y en la máquina virtual o el equipo más lento que se quiera soportar.
3. **AppContainer: incluirlo sin agregar permisos.** La etapa 1 debe partir por juntarlo con el Job y
   con la entrega del archivo, y probarlo desde un USB.

## Repetir la medición

Desde `spike/extensiones`, tras `bash build-guests.sh` y
`cargo build --release -p ext-probe --bins --example bench_reader`:

    ./target/release/ext-probe.exe bench-obj <carpeta temporal>
    ./target/release/ext-probe.exe bench-panel
    ./target/release/ext-probe.exe bench-launch 10 <carpeta>
    ./target/release/ext-probe.exe try-location <carpeta> <naygo.exe> --naygo-extension-spike
    ./target/release/examples/bench_reader.exe 21 Image <imagen> <naygo sin motor> <naygo con motor>

Para el ajuste con `opt-level = 3`, compilar con `--profile release-fast-engine`. El tamaño sale de
compilar `naygo.exe` en `18572371` y en `cf1b0d43` con
`NAYGO_BUILD_ID=dev cargo build --release -p naygo-ui-slint --bin naygo --locked`.
