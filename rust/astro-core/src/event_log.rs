//! Log JSONL con el mismo formato que tools/metrics (metrics/events.py), igual que el `EventLog` de C#:
//! `{"type":"event","name":...,"ts":epoch_s}`, `{"type":"span","name":...,"duration_ms":...,"ok":...,"ts":...}`.
//! Se lee con: `python -m metrics report <archivo>`.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use chrono::Utc;
use serde_json::{Map, Value};

use crate::net_json;

#[cfg(windows)]
const NL: &str = "\r\n";
#[cfg(not(windows))]
const NL: &str = "\n";

#[derive(Debug)]
pub struct EventLog {
    writer: Option<Mutex<File>>,
    path: Option<PathBuf>,
}

impl EventLog {
    /// Abre (o crea) el log para agregar líneas.
    pub fn new(path: impl AsRef<Path>) -> std::io::Result<EventLog> {
        let path = path.as_ref().to_path_buf();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(EventLog { writer: Some(Mutex::new(file)), path: Some(path) })
    }

    /// Log que no escribe nada: lo usa la ventana privada, que no deja actividad en disco.
    pub fn off() -> EventLog {
        EventLog { writer: None, path: None }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Escribe un registro; si no trae `ts` se agrega al final (segundos epoch con milisegundos).
    pub fn write(&self, mut record: Map<String, Value>) {
        let Some(w) = &self.writer else { return };
        if !record.contains_key("ts") {
            let ts = Utc::now().timestamp_millis() as f64 / 1000.0;
            record.insert("ts".into(), Value::from(ts));
        }
        let line = format_line(&record);
        if let Ok(mut f) = w.lock() {
            let _ = f.write_all(line.as_bytes()); // como C#: un log que falla no corta la app
        }
    }

    pub fn event(&self, name: &str, fields: &[(&str, Value)]) {
        let mut r = Map::new();
        r.insert("type".into(), "event".into());
        r.insert("name".into(), name.into());
        for (k, v) in fields {
            r.insert((*k).into(), v.clone());
        }
        self.write(r);
    }

    pub fn start_span(&self, name: &str, fields: &[(&str, Value)]) -> Span<'_> {
        Span {
            log: self,
            name: name.to_string(),
            fields: fields.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            t0: Instant::now(),
            done: false,
        }
    }
}

/// La línea JSONL (con salto de línea del sistema) tal como la escribe C#.
pub fn format_line(record: &Map<String, Value>) -> String {
    let mut s = net_json::to_string(&Value::Object(record.clone()), false, net_json::Escaping::Default);
    s.push_str(NL);
    s
}

pub struct Span<'a> {
    log: &'a EventLog,
    name: String,
    fields: Vec<(String, Value)>,
    t0: Instant,
    done: bool,
}

impl Span<'_> {
    /// Cierra el span (sólo la primera vez cuenta).
    pub fn end(&mut self, ok: bool) {
        if self.done {
            return;
        }
        self.done = true;
        let ms = self.t0.elapsed().as_secs_f64() * 1000.0;
        // Math.Round de .NET redondea al par.
        let ms = (ms * 100.0).round_ties_even() / 100.0;
        let mut r = Map::new();
        r.insert("type".into(), "span".into());
        r.insert("name".into(), self.name.clone().into());
        r.insert("duration_ms".into(), Value::from(ms));
        r.insert("ok".into(), ok.into());
        for (k, v) in &self.fields {
            r.insert(k.clone(), v.clone());
        }
        self.log.write(r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn path() -> PathBuf {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).unwrap();
        std::env::temp_dir().join(format!("astro-log-{}", u64::from_le_bytes(b))).join("events.jsonl")
    }

    #[test]
    fn writes_event_and_span_lines_like_csharp() {
        let p = path();
        let log = EventLog::new(&p).unwrap();
        log.event("tab_open", &[("url", json!("https://a/?x=1&y=<2>")), ("n", json!(3))]);
        let mut s = log.start_span("load", &[("host", json!("a"))]);
        s.end(false);
        s.end(true); // no escribe de nuevo
        drop(log);
        let text = fs::read_to_string(&p).unwrap();
        let lines: Vec<&str> = text.split(NL).filter(|l| !l.is_empty()).collect();
        assert_eq!(2, lines.len());
        assert!(lines[0].starts_with(r#"{"type":"event","name":"tab_open","url":"https://a/?x=1\u0026y=\u003C2\u003E","n":3,"ts":"#));
        assert!(lines[1].starts_with(r#"{"type":"span","name":"load","duration_ms":"#));
        assert!(lines[1].contains(r#","ok":false,"host":"a","ts":"#));
        let v: Value = serde_json::from_str(lines[1]).unwrap();
        assert!(v["ts"].as_f64().unwrap() > 1.7e9);
    }

    #[test]
    fn off_writes_nothing() {
        let log = EventLog::off();
        log.event("x", &[]);
        assert!(log.path().is_none());
    }

    /// Línea tal como la escribe C# → leer → volver a escribir → mismos bytes.
    #[test]
    fn line_roundtrip_matches_csharp() {
        for csharp in [
            r#"{"type":"event","name":"wake","tab":3,"ts":1764417600.123}"#,
            r#"{"type":"span","name":"load","duration_ms":12.5,"ok":true,"ts":1764417600}"#,
            r#"{"type":"sample","name":"mem","value":0.1,"big":1E+20,"ts":1764417600.5}"#,
        ] {
            let m: Map<String, Value> = serde_json::from_str(csharp).unwrap();
            assert_eq!(format!("{csharp}{NL}"), format_line(&m));
        }
    }
}
