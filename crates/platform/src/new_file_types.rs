// Naygo — tipos de archivo que Windows ofrece en «Nuevo» (claves ShellNew del registro).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! El Explorador arma su menú «Nuevo» con lo que cada programa registra bajo
//! `HKEY_CLASSES_ROOT\.ext`: una clave `ShellNew` directa o dentro del ProgID de la extensión.
//! Aquí solo se LEE esa información; qué tipos sirven y con qué contenido nacen lo decide
//! `naygo_core::new_file`. No se ejecuta ningún programa ni manejador del Shell.
//!
//! Recorre todas las extensiones y consulta el disco por las plantillas: siempre en un worker.

use naygo_core::new_file::NewFileType;

/// Tipos disponibles, ordenados para el menú. Vacío si el registro no se puede leer.
#[cfg(windows)]
pub fn read() -> Vec<NewFileType> {
    imp::read()
}

#[cfg(not(windows))]
pub fn read() -> Vec<NewFileType> {
    Vec::new()
}

#[cfg(windows)]
mod imp {
    use naygo_core::new_file::{sort_types, NewFileType, ShellNewValues};
    use std::path::{Path, PathBuf};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT, KEY_READ,
        REG_BINARY, REG_VALUE_TYPE, RRF_RT_ANY,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_CommonTemplates, FOLDERID_Templates, FOLDERID_Windows, SHLoadIndirectString,
    };

    /// Un valor mayor que esto no es una plantilla incrustada razonable: se ignora.
    const MAX_VALUE_BYTES: u32 = 1024 * 1024;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Clave abierta solo para lectura; se cierra al soltarla.
    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: el handle lo abrió `Key::open` y se cierra una única vez.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    impl Key {
        fn open(parent: HKEY, path: &str) -> Option<Key> {
            let path = wide(path);
            let mut key = HKEY::default();
            // SAFETY: `path` termina en nulo y `key` recibe el handle si la llamada tiene éxito.
            unsafe {
                RegOpenKeyExW(parent, PCWSTR(path.as_ptr()), Some(0), KEY_READ, &mut key)
                    .ok()
                    .ok()?;
            }
            Some(Key(key))
        }

        /// Valor crudo y su tipo. `name` vacío = valor predeterminado. Las cadenas
        /// `REG_EXPAND_SZ` llegan con sus variables ya resueltas.
        fn value(&self, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
            let name = wide(name);
            let mut kind = REG_VALUE_TYPE::default();
            let mut len = 0u32;
            // SAFETY: primera llamada sin buffer (pide el tamaño); la segunda entrega un buffer de
            // ese tamaño y `len` lo declara en bytes.
            unsafe {
                RegGetValueW(
                    self.0,
                    PCWSTR::null(),
                    PCWSTR(name.as_ptr()),
                    RRF_RT_ANY,
                    Some(&mut kind),
                    None,
                    Some(&mut len),
                )
                .ok()
                .ok()?;
                if len > MAX_VALUE_BYTES {
                    return None;
                }
                let mut data = vec![0u8; len as usize];
                RegGetValueW(
                    self.0,
                    PCWSTR::null(),
                    PCWSTR(name.as_ptr()),
                    RRF_RT_ANY,
                    Some(&mut kind),
                    Some(data.as_mut_ptr().cast()),
                    Some(&mut len),
                )
                .ok()
                .ok()?;
                data.truncate(len as usize);
                Some((kind, data))
            }
        }

        fn has(&self, name: &str) -> bool {
            self.value(name).is_some()
        }

        fn text(&self, name: &str) -> Option<String> {
            let (kind, data) = self.value(name)?;
            if kind == REG_BINARY {
                return None;
            }
            let units: Vec<u16> = data
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .take_while(|&unit| unit != 0)
                .collect();
            let text = String::from_utf16_lossy(&units).trim().to_string();
            (!text.is_empty()).then_some(text)
        }

        fn subkeys(&self) -> Vec<String> {
            let mut names = Vec::new();
            // Una clave admite 255 caracteres más el nulo.
            let mut buf = [0u16; 256];
            for index in 0.. {
                let mut len = buf.len() as u32;
                // SAFETY: `buf` y `len` describen el mismo buffer; el resto es opcional.
                let status = unsafe {
                    RegEnumKeyExW(
                        self.0,
                        index,
                        Some(PWSTR(buf.as_mut_ptr())),
                        &mut len,
                        None,
                        None,
                        None,
                        None,
                    )
                };
                if status == ERROR_SUCCESS {
                    names.push(String::from_utf16_lossy(&buf[..len as usize]));
                } else if status != ERROR_MORE_DATA {
                    break;
                }
            }
            names
        }
    }

    fn shell_new(ext_key: &Key, prog_id: Option<&str>, ext: &str) -> Option<ShellNewValues> {
        let from_prog_id = |id: &str| Key::open(ext_key.0, &format!("{id}\\ShellNew"));
        let key = Key::open(ext_key.0, "ShellNew")
            .or_else(|| prog_id.and_then(from_prog_id))
            // Windows siempre sabe crear un ZIP vacío, aunque otro programa se haya quedado con la
            // extensión (7-Zip, por ejemplo).
            .or_else(|| (ext == "zip").then(|| from_prog_id("CompressedFolder"))?)?;
        Some(ShellNewValues {
            runs_program: key.has("Handler") || key.has("Command"),
            file_name: key.text("FileName"),
            data: key.value("Data").and_then(|(kind, data)| {
                if kind == REG_BINARY {
                    Some(data)
                } else {
                    key.text("Data").map(String::into_bytes)
                }
            }),
            null_file: key.has("NullFile"),
        })
    }

    /// Nombre del tipo según Windows, en su idioma («Microsoft Word Document»).
    fn type_name(prog_id: Option<&str>) -> String {
        let Some(key) = prog_id.and_then(|id| Key::open(HKEY_CLASSES_ROOT, id)) else {
            return String::new();
        };
        key.text("FriendlyTypeName")
            .and_then(|name| {
                if name.starts_with('@') {
                    load_indirect(&name)
                } else {
                    Some(name)
                }
            })
            .or_else(|| key.text(""))
            .unwrap_or_default()
    }

    /// Resuelve una referencia `@archivo.dll,-id` al texto en el idioma de Windows.
    fn load_indirect(reference: &str) -> Option<String> {
        let source = wide(reference);
        let mut out = [0u16; 260];
        // SAFETY: `source` termina en nulo y `out` es un buffer propio.
        unsafe { SHLoadIndirectString(PCWSTR(source.as_ptr()), &mut out, None).ok()? };
        let len = out.iter().position(|&unit| unit == 0).unwrap_or(out.len());
        let text = String::from_utf16_lossy(&out[..len]).trim().to_string();
        (!text.is_empty()).then_some(text)
    }

    /// Carpetas donde Windows busca una plantilla declarada solo por su nombre.
    fn template_dirs() -> Vec<PathBuf> {
        let known = crate::known_folders::path_for;
        [
            known(&FOLDERID_Templates),
            known(&FOLDERID_CommonTemplates),
            known(&FOLDERID_Windows).map(|dir| dir.join("ShellNew")),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn find_template(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
        let name = Path::new(name.trim_matches('"'));
        if name.is_absolute() {
            return name.is_file().then(|| name.to_path_buf());
        }
        dirs.iter().map(|dir| dir.join(name)).find(|p| p.is_file())
    }

    pub(super) fn read() -> Vec<NewFileType> {
        let Some(root) = Key::open(HKEY_CLASSES_ROOT, "") else {
            return Vec::new();
        };
        let dirs = template_dirs();
        let mut types = Vec::new();
        for name in root.subkeys() {
            let Some(ext) = name.strip_prefix('.').map(str::to_lowercase) else {
                continue;
            };
            // La extensión termina en un nombre de archivo: solo se aceptan nombres válidos.
            if ext.is_empty() || !naygo_core::ops::names::is_valid_name(&ext) {
                continue;
            }
            let Some(key) = Key::open(root.0, &name) else {
                continue;
            };
            let prog_id = key.text("");
            let Some(content) = shell_new(&key, prog_id.as_deref(), &ext)
                .and_then(|values| values.content(|file| find_template(file, &dirs)))
            else {
                continue;
            };
            types.push(NewFileType {
                type_name: type_name(prog_id.as_deref()),
                ext,
                content,
            });
        }
        sort_types(&mut types);
        types
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use naygo_core::ops::NewFileContent;

        #[test]
        fn plantilla_por_nombre_se_busca_en_las_carpetas() {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("a.docx");
            std::fs::write(&file, b"x").unwrap();
            let dirs = [dir.path().join("no-existe"), dir.path().to_path_buf()];
            assert_eq!(find_template("a.docx", &dirs), Some(file.clone()));
            assert_eq!(find_template(&file.display().to_string(), &[]), Some(file));
            assert_eq!(find_template("falta.docx", &dirs), None);
        }

        /// Lee el registro real de la máquina (solo lectura): no se asume qué hay instalado.
        #[test]
        fn lo_leido_de_este_windows_es_utilizable() {
            let types = read();
            let mut exts = std::collections::HashSet::new();
            for t in &types {
                assert!(exts.insert(t.ext.clone()), "repetido: {}", t.ext);
                assert_eq!(t.ext, t.ext.to_lowercase());
                if let NewFileContent::Template(path) = &t.content {
                    assert!(path.is_file(), "plantilla inexistente: {}", path.display());
                }
            }
            assert!(!exts.contains("lnk"), "un acceso directo abre un asistente");
        }
    }
}
