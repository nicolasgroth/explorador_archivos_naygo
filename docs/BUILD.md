# Compilar y empaquetar Naygo

Estado del producto: [ESTADO-ACTUAL.md](ESTADO-ACTUAL.md). Antes de cambios funcionales,
seguir [PRUEBAS.md](PRUEBAS.md); no probar una entrega experimental sobre la configuración
de trabajo. Compilar, pasar tests, validar visualmente y empaquetar son estados distintos.

## Prerequisitos

- **Rust 1.96.0** (toolchain MSVC, `x86_64-pc-windows-msvc`), versión fijada en
  `rust-toolchain.toml` y validada en el gate local/CI. Instalar desde <https://rustup.rs>.
  El proyecto usa CRT estático (`.cargo/config.toml`), por lo que
  el `.exe` resultante corre en equipos limpios sin el "Visual C++ Redistributable".
- **Inno Setup** (opcional, solo para generar el instalador): descargar de
  <https://jrsoftware.org/isdl.php>. Tras instalar, asegúrate de que `ISCC.exe` esté
  en el `PATH` (o ejecuta el script desde la consola "Inno Setup" / agrega su carpeta,
  típicamente `C:\Program Files (x86)\Inno Setup 6`, al `PATH`).

## Compilar (desarrollo)

```
cargo build                    # debug
cargo run -p naygo-ui-slint    # corre Naygo (binario `naygo`)
cargo test --workspace --locked # tests reproducibles desde Cargo.lock
```

Los builds de desarrollo muestran la versión `X.Y.Z+build.dev`: el build ID sólo lo estampa el
empaquetador. Para simular uno, exporta `NAYGO_BUILD_ID` con 12 dígitos (`YYYYMMDDHHMM`); cualquier
otro valor cuenta como `dev`. Los `.slint` viven en `crates/ui-gen/ui/` (crate `naygo-ui-gen`):
tocarlos recompila el código generado; tocar un `.rs` de `ui-slint`, `core` o `platform`, no.

## Perfiles de compilación

Definidos en el `Cargo.toml` raíz:

| Perfil | Ajustes | Uso |
|---|---|---|
| `dev` | por defecto; `[profile.dev.package.naygo-ui-gen] debug = false` | desarrollo y tests |
| `release` | `opt-level = "s"`, `lto = "thin"`, `codegen-units = 16`, `debug = "line-tables-only"` | distribución |
| `diag` | hereda de `release`, sin LTO | reproducir una caída sin esperar el release completo |

Cifras medidas en el PC de desarrollo (`scripts/measure-build.ps1`, `CARGO_BUILD_JOBS=1`; detalle en
[BENCHMARKS.md](BENCHMARKS.md), secciones de compilación):

| Medida | Antes | Después |
|---|---|---|
| Pico de RAM del build release | 10,9 GiB | 6,7 GiB |
| Tamaño del PDB | 473 MB | 177 MB |
| Recompilar tras tocar un `.rs` de UI (dev) | 1 min 01 s | 18,9 s |
| `cargo check` tras tocar un `.rs` de UI | 41 s | 4,4 s |

Salvedades:

- Tocar un `.slint` en dev quedó más lento (1 min 02 s → 1 min 27 s): se recompilan `naygo-ui-gen`
  y luego `naygo-ui-slint`. Los `.rs` se tocan mucho más seguido.
- El build release completo tardó 39m33s, ~10 min más que la línea base anterior (29m18s), sin
  causa confirmada: la línea base es de otro commit y otra sesión.
- El pico "antes" (10,9 GiB) viene del build supervisado de 0.5.6, probablemente medido como
  compromiso del Job y no como working set. El "después" es 6,68 GiB de working set y 7,20 GiB de
  memoria privada.
- Con `naygo-ui-gen` sin debuginfo, recompilar tras tocar `keys.rs` midió 13,6 s (pico 4,49 GiB WS);
  el 18,9 s de la tabla es la medición con debuginfo completa justo tras separar el crate.
- El `cargo check` de 4,4 s es con la caché de check caliente; el primero tras tocar un `.slint`
  regenera `naygo-ui-gen` en modo check (2m13s).
- `CARGO_BUILD_JOBS=2` no se probó: con un trabajo el pico ya supera 6 GiB.

## Estado del port Linux

El código de arranque ya resuelve XDG para Linux sin consultar el filesystem: la configuración va
en `XDG_CONFIG_HOME/naygo` (o `~/.config/naygo`) y los logs en `XDG_STATE_HOME/naygo` (o
`~/.local/state/naygo`). `$HOME` determina el panel Home; los respaldos de panel y carpeta perdida
respetan la preferencia de Home y no caen en rutas de Windows. Los workers crean los directorios al
guardar settings o logs; en Windows se mantiene la configuración portable junto al EXE. El port aún
no tiene compilación, ejecución ni paquete Linux validados. Requisitos y límites están en el
[plan Linux](plans/2026-10-13-linux-ubuntu-luna.md). El inventario de terceros Windows no aplica a
Linux. Los avisos preliminares para Ayatana AppIndicator GLib y la excepción GPL-3 Linux-only están en
[`../THIRD-PARTY-NOTICES-LINUX.md`](../THIRD-PARTY-NOTICES-LINUX.md); no son aún el inventario final
ni la fuente correspondiente de una entrega Linux.

## Compilar release + empaquetar

Un solo comando arma todo:

```
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1
```

Qué hace, en orden:

1. Lee la versión del `Cargo.toml` raíz (fuente única de verdad).
2. `cargo build --release --locked --jobs 1 -p naygo-ui-slint` → `target\release\naygo.exe` (con ícono,
   metadatos de autoría y CRT estático).
3. Genera `dist\Naygo-<versión>-portable.zip` (`naygo.exe` + `LICENSE` + `LEEME.txt` +
   `THIRD-PARTY-NOTICES.md`).
4. Genera las imágenes del asistente del instalador (`installer\wizard-*.bmp`) desde
   `assets\icons\logo_naygo.png`.
5. Si `ISCC.exe` está disponible, genera `dist\Naygo-<versión>-setup.exe`. Si no,
   avisa y genera solo el ZIP portable cuando no hay setup previo de esa versión. Si existe uno,
   detiene el proceso antes de modificar `dist/` para evitar mezclarlo con un portable nuevo;
   instala Inno Setup o mueve el setup anterior fuera de `dist/` antes de reintentar. El archivo
   de checksums enumera solo artefactos generados en la ejecución actual.

## Compilación supervisada para proteger el equipo

Si el equipo está cargado o hubo una interrupción durante el build:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-release-guarded.ps1
```

Invoca el mismo `build-release.ps1`, sin sobreescribir el perfil declarado en Cargo.toml.
Release usa ThinLTO/16 unidades, `debug = "line-tables-only"` y optimización de tamaño. El
`.pdb` debería conservar nombres de función y archivo:línea para el backtrace del panic handler,
según la documentación de rustc; esto es lo esperado, no se verificó con un panic real en el
perfil `diag`. Medido con este perfil (2026-11-21): 39m33s, pico 6,68 GiB WS / 7,20 GiB
privada (ver `BENCHMARKS.md`). Los builds que no pasan por `scripts/build-release.ps1` (dev,
`diag`, `cargo build --release` manual) muestran `+build.dev`: solo el empaquetador fija
`NAYGO_BUILD_ID`. En dev, `naygo-ui-gen` se compila sin debuginfo para bajar el pico del enlazado.

Histórico, medido con `debug = true`: build 202609142135, pico contable 10,44 GiB bajo límite
de 12 GiB, con instalador y portable verificados. No es un techo de memoria
de Naygo ni garantiza igual consumo en otros equipos/toolchains; conservar la supervisión.
Usa un solo trabajo, prioridad baja y un Job Windows que limita la memoria comprometida
del árbol de compilación a 12 GiB. Comprueba cada dos segundos que queden al menos
8 GiB disponibles tanto de RAM como de compromiso; si falta margen, termina únicamente
su árbol de procesos. No modifica paginación, servicios ni otras aplicaciones. Estos
valores son parámetros (`-MemoryGiB`, `-MinAvailableGiB`), no un consumo preasignado.

El hijo espera una señal antes de ejecutar compiladores; los límites se aplican y verifican
primero. Si se cierra el supervisor, su Job termina los descendientes. Los logs separados
quedan en `target/agent-out/guarded-<fecha>.{out,err}.log`. Un corte preventivo o un límite
alcanzado es un build fallido, no una entrega; conservar/verificar el paquete anterior.
El contador de pico del Job es diagnóstico, no RSS, y puede incluir una reserva rechazada.
No garantiza evitar bloqueos del sistema debidos a drivers u otras causas ajenas al build.

**Intentos previos del 14 de septiembre:** los límites de 12 y 16 GiB resultaron insuficientes
para compilar RP-4B2 con fat LTO/una unidad. Ambos intentos terminaron antes del
empaquetado; RP-5B quedó respaldado. El perfil ThinLTO autorizado después completó el build
con 12 GiB. No reintentar automáticamente aumentando límites si otro build falla: revisar
las condiciones y validar sus trade-offs antes de generar una entrega.
Ver [evidencia de recuperación](evidencia/VALIDACION-RP4B2-2026-09-14.md) y
[ajuste autorizado/auditoría de espacio](evidencia/VALIDACION-BUILD-2026-09-14.md).

Modos de comprobación sin empaquetar:

```powershell
# Reserva de prueba de 512 MiB: debe rechazarse dentro de un Job de 256 MiB.
powershell -ExecutionPolicy Bypass -File scripts\build-release-guarded.ps1 -Probe -MemoryGiB 0.25
# Suite y Clippy con las dependencias ya disponibles localmente, bajo el mismo supervisor.
powershell -ExecutionPolicy Bypass -File scripts\build-release-guarded.ps1 -Verify
# Harness headless W-07/W-10B en perfil release optimizado, bajo el mismo supervisor.
powershell -ExecutionPolicy Bypass -File scripts\build-release-guarded.ps1 -W07ReleaseMeasurement
# Callback de teclado Slint W-07 en perfil release, bajo el mismo supervisor.
powershell -ExecutionPolicy Bypass -File scripts\build-release-guarded.ps1 -W07InputMeasurement
```

## Versión interna (con extensiones)

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-release-guarded.ps1 -InternalExtensions
```

Compila con la feature `extensions-dev`: trae el sistema de [extensiones](EXTENSIONES.md) y reconoce
como de ISGroth lo firmado con la clave de desarrollo, que es pública. **No se distribuye.** Usa los
mismos pasos de arriba, con estas diferencias:

- Los archivos son `Naygo-<versión>-portable-interna.zip`, `Naygo-<versión>-setup-interna.exe` y
  `SHA256SUMS-interna.txt`. No tocan los de la versión normal.
- El ejecutable y el instalador se llaman «Naygo (interna)» en sus propiedades. `-SkipBuild` revisa ese
  nombre, así que un ejecutable no se puede empaquetar como si fuera de la otra versión.
- Se niega a compilar si recibe datos de firma de código, por parámetro o por variable de entorno.
- El instalador es otra aplicación para Windows: tiene su carpeta, sus accesos directos, su
  desinstalador y su configuración. No ofrece «Abrir con» ni el menú contextual de carpetas, que serían
  los mismos de la normal.
- El portable guarda su configuración junto al ejecutable, como siempre: descomprímelo en una carpeta
  nueva, no sobre la versión normal.

Las dos versiones comparten la instancia única: **cierra una antes de abrir la otra**, también desde la
bandeja. Si no, la que ya está abierta pasa al frente y la nueva se cierra.

Una versión para distribuir no puede llevar extensiones: `build.rs` detiene la compilación si recibe
un ID de build junto con esas features, y `scripts\test-build-preflight.ps1` comprueba que
`release.yml` no las active.

## Artefactos (en `dist\`, no versionado)

Ejecutar el empaquetador SOLO, sin otra compilación pesada: release usa ThinLTO, 16 unidades
y un solo trabajo Cargo. El script fija `NAYGO_BUILD_ID` con la fecha-hora local
(`YYYYMMDDHHMM`), así cada distribución muestra `X.Y.Z+build.<id>`. Se genera `naygo.pdb`
junto al EXE; el instalador lo ofrece opcional/desmarcado y el ZIP no lo incluye (T-3).
El script genera `SHA256SUMS.txt`. Si se configura un certificado Authenticode autorizado,
firma y verifica `naygo.exe` antes de incluirlo en el ZIP/instalador, y firma/verifica el instalador
al terminar. `-ExecutableOnly` permite detenerse tras compilar para una firma remota; `-SkipBuild`
empaqueta el ejecutable ya firmado sin recompilar. Ver [distribución](DISTRIBUTION.md).

La distribución 0.5.2 del 14 de octubre está registrada en
[validación del build](evidencia/VALIDACION-BUILD-2026-10-14.md). Comprobar fecha, versión/build, hashes,
integridad ZIP y coincidencia del EXE empaquetado
con el release. Si falta Inno o falla el instalador, no anunciar una entrega completa.
Cambios sólo documentales no requieren nueva versión ni EXE; las guías empaquetadas se
actualizan al producir la siguiente distribución funcional.

| Archivo | Qué es |
|---|---|
| `Naygo-<versión>-portable.zip` | Versión portable: descomprimir y ejecutar, sin instalar. |
| `Naygo-<versión>-setup.exe` | Instalador (asistente, accesos directos, desinstalador). |

## Pruebas con varias instancias (solo desarrollo)

Naygo es de instancia única: un segundo arranque avisa a la instancia viva y sale. Para lanzar un
exe de prueba junto a un Naygo ya abierto (smoke, repro, mediciones), define la variable de
entorno con el valor exacto `1`:

```powershell
$env:NAYGO_DEBUG_MULTI_INSTANCE = "1"
& .\target\debug\naygo.exe
```

Con la variable activa, esa instancia no usa el mutex, el evento ni el spool de la instancia
única, y lo deja escrito en el log. `--shutdown` no apaga la instancia de otro proceso: se
registra y sale. Tampoco recupera reemplazos de carpeta interrumpidos ni ofrece retomar
operaciones pendientes, para no interferir con una operación en curso de la otra instancia; un
reemplazo que una instancia de prueba deje a medias lo recupera después una instancia normal.
Los journals siguen compartiendo carpeta y nombres (`op-1.json`, …) con la instancia normal si
ambas usan la misma carpeta de configuración: lanza siempre las pruebas desde una copia del exe
en su propia carpeta. Cualquier otro valor (`0`, `true`, vacío) se ignora. Si el atajo global ya lo
tiene la otra instancia, la de prueba solo lo registra en el log y sigue. Lo usan
`scripts/repro-scroll.ps1` y `scripts/repro-rename.ps1`. No es una opción para usuarios.

## Troubleshooting

- **"ISCC.exe no encontrado"**: Inno Setup no está instalado o no está en el `PATH`.
  Instálalo (link arriba) y vuelve a ejecutar el script; el ZIP portable se genera igual sin Inno.
- **El `.exe` no muestra el ícono**: vuelve a ejecutar `cargo build --release
  -p naygo-ui-slint` (el ícono se embebe vía `winresource` en
  `crates/ui-slint/build.rs`). Explorer cachea íconos; prueba en otra carpeta.
- **Error al generar las BMP del asistente**: el script usa `System.Drawing` de .NET;
  en Windows 10/11 normal está disponible. En ediciones recortadas (Server Core),
  genera las BMP a mano y vuelve a correr.
- **Falla `cargo build`**: confirma que Rustup instaló el toolchain fijado en
  `rust-toolchain.toml` y el target MSVC `x86_64-pc-windows-msvc`.
