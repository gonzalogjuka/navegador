//! Con la cadena GNU, `webview2-com-sys` enlaza `WebView2Loader.dll` de forma dinámica (la biblioteca estática es sólo
//! para MSVC), así que la DLL tiene que quedar al lado de `astro.exe`, como en la versión C#. Se copia desde el código
//! de `webview2-com-sys` en el registro de cargo, en la versión exacta de `Cargo.lock`: cargo lo desempaqueta antes de
//! compilar cualquier cosa, así que existe siempre que corre este script.

use std::{env, fs, path::PathBuf};

fn main() {
    slint_build::compile("ui/app.slint").expect("ui/app.slint");

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let lock = manifest.parent().unwrap().join("Cargo.lock");
    println!("cargo:rerun-if-changed={}", lock.display());
    println!("cargo:rerun-if-changed=build.rs");

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "x86_64" => "x64",
        "x86" => "x86",
        "aarch64" => "arm64",
        other => panic!("arquitectura sin WebView2Loader.dll: {other}"),
    };
    let version = webview2_sys_version(&fs::read_to_string(&lock).expect("Cargo.lock"))
        .expect("webview2-com-sys no está en Cargo.lock");

    let cargo_home = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env::var_os("USERPROFILE").expect("USERPROFILE")).join(".cargo"));
    let src = fs::read_dir(cargo_home.join("registry").join("src"))
        .expect("registro de cargo")
        .filter_map(|e| e.ok())
        .map(|e| e.path().join(format!("webview2-com-sys-{version}")).join(arch).join("WebView2Loader.dll"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("no se encontró WebView2Loader.dll de webview2-com-sys {version}"));

    // OUT_DIR = target/<perfil>/build/…/out (la profundidad cambia entre versiones de cargo) → target/<perfil>
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let profile_dir = out
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(|p| p.parent())
        .expect("OUT_DIR fuera de target/<perfil>/build");
    fs::copy(&src, profile_dir.join("WebView2Loader.dll")).expect("copiar WebView2Loader.dll");

    // La lista de bloqueo va al lado del exe, como en la versión C# (`AppContext.BaseDirectory\blocklist.txt`).
    let blocklist = manifest.parent().unwrap().parent().unwrap().join("src").join("Navegador").join("blocklist.txt");
    println!("cargo:rerun-if-changed={}", blocklist.display());
    fs::copy(&blocklist, profile_dir.join("blocklist.txt")).expect("copiar blocklist.txt");
}

fn webview2_sys_version(lock: &str) -> Option<String> {
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line.trim() == r#"name = "webview2-com-sys""# {
            let v = lines.next()?.trim().strip_prefix("version = \"")?.strip_suffix('"')?;
            return Some(v.to_owned());
        }
    }
    None
}
