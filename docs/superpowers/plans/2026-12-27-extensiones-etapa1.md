# Extensiones, etapa 1: visores. Plan de implementación

> **Para agentes:** SUB-SKILL REQUERIDA: usar superpowers:subagent-driven-development o
> superpowers:executing-plans para ejecutar este plan tarea por tarea. Los pasos usan casillas
> (`- [ ]`).

**Objetivo:** instalar un paquete `.naygoext` firmado y ver un `.obj` en la Vista previa, leído por
una extensión aislada, en una compilación interna de Naygo.

**Arquitectura:** `core` valida paquetes, guarda el índice de instaladas y corre el módulo con
`wasmi`. `platform` lanza `naygo.exe` dentro de un AppContainer y un Job, y le entrega el archivo ya
abierto. `ui-slint` conecta eso con la Vista previa y con Configuración → Extensiones. Todo queda
detrás de una feature de Cargo apagada por defecto, así que la versión pública no cambia.

**Tecnologías:** Rust 1.96.0, `wasmi` 2.0.6, `ed25519-compact` 2.8.0, `windows` 0.62, Slint 1.16,
destino `wasm32-unknown-unknown`.

**Spec:** [2026-12-27-extensiones-design.md](../specs/2026-12-27-extensiones-design.md), secciones 4
a 10. Cifras de partida: `docs/evidencia/MEDICION-extensiones-fase0.md`, en la rama
`spike/extensiones-fase0`.

**Aprobado por Nicolás el 27 de diciembre de 2026, tras la fase 0:** seguir con `wasmi`; 20 MB como
tope provisorio del visor `.obj`; incluir AppContainer sin agregar permisos.

**Fuera de este plan:** paneles, tablas, listas de datos, gráficos y `network-connections` (etapa 2);
guía para autores y publicación (etapa 3).
También quedan para la etapa 3 el ícono y los textos traducidos del paquete, que son opcionales en el
spec: decodificar una imagen ajena exige hacerlo en el proceso aislado. Hasta entonces, un paquete que
los traiga se rechaza.

## Restricciones globales

- Rama `feat/extensiones-etapa1` desde `main`, en un worktree propio en `D:`. No se toca la carpeta
  principal ni su rama. No se hace push, PR ni release sin el visto bueno de Nicolás.
- La rama del spike no se fusiona: se copia lo que sirve y se adapta.
- **Features:** `extensions` (en `naygo-core`, `naygo-platform` y `naygo-ui-slint`), apagada por
  defecto, y `extensions-dev`, que además acepta la clave de desarrollo. Con ambas apagadas no se
  compilan `wasmi` ni `ed25519-compact`, y la categoría no aparece.
- Sin extensiones instaladas: ningún proceso nuevo y ninguna diferencia medible al arrancar o navegar.
- El hilo de UI nunca hace I/O: leer, validar, instalar y abrir archivos van en workers.
- Proceso del visor: 192 MiB, 5 s y un solo proceso. Memoria del módulo: 128 MiB.
- Paquete: 16 MiB comprimido, 32 MiB descomprimido, 8 MiB el módulo.
- Respuesta: texto de 1 MiB, imagen de 2048 × 2048 y escena de 48 MiB, validadas antes de reservar.
- El proceso aislado nunca recibe la ruta del archivo, solo nombre, tamaño, fecha y un handle de lectura.
- Si el aislamiento no se puede aplicar, no se ejecuta la extensión. No hay camino alternativo.
- Textos de Naygo por clave en los 10 idiomas. Encabezado SPDX en cada archivo nuevo.
- Dependencias nuevas con licencia permisiva y anotadas en `THIRD-PARTY-NOTICES.md`.
- `naygo.exe` crece como máximo 2 MiB respecto de la misma compilación sin la feature.
- Antes de cada commit: `cargo fmt --all -- --check`, y tests y clippy de los crates tocados, con la
  feature. Compilar y probar en partes que no dependan entre sí se hace en paralelo.

## Decisiones tomadas en este plan

| Decisión | Motivo | Si está mal |
|---|---|---|
| Sin `fuel` en los visores | Los 5 s del supervisor ya cortan un ciclo infinito, y `fuel` cuesta cerca de 10 % | Se activa en `Limits` |
| El archivo se entrega como handle heredado y el módulo por la tubería | El handle no copia el archivo; el módulo por la tubería es exactamente el que se verificó | Se cambia dentro de `extension_process` |
| Un solo perfil de AppContainer, `ISGroth.Naygo.Extensions`, sin capacidades | Crear uno por uso cuesta unos 20 ms. Se borra al desinstalar la última extensión | Se deriva uno por `id` |
| Se guarda el paquete completo, sin descomprimir | Un solo archivo y un solo hash que verificar | Se agrega una caché del módulo |
| `ed25519-compact` para la firma | Ed25519 estándar, MIT y sin dependencias. No revisé si tiene auditoría | Está detrás de una función; se cambia por `ed25519-dalek` |
| La clave de desarrollo se deriva de un texto público del código | No hay un secreto que cuidar y solo la acepta `extensions-dev` | Se genera una por equipo |

## Lo que revisar con más atención

Casos que el spec sugiere sin detallar y que más probablemente molesten a alguien:

1. **Archivo en una unidad de red caída:** abrirlo se queda esperando. Cambiar de archivo o cancelar
   debe responder igual y no dejar la Vista previa sin plazas (tarea 1).
2. **Archivo que se borra, mueve o reescribe mientras se ve:** la extensión no debe impedirlo, y la
   Vista previa muestra un aviso normal (tarea 1).
3. **`.obj` reales:** índices negativos, `v//n`, CRLF, BOM, líneas cortadas entre bloques, sin caras o
   vacíos (tarea 6).
4. **Corte de luz o disco lleno al instalar o actualizar:** queda la versión anterior o ninguna, nunca
   una a medias (tarea 4).
5. **Portable copiada a otro equipo, o en una carpeta de solo lectura:** el perfil de AppContainer se
   crea al usarlo; si no se puede escribir, instalar explica el motivo (tareas 1 y 4).

## Archivos

| Archivo | Responsabilidad |
|---|---|
| `crates/platform/src/extension_process.rs` | AppContainer, Job, tuberías y entrega del archivo |
| `crates/core/src/extension_wire.rs` | Formato del pedido al proceso aislado |
| `crates/core/src/extensions/mod.rs` | Tipos comunes y reexportaciones |
| `crates/core/src/extensions/text.rs` | Limpieza de texto ajeno |
| `crates/core/src/extensions/manifest.rs` | Manifiesto y sus reglas |
| `crates/core/src/extensions/signature.rs` | Firma, claves confiables y lista bloqueada |
| `crates/core/src/extensions/package.rs` | Leer y escribir `.naygoext` |
| `crates/core/src/extensions/store.rs` | Índice, instalar, actualizar, quitar y asignar tipos |
| `crates/core/src/extensions/engine.rs` | `wasmi` con límites y permisos |
| `crates/core/src/extensions/view.rs` | Contrato del visor: pedido y respuesta |
| `extensions/` | Workspace aparte: `tool/` es `naygo-ext` (claves, empaquetar, firmar e inspeccionar; interna) y `obj/`, la extensión |
| `crates/ui-slint/src/extension_view.rs` | Modo interno de `naygo.exe` y su lado supervisor |
| `crates/ui-slint/src/extensions_io.rs` | Worker de importar, instalar y quitar |
| `crates/ui-slint/src/callbacks_extensions.rs` | Conexión de Configuración → Extensiones |
| `crates/ui-gen/ui/extensions-page.slint`, `extension-card.slint` | Lista y ficha |
| Se modifican | `preview_process.rs`, `preview.rs`, `preview-panel.slint`, `config-window.slint`, `types.slint`, `i18n.slint`, `i18n_keys.rs`, los 10 `i18n/*.json`, `ci.yml` |

---

### Tarea 1: proceso aislado con AppContainer, Job y archivo entregado

Va primero porque junta lo que la fase 0 probó por separado. Si no funciona, el resto cambia.

**Archivos:**
- Crear: `crates/core/src/extension_wire.rs`, `crates/platform/src/extension_process.rs`
- Modificar: `crates/platform/src/preview_process.rs` (separar `Job::create` de `Job::attach_mode`),
  `crates/{core,platform}/Cargo.toml`, `crates/{core,platform}/src/lib.rs`
- Probar: `crates/platform/tests/extension_containment.rs` (con `harness = false`: se ejecuta a sí
  mismo como hijo)

**Interfaces que entrega:**

```rust
// core::extension_wire — cabecera "NGX1", handle u64, dos largos u32, pedido y módulo
pub const MODULE_MAX: usize = 8 * 1024 * 1024;
pub struct Frame { pub file_handle: u64, pub request: Vec<u8>, pub module: Vec<u8> }
pub fn write(writer: &mut impl Write, frame: &Frame) -> io::Result<()>;
pub fn read(reader: &mut impl Read) -> io::Result<Frame>;

// platform::extension_process
pub const ARGUMENT: &str = "--naygo-extension-view-v1";
pub const PROFILE_NAME: &str = "ISGroth.Naygo.Extensions";
pub enum Error { Cancelled, Timeout, Failed, NotContained }
pub struct Launch<'a> { pub executable: &'a Path, pub request: Vec<u8>, pub module: Vec<u8>, pub file: File }
pub fn open_file(path: &Path, token: &CancellationToken) -> Result<File, OpenError>;
pub enum OpenError { Cancelled, Timeout, NotAFile, Io(io::Error) }
pub fn run(launch: Launch<'_>, token: &CancellationToken) -> Result<preview_process::Output, Error>;
pub fn remove_profile() -> io::Result<()>;
// lado del hijo
pub struct Received { pub request: Vec<u8>, pub module: Vec<u8>, pub file: File }
pub fn is_contained() -> bool;
pub fn receive() -> io::Result<Received>;
```

- [ ] **Paso 1:** crear el worktree y la rama. Copiar el spec, los dos planes y el informe de la fase 0,
  y hacer con ellos el primer commit: `docs: diseño y planes del sistema de extensiones`.
- [ ] **Paso 2: pruebas del formato** en `extension_wire.rs`, que deben fallar: ida y vuelta; se rechazan
  cabecera distinta, pedido vacío o mayor que `REQUEST_MAX`, módulo vacío o mayor que `MODULE_MAX`, y
  un largo gigante con datos cortos, sin reservarlo.
- [ ] **Paso 3:** implementar `extension_wire` y ver pasar las pruebas.
  `cargo test -p naygo-core --features extensions extension_wire`
- [ ] **Paso 4: pruebas de contención**, que deben fallar. El hijo recibe el nombre del caso en el
  pedido y responde con `Response::Text`:

| Prueba | Comprueba |
|---|---|
| `child_is_contained` | `is_contained()` es verdadero, con AppContainer, cero capacidades, 192 MiB y 1 proceso |
| `child_reads_the_delivered_file` | Lee el contenido exacto por el handle |
| `child_cannot_open_the_file_by_path` | Error 5 al abrir por ruta el mismo archivo |
| `child_cannot_write_through_the_handle` | Escribir por el handle falla |
| `child_cannot_connect_to_loopback` | No conecta a un servidor de prueba en 127.0.0.1 |
| `child_cannot_spawn` | Crear otro proceso falla |
| `memory_over_the_limit_fails` | Reservar 384 MiB falla sin exceder 192 MiB |
| `infinite_loop_is_a_timeout` | `Error::Timeout` antes de 7 s y proceso terminado |
| `cancel_kills_the_child` | `Error::Cancelled` en menos de 1 s |
| `without_container_it_refuses` | Lanzado a mano, el hijo sale con error sin leer el pedido |
| `only_expected_handles_are_inherited` | Un archivo heredable abierto por el padre no es accesible para el hijo |
| `file_can_be_deleted_while_reading` | El padre borra el archivo con el hijo leyendo |
| `parallel_launches_share_the_profile` | Dos lanzamientos simultáneos terminan bien |

- [ ] **Paso 5: implementar `run`.** Partir de `spike/extensiones/probe/src/appcontainer.rs`, con estos
  cambios:
  - el Job va en `PROC_THREAD_ATTRIBUTE_JOB_LIST`, para que el hijo nazca limitado;
  - la lista de handles heredables lleva las tres tuberías y el archivo, duplicado solo con
    `GENERIC_READ`; el valor va en `Frame::file_handle`;
  - `CREATE_NO_WINDOW` y `BELOW_NORMAL_PRIORITY_CLASS`, igual que el lector actual;
  - el perfil se crea al primer uso y no se borra al terminar;
  - la respuesta se lee con `preview_wire::read_response`, exige EOF y código de salida 0, y se cancela
    igual que `run_with_limit`. Compartir ese ciclo de espera, no copiarlo;
  - la salida por el límite de CPU del Job se informa como `Timeout`.
- [ ] **Paso 6: implementar `open_file`.** Usa `long_path::to_verbatim`, comparte lectura, escritura y
  borrado, y rechaza lo que no sea un archivo normal. Abre en un hilo auxiliar; al cancelar o a los 5 s
  llama a `CancelSynchronousIo` sobre ese hilo y retorna sin esperar más de 250 ms. Prueba
  `open_is_cancellable`, con una tubería con nombre ocupada como en
  `text_reader_cancel_and_timeout_while_actual_file_read_is_blocked`.
- [ ] **Paso 7:** correr la suite nueva y la del lector actual, que no debe cambiar.
  `cargo test -p naygo-platform --features extensions` y
  `cargo test -p naygo-ui-slint --test preview_process`. Esperado: todo pasa.
- [ ] **Paso 8:** commit `feat(extensiones): proceso aislado con AppContainer, Job y archivo entregado`.

### Tarea 2: comprobar USB, instalación y rutas difíciles

**Archivos:** crear `crates/platform/examples/extension_location.rs` y
`docs/evidencia/VALIDACION-extensiones-etapa1.md`.

**Usa:** `extension_process::{run, open_file, is_contained}`.

- [ ] **Paso 1:** el ejemplo se copia a sí mismo a la carpeta indicada, lanza esa copia aislada contra
  un archivo de prueba, e imprime sistema de archivos, resultado y tiempo. No imprime rutas ni nombres
  del usuario, y borra lo que creó.
- [ ] **Paso 2:** correrlo en una carpeta de `D:`, una de `C:` bajo el perfil, y una ruta con espacios,
  tildes y más de 260 caracteres. Esperado: contenida y archivo leído en las tres.
- [ ] **Paso 3:** pedir a Nicolás un USB en exFAT o FAT32 con espacio libre y correrlo ahí. No se
  formatea nada.
- [ ] **Paso 4:** anotar los resultados y hacer commit
  `docs(extensiones): validación de AppContainer por ubicación`.

**Parada:** si falla en alguna ubicación, no se quita AppContainer ni se cambian permisos. Se detiene
la integración y se le presentan alternativas a Nicolás, como pide la sección 6 del spec. Las tareas 3
a 6 no dependen de esto y pueden avanzar mientras aparece el USB.

### Tarea 3: paquete, manifiesto y firma

**Archivos:** crear `crates/core/src/extensions/{mod,text,manifest,signature,package}.rs`,
`extensions/Cargo.toml` (workspace aparte) y `extensions/tool/{Cargo.toml,src/main.rs}`; modificar
`crates/core/Cargo.toml` y el `Cargo.toml` raíz (`exclude = ["extensions"]`).

La herramienta no va en el workspace principal: al compilarlo entero, Cargo le activaría la feature
`extensions` a `naygo-core`, y las pruebas sin features dejarían de representar la versión pública.

**Interfaces que entrega:**

```rust
// text
pub fn clean_block(text: &str) -> String;   // conserva \n y \t
pub fn is_clean_line(text: &str) -> bool;   // sin control ni cambio de dirección

// manifest
pub enum Permission { SelectedFile, NetworkConnections }
pub struct Version { pub major: u32, pub minor: u32, pub patch: u32 }   // Ord
pub struct ViewerDecl { pub id: String, pub extensions: Vec<String>, pub max_file_mb: u32 }
pub struct Privacy { pub collects_statistics: bool, pub servers: Vec<String>, pub statement: String }
pub struct Manifest { pub schema: u32, pub api: u32, pub id: String, pub version: Version, pub name: String,
    pub author: Author, pub license: String, pub permissions: Vec<Permission>, pub runs: Runs,
    pub viewers: Vec<ViewerDecl>, pub panels: Vec<serde_json::Value>, pub privacy: Privacy }
pub fn parse(json: &[u8]) -> Result<Manifest, PackageError>;

// signature
pub type PublicKey = [u8; 32];
pub enum Origin { Isgroth, External }
pub fn origin(key: &PublicKey) -> Origin;
pub fn is_blocked(id: &str, version: &Version) -> bool;

// package
pub struct Package { pub manifest: Manifest, pub module: Vec<u8>, pub license_text: String,
    pub public_key: PublicKey, pub sha256: [u8; 32] }
pub fn read(bytes: &[u8]) -> Result<Package, PackageError>;
pub fn build(files: &BTreeMap<String, Vec<u8>>, seed: &[u8; 32]) -> Result<Vec<u8>, PackageError>;
pub enum PackageError { NotAPackage, TooBig, BadPath(String), UnexpectedFile(String), MissingFile(&'static str),
    BadManifest(&'static str), NewerSchema, NewerApi, UnknownPermission(String), Unsupported(&'static str),
    Unsigned, BadSignature }
```

**Reglas:**

- Archivos aceptados: `manifest.json`, `module.wasm`, `LICENSE` y `signature.json`, todos obligatorios.
  Cualquier otro se rechaza, igual que `..`, rutas absolutas y `\`.
- `signature.json` lleva `algorithm` (`ed25519`), `public_key` y `signature` en hexadecimal. Se firma
  `"naygo-extension-v1\0"` seguido, por cada archivo ordenado por nombre, de largo del nombre (u32 LE),
  nombre, tamaño (u64 LE) y SHA-256.
- `id`: `^[a-z0-9]+(\.[a-z0-9-]+)+$`, hasta 64 caracteres. Nombre, autor y licencia: 1 a 60. Página:
  hasta 200. Declaración de privacidad: 1 a 400. Todos deben cumplir `is_clean_line`.
- `viewers`: de 1 a 8, cada uno con 1 a 16 tipos en minúscula (`[a-z0-9]{1,16}`) y `max_file_mb` de 1 a
  64. Un visor exige `selected-file`.
- `schema` y `api` aceptan solo 1. `servers` debe ir vacío y `runs` solo acepta `visible`.
- En esta etapa, `panels` con contenido y `network-connections` devuelven `Unsupported`.
- Un campo desconocido se rechaza.

- [ ] **Paso 1: pruebas que fallan.** Texto: se quitan C0, C1, `U+200E/F`, `U+061C`, `U+202A–202E` y
  `U+2066–2069`; se conservan tildes, emojis y escritura árabe o hebrea. Firma: vectores 1 y 2 de
  RFC 8032. Manifiesto: el válido, y uno inválido por cada regla. Paquete:

```rust
assert_eq!(read(&altered_module).unwrap_err(), PackageError::BadSignature);
assert_eq!(read(&altered_manifest).unwrap_err(), PackageError::BadSignature);
assert_eq!(read(&altered_license).unwrap_err(), PackageError::BadSignature);
assert!(matches!(read(&extra_file).unwrap_err(), PackageError::UnexpectedFile(_)));
assert_eq!(read(&without_signature).unwrap_err(), PackageError::Unsigned);
assert!(matches!(read(&escaping_path).unwrap_err(), PackageError::BadPath(_)));
assert_eq!(read(&bomb_over_32_mib).unwrap_err(), PackageError::TooBig);
assert_eq!(read(&module_over_8_mib).unwrap_err(), PackageError::TooBig);
assert_eq!(read(b"no es un zip").unwrap_err(), PackageError::NotAPackage);
```

  La bomba declara un tamaño falso en su cabecera: el tope se aplica a lo que realmente sale al
  descomprimir.
- [ ] **Paso 2:** implementar los módulos. La firma se verifica antes de interpretar el manifiesto.
  `ISGROTH_KEYS` y `BLOCKED` parten vacías; `extensions-dev` agrega la clave de desarrollo como ISGroth.
- [ ] **Paso 3:** `cargo test -p naygo-core --features extensions extensions::`. Esperado: pasa.
- [ ] **Paso 4: herramienta `naygo-ext`**, con `keygen <archivo>`, `pack <carpeta> <salida> --key <archivo>`,
  `pack <carpeta> <salida> --dev` e `inspect <paquete>`. `keygen` no sobrescribe un archivo existente y
  avisa que la clave no debe entrar al repositorio. El aleatorio sale de `getrandom`. Prueba: empaquetar
  y volver a inspeccionar.
- [ ] **Paso 5:** commit `feat(extensiones): paquete firmado y herramienta interna naygo-ext`.

### Tarea 4: instalar, actualizar, quitar y asignar tipos

**Archivos:** crear `crates/core/src/extensions/store.rs`; modificar `crates/ui-slint/src/packs.rs`
(solo pruebas).

**Usa:** `package::{read, Package}`, `signature::{origin, is_blocked}`.

**Interfaces que entrega:**

```rust
pub struct Installed { pub manifest: Manifest, pub file: String, pub sha256: String, pub public_key: String,
    pub enabled: bool, pub failures: u8, pub paused: bool }
pub struct Index { pub schema: u32, pub extensions: Vec<Installed>, pub viewers: BTreeMap<String, String> }
pub enum Change { New, Update { from: Version }, Downgrade { from: Version }, SameVersion, Identical }
pub struct Differences { pub permissions: bool, pub license: bool, pub author: bool, pub privacy: bool }
pub struct Plan { pub change: Change, pub differences: Differences, pub origin: Origin }
pub enum StoreError { KeyChanged, Blocked, Io(io::Error) }
pub enum LoadError { Missing, Changed, Blocked, Io(io::Error) }

pub struct Store { /* carpeta `extensions` */ }
impl Store {
    pub fn new(config_dir: &Path) -> Store;
    pub fn load(&self) -> Index;                       // sin carpeta: vacío, sin crear nada
    pub fn plan(&self, index: &Index, package: &Package) -> Result<Plan, StoreError>;
    pub fn install(&self, index: &Index, bytes: &[u8], package: &Package, naygo_opens: &dyn Fn(&str) -> bool)
        -> Result<Index, StoreError>;
    pub fn uninstall(&self, index: &Index, id: &str) -> Result<Index, StoreError>;
    pub fn save(&self, index: &Index) -> io::Result<()>;
    pub fn load_package(&self, installed: &Installed) -> Result<Package, LoadError>;
}
impl Index {
    pub fn set_enabled(&mut self, id: &str, enabled: bool);          // activar quita la pausa
    pub fn set_viewer(&mut self, ext: &str, id: Option<&str>);       // None: el visor de Naygo
    pub fn record(&mut self, id: &str, ok: bool);                    // 3 fallas seguidas: pausa
    pub fn viewer_for(&self, ext: &str, rule_disabled: bool, naygo_opens: bool) -> Viewer<'_>;
}
pub enum Viewer<'a> { Naygo, Extension(&'a Installed, &'a ViewerDecl), Unavailable(&'a Installed, Unavailable) }
pub enum Unavailable { Disabled, Paused, Blocked }
```

**Reglas:** los paquetes se guardan como `extensions/<id>-<16 primeros hex del sha256>.naygoext` y el
índice como `extensions/index.json`, con `fs_util::write_atomic`. El orden es paquete nuevo, índice,
borrar el anterior. Un índice ilegible se renombra a `index.json.bad` y se parte vacío, con aviso en el log.

- [ ] **Paso 1: pruebas que fallan.**

| Prueba | Comprueba |
|---|---|
| `new_type_is_assigned_on_install` | `.obj` queda asignado a la extensión |
| `known_type_stays_with_naygo` | Una extensión para `.stl` no lo toma hasta `set_viewer` |
| `second_extension_does_not_steal_a_type` | Sigue la que estaba |
| `disabled_rule_wins` | `rule_disabled` devuelve `Viewer::Naygo` |
| `disabled_or_paused_falls_back` | Con visor de Naygo, `Naygo`; sin él, `Unavailable` |
| `update_keeps_choices` | Conserva activación y tipos, y reinicia las fallas |
| `update_drops_removed_types` | Un tipo que la versión nueva ya no abre se desasigna |
| `other_key_is_rejected` | `KeyChanged`; tras desinstalar, se puede instalar |
| `older_version_is_a_downgrade` | `Change::Downgrade` con la versión actual |
| `changed_file_does_not_load` | Un byte distinto en disco devuelve `LoadError::Changed` |
| `interrupted_install_keeps_previous` | Con el paquete nuevo escrito y el índice no, sigue la anterior |
| `failed_write_reports_and_keeps_index` | Carpeta no escribible: `Io` y el índice en memoria no cambia |
| `three_failures_pause` | Dos fallas y un acierto no pausan; tres seguidas sí |
| `load_does_not_create_anything` | Sin carpeta `extensions`, no aparece ninguna |

- [ ] **Paso 2:** implementar y ver pasar.
  `cargo test -p naygo-core --features extensions extensions::store`
- [ ] **Paso 3:** pruebas en `packs.rs`: exportar la configuración con extensiones instaladas no las
  incluye, e importar un `.naygoconf` con `extensions/index.json` se rechaza.
- [ ] **Paso 4:** commit `feat(extensiones): instalar, actualizar, quitar y asignar tipos`.

### Tarea 5: motor y contrato del visor

**Archivos:** crear `crates/core/src/extensions/{engine,view}.rs`; modificar `crates/core/Cargo.toml`
(`wasmi` con `default-features = false` y `std`, `validate`, `stable`, `auto-dispatch`; `wat` solo para
pruebas).

**Interfaces que entrega:**

```rust
// engine
pub struct Limits { pub memory: usize }
pub trait Host { fn file_size(&mut self) -> u64; fn file_read(&mut self, offset: u64, out: &mut [u8]) -> io::Result<usize>; }
pub enum EngineError { Invalid, MissingImport(String), Trap(String), BadOutput }
pub fn run(wasm: &[u8], granted: &[Permission], host: Box<dyn Host>, input: &[u8], limits: Limits)
    -> Result<Vec<u8>, EngineError>;

// view
pub struct ViewRequest { pub api: u32, pub viewer: String, pub language: String, pub file: FileFacts,
    pub permissions: Vec<Permission> }
pub struct FileFacts { pub name: String, pub size: u64, pub modified: Option<i64> }   // segundos Unix
pub fn decode(output: &[u8]) -> io::Result<preview_wire::Response>;
```

**Contrato `api: 1`, provisorio hasta la etapa 3.** El módulo exporta `memory`, `alloc(u32) -> u32` y
`run(ptr, len) -> u64` (puntero en los 32 bits altos y largo en los bajos). Con `selected-file` puede
importar `naygo.file_size() -> u64` y `naygo.file_read(offset: u64, ptr: u32, len: u32) -> u32`. La
entrada es `ViewRequest` en JSON, sin `permissions`. La respuesta parte con un byte: `1` texto UTF-8,
`2` imagen (ancho y alto u32 LE, RGBA), `3` escena en el formato de `mesh_scene_wire`, `4` mensaje del
autor en UTF-8. Texto y mensaje pasan por `clean_block`.

- [ ] **Paso 1: pruebas que fallan.** Copiar las que apliquen de `spike/extensiones/probe/tests/engine.rs`,
  con los módulos escritos en `wat`: memoria sobre el tope, módulo inválido, sin `memory`, puntero de
  salida fuera de rango, lectura fuera de rango, tabla gigante, importar `file_read` sin permiso
  (`MissingImport("file_read")`) e importar algo que no existe. De `decode`: cada tipo válido; byte
  desconocido, vacío, imagen con largo que no calza, lado de 2049, escena con índice fuera de rango y
  texto de más de 1 MiB, todos rechazados; y un texto con `U+202E`, que sale sin él.
- [ ] **Paso 2:** adaptar `engine.rs` del spike sin `fuel` ni conexiones, e implementar `view.rs`.
- [ ] **Paso 3:** `cargo test -p naygo-core --features extensions extensions::`. Esperado: pasa.
- [ ] **Paso 4:** commit `feat(extensiones): motor wasmi y contrato del visor`.

### Tarea 6: extensión `.obj` y modo interno de `naygo.exe`

**Archivos:**
- Crear: `extensions/obj/{Cargo.toml,src/lib.rs,manifest.json,LICENSE}`, `scripts/build-extensions.sh`,
  `crates/ui-slint/src/extension_view.rs`
- Modificar: `extensions/Cargo.toml` (miembro `obj` y perfil `guest` del spike),
  `crates/ui-slint/Cargo.toml`, `crates/ui-slint/src/{main,preview_isolated}.rs`,
  `.github/workflows/ci.yml`, `scripts/test-all.ps1`
- Probar: `crates/ui-slint/tests/extension_view.rs`

**Usa:** `extension_process::{run, open_file, receive, is_contained}`, `engine::run`, `view::{ViewRequest, decode}`.

**Interfaces que entrega:**

```rust
// ui-slint::extension_view
pub fn serve() -> io::Result<()>;   // lado aislado, elegido por extension_process::ARGUMENT
pub enum Outcome { Response(Response), TooBig { max_mb: u32 }, Unreadable, Timeout, Failed, NotContained, Cancelled }
pub fn view(package: &Package, viewer: &ViewerDecl, path: &Path, language: &str, token: &CancellationToken) -> Outcome;
```

Manifiesto: `id` `cl.isgroth.visor-obj`, versión `1.0.0`, licencia `MIT`, `selected-file`, un visor para
`obj` con `max_file_mb` 20 y «No recopila datos.».

- [ ] **Paso 1: pruebas nativas del lector** (`cargo test` dentro de `extensions/`): traer las del spike y
  completar con índices negativos, `v//n`, `v/t/n`, caras de 5 vértices, CRLF, BOM, última línea sin
  salto, línea cortada entre dos bloques de 64 KiB, comentarios, archivo vacío, solo vértices, índice 0
  o inexistente, `NaN` y más de 2.000.000 de triángulos.
- [ ] **Paso 2:** portar el lector al contrato nuevo (byte 3 o 4). Mensajes en español si `language`
  parte con `es`, y en inglés para el resto.
- [ ] **Paso 3:** `scripts/build-extensions.sh` compila el módulo y lo empaqueta con
  `naygo-ext pack --dev` en `extensions/dist/visor-obj.naygoext`, ignorado por git.
- [ ] **Paso 4: pruebas de punta a punta que fallan**, con el `naygo.exe` real y el paquete compilado:

| Prueba | Comprueba |
|---|---|
| `obj_file_becomes_a_scene` | Un cubo entrega 8 vértices y 12 triángulos |
| `author_message_reaches_the_parent` | Un `.obj` sin caras devuelve el mensaje del autor |
| `file_over_the_limit_never_starts_a_process` | 20 MB + 1 byte: `TooBig { max_mb: 20 }`, sin proceso |
| `infinite_loop_ends_as_timeout` | Módulo `wat` en ciclo: `Timeout` antes de 7 s |
| `garbage_output_is_a_failure` | Respuesta truncada o gigante: `Failed` |
| `missing_file_is_unreadable` | Archivo borrado antes de abrir: `Unreadable` |
| `manual_launch_is_refused` | `naygo.exe --naygo-extension-view-v1` sin contención: código 2, sin ventana |
| `request_has_no_path` | El pedido serializado no contiene la carpeta del archivo |

- [ ] **Paso 5:** implementar `extension_view` y su despacho en `preview_isolated::dispatch`. El hijo
  comprueba `is_contained()` antes de cargar el módulo. El padre compara tamaño y tope con los datos del
  handle ya abierto, no con la ruta.
- [ ] **Paso 6: CI.** Agregar `targets: wasm32-unknown-unknown` al toolchain del gate y los pasos:
  compilar la extensión; formato, clippy y pruebas nativas del workspace `extensions/`; y tests y clippy
  del workspace principal con `--features naygo-ui-slint/extensions-dev`. Se conservan los actuales sin features, que son la versión
  pública. `scripts/test-all.ps1` hace lo mismo.
- [ ] **Paso 7:** `bash scripts/build-extensions.sh` y
  `cargo test -p naygo-ui-slint --features extensions-dev --test extension_view`. Esperado: pasa.
- [ ] **Paso 8:** commit `feat(extensiones): visor obj aislado de punta a punta`.

### Tarea 7: Vista previa

**Archivos:** modificar `crates/ui-slint/src/{preview,vm_builders,main,tick}.rs`,
`crates/ui-slint/src/workspace_ctrl/{mod,listing}.rs`, `crates/ui-gen/ui/{types,preview-panel}.slint`.
Probar: en `crates/ui-slint/src/preview_lifecycle_tests.rs` y `crates/ui-slint/tests/preview_controls.rs`.

**Usa:** `Store`, `Index::viewer_for`, `extension_view::{view, Outcome}`.

**Interfaces que entrega:**

```rust
impl PreviewState {
    pub fn set_extensions(&mut self, extensions: Option<Arc<ExtensionSet>>);  // cambia el conjunto y recarga si afecta al archivo
    pub fn take_extension_result(&mut self) -> Option<(String, bool)>;        // id y si resultó, para Index::record
    pub fn use_naygo_viewer(&mut self, now: Instant) -> bool;                 // solo para el archivo enfocado
}
pub struct ExtensionSet { pub store: Store, pub index: Index }
// PreviewVm: extension-label: string, can-use-naygo: bool
```

**Comportamiento:**

- `Index` se lee en el worker de arranque diferido. Sin extensiones queda en `None` y `start` sigue
  exactamente el camino actual.
- `start` consulta `viewer_for` antes de la rama de imágenes. El worker lee el paquete, verifica su hash,
  abre el archivo y llama a `view`. Usa las dos plazas actuales.
- Una escena se guarda en `mesh_scene` y se dibuja con `start_mesh_render`: girar, acercar y cambiar
  color no vuelven a ejecutar la extensión. `mesh_interactive` lo reconoce por el origen, no por el tipo.
- Pie del panel: «Extensión de ISGroth» o «Extensión externa · {autor}», siempre que el contenido o el
  aviso venga de una.
- Avisos con clave propia: archivo sobre el tope, se acabó el tiempo, falló, en pausa, desactivada,
  bloqueada, cambió en disco y no se pudo aislar. Los que son falla ofrecen «Reintentar» y, si Naygo abre
  ese tipo, «Usar el visor de Naygo».
- Cuentan como falla `Timeout` y `Failed`. No cuentan `Cancelled`, `TooBig`, `Unreadable`,
  `NotContained` ni un mensaje del autor. El log lleva `id`, versión y motivo, sin nombre ni contenido
  del archivo.

- [ ] **Paso 1: pruebas que fallan:** sin extensiones no se lanza `view`; una escena acepta giro sin
  segundo proceso; cambiar de archivo cancela y no entrega el resultado viejo; ocultar el panel termina
  el proceso; tres fallas seguidas pausan y el aviso cambia; cancelar no cuenta; un tipo desactivado en
  las reglas no llama a la extensión; «Usar el visor de Naygo» funciona y se olvida al cambiar de archivo;
  desinstalar mientras se ve deja un aviso; el texto del panel muestra el origen.
- [ ] **Paso 2:** implementar y ver pasar.
  `cargo test -p naygo-ui-slint --features extensions-dev preview`
- [ ] **Paso 3:** repetir sin features: `cargo test -p naygo-ui-slint preview`. Esperado: pasa.
- [ ] **Paso 4:** commit `feat(extensiones): visores de extensiones en la Vista previa`.

### Tarea 8: Configuración → Extensiones

**Archivos:** crear `crates/ui-slint/src/{extensions_io,callbacks_extensions}.rs` y
`crates/ui-gen/ui/{extensions-page,extension-card}.slint`; modificar `config-window.slint` (categoría
10), `types.slint`, `i18n.slint`, `i18n_keys.rs`, `callbacks_config.rs`, `main.rs` y los 10
`crates/core/src/i18n/*.json`. Probar: `crates/ui-slint/tests/extensions_page.rs`.

**Usa:** `package::read`, `Store`, `PreviewState::set_extensions`, `extension_process::remove_profile`.

**Interfaces que entrega:**

```rust
pub(crate) enum ExtensionJob { Load, Inspect(PathBuf), Install(Box<Inspected>), Uninstall(String),
    SetEnabled(String, bool), SetViewer(String, Option<String>), Record(String, bool) }
pub(crate) enum ExtensionOutcome { Changed(Index), Inspected(Box<Inspected>), Refused(Refusal), Error(String) }
pub(crate) struct Inspected { pub bytes: Vec<u8>, pub package: Package, pub plan: Plan }
pub(crate) struct ExtensionIo;   // un hilo, cola acotada y waker, como PackIo
```

```text
Extensiones                                             [Importar…]
┌──────────────────────────────────────────────────────────────────┐
│ Visor OBJ 1.0.0                                    ISGroth  [●]  │
│ Abre: .obj                                                       │
│ [Ver ficha]  [Tipos de archivo…]  [Desinstalar]                  │
├──────────────────────────────────────────────────────────────────┤
│ Visor DXF 0.3.0                    ⚠ Externa · J. Pérez     [●]  │
│ En pausa: falló 3 veces seguidas.  [Reactivar]                   │
└──────────────────────────────────────────────────────────────────┘
```

- [ ] **Paso 1: maqueta.** Armar la lista, la ficha de instalación, la de actualización con cambios y el
  estado vacío con datos ficticios, y capturarlas en tema claro y oscuro.
  **Parada:** Nicolás aprueba el aspecto antes de conectar nada.
- [ ] **Paso 2: pruebas que fallan:** el foco de la ficha parte en Cancelar y Escape cancela; una externa
  muestra la advertencia y una de ISGroth no; «Podrá» y «No podrá» salen del catálogo y no del
  manifiesto; la declaración va entre comillas con el autor; una actualización marca solo lo que cambió;
  una versión anterior pide una confirmación aparte; desinstalar pide confirmación; un doble clic en
  Instalar encola un solo trabajo; cada `PackageError` y `StoreError` tiene su texto; la página del autor
  es texto copiable, no un enlace; todo se alcanza con teclado; sin la feature, la categoría no existe ni
  sale en el buscador.
- [ ] **Paso 3:** implementar. `Install` escribe los mismos bytes que se inspeccionaron, sin releer el
  archivo. Al desinstalar la última extensión se llama a `remove_profile`; si falla, solo queda en el log.
- [ ] **Paso 4:** textos en los 10 idiomas y
  `for c in de en fr hi it ja ko pt zh; do python scripts/check_i18n_lang.py $c || exit 1; done`.
  Esperado: sin diferencias.
- [ ] **Paso 5:** `cargo test -p naygo-ui-slint --features extensions-dev --test extensions_page` y commit
  `feat(extensiones): Configuración → Extensiones`.

### Tarea 9: medir, documentar y entregar la versión interna

**Archivos:** modificar `docs/evidencia/VALIDACION-extensiones-etapa1.md`, `docs/ARQUITECTURA.md`,
`docs/BACKLOG.md`, `docs/ESTADO-ACTUAL.md`, `THIRD-PARTY-NOTICES.md`, `CLAUDE.md` (módulos nuevos),
`scripts/build-release.ps1` y `scripts/test-build-preflight.ps1`.

- [ ] **Paso 1: versión interna.** `build-release.ps1 -InternalExtensions` compila con `extensions-dev`,
  agrega `-interna` a los nombres y rechaza combinarse con la firma de código. Sin ese parámetro nada
  cambia. El preflight comprueba que `release.yml` no usa la feature.
- [ ] **Paso 2: tamaño.** Compilar `release` con y sin `extensions`. Esperado: diferencia de 2 MiB o menos.
- [ ] **Paso 3: arranque y navegación**, según `docs/BENCHMARKS.md`: sin la feature contra con ella y sin
  extensiones, alternando el orden. Esperado: ninguna diferencia fuera de la dispersión y ningún
  proceso nuevo.
- [ ] **Paso 4: visor.** `.obj` generados de 1, 5 y 20 MB, y al menos tres reales con licencia que permita
  usarlos o que entregue Nicolás. Medir la primera imagen y la memoria máxima. Metas: menos de 500 ms con
  1 MB y menos de 5 s con 20 MB.
- [ ] **Paso 5: equipo lento.** Repetir en la VM o el equipo que indique Nicolás, y en Windows 11 si hay
  uno. Con eso se le propone el tope definitivo.
- [ ] **Paso 6: volver atrás.** Con la extensión instalada, abrir la misma carpeta con la 0.5.9.
  Esperado: conserva configuración y paneles e ignora `extensions`.
- [ ] **Paso 7:** actualizar documentos y licencias, y correr el gate completo con y sin features.
- [ ] **Paso 8:** generar portable e instalador internos en `dist/` y entregárselos a Nicolás con esta lista:
  instalar el visor, abrir y girar un `.obj`, desactivar, desinstalar, e importar un paquete alterado.
- [ ] **Paso 9:** commit `docs(extensiones): validación de la etapa 1`. Pedir su visto bueno para push y PR.

## Cobertura del spec

| Sección | Tareas |
|---|---|
| 4. Visor, piezas y quién abre cada tipo | 4, 5, 7 (tabla, lista y gráfico: etapa 2) |
| 5. Permisos | 3, 5, 8 (`network-connections`: etapa 2) |
| 6. Dónde corre y límites | 1, 2, 5, 6, 7 (paneles: etapa 2) |
| 7. Paquete y firma | 3 |
| 8. Instalar, actualizar, quitar y compatibilidad | 4, 8, 9 (paneles en `workspace.json`: etapa 2) |
| 9. Fallas | 4, 7, 8 |
| 10. Criterios de aceptación | 1 a 9 |

## Lo que necesita a Nicolás

1. Un USB en exFAT o FAT32 (tarea 2).
2. Aprobar el aspecto de las pantallas (tarea 8, paso 1).
3. Un equipo lento o una VM, y si puede, algunos `.obj` reales (tarea 9).
4. Generar las dos claves de ISGroth con `naygo-ext keygen` en su equipo. No bloquea esta etapa: se
   necesita antes de publicar, en la etapa 3. La clave privada no pasa por Claude ni por el repositorio.
