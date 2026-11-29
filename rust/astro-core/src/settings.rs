//! Ajustes del usuario en settings.json (el `Settings` de la versión C#). Valores ausentes o inválidos toman el
//! valor por defecto, y el archivo se escribe igual que System.Text.Json con `WriteIndented = true`, para que las
//! dos versiones compartan el mismo settings.json.

use std::fmt;
use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::net_json;
use crate::sync::dates;

/// Ajustes propios de cada PC: no viajan con la cuenta.
pub const MACHINE_ONLY: &[&str] = &[
    "RamBudgetMb",
    "ApiEnabled",
    "ApiPort",
    "BrowserArguments",
    "UpdatedUtc",
    "SyncBookmarks",
    "SyncHistory",
    "SyncSettings",
];

/// Ajustes del usuario. Los campos van en el mismo orden que las propiedades de C#: así se serializan igual.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub ram_budget_mb: i32,
    pub suspend_after_seconds: i32,
    pub discard_after_minutes: i32,
    pub focus_lost_seconds: i32,
    /// El tope de RAM descarta al final (sólo si no queda otra, de a una) las `budget_keep_recent_tabs` pestañas de
    /// fondo usadas más recientemente si las usaste en los últimos `budget_keep_recent_minutes`.
    pub budget_keep_recent_tabs: i32,
    pub budget_keep_recent_minutes: i32,
    pub blocking_enabled: bool,
    #[serde(deserialize_with = "null_default")]
    pub search_url: String,
    /// Sitios (host de la pestaña) donde no se bloquea nada.
    #[serde(deserialize_with = "null_default")]
    pub allow_sites: Vec<String>,
    /// Argumentos de Chromium para WebView2. Se aplican al reiniciar.
    #[serde(deserialize_with = "null_default")]
    pub browser_arguments: String,
    /// Reintenta http:// como https:// y vuelve a http sólo si el sitio no tiene HTTPS.
    pub https_first: bool,
    /// Rechaza los pedidos de notificaciones de los sitios sin preguntar.
    pub block_notifications: bool,
    /// API local para apps de la PC: WebSocket en localhost, cada app con permiso.
    pub api_enabled: bool,
    pub api_port: i32,
    /// Motor de repuesto: una vista ya creada y sin página para que Ctrl+T salga al instante.
    pub prewarm_tab: bool,
    /// Extensión "Traductor de reuniones". Apagada, ninguna pestaña entra en modo reunión.
    pub traductor_reuniones: bool,
    /// Modo reunión automático en Meet, Teams web, Zoom web, Whereby y Jitsi.
    pub auto_meeting: bool,
    /// Traductor incorporado (español → inglés) en el modo reunión.
    pub voz_enabled: bool,
    /// Voz inglesa neuronal; apagada se usa la voz de Windows.
    pub voz_natural: bool,
    /// El traductor anota los nombres propios y siglas que usás (nunca en ventanas privadas).
    pub voz_aprende: bool,
    /// Intérprete: modelo de lenguaje chico y local que dice en inglés lo que querés decir.
    pub voz_interprete: bool,
    /// El traductor también escucha lo que dicen los demás (contexto del intérprete).
    pub voz_escucha: bool,
    /// Al terminar cada reunión se anotan las expresiones en inglés que usaron los demás.
    pub voz_expresiones: bool,
    /// Sincronización con la cuenta: qué se lleva esta PC.
    pub sync_bookmarks: bool,
    pub sync_history: bool,
    pub sync_settings: bool,
    /// Cuándo cambió por última vez algún ajuste de los que se sincronizan (lo estampa `save`). `None` en una PC
    /// nueva: ahí ganan los ajustes de la cuenta.
    #[serde(with = "dates::option")]
    pub updated_utc: Option<DateTime<Utc>>,

    /// Los ajustes sincronizables tal como se guardaron o cargaron por última vez (para saber si cambiaron).
    #[serde(skip)]
    saved_sync_json: Option<String>,
    /// Avisos de `save` (el evento `Saved` de C#): se guardó un cambio hecho en esta PC.
    #[serde(skip)]
    saved: SavedHandlers,
}

/// Los que escuchan `Saved`. No se clonan ni se muestran.
#[derive(Default)]
struct SavedHandlers(Vec<Box<dyn FnMut() + Send>>);

impl fmt::Debug for SavedHandlers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} handlers", self.0.len())
    }
}

/// null de JSON → valor por defecto (C# deja el null y después `Sanitize` lo arregla).
fn null_default<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            ram_budget_mb: 1024,
            suspend_after_seconds: 60,
            discard_after_minutes: 15,
            focus_lost_seconds: 10,
            budget_keep_recent_tabs: 2,
            budget_keep_recent_minutes: 3,
            blocking_enabled: true,
            search_url: "https://www.google.com/search?q=".into(),
            allow_sites: Vec::new(),
            browser_arguments: "--process-per-site".into(),
            https_first: true,
            block_notifications: true,
            api_enabled: true,
            api_port: 47800,
            prewarm_tab: true,
            traductor_reuniones: true,
            auto_meeting: true,
            voz_enabled: true,
            voz_natural: true,
            voz_aprende: true,
            voz_interprete: true,
            voz_escucha: true,
            voz_expresiones: true,
            sync_bookmarks: true,
            sync_history: true,
            sync_settings: true,
            updated_utc: None,
            saved_sync_json: None,
            saved: SavedHandlers::default(),
        }
    }
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_json(false))
    }
}

impl Clone for Settings {
    /// Copia los valores; los avisos de `Saved` no se copian.
    fn clone(&self) -> Self {
        let mut s = Settings::from_object(self.to_object()).unwrap_or_default();
        s.saved_sync_json = self.saved_sync_json.clone();
        s
    }
}

impl Settings {
    pub fn new() -> Self {
        Self::default()
    }

    /// Se suscribe al aviso de guardado (`Saved` de C#).
    pub fn on_saved(&mut self, f: impl FnMut() + Send + 'static) {
        self.saved.0.push(Box::new(f));
    }

    pub fn is_allowed(&self, host: Option<&str>) -> bool {
        match host {
            Some(h) if !h.is_empty() => self.allow_sites.iter().any(|s| eq_ignore_case(s, h)),
            _ => false,
        }
    }

    /// Alterna el permiso del sitio. Devuelve true si quedó permitido.
    pub fn toggle_allowed(&mut self, host: &str) -> bool {
        let before = self.allow_sites.len();
        self.allow_sites.retain(|h| !eq_ignore_case(h, host));
        if self.allow_sites.len() != before {
            return false;
        }
        self.allow_sites.push(host.to_lowercase());
        true
    }

    /// Vuelve todos los ajustes a los de fábrica (no toca `updated_utc`: lo estampa el próximo `save`).
    pub fn reset_to_defaults(&mut self) {
        let d = Settings::default();
        let keep = self.updated_utc;
        let saved = std::mem::take(&mut self.saved);
        let sync = self.saved_sync_json.take();
        *self = d;
        self.updated_utc = keep;
        self.saved = saved;
        self.saved_sync_json = sync;
    }

    /// Los ajustes que viajan con la cuenta (todos menos `MACHINE_ONLY`), con los nombres de settings.json.
    pub fn to_sync_json(&self) -> Map<String, Value> {
        let mut o = self.to_object();
        o.retain(|k, _| !MACHINE_ONLY.contains(&k.as_str()));
        o
    }

    /// Aplica ajustes que vinieron de la cuenta con su fecha. Las claves de esta PC, las desconocidas y los valores
    /// inválidos se ignoran; lo que falta queda como está.
    pub fn apply_sync_json(&mut self, settings: &Map<String, Value>, updated_utc: Option<DateTime<Utc>>) {
        let mut current = self.to_object();
        let synced: Vec<String> = current.keys().filter(|k| !MACHINE_ONLY.contains(&k.as_str())).cloned().collect();
        for key in synced {
            let Some(node) = settings.get(&key) else { continue };
            if node.is_null() {
                continue; // C#: null en una referencia no se aplica; en un valor es inválido
            }
            let old = current.insert(key.clone(), node.clone());
            if Settings::from_object(current.clone()).is_err() {
                if let Some(old) = old {
                    current.insert(key, old);
                }
            }
        }
        if let Ok(mut s) = Settings::from_object(current) {
            s.saved = std::mem::take(&mut self.saved);
            *self = s;
        }
        self.sanitize();
        self.updated_utc = updated_utc;
        self.saved_sync_json = Some(Value::Object(self.to_sync_json()).to_string());
    }

    /// Guarda un cambio hecho en esta PC: si cambió algún ajuste sincronizable, estampa `updated_utc` con la hora
    /// actual; avisa a los suscriptos de `on_saved`.
    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        self.save_at(path, Utc::now())
    }

    /// Igual que `save` con la hora explícita.
    pub fn save_at(&mut self, path: &Path, now: DateTime<Utc>) -> std::io::Result<()> {
        let synced = Value::Object(self.to_sync_json()).to_string();
        if self.saved_sync_json.as_deref() != Some(synced.as_str()) {
            self.updated_utc = Some(dates::truncate(now));
        }
        self.saved_sync_json = Some(synced);
        self.write(path)?;
        for f in &mut self.saved.0 {
            f();
        }
        Ok(())
    }

    /// Guarda lo que dejó la sincronización: no estampa la fecha ni avisa.
    pub fn save_from_sync(&self, path: &Path) -> std::io::Result<()> {
        self.write(path)
    }

    fn write(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(path, self.to_json(true))
    }

    /// El JSON tal como lo escribe C# (`indented` = `WriteIndented`).
    pub fn to_json(&self, indented: bool) -> String {
        net_json::to_string(&Value::Object(self.to_object()), indented, net_json::Escaping::Default)
    }

    /// Lee settings.json; si no existe lo crea. JSON roto o de tipos equivocados → valores de fábrica.
    pub fn load_or_create(path: &Path) -> Settings {
        let exists = path.exists();
        let mut s = if exists { Settings::parse(&fs::read_to_string(path).unwrap_or_default()) } else { Settings::default() };
        s.sanitize();
        let synced = Value::Object(s.to_sync_json()).to_string();
        s.saved_sync_json = Some(synced.clone());
        if !exists {
            let _ = s.write(path); // PC nueva: sin fecha, así ganan los ajustes de la cuenta
        } else if s.updated_utc.is_none() && synced != Value::Object(Settings::default().to_sync_json()).to_string() {
            // settings.json de antes de la 0.10 (sin fecha) con cambios: cuentan desde la última vez que se escribió.
            if let Ok(t) = fs::metadata(path).and_then(|m| m.modified()) {
                s.updated_utc = Some(dates::truncate(t.into()));
            }
        }
        s
    }

    /// Lee el JSON de settings.json como C#: claves desconocidas ignoradas, la última clave repetida gana, cualquier
    /// error → valores de fábrica (sin sanear).
    pub fn parse(json: &str) -> Settings {
        match serde_json::from_str::<Value>(json) {
            Ok(Value::Object(o)) => Settings::from_object(o).unwrap_or_default(),
            _ => Settings::default(), // C#: el literal null da new(); otro tipo es JsonException
        }
    }

    fn from_object(o: Map<String, Value>) -> Result<Settings, serde_json::Error> {
        serde_json::from_value(Value::Object(o))
    }

    fn to_object(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(o)) => o,
            _ => Map::new(),
        }
    }

    fn sanitize(&mut self) {
        let d = Settings::default();
        if self.ram_budget_mb < 128 {
            self.ram_budget_mb = d.ram_budget_mb;
        }
        if self.suspend_after_seconds < 1 {
            self.suspend_after_seconds = d.suspend_after_seconds;
        }
        if self.discard_after_minutes < 1 {
            self.discard_after_minutes = d.discard_after_minutes;
        }
        if self.focus_lost_seconds < 0 {
            self.focus_lost_seconds = d.focus_lost_seconds;
        }
        if self.budget_keep_recent_minutes < 0 {
            self.budget_keep_recent_minutes = d.budget_keep_recent_minutes;
        }
        if self.budget_keep_recent_tabs < 0 {
            self.budget_keep_recent_tabs = d.budget_keep_recent_tabs;
        }
        if self.search_url.trim().is_empty() {
            self.search_url = d.search_url;
        }
        if !(1024..=65535).contains(&self.api_port) {
            self.api_port = d.api_port;
        }
    }
}

/// Comparación sin mayúsculas como `OrdinalIgnoreCase`.
fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.to_uppercase() == b.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn dir() -> std::path::PathBuf {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).unwrap();
        let d = std::env::temp_dir().join(format!("astro-settings-{}", u64::from_le_bytes(b)));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn corrupt_or_invalid_values_fall_back_to_defaults() {
        let path = dir().join("settings.json");
        fs::write(&path, r#"{"RamBudgetMb": 5, "SuspendAfterSeconds": 30, "SearchUrl": ""}"#).unwrap();
        let s = Settings::load_or_create(&path);
        assert_eq!(1024, s.ram_budget_mb);
        assert_eq!(30, s.suspend_after_seconds);
        assert!(s.search_url.starts_with("https://"));

        fs::write(&path, "{ roto").unwrap();
        assert_eq!(60, Settings::load_or_create(&path).suspend_after_seconds);
    }

    #[test]
    fn allow_toggle_is_case_insensitive_and_persists() {
        let path = dir().join("settings.json");
        let mut s = Settings::load_or_create(&path);
        assert!(s.toggle_allowed("Example.com"));
        s.save(&path).unwrap();
        let mut reloaded = Settings::load_or_create(&path);
        assert!(reloaded.is_allowed(Some("example.COM")));
        assert!(!reloaded.toggle_allowed("EXAMPLE.com"));
        assert!(!reloaded.is_allowed(Some("example.com")));
    }

    #[test]
    fn sync_json_leaves_out_machine_settings() {
        let json = Settings::default().to_sync_json();
        assert!(json.contains_key("SearchUrl"));
        assert!(json.contains_key("AllowSites"));
        for key in MACHINE_ONLY {
            assert!(!json.contains_key(*key), "{key}");
        }
    }

    #[test]
    fn apply_ignores_machine_keys_unknown_keys_and_bad_values() {
        let mut s = Settings::default();
        let t = Utc.with_ymd_and_hms(2026, 11, 29, 0, 0, 0).unwrap();
        let json = serde_json::json!({
            "SearchUrl": "https://duckduckgo.com/?q=",
            "AllowSites": ["a.com"],
            "HttpsFirst": "no es bool",
            "ApiPort": 9999,
            "SyncHistory": false,
            "Inventado": 1,
        });
        s.apply_sync_json(json.as_object().unwrap(), Some(t));
        assert_eq!("https://duckduckgo.com/?q=", s.search_url);
        assert_eq!(vec!["a.com".to_string()], s.allow_sites);
        assert!(s.https_first);
        assert_eq!(47800, s.api_port);
        assert!(s.sync_history);
        assert_eq!(Some(t), s.updated_utc);
    }

    #[test]
    fn new_pc_has_no_date_and_save_stamps_only_synced_changes() {
        let path = dir().join("settings.json");
        let mut s = Settings::load_or_create(&path);
        assert!(s.updated_utc.is_none());
        assert!(Settings::load_or_create(&path).updated_utc.is_none());

        let saved = Arc::new(AtomicUsize::new(0));
        let c = saved.clone();
        s.on_saved(move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
        s.sync_history = false; // propio de esta PC: no cambia la fecha
        s.save(&path).unwrap();
        assert!(s.updated_utc.is_none());
        assert_eq!(1, saved.load(Ordering::SeqCst));

        s.block_notifications = false;
        s.save(&path).unwrap();
        assert!(s.updated_utc.is_some());
        let reloaded = Settings::load_or_create(&path);
        assert_eq!(s.updated_utc, reloaded.updated_utc);
        assert!(!reloaded.sync_history);

        s.save_from_sync(&path).unwrap();
        assert_eq!(2, saved.load(Ordering::SeqCst));
    }

    #[test]
    fn old_settings_file_with_changes_dates_from_its_last_write() {
        let path = dir().join("settings.json");
        fs::write(&path, r#"{"SearchUrl": "https://duckduckgo.com/?q="}"#).unwrap();
        let written = Utc.with_ymd_and_hms(2026, 10, 1, 8, 0, 0).unwrap();
        fs::File::options().write(true).open(&path).unwrap().set_modified(written.into()).unwrap();
        assert_eq!(Some(written), Settings::load_or_create(&path).updated_utc);

        fs::write(&path, "{}").unwrap(); // de fábrica: sin fecha, gana la cuenta
        assert!(Settings::load_or_create(&path).updated_utc.is_none());
    }

    #[test]
    fn reset_to_defaults_restores_everything_but_the_date() {
        let epoch = DateTime::<Utc>::UNIX_EPOCH;
        let mut s = Settings {
            search_url: "x".into(),
            sync_bookmarks: false,
            ram_budget_mb: 4096,
            updated_utc: Some(epoch),
            ..Default::default()
        };
        s.allow_sites.push("a.com".into());
        s.reset_to_defaults();
        assert_eq!(Settings::default().search_url, s.search_url);
        assert!(s.sync_bookmarks);
        assert_eq!(1024, s.ram_budget_mb);
        assert!(s.allow_sites.is_empty());
        assert_eq!(Some(epoch), s.updated_utc);
    }

    #[test]
    fn nulls_and_wrong_types_behave_like_csharp() {
        let s = Settings::parse(r#"{"SearchUrl":null,"BrowserArguments":null,"AllowSites":null,"X":{"a":1}}"#);
        assert_eq!("", s.browser_arguments);
        assert!(s.allow_sites.is_empty());
        // Tipo equivocado: todo el archivo vuelve a fábrica.
        let s = Settings::parse(r#"{"SuspendAfterSeconds":30,"HttpsFirst":1}"#);
        assert_eq!(60, s.suspend_after_seconds);
        // Clave repetida: gana la última.
        assert_eq!(30, Settings::parse(r#"{"SuspendAfterSeconds":5,"SuspendAfterSeconds":30}"#).suspend_after_seconds);
    }

    /// settings.json tal como lo escribe C# (WriteIndented, encoder por defecto) → cargar → guardar → mismos bytes.
    #[test]
    fn file_roundtrip_matches_csharp() {
        let csharp = r#"{
  "RamBudgetMb": 2048,
  "SuspendAfterSeconds": 60,
  "DiscardAfterMinutes": 15,
  "FocusLostSeconds": 10,
  "BudgetKeepRecentTabs": 2,
  "BudgetKeepRecentMinutes": 3,
  "BlockingEnabled": true,
  "SearchUrl": "https://duckduckgo.com/?q=",
  "AllowSites": [
    "a.com",
    "espa\u00F1a.es"
  ],
  "BrowserArguments": "--process-per-site",
  "HttpsFirst": true,
  "BlockNotifications": false,
  "ApiEnabled": true,
  "ApiPort": 47800,
  "PrewarmTab": true,
  "TraductorReuniones": true,
  "AutoMeeting": true,
  "VozEnabled": true,
  "VozNatural": true,
  "VozAprende": true,
  "VozInterprete": true,
  "VozEscucha": true,
  "VozExpresiones": true,
  "SyncBookmarks": true,
  "SyncHistory": true,
  "SyncSettings": true,
  "UpdatedUtc": "2026-11-29T09:00:00.1234567Z"
}"#
        .replace('\n', if cfg!(windows) { "\r\n" } else { "\n" });
        let path = dir().join("settings.json");
        fs::write(&path, &csharp).unwrap();
        let s = Settings::load_or_create(&path);
        assert_eq!("espa\u{f1}a.es", s.allow_sites[1]);
        s.save_from_sync(&path).unwrap();
        assert_eq!(csharp, fs::read_to_string(&path).unwrap());

        let empty = Settings { allow_sites: vec![], ..Default::default() }.to_json(true);
        assert!(empty.contains(r#""AllowSites": [],"#));
        assert!(empty.contains(r#""UpdatedUtc": null"#));
    }
}
