// Naygo — averiguar y mostrar qué programa tiene los archivos de una operación que falló.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// La falla se muestra de inmediato. Si pudo ser por otro programa, un worker por operación pregunta
// cuál y `pump_file_users` agrega la respuesta cuando llega. Vive aparte del resumen: no toca el
// registro para retomar ni «Reintentar».

use super::*;
use naygo_core::i18n::fill_placeholders;
use naygo_core::ops::in_use::{self, FileUser, LockKind, UserQueries};

/// Cuántos programas se nombran; el resto se cuenta («y 2 más»).
const MAX_NAMES: usize = 3;

/// Respuesta de una consulta.
struct Answer {
    /// Ítem del resumen al que corresponde; `None` si se preguntó por todos juntos.
    item: Option<usize>,
    users: Vec<FileUser>,
}

/// Cancela la consulta en curso cuando la op se olvida.
#[derive(Default)]
struct CancelOnDrop(CancellationToken);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

/// Lo averiguado de una operación.
#[derive(Default)]
struct Lookup {
    /// `None` cuando el worker terminó.
    rx: Option<Receiver<Answer>>,
    _cancel: CancelOnDrop,
    by_item: HashMap<usize, Vec<FileUser>>,
    /// Los de todos los ítems, sin repetir.
    all: Vec<FileUser>,
}

#[derive(Default)]
pub(super) struct FileUsers {
    by_op: HashMap<u64, Lookup>,
    /// Ops con nombres nuevos, para actualizar «Elementos de la operación» si está abierto.
    updated: Vec<u64>,
}

impl FileUsers {
    /// Lanza la consulta de una op recién terminada, si alguna falla pudo ser por otro programa.
    pub(super) fn look_up(&mut self, op_id: u64, summary: &OpSummary, kind: &OpKind) {
        let Some(queries) = in_use::user_queries(summary, kind) else {
            return;
        };
        let token = CancellationToken::new();
        let worker_token = token.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("naygo-file-users".into())
            .spawn(move || {
                let queries = match queries {
                    UserQueries::PerItem(items) => items
                        .into_iter()
                        .map(|(item, targets)| (Some(item), targets))
                        .collect(),
                    UserQueries::Together(targets) => vec![(None, targets)],
                };
                for (item, targets) in queries {
                    let users = naygo_platform::file_users::users_of(&targets, &worker_token);
                    if worker_token.is_cancelled() || tx.send(Answer { item, users }).is_err() {
                        return;
                    }
                }
            });
        // Sin hilo no hay nombre: el mensaje queda como está.
        if spawned.is_ok() {
            self.by_op.insert(
                op_id,
                Lookup {
                    rx: Some(rx),
                    _cancel: CancelOnDrop(token),
                    ..Default::default()
                },
            );
        }
    }

    /// Recibe lo que haya llegado. Devuelve `true` si queda alguna consulta en curso.
    fn drain(&mut self) -> bool {
        let mut pending = false;
        for (op_id, lookup) in &mut self.by_op {
            let Some(rx) = &lookup.rx else { continue };
            loop {
                match rx.try_recv() {
                    Ok(answer) if answer.users.is_empty() => {}
                    Ok(answer) => {
                        for user in &answer.users {
                            if !lookup.all.contains(user) {
                                lookup.all.push(user.clone());
                            }
                        }
                        if let Some(item) = answer.item {
                            lookup.by_item.insert(item, answer.users);
                        }
                        self.updated.push(*op_id);
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        pending = true;
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        lookup.rx = None;
                        break;
                    }
                }
            }
        }
        pending
    }

    /// Programas que tienen algún archivo de la op.
    pub(super) fn of_op(&self, op_id: u64) -> &[FileUser] {
        self.by_op.get(&op_id).map_or(&[], |lookup| &lookup.all)
    }

    /// Programas que tienen el archivo del ítem `index` del resumen.
    pub(super) fn of_item(&self, op_id: u64, index: usize) -> &[FileUser] {
        self.by_op
            .get(&op_id)
            .and_then(|lookup| lookup.by_item.get(&index))
            .map_or(&[], Vec::as_slice)
    }
}

impl OpsCtrl {
    /// Recibe los nombres que llegaron y olvida (cancelando) las consultas de ops que ya no están.
    /// Devuelve `true` si queda alguna en curso.
    pub(super) fn pump_file_users(&mut self) -> bool {
        let ops = &self.active_ops;
        self.file_users
            .by_op
            .retain(|id, _| ops.iter().any(|op| op.id == *id));
        self.file_users.drain()
    }

    /// Pruebas: como si hubiera llegado la respuesta de un ítem.
    #[cfg(test)]
    pub(crate) fn answer_file_users(&mut self, op_id: u64, item: usize, users: Vec<FileUser>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let item = Some(item);
        tx.send(Answer { item, users }).unwrap();
        self.file_users.by_op.entry(op_id).or_default().rx = Some(rx);
        self.pump_file_users();
    }

    /// Ops cuyos programas se supieron desde la última llamada.
    pub fn take_file_users_updated(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.file_users.updated)
    }
}

/// Textos traducidos que nombran a los programas.
#[derive(Clone, Debug)]
pub(crate) struct InUseTexts {
    /// Con `{names}`: la fila del historial.
    note: String,
    /// Con `{names}`: el archivo está en uso; pide cerrar el programa y repetir.
    close: String,
    close_many: String,
    /// Con `{names}`: lo tiene abierto, pero la causa puede ser un permiso.
    open_by: String,
    open_by_many: String,
    /// Con `{name}`.
    service: String,
    /// Con `{names}` y `{n}`.
    more: String,
}

impl InUseTexts {
    pub(crate) fn from_i18n(i18n: &naygo_core::i18n::I18n) -> Self {
        let t = |key: &str| i18n.t(key).to_string();
        Self {
            note: t("ops.in_use.note"),
            close: t("ops.in_use.close"),
            close_many: t("ops.in_use.close_many"),
            open_by: t("ops.in_use.open_by"),
            open_by_many: t("ops.in_use.open_by_many"),
            service: t("ops.in_use.service"),
            more: t("ops.in_use.more"),
        }
    }

    fn names(&self, users: &[FileUser]) -> String {
        let shown: Vec<String> = users
            .iter()
            .take(MAX_NAMES)
            .map(|user| {
                if user.service {
                    fill_placeholders(&self.service, &[("name", &user.name)])
                } else {
                    user.name.clone()
                }
            })
            .collect();
        let names = shown.join(", ");
        match users.len().saturating_sub(MAX_NAMES) {
            0 => names,
            rest => fill_placeholders(&self.more, &[("names", &names), ("n", &rest.to_string())]),
        }
    }

    /// «En uso por …» para la fila del historial; vacío si no se sabe de nadie.
    pub(crate) fn note(&self, users: &[FileUser]) -> String {
        if users.is_empty() {
            return String::new();
        }
        fill_placeholders(&self.note, &[("names", &self.names(users))])
    }

    /// Motivo de un ítem fallido con los programas que lo tienen. `shown` es el motivo ya
    /// traducido y `detail` el original.
    pub(crate) fn explain(&self, shown: String, detail: &str, users: &[FileUser]) -> String {
        let Some(failure) = in_use::lock_failure(detail).filter(|_| !users.is_empty()) else {
            return shown;
        };
        let (close, open_by) = if users.len() == 1 {
            (&self.close, &self.open_by)
        } else {
            (&self.close_many, &self.open_by_many)
        };
        let names = self.names(users);
        // Si Windows dijo que está en uso, el nombre reemplaza su texto genérico y se conserva lo
        // que lo rodea. Con acceso denegado se deja: la causa puede ser un permiso.
        if failure.kind == LockKind::InUse && shown.contains(failure.reason) {
            return shown.replacen(
                failure.reason,
                &fill_placeholders(close, &[("names", &names)]),
                1,
            );
        }
        format!(
            "{shown} · {}",
            fill_placeholders(open_by, &[("names", &names)])
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naygo_core::i18n::{I18n, LangId};

    fn texts() -> InUseTexts {
        InUseTexts::from_i18n(&I18n::embedded(&LangId::new("es")))
    }

    fn program(name: &str) -> FileUser {
        FileUser {
            name: name.into(),
            service: false,
        }
    }

    #[test]
    fn nombra_hasta_tres_y_cuenta_el_resto() {
        let texts = texts();
        assert_eq!(texts.note(&[]), "");
        assert_eq!(texts.note(&[program("Word")]), "En uso por Word");
        let service = FileUser {
            name: "Apache2.4".into(),
            service: true,
        };
        assert_eq!(
            texts.note(&[program("Word"), service]),
            "En uso por Word, Apache2.4 (servicio)"
        );
        let many: Vec<FileUser> = ["A", "B", "C", "D", "E"].map(program).to_vec();
        assert_eq!(texts.note(&many), "En uso por A, B, C y 2 más");
        // Un nombre con llaves sale tal cual.
        assert_eq!(texts.note(&[program("{names}")]), "En uso por {names}");
    }

    #[cfg(windows)]
    #[test]
    fn el_nombre_reemplaza_el_error_y_conserva_lo_demas() {
        let texts = texts();
        let word = [program("Word")];
        let explain = |shown: &str, detail: &str, users: &[FileUser]| {
            texts.explain(shown.to_string(), detail, users)
        };
        let error = |code| std::io::Error::from_raw_os_error(code).to_string();
        let in_use = error(32);
        assert_eq!(
            explain(&in_use, &in_use, &word),
            "En uso por Word. Ciérralo y vuelve a intentarlo."
        );
        assert_eq!(
            explain(&in_use, &in_use, &[program("Word"), program("Excel")]),
            "En uso por Word, Excel. Ciérralos y vuelve a intentarlo."
        );
        let coded = naygo_core::ops::publish_failed_failure(&in_use);
        assert_eq!(
            explain(&format!("No se guardó: {in_use}"), &coded, &word),
            "No se guardó: En uso por Word. Ciérralo y vuelve a intentarlo."
        );
        // Acceso denegado puede ser un permiso: se conserva lo que dijo Windows.
        let denied = error(5);
        assert_eq!(
            explain(&denied, &denied, &word),
            format!("{denied} · Lo tiene abierto Word")
        );
        // Sin nombres, o por otro error, el mensaje queda como estaba.
        assert_eq!(explain(&in_use, &in_use, &[]), in_use);
        assert_eq!(explain(&error(2), &error(2), &word), error(2));
    }

    #[cfg(windows)]
    mod con_un_proceso_real {
        use super::*;
        use std::io::{BufRead, BufReader};
        use std::os::windows::process::CommandExt;
        use std::process::{Child, Command, Stdio};

        /// PowerShell con el archivo abierto en exclusiva; se cierra al salir de la prueba.
        struct Holder(Child);

        impl Holder {
            fn of(path: &Path) -> Self {
                let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
                let mut child =
                    Command::new(system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
                        .args([
                            "-NoProfile",
                            "-NonInteractive",
                            "-Command",
                            "$f = [IO.File]::Open($env:NAYGO_TEST_HELD, 'Open', 'ReadWrite', \
                             'None'); [Console]::Out.WriteLine('listo'); \
                             Start-Sleep -Seconds 120",
                        ])
                        .env("NAYGO_TEST_HELD", path)
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                        .spawn()
                        .unwrap();
                let stdout = child.stdout.take().unwrap();
                let holder = Self(child);
                let mut line = String::new();
                BufReader::new(stdout).read_line(&mut line).unwrap();
                assert_eq!(line.trim(), "listo");
                holder
            }
        }

        impl Drop for Holder {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        fn run(c: &mut OpsCtrl, request: OpRequest) -> u64 {
            c.start_op(request, "prueba".into(), false);
            let started = std::time::Instant::now();
            while !c.pump_ops() {
                assert!(started.elapsed().as_secs() < 60, "la operación no terminó");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            c.active_ops.last().unwrap().id
        }

        fn note_of(c: &OpsCtrl, id: u64) -> String {
            let texts = OpStatusTexts::from_i18n(&I18n::embedded(&LangId::new("es")));
            c.op_rows(Default::default(), &texts)
                .into_iter()
                .find(|row| row.index == id as i32)
                .unwrap()
                .in_use_note
        }

        #[test]
        fn borrar_papelera_mover_y_copiar_encima_dicen_quien_lo_tiene() {
            let tmp = tempfile::tempdir().unwrap();
            let folder = tmp.path().join("proyecto");
            let dest = tmp.path().join("destino");
            std::fs::create_dir(&folder).unwrap();
            std::fs::create_dir(&dest).unwrap();
            let held = folder.join("informe.docx");
            std::fs::write(&held, b"en uso").unwrap();
            let fresh = dest.join("informe.docx");
            std::fs::write(&fresh, b"nuevo").unwrap();
            let _holder = Holder::of(&held);

            let mut overwrite = naygo_core::ops::transfer(false, vec![fresh], folder.clone());
            overwrite.conflict = ConflictPolicy::Overwrite;
            let requests = [
                ("borrar", naygo_core::ops::delete(vec![held.clone()], false)),
                (
                    "papelera",
                    naygo_core::ops::delete(vec![held.clone()], true),
                ),
                (
                    "mover la carpeta",
                    naygo_core::ops::transfer(true, vec![folder], dest),
                ),
                ("copiar encima", overwrite),
            ];
            for (what, request) in requests {
                let mut c = OpsCtrl::new(tmp.path().to_path_buf());
                let id = run(&mut c, request);
                // Según la versión de Windows, el nombre sigue con « 5.1».
                let note = note_of(&c, id);
                assert!(
                    note.starts_with("En uso por Windows PowerShell"),
                    "{what}: {note:?} {:?}",
                    c.active_ops.last().unwrap().summary
                );
                assert_eq!(c.take_file_users_updated().first(), Some(&id), "{what}");
                assert!(
                    c.op_file_list(id).iter().any(|row| row
                        .users
                        .first()
                        .is_some_and(|user| user.name.starts_with("Windows PowerShell"))),
                    "{what}"
                );
            }
            assert_eq!(std::fs::metadata(&held).unwrap().len(), 6);
        }

        #[test]
        fn sin_nadie_que_nombrar_la_falla_queda_como_antes() {
            let tmp = tempfile::tempdir().unwrap();
            let read_only_target = tmp.path().join("no-existe.txt");
            let mut c = OpsCtrl::new(tmp.path().to_path_buf());
            let summary = OpSummary {
                items: vec![OpItem::new(
                    read_only_target.clone(),
                    OpOutcome::Failed(std::io::Error::from_raw_os_error(5).to_string()),
                    Some(read_only_target),
                )],
                ..Default::default()
            };
            let mut op = crate::ops_ctrl::test_active_op(7);
            op.rx = None;
            op.summary = Some(summary.clone());
            c.active_ops.push(op);
            c.file_users
                .look_up(7, &summary, &OpKind::Delete { to_trash: false });
            while c.pump_file_users() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(note_of(&c, 7), "");
            assert!(c.op_file_list(7)[0].users.is_empty());
            assert!(c.take_file_users_updated().is_empty());
        }
    }

    #[test]
    fn una_op_que_sale_del_historial_cancela_su_consulta() {
        let mut c = OpsCtrl::new(std::env::temp_dir());
        let (_tx, rx) = std::sync::mpsc::channel();
        let token = CancellationToken::new();
        c.active_ops.push(crate::ops_ctrl::test_active_op(7));
        c.file_users.by_op.insert(
            7,
            Lookup {
                rx: Some(rx),
                _cancel: CancelOnDrop(token.clone()),
                ..Default::default()
            },
        );
        assert!(c.pump_file_users(), "la consulta sigue en curso");
        assert!(!token.is_cancelled());
        c.active_ops.clear();
        assert!(!c.pump_file_users());
        assert!(token.is_cancelled());
    }
}
