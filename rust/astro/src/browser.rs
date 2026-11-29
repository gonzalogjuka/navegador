//! Pestañas: una vista WebView2 (controlador) por pestaña, todas hijas de la ventana de Slint; sólo la activa está
//! visible y ocupa el hueco de la página. Los eventos de WebView2 llegan desde el bucle de mensajes y se aplican en la
//! vuelta siguiente del bucle de Slint (`defer`), así nunca se pisan con un préstamo de `Browser` en curso.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use astro_core::browser_data::BrowserData;
use astro_core::internal_pages;
use astro_core::paths::AppPaths;
use astro_core::settings::Settings;
use astro_core::url_input;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::Foundation::{HWND, RECT};
use windows::core::{BOOL, HSTRING, PWSTR};

use crate::automation::Automation;
use crate::{AppWindow, TabData};

pub type Shared = Rc<RefCell<Browser>>;

struct Tab {
    id: u64,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    /// Lo que hay que abrir cuando el controlador termine de crearse.
    pending_url: Option<String>,
    title: String,
    url: String,
    loading: bool,
    can_back: bool,
    can_forward: bool,
}

impl Tab {
    fn new(id: u64, url: &str) -> Tab {
        Tab {
            id,
            controller: None,
            webview: None,
            pending_url: Some(url.to_owned()),
            title: "Nueva pestaña".to_owned(),
            url: String::new(),
            loading: true,
            can_back: false,
            can_forward: false,
        }
    }
}

pub struct Browser {
    hwnd: HWND,
    ui: slint::Weak<AppWindow>,
    me: Weak<RefCell<Browser>>,
    paths: AppPaths,
    settings: Settings,
    data: BrowserData,
    env: Option<ICoreWebView2Environment>,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    model: Rc<VecModel<TabData>>,
    pub automation: Option<Automation>,
}

/// Aplica `f` sobre el navegador en la próxima vuelta del bucle de Slint.
fn defer(me: &Weak<RefCell<Browser>>, f: impl FnOnce(&mut Browser) + 'static) {
    let me = me.clone();
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(b) = me.upgrade() {
            f(&mut b.borrow_mut());
        }
    });
}

impl Browser {
    pub fn new(hwnd: HWND, ui: &AppWindow, paths: AppPaths, automation: Option<Automation>) -> Shared {
        let settings = Settings::load_or_create(&paths.settings());
        let data = BrowserData::load(&paths.data()).unwrap_or_default();
        let model = Rc::new(VecModel::<TabData>::default());
        ui.set_tabs(ModelRc::from(model.clone()));
        Rc::new_cyclic(|me| {
            RefCell::new(Browser {
                hwnd,
                ui: ui.as_weak(),
                me: me.clone(),
                paths,
                settings,
                data,
                env: None,
                tabs: Vec::new(),
                active: 0,
                next_id: 1,
                model,
                automation,
            })
        })
    }

    /// Crea el entorno de WebView2 (perfil en `<datos>\WebView2`, el mismo que usa la versión C#).
    pub fn start(&mut self) -> windows::core::Result<()> {
        let me = self.me.clone();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, env| {
            let env = result.and(env.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER)));
            defer(&me, move |b| match env {
                Ok(env) => {
                    b.env = Some(env);
                    let pending: Vec<u64> = b.tabs.iter().filter(|t| t.controller.is_none()).map(|t| t.id).collect();
                    for id in pending {
                        b.create_controller(id);
                    }
                }
                Err(e) => b.log(&format!("entorno WebView2 falló: {e}")),
            });
            Ok(())
        }));
        let folder = HSTRING::from(self.paths.web_view_data().as_os_str());
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                windows::core::PCWSTR::null(),
                &folder,
                None::<&ICoreWebView2EnvironmentOptions>,
                &handler,
            )
        }
    }

    pub fn log(&self, line: &str) {
        if let Some(a) = &self.automation {
            a.log(line);
        }
    }

    pub fn new_tab(&mut self, url: &str) {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab::new(id, url));
        self.active = self.tabs.len() - 1;
        if self.env.is_some() {
            self.create_controller(id);
        }
        self.show_active();
        self.sync_ui();
        if url == internal_pages::NEW_TAB {
            if let Some(ui) = self.ui.upgrade() {
                ui.set_address(SharedString::new());
                ui.invoke_focus_address();
            }
        }
    }

    fn index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn create_controller(&mut self, id: u64) {
        let Some(env) = self.env.clone() else { return };
        let me = self.me.clone();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
            let controller =
                result.and(controller.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER)));
            defer(&me, move |b| match controller {
                Ok(c) => b.controller_ready(id, c),
                Err(e) => b.log(&format!("controlador WebView2 falló: {e}")),
            });
            Ok(())
        }));
        if let Err(e) = unsafe { env.CreateCoreWebView2Controller(self.hwnd, &handler) } {
            self.log(&format!("CreateCoreWebView2Controller: {e}"));
        }
    }

    fn controller_ready(&mut self, id: u64, controller: ICoreWebView2Controller) {
        let Some(i) = self.index_of(id) else {
            // La pestaña se cerró mientras se creaba.
            let _ = unsafe { controller.Close() };
            return;
        };
        let webview = match unsafe { controller.CoreWebView2() } {
            Ok(w) => w,
            Err(e) => return self.log(&format!("CoreWebView2: {e}")),
        };
        if let Err(e) = self.hook_events(id, &controller, &webview) {
            self.log(&format!("eventos WebView2: {e}"));
        }
        let url = self.tabs[i].pending_url.take();
        self.tabs[i].controller = Some(controller);
        self.tabs[i].webview = Some(webview);
        self.show_active();
        if let Some(url) = url {
            self.load(i, &url);
        }
    }

    fn hook_events(&self, id: u64, controller: &ICoreWebView2Controller, webview: &ICoreWebView2) -> windows::core::Result<()> {
        let mut token = 0i64;
        unsafe {
            let me = self.me.clone();
            webview.add_DocumentTitleChanged(
                &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
                    let title = sender.map(|w| read_pwstr(|p| w.DocumentTitle(p))).unwrap_or_default();
                    defer(&me, move |b| b.update(id, |t| t.title = title));
                    Ok(())
                })),
                &mut token,
            )?;
            let me = self.me.clone();
            webview.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                    let url = sender.map(|w| read_pwstr(|p| w.Source(p))).unwrap_or_default();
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
            let me = self.me.clone();
            webview.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, _| {
                    defer(&me, move |b| b.update(id, |t| t.loading = true));
                    Ok(())
                })),
                &mut token,
            )?;
            let me = self.me.clone();
            webview.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                    let mut ok = BOOL::default();
                    if let Some(a) = args {
                        a.IsSuccess(&mut ok)?;
                    }
                    let url = sender.map(|w| read_pwstr(|p| w.Source(p))).unwrap_or_default();
                    defer(&me, move |b| {
                        b.update(id, |t| t.loading = false);
                        b.log(&format!("navegacion {} {url}", if ok.as_bool() { "ok" } else { "fallo" }));
                        if let Some(a) = b.automation.take() {
                            a.navigation_completed(b);
                            b.automation = Some(a);
                        }
                    });
                    Ok(())
                })),
                &mut token,
            )?;
            // window.open y target=_blank: pestaña nueva en esta ventana.
            let me = self.me.clone();
            webview.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        a.SetHandled(true)?;
                        let url = read_pwstr(|p| a.Uri(p));
                        defer(&me, move |b| b.new_tab(&url));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            // Atajos con el foco dentro de la página.
            let me = self.me.clone();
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
                    if let Some(cmd) = crate::shortcuts::command(vk) {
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

    fn update(&mut self, id: u64, f: impl FnOnce(&mut Tab)) {
        if let Some(i) = self.index_of(id) {
            f(&mut self.tabs[i]);
            self.sync_ui();
        }
    }

    /// Abre `url` en la pestaña `i`; las páginas internas se generan acá.
    fn load(&mut self, i: usize, url: &str) {
        let Some(w) = self.tabs[i].webview.clone() else {
            self.tabs[i].pending_url = Some(url.to_owned());
            return;
        };
        let result = if url == internal_pages::NEW_TAB {
            let html = internal_pages::build_new_tab(&self.data, &self.settings.search_url, local_time);
            self.tabs[i].title = "Nueva pestaña".to_owned();
            unsafe { w.NavigateToString(&HSTRING::from(html)) }
        } else if url == internal_pages::HISTORY {
            let html = internal_pages::build_history(&self.data, 500, local_time);
            self.tabs[i].title = "Historial".to_owned();
            unsafe { w.NavigateToString(&HSTRING::from(html)) }
        } else {
            unsafe { w.Navigate(&HSTRING::from(url)) }
        };
        if let Err(e) = result {
            self.log(&format!("Navigate {url}: {e}"));
        }
    }

    pub fn navigate_active(&mut self, input: &str) {
        let input = input.trim();
        if input.is_empty() || self.tabs.is_empty() {
            return;
        }
        let url = if internal_pages::is_internal(input) {
            input.to_owned()
        } else {
            url_input::resolve(input, &self.settings.search_url)
        };
        let i = self.active;
        if let Some(ui) = self.ui.upgrade() {
            ui.invoke_blur_address();
        }
        self.load(i, &url);
        if let Some(c) = &self.tabs[i].controller {
            let _ = unsafe { c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
    }

    pub fn select(&mut self, i: usize) {
        if i < self.tabs.len() {
            self.active = i;
            if let Some(ui) = self.ui.upgrade() {
                ui.invoke_blur_address();
            }
            self.show_active();
            self.sync_ui();
        }
    }

    pub fn close(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(i);
        if let Some(c) = tab.controller {
            let _ = unsafe { c.Close() };
        }
        if self.tabs.is_empty() {
            self.shutdown();
            let _ = slint::quit_event_loop();
            return;
        }
        if self.active >= i && self.active > 0 {
            self.active -= 1;
        }
        self.show_active();
        self.sync_ui();
    }

    pub fn shutdown(&mut self) {
        for t in self.tabs.drain(..) {
            if let Some(c) = t.controller {
                let _ = unsafe { c.Close() };
            }
        }
    }

    pub fn run(&mut self, cmd: crate::shortcuts::Command) {
        use crate::shortcuts::Command::*;
        let active = self.tabs.get(self.active).and_then(|t| t.webview.clone());
        match cmd {
            NewTab => self.new_tab(internal_pages::NEW_TAB),
            CloseTab => self.close(self.active),
            FocusAddress => {
                if let Some(ui) = self.ui.upgrade() {
                    crate::focus_window(self.hwnd);
                    ui.invoke_focus_address();
                }
            }
            Reload => {
                if let Some(w) = active {
                    let _ = unsafe { w.Reload() };
                }
            }
            Back => {
                if let Some(w) = active {
                    let _ = unsafe { w.GoBack() };
                }
            }
            Forward => {
                if let Some(w) = active {
                    let _ = unsafe { w.GoForward() };
                }
            }
            NextTab => self.select((self.active + 1) % self.tabs.len().max(1)),
        }
    }

    pub fn reload_or_stop(&mut self) {
        let Some(t) = self.tabs.get(self.active) else { return };
        if let Some(w) = &t.webview {
            let _ = unsafe { if t.loading { w.Stop() } else { w.Reload() } };
        }
    }

    pub fn toggle_bookmark(&mut self) {
        let Some(t) = self.tabs.get(self.active) else { return };
        let (url, title) = (t.url.clone(), t.title.clone());
        self.data.toggle_bookmark(&url, &title, chrono::Utc::now());
        if let Err(e) = self.data.save(&self.paths.data()) {
            self.log(&format!("guardar data.json: {e}"));
        }
        self.sync_ui();
    }

    /// Muestra sólo la vista de la pestaña activa, en el hueco de la página.
    pub fn show_active(&mut self) {
        let bounds = self.content_bounds();
        for (i, t) in self.tabs.iter().enumerate() {
            if let Some(c) = &t.controller {
                unsafe {
                    if i == self.active {
                        let _ = c.SetBounds(bounds);
                        let _ = c.SetIsVisible(true);
                    } else {
                        let _ = c.SetIsVisible(false);
                    }
                }
            }
        }
    }

    pub fn set_maximized(&mut self, maximized: bool) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_win_maximized(maximized);
        }
        self.show_active();
    }

    pub fn window_moved(&self) {
        for t in &self.tabs {
            if let Some(c) = &t.controller {
                let _ = unsafe { c.NotifyParentWindowPositionChanged() };
            }
        }
    }

    /// Hueco de la página en píxeles físicos: debajo de la barra, dejando libre el borde para redimensionar.
    fn content_bounds(&self) -> RECT {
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

    pub fn sync_ui(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let rows: Vec<TabData> = self
            .tabs
            .iter()
            .map(|t| TabData { title: SharedString::from(&t.title), loading: t.loading, sleeping: false })
            .collect();
        if self.model.row_count() == rows.len() {
            for (i, r) in rows.into_iter().enumerate() {
                if self.model.row_data(i).as_ref() != Some(&r) {
                    self.model.set_row_data(i, r);
                }
            }
        } else {
            self.model.set_vec(rows);
        }
        ui.set_active_tab(self.active as i32);
        if let Some(t) = self.tabs.get(self.active) {
            ui.set_loading(t.loading);
            ui.set_can_back(t.can_back);
            ui.set_can_forward(t.can_forward);
            ui.set_bookmarked(self.data.is_bookmarked(&t.url));
            // No pisar lo que el usuario está escribiendo.
            if !ui.get_address_focused() {
                let shown = if t.url.starts_with("data:") || t.url == internal_pages::NEW_TAB { "" } else { &t.url };
                ui.set_address(SharedString::from(shown));
            }
            ui.set_window_title(format!("{} - Astro", t.title).into());
        }
    }

    pub fn tab_summary(&self) -> Vec<(String, String, bool)> {
        self.tabs.iter().map(|t| (t.title.clone(), t.url.clone(), t.loading)).collect()
    }

    pub fn active_index(&self) -> usize {
        self.active
    }
}

/// Lee un texto que WebView2 devuelve por puntero (y lo libera).
fn read_pwstr(get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut p = PWSTR::null();
    if get(&mut p).is_err() || p.is_null() {
        return String::new();
    }
    take_pwstr(p)
}

fn local_time(t: chrono::DateTime<chrono::Utc>) -> chrono::NaiveDateTime {
    t.with_timezone(&chrono::Local).naive_local()
}
