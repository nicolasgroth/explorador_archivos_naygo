// Naygo — estampa el ID de build y, en Windows, embebe el ícono y los metadatos del
// ejecutable. Los .slint se compilan en el crate naygo-ui-gen.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
/// Manifest de aplicación con únicamente `longPathAware`.
#[cfg(windows)]
const LONG_PATH_MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
</assembly>
"#;

fn main() {
    let build_id = emit_build_id();
    let extensions = cfg!(feature = "extensions");
    println!("cargo:rerun-if-env-changed=NAYGO_INTERNAL_BUILD");
    let internal = std::env::var("NAYGO_INTERNAL_BUILD").is_ok_and(|value| value == "1");
    // Las versiones públicas no llevan el sistema de extensiones, y menos la clave de desarrollo.
    assert!(
        !extensions || internal || build_id == "dev",
        "una compilación para distribuir no puede llevar `extensions` ni `extensions-dev`; la \
         interna se hace con `build-release.ps1 -InternalExtensions`"
    );

    // Las versiones del .exe salen de Cargo.toml. Cargo ya rastrea `src/` y las dependencias;
    // declarar esas rutas aquí obligaba a re-ejecutar el build script (y recompilar toda la UI)
    // ante cualquier cambio de código.
    println!("cargo:rerun-if-changed=../../Cargo.toml");

    // En Windows: embeber el ícono de la app + metadatos del .exe (producto, versión, autor),
    // así el explorador y la barra de tareas muestran el ícono propio de Naygo en vez del
    // genérico. La ruta del .ico es relativa a la raíz del repo (dos niveles arriba del crate).
    #[cfg(windows)]
    {
        let ico = "../../assets/icons/naygo_icon.ico";
        println!("cargo:rerun-if-changed={ico}");
        let mut res = winresource::WindowsResource::new();
        res.set_icon(ico);
        // Manifest mínimo: solo declara longPathAware (rutas > MAX_PATH en APIs que lo respetan,
        // si el sistema tiene LongPathsEnabled). No toca DPI, comctl ni trustInfo.
        res.set_manifest(LONG_PATH_MANIFEST);
        // El empaquetador mira el nombre del producto para no confundir una versión con la otra.
        let (product, description) = match (cfg!(feature = "extensions-dev"), extensions) {
            (true, _) => (
                "Naygo (interna)",
                "Naygo, versión interna — explorador de archivos",
            ),
            (_, true) => (
                "Naygo (extensiones)",
                "Naygo con extensiones — explorador de archivos",
            ),
            _ => ("Naygo", "Naygo — explorador de archivos"),
        };
        res.set("ProductName", product);
        res.set("FileDescription", description);
        res.set("CompanyName", "ISGroth — Nicolás Groth <ngroth@gmail.com>");
        res.set(
            "LegalCopyright",
            "Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth. MIT License.",
        );
        if let Err(e) = res.compile() {
            // No abortar el build por esto: sin ícono el .exe igual funciona. Solo avisar.
            println!("cargo:warning=No se pudo embeber el ícono del .exe: {e}");
        }
    }
}

/// ID de build estampado en el binario (`NAYGO_BUILD_ID`). Lo fija el empaquetador
/// (`scripts/build-release.ps1`) con la fecha-hora local `YYYYMMDDHHMM`; la versión mostrada
/// queda `X.Y.Z+build.YYYYMMDDHHMM` (metadato de build de semver). Fuera del empaquetado (o si el
/// valor no son exactamente 12 dígitos) vale `dev`: así un build de desarrollo no se re-ejecuta
/// por reloj y nunca se confunde con uno distribuido.
fn emit_build_id() -> String {
    println!("cargo:rerun-if-env-changed=NAYGO_BUILD_ID");
    let build_id = std::env::var("NAYGO_BUILD_ID")
        .ok()
        .filter(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or_else(|| "dev".to_string());
    println!("cargo:rustc-env=NAYGO_BUILD_ID={build_id}");
    build_id
}
