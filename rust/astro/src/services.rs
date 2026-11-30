//! Estado compartido por todas las ventanas (la normal y las privadas), como `AppServices` de C#. Todo en el hilo de la
//! interfaz: `RefCell` y préstamos cortos.

use std::cell::{Cell, RefCell};
use std::sync::{LazyLock, OnceLock};
use std::collections::HashSet;

use astro_core::block_list::BlockList;
use astro_core::browser_data::BrowserData;
use astro_core::event_log::EventLog;
use astro_core::paths::AppPaths;
use astro_core::settings::Settings;
use serde_json::{Value, json};

/// Prefijo de los perfiles de WebView2 de las ventanas privadas (`AppPaths.PrivateProfilePrefix`).
pub const PRIVATE_PROFILE_PREFIX: &str = "Privada-";

static OFF: LazyLock<EventLog> = LazyLock::new(EventLog::off);
/// El log de la sesión: uno por proceso, abierto una sola vez.
static LOG: OnceLock<EventLog> = OnceLock::new();

pub struct AppServices {
    pub paths: AppPaths,
    pub settings: RefCell<Settings>,
    /// Favoritos e historial. Las ventanas privadas no los leen ni los escriben.
    pub data: RefCell<BrowserData>,
    pub block_list: BlockList,
    /// Hosts sin HTTPS detectados en esta corrida por las ventanas normales.
    pub http_exempt: RefCell<HashSet<String>>,
    /// Prueba oculta: las ventanas nacen fuera de pantalla y sin foco.
    pub automation: bool,
    pub private_profile: RefCell<String>,
    pub normal_window_opened: Cell<bool>,
    pub private_window_opened: Cell<bool>,
    /// Argumentos con los que arrancó el motor: todas las ventanas comparten el proceso de WebView2.
    pub engine_arguments: String,
}

impl AppServices {
    pub fn new(paths: AppPaths, automation: bool) -> AppServices {
        let settings = Settings::load_or_create(&paths.settings());
        let data = BrowserData::load(&paths.data()).unwrap_or_default();
        let block_file = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("blocklist.txt")));
        let block_list = block_file
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|t| BlockList::parse(&t))
            .unwrap_or_else(|| BlockList::new(Vec::<String>::new()));
        let engine_arguments = settings.browser_arguments.clone();
        AppServices {
            paths,
            settings: RefCell::new(settings),
            data: RefCell::new(data),
            block_list,
            http_exempt: RefCell::new(HashSet::new()),
            automation,
            private_profile: RefCell::new(new_private_profile_name()),
            normal_window_opened: Cell::new(false),
            private_window_opened: Cell::new(false),
            engine_arguments,
        }
    }

    /// El log se abre recién con la primera ventana normal (o con `--automation`): una corrida sólo privada no deja
    /// archivo. Mismo nombre y primer registro que la versión C#, así `tools/metrics` lee los dos.
    pub fn ensure_log(&self) {
        if LOG.get().is_some() {
            return;
        }
        let name = format!("session-{}.jsonl", chrono::Local::now().format("%Y%m%d-%H%M%S"));
        let Ok(log) = EventLog::new(self.paths.logs().join(name)) else { return };
        let log = LOG.get_or_init(|| log);
        let s = self.settings.borrow();
        log.event(
            "record_start",
            &[
                ("app", json!("navegador")),
                ("version", json!(format!("{}-rust", astro_core::version()))),
                ("ram_budget_mb", json!(s.ram_budget_mb)),
                ("suspend_after_s", json!(s.suspend_after_seconds)),
                ("discard_after_min", json!(s.discard_after_minutes)),
                ("focus_lost_s", json!(s.focus_lost_seconds)),
                ("https_first", json!(s.https_first)),
                ("block_notifications", json!(s.block_notifications)),
            ],
        );
    }

    pub fn log(&self) -> &'static EventLog {
        LOG.get().unwrap_or(&OFF)
    }

    pub fn event(&self, name: &str, fields: &[(&str, Value)]) {
        self.log().event(name, fields);
    }

    /// Guarda favoritos e historial.
    pub fn save_data(&self) {
        if let Err(e) = self.data.borrow().save(&self.paths.data()) {
            self.event("error", &[("where", json!("save_data")), ("message", json!(e.to_string()))]);
        }
    }

    pub fn save_settings(&self) {
        if let Err(e) = self.settings.borrow_mut().save(&self.paths.settings()) {
            self.event("error", &[("where", json!("save_settings")), ("message", json!(e.to_string()))]);
        }
    }

    pub fn retire_private_profile(&self) {
        *self.private_profile.borrow_mut() = new_private_profile_name();
    }

    /// Carpetas de perfiles privados que hayan quedado (WebView2 las crea en `EBWebView\WV2Profile_<nombre>`).
    pub fn delete_private_profiles(&self, attempts: u32) {
        let root = self.paths.web_view_data().join("EBWebView");
        let prefix = format!("WV2Profile_{}", PRIVATE_PROFILE_PREFIX.to_lowercase());
        let Ok(entries) = std::fs::read_dir(&root) else { return };
        for e in entries.flatten() {
            if !e.file_name().to_string_lossy().starts_with(&prefix) {
                continue;
            }
            for i in 1..=attempts.max(1) {
                match std::fs::remove_dir_all(e.path()) {
                    Ok(()) => break,
                    Err(_) if i < attempts => std::thread::sleep(std::time::Duration::from_millis(300)),
                    Err(err) => self.event(
                        "error",
                        &[("where", json!("delete_private_profile")), ("message", json!(err.to_string())), ("attempts", json!(i))],
                    ),
                }
            }
        }
    }
}

/// Log apagado (ventanas privadas).
pub fn off_log() -> &'static EventLog {
    &OFF
}

fn new_private_profile_name() -> String {
    format!("{PRIVATE_PROFILE_PREFIX}{}", &astro_core::snapshot_files::new_name()[..12])
}
