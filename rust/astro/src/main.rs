#![windows_subsystem = "windows"]
//! Spike: ventana Win32 + una vista WebView2. Sólo para confirmar que la cadena (Rust GNU + windows + webview2-com)
//! compila, enlaza y dibuja, y para medir la memoria propia del proceso.

use std::sync::mpsc;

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
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let hwnd = unsafe {
        let class = WNDCLASSW { lpfnWndProc: Some(proc_), lpszClassName: w!("AstroSpike"), ..Default::default() };
        RegisterClassW(&class);
        CreateWindowExW(
            Default::default(), w!("AstroSpike"), w!("Astro (Rust)"), WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT, CW_USEDEFAULT, 1280, 820, None, None, GetModuleHandleW(None).ok().map(|h| h.into()), None,
        )?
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
        let url = std::env::args().nth(1).unwrap_or_else(|| "https://example.com".into());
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
