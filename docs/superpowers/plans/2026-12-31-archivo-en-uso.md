# ¿Quién usa este archivo? — plan de implementación

> **Para quien lo ejecute:** se usa superpowers:executing-plans, tarea por tarea, con pruebas primero.

**Meta:** cuando una operación falla porque otro programa tiene el archivo, Naygo dice cuál es.

**Arquitectura:** `core` reconoce la falla y decide qué rutas consultar (puro). `platform` pregunta a
Restart Manager con un token. `ui-slint` lanza un worker por operación fallida, lee el resultado en
el tick y lo agrega a los textos.

**Tecnología:** Rust, `windows` 0.62 (`Win32_System_RestartManager`), Slint.

**Diseño:** `docs/superpowers/specs/2026-12-30-archivo-en-uso-design.md` (aprobado el 2026-12-31).

## Restricciones

- Solo informar: nunca cerrar programas (`RmShutdown` no se usa).
- La consulta corre en un worker, nunca en el hilo de UI, y se puede cancelar.
- Todo lo de Windows va en `crates/platform`. Textos por clave en los 10 idiomas.
- No se consulta en rutas de red. Si no se sabe quién es, el mensaje queda como hoy.
- Hasta 10 fallas, una consulta por archivo; con más, una sola. Tope de 1000 archivos por consulta.
- Se nombran hasta 3 programas y «y N más»; los servicios llevan «(servicio)».

## Casos que podrían morder

- El detalle dice algo más que el error de Windows («copiado pero no se borró el origen: …»): solo
  se reemplaza el error, el resto se conserva. (Tareas 1 y 3)
- El propio Naygo tiene abierto el archivo (vista previa): no se nombra. (Tarea 2)
- La carpeta tiene un enlace a otra parte o a la red: no se recorre. (Tarea 2)
- El nombre llega con «Elementos de la operación» abierto: la lista se actualiza sin perder la
  posición. (Tarea 3)
- La operación sale del historial con la consulta en curso: se cancela. (Tarea 3)

---

### Tarea 1: reconocer la falla (`core`)

**Archivos:** crear `crates/core/src/ops/in_use.rs`; modificar `ops/mod.rs`, `platform/src/trash.rs`
(usa la constante `TRASH_DELETE_FAILED` para armar su texto).

**Entrega:**
- `enum LockKind { InUse, Denied }` (32/33 y 5) y `struct LockFailure<'a> { kind, reason: &'a str }`;
  `reason` es la parte del detalle que solo repite el error del sistema.
- `fn lock_failure(detail: &str) -> Option<LockFailure<'_>>`
- `struct UserTarget { path: PathBuf, contents: bool }`
- `enum UserQueries { PerItem(Vec<(usize, Vec<UserTarget>)>), Together(Vec<UserTarget>) }` y
  `fn user_queries(summary: &OpSummary, kind: &OpKind) -> Option<UserQueries>`
- `struct FileUser { name: String, service: bool }`

- [ ] Pruebas: códigos 5/32/33 e HRESULT `0x80270027`, `0x80270028`, `0x80270021`, `0x80070020`; otros
  códigos dan `None`; con prefijo o código `naygo:` separa solo el error; carpeta ilegible no consulta;
  10 fallas por separado y 11 juntas; copiar no recorre carpetas; mover y borrar sí.
- [ ] Verlas fallar, implementar, verlas pasar, commit.

### Tarea 2: consultar a Windows (`platform`)

**Archivos:** crear `crates/platform/src/file_users.rs` y `crates/platform/tests/file_users.rs`;
modificar `Cargo.toml` y `lib.rs`.

**Entrega:** `fn users_of(targets: &[UserTarget], token: &CancellationToken) -> Vec<FileUser>`, vacío
si no se sabe. Une los procesos del mismo programa.

- [ ] Pruebas con un proceso aparte: archivo abierto, `.exe` corriendo, archivo dentro de una carpeta;
  archivo libre, ruta UNC y token cancelado dan vacío; el propio proceso no se nombra.
- [ ] Verlas fallar, implementar, verlas pasar, commit.

### Tarea 3: mostrarlo (`ui-slint`)

**Archivos:** crear `crates/ui-slint/src/ops_ctrl/file_users.rs`; modificar `ops_ctrl/mod.rs`,
`vm_builders.rs`, `callbacks_ops.rs`, `tick.rs`, `ui-gen/ui/types.slint`, `ui-gen/ui/ops-panel.slint` y
los 10 idiomas.

**Claves:** `ops.in_use.note`, `ops.in_use.close`, `ops.in_use.open_by`, `ops.in_use.service`,
`ops.in_use.more`.

- [ ] Pruebas: operación real contra un archivo tomado por otro proceso (borrar, Papelera, mover); el
  nombre llega a la fila y al detalle; sin respuesta nada cambia; podar la operación cancela.
- [ ] Verlas fallar, implementar, verlas pasar, commit.

### Tarea 4: cierre

- [ ] Suite completa, clippy (también con `extensions-dev`), `fmt`, prueba en vivo.
- [ ] CHANGELOG en «Sin publicar», `graphify update .`, PR sin fusionar y portable de prueba.
