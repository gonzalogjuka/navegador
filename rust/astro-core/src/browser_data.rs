//! Favoritos e historial locales (`data.json`), el mismo archivo que escribe la versión C# (`BrowserData.cs`).
//!
//! El historial guarda una entrada por URL (normalizada) y se recorta a [`MAX_HISTORY`] entradas (las visitadas hace
//! más tiempo se van primero). Sólo http/https.
//!
//! Formato: el de System.Text.Json con las opciones por defecto, compacto y con los nombres en PascalCase. Para que
//! los dos programas escriban los mismos bytes se respeta también su escape de texto ([`crate::net_json`]) y su forma
//! de escribir fechas: con `Z` las que son UTC y sin `Z` la fecha por defecto de .NET (`0001-01-01T00:00:00`), que es
//! la que queda cuando falta el campo en un `data.json` viejo.

use std::io;
use std::path::Path;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::net_json;
use crate::sync::dates;
use crate::sync::merge::normalize_url;

/// Máximo de entradas del historial.
pub const MAX_HISTORY: usize = 2000;
/// Las lápidas de favoritos se olvidan a los 90 días (acá y en la cuenta).
pub const TOMBSTONE_LIFETIME_DAYS: i64 = 90;

/// `default(DateTime)` de .NET: 0001-01-01T00:00:00. Es lo que vale `AddedUtc` en un data.json anterior a la 0.10.
pub fn net_default_date() -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(1, 1, 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|d| d.and_utc())
        .unwrap_or(DateTime::<Utc>::MIN_UTC)
}

/// Favorito. `added_utc` es cuándo se agregó; en un data.json anterior a la 0.10 falta y queda en
/// [`net_default_date`]: cuenta como muy viejo pero válido (la sincronización lo conserva salvo que otra PC lo haya
/// quitado).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Bookmark {
    pub url: String,
    pub title: String,
    #[serde(with = "net_date")]
    pub added_utc: DateTime<Utc>,
}

/// Lápida de un favorito quitado: la sincronización la necesita para que las otras PCs también lo quiten.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct RemovedBookmark {
    pub url: String,
    #[serde(with = "net_date")]
    pub removed_utc: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    #[serde(with = "net_date")]
    pub last_visit_utc: DateTime<Utc>,
    pub visits: i32,
}

/// Favoritos e historial locales (data.json).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct BrowserData {
    pub bookmarks: Vec<Bookmark>,
    /// Favoritos quitados en los últimos 90 días (url normalizada y cuándo).
    pub removed_bookmarks: Vec<RemovedBookmark>,
    pub history: Vec<HistoryEntry>,
    /// Último "Borrar datos de navegación": la sincronización no vuelve a bajar lo visitado antes.
    #[serde(with = "net_date::option")]
    pub history_cleared_utc: Option<DateTime<Utc>>,
}

/// Sólo se guardan direcciones web.
pub fn is_recordable(url: &str) -> bool {
    starts_with_ignore_ascii_case(url, "https://") || starts_with_ignore_ascii_case(url, "http://")
}

fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix))
}

/// "https://a.com" y "https://a.com/" son la misma página (igual que `Uri.AbsoluteUri`; si no se puede leer como
/// dirección web queda como vino).
pub fn normalize(url: &str) -> String {
    normalize_url(url).unwrap_or_else(|| url.to_string())
}

/// `string.IsNullOrWhiteSpace` de .NET.
pub(crate) fn is_blank(s: &str) -> bool {
    s.chars().all(char::is_whitespace)
}

impl BrowserData {
    pub fn is_bookmarked(&self, url: &str) -> bool {
        let n = normalize(url);
        self.bookmarks.iter().any(|b| b.url == n)
    }

    /// Agrega o quita el favorito. Devuelve true si quedó agregado.
    pub fn toggle_bookmark(&mut self, url: &str, title: &str, now: DateTime<Utc>) -> bool {
        if self.remove_bookmark(url, now) {
            return false;
        }
        self.add_bookmark(url, Some(title), now)
    }

    /// Agrega el favorito (o le cambia el título si ya estaba) y borra su lápida. Devuelve true si cambió algo;
    /// false si la dirección no es http/https o ya estaba igual.
    pub fn add_bookmark(&mut self, url: &str, title: Option<&str>, now: DateTime<Utc>) -> bool {
        let url = normalize(url);
        if !is_recordable(&url) {
            return false;
        }
        let now = dates::truncate(now);
        let title = match title {
            Some(t) if !is_blank(t) => t.to_string(),
            _ => url.clone(),
        };
        if let Some(b) = self.bookmarks.iter_mut().find(|b| b.url == url) {
            if b.title == title {
                return false;
            }
            b.title = title;
            b.added_utc = now;
            return true;
        }
        self.removed_bookmarks.retain(|r| r.url != url);
        self.bookmarks.push(Bookmark { url, title, added_utc: now });
        true
    }

    /// Quita el favorito y deja su lápida. Devuelve true si estaba.
    pub fn remove_bookmark(&mut self, url: &str, now: DateTime<Utc>) -> bool {
        let url = normalize(url);
        let before = self.bookmarks.len();
        self.bookmarks.retain(|b| b.url != url);
        if self.bookmarks.len() == before {
            return false;
        }
        let now = dates::truncate(now);
        let cutoff = now - Duration::days(TOMBSTONE_LIFETIME_DAYS);
        self.removed_bookmarks.retain(|r| r.url != url && r.removed_utc >= cutoff);
        self.removed_bookmarks.push(RemovedBookmark { url, removed_utc: now });
        true
    }

    pub fn add_visit(&mut self, url: &str, title: &str, now: DateTime<Utc>) {
        if !is_recordable(url) {
            return;
        }
        let url = normalize(url);
        let i = match self.history.iter().position(|h| h.url == url) {
            Some(i) => i,
            None => {
                self.history.push(HistoryEntry { url, title: String::new(), last_visit_utc: net_default_date(), visits: 0 });
                self.history.len() - 1
            }
        };
        let e = &mut self.history[i];
        e.visits += 1;
        e.last_visit_utc = dates::truncate(now);
        if !is_blank(title) {
            e.title = title.to_string();
        }
        if self.history.len() > MAX_HISTORY {
            self.history.sort_by(|a, b| b.last_visit_utc.cmp(&a.last_visit_utc));
            self.history.truncate(MAX_HISTORY);
        }
    }

    pub fn update_title(&mut self, url: &str, title: &str) {
        if is_blank(title) {
            return;
        }
        let url = normalize(url);
        if let Some(e) = self.history.iter_mut().find(|h| h.url == url) {
            e.title = title.to_string();
        }
    }

    /// Las `count` visitadas más recientemente (a igual fecha, en el orden en que están).
    pub fn recent(&self, count: usize) -> Vec<&HistoryEntry> {
        let mut all: Vec<&HistoryEntry> = self.history.iter().collect();
        all.sort_by(|a, b| b.last_visit_utc.cmp(&a.last_visit_utc));
        all.truncate(count);
        all
    }

    /// Borra el historial y anota cuándo, para que la sincronización lo borre también en la cuenta.
    pub fn clear_history(&mut self, now: DateTime<Utc>) {
        self.history.clear();
        self.history_cleared_utc = Some(dates::truncate(now));
    }

    /// Lee data.json. Si no existe o el JSON está roto devuelve datos vacíos (como C#); sólo un error al leer el
    /// archivo se informa.
    pub fn load(path: &Path) -> io::Result<BrowserData> {
        if !path.is_file() {
            return Ok(BrowserData::default());
        }
        let bytes = std::fs::read(path)?;
        Ok(Self::from_json(&String::from_utf8_lossy(&bytes)))
    }

    /// Interpreta el contenido de data.json con las mismas tolerancias que C#: JSON inválido = vacío, listas en null =
    /// vacías y se descartan los elementos null o sin URL.
    pub fn from_json(text: &str) -> BrowserData {
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        let raw = match serde_json::from_str::<Option<RawData>>(text) {
            Ok(Some(r)) => r,
            _ => return BrowserData::default(),
        };
        let bookmarks = raw
            .bookmarks
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .filter_map(|b| match b.url {
                Some(url) if !url.is_empty() => Some(Bookmark { url, title: b.title.unwrap_or_default(), added_utc: b.added_utc }),
                _ => None,
            })
            .collect();
        let removed_bookmarks = raw
            .removed_bookmarks
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .filter_map(|r| match r.url {
                Some(url) if !url.is_empty() => Some(RemovedBookmark { url, removed_utc: r.removed_utc }),
                _ => None,
            })
            .collect();
        let history = raw
            .history
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .filter_map(|h| match h.url {
                Some(url) if !url.is_empty() => Some(HistoryEntry {
                    url,
                    title: h.title.unwrap_or_default(),
                    last_visit_utc: h.last_visit_utc,
                    visits: h.visits,
                }),
                _ => None,
            })
            .collect();
        BrowserData { bookmarks, removed_bookmarks, history, history_cleared_utc: raw.history_cleared_utc }
    }

    /// JSON compacto con los mismos bytes que escribe C#.
    pub fn to_json(&self) -> String {
        net_json::to_string_of(self, false, net_json::Escaping::Default)
    }

    /// Guarda de forma atómica: escribe `<path>.tmp` y lo renombra encima.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        std::fs::write(&tmp, self.to_json())?;
        std::fs::rename(&tmp, path)
    }
}

// Lo que se lee: como System.Text.Json, los campos que faltan quedan en su valor por defecto, los desconocidos se
// ignoran y los textos en null se aceptan (se descartan o quedan vacíos). Una fecha o un número en null, en cambio,
// es un error y deja todo el archivo vacío, igual que en C#.

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawData {
    #[serde(default)]
    bookmarks: Option<Vec<Option<RawBookmark>>>,
    #[serde(default)]
    removed_bookmarks: Option<Vec<Option<RawRemoved>>>,
    #[serde(default)]
    history: Option<Vec<Option<RawHistory>>>,
    #[serde(default, with = "net_date::option")]
    history_cleared_utc: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawBookmark {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default = "net_default_date", with = "net_date")]
    added_utc: DateTime<Utc>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawRemoved {
    #[serde(default)]
    url: Option<String>,
    #[serde(default = "net_default_date", with = "net_date")]
    removed_utc: DateTime<Utc>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawHistory {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default = "net_default_date", with = "net_date")]
    last_visit_utc: DateTime<Utc>,
    #[serde(default)]
    visits: i32,
}

/// Fechas de data.json: las UTC con `Z` (formato "o" de .NET) y la fecha por defecto sin zona, como la escribe
/// System.Text.Json para un `DateTime` sin `Kind`.
mod net_date {
    use chrono::{DateTime, Utc};
    use serde::{Deserializer, Serializer};

    use crate::sync::dates;

    pub(super) fn format(t: &DateTime<Utc>) -> String {
        let s = dates::format(t);
        if *t == super::net_default_date() { s.trim_end_matches('Z').to_string() } else { s }
    }

    pub fn serialize<S: Serializer>(t: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format(t))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
        dates::deserialize(d)
    }

    pub mod option {
        use chrono::{DateTime, Utc};
        use serde::{Deserializer, Serializer};

        use crate::sync::dates;

        pub fn serialize<S: Serializer>(t: &Option<DateTime<Utc>>, s: S) -> Result<S::Ok, S::Error> {
            match t {
                Some(t) => s.serialize_str(&super::format(t)),
                None => s.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateTime<Utc>>, D::Error> {
            dates::option::deserialize(d)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 7, 12, 0, 0).unwrap()
    }

    fn temp_file() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "astro-browser-data-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("data.json")
    }

    #[test]
    fn visits_dedupe_by_url_and_keep_latest_title() {
        let mut d = BrowserData::default();
        d.add_visit("https://a.com/", "A", t0());
        d.add_visit("https://a.com", "", t0() + Duration::minutes(1)); // misma página sin la barra final
        d.update_title("https://A.com", "A nuevo");
        assert_eq!(d.history.len(), 1);
        let e = &d.history[0];
        assert_eq!(e.visits, 2);
        assert_eq!(e.title, "A nuevo");
        assert_eq!(e.last_visit_utc, t0() + Duration::minutes(1));
    }

    #[test]
    fn bookmark_matches_regardless_of_trailing_slash() {
        let mut d = BrowserData::default();
        d.toggle_bookmark("https://a.com", "A", t0());
        assert!(d.is_bookmarked("https://a.com/"));
        assert!(!d.toggle_bookmark("https://a.com/", "A", t0()));
        assert!(d.bookmarks.is_empty());
    }

    #[test]
    fn only_web_urls_are_recorded_or_bookmarked() {
        let mut d = BrowserData::default();
        d.add_visit("about:blank", "x", t0());
        d.add_visit("file:///C:/secret.txt", "x", t0());
        assert!(!d.toggle_bookmark("javascript:alert(1)", "x", t0()));
        assert!(d.history.is_empty());
        assert!(d.bookmarks.is_empty());
    }

    #[test]
    fn history_is_capped_dropping_oldest() {
        let mut d = BrowserData::default();
        for i in 0..=MAX_HISTORY {
            d.add_visit(&format!("https://s{i}.com/"), "", t0() + Duration::seconds(i as i64));
        }
        assert_eq!(d.history.len(), MAX_HISTORY);
        assert!(!d.history.iter().any(|h| h.url == "https://s0.com/"));
        assert_eq!(d.recent(1)[0].url, "https://s2000.com/");
    }

    #[test]
    fn bookmark_toggle_adds_then_removes_and_survives_save() {
        let path = temp_file();
        let mut d = BrowserData::default();
        assert!(d.toggle_bookmark("https://a.com/", "", Utc::now()));
        d.save(&path).unwrap();
        let mut loaded = BrowserData::load(&path).unwrap();
        assert_eq!(loaded.bookmarks.len(), 1);
        assert_eq!(loaded.bookmarks[0].title, "https://a.com/");
        assert_eq!(loaded.bookmarks, d.bookmarks);
        assert!(!loaded.toggle_bookmark("https://a.com/", "A", Utc::now()));
        assert!(loaded.bookmarks.is_empty());
        std::fs::write(&path, "{roto").unwrap();
        assert!(BrowserData::load(&path).unwrap().bookmarks.is_empty());
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn removing_a_bookmark_leaves_a_tombstone_that_readding_clears() {
        let mut d = BrowserData::default();
        assert!(d.add_bookmark("https://a.com", None, t0()));
        assert!(!d.add_bookmark("https://a.com/", Some("https://a.com/"), t0())); // ya estaba igual
        assert!(d.add_bookmark("https://a.com/", Some("A"), t0() + Duration::minutes(1))); // cambio de título
        assert_eq!(
            d.bookmarks,
            vec![Bookmark { url: "https://a.com/".into(), title: "A".into(), added_utc: t0() + Duration::minutes(1) }]
        );

        assert!(d.remove_bookmark("https://a.com", t0() + Duration::minutes(2)));
        assert!(!d.remove_bookmark("https://a.com", t0() + Duration::minutes(3)));
        assert_eq!(
            d.removed_bookmarks,
            vec![RemovedBookmark { url: "https://a.com/".into(), removed_utc: t0() + Duration::minutes(2) }]
        );

        assert!(d.toggle_bookmark("https://a.com/", "A", t0() + Duration::minutes(4)));
        assert!(d.removed_bookmarks.is_empty());
        assert_eq!(d.bookmarks.len(), 1);
        assert_eq!(d.bookmarks[0].added_utc, t0() + Duration::minutes(4));
        assert!(!d.add_bookmark("file:///C:/x.txt", Some("x"), t0()));
    }

    #[test]
    fn old_data_json_without_dates_still_loads_and_clear_is_remembered() {
        let path = temp_file();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"Bookmarks":[{"Url":"https://a.com/","Title":"A"}],"History":[]}"#).unwrap();
        let mut d = BrowserData::load(&path).unwrap();
        assert_eq!(
            d.bookmarks,
            vec![Bookmark { url: "https://a.com/".into(), title: "A".into(), added_utc: net_default_date() }]
        );
        assert!(d.removed_bookmarks.is_empty());
        assert_eq!(d.history_cleared_utc, None);

        d.add_visit("https://b.com/", "B", t0());
        d.clear_history(t0() + Duration::minutes(1));
        d.save(&path).unwrap();
        let loaded = BrowserData::load(&path).unwrap();
        assert!(loaded.history.is_empty());
        assert_eq!(loaded.history_cleared_utc, Some(t0() + Duration::minutes(1)));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            r#"{"Bookmarks":[{"Url":"https://a.com/","Title":"A","AddedUtc":"0001-01-01T00:00:00"}],"RemovedBookmarks":[],"History":[],"HistoryClearedUtc":"2026-11-07T12:01:00Z"}"#
        );
    }

    #[test]
    fn data_json_written_by_csharp_round_trips_byte_for_byte() {
        let csharp = r#"{"Bookmarks":[{"Url":"https://a.com/","Title":"Caf\u00E9 \u0026 \u0022x\u0022 \u003Cb\u003E \u0027\u002B\u0060 \\ \uD83D\uDE00","AddedUtc":"2026-11-07T12:00:00.1234567Z"},{"Url":"https://old.com/","Title":"Old","AddedUtc":"0001-01-01T00:00:00"}],"RemovedBookmarks":[{"Url":"https://b.com/","RemovedUtc":"2026-11-08T00:00:00.5Z"}],"History":[{"Url":"https://c.com/?a=1\u0026b=2","Title":"l\u00EDnea\n\t\u0001\u007F","LastVisitUtc":"2026-11-28T23:13:11.9451571Z","Visits":8}],"HistoryClearedUtc":null}"#;
        let d = BrowserData::from_json(csharp);
        assert_eq!(d.bookmarks[0].title, "Café & \"x\" <b> '+` \\ 😀");
        assert_eq!(d.history[0].url, "https://c.com/?a=1&b=2");
        assert_eq!(d.to_json(), csharp);

        let path = temp_file();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, csharp).unwrap();
        let loaded = BrowserData::load(&path).unwrap();
        loaded.save(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), csharp);
    }

    #[test]
    fn load_cleans_nulls_and_empty_urls_like_csharp() {
        let d = BrowserData::from_json(
            r#"{"Bookmarks":null,"RemovedBookmarks":[null,{"Url":"","RemovedUtc":"2026-11-08T00:00:00Z"}],"History":[{"Url":null},{"Url":"https://x.com/","Title":null,"Extra":1}],"Otro":true}"#,
        );
        assert!(d.bookmarks.is_empty());
        assert!(d.removed_bookmarks.is_empty());
        assert_eq!(d.history.len(), 1);
        assert_eq!(d.history[0].title, "");
        assert_eq!(d.history[0].visits, 0);
        assert_eq!(d.history[0].last_visit_utc, net_default_date());
        // null en la raíz, fecha o número en null, o JSON roto: todo vacío.
        assert_eq!(BrowserData::from_json("null"), BrowserData::default());
        assert_eq!(BrowserData::from_json(r#"{"History":[{"Url":"https://x.com/","Visits":null}]}"#), BrowserData::default());
        assert_eq!(BrowserData::from_json("[]"), BrowserData::default());
        assert!(BrowserData::load(Path::new("Z:/no/existe/data.json")).unwrap().bookmarks.is_empty());
    }

    #[test]
    fn normalize_matches_absolute_uri() {
        assert_eq!(normalize("https://a.com"), "https://a.com/");
        assert_eq!(normalize("HTTPS://A.com"), "https://a.com/");
        assert_eq!(normalize("about:blank"), "about:blank");
        assert!(is_recordable("HTTP://a.com"));
        assert!(!is_recordable("ftp://a.com"));
    }
}
