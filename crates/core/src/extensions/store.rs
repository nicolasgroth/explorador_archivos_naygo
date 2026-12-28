// Naygo — extensiones instaladas: índice, instalación y a cuál le toca cada tipo de archivo.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Los paquetes se guardan completos en `extensions/`, junto a `index.json`. Una instalación escribe
//! el paquete, después el índice y al final borra lo que sobra: si se corta, sigue la versión anterior.
//! Todo cambio parte del índice que está en disco, nunca de una copia en memoria.
//!
//! El índice se puede editar a mano, así que al leerlo se valida como cualquier dato ajeno. Si al hacerlo
//! se pierde alguna extensión, su paquete no se borra: queda un `index.json.bad` y rige
//! [`Index::damaged`] hasta que cada paquete perdido se instale de nuevo o la persona los descarte.
//!
//! Todo aquí hace I/O: no llamar desde el hilo de UI.

use super::manifest::{self, Manifest, Version, ViewerDecl};
use super::package::{self, Package, PACKED_MAX};
use super::signature::{self, Origin};
use crate::fs_util;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

const SCHEMA: u32 = 1;
const FAILURES_TO_PAUSE: u8 = 3;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Installed {
    pub manifest: Manifest,
    /// Nombre dentro de la carpeta, nunca una ruta.
    pub file: String,
    pub sha256: String,
    pub public_key: String,
    pub enabled: bool,
    /// Fallas seguidas.
    pub failures: u8,
    pub paused: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Index {
    pub schema: u32,
    pub extensions: Vec<Installed>,
    /// Qué extensión abre cada tipo de archivo. Los que no figuran son del visor de Naygo.
    pub viewers: BTreeMap<String, String>,
    /// El índice se dañó y hay paquetes de extensiones que ya no figuran en él.
    #[serde(skip)]
    pub damaged: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    New,
    Update {
        from: Version,
    },
    Downgrade {
        from: Version,
    },
    /// Misma versión con otro contenido.
    SameVersion,
    Identical,
}

/// Qué cambió respecto de lo que el usuario ya había aceptado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Differences {
    pub permissions: bool,
    pub license: bool,
    pub author: bool,
    pub privacy: bool,
}

/// Lo que muestra la ficha antes de aceptar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// SHA-256 de lo que se reemplaza. Sin él, un cambio de lo instalado podría pasar inadvertido.
    pub installed: Option<String>,
    pub change: Change,
    pub differences: Differences,
    pub origin: Origin,
}

#[derive(Debug)]
pub enum StoreError {
    /// El `id` ya está instalado con la clave de otro autor.
    KeyChanged,
    Blocked,
    /// Lo instalado cambió desde que se mostró la ficha: hay que mostrarla de nuevo.
    Stale,
    Io(io::Error),
}

#[derive(Debug)]
pub enum LoadError {
    Missing,
    /// El archivo no es el que se instaló.
    Changed,
    Blocked,
    Io(io::Error),
}

#[derive(Debug, PartialEq)]
pub enum Viewer<'a> {
    Naygo,
    Extension(&'a Installed, &'a ViewerDecl),
    Unavailable(&'a Installed, Unavailable),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    Disabled,
    Paused,
    Blocked,
}

type IsBlocked = fn(&str, &Version) -> bool;

pub struct Store {
    dir: PathBuf,
    is_blocked: IsBlocked,
    /// Lo toma quien lee o cambia el índice, de principio a fin.
    lock: Mutex<()>,
}

impl Default for Index {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            extensions: Vec::new(),
            viewers: BTreeMap::new(),
            damaged: false,
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl Store {
    pub fn new(config_dir: &Path) -> Store {
        Store {
            dir: config_dir.join("extensions"),
            is_blocked: signature::is_blocked,
            lock: Mutex::new(()),
        }
    }

    /// Lo instalado. No crea ni borra nada; un índice que no es JSON válido se aparta como
    /// `index.json.bad`. `Err` significa que no se sabe qué hay instalado, no que no haya nada.
    ///
    /// No se puede llamar desde un cierre pasado a este mismo `Store`: se cuelga, porque el candado ya
    /// está tomado.
    pub fn load(&self) -> io::Result<Index> {
        let _guard = self.guard();
        self.read_index()
    }

    /// Qué pasaría al instalar ese paquete, para mostrarlo antes de aceptar.
    pub fn plan(&self, index: &Index, package: &Package) -> Result<Plan, StoreError> {
        let new = &package.manifest;
        if (self.is_blocked)(&new.id, &new.version) {
            return Err(StoreError::Blocked);
        }
        let origin = signature::origin(&package.public_key);
        let Some(installed) = index.get(&new.id) else {
            return Ok(Plan {
                installed: None,
                change: Change::New,
                differences: Differences::default(),
                origin,
            });
        };
        if installed.public_key != signature::to_hex(&package.public_key) {
            return Err(StoreError::KeyChanged);
        }
        let old = &installed.manifest;
        let from = old.version;
        let change = if installed.sha256 == signature::to_hex(&package.sha256) {
            Change::Identical
        } else if new.version == from {
            Change::SameVersion
        } else if new.version > from {
            Change::Update { from }
        } else {
            Change::Downgrade { from }
        };
        let same_permissions = old.permissions.len() == new.permissions.len()
            && old
                .permissions
                .iter()
                .all(|one| new.permissions.contains(one));
        Ok(Plan {
            installed: Some(installed.sha256.clone()),
            change,
            differences: Differences {
                permissions: !same_permissions,
                license: old.license != new.license,
                author: old.author != new.author,
                privacy: old.privacy != new.privacy,
            },
            origin,
        })
    }

    /// Instala o reemplaza. `bytes` son los mismos que dieron `package`, y `expected` es el plan que el
    /// usuario aceptó. Entrega el índice nuevo; si falla, sigue valiendo el anterior.
    ///
    /// No se puede llamar desde un cierre pasado a este mismo `Store`: se cuelga, porque el candado ya
    /// está tomado.
    pub fn install(
        &self,
        bytes: &[u8],
        package: &Package,
        expected: &Plan,
        naygo_opens: &dyn Fn(&str) -> bool,
    ) -> Result<Index, StoreError> {
        if Sha256::digest(bytes)[..] != package.sha256 {
            return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
        }
        let _guard = self.guard();
        let index = self.read_index()?;
        if self.plan(&index, package)? != *expected {
            return Err(StoreError::Stale);
        }

        let manifest = package.manifest.clone();
        let id = manifest.id.clone();
        let sha256 = signature::to_hex(&package.sha256);
        let previous = index.get(&id);
        let mut next = index.clone();

        // Se asignan solo los tipos que la versión anterior no abría: los demás ya los decidió el usuario.
        next.viewers
            .retain(|ext, owner| *owner != id || viewer_of(&manifest, ext).is_some());
        for ext in manifest
            .viewers
            .iter()
            .flat_map(|viewer| &viewer.extensions)
        {
            let known = previous.is_some_and(|old| viewer_of(&old.manifest, ext).is_some());
            if !known && !naygo_opens(ext) {
                next.viewers.entry(ext.clone()).or_insert(id.clone());
            }
        }

        let installed = Installed {
            file: package_file(&id, &sha256),
            manifest,
            sha256,
            public_key: signature::to_hex(&package.public_key),
            enabled: previous.is_none_or(|old| old.enabled),
            failures: 0,
            paused: false,
        };
        fs_util::write_atomic_bytes(&self.dir.join(&installed.file), bytes)?;
        match next.get_mut(&id) {
            Some(old) => *old = installed,
            None => next.extensions.push(installed),
        }
        self.write_index(&next)?;
        self.remove_leftovers(&mut next, &id);
        Ok(next)
    }

    /// Quita una extensión. Los tipos que abría y que Naygo no abre pasan a otra que sí pueda.
    ///
    /// No se puede llamar desde un cierre pasado a este mismo `Store`: se cuelga, porque el candado ya
    /// está tomado.
    pub fn uninstall(
        &self,
        id: &str,
        naygo_opens: &dyn Fn(&str) -> bool,
    ) -> Result<Index, StoreError> {
        let _guard = self.guard();
        let mut index = self.read_index()?;
        if index.get(id).is_none() {
            return Ok(index);
        }
        index.extensions.retain(|one| one.manifest.id != id);
        let (orphans, viewers) = std::mem::take(&mut index.viewers)
            .into_iter()
            .partition::<BTreeMap<_, _>, _>(|(_, owner)| owner == id);
        index.viewers = viewers;
        for ext in orphans.into_keys().filter(|ext| !naygo_opens(ext)) {
            if let Some(heir) = index.heir(&ext, id, self.is_blocked) {
                let heir = heir.manifest.id.clone();
                index.viewers.insert(ext, heir);
            }
        }
        self.write_index(&index)?;
        self.remove_leftovers(&mut index, id);
        Ok(index)
    }

    /// Descarta las extensiones que se perdieron al dañarse el índice: borra sus paquetes.
    ///
    /// No se puede llamar desde un cierre pasado a este mismo `Store`: se cuelga, porque el candado ya
    /// está tomado.
    pub fn forget_lost(&self) -> Result<Index, StoreError> {
        let _guard = self.guard();
        let mut index = self.read_index()?;
        if index.damaged {
            index.damaged = false;
            self.write_index(&index)?;
            self.remove_leftovers(&mut index, "");
        }
        Ok(index)
    }

    /// Cambia el índice guardado: activar, elegir visor o anotar un uso. Si `change` no cambia nada,
    /// no escribe.
    ///
    /// No se puede llamar desde un cierre pasado a este mismo `Store`: se cuelga, porque el candado ya
    /// está tomado.
    pub fn update(&self, change: impl FnOnce(&mut Index)) -> Result<Index, StoreError> {
        let _guard = self.guard();
        let saved = self.read_index()?;
        let mut index = saved.clone();
        change(&mut index);
        if index != saved {
            self.write_index(&index)?;
        }
        Ok(index)
    }

    /// Lee el paquete para usarlo. Se revisa entero cada vez: bloqueo, hash, firma y que sea el mismo
    /// que el usuario aceptó.
    pub fn load_package(&self, installed: &Installed) -> Result<Package, LoadError> {
        let accepted = &installed.manifest;
        if (self.is_blocked)(&accepted.id, &accepted.version) {
            return Err(LoadError::Blocked);
        }
        if installed.file != package_file(&accepted.id, &installed.sha256) {
            return Err(LoadError::Changed);
        }
        let mut bytes = Vec::new();
        File::open(self.dir.join(&installed.file))
            .and_then(|file| file.take(PACKED_MAX as u64 + 1).read_to_end(&mut bytes))
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => LoadError::Missing,
                _ => LoadError::Io(error),
            })?;
        if signature::to_hex(&Sha256::digest(&bytes)) != installed.sha256 {
            return Err(LoadError::Changed);
        }
        let package = package::read(&bytes).map_err(|_| LoadError::Changed)?;
        let same = package.manifest == *accepted
            && signature::to_hex(&package.public_key) == installed.public_key;
        same.then_some(package).ok_or(LoadError::Changed)
    }

    /// El candado solo ordena los accesos; si otro hilo cayó con él tomado, el disco sigue siendo válido.
    fn guard(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("index.json")
    }

    /// `Err` si hay un índice que no se debe reemplazar: no se pudo leer o es de un Naygo más nuevo.
    fn read_index(&self) -> io::Result<Index> {
        let bytes = match fs_util::read_with_retry(&self.index_path()) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut index = Index::default();
                index.damaged = self.has_lost(&index, true)?;
                return Ok(index);
            }
            Err(error) => return Err(error),
        };
        let value: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        if value["schema"].as_u64() > Some(SCHEMA.into()) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "el índice es de una versión más nueva de Naygo",
            ));
        }
        let (mut index, complete) = match serde_json::from_value::<SavedIndex>(value) {
            Ok(saved) if saved.schema == SCHEMA => saved.check(),
            _ => {
                tracing::warn!("extensiones: índice ilegible; queda como index.json.bad");
                fs::rename(self.index_path(), self.bad_path())?;
                (Index::default(), false)
            }
        };
        index.damaged = self.has_lost(&index, complete)?;
        Ok(index)
    }

    /// Si hubo un daño que todavía deja paquetes sin dueño.
    fn has_lost(&self, index: &Index, complete: bool) -> io::Result<bool> {
        if complete && !self.bad_path().exists() {
            return Ok(false);
        }
        let leftovers = self.leftovers(index)?;
        Ok(leftovers.iter().any(|(_, name)| !name.ends_with(".tmp")))
    }

    fn bad_path(&self) -> PathBuf {
        self.dir.join("index.json.bad")
    }

    fn write_index(&self, index: &Index) -> io::Result<()> {
        // El que está en disco menciona extensiones que `index` ya no trae: se guarda antes de reemplazarlo,
        // y es lo que recuerda el daño.
        if index.damaged && !self.bad_path().exists() {
            fs::copy(self.index_path(), self.bad_path())?;
        }
        fs_util::write_atomic(&self.index_path(), &serde_json::to_string_pretty(index)?)
    }

    /// Paquetes que el índice no menciona, y temporales.
    fn leftovers(&self, index: &Index) -> io::Result<Vec<(PathBuf, String)>> {
        let entries = fs::read_dir(&self.dir)?.flatten();
        Ok(entries
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| Some((entry.path(), entry.file_name().into_string().ok()?)))
            .filter(|(_, name)| {
                own_file_id(name).is_some() && !index.extensions.iter().any(|one| one.file == *name)
            })
            .collect())
    }

    /// Borra lo que sobra después de instalar o quitar `changed`. Con el índice dañado solo borra lo de esa
    /// extensión: los demás paquetes pueden ser de una que se perdió. Lo que no se pueda borrar queda para
    /// la próxima vez.
    fn remove_leftovers(&self, index: &mut Index, changed: &str) {
        let Ok(leftovers) = self.leftovers(index) else {
            return;
        };
        let damaged = std::mem::take(&mut index.damaged);
        for (path, name) in leftovers {
            if damaged && !name.ends_with(".tmp") && own_file_id(&name) != Some(changed) {
                index.damaged = true;
            } else if let Err(error) = fs::remove_file(path) {
                tracing::warn!("extensiones: no se pudo borrar un paquete sobrante: {error}");
            }
        }
        if !index.damaged {
            // Ya no falta nada. Si quedara, un sobrante cualquiera parecería una extensión perdida.
            let _ = fs::remove_file(self.bad_path());
        }
    }
}

impl Installed {
    /// De quién es, según la clave que firmó el paquete.
    pub fn origin(&self) -> Origin {
        signature::from_hex(&self.public_key)
            .map_or(Origin::External, |key| signature::origin(&key))
    }
}

impl Index {
    pub fn get(&self, id: &str) -> Option<&Installed> {
        self.extensions.iter().find(|one| one.manifest.id == id)
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut Installed> {
        self.extensions.iter_mut().find(|one| one.manifest.id == id)
    }

    /// Activar también quita la pausa por fallas.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        if let Some(installed) = self.get_mut(id) {
            installed.enabled = enabled;
            if enabled {
                installed.failures = 0;
                installed.paused = false;
            }
        }
    }

    /// `None` deja el tipo con el visor de Naygo. Se ignora una extensión que no lo abre.
    pub fn set_viewer(&mut self, ext: &str, id: Option<&str>) {
        let ext = ext.to_lowercase();
        match id {
            None => {
                self.viewers.remove(&ext);
            }
            Some(id) if self.opens(id, &ext) => {
                self.viewers.insert(ext, id.to_owned());
            }
            Some(_) => {}
        }
    }

    /// Anota el resultado de un uso. Tres fallas seguidas la dejan en pausa.
    pub fn record(&mut self, id: &str, ok: bool) {
        if let Some(installed) = self.get_mut(id) {
            if ok {
                installed.failures = 0;
            } else {
                installed.failures = installed.failures.saturating_add(1);
                installed.paused |= installed.failures >= FAILURES_TO_PAUSE;
            }
        }
    }

    /// Quién muestra un tipo de archivo. `rule_disabled`: el usuario desactivó ese tipo en la Vista
    /// previa. `naygo_opens`: Naygo también lo abre.
    pub fn viewer_for(&self, ext: &str, rule_disabled: bool, naygo_opens: bool) -> Viewer<'_> {
        self.viewer_checked(ext, rule_disabled, naygo_opens, signature::is_blocked)
    }

    fn viewer_checked(
        &self,
        ext: &str,
        rule_disabled: bool,
        naygo_opens: bool,
        is_blocked: IsBlocked,
    ) -> Viewer<'_> {
        let ext = ext.to_lowercase();
        let assigned = self.viewers.get(&ext).and_then(|id| self.get(id));
        let Some(installed) = assigned.filter(|_| !rule_disabled) else {
            return Viewer::Naygo;
        };
        let Some(viewer) = viewer_of(&installed.manifest, &ext) else {
            return Viewer::Naygo;
        };
        let reason = if is_blocked(&installed.manifest.id, &installed.manifest.version) {
            Unavailable::Blocked
        } else if !installed.enabled {
            Unavailable::Disabled
        } else if installed.paused {
            Unavailable::Paused
        } else {
            return Viewer::Extension(installed, viewer);
        };
        if naygo_opens {
            Viewer::Naygo
        } else {
            Viewer::Unavailable(installed, reason)
        }
    }

    /// Los tipos que hoy abre esa extensión y que nadie más abriría al desinstalarla.
    pub fn types_lost_without(&self, id: &str, naygo_opens: &dyn Fn(&str) -> bool) -> Vec<&str> {
        self.viewers
            .iter()
            .filter(|(ext, owner)| {
                *owner == id
                    && !naygo_opens(ext)
                    && self.heir(ext, id, signature::is_blocked).is_none()
            })
            .map(|(ext, _)| ext.as_str())
            .collect()
    }

    /// Otra extensión en uso que puede abrir el tipo que deja `leaving`.
    fn heir(&self, ext: &str, leaving: &str, is_blocked: IsBlocked) -> Option<&Installed> {
        self.extensions.iter().find(|one| {
            let manifest = &one.manifest;
            manifest.id != leaving
                && one.enabled
                && !one.paused
                && viewer_of(manifest, ext).is_some()
                && !is_blocked(&manifest.id, &manifest.version)
        })
    }

    fn opens(&self, id: &str, ext: &str) -> bool {
        self.get(id)
            .is_some_and(|one| viewer_of(&one.manifest, ext).is_some())
    }
}

fn viewer_of<'a>(manifest: &'a Manifest, ext: &str) -> Option<&'a ViewerDecl> {
    manifest
        .viewers
        .iter()
        .find(|viewer| viewer.extensions.iter().any(|one| one == ext))
}

/// Nombre con que se guarda un paquete: `<id>-<16 primeros del sha256>.naygoext`.
fn package_file(id: &str, sha256: &str) -> String {
    format!("{id}-{}.naygoext", sha256.get(..16).unwrap_or_default())
}

/// De qué extensión es un paquete guardado aquí, o su temporal. `None` si el nombre no es de los nuestros.
fn own_file_id(name: &str) -> Option<&str> {
    let name = name.strip_suffix(".tmp").unwrap_or(name);
    let (id, hash) = name.strip_suffix(".naygoext")?.rsplit_once('-')?;
    (manifest::is_id(id) && signature::from_hex::<8>(hash).is_some()).then_some(id)
}

/// El índice tal como está en disco, antes de revisar cada extensión.
#[derive(Deserialize)]
struct SavedIndex {
    schema: u32,
    extensions: Vec<Value>,
    #[serde(default)]
    viewers: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct SavedExtension {
    manifest: Value,
    file: String,
    sha256: String,
    public_key: String,
    enabled: bool,
    failures: u8,
    paused: bool,
}

impl SavedIndex {
    /// Descarta lo que no valida, sin botar lo demás. Indica también si se conservó todo.
    fn check(self) -> (Index, bool) {
        let mut index = Index::default();
        let listed = self.extensions.len();
        for (at, value) in self.extensions.into_iter().enumerate() {
            match SavedExtension::check(value) {
                Some(one) if index.get(&one.manifest.id).is_none() => index.extensions.push(one),
                _ => tracing::warn!("extensiones: se descarta la entrada {at} del índice"),
            }
        }
        index.viewers = self.viewers;
        let valid = index.clone();
        index.viewers.retain(|ext, id| valid.opens(id, ext));
        let complete = index.extensions.len() == listed;
        (index, complete)
    }
}

impl SavedExtension {
    fn check(value: Value) -> Option<Installed> {
        let saved: Self = serde_json::from_value(value).ok()?;
        let manifest = manifest::parse(saved.manifest.to_string().as_bytes()).ok()?;
        signature::from_hex::<32>(&saved.sha256)?;
        signature::from_hex::<32>(&saved.public_key)?;
        // Nunca una ruta: solo el nombre que le habría puesto `install`.
        (saved.file == package_file(&manifest.id, &saved.sha256)).then_some(Installed {
            manifest,
            file: saved.file,
            sha256: saved.sha256,
            public_key: saved.public_key,
            enabled: saved.enabled,
            failures: saved.failures,
            paused: saved.paused,
        })
    }
}

#[cfg(test)]
mod tests;
