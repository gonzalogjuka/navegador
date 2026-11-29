#![windows_subsystem = "windows"]
//! Astro en Rust: ventana de Slint (pestañas, barra) con una vista WebView2 por pestaña encima, en el hueco de la
//! página.
//!
//! `astro.exe [--data-dir <carpeta>] [--automation] [url]`
//! - `--data-dir`: carpeta de datos (por defecto `%LOCALAPPDATA%\Navegador`, la misma que la versión C#).
//! - `--automation`: prueba oculta, ver `automation.rs`.

mod automation;
mod browser;
mod shortcuts;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use astro_core::internal_pages;
use astro_core::paths::AppPaths;
use slint::ComponentHandle;
use slint::winit_030::winit::dpi::PhysicalPosition;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::winit::window::ResizeDirection;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetForegroundWindow, MF_SEPARATOR, MF_STRING,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
};
use windows::core::w;

use crate::automation::Automation;
use crate::browser::{Browser, Shared};

slint::include_modules!();

struct Args {
    data_dir: Option<String>,
    automation: bool,
    url: Option<String>,
}

fn parse_args() -> Args {
    let mut args = Args { data_dir: None, automation: false, url: None };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--automation" => args.automation = true,
            "--data-dir" => args.data_dir = it.next(),
            _ if !a.starts_with("--") => args.url = Some(a),
            _ => {}
        }
    }
    args
}

pub fn focus_window(hwnd: HWND) {
    unsafe {
        let _ = SetFocus(Some(hwnd));
    }
}

pub fn is_foreground(hwnd: isize) -> bool {
    unsafe { GetForegroundWindow().0 as isize == hwnd }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse_args();
    let root = args.data_dir.clone().map(Into::into).or_else(AppPaths::default_root).ok_or("sin LOCALAPPDATA")?;
    let paths = AppPaths::new(root);
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };

    let automation = args.automation;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(move |a| {
            if automation {
                // Fuera de pantalla, sin activarse ni barra de tareas: no le roba el foco al usuario.
                a.with_position(PhysicalPosition::new(-32000, -32000)).with_active(false).with_skip_taskbar(true)
            } else {
                a
            }
        })
        .select()?;

    let ui = AppWindow::new()?;
    ui.show()?;
    let browser: Rc<RefCell<Option<Shared>>> = Rc::new(RefCell::new(None));

    // El HWND de la ventana existe recién con el bucle de eventos andando.
    {
        let ui_weak = ui.as_weak();
        let browser = browser.clone();
        let url = args.url.clone().unwrap_or_else(|| internal_pages::NEW_TAB.to_owned());
        slint::spawn_local(async move {
            let Some(ui) = ui_weak.upgrade() else { return };
            let hwnd = match ui.window().winit_window().await {
                Ok(w) => match w.window_handle().map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Win32(h)) => HWND(h.hwnd.get() as *mut _),
                    _ => return fail("la ventana no es Win32"),
                },
                Err(e) => return fail(&format!("sin ventana nativa: {e}")),
            };
            let auto = automation.then(|| Automation::new(&ui, hwnd.0 as isize));
            let b = Browser::new(hwnd, &ui, paths.clone(), auto);
            wire(&ui, &b, hwnd);
            {
                let mut bm = b.borrow_mut();
                if let Err(e) = bm.start() {
                    bm.log(&format!("WebView2: {e}"));
                }
                bm.new_tab(&url);
            }
            *browser.borrow_mut() = Some(b);
        })?;
    }

    slint::run_event_loop_until_quit()?;
    if let Some(b) = browser.borrow_mut().take() {
        b.borrow_mut().shutdown();
    }
    Ok(())
}

/// Error de arranque: queda anotado en `%TEMP%\astro-error.log` (la app no tiene consola) y se cierra.
fn fail(msg: &str) {
    let _ = std::fs::write(std::env::temp_dir().join("astro-error.log"), msg);
    let _ = slint::quit_event_loop();
}

/// Conecta los botones y eventos de la ventana con el navegador.
fn wire(ui: &AppWindow, b: &Shared, hwnd: HWND) {
    let weak = Rc::downgrade(b);
    let with = move |f: Box<dyn Fn(&mut Browser)>| {
        let weak = weak.clone();
        move || {
            if let Some(b) = weak.upgrade() {
                f(&mut b.borrow_mut());
            }
        }
    };

    ui.on_new_tab(with(Box::new(|b| b.new_tab(internal_pages::NEW_TAB))));
    ui.on_back(with(Box::new(|b| b.run(shortcuts::Command::Back))));
    ui.on_forward(with(Box::new(|b| b.run(shortcuts::Command::Forward))));
    ui.on_reload(with(Box::new(|b| b.reload_or_stop())));
    ui.on_toggle_bookmark(with(Box::new(|b| b.toggle_bookmark())));

    let weak = Rc::downgrade(b);
    ui.on_select_tab(move |i| {
        if let Some(b) = weak.upgrade() {
            b.borrow_mut().select(i as usize);
        }
    });
    let weak = Rc::downgrade(b);
    ui.on_close_tab(move |i| {
        if let Some(b) = weak.upgrade() {
            b.borrow_mut().close(i as usize);
        }
    });
    let weak = Rc::downgrade(b);
    ui.on_navigate(move |text| {
        if let Some(b) = weak.upgrade() {
            b.borrow_mut().navigate_active(&text);
        }
    });

    let ui_weak = ui.as_weak();
    ui.on_minimize(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.window().set_minimized(true);
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_toggle_maximize(move || {
        if let Some(ui) = ui_weak.upgrade() {
            let w = ui.window();
            w.set_maximized(!w.is_maximized());
        }
    });
    let weak = Rc::downgrade(b);
    ui.on_close_window(move || {
        if let Some(b) = weak.upgrade() {
            b.borrow_mut().shutdown();
        }
        let _ = slint::quit_event_loop();
    });
    let ui_weak = ui.as_weak();
    ui.on_start_drag(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.window().with_winit_window(|w| w.drag_window());
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_start_resize(move |dir| {
        let dir = match dir.as_str() {
            "n" => ResizeDirection::North,
            "s" => ResizeDirection::South,
            "e" => ResizeDirection::East,
            "w" => ResizeDirection::West,
            "ne" => ResizeDirection::NorthEast,
            "nw" => ResizeDirection::NorthWest,
            "se" => ResizeDirection::SouthEast,
            _ => ResizeDirection::SouthWest,
        };
        if let Some(ui) = ui_weak.upgrade() {
            ui.window().with_winit_window(|w| w.drag_resize_window(dir));
        }
    });
    let weak = Rc::downgrade(b);
    let ui_weak = ui.as_weak();
    ui.on_open_menu(move || {
        let (Some(b), Some(ui)) = (weak.upgrade(), ui_weak.upgrade()) else { return };
        match show_menu(hwnd) {
            1 => b.borrow_mut().new_tab(internal_pages::NEW_TAB),
            2 => b.borrow_mut().new_tab(internal_pages::HISTORY),
            3 => ui.set_show_about(true),
            _ => {}
        }
    });

    // Tamaño, posición y foco de la ventana nativa.
    let weak = Rc::downgrade(b);
    ui.window().on_winit_window_event(move |window, event| {
        let Some(b) = weak.upgrade() else { return EventResult::Propagate };
        match event {
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                let maximized = window.is_maximized();
                let b2 = Rc::downgrade(&b);
                // Después de que Slint aplique el tamaño nuevo.
                slint::Timer::single_shot(Duration::ZERO, move || {
                    if let Some(b) = b2.upgrade() {
                        b.borrow_mut().set_maximized(maximized);
                    }
                });
            }
            WindowEvent::Moved(_) => {
                if let Ok(b) = b.try_borrow() {
                    b.window_moved();
                }
            }
            // Un clic en la barra con el foco dentro de la página: el teclado vuelve a la ventana.
            WindowEvent::MouseInput { state: ElementState::Pressed, .. } => unsafe {
                if GetFocus() != hwnd {
                    focus_window(hwnd);
                }
            },
            _ => {}
        }
        EventResult::Propagate
    });
}

/// Menú principal (nativo de Windows). Devuelve el comando elegido o 0.
fn show_menu(hwnd: HWND) -> u32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Nueva pestaña\tCtrl+T"));
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Historial"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("Acerca de Astro"));
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, Some(0), hwnd, None);
        let _ = DestroyMenu(menu);
        cmd.0 as u32
    }
}
