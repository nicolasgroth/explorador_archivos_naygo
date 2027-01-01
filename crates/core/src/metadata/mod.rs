// Naygo — sistema de metadata por tipo (trait + registro + proveedores).
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! Metadata extra por tipo de archivo, extensible: cada `MetadataProvider` sabe leer los
//! campos de un tipo (imagen, exe, …). El registro mapea extensión → proveedor. Puro salvo
//! los proveedores que toquen el SO (esos se inyectan desde `platform`). Tolerante: un
//! proveedor que falla devuelve vacío; nunca panic (el filesystem es hostil).

use crate::CancellationToken;
use std::path::Path;

pub mod audio_meta;
pub mod image_meta;
pub mod mesh_meta;
pub mod office_meta;
pub mod pdf_meta;

/// Un campo de metadata: la clave i18n de su etiqueta + el valor ya formateado.
#[derive(Clone, Debug, PartialEq)]
pub struct MetadataField {
    pub label_key: &'static str,
    pub value: String,
}

/// Un proveedor de metadata para uno o más tipos de archivo.
pub trait MetadataProvider: Send + Sync {
    /// Extensiones (lowercase, sin punto) que este proveedor maneja.
    fn extensions(&self) -> &'static [&'static str];
    /// `true` si su lector puede agotar la pila o la memoria con un archivo hostil. Eso cierra el
    /// proceso sin que se pueda atrapar, así que la app lo corre en un proceso aparte.
    fn isolated(&self) -> bool {
        false
    }
    /// Lee los campos del archivo. Vacío si no aplica o falla.
    fn read(&self, path: &Path) -> Vec<MetadataField>;
    /// Igual que `read`, para los que pueden demorar: abandona la lectura si se cancela.
    fn read_cancellable(&self, path: &Path, _token: &CancellationToken) -> Vec<MetadataField> {
        self.read(path)
    }
}

/// Proveedores registrados. Los de `core` se listan aquí; los de `platform` (p. ej. versión de
/// exe en Windows) se AGREGAN en runtime vía `register_provider` al arrancar la app.
use std::sync::RwLock;
static REGISTRY: RwLock<Vec<Box<dyn MetadataProvider>>> = RwLock::new(Vec::new());

/// Registra un proveedor (idempotencia no garantizada; llamar una vez por proveedor al iniciar).
pub fn register_provider(p: Box<dyn MetadataProvider>) {
    if let Ok(mut reg) = REGISTRY.write() {
        reg.push(p);
    }
}

/// Asegura que los proveedores de `core` estén registrados (imagen). Idempotente vía Once.
fn ensure_core_providers() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        register_provider(Box::new(image_meta::ImageMeta));
        register_provider(Box::new(audio_meta::AudioMeta));
        register_provider(Box::new(office_meta::OfficeMeta));
        register_provider(Box::new(pdf_meta::PdfMeta));
        register_provider(Box::new(mesh_meta::MeshMeta));
    });
}

/// `true` si los datos de `path` deben leerse en un proceso aparte (ver [`MetadataProvider::isolated`]).
/// Solo mira la extensión.
pub fn needs_isolation(path: &Path) -> bool {
    ensure_core_providers();
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    REGISTRY.read().is_ok_and(|providers| {
        providers
            .iter()
            .any(|p| p.isolated() && p.extensions().contains(&ext.as_str()))
    })
}

/// Devuelve los campos de metadata del archivo `path` buscando un proveedor por su extensión.
/// Vacío si no hay proveedor, si falla o si se cancela. Es la entrada única que consume la UI.
pub fn metadata_for(path: &Path, token: &CancellationToken) -> Vec<MetadataField> {
    ensure_core_providers();
    let ext = match path.extension().and_then(|e| e.to_str()) {
        Some(e) => e.to_ascii_lowercase(),
        None => return Vec::new(),
    };
    let reg = match REGISTRY.read() {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    for p in reg.iter() {
        if p.extensions().iter().any(|e| *e == ext) {
            let fields = p.read_cancellable(path, token);
            if !fields.is_empty() {
                return fields;
            }
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_y_office_se_leen_en_un_proceso_aparte() {
        for name in ["a.pdf", "a.PDF", "a.docx", "a.xlsx", "a.pptx"] {
            assert!(needs_isolation(Path::new(name)), "{name}");
        }
        for name in ["a.png", "a.mp3", "a.stl", "a.exe", "a.txt", "sin_extension"] {
            assert!(!needs_isolation(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn imagen_reporta_dimensiones() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.png");
        // PNG 4x2 mínimo con la crate image.
        let img = image::RgbaImage::new(4, 2);
        img.save(&p).unwrap();
        let fields = metadata_for(&p, &CancellationToken::new());
        assert!(
            fields
                .iter()
                .any(|f| f.label_key == "meta.dimensions" && f.value == "4 × 2"),
            "debe reportar dimensiones 4 × 2: {fields:?}"
        );
    }

    #[test]
    fn cancelar_detiene_la_medicion_de_un_modelo() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.stl");
        std::fs::write(
            &p,
            "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid x\n",
        )
        .unwrap();
        let token = CancellationToken::new();
        assert!(!metadata_for(&p, &token).is_empty());
        token.cancel();
        assert!(metadata_for(&p, &token).is_empty());
    }

    #[test]
    fn sin_proveedor_devuelve_vacio() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.xyz");
        std::fs::write(&p, b"nada").unwrap();
        assert!(metadata_for(&p, &CancellationToken::new()).is_empty());
    }

    #[test]
    fn archivo_sin_extension_devuelve_vacio() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sin_extension");
        std::fs::write(&p, b"nada").unwrap();
        assert!(metadata_for(&p, &CancellationToken::new()).is_empty());
    }

    #[test]
    fn imagen_corrupta_devuelve_vacio_sin_panic() {
        // Hay proveedor para .png, pero el contenido no es una imagen: el dispatcher
        // devuelve vacío (la caída de un proveedor nunca se propaga).
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("roto.png");
        std::fs::write(&p, b"no soy un png").unwrap();
        assert!(metadata_for(&p, &CancellationToken::new()).is_empty());
    }

    #[test]
    fn extension_en_mayusculas_encuentra_proveedor() {
        // El dispatcher normaliza a lowercase antes de buscar el proveedor.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.PNG");
        image::RgbaImage::new(3, 5).save(&p).unwrap();
        let fields = metadata_for(&p, &CancellationToken::new());
        assert!(
            fields
                .iter()
                .any(|f| f.label_key == "meta.dimensions" && f.value == "3 × 5"),
            "extensión en mayúsculas debe encontrar el proveedor: {fields:?}"
        );
    }

    #[test]
    fn proveedor_registrado_en_runtime_se_usa_y_hay_fallback() {
        // Proveedores falsos sobre una extensión única (no interfiere con otros tests):
        // el primero devuelve vacío, el segundo datos. El dispatcher debe saltar al segundo.
        struct Vacio;
        impl MetadataProvider for Vacio {
            fn extensions(&self) -> &'static [&'static str] {
                &["zzfake"]
            }
            fn read(&self, _path: &Path) -> Vec<MetadataField> {
                Vec::new()
            }
        }
        struct ConDatos;
        impl MetadataProvider for ConDatos {
            fn extensions(&self) -> &'static [&'static str] {
                &["zzfake"]
            }
            fn read(&self, _path: &Path) -> Vec<MetadataField> {
                vec![MetadataField {
                    label_key: "meta.fake",
                    value: "dato".to_string(),
                }]
            }
        }
        register_provider(Box::new(Vacio));
        register_provider(Box::new(ConDatos));

        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.zzfake");
        std::fs::write(&p, b"nada").unwrap();
        let fields = metadata_for(&p, &CancellationToken::new());
        assert!(
            fields
                .iter()
                .any(|f| f.label_key == "meta.fake" && f.value == "dato"),
            "debe usar el proveedor registrado en runtime, saltando el que devuelve vacío: {fields:?}"
        );
    }
}
