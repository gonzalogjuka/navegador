//! Reloj de la ventana (cada segundo): medición de memoria y CPU, decisiones de la política de hibernación (bajar
//! memoria, suspender, descartar), tope de RAM, fotos de las pestañas y guardado de la sesión. Equivale a la parte
//! "Hibernación y presupuesto de RAM" de `MainWindow.xaml.cs` y a `MainWindow.Snapshots.cs`.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use astro_core::hibernation::{self, BudgetDiscard, HibernateAction, MemoryReading, PolicyDecision, TabState};
use astro_core::session_store::{SavedSession, SavedTab};
use astro_core::snapshot_files;
use astro_win::process_stats;
use chrono::Utc;
use serde_json::{Map, Value, json};
use slint::SharedString;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::Interface;

use crate::browser::{Browser, defer};
use crate::wv;

const SAMPLE_EVERY_TICKS: u64 = 5;
const SAVE_EVERY_TICKS: u64 = 30;
const SNAPSHOT_EVERY_TICKS: u64 = 20;
const SNAPSHOT_AFTER_LOAD: Duration = Duration::from_secs(2);
const REVEAL_TIMEOUT: Duration = Duration::from_secs(8);

/// ¿La persona dejó algo escrito sin enviar? Campos que editó con texto distinto del inicial, o un aviso de "salir de
/// la página" por propiedad. Si la página no contesta en 1,5 s se la trata como que sí: no se pierde nada por esperar.
const UNSAVED_SCRIPT: &str = r#"(() => {
  const edited = window[Symbol.for('navegador.edited')];
  for (const e of edited || []) {
    if (!e.isConnected || e.disabled || e.readOnly) { edited.delete(e); continue; }
    if (e.isContentEditable ? e.textContent.trim() : (e.value || '').trim() && e.value !== e.defaultValue) return true;
  }
  return typeof window.onbeforeunload === 'function';
})()"#;

pub fn has_unsaved_input(w: &ICoreWebView2, done: impl FnOnce(bool) + 'static) {
    wv::exec_script(w, UNSAVED_SCRIPT, Some(Duration::from_millis(1500)), move |r| done(r.as_deref() != Some("false")));
}

impl Browser {
    pub fn start_tick(&mut self) {
        let me = self.me.clone();
        self.tick.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
            if let Some(b) = me.upgrade()
                && let Ok(mut b) = b.try_borrow_mut()
            {
                b.on_tick();
            }
        });
        // Abierta sin foco (detrás de otra app, o en las pruebas ocultas): la espera de "foco perdido" arranca ya.
        self.check_focus();
        self.sample();
    }

    fn on_tick(&mut self) {
        if self.closing {
            return;
        }
        self.ticks += 1;
        let sampled = self.ticks.is_multiple_of(SAMPLE_EVERY_TICKS);
        self.check_focus();
        if sampled {
            self.sample();
        }
        if self.ticks.is_multiple_of(SAVE_EVERY_TICKS) {
            self.save_session();
        }
        if self.ticks.is_multiple_of(SNAPSHOT_EVERY_TICKS)
            && let Some(t) = self.active_tab()
            && t.sh.internal_page.get().is_none()
            && !t.loading
        {
            let id = t.id;
            self.capture_snapshot(id);
        }
        if self.applying {
            return;
        }
        let now = Utc::now();
        let tabs: Vec<_> = self.tabs.iter().map(|t| t.snapshot(self.active == Some(t.id), now)).collect();
        let decisions = {
            let settings = self.app.settings.borrow();
            hibernation::decide(
                &tabs,
                now,
                &settings,
                self.focus_lost_since,
                if sampled { self.last_memory } else { None },
                self.active_lowered,
                self.last_budget_discard,
            )
        };
        self.decisions_this_tick = decisions.len();
        if decisions.is_empty() {
            self.after_decisions();
            return;
        }
        self.queue.extend(decisions);
        self.applying = true;
        self.apply_next();
    }

    fn after_decisions(&mut self) {
        let focus_lost_secs = self.app.settings.borrow().focus_lost_seconds as i64;
        let triggered = self.focus_lost_since.is_some_and(|s| (Utc::now() - s).num_seconds() >= focus_lost_secs);
        if self.hibernate_done_pending && triggered {
            self.hibernate_done_pending = false;
            let sleeping = self.tabs.iter().filter(|t| t.is_sleeping()).count();
            self.log(
                "hibernate_done",
                &[("tabs", json!(self.tabs.len())), ("sleeping", json!(sleeping)), ("actions", json!(self.decisions_this_tick))],
            );
        }
        self.sync_ui(false);
    }

    /// Aplica las decisiones de a una: suspender y descartar esperan a que la página conteste.
    pub fn apply_next(&mut self) {
        let Some(d) = self.queue.pop_front() else {
            self.applying = false;
            self.after_decisions();
            return;
        };
        let Some(i) = self.index_of(d.tab_id) else { return self.apply_next() };
        let Some(w) = self.tabs[i].webview.clone() else { return self.apply_next() };
        let id = d.tab_id;
        match d.action {
            HibernateAction::LowerMemory => {
                wv::set_memory_low(&w, true);
                self.active_lowered = true;
                self.log("lower_memory", &[("tab_id", json!(id)), ("reason", json!(d.reason))]);
                self.apply_next();
            }
            HibernateAction::Suspend => {
                let mut span = self.span("suspend_tab", &[("tab_id", json!(id)), ("reason", json!(d.reason))]);
                let me = self.me.clone();
                // Suspendida no contesta scripts: se mira ahora si tiene algo escrito y eso vale hasta que vuelva.
                has_unsaved_input(&w.clone(), move |unsaved| {
                    defer(&me, move |b| {
                        if let Some(i) = b.index_of(id) {
                            b.tabs[i].unsaved_when_suspended = unsaved;
                        }
                        wv::set_memory_low(&w, true);
                        let me = b.me.clone();
                        wv::try_suspend(&w, move |ok| {
                            defer(&me, move |b| {
                                // Aunque la suspensión falle (un video en pausa), la memoria baja ya quedó aplicada.
                                if let Some(i) = b.index_of(id)
                                    && b.tabs[i].state == TabState::Live
                                    && b.active != Some(id)
                                {
                                    b.tabs[i].state = TabState::Suspended;
                                }
                                span.end(ok);
                                b.apply_next();
                            })
                        });
                    })
                });
            }
            HibernateAction::Discard => {
                if self.active == Some(id) {
                    return self.apply_next();
                }
                let checks_input = matches!(d.reason.as_str(), "idle" | "budget" | "room");
                if !checks_input {
                    self.discard(id, &d.reason);
                    return self.apply_next();
                }
                if self.tabs[i].state == TabState::Suspended {
                    let unsaved = self.tabs[i].unsaved_when_suspended;
                    self.discard_unless_unsaved(id, &d.reason, unsaved);
                    return self.apply_next();
                }
                let me = self.me.clone();
                let reason = d.reason.clone();
                has_unsaved_input(&w, move |unsaved| {
                    defer(&me, move |b| {
                        b.discard_unless_unsaved(id, &reason, unsaved);
                        b.apply_next();
                    })
                });
            }
        }
    }

    fn discard_unless_unsaved(&mut self, id: i32, reason: &str, unsaved: bool) {
        if unsaved {
            // Descartar borraría lo escrito. Se reintenta en 10 min; mientras, la política elige otra.
            if let Some(i) = self.index_of(id) {
                self.tabs[i].keep_alive_until = Utc::now() + chrono::Duration::minutes(10);
            }
            self.log("discard_skipped", &[("tab_id", json!(id)), ("reason", json!(reason)), ("why", json!("unsaved_input"))]);
        } else {
            self.discard(id, reason);
        }
    }

    pub fn discard(&mut self, id: i32, reason: &str) {
        let Some(i) = self.index_of(id) else { return };
        if self.active == Some(id) {
            return;
        }
        let mut span = self.span("discard_tab", &[("tab_id", json!(id)), ("reason", json!(reason))]);
        self.dispose_webview(i);
        self.tabs[i].state = TabState::Discarded;
        *self.tabs[i].sh.top_host.borrow_mut() = None; // al despertar carga de cero: cuenta como sitio nuevo
        span.end(true);
        if matches!(reason, "budget" | "room") {
            let total = self.last_memory.map_or(0.0, |m| m.total_mb);
            self.last_budget_discard = Some(BudgetDiscard { at_utc: Utc::now(), total_mb: total });
            let budget = self.app.settings.borrow().ram_budget_mb;
            self.log(
                "budget_discard",
                &[
                    ("tab_id", json!(id)),
                    ("private_mb", json!(self.last_memory.map(|m| m.total_mb))),
                    ("pages_mb", json!(self.last_memory.map(|m| m.pages_mb))),
                    ("budget_mb", json!(budget)),
                    ("reason", json!(reason)),
                ],
            );
        }
        self.sync_ui(false);
    }

    /// "Dormir ahora" del menú de la pestaña.
    pub fn sleep_now(&mut self, id: i32) {
        self.discard(id, "manual");
    }

    /// Hace lugar antes de cargar una página: descarta lo que haga falta para que entre sin pasar el tope (la GPU
    /// tarda ~15 s en devolver memoria). Lo que va a ocupar: lo que sumó la última carga de ese sitio o el promedio
    /// de las páginas vivas, lo que sea más.
    pub fn make_room(&mut self, loading: i32, host: &str) {
        if self.is_private {
            return; // la privada comparte procesos y medición con la normal
        }
        let Some(memory) = self.last_memory else { return };
        let now = Utc::now();
        if let Some(sample) = self.last_sample {
            self.page_costs.start(host, sample.pages_mb, now);
        }
        let tabs: Vec<_> = self.tabs.iter().map(|t| t.snapshot(self.active == Some(t.id), now)).collect();
        let per_page = hibernation::estimate_page_mb(&tabs, memory);
        let learned = self.page_costs.cost_of(Some(host));
        let incoming = per_page.max(learned.unwrap_or(0.0));
        let skip: HashSet<i32> = [loading].into();
        let victims = {
            let settings = self.app.settings.borrow();
            hibernation::budget_victims(&tabs, now, &settings, memory, incoming, Some(&skip))
        };
        let freed = victims.len() as f64 * per_page;
        for id in &victims {
            self.queue.push_back(PolicyDecision::new(*id, HibernateAction::Discard, "room"));
        }
        if !victims.is_empty() && !self.applying {
            self.applying = true;
            self.apply_next();
        }
        self.last_memory = Some(MemoryReading { total_mb: memory.total_mb - freed + incoming, pages_mb: memory.pages_mb - freed + incoming });
        self.log(
            "make_room",
            &[
                ("tab_id", json!(loading)),
                ("incoming_mb", json!(incoming.round())),
                ("learned", json!(learned.is_some())),
                ("discarded", json!(victims.len())),
            ],
        );
    }

    /// Foco de la ventana: perdido cuando la ventana de primer plano no es esta (ni algo suyo, como un menú o el
    /// diálogo de imprimir).
    fn check_focus(&mut self) {
        let focused = crate::window::is_foreground_owner(self.hwnd);
        if !focused && self.focus_lost_since.is_none() {
            self.focus_lost_since = Some(Utc::now());
            self.hibernate_done_pending = true;
            self.log("focus_lost", &[]);
        } else if focused && self.focus_lost_since.is_some() {
            self.focus_lost_since = None;
            self.hibernate_done_pending = false;
            self.log("focus_gained", &[]);
            if self.active_lowered
                && let Some(w) = self.active_tab().and_then(|t| t.webview.clone())
            {
                wv::set_memory_low(&w, false);
            }
            self.active_lowered = false;
            self.log("tab_active_ready", &[("tab_id", json!(self.active))]);
        }
    }

    /// Memoria y CPU de todos los procesos del navegador: el propio y los de WebView2 de este entorno. La CPU es el
    /// porcentaje de la máquina (todos los núcleos = 100 %) entre esta muestra y la anterior.
    pub fn sample(&mut self) {
        let Some(env) = self.env.clone() else { return };
        let mut pids = vec![process_stats::current_pid()];
        let mut renderers = HashSet::new();
        let mut gpu = HashSet::new();
        if let Ok(env8) = env.cast::<ICoreWebView2Environment8>()
            && let Ok(infos) = unsafe { env8.GetProcessInfos() }
        {
            let mut count = 0u32;
            let _ = unsafe { infos.Count(&mut count) };
            for i in 0..count {
                let Ok(info) = (unsafe { infos.GetValueAtIndex(i) }) else { continue };
                let (mut pid, mut kind) = (0i32, COREWEBVIEW2_PROCESS_KIND::default());
                unsafe {
                    let _ = info.ProcessId(&mut pid);
                    let _ = info.Kind(&mut kind);
                }
                let pid = pid as u32;
                pids.push(pid);
                if kind == COREWEBVIEW2_PROCESS_KIND_RENDERER {
                    renderers.insert(pid);
                } else if kind == COREWEBVIEW2_PROCESS_KIND_GPU {
                    gpu.insert(pid);
                }
            }
        }
        let usages = process_stats::usages(&pids);
        let cpu = self.cpu.sample(&usages, &renderers);
        const MB: f64 = 1024.0 * 1024.0;
        let round1 = |b: u64| (b as f64 / MB * 10.0).round() / 10.0;
        let private: u64 = usages.iter().map(|u| u.private_bytes).sum();
        let rss: u64 = usages.iter().map(|u| u.working_set_bytes).sum();
        let renderer: u64 = usages.iter().filter(|u| renderers.contains(&u.pid)).map(|u| u.private_bytes).sum();
        let gpu_private: u64 = usages.iter().filter(|u| gpu.contains(&u.pid)).map(|u| u.private_bytes).sum();
        let total = round1(private);
        let reading = MemoryReading { total_mb: total, pages_mb: round1(renderer + gpu_private) };
        self.last_private_mb = Some(total);
        self.last_memory = Some(reading);
        self.last_sample = Some(reading);
        if self.is_private {
            return; // los procesos son los mismos que los de la ventana normal: no duplicar muestras
        }
        let now = Utc::now();
        self.page_costs.observe(reading.pages_mb, now);
        let count = |s: TabState| self.tabs.iter().filter(|t| t.state == s).count();
        let mut r = Map::new();
        r.insert("type".into(), json!("sample"));
        r.insert("app_procs".into(), json!(usages.len()));
        r.insert("app_rss_mb".into(), json!(round1(rss)));
        r.insert("app_private_mb".into(), json!(total));
        r.insert("renderer_private_mb".into(), json!(round1(renderer)));
        r.insert("gpu_private_mb".into(), json!(round1(gpu_private)));
        r.insert("voz_mb".into(), Value::Null);
        r.insert("voz_private_mb".into(), Value::Null);
        r.insert("cpu_pct".into(), json!(cpu.total_pct));
        r.insert("renderer_cpu_pct".into(), json!(cpu.subset_pct));
        r.insert("tabs".into(), json!(self.tabs.len()));
        r.insert("tabs_live".into(), json!(count(TabState::Live)));
        r.insert("tabs_suspended".into(), json!(count(TabState::Suspended)));
        r.insert("tabs_discarded".into(), json!(count(TabState::Discarded)));
        r.insert("blocked_total".into(), json!(self.blocked_total.get()));
        r.insert("focused".into(), json!(self.focus_lost_since.is_none()));
        self.app.log().write(r);
    }

    /// "RAM 640 MB de 1024 MB · 5 pestañas · 2 dormidas", arriba del menú.
    pub fn memory_summary(&self) -> (String, bool) {
        let sleeping = self.tabs.iter().filter(|t| t.is_sleeping()).count();
        let budget = self.app.settings.borrow().ram_budget_mb;
        let ram = self.last_private_mb.map_or("…".to_owned(), |m| format!("{m:.0} MB"));
        let n = self.tabs.len();
        let text = format!(
            "RAM {ram} de {budget} MB  ·  {n} {}  ·  {sleeping} {}",
            if n == 1 { "pestaña" } else { "pestañas" },
            if sleeping == 1 { "dormida" } else { "dormidas" }
        );
        (text, self.last_private_mb.is_some_and(|m| m > budget as f64))
    }

    // ---------- Scroll, sesión y fotos ----------

    /// Guarda el scroll de la pestaña (para la sesión y para volver a él al despertarla).
    pub fn save_scroll(&self, id: i32, w: &ICoreWebView2, then: impl FnOnce(&mut Browser) + 'static) {
        let me = self.me.clone();
        wv::exec_script(w, "JSON.stringify([Math.round(scrollX), Math.round(scrollY)])", Some(Duration::from_secs(2)), move |r| {
            // ExecuteScript devuelve el string serializado otra vez como JSON.
            let value = r.and_then(|j| serde_json::from_str::<String>(&j).ok());
            defer(&me, move |b| {
                if let (Some(v), Some(i)) = (value, b.index_of(id)) {
                    b.tabs[i].last_scroll = (v != "[0,0]").then_some(v);
                }
                then(b);
            });
        });
    }

    pub fn save_session(&mut self) {
        if self.is_private || self.tabs.is_empty() {
            return;
        }
        let tabs = self
            .tabs
            .iter()
            .map(|t| SavedTab { url: t.url.clone(), title: t.title.clone(), scroll: t.last_scroll.clone(), snapshot: t.snapshot_file.clone() })
            .collect();
        let active = self.active_index().unwrap_or(0) as i32;
        if let Err(e) = astro_core::session_store::save(&self.app.paths.session(), &SavedSession { tabs, active_index: active }) {
            self.log("error", &[("where", json!("save_session")), ("message", json!(e.to_string()))]);
        }
        self.app.save_data();
    }

    pub fn snapshot_path(&self, name: &str) -> PathBuf {
        self.app.paths.snapshots().join(name)
    }

    pub fn snapshot_soon(&self, id: i32, nav: u64) {
        let me = self.me.clone();
        slint::Timer::single_shot(SNAPSHOT_AFTER_LOAD, move || {
            if let Some(b) = me.upgrade() {
                let mut b = b.borrow_mut();
                if b.active == Some(id) && b.active_tab().is_some_and(|t| t.sh.current_nav.get() == Some(nav)) {
                    b.capture_snapshot(id);
                }
            }
        });
    }

    /// Foto JPEG de la pestaña activa y visible (una oculta no se dibuja y saldría en blanco). La ventana privada nunca
    /// guarda fotos.
    pub fn capture_snapshot(&mut self, id: i32) {
        let Some(i) = self.index_of(id) else { return };
        let t = &self.tabs[i];
        if self.closing || self.is_private || self.active != Some(id) || t.reveal_pending || t.sh.internal_page.get().is_some() {
            return;
        }
        let Some(w) = t.webview.clone() else { return };
        // La foto y el scroll guardado tienen que coincidir.
        self.save_scroll(id, &w.clone(), move |b| {
            let Some(i) = b.index_of(id) else { return };
            let name = b.tabs[i].snapshot_file.clone().unwrap_or_else(snapshot_files::new_name);
            let mut span = b.span("snapshot_save", &[("tab_id", json!(id))]);
            let me = b.me.clone();
            wv::capture_jpeg(&w, move |bytes| {
                defer(&me, move |b| {
                    if b.closing || b.index_of(id).is_none() {
                        return span.end(false);
                    }
                    let Some(bytes) = bytes else { return span.end(false) };
                    let dir = b.app.paths.snapshots();
                    let path = b.snapshot_path(&name);
                    let tmp = path.with_extension("jpg.tmp");
                    let ok = std::fs::create_dir_all(&dir).is_ok()
                        && std::fs::write(&tmp, &bytes).is_ok()
                        && std::fs::rename(&tmp, &path).is_ok();
                    if ok && let Some(i) = b.index_of(id) {
                        b.tabs[i].snapshot_file = Some(name);
                    }
                    span.end(ok);
                })
            });
        });
    }

    /// Muestra la foto de la pestaña que despierta. Devuelve false si no hay.
    pub fn show_snapshot(&mut self, id: i32) -> bool {
        let Some(i) = self.index_of(id) else { return false };
        let Some(name) = self.tabs[i].snapshot_file.clone() else { return false };
        let Ok(image) = slint::Image::load_from_path(&self.snapshot_path(&name)) else { return false };
        if let Some(ui) = self.ui.upgrade() {
            ui.set_snapshot(image);
            ui.set_snapshot_visible(true);
            ui.set_placeholder(SharedString::new());
        }
        self.tabs[i].reveal_pending = true;
        let me = self.me.clone();
        slint::Timer::single_shot(REVEAL_TIMEOUT, move || {
            if let Some(b) = me.upgrade() {
                let mut b = b.borrow_mut();
                if b.index_of(id).is_some_and(|i| b.tabs[i].reveal_pending) {
                    b.log("snapshot_reveal_timeout", &[("tab_id", json!(id))]);
                    b.reveal(id);
                }
            }
        });
        true
    }

    pub fn hide_snapshot(&self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_snapshot_visible(false);
            ui.set_snapshot(slint::Image::default());
        }
    }

    /// La página real terminó de cargar (y recuperó el scroll): reemplaza a la foto.
    pub fn reveal(&mut self, id: i32) {
        let Some(i) = self.index_of(id) else { return };
        if !self.tabs[i].reveal_pending {
            return;
        }
        self.tabs[i].reveal_pending = false;
        if self.active != Some(id) {
            return;
        }
        self.hide_snapshot();
        self.show_active();
        self.focus_active();
    }

    /// Al arrancar: borra fotos de pestañas que ya no existen.
    pub fn delete_orphan_snapshots(&self) {
        let dir = self.app.paths.snapshots();
        let Ok(entries) = std::fs::read_dir(&dir) else { return };
        let files: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        let referenced: Vec<Option<&str>> = self.tabs.iter().map(|t| t.snapshot_file.as_deref()).collect();
        for orphan in snapshot_files::orphans(files.iter().map(String::as_str), referenced) {
            let _ = std::fs::remove_file(dir.join(orphan));
        }
    }
}
