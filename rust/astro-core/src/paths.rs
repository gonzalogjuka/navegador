//! Dónde vive cada cosa (`AppPaths` de C#). Por defecto `%LOCALAPPDATA%\Navegador`, la misma carpeta que la versión C#,
//! para poder pasar de una a otra sin perder nada; `--data-dir` la cambia (pruebas).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub root: PathBuf,
}

impl AppPaths {
    pub fn new(root: impl Into<PathBuf>) -> AppPaths {
        AppPaths { root: root.into() }
    }

    /// `%LOCALAPPDATA%\Navegador`; `None` si la variable no existe.
    pub fn default_root() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA").map(|d| Path::new(&d).join("Navegador"))
    }

    pub fn web_view_data(&self) -> PathBuf { self.root.join("WebView2") }
    pub fn settings(&self) -> PathBuf { self.root.join("settings.json") }
    pub fn session(&self) -> PathBuf { self.root.join("session.json") }
    pub fn data(&self) -> PathBuf { self.root.join("data.json") }
    pub fn snapshots(&self) -> PathBuf { self.root.join("snapshots") }
    pub fn logs(&self) -> PathBuf { self.root.join("logs") }
    /// Apps locales autorizadas a usar la API (sólo hashes de sus tokens).
    pub fn integrations(&self) -> PathBuf { self.root.join("integrations.json") }
    /// Dirección de la API mientras el navegador está abierto (para que las apps la encuentren).
    pub fn api_info(&self) -> PathBuf { self.root.join("api.json") }
    /// Modelos de voz del traductor.
    pub fn voz_models(&self) -> PathBuf { self.root.join("modelos") }
    /// Cuenta de la sincronización.
    pub fn sync(&self) -> PathBuf { self.root.join("sync.json") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_names_as_csharp() {
        let p = AppPaths::new(r"C:\x");
        assert_eq!(p.web_view_data(), Path::new(r"C:\x\WebView2"));
        assert_eq!(p.settings(), Path::new(r"C:\x\settings.json"));
        assert_eq!(p.data(), Path::new(r"C:\x\data.json"));
        assert_eq!(p.integrations(), Path::new(r"C:\x\integrations.json"));
    }
}
