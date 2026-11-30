//! Una ventana de Astro: sus pestañas, cada una con una vista WebView2 (controlador) hija de la ventana de Slint. Sólo
//! la activa está visible, en el hueco de la página. Equivale a `MainWindow.xaml.cs` + `BrowserTab.cs` de C#.
//!
//! Los eventos de WebView2 llegan desde el bucle de mensajes. Lo que tiene que decidirse en el momento (cancelar una
//! navegación, bloquear una petición) usa el estado compartido de la pestaña (`TabShared`); el resto se aplica en la
//! vuelta siguiente del bucle de Slint (`defer`), así nunca se pisa con un préstamo de `Browser` en curso.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use astro_core::event_log::Span;
use astro_core::hibernation::{BudgetDiscard, MemoryReading, PolicyDecision, TabSnapshot, TabState};
use astro_core::page_costs::PageCosts;
use astro_core::url_input::host_of;
use astro_core::{https_upgrade, internal_pages, url_input};
use astro_win::process_stats::CpuMeter;
use chrono::{DateTime, Utc};
use serde_json::json;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::Foundation::{E_POINTER, HWND, RECT};
use windows::core::{BOOL, HSTRING, Interface, PWSTR};

use crate::automation::Automation;
use crate::services::AppServices;
use crate::shortcuts::Command;
use crate::{AppWindow, TabData, wv};

pub type Shared = Rc<RefCell<Browser>>;

static NEXT_TAB_ID: AtomicI32 = AtomicI32::new(1);

/// Marca los campos que la persona editó (eventos de entrada con isTrusted) y los olvida al enviar el formulario.
const EDIT_TRACKER_SCRIPT: &str = r#"(() => {
  const key = Symbol.for('navegador.edited');
  if (window[key]) return;
  const edited = new Set();
  Object.defineProperty(window, key, { value: edited });
  document.addEventListener('input', e => {
    if (!e.isTrusted) return;
    const t = e.composedPath()[0];
    if (!(t instanceof Element)) return;
    const root = t.isContentEditable ? (t.closest('[contenteditable]:not([contenteditable=false])') || t) : t;
    edited.add(root);
  }, true);
  document.addEventListener('submit', e => {
    for (const el of e.target.elements || []) edited.delete(el);
  }, true);
})();"#;

/// Estado de la pestaña que se lee y escribe dentro de los eventos de WebView2 (sin pasar por `Browser`).
#[derive(Default)]
pub struct TabShared {
    /// Host del documento principal, incluso mientras navega (para no bloquear al propio sitio).
    pub top_host: RefCell<Option<String>>,
    pub blocked_on_page: Cell<u32>,
    /// Host que HTTPS primero acaba de subir a https y URL http para volver si falla.
    pub upgrade_host: RefCell<Option<String>>,
    pub upgrade_fallback: RefCell<Option<String>>,
    /// Navegación http cancelada para subirla a https: su fin (cancelado) se ignora.
    pub cancelled_nav: Cell<Option<u64>>,
    /// Última navegación iniciada: los avisos de las anteriores se ignoran.
    pub current_nav: Cell<Option<u64>>,
    /// Página propia que muestra o `None` si es un sitio.
    pub internal_page: Cell<Option<&'static str>>,
    /// Restaurando una pestaña descartada: el scroll guardado sigue valiendo.
    pub restoring: Cell<bool>,
}

pub struct Tab {
    pub id: i32,
    pub sh: Rc<TabShared>,
    pub controller: Option<ICoreWebView2Controller>,
    pub webview: Option<ICoreWebView2>,
    /// Lo que hay que abrir cuando el controlador termine de crearse.
    pub pending_url: Option<String>,
    /// `window.open` esperando la vista nueva (conserva `window.opener`).
    pub pending_new_window: Option<(ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral)>,
    pub creating: bool,
    pub state: TabState,
    pub title: String,
    pub url: String,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
    pub last_active: DateTime<Utc>,
    pub playing_audio: bool,
    /// Hasta cuándo no se descarta: tenía algo escrito sin enviar la última vez que se intentó.
    pub keep_alive_until: DateTime<Utc>,
    pub unsaved_when_suspended: bool,
    /// Scroll a reaplicar al terminar de cargar / último conocido (se guarda en la sesión).
    pub saved_scroll: Option<String>,
    pub last_scroll: Option<String>,
    pub snapshot_file: Option<String>,
    /// Despertando con foto: la vista queda oculta hasta que la página real cargó.
    pub reveal_pending: bool,
    pub restore_span: Option<Span<'static>>,
}

impl Tab {
    pub fn new(url: &str, title: &str) -> Tab {
        let now = Utc::now();
        Tab {
            id: NEXT_TAB_ID.fetch_add(1, Ordering::Relaxed),
            sh: Rc::new(TabShared::default()),
            controller: None,
            webview: None,
            pending_url: None,
            pending_new_window: None,
            creating: false,
            state: TabState::Live,
            title: title.to_owned(),
            url: url.to_owned(),
            loading: false,
            can_back: false,
            can_forward: false,
            last_active: now,
            playing_audio: false,
            keep_alive_until: DateTime::<Utc>::MIN_UTC,
            unsaved_when_suspended: false,
            saved_scroll: None,
            last_scroll: None,
            snapshot_file: None,
            reveal_pending: false,
            restore_span: None,
        }
    }

    pub fn snapshot(&self, active: bool, now: DateTime<Utc>) -> TabSnapshot {
        TabSnapshot {
            id: self.id,
            is_active: active,
            state: self.state,
            last_active_utc: self.last_active,
            playing_audio: self.playing_audio,
            keep_alive: self.keep_alive_until > now,
            in_meeting: false,
        }
    }

    pub fn is_sleeping(&self) -> bool {
        self.state != TabState::Live
    }
}

pub struct Browser {
    pub hwnd: HWND,
    pub ui: slint::Weak<AppWindow>,
    pub me: Weak<RefCell<Browser>>,
    pub app: Rc<AppServices>,
    pub is_private: bool,
    pub env: Option<ICoreWebView2Environment>,
    pub tabs: Vec<Tab>,
    pub active: Option<i32>,
    /// Direcciones de pestañas cerradas (Ctrl+Shift+T).
    pub closed: Vec<String>,
    pub model: Rc<VecModel<TabData>>,
    pub start_url: Option<String>,
    pub session_active: Option<i32>,
    pub tick: slint::Timer,
    pub ticks: u64,
    pub applying: bool,
    pub queue: VecDeque<PolicyDecision>,
    pub decisions_this_tick: usize,
    pub focus_lost_since: Option<DateTime<Utc>>,
    pub active_lowered: bool,
    pub hibernate_done_pending: bool,
    pub last_memory: Option<MemoryReading>,
    pub last_sample: Option<MemoryReading>,
    pub last_private_mb: Option<f64>,
    pub page_costs: PageCosts,
    pub last_budget_discard: Option<BudgetDiscard>,
    pub cpu: CpuMeter,
    pub blocked_total: Rc<Cell<u64>>,
    /// Sitios con el bloqueo apagado en esta ventana privada (en memoria).
    pub private_allowed: Rc<RefCell<HashSet<String>>>,
    pub fullscreen: Rc<Cell<bool>>,
    pub find: Option<(i32, ICoreWebView2Find)>,
    pub closing: bool,
    pub recoveries: Vec<DateTime<Utc>>,
    pub recovering: bool,
    /// Origen de la pestaña activa con el micrófono o la cámara bloqueados (aviso en el candado).
    pub media_blocked_origin: Option<String>,
    pub spare: Option<ICoreWebView2Controller>,
    pub spare_busy: bool,
    pub automation: Option<Automation>,
    /// Avisa a `window.rs` que la ventana se cerró.
    pub on_closed: Option<Box<dyn Fn()>>,
}

/// Aplica `f` sobre el navegador en la próxima vuelta del bucle de Slint.
pub fn defer(me: &Weak<RefCell<Browser>>, f: impl FnOnce(&mut Browser) + 'static) {
    let me = me.clone();
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(b) = me.upgrade() {
            f(&mut b.borrow_mut());
        }
    });
}

/// Lee un texto que WebView2 devuelve por puntero (y lo libera).
pub fn read_pwstr(get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut p = PWSTR::null();
    if get(&mut p).is_err() || p.is_null() {
        return String::new();
    }
    take_pwstr(p)
}

pub fn local_time(t: DateTime<Utc>) -> chrono::NaiveDateTime {
    t.with_timezone(&chrono::Local).naive_local()
}

impl Browser {
    pub fn new(hwnd: HWND, ui: &AppWindow, app: Rc<AppServices>, is_private: bool, start_url: Option<String>) -> Shared {
        let model = Rc::new(VecModel::<TabData>::default());
        ui.set_tabs(ModelRc::from(model.clone()));
        ui.set_is_private(is_private);
        Rc::new_cyclic(|me| {
            RefCell::new(Browser {
                hwnd,
                ui: ui.as_weak(),
                me: me.clone(),
                app,
                is_private,
                env: None,
                tabs: Vec::new(),
                active: None,
                closed: Vec::new(),
                model,
                start_url,
                session_active: None,
                tick: slint::Timer::default(),
                ticks: 0,
                applying: false,
                queue: VecDeque::new(),
                decisions_this_tick: 0,
                focus_lost_since: None,
                active_lowered: false,
                hibernate_done_pending: false,
                last_memory: None,
                last_sample: None,
                last_private_mb: None,
                page_costs: PageCosts::new(),
                last_budget_discard: None,
                cpu: CpuMeter::new(),
                blocked_total: Rc::new(Cell::new(0)),
                private_allowed: Rc::new(RefCell::new(HashSet::new())),
                fullscreen: Rc::new(Cell::new(false)),
                find: None,
                closing: false,
                recoveries: Vec::new(),
                recovering: false,
                media_blocked_origin: None,
                spare: None,
                spare_busy: false,
                automation: None,
                on_closed: None,
            })
        })
    }

    /// Log de la ventana: la privada no deja actividad.
    pub fn log(&self, name: &str, fields: &[(&str, serde_json::Value)]) {
        if !self.is_private {
            self.app.event(name, fields);
        }
        if let Some(a) = &self.automation {
            a.note(name, fields);
        }
    }

    pub fn span(&self, name: &str, fields: &[(&str, serde_json::Value)]) -> Span<'static> {
        if self.is_private { crate::services::off_log() } else { self.app.log() }.start_span(name, fields)
    }

    // ---------- Arranque ----------

    /// Primera imagen al instante: la sesión se lee antes de crear el motor y, si la pestaña activa tiene foto, se ve
    /// ya mientras el motor arranca. Después se crea el entorno de WebView2.
    pub fn startup(&mut self) {
        if !self.is_private
            && let Some(session) = astro_core::session_store::load(&self.app.paths.session())
        {
            for t in &session.tabs {
                let mut tab = Tab::new(&t.url, &t.title);
                tab.state = TabState::Discarded;
                tab.last_scroll = t.scroll.clone();
                tab.snapshot_file = t
                    .snapshot
                    .clone()
                    .filter(|s| astro_core::snapshot_files::is_valid_name(Some(s)) && self.snapshot_path(s).is_file());
                self.tabs.push(tab);
            }
            let idx = (session.active_index.max(0) as usize).min(self.tabs.len().saturating_sub(1));
            if let Some(t) = self.tabs.get(idx) {
                self.session_active = Some(t.id);
                if self.start_url.is_none() {
                    let id = t.id;
                    self.active = Some(id);
                    self.show_snapshot(id);
                }
            }
            self.sync_ui(true);
        }
        if let Err(e) = self.create_environment() {
            self.log("error", &[("where", json!("create_environment")), ("message", json!(e.to_string()))]);
        }
    }

    fn create_environment(&mut self) -> windows::core::Result<()> {
        let me = self.me.clone();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, env| {
            let env = result.and(env.ok_or_else(|| windows::core::Error::from(E_POINTER)));
            defer(&me, move |b| match env {
                Ok(env) => b.environment_ready(env),
                Err(e) => b.log("error", &[("where", json!("environment")), ("message", json!(e.to_string()))]),
            });
            Ok(())
        }));
        let folder = HSTRING::from(self.app.paths.web_view_data().as_os_str());
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            options.set_additional_browser_arguments(self.app.engine_arguments.clone());
        }
        let options: ICoreWebView2EnvironmentOptions = options.into();
        unsafe { CreateCoreWebView2EnvironmentWithOptions(windows::core::PCWSTR::null(), &folder, &options, &handler) }
    }

    fn environment_ready(&mut self, env: ICoreWebView2Environment) {
        let first = self.env.is_none() && !self.recovering;
        self.env = Some(env);
        if !first {
            // El motor se reinició: la pestaña activa vuelve a cargar.
            self.recovering = false;
            self.log("browser_recovered", &[("recoveries", json!(self.recoveries.len()))]);
            if let Some(id) = self.active.take() {
                self.activate(id);
            }
            return;
        }
        if !self.is_private {
            self.delete_orphan_snapshots();
        }
        let span_fields = [("private", json!(self.is_private))];
        let mut span = self.span("startup", &span_fields);
        if let Some(url) = self.start_url.take() {
            let url = url_input::resolve(&url, &self.app.settings.borrow().search_url);
            self.new_tab(&url);
        } else if let Some(id) = self.session_active {
            self.active = None; // la foto ya se ve; activar crea la vista y carga
            self.activate(id);
        } else {
            self.new_tab(internal_pages::NEW_TAB);
        }
        span.end(true);
        let tabs = self.tabs.len();
        let domains = self.app.block_list.domains().len();
        self.log(
            "startup_done",
            &[("tabs", json!(tabs)), ("blocklist_domains", json!(domains)), ("private", json!(self.is_private))],
        );
        self.start_tick();
        self.schedule_spare();
    }

    // ---------- Pestañas ----------

    pub fn index_of(&self, id: i32) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active.and_then(|id| self.index_of(id))
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.active_index().map(|i| &self.tabs[i])
    }

    /// Pestaña nueva al lado de la activa; abre `url` y la activa.
    pub fn new_tab(&mut self, url: &str) -> i32 {
        let title = if url == internal_pages::NEW_TAB { "Nueva pestaña" } else { url };
        let mut tab = Tab::new(url, title);
        tab.pending_url = Some(url.to_owned());
        let id = tab.id;
        let at = self.active_index().map_or(self.tabs.len(), |i| i + 1);
        self.tabs.insert(at, tab);
        self.ensure_webview(id);
        self.activate(id);
        id
    }

    /// Crea la vista de la pestaña si no tiene (y si el motor ya arrancó). Usa el motor de repuesto si hay uno listo.
    fn ensure_webview(&mut self, id: i32) {
        let Some(i) = self.index_of(id) else { return };
        if self.tabs[i].controller.is_some() || self.tabs[i].creating || self.env.is_none() {
            return;
        }
        self.tabs[i].creating = true;
        if let Some(spare) = self.spare.take() {
            self.log("webview_create", &[("tab_id", json!(id)), ("warm", json!(true))]);
            self.controller_ready(id, spare);
            self.schedule_spare(); // la próxima pestaña nueva también tiene que salir al instante
            return;
        }
        let me = self.me.clone();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
            let controller = result.and(controller.ok_or_else(|| windows::core::Error::from(E_POINTER)));
            defer(&me, move |b| match controller {
                Ok(c) => b.controller_ready(id, c),
                Err(e) => {
                    if let Some(i) = b.index_of(id) {
                        b.tabs[i].creating = false;
                    }
                    b.log("error", &[("where", json!("create_controller")), ("message", json!(e.to_string()))]);
                }
            });
            Ok(())
        }));
        if let Err(e) = self.create_controller(&handler) {
            self.tabs[i].creating = false;
            self.log("error", &[("where", json!("create_controller")), ("message", json!(e.to_string()))]);
        }
    }

    /// Pide una vista nueva al motor (InPrivate con el perfil de esta tanda si la ventana es privada).
    fn create_controller(&self, handler: &ICoreWebView2CreateCoreWebView2ControllerCompletedHandler) -> windows::core::Result<()> {
        let Some(env) = &self.env else { return Err(E_POINTER.into()) };
        unsafe {
            if self.is_private {
                let env10 = env.cast::<ICoreWebView2Environment10>()?;
                let options = env10.CreateCoreWebView2ControllerOptions()?;
                options.SetIsInPrivateModeEnabled(true)?;
                options.SetProfileName(&HSTRING::from(self.app.private_profile.borrow().as_str()))?;
                env10.CreateCoreWebView2ControllerWithOptions(self.hwnd, &options, handler)
            } else {
                env.CreateCoreWebView2Controller(self.hwnd, handler)
            }
        }
    }

    /// Motor de repuesto: una vista ya creada y sin página, lista para la próxima pestaña (crear una cuesta ~190 ms;
    /// tomar la de repuesto, casi nada). Se prepara 1,5 s después del arranque o de usar la anterior, para no
    /// competir con la pestaña que se está abriendo.
    pub fn schedule_spare(&mut self) {
        if !self.app.settings.borrow().prewarm_tab || self.spare_busy || self.spare.is_some() || self.closing || self.env.is_none() {
            return;
        }
        self.spare_busy = true;
        let me = self.me.clone();
        slint::Timer::single_shot(Duration::from_millis(1500), move || {
            defer(&me, |b| {
                if b.closing || b.env.is_none() || b.spare.is_some() || b.recovering {
                    b.spare_busy = false;
                    return;
                }
                let env = b.env.clone();
                let me = b.me.clone();
                let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
                    defer(&me, move |b| {
                        b.spare_busy = false;
                        let Some(c) = controller.filter(|_| result.is_ok()) else { return };
                        if b.closing || b.env != env || b.spare.is_some() {
                            let _ = unsafe { c.Close() };
                            return;
                        }
                        unsafe {
                            let _ = c.SetBounds(b.content_bounds()); // recibe el tamaño real, como las pestañas
                            let _ = c.SetIsVisible(false);
                        }
                        b.spare = Some(c);
                        b.log("spare_ready", &[]);
                    });
                    Ok(())
                }));
                if b.create_controller(&handler).is_err() {
                    b.spare_busy = false;
                }
            });
        });
    }

    /// Al cerrar la ventana o al reiniciar el motor, el repuesto se descarta.
    pub fn discard_spare(&mut self) {
        if let Some(c) = self.spare.take() {
            let _ = unsafe { c.Close() };
        }
    }

    fn controller_ready(&mut self, id: i32, controller: ICoreWebView2Controller) {
        let Some(i) = self.index_of(id) else {
            // La pestaña se cerró mientras se creaba.
            let _ = unsafe { controller.Close() };
            return;
        };
        let webview = match unsafe { controller.CoreWebView2() } {
            Ok(w) => w,
            Err(e) => return self.log("error", &[("where", json!("core_webview")), ("message", json!(e.to_string()))]),
        };
        let strict = self.app.settings.borrow().blocking_enabled;
        wv::harden(&webview, strict);
        wv::add_script_on_document_created(&webview, EDIT_TRACKER_SCRIPT);
        let internal = internal_pages::is_internal(&self.tabs[i].url);
        wv::set_background(&controller, internal);
        if let Err(e) = self.hook_events(id, &controller, &webview) {
            self.log("error", &[("where", json!("hook_events")), ("message", json!(e.to_string()))]);
        }
        let bounds = self.content_bounds();
        unsafe {
            let _ = controller.SetBounds(bounds);
            let _ = controller.SetIsVisible(false);
        }
        let tab = &mut self.tabs[i];
        tab.creating = false;
        tab.controller = Some(controller);
        tab.webview = Some(webview.clone());
        if let Some((args, deferral)) = tab.pending_new_window.take() {
            unsafe {
                let _ = args.SetNewWindow(&webview);
                let _ = deferral.Complete();
            }
        }
        let url = tab.pending_url.take();
        if let Some(url) = url {
            self.load(id, &url);
        }
        if self.active == Some(id) {
            if let Some(ui) = self.ui.upgrade() {
                ui.set_placeholder(SharedString::new());
            }
            self.show_active();
            self.focus_active();
        }
    }

    fn hook_events(&self, id: i32, controller: &ICoreWebView2Controller, webview: &ICoreWebView2) -> windows::core::Result<()> {
        let mut token = 0i64;
        let sh = self.index_of(id).map(|i| self.tabs[i].sh.clone()).unwrap_or_default();
        unsafe {
            let (me, sh2) = (self.me.clone(), sh.clone());
            webview.add_DocumentTitleChanged(
                &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
                    let title = sender.map(|w| read_pwstr(|p| w.DocumentTitle(p))).unwrap_or_default();
                    let internal = sh2.internal_page.get().is_some();
                    defer(&me, move |b| b.title_changed(id, title, internal));
                    Ok(())
                })),
                &mut token,
            )?;
            let (me, sh2) = (self.me.clone(), sh.clone());
            webview.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                    let source = sender.map(|w| read_pwstr(|p| w.Source(p))).unwrap_or_default();
                    let url = sh2.internal_page.get().map_or(source, str::to_owned);
                    defer(&me, move |b| b.update(id, |t| t.url = url));
                    Ok(())
                })),
                &mut token,
            )?;
            let me = self.me.clone();
            webview.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |sender, _| {
                    let (mut back, mut fwd) = (BOOL::default(), BOOL::default());
                    if let Some(w) = sender {
                        w.CanGoBack(&mut back)?;
                        w.CanGoForward(&mut fwd)?;
                    }
                    defer(&me, move |b| {
                        b.update(id, |t| {
                            t.can_back = back.as_bool();
                            t.can_forward = fwd.as_bool();
                        })
                    });
                    Ok(())
                })),
                &mut token,
            )?;
            self.hook_navigation_starting(id, webview, &sh)?;
            self.hook_navigation_completed(id, webview, &sh)?;
            // window.open y target=_blank: pestaña nueva en esta ventana, conservando window.opener.
            let me = self.me.clone();
            webview.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        a.SetHandled(true)?;
                        let deferral = a.GetDeferral()?;
                        let url = read_pwstr(|p| a.Uri(p));
                        defer(&me, move |b| b.open_new_window_tab(url, a, deferral));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            if let Ok(w8) = webview.cast::<ICoreWebView2_8>() {
                let me = self.me.clone();
                w8.add_IsDocumentPlayingAudioChanged(
                    &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |sender, _| {
                        let mut playing = BOOL::default();
                        if let Some(w) = sender.and_then(|w| w.cast::<ICoreWebView2_8>().ok()) {
                            w.IsDocumentPlayingAudio(&mut playing)?;
                        }
                        defer(&me, move |b| b.update(id, |t| t.playing_audio = playing.as_bool()));
                        Ok(())
                    })),
                    &mut token,
                )?;
            }
            let me = self.me.clone();
            webview.add_ContainsFullScreenElementChanged(
                &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _| {
                    let mut full = BOOL::default();
                    if let Some(w) = sender {
                        w.ContainsFullScreenElement(&mut full)?;
                    }
                    defer(&me, move |b| {
                        if b.active == Some(id) {
                            b.set_fullscreen(full.as_bool());
                        }
                    });
                    Ok(())
                })),
                &mut token,
            )?;
            let me = self.me.clone();
            controller.add_ZoomFactorChanged(
                &ZoomFactorChangedEventHandler::create(Box::new(move |_, _| {
                    defer(&me, move |b| {
                        if b.active == Some(id) {
                            b.refresh_zoom();
                        }
                    });
                    Ok(())
                })),
                &mut token,
            )?;
            self.hook_permissions(webview)?;
            self.hook_blocking(id, webview, &sh)?;
            let me = self.me.clone();
            webview.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    if let Some(a) = args {
                        a.ProcessFailedKind(&mut kind)?;
                    }
                    defer(&me, move |b| b.process_failed(id, kind));
                    Ok(())
                })),
                &mut token,
            )?;
            // Atajos con el foco dentro de la página.
            let (me, full) = (self.me.clone(), self.fullscreen.clone());
            controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(a) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    a.KeyEventKind(&mut kind)?;
                    if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                        return Ok(());
                    }
                    let mut vk = 0u32;
                    a.VirtualKey(&mut vk)?;
                    let (ctrl, alt, shift) = crate::shortcuts::modifiers();
                    if let Some(cmd) = crate::shortcuts::map(vk, ctrl, alt, shift, full.get()) {
                        a.SetHandled(true)?;
                        defer(&me, move |b| b.run(cmd));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    /// HTTPS primero se decide en el momento (hay que cancelar la navegación); el resto, en la vuelta siguiente.
    unsafe fn hook_navigation_starting(&self, id: i32, webview: &ICoreWebView2, sh: &Rc<TabShared>) -> windows::core::Result<()> {
        let (me, sh, app) = (self.me.clone(), sh.clone(), self.app.clone());
        let is_private = self.is_private;
        let private_exempt: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(HashSet::new()));
        let mut token = 0i64;
        unsafe {
            webview.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |sender, args| {
                    let Some(a) = args else { return Ok(()) };
                    let uri = read_pwstr(|p| a.Uri(p));
                    let mut nav = 0u64;
                    a.NavigationId(&mut nav)?;
                    let lower = uri.to_ascii_lowercase();
                    if lower.starts_with("data:") || lower.starts_with("about:") {
                        if sh.internal_page.get().is_none() {
                            sh.internal_page.set(Some(internal_pages::NEW_TAB)); // p. ej. volver atrás a la nueva pestaña
                        }
                    } else {
                        sh.internal_page.set(None);
                        let https_first = app.settings.borrow().https_first;
                        let exempt = if is_private { private_exempt.clone() } else { Rc::new(RefCell::new(app.http_exempt.borrow().clone())) };
                        let upgraded = https_first.then(|| https_upgrade::upgrade(&uri, &exempt.borrow())).flatten();
                        if let Some(https) = upgraded {
                            let host = host_of(&uri).unwrap_or_default();
                            if sh.upgrade_host.borrow().as_deref() == Some(host.as_str()) {
                                // Pasamos a https y el sitio nos mandó de vuelta a http: no quiere https.
                                if is_private {
                                    private_exempt.borrow_mut().insert(host.clone());
                                } else {
                                    app.http_exempt.borrow_mut().insert(host.clone());
                                }
                                *sh.upgrade_host.borrow_mut() = None;
                                let host2 = host.clone();
                                defer(&me, move |b| b.log("https_fallback", &[("host", json!(host2)), ("reason", json!("redirect"))]));
                            } else {
                                a.SetCancel(true)?;
                                sh.cancelled_nav.set(Some(nav));
                                sh.current_nav.set(Some(nav));
                                *sh.upgrade_host.borrow_mut() = Some(host.clone());
                                *sh.upgrade_fallback.borrow_mut() = Some(uri.clone());
                                let w = sender.clone();
                                defer(&me, move |b| {
                                    b.log("https_upgrade", &[("host", json!(host))]);
                                    if let Some(w) = w {
                                        let _ = w.Navigate(&HSTRING::from(https));
                                    }
                                });
                                return Ok(());
                            }
                        }
                    }
                    sh.current_nav.set(Some(nav));
                    let new_host = if sh.internal_page.get().is_none() { host_of(&uri) } else { None };
                    let other_site = new_host.is_some() && *sh.top_host.borrow() != new_host;
                    *sh.top_host.borrow_mut() = new_host.clone();
                    sh.blocked_on_page.set(0);
                    let internal = sh.internal_page.get().is_some();
                    let restoring = sh.restoring.get();
                    defer(&me, move |b| b.navigation_starting(id, internal, restoring, other_site.then_some(new_host).flatten()));
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    fn navigation_starting(&mut self, id: i32, internal: bool, restoring: bool, new_site: Option<String>) {
        let Some(i) = self.index_of(id) else { return };
        if let Some(c) = &self.tabs[i].controller {
            wv::set_background(c, internal);
        }
        if !restoring {
            self.tabs[i].last_scroll = None; // página nueva: el scroll anterior ya no corresponde
        }
        self.tabs[i].loading = true;
        // Otro sitio (o una pestaña que despierta): hacer lugar antes de que cargue.
        if let Some(host) = new_site {
            self.make_room(id, &host);
        }
        self.sync_ui(false);
    }

    unsafe fn hook_navigation_completed(&self, id: i32, webview: &ICoreWebView2, sh: &Rc<TabShared>) -> windows::core::Result<()> {
        let (me, sh) = (self.me.clone(), sh.clone());
        let mut token = 0i64;
        unsafe {
            webview.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                    let Some(a) = args else { return Ok(()) };
                    let mut nav = 0u64;
                    let mut ok = BOOL::default();
                    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                    a.NavigationId(&mut nav)?;
                    a.IsSuccess(&mut ok)?;
                    a.WebErrorStatus(&mut status)?;
                    if sh.cancelled_nav.get() == Some(nav) {
                        sh.cancelled_nav.set(None); // la http que cancelamos para ir a https: no es un error
                        return Ok(());
                    }
                    if sh.current_nav.get().is_some_and(|c| nav < c) {
                        return Ok(()); // navegación vieja interrumpida por una nueva
                    }
                    let internal = sh.internal_page.get().is_some();
                    if !ok.as_bool() && internal {
                        return Ok(()); // las páginas propias no fallan: es la nueva pestaña interrumpida
                    }
                    let source = sender.map(|w| read_pwstr(|p| w.Source(p))).unwrap_or_default();
                    let upgrade = sh.upgrade_host.borrow_mut().take().zip(sh.upgrade_fallback.borrow_mut().take());
                    let blocked = sh.blocked_on_page.get();
                    sh.restoring.set(false);
                    defer(&me, move |b| {
                        b.navigation_completed(id, ok.as_bool(), status, nav, internal, source, upgrade, blocked)
                    });
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn navigation_completed(
        &mut self,
        id: i32,
        ok: bool,
        status: COREWEBVIEW2_WEB_ERROR_STATUS,
        nav: u64,
        internal: bool,
        source: String,
        upgrade: Option<(String, String)>,
        blocked: u32,
    ) {
        let Some(i) = self.index_of(id) else { return };
        self.tabs[i].loading = false;
        if let Some((host, fallback)) = upgrade
            && !ok
            && status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
        {
            if self.is_private {
                // La privada guarda sus excepciones en el cierre de NavigationStarting; acá alcanza con volver a http.
            } else {
                self.app.http_exempt.borrow_mut().insert(host.clone());
            }
            self.log("https_fallback", &[("host", json!(host)), ("reason", json!(format!("{status:?}")))]);
            if let Some(w) = &self.tabs[i].webview {
                let _ = unsafe { w.Navigate(&HSTRING::from(fallback)) };
            }
            return;
        }
        if let Some(scroll) = self.tabs[i].saved_scroll.take()
            && let Some(w) = &self.tabs[i].webview
        {
            wv::exec_script(w, &format!("window.scrollTo(...{scroll})"), None, |_| {});
        }
        if let Some(mut span) = self.tabs[i].restore_span.take() {
            span.end(ok);
        }
        if self.tabs[i].reveal_pending {
            let me = self.me.clone();
            slint::Timer::single_shot(Duration::from_millis(150), move || {
                if let Some(b) = me.upgrade() {
                    b.borrow_mut().reveal(id);
                }
            });
        }
        if ok && !internal {
            self.tabs[i].url = source; // la dirección real (con redirecciones), no la que se escribió
            if self.active == Some(id) {
                self.snapshot_soon(id, nav);
            }
            if !self.is_private {
                let (url, title) = (self.tabs[i].url.clone(), self.tabs[i].title.clone());
                self.app.data.borrow_mut().add_visit(&url, &title, Utc::now());
            }
        }
        let host = host_of(&self.tabs[i].url);
        let error = (!ok).then(|| format!("{status:?}"));
        self.log(
            "navigation_completed",
            &[("tab_id", json!(id)), ("ok", json!(ok)), ("host", json!(host)), ("blocked", json!(blocked)), ("error", json!(error))],
        );
        if self.active == Some(id) {
            self.refresh_permission_hint();
        }
        self.sync_ui(false);
        if let Some(a) = self.automation.take() {
            a.navigation_completed(self, ok);
            self.automation = Some(a);
        }
    }

    fn title_changed(&mut self, id: i32, title: String, internal: bool) {
        let Some(i) = self.index_of(id) else { return };
        let tab = &mut self.tabs[i];
        tab.title = if title.trim().is_empty() { tab.url.clone() } else { title };
        if !self.is_private && !internal {
            let (url, title) = (tab.url.clone(), tab.title.clone());
            self.app.data.borrow_mut().update_title(&url, &title);
        }
        self.sync_ui(false);
    }

    fn open_new_window_tab(&mut self, url: String, args: ICoreWebView2NewWindowRequestedEventArgs, deferral: ICoreWebView2Deferral) {
        let mut tab = Tab::new(&url, &url);
        tab.pending_new_window = Some((args, deferral));
        let id = tab.id;
        let at = self.active_index().map_or(self.tabs.len(), |i| i + 1);
        self.tabs.insert(at, tab);
        self.ensure_webview(id);
        self.activate(id);
    }

    /// Permisos: las notificaciones se niegan solas si el ajuste lo pide; en las pruebas ocultas, micrófono y cámara se
    /// permiten (dispositivos falsos de Chromium, sin diálogo). El resto lo pregunta WebView2.
    unsafe fn hook_permissions(&self, webview: &ICoreWebView2) -> windows::core::Result<()> {
        let (me, app) = (self.me.clone(), self.app.clone());
        let mut token = 0i64;
        unsafe {
            webview.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(a) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                    a.PermissionKind(&mut kind)?;
                    if kind == COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS && app.settings.borrow().block_notifications {
                        a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                        let host = host_of(&read_pwstr(|p| a.Uri(p)));
                        defer(&me, move |b| b.log("permission_denied", &[("kind", json!("notifications")), ("host", json!(host))]));
                    } else if app.automation
                        && (kind == COREWEBVIEW2_PERMISSION_KIND_MICROPHONE || kind == COREWEBVIEW2_PERMISSION_KIND_CAMERA)
                    {
                        a.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    /// Bloqueo de rastreadores: sólo llegan las peticiones que coinciden con algún filtro de la lista; se contestan con
    /// un 403 salvo que sean del propio sitio o el sitio tenga el bloqueo apagado.
    unsafe fn hook_blocking(&self, id: i32, webview: &ICoreWebView2, sh: &Rc<TabShared>) -> windows::core::Result<()> {
        if !self.app.settings.borrow().blocking_enabled {
            return Ok(());
        }
        let Some(env) = self.env.clone() else { return Ok(()) };
        for filter in self.app.block_list.url_filters() {
            wv::add_resource_filter(webview, &filter);
        }
        let (me, sh, app) = (self.me.clone(), sh.clone(), self.app.clone());
        let (is_private, private_allowed, total) = (self.is_private, self.private_allowed.clone(), self.blocked_total.clone());
        let mut token = 0i64;
        unsafe {
            webview.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(a) = args else { return Ok(()) };
                    let uri = read_pwstr(|p| a.Request()?.Uri(p));
                    let Some(host) = host_of(&uri) else { return Ok(()) };
                    if !app.block_list.is_blocked(&host) {
                        return Ok(());
                    }
                    let top = sh.top_host.borrow().clone();
                    let allowed = if is_private {
                        top.as_ref().is_some_and(|t| private_allowed.borrow().contains(t))
                    } else {
                        app.settings.borrow().is_allowed(top.as_deref())
                    };
                    if allowed {
                        return Ok(());
                    }
                    if let Some(top) = &top
                        && (host == *top || host.ends_with(&format!(".{top}")) || top.ends_with(&format!(".{host}")))
                    {
                        return Ok(());
                    }
                    let response = env.CreateWebResourceResponse(None, 403, &HSTRING::from("Blocked"), &HSTRING::new())?;
                    a.SetResponse(&response)?;
                    sh.blocked_on_page.set(sh.blocked_on_page.get() + 1);
                    total.set(total.get() + 1);
                    defer(&me, move |b| {
                        if b.active == Some(id) {
                            b.refresh_shield();
                        }
                    });
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    pub fn update(&mut self, id: i32, f: impl FnOnce(&mut Tab)) {
        if let Some(i) = self.index_of(id) {
            f(&mut self.tabs[i]);
            self.sync_ui(false);
        }
    }

    /// Abre `url` en la pestaña; las páginas propias se generan acá (`Navigate` de C#).
    pub fn load(&mut self, id: i32, url: &str) {
        let Some(i) = self.index_of(id) else { return };
        let Some(w) = self.tabs[i].webview.clone() else {
            self.tabs[i].pending_url = Some(url.to_owned());
            self.ensure_webview(id);
            return;
        };
        let tab = &mut self.tabs[i];
        tab.url = url.to_owned();
        let search_url = self.app.settings.borrow().search_url.clone();
        let html = if url == internal_pages::NEW_TAB || (url == internal_pages::HISTORY && self.is_private) {
            tab.url = internal_pages::NEW_TAB.to_owned();
            tab.sh.internal_page.set(Some(internal_pages::NEW_TAB));
            tab.title = "Nueva pestaña".to_owned();
            Some(if self.is_private {
                internal_pages::build_private_new_tab(&search_url)
            } else {
                internal_pages::build_new_tab(&self.app.data.borrow(), &search_url, local_time)
            })
        } else if url == internal_pages::HISTORY {
            tab.sh.internal_page.set(Some(internal_pages::HISTORY));
            tab.title = "Historial".to_owned();
            Some(internal_pages::build_history(&self.app.data.borrow(), 500, local_time))
        } else {
            tab.title = url.to_owned(); // hasta que llegue el título real
            None
        };
        if let Some(c) = &tab.controller {
            wv::set_background(c, html.is_some());
        }
        let result = match html {
            Some(html) => unsafe { w.NavigateToString(&HSTRING::from(html)) },
            None => unsafe { w.Navigate(&HSTRING::from(url)) }.or_else(|_| {
                let search = format!("{search_url}{}", url_input::escape_data_string(url));
                unsafe { w.Navigate(&HSTRING::from(search)) }
            }),
        };
        if let Err(e) = result {
            self.log("error", &[("where", json!("navigate")), ("message", json!(e.to_string()))]);
        }
        self.sync_ui(false);
    }

    /// Enter en la barra: navega la pestaña activa y le pasa el foco a la página.
    pub fn navigate_active(&mut self, input: &str) {
        let input = input.trim();
        let Some(id) = self.active else { return };
        if input.is_empty() {
            return;
        }
        let url = if internal_pages::is_internal(input) {
            input.to_owned()
        } else {
            url_input::resolve(input, &self.app.settings.borrow().search_url)
        };
        if let Some(ui) = self.ui.upgrade() {
            ui.invoke_blur_address();
        }
        self.load(id, &url);
        self.focus_active();
    }

    /// Escape en la barra: vuelve a mostrar la dirección y el foco va a la página.
    pub fn address_escape(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.invoke_blur_address();
        }
        self.sync_ui(true);
        self.focus_active();
    }

    pub fn focus_active(&self) {
        let Some(t) = self.active_tab() else { return };
        if t.url == internal_pages::NEW_TAB {
            if let Some(ui) = self.ui.upgrade()
                && !ui.get_address_focused()
            {
                crate::window::focus_window(self.hwnd);
                ui.invoke_focus_address();
            }
        } else if let Some(c) = &t.controller {
            let _ = unsafe { c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
    }

    /// Muestra la pestaña: despierta la descartada (foto mientras carga) o la suspendida (`ActivateAsync` de C#).
    pub fn activate(&mut self, id: i32) {
        let Some(i) = self.index_of(id) else { return };
        let now = Utc::now();
        if let Some(prev) = self.active.filter(|p| *p != id)
            && let Some(pi) = self.index_of(prev)
        {
            self.tabs[pi].last_active = now;
            if let Some(w) = self.tabs[pi].webview.clone() {
                self.save_scroll(prev, &w, |_| {});
            }
            if let Some(c) = &self.tabs[pi].controller {
                let _ = unsafe { c.SetIsVisible(false) };
            }
            self.close_find();
            self.tabs[pi].reveal_pending = false; // si estaba despertando, al volver se muestra directo
            self.hide_snapshot();
        }
        self.active = Some(id);
        self.tabs[i].last_active = now;
        match self.tabs[i].state {
            TabState::Discarded => {
                let host = host_of(&self.tabs[i].url);
                let has_snapshot = self.tabs[i].snapshot_file.is_some();
                let span = self.span("restore_tab", &[("tab_id", json!(id)), ("host", json!(host)), ("snapshot", json!(has_snapshot))]);
                self.tabs[i].restore_span = Some(span);
                // Al arrancar, la foto ya se mostró antes de crear el motor.
                if !self.tabs[i].reveal_pending
                    && !self.show_snapshot(id)
                    && let Some(ui) = self.ui.upgrade()
                {
                    ui.set_placeholder(format!("Despertando {}…", self.tabs[i].title).into());
                }
                let tab = &mut self.tabs[i];
                tab.saved_scroll = tab.last_scroll.clone();
                tab.sh.restoring.set(true);
                tab.state = TabState::Live;
                tab.pending_url = Some(tab.url.clone());
                self.ensure_webview(id);
            }
            TabState::Suspended => {
                if let Some(w) = &self.tabs[i].webview {
                    wv::set_memory_low(w, false);
                }
                self.tabs[i].state = TabState::Live;
                self.log("resume_tab", &[("tab_id", json!(id))]);
            }
            TabState::Live => {}
        }
        if self.tabs[i].controller.is_some()
            && let Some(ui) = self.ui.upgrade()
        {
            ui.set_placeholder(SharedString::new());
        }
        if let Some(ui) = self.ui.upgrade() {
            ui.invoke_blur_address();
        }
        self.show_active();
        self.focus_active();
        self.sync_ui(true);
        self.refresh_zoom();
        self.refresh_permission_hint();
    }

    pub fn select(&mut self, index: usize) {
        if let Some(id) = self.tabs.get(index).map(|t| t.id) {
            self.activate(id);
        }
    }

    pub fn close_tab_at(&mut self, index: usize) {
        if let Some(id) = self.tabs.get(index).map(|t| t.id) {
            self.close_tab(id);
        }
    }

    pub fn close_tab(&mut self, id: i32) {
        let Some(index) = self.index_of(id) else { return };
        if !internal_pages::is_internal(&self.tabs[index].url) {
            self.closed.push(self.tabs[index].url.clone());
        }
        self.dispose_webview(index);
        let tab = self.tabs.remove(index);
        if let Some(name) = tab.snapshot_file {
            let _ = std::fs::remove_file(self.snapshot_path(&name));
        }
        self.log("close_tab", &[("tab_id", json!(id))]);
        if self.tabs.is_empty() {
            self.close_window();
            return;
        }
        if self.active == Some(id) {
            self.active = None;
            let next = self.tabs[index.min(self.tabs.len() - 1)].id;
            self.activate(next);
        } else {
            self.sync_ui(false);
        }
    }

    /// Cierra la vista de la pestaña (descartar o cerrar).
    pub fn dispose_webview(&mut self, index: usize) {
        let tab = &mut self.tabs[index];
        if self.find.as_ref().is_some_and(|(fid, _)| *fid == tab.id) {
            self.find = None;
        }
        tab.webview = None;
        if let Some(c) = tab.controller.take() {
            let _ = unsafe { c.Close() };
        }
        tab.creating = false;
    }

    pub fn open_or_activate_internal(&mut self, page: &str) {
        if let Some(id) = self.tabs.iter().find(|t| t.url == page).map(|t| t.id) {
            self.activate(id);
            self.load(id, page); // refresca el contenido
        } else {
            self.new_tab(page);
        }
    }

    pub fn cycle_tab(&mut self, delta: isize) {
        let (Some(i), n) = (self.active_index(), self.tabs.len()) else { return };
        if n < 2 {
            return;
        }
        let next = (i as isize + delta).rem_euclid(n as isize) as usize;
        self.select(next);
    }

    /// Ventana cerrada: guarda la sesión, cierra las vistas y, si es la última privada, retira su perfil.
    pub fn close_window(&mut self) {
        if self.closing {
            return;
        }
        self.closing = true;
        self.tick.stop();
        self.discard_spare();
        self.save_session();
        let total = self.blocked_total.get();
        self.log("shutdown", &[("tabs", json!(self.tabs.len())), ("blocked_total", json!(total)), ("private", json!(self.is_private))]);
        let last_private = self.is_private && crate::window::private_windows_open() <= 1;
        if last_private {
            // Última ventana privada: WebView2 borra la carpeta del perfil cuando termina su proceso; la próxima usa
            // un perfil nuevo. Si el borrado no llega (cierre forzado), lo hace el próximo arranque.
            if let Some(w) = self.tabs.iter().find_map(|t| t.webview.clone())
                && let Ok(w13) = w.cast::<ICoreWebView2_13>()
                && let Ok(profile) = unsafe { w13.Profile() }
                && let Ok(p7) = profile.cast::<ICoreWebView2Profile8>()
            {
                let _ = unsafe { p7.Delete() };
            }
            self.app.retire_private_profile();
        }
        for i in 0..self.tabs.len() {
            self.dispose_webview(i);
        }
        if let Some(ui) = self.ui.upgrade() {
            let _ = ui.window().hide();
        }
        if let Some(f) = self.on_closed.take() {
            f();
        }
    }

    /// Murió un proceso de WebView2: el del navegador → todas descartadas y motor nuevo; el de una página → la activa
    /// se recarga y las de fondo quedan descartadas.
    fn process_failed(&mut self, id: i32, kind: COREWEBVIEW2_PROCESS_FAILED_KIND) {
        self.log("process_failed", &[("tab_id", json!(id)), ("kind", json!(kind.0))]);
        if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
            self.recover_browser();
        } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
            || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE
        {
            let Some(i) = self.index_of(id) else { return };
            if self.active == Some(id) {
                if let Some(w) = &self.tabs[i].webview {
                    let _ = unsafe { w.Reload() };
                }
            } else {
                self.dispose_webview(i);
                self.tabs[i].state = TabState::Discarded;
                self.sync_ui(false);
            }
        }
    }

    fn recover_browser(&mut self) {
        if self.recovering {
            return;
        }
        self.recovering = true;
        self.discard_spare(); // era del motor que se cayó
        for i in 0..self.tabs.len() {
            self.dispose_webview(i);
            self.tabs[i].state = TabState::Discarded;
        }
        let now = Utc::now();
        self.recoveries.retain(|t| *t > now - chrono::Duration::minutes(2));
        self.recoveries.push(now);
        if self.recoveries.len() > 3 {
            if let Some(ui) = self.ui.upgrade() {
                ui.set_placeholder("El motor del navegador se cayó varias veces. Revisá el log y reiniciá.".into());
            }
            self.log("recovery_gave_up", &[("recoveries", json!(self.recoveries.len()))]);
            return;
        }
        self.env = None;
        if let Err(e) = self.create_environment() {
            self.recovering = false;
            self.log("error", &[("where", json!("recover")), ("message", json!(e.to_string()))]);
        }
    }

    pub fn run(&mut self, cmd: Command) {
        use Command::*;
        let active = self.active_tab().and_then(|t| t.webview.clone());
        let back_fwd = self.active_tab().map(|t| (t.can_back, t.can_forward)).unwrap_or_default();
        match cmd {
            NewTab => {
                self.new_tab(internal_pages::NEW_TAB);
            }
            ReopenClosed => {
                if let Some(url) = self.closed.pop() {
                    self.new_tab(&url);
                }
            }
            PrivateWindow => crate::window::open(self.app.clone(), None, true),
            CloseTab => {
                if let Some(id) = self.active {
                    self.close_tab(id);
                }
            }
            FocusAddress => {
                if let Some(ui) = self.ui.upgrade() {
                    crate::window::focus_window(self.hwnd);
                    ui.invoke_focus_address();
                }
            }
            ToggleBookmark => self.toggle_bookmark(),
            History => {
                if !self.is_private {
                    self.open_or_activate_internal(internal_pages::HISTORY);
                }
            }
            Downloads => {
                if let Some(w9) = active.and_then(|w| w.cast::<ICoreWebView2_9>().ok()) {
                    let _ = unsafe { w9.OpenDefaultDownloadDialog() };
                }
            }
            Find => self.open_find(),
            Print => {
                if let Some(w16) = active.and_then(|w| w.cast::<ICoreWebView2_16>().ok()) {
                    let _ = unsafe { w16.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER) };
                }
            }
            ClearData => {
                if !self.is_private {
                    self.clear_browsing_data(true);
                }
            }
            ZoomIn => self.zoom(1),
            ZoomOut => self.zoom(-1),
            ZoomReset => self.zoom(0),
            NextTab => self.cycle_tab(1),
            PreviousTab => self.cycle_tab(-1),
            Tab(n) => self.select(n as usize),
            LastTab => self.select(self.tabs.len().saturating_sub(1)),
            Reload => {
                if let Some(w) = active {
                    let _ = unsafe { w.Reload() };
                }
            }
            Back => {
                if let Some(w) = active.filter(|_| back_fwd.0) {
                    let _ = unsafe { w.GoBack() };
                }
            }
            Forward => {
                if let Some(w) = active.filter(|_| back_fwd.1) {
                    let _ = unsafe { w.GoForward() };
                }
            }
            Fullscreen => self.set_fullscreen(!self.fullscreen.get()),
            ExitFullscreen => self.set_fullscreen(false),
        }
    }

    pub fn reload_or_stop(&mut self) {
        let Some(t) = self.active_tab() else { return };
        if let Some(w) = &t.webview {
            let _ = unsafe { if t.loading { w.Stop() } else { w.Reload() } };
        } else if let Some(id) = self.active {
            self.activate(id);
        }
    }

    pub fn toggle_bookmark(&mut self) {
        if self.is_private {
            return;
        }
        let Some(t) = self.active_tab() else { return };
        if !astro_core::browser_data::is_recordable(&t.url) {
            return;
        }
        let (url, title) = (t.url.clone(), t.title.clone());
        let added = self.app.data.borrow_mut().toggle_bookmark(&url, &title, Utc::now());
        self.app.save_data();
        self.log(if added { "bookmark_added" } else { "bookmark_removed" }, &[]);
        self.sync_ui(false);
    }

    /// Hueco de la página en píxeles físicos: debajo de las barras, dejando libre el borde para redimensionar.
    pub fn content_bounds(&self) -> RECT {
        let Some(ui) = self.ui.upgrade() else { return RECT::default() };
        let w = ui.window();
        let sf = w.scale_factor();
        let size = w.size();
        let border = (ui.get_resize_border() * sf).round() as i32;
        RECT {
            left: border,
            top: (ui.get_content_top() * sf).round() as i32,
            right: size.width as i32 - border,
            bottom: size.height as i32 - border,
        }
    }

    /// Muestra sólo la vista de la pestaña activa (salvo que esté despertando detrás de su foto).
    pub fn show_active(&mut self) {
        let bounds = self.content_bounds();
        for t in &self.tabs {
            if let Some(c) = &t.controller {
                unsafe {
                    let _ = c.SetBounds(bounds);
                    let _ = c.SetIsVisible(self.active == Some(t.id) && !t.reveal_pending);
                }
            }
        }
    }

    /// Las barras cambiaron de alto (buscar, pantalla completa): reubicar la vista cuando Slint haya hecho el layout.
    pub fn relayout_soon(&self) {
        let me = self.me.clone();
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(b) = me.upgrade() {
                b.borrow_mut().show_active();
            }
        });
    }

    pub fn set_maximized(&mut self, maximized: bool) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_win_maximized(maximized);
        }
        self.relayout_soon();
    }

    pub fn window_moved(&self) {
        for t in &self.tabs {
            if let Some(c) = &t.controller {
                let _ = unsafe { c.NotifyParentWindowPositionChanged() };
            }
        }
    }

    /// Pedido de otro arranque: pestaña nueva y ventana al frente.
    pub fn open_from_outside(&mut self, url: Option<String>, bring_to_front: bool) {
        if bring_to_front && let Some(ui) = self.ui.upgrade() {
            ui.window().set_minimized(false);
            crate::window::bring_to_front(self.hwnd);
        }
        if let Some(url) = url {
            let url = url_input::resolve(&url, &self.app.settings.borrow().search_url);
            if self.env.is_some() {
                self.new_tab(&url);
            } else {
                self.start_url = Some(url);
            }
        }
    }
}
