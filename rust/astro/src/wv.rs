//! Ayudas sobre WebView2: llamadas asíncronas con un callback (que corre en el hilo de la interfaz, desde el bucle de
//! mensajes), interfaces nuevas por `cast` y la seguridad de cada vista (`Harden` de C#).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::System::Com::{IStream, STATFLAG_NONAME, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{HSTRING, Interface};

/// Corre `script` y entrega el resultado (JSON) o `None` si falló. `timeout`: si la página no contesta a tiempo,
/// entrega `None` y el resultado tardío se descarta.
pub fn exec_script(w: &ICoreWebView2, script: &str, timeout: Option<Duration>, done: impl FnOnce(Option<String>) + 'static) {
    let slot: Rc<Cell<Option<Box<dyn FnOnce(Option<String>)>>>> = Rc::new(Cell::new(Some(Box::new(done))));
    let s2 = slot.clone();
    let handler = ExecuteScriptCompletedHandler::create(Box::new(move |res, json| {
        if let Some(f) = s2.take() {
            f(res.ok().map(|_| json));
        }
        Ok(())
    }));
    if unsafe { w.ExecuteScript(&HSTRING::from(script), &handler) }.is_err() {
        if let Some(f) = slot.take() {
            f(None);
        }
        return;
    }
    if let Some(t) = timeout {
        slint::Timer::single_shot(t, move || {
            if let Some(f) = slot.take() {
                f(None);
            }
        });
    }
}

/// Baja o restablece la memoria que WebView2 reserva para la página (`MemoryUsageTargetLevel`).
pub fn set_memory_low(w: &ICoreWebView2, low: bool) {
    if let Ok(w19) = w.cast::<ICoreWebView2_19>() {
        let level = if low { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
        let _ = unsafe { w19.SetMemoryUsageTargetLevel(level) };
    }
}

/// Suspende la página (no corre scripts ni usa CPU); entrega si se pudo.
pub fn try_suspend(w: &ICoreWebView2, done: impl FnOnce(bool) + 'static) {
    let Ok(w3) = w.cast::<ICoreWebView2_3>() else { return done(false) };
    let slot = Rc::new(Cell::new(Some(Box::new(done) as Box<dyn FnOnce(bool)>)));
    let s2 = slot.clone();
    let handler = TrySuspendCompletedHandler::create(Box::new(move |res, ok| {
        if let Some(f) = s2.take() {
            f(res.is_ok() && ok);
        }
        Ok(())
    }));
    if unsafe { w3.TrySuspend(&handler) }.is_err() {
        if let Some(f) = slot.take() {
            f(false);
        }
    }
}

/// Foto JPEG de lo que muestra la página, o `None` si no llega en 5 s (si la página no dibuja, WebView2 nunca termina).
pub fn capture_jpeg(w: &ICoreWebView2, done: impl FnOnce(Option<Vec<u8>>) + 'static) {
    let Some(stream) = (unsafe { SHCreateMemStream(None) }) else { return done(None) };
    let slot = Rc::new(Cell::new(Some(Box::new(done) as Box<dyn FnOnce(Option<Vec<u8>>)>)));
    let s2 = slot.clone();
    let st = stream.clone();
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |res| {
        if let Some(f) = s2.take() {
            f(res.ok().and_then(|_| read_all(&st)));
        }
        Ok(())
    }));
    if unsafe { w.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG, &stream, &handler) }.is_err() {
        if let Some(f) = slot.take() {
            f(None);
        }
        return;
    }
    slint::Timer::single_shot(Duration::from_secs(5), move || {
        if let Some(f) = slot.take() {
            f(None);
        }
    });
}

fn read_all(stream: &IStream) -> Option<Vec<u8>> {
    unsafe {
        let mut stat = Default::default();
        stream.Stat(&mut stat, STATFLAG_NONAME).ok()?;
        let len = stat.cbSize as usize;
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut buf = vec![0u8; len];
        let mut read = 0u32;
        stream.Read(buf.as_mut_ptr().cast(), len as u32, Some(&mut read)).ok().ok()?;
        buf.truncate(read as usize);
        (!buf.is_empty()).then_some(buf)
    }
}

/// Seguridad y privacidad por pestaña: lo que el navegador no usa, apagado (`Harden` de C#).
pub fn harden(w: &ICoreWebView2, strict_tracking: bool) {
    unsafe {
        if let Ok(s) = w.Settings() {
            let _ = s.SetAreHostObjectsAllowed(false); // ningún objeto de la app expuesto a las páginas
            let _ = s.SetIsWebMessageEnabled(false); // sin canal página→app
            if let Ok(s8) = s.cast::<ICoreWebView2Settings8>() {
                let _ = s8.SetIsReputationCheckingRequired(true); // SmartScreen contra sitios y descargas maliciosas
            }
        }
        if let Ok(w13) = w.cast::<ICoreWebView2_13>()
            && let Ok(profile) = w13.Profile()
        {
            if let Ok(p6) = profile.cast::<ICoreWebView2Profile6>() {
                let _ = p6.SetIsPasswordAutosaveEnabled(false); // no guardar contraseñas en el perfil
            }
            if let Ok(p3) = profile.cast::<ICoreWebView2Profile3>() {
                let level = if strict_tracking {
                    COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT
                } else {
                    COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED
                };
                let _ = p3.SetPreferredTrackingPreventionLevel(level);
            }
        }
    }
}

pub fn add_script_on_document_created(w: &ICoreWebView2, script: &str) {
    let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
    let _ = unsafe { w.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script), &handler) };
}

/// Filtro de peticiones para el bloqueo, de todas las fuentes (también service workers) si la versión lo permite.
pub fn add_resource_filter(w: &ICoreWebView2, uri: &str) {
    let uri = HSTRING::from(uri);
    unsafe {
        if let Ok(w22) = w.cast::<ICoreWebView2_22>() {
            let _ = w22.AddWebResourceRequestedFilterWithRequestSourceKinds(
                &uri,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            );
        } else {
            let _ = w.AddWebResourceRequestedFilter(&uri, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
        }
    }
}

/// Color de fondo mientras la página no dibujó (oscuro en las páginas propias, blanco en los sitios).
pub fn set_background(c: &ICoreWebView2Controller, dark: bool) {
    if let Ok(c2) = c.cast::<ICoreWebView2Controller2>() {
        let color = if dark {
            COREWEBVIEW2_COLOR { A: 255, R: 0x20, G: 0x21, B: 0x24 }
        } else {
            COREWEBVIEW2_COLOR { A: 255, R: 255, G: 255, B: 255 }
        };
        let _ = unsafe { c2.SetDefaultBackgroundColor(color) };
    }
}
