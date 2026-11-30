//! Ventanas de Astro (la normal y las privadas): crearlas, conectar la interfaz con su `Browser` y atender los pedidos
//! de otros arranques. Todo en el hilo de la interfaz.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use astro_win::single_instance::Request;
use slint::ComponentHandle;
use slint::winit_030::winit::dpi::PhysicalPosition;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::PhysicalKey;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::winit::window::ResizeDirection;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOTOWNER, GetAncestor, GetForegroundWindow, SW_RESTORE, SetForegroundWindow, ShowWindow};

use crate::AppWindow;
use crate::automation::Automation;
use crate::browser::{Browser, Shared};
use crate::services::AppServices;

struct OpenWindow {
    /// Mantiene viva la ventana de Slint mientras esté abierta.
    _ui: AppWindow,
    browser: Shared,
    private: bool,
}

thread_local! {
    static WINDOWS: RefCell<Vec<OpenWindow>> = const { RefCell::new(Vec::new()) };
    static APP: RefCell<Option<Rc<AppServices>>> = const { RefCell::new(None) };
    static AUTOMATION_TAKEN: Cell<bool> = const { Cell::new(false) };
}

pub fn set_app(app: Rc<AppServices>) {
    APP.with(|a| *a.borrow_mut() = Some(app));
}

pub fn focus_window(hwnd: HWND) {
    unsafe {
        let _ = SetFocus(Some(hwnd));
    }
}

pub fn bring_to_front(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// La ventana de primer plano es esta o algo suyo (un menú, el diálogo de imprimir).
pub fn is_foreground_owner(hwnd: HWND) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        fg == hwnd || GetAncestor(fg, GA_ROOTOWNER) == hwnd
    }
}

pub fn private_windows_open() -> usize {
    WINDOWS.with(|w| w.borrow().iter().filter(|o| o.private).count())
}

/// Pedido de otro arranque (doble clic en el acceso directo, un link desde otra app): `--private` abre una ventana
/// privada; si no, la dirección va a una pestaña nueva de la ventana normal (que se abre si no había).
pub fn handle_request(request: Request) {
    let Some(app) = APP.with(|a| a.borrow().clone()) else { return };
    app.event("instance_request", &[("private", request.private.into()), ("has_url", request.url.is_some().into())]);
    if request.private {
        return open(app, request.url, true);
    }
    let normal = WINDOWS.with(|w| w.borrow().iter().rev().find(|o| !o.private).map(|o| o.browser.clone()));
    match normal {
        Some(b) => b.borrow_mut().open_from_outside(request.url, !app.automation),
        None => open(app, request.url, false),
    }
}

/// Abre una ventana. En las pruebas ocultas queda fuera de pantalla, sin barra de tareas y sin tomar el foco.
pub fn open(app: Rc<AppServices>, url: Option<String>, private: bool) {
    if private {
        app.private_window_opened.set(true);
    } else {
        app.normal_window_opened.set(true);
        app.ensure_log();
    }
    let ui = match AppWindow::new() {
        Ok(ui) => ui,
        Err(e) => return app.event("error", &[("where", "open_window".into()), ("message", e.to_string().into())]),
    };
    if let Err(e) = ui.show() {
        return app.event("error", &[("where", "show_window".into()), ("message", e.to_string().into())]);
    }
    let weak = ui.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(ui) = weak.upgrade() else { return };
        let hwnd = match ui.window().winit_window().await {
            Ok(w) => match w.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Win32(h)) => HWND(h.hwnd.get() as *mut _),
                _ => return crate::fail("la ventana no es Win32"),
            },
            Err(e) => return crate::fail(&format!("sin ventana nativa: {e}")),
        };
        let b = Browser::new(hwnd, &ui, app.clone(), private, url);
        if app.automation && !AUTOMATION_TAKEN.with(|t| t.replace(true)) {
            b.borrow_mut().automation = Some(Automation::new(&ui, hwnd.0 as isize));
        }
        wire(&ui, &b, hwnd);
        let weak_b = Rc::downgrade(&b);
        b.borrow_mut().on_closed = Some(Box::new(move || {
            // Se saca de la lista en la vuelta siguiente: ahora el `Browser` está prestado.
            let weak_b = weak_b.clone();
            slint::Timer::single_shot(Duration::ZERO, move || {
                let empty = WINDOWS.with(|w| {
                    let mut w = w.borrow_mut();
                    w.retain(|o| !std::ptr::eq(Rc::as_ptr(&o.browser), weak_b.as_ptr()));
                    w.is_empty()
                });
                if empty {
                    let _ = slint::quit_event_loop();
                }
            });
        }));
        WINDOWS.with(|w| w.borrow_mut().push(OpenWindow { _ui: ui.clone_strong(), browser: b.clone(), private }));
        b.borrow_mut().startup();
    });
}

/// Una línea por ventana abierta (para las pruebas ocultas).
pub fn summary() -> Vec<String> {
    WINDOWS.with(|w| {
        w.borrow()
            .iter()
            .map(|o| match o.browser.try_borrow() {
                Ok(b) => {
                    let tabs: Vec<String> = b.tabs.iter().map(|t| format!("{:?} {}", t.title, t.url)).collect();
                    format!("ventana privada={} pestañas: {}", o.private, tabs.join(", "))
                }
                Err(_) => format!("ventana privada={} (ocupada)", o.private),
            })
            .collect()
    })
}

/// Cierra todas las ventanas (al salir): cada una guarda su sesión.
pub fn close_all() {
    let all: Vec<Shared> = WINDOWS.with(|w| w.borrow().iter().map(|o| o.browser.clone()).collect());
    for b in all {
        if let Ok(mut b) = b.try_borrow_mut() {
            b.close_window();
        }
    }
    WINDOWS.with(|w| w.borrow_mut().clear());
}

/// Conecta los botones y eventos de la ventana con su navegador.
fn wire(ui: &AppWindow, b: &Shared, hwnd: HWND) {
    macro_rules! on {
        ($setter:ident, |$br:ident $(, $arg:ident)*| $body:expr) => {{
            let weak = Rc::downgrade(b);
            ui.$setter(move |$($arg),*| {
                if let Some(rc) = weak.upgrade() {
                    let $br = &mut *rc.borrow_mut();
                    $body;
                }
            });
        }};
    }
    use crate::shortcuts::Command;
    on!(on_new_tab, |b| b.run(Command::NewTab));
    on!(on_back, |b| b.run(Command::Back));
    on!(on_forward, |b| b.run(Command::Forward));
    on!(on_reload, |b| b.reload_or_stop());
    on!(on_toggle_bookmark, |b| b.toggle_bookmark());
    on!(on_shield_clicked, |b| b.shield_clicked());
    on!(on_lock_clicked, |b| b.lock_clicked());
    on!(on_zoom_reset, |b| b.zoom(0));
    on!(on_open_menu, |b| b.open_menu());
    on!(on_select_tab, |b, i| b.select(i as usize));
    on!(on_close_tab, |b, i| b.close_tab_at(i as usize));
    on!(on_tab_menu, |b, i| b.tab_menu(i as usize));
    on!(on_navigate, |b, text| b.navigate_active(&text));
    on!(on_address_escape, |b| b.address_escape());
    on!(on_find_changed, |b, text| b.start_find(&text));
    on!(on_find_next, |b| b.find_step(true));
    on!(on_find_previous, |b| b.find_step(false));
    on!(on_find_close, |b| b.close_find());
    on!(on_close_window, |b| b.close_window());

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

    // Tamaño, posición, foco y teclado de la ventana nativa.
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
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let PhysicalKey::Code(code) = event.physical_key else { return EventResult::Propagate };
                let Some(vk) = crate::shortcuts::vk_of(code) else { return EventResult::Propagate };
                let (ctrl, alt, shift) = crate::shortcuts::modifiers();
                let full = b.try_borrow().is_ok_and(|b| b.fullscreen.get());
                if let Some(cmd) = crate::shortcuts::map(vk, ctrl, alt, shift, full) {
                    let b2 = Rc::downgrade(&b);
                    slint::Timer::single_shot(Duration::ZERO, move || {
                        if let Some(b) = b2.upgrade() {
                            b.borrow_mut().run(cmd);
                        }
                    });
                    return EventResult::PreventDefault;
                }
            }
            WindowEvent::CloseRequested => {
                let b2 = Rc::downgrade(&b);
                slint::Timer::single_shot(Duration::ZERO, move || {
                    if let Some(b) = b2.upgrade() {
                        b.borrow_mut().close_window();
                    }
                });
                return EventResult::PreventDefault;
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// Atributos de la ventana nativa: en las pruebas ocultas, fuera de pantalla, sin activarse ni barra de tareas.
pub fn hidden_attributes(
    a: slint::winit_030::winit::window::WindowAttributes,
) -> slint::winit_030::winit::window::WindowAttributes {
    use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
    a.with_position(PhysicalPosition::new(-32000, -32000)).with_active(false).with_skip_taskbar(true)
}
