// Naygo — lo que muestra Configuración → Extensiones: lista, fichas, tipos de archivo y avisos.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Funciones puras: reciben lo instalado o lo inspeccionado y un traductor, y entregan lo que se dibuja.
//! Los textos del autor pasan siempre por `foreign`.

use crate::{
    ExtensionAbilityVm, ExtensionDialogVm, ExtensionFactVm, ExtensionRowVm, ExtensionSheetVm,
    ExtensionTypeVm,
};
use naygo_core::{
    extensions::{
        manifest::{Manifest, Permission},
        package::{Package, PackageError},
        signature::{self, Origin},
        store::{Change, Differences, Index, Installed, Plan, StoreError},
        text::{fit_panel, visible_key},
    },
    i18n::fill_placeholders,
    preview::PreviewRule,
};
use slint::{ModelRc, SharedString, VecModel};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::ErrorKind,
};

/// Los tipos que nombra una tarjeta de la lista; la ficha los nombra todos.
const TYPES_IN_ROW: usize = 12;

/// Lo que miden juntos un nombre y su origen para caber en la misma fila.
const ROW_COLUMNS: usize = 48;

/// Las otras extensiones que nombra la nota de un tipo.
const NAMES_IN_NOTE: usize = 3;

/// Lo que ninguna extensión puede hacer, sea cual sea su manifiesto.
const NEVER: [&str; 3] = ["other_files", "internet", "change"];

pub(crate) struct Texts<'a>(pub &'a dyn Fn(&str) -> String);

/// Lo que no se pudo hacer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Load,
    Install,
    Uninstall,
    Change,
}

#[derive(Debug)]
pub(crate) enum Refusal {
    Package(PackageError),
    Store(StoreError),
    /// No se pudo leer el archivo que eligió la persona.
    Unreadable,
    /// La cola está llena, o el hilo no partió o se cayó.
    Busy,
}

/// Valores de `ExtensionDialogVm.kind`.
pub(crate) mod kind {
    pub const WAIT: i32 = 1;
    pub const SHEET: i32 = 2;
    pub const MESSAGE: i32 = 3;
    pub const TYPES: i32 = 4;
}

impl Texts<'_> {
    fn t(&self, key: &str) -> String {
        (self.0)(&format!("extensions.{key}"))
    }

    fn fill(&self, key: &str, values: &[(&str, &str)]) -> String {
        fill_placeholders(&self.t(key), values)
    }

    /// Un texto del autor delimitado, para insertarlo en una frase de Naygo.
    fn quoted(&self, text: &str) -> String {
        self.fill("quote", &[("text", &foreign(text))])
    }

    fn can(&self, permission: Permission) -> String {
        self.t(match permission {
            Permission::SelectedFile => "can.selected_file",
            Permission::NetworkConnections => "can.network_connections",
        })
    }

    /// Por qué se rechazó, para la persona. El detalle técnico va al log.
    pub(crate) fn refusal(&self, refusal: &Refusal) -> String {
        let named = |key: &str, name: &str| self.fill(key, &[("name", &foreign(name))]);
        match refusal {
            Refusal::Unreadable => self.t("err.unreadable"),
            Refusal::Busy => self.t("err.busy"),
            Refusal::Package(error) => match error {
                PackageError::NotAPackage => self.t("err.not_a_package"),
                PackageError::TooBig => self.t("err.too_big"),
                PackageError::BadPath(name) => named("err.bad_path", name),
                PackageError::UnexpectedFile(name) => named("err.unexpected_file", name),
                PackageError::MissingFile(name) => named("err.missing_file", name),
                PackageError::BadManifest(name) => named("err.bad_manifest", name),
                PackageError::NewerSchema | PackageError::NewerApi => self.t("err.newer_naygo"),
                PackageError::UnknownPermission(name) => named("err.unknown_permission", name),
                PackageError::Unsupported(name) => named("err.unsupported", name),
                PackageError::Unsigned => self.t("err.unsigned"),
                PackageError::BadSignature => self.t("err.bad_signature"),
            },
            Refusal::Store(error) => match error {
                StoreError::KeyChanged => self.t("err.key_changed"),
                StoreError::Blocked => self.t("blocked"),
                StoreError::Stale => self.t("again"),
                StoreError::Io(error) => self.t(match error.kind() {
                    ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => "err.denied",
                    ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "err.full",
                    ErrorKind::Unsupported => "err.newer_index",
                    _ => "err.io",
                }),
            },
        }
    }

    pub(crate) fn refusal_title(&self, action: Action) -> String {
        self.t(match action {
            Action::Load => "fail.load",
            Action::Install => "fail.install",
            Action::Uninstall => "fail.uninstall",
            Action::Change => "fail.change",
        })
    }

    pub(crate) fn refusal_dialog(&self, action: Action, refusal: &Refusal) -> ExtensionDialogVm {
        ExtensionDialogVm {
            kind: kind::MESSAGE,
            title: self.refusal_title(action).into(),
            body: self.refusal(refusal).into(),
            ..Default::default()
        }
    }

    pub(crate) fn wait_dialog(&self, reading: bool) -> ExtensionDialogVm {
        ExtensionDialogVm {
            kind: kind::WAIT,
            title: self.t(if reading { "reading" } else { "saving" }).into(),
            cancels: reading,
            ..Default::default()
        }
    }

    pub(crate) fn types_dialog(&self) -> ExtensionDialogVm {
        ExtensionDialogVm {
            kind: kind::TYPES,
            title: self.t("types.title").into(),
            hint: self.t("types.help").into(),
            ..Default::default()
        }
    }

    pub(crate) fn uninstall_dialog(
        &self,
        index: &Index,
        installed: &Installed,
        naygo_opens: &dyn Fn(&str) -> bool,
    ) -> ExtensionDialogVm {
        let manifest = &installed.manifest;
        let lost = index.types_lost_without(&manifest.id, naygo_opens);
        let mut body = self.t("uninstall.keeps");
        if !lost.is_empty() {
            let types = join(lost.into_iter().map(dotted));
            let loses = self.fill("uninstall.loses", &[("types", &types)]);
            body = format!("{loses} {body}");
        }
        let on = is_on(installed);
        ExtensionDialogVm {
            kind: kind::MESSAGE,
            title: self
                .fill("uninstall.title", &[("name", &foreign(&manifest.name))])
                .into(),
            body: body.into(),
            hint: if on {
                self.t("uninstall.hint")
            } else {
                String::new()
            }
            .into(),
            confirm: self.t("uninstall").into(),
            danger: true,
            cancels: true,
            ..Default::default()
        }
    }

    /// La pregunta antes de borrar los paquetes que ya no figuran en el índice.
    pub(crate) fn forget_dialog(&self) -> ExtensionDialogVm {
        ExtensionDialogVm {
            kind: kind::MESSAGE,
            title: self.t("forget.title").into(),
            body: self.t("forget.body").into(),
            confirm: self.t("damaged_forget").into(),
            danger: true,
            cancels: true,
            ..Default::default()
        }
    }

    /// La segunda pregunta antes de volver a una versión anterior.
    pub(crate) fn downgrade_dialog(&self, package: &Package, plan: &Plan) -> ExtensionDialogVm {
        let values = Values::new(&package.manifest, plan.change);
        let fill = |key| self.fill(key, &values.list()).into();
        ExtensionDialogVm {
            kind: kind::MESSAGE,
            title: fill("downgrade.ask_title"),
            body: fill("downgrade.ask_body"),
            confirm: fill("downgrade.confirm"),
            danger: true,
            cancels: true,
            ..Default::default()
        }
    }

    /// La ficha de un paquete por instalar. `previous` es lo que está instalado.
    pub(crate) fn install_dialog(
        &self,
        package: &Package,
        plan: &Plan,
        previous: Option<&Manifest>,
        again: bool,
    ) -> (ExtensionDialogVm, ExtensionSheetVm) {
        let manifest = &package.manifest;
        let values = Values::new(manifest, plan.change);
        let fill = |key: &str| self.fill(key, &values.list());
        let mut sheet = self.sheet(manifest, plan.origin, previous.map(|old| (old, plan)));
        if plan.change == Change::New && plan.origin == Origin::External {
            sheet.external = self.t("external_first").into();
        }
        let base = match plan.change {
            Change::New => "install",
            Change::Update { .. } => "update",
            Change::Downgrade { .. } => "downgrade",
            Change::SameVersion => "replace",
            Change::Identical => "reinstall",
        };
        let mut body = Vec::new();
        if !matches!(plan.change, Change::New | Change::Update { .. }) {
            body.push(fill(&format!("{base}.note")));
        }
        if let Some(old) = previous {
            let new = |one: &Permission| !old.permissions.contains(one);
            if manifest.permissions.iter().any(new) {
                body.push(self.t("update.new_permission"));
            }
            if sheet.has_marks {
                body.push(self.t("update.review"));
            }
        }
        if matches!(
            plan.change,
            Change::Update { .. } | Change::Downgrade { .. }
        ) {
            body.push(fill("update.keeps"));
        }
        let dialog = ExtensionDialogVm {
            kind: kind::SHEET,
            title: fill(&format!("{base}.title")).into(),
            alert: if again {
                self.t("again")
            } else {
                String::new()
            }
            .into(),
            body: body.join(" ").into(),
            confirm: self.t(&format!("{base}.button")).into(),
            cancels: true,
            ..Default::default()
        };
        (dialog, sheet)
    }

    /// La ficha de una extensión instalada: solo para leer.
    pub(crate) fn installed_dialog(
        &self,
        installed: &Installed,
    ) -> (ExtensionDialogVm, ExtensionSheetVm) {
        let manifest = &installed.manifest;
        let values = Values::new(manifest, Change::Identical);
        let dialog = ExtensionDialogVm {
            kind: kind::SHEET,
            title: self.fill("sheet.title", &values.list()).into(),
            ..Default::default()
        };
        (dialog, self.sheet(manifest, installed.origin(), None))
    }

    /// Con `old` marca lo que cambió respecto de lo que la persona ya había aceptado.
    fn sheet(
        &self,
        manifest: &Manifest,
        origin: Origin,
        old: Option<(&Manifest, &Plan)>,
    ) -> ExtensionSheetVm {
        let changed = old.map_or(Differences::default(), |(_, plan)| plan.differences);
        let mark = |on: bool| -> SharedString {
            if on { self.t("changed") } else { String::new() }.into()
        };
        let before = |on: bool, value: &dyn Fn(&Manifest) -> String| -> SharedString {
            match old {
                Some((old, _)) if on => {
                    let value = value(old);
                    let value = if value.is_empty() {
                        "—".into()
                    } else {
                        value
                    };
                    self.fill("before", &[("value", &value)]).into()
                }
                _ => SharedString::new(),
            }
        };
        let fact = |key: &str, on: bool, value: &dyn Fn(&Manifest) -> String| ExtensionFactVm {
            label: self.t(key).into(),
            value: value(manifest).into(),
            mark: mark(on),
            before: before(on, value),
        };
        let differs = |value: &dyn Fn(&Manifest) -> String| {
            old.is_some_and(|(old, _)| value(old) != value(manifest))
        };
        let name = |one: &Manifest| foreign(&one.name);
        let author = |one: &Manifest| foreign(&one.author.name);
        let page = |one: &Manifest| paragraph(&one.author.url);
        let license = |one: &Manifest| foreign(&one.license);
        let opens = |one: &Manifest| join(types_of(one));

        let page_changed = changed.author && differs(&page);
        let opens_changed = differs(&opens);
        let mut facts = Vec::new();
        if differs(&name) {
            facts.push(fact("label.name", true, &name));
        }
        facts.push(fact(
            "label.author",
            changed.author && differs(&author),
            &author,
        ));
        let details = vec![
            fact("label.license", changed.license, &license),
            fact("label.opens", opens_changed, &opens),
        ];
        let known = |one: &Permission| {
            !changed.permissions || old.is_none_or(|(old, _)| old.permissions.contains(one))
        };
        let mut permissions: Vec<Permission> = Vec::new();
        for one in &manifest.permissions {
            if !permissions.contains(one) {
                permissions.push(*one);
            }
        }
        let can: Vec<_> = permissions
            .iter()
            .map(|one| ExtensionAbilityVm {
                label: self.can(*one).into(),
                mark: if known(one) {
                    String::new()
                } else {
                    self.t("new")
                }
                .into(),
            })
            .collect();
        let quote = |one: &Manifest| self.quoted(&one.privacy.statement);
        let counted = old.map(|(old, _)| old.privacy.collects_statistics);
        let (statistics, statistics_mark) = match (counted, manifest.privacy.collects_statistics) {
            (Some(false), true) => (self.t("statistics"), self.t("new")),
            (_, true) => (self.t("statistics"), String::new()),
            (Some(true), false) => (self.t("statistics_dropped"), self.t("changed")),
            (_, false) => Default::default(),
        };
        let statement_changed =
            old.is_some_and(|(old, _)| old.privacy.statement != manifest.privacy.statement);
        let page_fact = fact("label.page", page_changed, &page);
        let has_marks = changed.author
            || changed.license
            || changed.privacy
            || opens_changed
            || facts.iter().chain(&details).any(|one| !one.mark.is_empty())
            || can.iter().any(|one| !one.mark.is_empty());
        ExtensionSheetVm {
            external: match origin {
                Origin::Isgroth => String::new(),
                Origin::External => self.t("external_update"),
            }
            .into(),
            facts: model(facts),
            page: page_fact,
            details: model(details),
            can: model(can),
            cannot: model(
                NEVER
                    .iter()
                    .map(|one| self.t(&format!("cannot.{one}")).into())
                    .collect(),
            ),
            quote: quote(manifest).into(),
            quote_mark: mark(statement_changed),
            quote_before: before(statement_changed && differs(&quote), &quote),
            declared: self
                .fill(
                    "declared",
                    &[("author", &self.quoted(&manifest.author.name))],
                )
                .into(),
            statistics: statistics.into(),
            statistics_mark: statistics_mark.into(),
            has_marks,
        }
    }

    pub(crate) fn rows(&self, index: &Index) -> Vec<ExtensionRowVm> {
        index.extensions.iter().map(|one| self.row(one)).collect()
    }

    fn row(&self, installed: &Installed) -> ExtensionRowVm {
        let manifest = &installed.manifest;
        let external = installed.origin() == Origin::External;
        let blocked = is_blocked(installed);
        let paused = installed.paused && !blocked;
        let types = types_of(manifest);
        let more = if types.len() > TYPES_IN_ROW {
            ", …"
        } else {
            ""
        };
        let types = join(types.into_iter().take(TYPES_IN_ROW)) + more;
        let name = foreign(&manifest.name);
        let origin = if external {
            let author = self.quoted(&manifest.author.name);
            self.fill("external_author", &[("author", &author)])
        } else {
            "ISGroth".into()
        };
        ExtensionRowVm {
            id: manifest.id.as_str().into(),
            long: columns(&name) + columns(&origin) > ROW_COLUMNS,
            name: name.into(),
            version: manifest.version.to_string().into(),
            origin: origin.into(),
            external,
            opens: self.fill("opens", &[("types", &types)]).into(),
            on: is_on(installed),
            blocked,
            paused,
            notice: match (blocked, paused) {
                (true, _) => self.t("blocked"),
                (_, true) => self.t("paused"),
                _ => String::new(),
            }
            .into(),
        }
    }

    /// Una fila por cada tipo que abre alguna extensión, y el `id` de cada opción (`None`: Naygo).
    pub(crate) fn type_rows(
        &self,
        index: &Index,
        rules: &[PreviewRule],
        naygo_opens: &dyn Fn(&str) -> bool,
    ) -> Vec<TypeRow> {
        let labels = self.labels(index);
        let mut types: BTreeMap<String, Vec<&Installed>> = BTreeMap::new();
        for one in &index.extensions {
            let all = one.manifest.viewers.iter().flat_map(|one| &one.extensions);
            for ext in all.map(|ext| ext.to_lowercase()).collect::<BTreeSet<_>>() {
                types.entry(ext).or_default().push(one);
            }
        }
        let row = |(ext, offers): (String, Vec<&Installed>)| {
            let native = naygo_opens(&ext);
            let assigned = index.viewers.get(&ext);
            let at = offers
                .iter()
                .position(|one| Some(&one.manifest.id) == assigned);
            let none = if native {
                "Naygo".into()
            } else {
                self.t("types.none")
            };
            let label = |one: &Installed| labels[one.manifest.id.as_str()].clone();
            let mut ids = vec![None];
            let mut options = vec![SharedString::from(none)];
            for one in &offers {
                ids.push(Some(one.manifest.id.clone()));
                options.push(label(one).into());
            }
            let also = || {
                let mut names: Vec<_> = offers
                    .iter()
                    .enumerate()
                    .filter(|(other, one)| Some(*other) != at && is_on(one))
                    .map(|(_, one)| self.quoted(&label(one)))
                    .collect();
                if native && at.is_some() {
                    names.insert(0, "Naygo".into());
                }
                if names.is_empty() {
                    return String::new();
                }
                let more = if names.len() > NAMES_IN_NOTE {
                    ", …"
                } else {
                    ""
                };
                names.truncate(NAMES_IN_NOTE);
                self.fill("types.also", &[("names", &(names.join(", ") + more))])
            };
            let current = at.map(|at| offers[at]);
            let (state, note) = if rules.iter().any(|rule| rule.ext == ext && !rule.enabled) {
                (state::OFF, self.t("types.rule_off"))
            } else {
                match current {
                    Some(one) if is_blocked(one) => (state::OFF, self.t("types.blocked")),
                    Some(one) if !one.enabled => (state::OFF, self.t("types.disabled")),
                    Some(one) if one.paused => (state::OFF, self.t("types.paused")),
                    None if !native => (state::UNSEEN, self.t("types.unseen")),
                    _ => (state::SEEN, also()),
                }
            };
            TypeRow {
                vm: ExtensionTypeVm {
                    ext: dotted(&ext).into(),
                    options: model(options),
                    current: at.map_or(0, |at| at as i32 + 1),
                    state,
                    note: note.into(),
                },
                ext,
                ids,
            }
        };
        types.into_iter().map(row).collect()
    }

    /// El nombre de cada extensión en las listas de visores. Uno que se ve igual a otro, o a lo que ahí
    /// dice Naygo, lleva su `id`: si no, no se sabría cuál se elige. También uno con caracteres de fuera
    /// del latino (hasta U+024F), porque muchas letras de otros alfabetos se dibujan iguales.
    fn labels<'a>(&self, index: &'a Index) -> BTreeMap<&'a str, String> {
        let plain = |one: &Installed| foreign(&one.manifest.name);
        let mut times: BTreeMap<String, usize> = BTreeMap::new();
        let own = ["Naygo".to_owned(), self.t("types.none")];
        for name in own.into_iter().chain(index.extensions.iter().map(plain)) {
            *times.entry(visible_key(&name)).or_default() += 1;
        }
        let label = |one: &'a Installed| {
            let (id, name) = (one.manifest.id.as_str(), plain(one));
            let latin = name.chars().all(|c| c <= '\u{24f}');
            let unique = times[&visible_key(&name)] == 1;
            (
                id,
                if unique && latin {
                    name
                } else {
                    format!("{name} ({id})")
                },
            )
        };
        index.extensions.iter().map(label).collect()
    }
}

/// Valores de `ExtensionTypeVm.state`.
pub(crate) mod state {
    pub const SEEN: i32 = 0;
    pub const OFF: i32 = 1;
    pub const UNSEEN: i32 = 2;
}

pub(crate) struct TypeRow {
    pub ext: String,
    pub ids: Vec<Option<String>>,
    pub vm: ExtensionTypeVm,
}

struct Values {
    name: String,
    version: String,
    from: String,
}

impl Values {
    fn new(manifest: &Manifest, change: Change) -> Self {
        Self {
            name: foreign(&manifest.name),
            version: manifest.version.to_string(),
            from: match change {
                Change::Update { from } | Change::Downgrade { from } => from.to_string(),
                _ => manifest.version.to_string(),
            },
        }
    }

    fn list(&self) -> [(&str, &str); 3] {
        [
            ("name", &self.name),
            ("version", &self.version),
            ("from", &self.from),
        ]
    }
}

fn is_blocked(installed: &Installed) -> bool {
    signature::is_blocked(&installed.manifest.id, &installed.manifest.version)
}

/// Si hoy puede abrir archivos.
fn is_on(installed: &Installed) -> bool {
    installed.enabled && !installed.paused && !is_blocked(installed)
}

/// Lo que abre o cierra una cita en los idiomas de Naygo, y lo que se le parece a la vista.
const QUOTES: &str = "\"«»‹›“”„‟‘’‚‛「」『』｢｣《》〈〉〝〞〟＂″‶❛❜❝❞❮❯⟨⟩⟪⟫≪≫\u{2ba}\u{2ee}\u{5f4}";

/// Un texto del autor para mostrarlo entre textos de Naygo. Sin comillas propias: no puede cerrar las que
/// le ponen y seguir como si hablara Naygo.
pub(crate) fn foreign(text: &str) -> String {
    paragraph(&text.replace(|c| QUOTES.contains(c), "'"))
}

/// En un solo párrafo, acotado para que se pueda dibujar.
fn paragraph(text: &str) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    fit_panel(&words.join(" ")).0
}

fn types_of(manifest: &Manifest) -> BTreeSet<String> {
    let all = manifest.viewers.iter().flat_map(|one| &one.extensions);
    all.map(|ext| dotted(ext)).collect()
}

fn dotted(ext: &str) -> String {
    format!(".{}", foreign(&ext.to_lowercase()))
}

/// Una lista de tipos. Un renglón no se puede cortar antes de un punto, así que se marca dónde: si no,
/// una lista larga se cortaría en medio de un tipo.
fn join(types: impl IntoIterator<Item = String>) -> String {
    types.into_iter().collect::<Vec<_>>().join(", \u{200b}")
}

/// Ancho aproximado, en letras latinas.
fn columns(text: &str) -> usize {
    text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}
