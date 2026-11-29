#![windows_subsystem = "windows"]
//! Spike: ventana Win32 + una vista WebView2. Sólo para confirmar que la cadena (Rust GNU + windows + webview2-com)
//! compila, enlaza y dibuja, y para medir la memoria propia del proceso.
//!
//! `astro.exe [--automation] [url]`: con `--automation` la ventana queda fuera de pantalla, sin activarse ni aparecer
//! en la barra de tareas, y cada navegación terminada se anota en `%TEMP%\astro-spike.log`.

use std::{io::Write, sync::mpsc};

use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::{E_POINTER, HWND, LPARAM, LRESULT, RECT, WPARAM},
        System::{Com::*, LibraryLoader::GetModuleHandleW},
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

fn main() -> windows::core::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let automation = args.iter().any(|a| a == "--automation");
    let url = args.iter().find(|a| !a.starts_with("--")).cloned().unwrap_or_else(|| "https://example.com".into());

    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let hwnd = unsafe {
        let class = WNDCLASSW { lpfnWndProc: Some(proc_), lpszClassName: w!("AstroSpike"), ..Default::default() };
        RegisterClassW(&class);
        let (ex, style, x, y) = if automation {
            (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW, -32000, -32000)
        } else {
            (WINDOW_EX_STYLE::default(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, CW_USEDEFAULT, CW_USEDEFAULT)
        };
        let hwnd = CreateWindowExW(
            ex, w!("AstroSpike"), w!("Astro (Rust)"), style,
            x, y, 1280, 820, None, None, GetModuleHandleW(None).ok().map(|h| h.into()), None,
        )?;
        if automation {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        hwnd
    };

    let env = {
        let (tx, rx) = mpsc::channel();
        CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(|h| unsafe { CreateCoreWebView2Environment(&h).map_err(webview2_com::Error::WindowsError) }),
            Box::new(move |e, env| {
                e?;
                tx.send(env.ok_or_else(|| windows::core::Error::from(E_POINTER))).unwrap();
                Ok(())
            }),
        )
        .unwrap();
        rx.recv().unwrap()?
    };
    let controller = {
        let (tx, rx) = mpsc::channel();
        CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
            Box::new(move |h| unsafe { env.CreateCoreWebView2Controller(hwnd, &h).map_err(webview2_com::Error::WindowsError) }),
            Box::new(move |e, c| {
                e?;
                tx.send(c.ok_or_else(|| windows::core::Error::from(E_POINTER))).unwrap();
                Ok(())
            }),
        )
        .unwrap();
        rx.recv().unwrap()?
    };
    unsafe {
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r)?;
        controller.SetBounds(r)?;
        controller.SetIsVisible(true)?;
        let core = controller.CoreWebView2()?;
        if automation {
            let handler = NavigationCompletedEventHandler::create(Box::new(|sender, args| {
                let mut ok = BOOL::default();
                if let Some(args) = args {
                    args.IsSuccess(&mut ok)?;
                }
                let mut src = PWSTR::null();
                if let Some(sender) = sender {
                    sender.Source(&mut src)?;
                }
                let src = take_pwstr(src);
                let line = format!("astro {} navegacion {} {}\n", astro_core::version(), if ok.as_bool() { "ok" } else { "fallo" }, src);
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("astro-spike.log")) {
                    let _ = f.write_all(line.as_bytes());
                }
                Ok(())
            }));
            let mut token = 0i64;
            core.add_NavigationCompleted(&handler, &mut token)?;
        }
        core.Navigate(&HSTRING::from(url))?;
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}
