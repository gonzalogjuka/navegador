//! Pestañas abiertas entre corridas (el `SessionStore` de C#). Mismo JSON compacto que System.Text.Json y escritura
//! atómica (archivo `.tmp` + reemplazo).

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::net_json;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    /// "[x,y]" guardado al dejar la pestaña; se reaplica al despertarla.
    #[serde(default)]
    pub scroll: Option<String>,
    /// Nombre del archivo de snapshot (carpeta snapshots), si hay.
    #[serde(default)]
    pub snapshot: Option<String>,
}

impl SavedTab {
    pub fn new(url: impl Into<String>, title: impl Into<String>) -> Self {
        SavedTab { url: url.into(), title: title.into(), scroll: None, snapshot: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SavedSession {
    pub tabs: Vec<SavedTab>,
    #[serde(default)]
    pub active_index: i32,
}

/// Lee la sesión. Sin archivo, JSON roto o sin pestañas → `None`. El índice activo queda dentro de rango.
pub fn load(path: &Path) -> Option<SavedSession> {
    let text = fs::read_to_string(path).ok()?;
    parse(&text)
}

/// Igual que `load` desde el texto.
pub fn parse(json: &str) -> Option<SavedSession> {
    let mut s: SavedSession = serde_json::from_str(json).ok()?;
    if s.tabs.is_empty() {
        return None;
    }
    s.active_index = s.active_index.clamp(0, s.tabs.len() as i32 - 1);
    Some(s)
}

/// El JSON tal como lo escribe C# (compacto).
pub fn to_json(session: &SavedSession) -> String {
    serde_json::to_value(session).map(|v| net_json::to_string(&v, false, net_json::Escaping::Default)).unwrap_or_default()
}

pub fn save(path: &Path, session: &SavedSession) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    fs::write(&tmp, to_json(session))?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot_files;

    fn dir() -> std::path::PathBuf {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).unwrap();
        let d = std::env::temp_dir().join(format!("astro-session-{}", u64::from_le_bytes(b)));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn session_roundtrip_clamps_active_index_and_rejects_corrupt() {
        let path = dir().join("session.json");
        save(&path, &SavedSession { tabs: vec![SavedTab::new("https://a", "A"), SavedTab::new("https://b", "B")], active_index: 7 })
            .unwrap();
        let s = load(&path).unwrap();
        assert_eq!(vec!["https://a", "https://b"], s.tabs.iter().map(|t| t.url.as_str()).collect::<Vec<_>>());
        assert_eq!(1, s.active_index);

        fs::write(&path, "{").unwrap();
        assert!(load(&path).is_none());
    }

    #[test]
    fn session_keeps_scroll_and_snapshot_and_reads_old_format() {
        let path = dir().join("session.json");
        let name = snapshot_files::new_name();
        let tab = SavedTab { scroll: Some("[0,2000]".into()), snapshot: Some(name.clone()), ..SavedTab::new("https://a/", "A") };
        save(&path, &SavedSession { tabs: vec![tab], active_index: 0 }).unwrap();
        let t = load(&path).unwrap().tabs.remove(0);
        assert_eq!(Some("[0,2000]".to_string()), t.scroll);
        assert_eq!(Some(name), t.snapshot);

        fs::write(&path, r#"{"Tabs":[{"Url":"https://a/","Title":"A"}],"ActiveIndex":0}"#).unwrap();
        let old = load(&path).unwrap().tabs.remove(0);
        assert!(old.scroll.is_none());
        assert!(old.snapshot.is_none());
    }

    /// session.json tal como lo escribe C# → cargar → guardar → mismos bytes.
    #[test]
    fn file_roundtrip_matches_csharp() {
        let csharp = r#"{"Tabs":[{"Url":"https://a/?q=1\u00262","Title":"Ni\u00F1o \u003Cb\u003E","Scroll":"[0,2000]","Snapshot":"0123456789abcdef0123456789abcdef.jpg"},{"Url":"https://b/","Title":"B","Scroll":null,"Snapshot":null}],"ActiveIndex":1}"#;
        let s = parse(csharp).unwrap();
        assert_eq!("Niño <b>", s.tabs[0].title);
        assert_eq!(csharp, to_json(&s));
        let path = dir().join("session.json");
        save(&path, &s).unwrap();
        assert_eq!(csharp, fs::read_to_string(&path).unwrap());
        assert!(!path.with_extension("json.tmp").exists());
    }
}
