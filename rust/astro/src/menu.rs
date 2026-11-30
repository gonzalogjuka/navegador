//! Menús nativos de Windows (`TrackPopupMenu`) en modo oscuro. Son ventanas propias de Windows: se ven encima de la
//! vista WebView2, cosa que un menú dibujado por Slint no podría.

use std::sync::Once;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, HMENU, MENU_ITEM_FLAGS, MF_CHECKED, MF_GRAYED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
};
use windows::core::{HSTRING, PCSTR, w};

pub enum MenuItem {
    Separator,
    /// Texto sin acción (gris).
    Label(String),
    Action { id: u32, text: String, enabled: bool, checked: bool },
    Submenu(String, Menu),
}

impl MenuItem {
    pub fn label(text: impl Into<String>) -> MenuItem {
        MenuItem::Label(text.into())
    }

    pub fn action(id: u32, text: impl Into<String>) -> MenuItem {
        MenuItem::Action { id, text: text.into(), enabled: true, checked: false }
    }

    pub fn enabled(mut self, on: bool) -> MenuItem {
        if let MenuItem::Action { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }

    pub fn checked(mut self, on: bool) -> MenuItem {
        if let MenuItem::Action { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }
}

#[derive(Default)]
pub struct Menu {
    items: Vec<MenuItem>,
}

impl Menu {
    pub fn new() -> Menu {
        Menu::default()
    }

    pub fn push(&mut self, item: MenuItem) {
        self.items.push(item);
    }

    /// Los textos, para el log de las pruebas ocultas.
    pub fn labels(&self) -> Vec<String> {
        let mut out = Vec::new();
        for item in &self.items {
            match item {
                MenuItem::Separator => out.push("—".into()),
                MenuItem::Label(t) => out.push(t.clone()),
                MenuItem::Action { text, enabled, checked, .. } => {
                    let mark = if *checked { "✓ " } else { "" };
                    let off = if *enabled { "" } else { " (apagado)" };
                    out.push(format!("{mark}{text}{off}"));
                }
                MenuItem::Submenu(t, sub) => out.extend(sub.labels().into_iter().map(|s| format!("{t} › {s}"))),
            }
        }
        out
    }

    fn build(&self) -> Option<HMENU> {
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            for item in &self.items {
                let _ = match item {
                    MenuItem::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, None),
                    MenuItem::Label(t) => AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(t.as_str())),
                    MenuItem::Action { id, text, enabled, checked } => {
                        let mut flags: MENU_ITEM_FLAGS = MF_STRING;
                        if !enabled {
                            flags |= MF_GRAYED;
                        }
                        if *checked {
                            flags |= MF_CHECKED;
                        }
                        AppendMenuW(menu, flags, *id as usize, &HSTRING::from(text.as_str()))
                    }
                    MenuItem::Submenu(t, sub) => match sub.build() {
                        Some(h) => AppendMenuW(menu, MF_POPUP | MF_STRING, h.0 as usize, &HSTRING::from(t.as_str())),
                        None => Ok(()),
                    },
                };
            }
            Some(menu)
        }
    }

    /// Abre el menú bajo el puntero y devuelve el comando elegido (0 = ninguno).
    pub fn track(&self, hwnd: HWND) -> u32 {
        enable_dark_menus();
        let Some(menu) = self.build() else { return 0 };
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            // Sin esto el menú no se cierra al hacer clic afuera.
            let _ = SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, Some(0), hwnd, None);
            let _ = DestroyMenu(menu); // destruye también los submenús
            cmd.0 as u32
        }
    }
}

/// Menús oscuros: `SetPreferredAppMode(ForceDark)` y `FlushMenuThemes` de uxtheme.dll (sin nombre, por número; los
/// usan Explorer, Notepad++ y Chromium). Si no existen, los menús quedan claros.
fn enable_dark_menus() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        if let Some(set_mode) = GetProcAddress(ux, PCSTR(135 as *const u8)) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            set_mode(2); // ForceDark
        }
        if let Some(flush) = GetProcAddress(ux, PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    });
}
