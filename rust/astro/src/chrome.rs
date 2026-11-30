//! Todo lo que rodea a la página: estado de la barra (dirección, candado, escudo, favorito, zoom), pantalla completa,
//! buscar en la página, permisos del sitio, menús (principal y de cada pestaña) y borrar datos de navegación.

use astro_core::browser_data;
use astro_core::internal_pages;
use astro_core::url_input::host_of;
use chrono::Utc;
use serde_json::json;
use slint::{ComponentHandle, Model, SharedString};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::UI::WindowsAndMessaging::{
    IDOK, MB_DEFBUTTON2, MB_ICONWARNING, MB_OKCANCEL, MessageBoxW,
};
use windows::core::{HSTRING, Interface};

use crate::browser::{Browser, defer, read_pwstr};
use crate::menu::{Menu, MenuItem};
use crate::TabData;

const ZOOM_STEPS: [f64; 17] = [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];

/// Siempre en el menú del candado; los demás permisos aparecen sólo si el sitio tiene algo guardado.
const MAIN_PERMISSIONS: [(COREWEBVIEW2_PERMISSION_KIND, &str); 3] = [
    (COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, "Micrófono"),
    (COREWEBVIEW2_PERMISSION_KIND_CAMERA, "Cámara"),
    (COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, "Ubicación"),
];

fn permission_label(kind: COREWEBVIEW2_PERMISSION_KIND) -> String {
    match kind {
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => "Notificaciones".into(),
        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => "Leer el portapapeles".into(),
        COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS => "Varias descargas automáticas".into(),
        COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE => "Archivos".into(),
        COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY => "Reproducción automática".into(),
        COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS => "Fuentes del equipo".into(),
        COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES => "Dispositivos MIDI".into(),
        COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT => "Ventanas en varias pantallas".into(),
        k => MAIN_PERMISSIONS.iter().find(|(m, _)| *m == k).map_or(format!("Permiso {}", k.0), |(_, l)| (*l).into()),
    }
}

fn state_label(state: COREWEBVIEW2_PERMISSION_STATE) -> &'static str {
    match state {
        COREWEBVIEW2_PERMISSION_STATE_ALLOW => "Permitir",
        COREWEBVIEW2_PERMISSION_STATE_DENY => "Bloquear",
        _ => "Preguntar",
    }
}

/// `https://sitio:puerto` en minúsculas, sólo para http/https (`OriginOf` de C#).
pub fn origin_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if u.scheme() != "https" && u.scheme() != "http" {
        return None;
    }
    Some(u.origin().ascii_serialization().to_lowercase())
}

impl Browser {
    /// Pasa el estado de las pestañas a la interfaz. `force_address`: al cambiar de pestaña, aunque la barra tenga el
    /// foco.
    pub fn sync_ui(&self, force_address: bool) {
        let Some(ui) = self.ui.upgrade() else { return };
        let rows: Vec<TabData> = self
            .tabs
            .iter()
            .map(|t| TabData { title: SharedString::from(&t.title), loading: t.loading, sleeping: t.is_sleeping() })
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
        ui.set_active_tab(self.active_index().map_or(-1, |i| i as i32));
        let Some(t) = self.active_tab() else { return };
        ui.set_loading(t.loading);
        ui.set_can_back(t.can_back);
        ui.set_can_forward(t.can_forward);
        let url = t.url.as_str();
        if force_address || !ui.get_address_focused() {
            let shown = if url == internal_pages::NEW_TAB || url.starts_with("data:") { "" } else { url };
            ui.set_address(SharedString::from(shown));
        }
        let lower = url.to_ascii_lowercase();
        let security = if self.media_blocked_origin.is_some() && self.media_blocked_origin == origin_of(url) {
            "blocked"
        } else if lower.starts_with("https://") {
            "https"
        } else if lower.starts_with("http://") {
            "http"
        } else {
            ""
        };
        ui.set_security(security.into());
        let recordable = browser_data::is_recordable(url);
        ui.set_can_bookmark(!self.is_private && recordable);
        ui.set_bookmarked(!self.is_private && self.app.data.borrow().is_bookmarked(url));
        let suffix = if self.is_private { "Astro (privada)" } else { "Astro" };
        ui.set_window_title(format!("{} — {suffix}", t.title).into());
        self.refresh_shield();
    }

    pub fn is_site_allowed(&self, host: Option<&str>) -> bool {
        if self.is_private {
            host.is_some_and(|h| self.private_allowed.borrow().contains(h))
        } else {
            self.app.settings.borrow().is_allowed(host)
        }
    }

    /// Escudo: cuántos rastreadores se bloquearon en esta página; naranja si el bloqueo está apagado en el sitio.
    pub fn refresh_shield(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let enabled = self.app.settings.borrow().blocking_enabled;
        ui.set_shield_visible(enabled);
        if !enabled {
            return;
        }
        let Some(t) = self.active_tab() else { return };
        let host = t.sh.top_host.borrow().clone();
        let allowed = self.is_site_allowed(host.as_deref());
        let on_page = t.sh.blocked_on_page.get();
        ui.set_shield_allowed(allowed);
        ui.set_shield_count(if allowed || on_page == 0 { SharedString::new() } else { on_page.to_string().into() });
    }

    pub fn shield_clicked(&mut self) {
        if !self.app.settings.borrow().blocking_enabled {
            return;
        }
        let Some(t) = self.active_tab() else { return };
        let Some(host) = t.sh.top_host.borrow().clone() else { return };
        let allowed = if self.is_private {
            let mut set = self.private_allowed.borrow_mut();
            if set.remove(&host) {
                false
            } else {
                set.insert(host.clone());
                true
            }
        } else {
            let allowed = self.app.settings.borrow_mut().toggle_allowed(&host);
            self.app.save_settings();
            allowed
        };
        self.log(if allowed { "site_allowed" } else { "site_blocked" }, &[("host", json!(host))]);
        if let Some(w) = self.active_tab().and_then(|t| t.webview.clone()) {
            let _ = unsafe { w.Reload() };
        }
        self.refresh_shield();
    }

    // ---------- Zoom y pantalla completa ----------

    fn active_zoom(&self) -> f64 {
        let mut z = 1.0;
        if let Some(c) = self.active_tab().and_then(|t| t.controller.clone()) {
            let _ = unsafe { c.ZoomFactor(&mut z) };
        }
        z
    }

    pub fn refresh_zoom(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let z = self.active_zoom();
        ui.set_zoom_text(if (z - 1.0).abs() < 0.001 { SharedString::new() } else { format!("{:.0} %", z * 100.0).into() });
    }

    /// +1 acerca, -1 aleja, 0 vuelve a 100 %, por los mismos pasos que Chrome.
    pub fn zoom(&mut self, direction: i32) {
        let Some(c) = self.active_tab().and_then(|t| t.controller.clone()) else { return };
        let current = self.active_zoom();
        let next = match direction {
            0 => 1.0,
            d if d > 0 => ZOOM_STEPS.iter().copied().find(|s| *s > current + 0.001).unwrap_or(ZOOM_STEPS[ZOOM_STEPS.len() - 1]),
            _ => ZOOM_STEPS.iter().rev().copied().find(|s| *s < current - 0.001).unwrap_or(ZOOM_STEPS[0]),
        };
        let _ = unsafe { c.SetZoomFactor(next) };
        self.refresh_zoom();
    }

    /// Pantalla completa (F11 o un video): sin barras ni bordes.
    pub fn set_fullscreen(&mut self, on: bool) {
        if self.fullscreen.get() == on {
            return;
        }
        self.fullscreen.set(on);
        if let Some(ui) = self.ui.upgrade() {
            ui.set_fullscreen(on);
            ui.window().set_fullscreen(on);
        }
        self.relayout_soon();
    }

    // ---------- Buscar en la página ----------

    pub fn open_find(&mut self) {
        let Some(t) = self.active_tab() else { return };
        if t.webview.is_none() || t.sh.internal_page.get().is_some() {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        ui.set_find_visible(true);
        crate::window::focus_window(self.hwnd);
        ui.invoke_focus_find();
        self.relayout_soon();
        let text = ui.get_find_text().to_string();
        if !text.is_empty() {
            self.start_find(&text);
        }
    }

    pub fn close_find(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        if !ui.get_find_visible() {
            return;
        }
        ui.set_find_visible(false);
        ui.set_find_count(SharedString::new());
        if let Some((_, f)) = self.find.take() {
            let _ = unsafe { f.Stop() };
        }
        self.relayout_soon();
        self.focus_active();
    }

    pub fn start_find(&mut self, text: &str) {
        let Some(t) = self.active_tab() else { return };
        let (id, Some(w)) = (t.id, t.webview.clone()) else { return };
        let Some(find) = w.cast::<ICoreWebView2_28>().ok().and_then(|w| unsafe { w.Find() }.ok()) else { return };
        if text.is_empty() {
            let _ = unsafe { find.Stop() };
            if let Some(ui) = self.ui.upgrade() {
                ui.set_find_count(SharedString::new());
            }
            return;
        }
        if self.find.as_ref().is_none_or(|(fid, _)| *fid != id) {
            let mut token = 0i64;
            let me = self.me.clone();
            let _ = unsafe {
                find.add_MatchCountChanged(
                    &FindMatchCountChangedEventHandler::create(Box::new(move |_, _| {
                        defer(&me, |b| b.update_find_count());
                        Ok(())
                    })),
                    &mut token,
                )
            };
            let me = self.me.clone();
            let _ = unsafe {
                find.add_ActiveMatchIndexChanged(
                    &FindActiveMatchIndexChangedEventHandler::create(Box::new(move |_, _| {
                        defer(&me, |b| b.update_find_count());
                        Ok(())
                    })),
                    &mut token,
                )
            };
            self.find = Some((id, find.clone()));
        }
        let Some(env15) = self.env.as_ref().and_then(|e| e.cast::<ICoreWebView2Environment15>().ok()) else { return };
        let me = self.me.clone();
        unsafe {
            let Ok(options) = env15.CreateFindOptions() else { return };
            let _ = options.SetFindTerm(&HSTRING::from(text));
            let _ = options.SetSuppressDefaultFindDialog(true);
            let _ = options.SetShouldHighlightAllMatches(true);
            let started = find.Start(
                &options,
                &FindStartCompletedHandler::create(Box::new(move |res| {
                    defer(&me, move |b| {
                        if let Err(e) = res {
                            b.log("error", &[("where", json!("find")), ("message", json!(e.to_string()))]);
                        }
                        b.update_find_count();
                    });
                    Ok(())
                })),
            );
            if let Err(e) = started {
                self.log("error", &[("where", json!("find_start")), ("message", json!(e.to_string()))]);
            }
        }
    }

    fn update_find_count(&self) {
        let (Some(ui), Some((id, f))) = (self.ui.upgrade(), &self.find) else { return };
        if self.active != Some(*id) {
            return;
        }
        let (mut count, mut index) = (0i32, 0i32);
        unsafe {
            let _ = f.MatchCount(&mut count);
            let _ = f.ActiveMatchIndex(&mut index);
        }
        let text = if ui.get_find_text().is_empty() {
            String::new()
        } else if count == 0 {
            "Sin resultados".into()
        } else {
            // WebView2 da el índice de la coincidencia activa desde 1 (medido: "1" con una sola coincidencia).
            format!("{} de {count}", index.clamp(1, count))
        };
        ui.set_find_count(text.into());
    }

    pub fn find_step(&self, forward: bool) {
        if let Some((_, f)) = &self.find {
            let _ = unsafe { if forward { f.FindNext() } else { f.FindPrevious() } };
        }
    }

    // ---------- Permisos del sitio (candado) ----------

    /// Permisos guardados de `origin` (los que no están en "Preguntar").
    fn site_permissions(
        w: &ICoreWebView2,
        origin: String,
        done: impl FnOnce(Option<Vec<(COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_STATE)>>) + 'static,
    ) {
        let Some(p4) = w
            .cast::<ICoreWebView2_13>()
            .ok()
            .and_then(|w| unsafe { w.Profile() }.ok())
            .and_then(|p| p.cast::<ICoreWebView2Profile4>().ok())
        else {
            return done(None);
        };
        let slot = std::rc::Rc::new(std::cell::Cell::new(Some(Box::new(done) as Box<dyn FnOnce(_)>)));
        let s2 = slot.clone();
        let handler = GetNonDefaultPermissionSettingsCompletedHandler::create(Box::new(move |res, view| {
            let mut out = Vec::new();
            if res.is_ok()
                && let Some(view) = view
            {
                let mut count = 0u32;
                unsafe {
                    let _ = view.Count(&mut count);
                    for i in 0..count {
                        let Ok(s) = view.GetValueAtIndex(i) else { continue };
                        let o = read_pwstr(|p| s.PermissionOrigin(p));
                        if origin_of(&o).as_deref() != Some(origin.as_str()) {
                            continue;
                        }
                        let (mut k, mut st) = (COREWEBVIEW2_PERMISSION_KIND::default(), COREWEBVIEW2_PERMISSION_STATE::default());
                        let _ = s.PermissionKind(&mut k);
                        let _ = s.PermissionState(&mut st);
                        out.push((k, st));
                    }
                }
            }
            if let Some(f) = s2.take() {
                f(res.is_ok().then_some(out));
            }
            Ok(())
        }));
        if unsafe { p4.GetNonDefaultPermissionSettings(&handler) }.is_err()
            && let Some(f) = slot.take()
        {
            f(None);
        }
    }

    /// Si la pestaña activa tiene el micrófono o la cámara bloqueados, el candado lo avisa.
    pub fn refresh_permission_hint(&self) {
        let Some(t) = self.active_tab() else { return };
        let (Some(w), Some(origin)) = (t.webview.clone(), origin_of(&t.url)) else { return };
        if t.sh.internal_page.get().is_some() {
            return;
        }
        let (me, id, o2) = (self.me.clone(), t.id, origin.clone());
        Self::site_permissions(&w, origin, move |perms| {
            let Some(perms) = perms else { return };
            let blocked = perms.iter().any(|(k, s)| {
                (*k == COREWEBVIEW2_PERMISSION_KIND_MICROPHONE || *k == COREWEBVIEW2_PERMISSION_KIND_CAMERA)
                    && *s == COREWEBVIEW2_PERMISSION_STATE_DENY
            });
            defer(&me, move |b| {
                if b.active != Some(id) {
                    return;
                }
                let new = blocked.then_some(o2);
                if new != b.media_blocked_origin {
                    b.media_blocked_origin = new;
                    b.sync_ui(false);
                }
            });
        });
    }

    pub fn lock_clicked(&mut self) {
        let Some(t) = self.active_tab() else { return };
        let (Some(w), Some(origin)) = (t.webview.clone(), origin_of(&t.url)) else { return };
        if t.sh.internal_page.get().is_some() {
            return;
        }
        let (me, id) = (self.me.clone(), t.id);
        let o2 = origin.clone();
        Self::site_permissions(&w, origin, move |perms| {
            let Some(perms) = perms else { return };
            defer(&me, move |b| b.show_permission_menu(id, o2, perms));
        });
    }

    fn show_permission_menu(&mut self, id: i32, origin: String, perms: Vec<(COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_STATE)>) {
        if self.active != Some(id) {
            return;
        }
        let host = host_of(&origin).unwrap_or_default();
        let mut kinds: Vec<(COREWEBVIEW2_PERMISSION_KIND, String)> = MAIN_PERMISSIONS.iter().map(|(k, l)| (*k, (*l).to_owned())).collect();
        for (k, _) in &perms {
            if !kinds.iter().any(|(m, _)| m == k) {
                kinds.push((*k, permission_label(*k)));
            }
        }
        let states = [COREWEBVIEW2_PERMISSION_STATE_DEFAULT, COREWEBVIEW2_PERMISSION_STATE_ALLOW, COREWEBVIEW2_PERMISSION_STATE_DENY];
        let mut menu = Menu::new();
        menu.push(MenuItem::label(format!("Permisos de {host}")));
        menu.push(MenuItem::Separator);
        let mut actions: Vec<(COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_STATE)> = Vec::new();
        for (kind, label) in &kinds {
            let current = perms.iter().find(|(k, _)| k == kind).map_or(COREWEBVIEW2_PERMISSION_STATE_DEFAULT, |(_, s)| *s);
            let mut sub = Menu::new();
            for state in states {
                actions.push((*kind, state));
                sub.push(MenuItem::action(actions.len() as u32, state_label(state)).checked(state == current));
            }
            menu.push(MenuItem::Submenu(label.clone(), sub));
        }
        const RESET: u32 = 1000;
        if !perms.is_empty() {
            menu.push(MenuItem::Separator);
            menu.push(MenuItem::action(RESET, "Restablecer los permisos de este sitio"));
        }
        let chosen = self.track_menu(&menu, "permissions");
        if chosen == RESET {
            for (k, _) in &perms {
                self.set_site_permission(id, &origin, *k, COREWEBVIEW2_PERMISSION_STATE_DEFAULT, false);
            }
            if let Some(w) = self.index_of(id).and_then(|i| self.tabs[i].webview.clone()) {
                let _ = unsafe { w.Reload() };
            }
        } else if let Some((kind, state)) = chosen.checked_sub(1).and_then(|i| actions.get(i as usize)).copied() {
            self.set_site_permission(id, &origin, kind, state, true);
        }
    }

    /// Guarda el permiso y recarga la página: los sitios leen el permiso al cargar.
    fn set_site_permission(&self, id: i32, origin: &str, kind: COREWEBVIEW2_PERMISSION_KIND, state: COREWEBVIEW2_PERMISSION_STATE, reload: bool) {
        let Some(w) = self.index_of(id).and_then(|i| self.tabs[i].webview.clone()) else { return };
        let Some(p4) = w
            .cast::<ICoreWebView2_13>()
            .ok()
            .and_then(|w| unsafe { w.Profile() }.ok())
            .and_then(|p| p.cast::<ICoreWebView2Profile4>().ok())
        else {
            return;
        };
        let (me, host) = (self.me.clone(), host_of(origin));
        let handler = SetPermissionStateCompletedHandler::create(Box::new(move |res| {
            let ok = res.is_ok();
            let w = w.clone();
            defer(&me, move |b| {
                if !ok {
                    return b.log("error", &[("where", json!("set_permission"))]);
                }
                b.log("site_permission", &[("host", json!(host)), ("kind", json!(kind.0)), ("state", json!(state.0))]);
                if reload {
                    let _ = unsafe { w.Reload() };
                }
                b.refresh_permission_hint();
            });
            Ok(())
        }));
        let _ = unsafe { p4.SetPermissionState(kind, &HSTRING::from(origin), state, &handler) };
    }

    // ---------- Menús ----------

    /// Muestra un menú nativo bajo el puntero y devuelve el comando elegido (0 = ninguno). En las pruebas ocultas no se
    /// abre (es modal y quedaría en el borde de la pantalla): se anota en el log.
    pub fn track_menu(&self, menu: &Menu, name: &str) -> u32 {
        if let Some(a) = &self.automation {
            a.menu_shown(name, &menu.labels());
            return 0;
        }
        menu.track(self.hwnd)
    }

    pub fn open_menu(&mut self) {
        const NEW_TAB: u32 = 1;
        const PRIVATE: u32 = 2;
        const TOGGLE_BOOKMARK: u32 = 3;
        const HISTORY: u32 = 4;
        const DOWNLOADS: u32 = 5;
        const ZOOM_IN: u32 = 6;
        const ZOOM_OUT: u32 = 7;
        const ZOOM_RESET: u32 = 8;
        const FIND: u32 = 9;
        const PRINT: u32 = 10;
        const CLEAR: u32 = 11;
        const ABOUT: u32 = 12;
        const BOOKMARK_BASE: u32 = 100;

        let has_core = self.active_tab().is_some_and(|t| t.webview.is_some());
        let is_site = has_core && self.active_tab().is_some_and(|t| t.sh.internal_page.get().is_none());
        let (summary, over) = self.memory_summary();
        let mut menu = Menu::new();
        menu.push(MenuItem::label(if over { format!("⚠ {summary}") } else { summary }));
        menu.push(MenuItem::Separator);
        menu.push(MenuItem::action(NEW_TAB, "Nueva pestaña\tCtrl+T"));
        menu.push(MenuItem::action(PRIVATE, "Nueva ventana privada\tCtrl+Shift+N"));
        menu.push(MenuItem::Separator);
        let bookmarks: Vec<(String, String)> = if self.is_private {
            Vec::new()
        } else {
            self.app.data.borrow().bookmarks.iter().map(|b| (b.url.clone(), b.title.clone())).collect()
        };
        if !self.is_private {
            let url = self.active_tab().map(|t| t.url.clone()).unwrap_or_default();
            let mut favorites = Menu::new();
            let bookmarked = self.app.data.borrow().is_bookmarked(&url);
            favorites.push(
                MenuItem::action(TOGGLE_BOOKMARK, if bookmarked { "Quitar esta página\tCtrl+D" } else { "Agregar esta página\tCtrl+D" })
                    .enabled(browser_data::is_recordable(&url)),
            );
            if !bookmarks.is_empty() {
                favorites.push(MenuItem::Separator);
            }
            for (i, (_, title)) in bookmarks.iter().enumerate() {
                let short: String = if title.chars().count() > 60 { title.chars().take(60).collect::<String>() + "…" } else { title.clone() };
                favorites.push(MenuItem::action(BOOKMARK_BASE + i as u32, short));
            }
            menu.push(MenuItem::Submenu("Favoritos".into(), favorites));
            menu.push(MenuItem::action(HISTORY, "Historial\tCtrl+H"));
        }
        menu.push(MenuItem::action(DOWNLOADS, "Descargas\tCtrl+J").enabled(has_core));
        menu.push(MenuItem::Separator);
        menu.push(MenuItem::action(ZOOM_IN, "Acercar\tCtrl++").enabled(has_core));
        menu.push(MenuItem::action(ZOOM_OUT, "Alejar\tCtrl+-").enabled(has_core));
        menu.push(MenuItem::action(ZOOM_RESET, "Tamaño normal\tCtrl+0").enabled(has_core));
        menu.push(MenuItem::Separator);
        menu.push(MenuItem::action(FIND, "Buscar en la página\tCtrl+F").enabled(is_site));
        menu.push(MenuItem::action(PRINT, "Imprimir\tCtrl+P").enabled(is_site));
        menu.push(MenuItem::Separator);
        menu.push(MenuItem::action(CLEAR, "Borrar datos de navegación…\tCtrl+Shift+Supr").enabled(!self.is_private));
        menu.push(MenuItem::action(ABOUT, "Acerca de Astro"));

        use crate::shortcuts::Command;
        match self.track_menu(&menu, "main") {
            NEW_TAB => self.run(Command::NewTab),
            PRIVATE => self.run(Command::PrivateWindow),
            TOGGLE_BOOKMARK => self.toggle_bookmark(),
            HISTORY => self.run(Command::History),
            DOWNLOADS => self.run(Command::Downloads),
            ZOOM_IN => self.zoom(1),
            ZOOM_OUT => self.zoom(-1),
            ZOOM_RESET => self.zoom(0),
            FIND => self.open_find(),
            PRINT => self.run(Command::Print),
            CLEAR => self.clear_browsing_data(true),
            ABOUT => {
                if let Some(ui) = self.ui.upgrade() {
                    ui.set_show_about(true);
                }
            }
            n if n >= BOOKMARK_BASE => {
                if let (Some((url, _)), Some(id)) = (bookmarks.get((n - BOOKMARK_BASE) as usize), self.active) {
                    let url = url.clone();
                    self.load(id, &url);
                }
            }
            _ => {}
        }
    }

    /// Clic derecho en una pestaña.
    pub fn tab_menu(&mut self, index: usize) {
        let Some(t) = self.tabs.get(index) else { return };
        let id = t.id;
        let can_sleep = self.active != Some(id) && t.state != astro_core::hibernation::TabState::Discarded;
        let mut menu = Menu::new();
        menu.push(MenuItem::action(1, "Recargar"));
        menu.push(MenuItem::action(2, "Duplicar"));
        menu.push(MenuItem::action(3, "Dormir ahora").enabled(can_sleep));
        menu.push(MenuItem::Separator);
        menu.push(MenuItem::action(4, "Cerrar las demás pestañas"));
        menu.push(MenuItem::action(5, "Cerrar\tCtrl+W"));
        match self.track_menu(&menu, "tab") {
            1 => match self.index_of(id).and_then(|i| self.tabs[i].webview.clone()) {
                Some(w) => {
                    let _ = unsafe { w.Reload() };
                }
                None => self.activate(id),
            },
            2 => {
                if let Some(url) = self.index_of(id).map(|i| self.tabs[i].url.clone()) {
                    self.new_tab(&url);
                }
            }
            3 => {
                self.sleep_now(id);
            }
            4 => {
                let others: Vec<i32> = self.tabs.iter().map(|t| t.id).filter(|t| *t != id).collect();
                for o in others {
                    self.close_tab(o);
                }
                if self.active != Some(id) {
                    self.activate(id);
                }
            }
            5 => self.close_tab(id),
            _ => {}
        }
    }

    /// Borra historial, cookies, caché y datos de los sitios (no las pestañas ni los favoritos).
    pub fn clear_browsing_data(&mut self, confirm: bool) {
        if confirm && self.automation.is_none() {
            let text = HSTRING::from(
                "Se borran el historial, las cookies (vas a tener que volver a iniciar sesión), la caché y los datos que guardan los sitios.\n\nLas pestañas abiertas y los favoritos quedan.",
            );
            let answer = unsafe {
                MessageBoxW(Some(self.hwnd), &text, &HSTRING::from("Borrar datos de navegación"), MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2)
            };
            if answer != IDOK {
                return;
            }
        }
        let core = self.active_tab().and_then(|t| t.webview.clone()).or_else(|| self.tabs.iter().find_map(|t| t.webview.clone()));
        if let Some(p2) = core
            .and_then(|w| w.cast::<ICoreWebView2_13>().ok())
            .and_then(|w| unsafe { w.Profile() }.ok())
            .and_then(|p| p.cast::<ICoreWebView2Profile2>().ok())
        {
            let handler = ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(())));
            let _ = unsafe { p2.ClearBrowsingDataAll(&handler) };
        }
        self.app.data.borrow_mut().clear_history(Utc::now());
        for t in &mut self.tabs {
            t.snapshot_file = None;
        }
        let _ = std::fs::remove_dir_all(self.app.paths.snapshots());
        self.app.save_data();
        self.log("browsing_data_cleared", &[]);
        let internal: Vec<(i32, String)> = self
            .tabs
            .iter()
            .filter(|t| t.sh.internal_page.get().is_some() && t.webview.is_some())
            .map(|t| (t.id, t.url.clone()))
            .collect();
        for (id, url) in internal {
            self.load(id, &url);
        }
        if let Some(w) = self.active_tab().and_then(|t| t.webview.clone()) {
            let _ = unsafe { w.Reload() };
        }
    }
}
