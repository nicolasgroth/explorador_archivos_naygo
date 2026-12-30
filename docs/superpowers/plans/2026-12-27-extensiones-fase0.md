# Extensiones, fase 0: prueba desechable. Plan de implementación

> **Para agentes:** SUB-SKILL REQUERIDA: usar superpowers:subagent-driven-development o
> superpowers:executing-plans para ejecutar este plan tarea por tarea. Los pasos usan casillas
> (`- [ ]`).

**Objetivo:** obtener las cifras y comprobaciones con que Nicolás decide si las extensiones siguen
con `wasmi`, los topes y el primer visor que propone el spec.

**Arquitectura:** un workspace de Cargo aparte (`spike/extensiones/`) con un ejecutable `ext-probe`
que actúa como proceso aislado y corre módulos WebAssembly con `wasmi`. Reutiliza el supervisor real
(`naygo_platform::preview_process::run`) y el formato real de escena 3D, para que las cifras valgan.
Al final se agrega `wasmi` a `naygo.exe` solo para medir cuánto crece.

**Tecnologías:** Rust 1.96.0, `wasmi` 2.0.6, `windows` 0.62, destino `wasm32-unknown-unknown`.

**Spec:** [2026-12-27-extensiones-design.md](../specs/2026-12-27-extensiones-design.md), secciones 3,
5, 6 y 10.

**Fuera de este plan:** las etapas 1 a 3. Se planifican después de ver los resultados, porque pueden
cambiar el motor, los topes o el visor.

## Restricciones globales

- Todo es desechable: vive en la rama `spike/extensiones-fase0`, en su propio worktree, y no se
  fusiona. Solo el informe de la tarea 5 pasa al repositorio.
- No se toca la carpeta principal ni su rama: otra sesión puede estar usándola.
- No se hace push ni PR.
- Worktree y `target` en `D:`. A `C:` le quedan unos 11 GB.
- Topes del visor: 192 MiB y 5 s. Tabla: 5.000 filas y 16 columnas dentro de 1 MiB.
- Metas: `naygo.exe` crece como máximo 2 MiB; archivo de 1 MB en menos de 500 ms; `.obj` de 20 MB
  dentro de los 5 s; panel con refresco de 5 s bajo 1 % de CPU en promedio.
- Dependencias nuevas solo con licencia permisiva.
- Cada `.rs` lleva el encabezado del proyecto (descripción, copyright y SPDX).
- Una meta que no se cumple se informa tal cual. No se ajusta la medición para alcanzarla.

## Entradas que suelen romper esto

1. `.obj` con caras de más de 3 vértices: se dividen en triángulos (tarea 2).
2. `.obj` con índices negativos (relativos al final): se resuelven bien (tarea 2).
3. `.obj` con un índice que no existe: error controlado, sin caída (tarea 2).
4. Un programa que termina entre listar su conexión y leer su nombre: la fila queda con el nombre
   vacío y no se pierde la tabla (tarea 3).
5. Ejecutable en una ruta con espacios y tildes: AppContainer arranca o falla con un código claro
   (tarea 4).

## Archivos

Todos bajo `spike/extensiones/`, salvo el informe.

| Archivo | Responsabilidad |
|---|---|
| `Cargo.toml` | Workspace propio, separado del principal |
| `probe/src/main.rs` | Elige el modo: lector, panel, comprobación de aislamiento o medición |
| `probe/src/engine.rs` | `wasmi`: límites, funciones ofrecidas y ejecución |
| `probe/src/connections.rs` | Tabla de conexiones de Windows |
| `probe/src/appcontainer.rs` | Lanzar un proceso dentro de AppContainer |
| `probe/tests/*.rs` | Una prueba por archivo de los anteriores |
| `guests/obj`, `guests/net`, `guests/hostile` | Módulos WebAssembly de prueba |
| `docs/evidencia/MEDICION-extensiones-fase0.md` | Informe para Nicolás |

---

### Tarea 1: motor con límites

**Archivos:** crear `Cargo.toml`, `probe/Cargo.toml`, `probe/src/{main,engine}.rs`,
`guests/hostile/{Cargo.toml,src/lib.rs}`, `probe/tests/engine.rs`.

**Interfaces que produce:**

```rust
pub struct Limits { pub memory: usize, pub fuel: Option<u64> }
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Permission { SelectedFile, NetworkConnections }
pub trait Host {
    fn file_size(&mut self) -> u64;
    fn file_read(&mut self, offset: u64, out: &mut [u8]) -> std::io::Result<usize>;
    fn connections(&mut self) -> Vec<u8>; // JSON
}
#[derive(Debug)]
pub enum EngineError { Invalid, MissingImport(String), OutOfFuel, Trap(String), BadOutput }
pub fn run(wasm: &[u8], granted: &[Permission], host: Box<dyn Host>, input: &[u8],
           limits: Limits) -> Result<Vec<u8>, EngineError>;
```

Contrato con el módulo: exporta `memory`, `alloc(len: u32) -> u32` y `run(ptr: u32, len: u32) -> u64`
(puntero en los 32 bits altos y largo en los bajos). Importa del módulo `naygo`: `file_size() -> u64`,
`file_read(offset: u64, ptr: u32, len: u32) -> u32` y `connections(ptr: u32, cap: u32) -> u32` (largo
total del JSON; escribe solo si cabe). Una función sin permiso **no se registra** en el `Linker`.

- [ ] **Paso 1: preparar el worktree y el destino**

```bash
git worktree add -b spike/extensiones-fase0 D:/Empresas/ISGroth/naygo-spike-extensiones main
rustup target add wasm32-unknown-unknown --toolchain 1.96.0
```

  Se espera ver el destino en `rustup target list --installed`. Es una descarga del sitio oficial de
  Rust.

- [ ] **Paso 2: crear el workspace y el módulo hostil**

  `guests/hostile` responde según el primer byte de la entrada: `0` devuelve la misma entrada; `1`
  ciclo infinito; `2` pide memoria hasta que falla y entonces ejecuta `unreachable`; `3` devuelve un
  puntero y largo fuera de su memoria; `4` llama a `connections`. El modo `4` va tras la feature de
  Cargo `net`, para compilar `hostile.wasm` sin esa importación y `hostile_net.wasm` con ella.

- [ ] **Paso 3: escribir las pruebas en `probe/tests/engine.rs`**

```rust
assert_eq!(run_mode(0, &[]).unwrap(), vec![0, 7, 7]);                         // eco_devuelve_la_entrada
assert!(matches!(run_mode(1, &[]), Err(EngineError::OutOfFuel)));             // ciclo_infinito_se_corta
assert!(matches!(run_mode(2, &[]), Err(EngineError::Trap(_))));               // memoria_tiene_tope
assert!(matches!(run_mode(3, &[]), Err(EngineError::BadOutput)));             // salida_fuera_de_memoria
assert!(matches!(run_net(&[]), Err(EngineError::MissingImport(n)) if n == "connections"));
assert!(run_net(&[Permission::NetworkConnections]).is_ok());                  // con_permiso_funciona
assert!(matches!(run_bytes(b"no soy wasm"), Err(EngineError::Invalid)));      // modulo_invalido
```

  Con `Limits { memory: 64 MiB, fuel: Some(50_000_000) }`.

- [ ] **Paso 4: compilar los módulos y ver que las pruebas fallan**

```bash
cargo build --release --target wasm32-unknown-unknown -p hostile
cargo test -p ext-probe --test engine
```

- [ ] **Paso 5: implementar `engine::run`**

  `Config::consume_fuel(limits.fuel.is_some())`, `StoreLimitsBuilder` con `memory_size`, una instancia,
  una memoria y una tabla. `Module::new` valida; `Linker::instantiate_and_start` crea la instancia.
  Revisar rango y largo de la salida antes de copiarla.

- [ ] **Paso 6: repetir las pruebas (todas pasan) y hacer commit**

```bash
git add spike/extensiones && git commit -m "spike(extensiones): motor wasmi con limites"
```

### Tarea 2: visor `.obj`, tiempo y memoria

**Archivos:** crear `guests/obj/{Cargo.toml,src/lib.rs}`, `probe/tests/obj.rs`; modificar
`probe/src/main.rs`.

**Consume:** `engine::run`; `preview_process::{run, reader_is_contained, ARGUMENT, MEMORY_LIMIT}`;
`preview_wire::{read_request, write_response, Response}`; `MeshScene::read_wire`; `render_scene`.

**Produce:** `ext-probe` atiende `preview_process::ARGUMENT` con una petición JSON
`{"wasm": ruta, "path": ruta, "fuel": bool}` y contesta `Response::Scene`, o `Response::Message` si
falla. `ext-probe bench-obj <carpeta>` imprime una línea JSON por caso.

- [ ] **Paso 1: escribir las pruebas en `probe/tests/obj.rs`**, a través de `preview_process::run`

```rust
assert_eq!(scene("cubo_quads.obj").info.triangle_count, 12); // 6 caras de 4 vértices
assert_eq!(scene("negativos.obj").info.triangle_count, 1);   // f -3 -2 -1
assert_eq!(scene("con_texturas.obj").info.triangle_count, 1); // f 1/1/1 2/2/1 3/3/1, con CRLF
assert!(matches!(response("indice_inexistente.obj"), Response::Message(_)));
assert!(matches!(response("vacio.obj"), Response::Message(_)));
```

- [ ] **Paso 2: ejecutarlas y ver que fallan**

  `cargo test -p ext-probe --test obj`

- [ ] **Paso 3: implementar el módulo `obj` y el modo lector**

  El módulo lee en bloques de 64 KiB con `file_read`, interpreta solo `v` y `f`, divide las caras en
  abanico y devuelve el formato de `crates/core/src/mesh_scene_wire.rs`: tres `u32` (vértices,
  triángulos, largo de la unidad), vértices `f32` ×3, índices `u32` ×3 y la unidad vacía. El lector
  comprueba `reader_is_contained()` antes de abrir el archivo y valida con `MeshScene::read_wire`.

- [ ] **Paso 4: repetir las pruebas; todas pasan**

- [ ] **Paso 5: implementar `bench-obj`**

  Genera mallas de cuadrícula de 1, 5 y 20 MB en la carpeta indicada. Por cada tamaño, 7 vueltas,
  descarta la primera e informa la mediana y el máximo de: tiempo total (`preview_process::run` más
  `render_scene` a 1024 × 1024), tiempo solo del lector y `peak_committed_bytes`. Repite con y sin
  `fuel`, y agrega el mismo intérprete de `.obj` compilado nativo como referencia. Para eso el
  código de lectura vive en una función de `guests/obj` genérica sobre la fuente de bytes.

- [ ] **Paso 6: medir y guardar la salida**

```bash
cargo run --release -p ext-probe -- bench-obj D:/tmp/naygo-spike > obj.jsonl
```

  Si el caso de 20 MB pasa los 5 s, se registra `Timeout` y se busca el mayor tamaño que sí cabe,
  probando 10 y 15 MB.

- [ ] **Paso 7: commit** — `spike(extensiones): visor obj medido en el proceso aislado`

### Tarea 3: panel de conexiones y consumo

**Archivos:** crear `probe/src/connections.rs`, `guests/net/{Cargo.toml,src/lib.rs}`,
`probe/tests/connections.rs`; modificar `probe/src/main.rs`.

**Produce:**

```rust
#[derive(serde::Serialize)]
pub struct Connection { pub protocol: &'static str, pub local: String, pub remote: String,
    pub state: &'static str, pub pid: u32, pub program: String, pub program_path: String }
pub fn list() -> std::io::Result<Vec<Connection>>;
pub fn program_of(pid: u32) -> Option<std::path::PathBuf>;
```

- [ ] **Paso 1: escribir las pruebas**

```rust
// ve_una_conexion_local: TcpListener en 127.0.0.1:0 y un TcpStream conectado a él
assert!(list().unwrap().iter().any(|c| c.local.ends_with(&format!(":{port}"))
    && c.pid == std::process::id() && !c.program.is_empty()));
assert_eq!(program_of(u32::MAX), None);        // programa_terminado_no_falla
assert!(table.rows <= 5_000 && table.columns <= 16); // el módulo recorta 6.000 filas de entrada
```

- [ ] **Paso 2: ejecutarlas y ver que fallan**

  `cargo test -p ext-probe --test connections`

- [ ] **Paso 3: implementar**

  `GetExtendedTcpTable` y `GetExtendedUdpTable`, IPv4 e IPv6, con reintento si el tamaño cambia entre
  llamadas. Programa con `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` y
  `QueryFullProcessImageNameW`; si falla, texto vacío. No se resuelven nombres. Features de `windows`:
  `Win32_NetworkManagement_IpHelper` y `Win32_Networking_WinSock`. El módulo `net` convierte el JSON
  en una tabla de Programa, Destino, Puerto y Estado.

- [ ] **Paso 4: repetir las pruebas; todas pasan**

- [ ] **Paso 5: implementar y correr `ext-probe bench-panel`**

  Un proceso persistente refresca cada 5 s durante 2 minutos y mantiene cargada la instancia del
  módulo. Informa CPU promedio (tiempo de `GetProcessTimes` dividido por el tiempo real y por los
  núcleos lógicos, y también sin dividir), memoria comprometida máxima y milisegundos por refresco,
  separando la consulta a Windows del módulo.

```bash
cargo run --release -p ext-probe -- bench-panel > panel.jsonl
```

- [ ] **Paso 6: commit** — `spike(extensiones): panel de conexiones medido`

### Tarea 4: AppContainer como segunda barrera

**Archivos:** crear `probe/src/appcontainer.rs`, `probe/tests/appcontainer.rs`; modificar
`probe/src/main.rs`.

**Produce:**

```rust
#[derive(Debug)]
pub enum LaunchError { Profile(i32), Create(i32), Pipe(std::io::Error) }
pub fn launch(exe: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>, LaunchError>;
pub fn grant_read_execute(exe: &Path) -> std::io::Result<()>; // ALL APPLICATION PACKAGES, solo ese archivo
```

`ext-probe check-isolation` lee de stdin una ruta de archivo y un puerto, y contesta JSON:
`{"own_file": bool, "connect": bool, "write_temp": bool, "wasm": bool}`.

- [ ] **Paso 1: escribir las pruebas**

```rust
let r = check(&exe_copied_to("Ruta con espacios y ñ"));
assert!(!r.own_file && !r.connect); // sin archivos del usuario ni red
assert!(r.wasm);                    // el motor igual funciona adentro
```

  La prueba crea el archivo y un `TcpListener` local, y comprueba primero que **sin** AppContainer
  ambos accesos resultan.

- [ ] **Paso 2: ejecutarlas y ver que fallan**

  `cargo test -p ext-probe --test appcontainer`

- [ ] **Paso 3: implementar `launch`**

  `CreateAppContainerProfile("ISGroth.Naygo.Spike")` sin capacidades; si ya existe,
  `DeriveAppContainerSidFromAppContainerName`. `CreateProcessW` con
  `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` y solo las tuberías en
  `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`. Al terminar, `DeleteAppContainerProfile`. Feature de
  `windows`: `Win32_Security_Isolation`.

- [ ] **Paso 4: probar las ubicaciones reales**

  Copiar `ext-probe.exe` a cada una, primero sin `grant_read_execute` y luego con él. Anotar si
  arranca, el código de error y los milisegundos de arranque frente al lanzamiento normal.

  | Ubicación | Representa |
  |---|---|
  | `%USERPROFILE%\NaygoSpike\` | Instalado: `AppData\Local\Programs\Naygo` tampoco da permiso a AppContainer |
  | `D:\tmp\naygo-spike\portable\` | Portable en otra unidad |
  | Un USB FAT32 o exFAT, si Nicolás conecta uno | Portable sin permisos NTFS |

  No se cambian permisos de la instalación real de Naygo. Las copias y el perfil se borran al final.

- [ ] **Paso 5: repetir las pruebas y hacer commit** —
  `spike(extensiones): segunda barrera con AppContainer`

  Si no arranca ni con el permiso agregado, la tarea termina igual: ese es el resultado que se
  informa.

### Tarea 5: tamaño de `naygo.exe` e informe

**Archivos:** modificar (solo en la rama) `crates/ui-slint/Cargo.toml` y
`crates/ui-slint/src/preview_isolated.rs`; crear `docs/evidencia/MEDICION-extensiones-fase0.md`.

- [ ] **Paso 1: compilar la referencia sin cambios** (en segundo plano: pasa de 2 minutos)

```bash
cargo build --release -p naygo-ui-slint --bin naygo --locked
```

  Guardar una copia de `naygo.exe` y sus bytes.

- [ ] **Paso 2: agregar el motor al ejecutable real**

  Copiar `engine.rs` a `crates/ui-slint/src/extension_engine.rs`, agregar `wasmi = "=2.0.6"` y
  llamarlo desde `dispatch()` con el argumento `--naygo-extension-spike`, para que el enlazador no lo
  descarte. Compilar igual que en el paso 1, sin `--locked`, y anotar la diferencia en bytes.

- [ ] **Paso 3: comprobar que el arranque no cambia**

  `cargo test -p naygo-ui-slint --test preview_process` pasa, y el tiempo del modo lector (imagen
  pequeña, 7 vueltas, mediana) es comparable entre ambos ejecutables.

- [ ] **Paso 4: escribir el informe**

  Equipo y versiones; una tabla con cada meta, el valor medido y «cumple» o «no cumple»; costo de
  `fuel`; WASM frente a nativo; resultado de AppContainer por ubicación; licencias que agrega
  `wasmi` según `cargo tree -p wasmi`; y una recomendación por cada decisión:

  1. motor: seguir con `wasmi` o probar `wasmtime`;
  2. tope de tamaño del visor `.obj`, o cambiar de visor;
  3. AppContainer: incluirlo, incluirlo con permiso agregado o buscar otra barrera.

  Solo si `wasmi` no cumple una meta de velocidad: repetir la medición de la tarea 2 con la versión
  LTS vigente de `wasmtime` y los mismos módulos, y agregar esa columna.

- [ ] **Paso 5: commit en la rama y entregar el informe a Nicolás**

  Copiar el informe a la carpeta principal solo cuando él lo pida. No empezar la etapa 1: requiere su
  decisión sobre los tres puntos y su propio plan.

- [ ] **Paso 6: limpieza, con el visto bueno de Nicolás**

  Quitar el worktree y las carpetas `NaygoSpike` y `D:/tmp/naygo-spike`. La rama queda como
  referencia hasta que él diga.
