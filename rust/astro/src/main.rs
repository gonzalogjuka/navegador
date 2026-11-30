#![windows_subsystem = "windows"]
//! Astro en Rust: ventanas de Slint (pestañas, barra) con una vista WebView2 por pestaña encima, en el hueco de la
//! página.
//!
//! Uso, como la versión C#:
//! `astro.exe [--data-dir carpeta] [--private] [--automation] [url | archivo.html]`
//! `astro.exe --register-default | --unregister-default` (registro como navegador en HKCU y sale)
//! - `--data-dir`: carpeta de datos (por defecto `%LOCALAPPDATA%\Navegador`, la misma que la versión C#).
//! - `--automation`: prueba oculta, ver `automation.rs`.

mod automation;
mod browser;
mod chrome;
mod hibernate;
mod menu;
mod services;
mod shortcuts;
mod window;
mod wv;

use std::path::PathBuf;
use std::rc::Rc;

use astro_core::paths::AppPaths;
use astro_win::single_instance::{self, Request, SingleInstance};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW};
use windows::core::{HSTRING, w};

use crate::services::AppServices;

slint::include_modules!();

struct Args {
    data_dir: Option<PathBuf>,
    private: bool,
    automation: bool,
    register: Option<bool>,
    url: Option<String>,
}

fn parse_args() -> Args {
    let mut args = Args { data_dir: None, private: false, automation: false, register: None, url: None };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--automation" => args.automation = true,
            "--private" => args.private = true,
            "--data-dir" => args.data_dir = it.next().map(|d| std::path::absolute(&d).unwrap_or_else(|_| d.into())),
            "--register-default" => args.register = Some(true),
            "--unregister-default" => args.register = Some(false),
            _ if a.starts_with("--") => {}
            _ if args.url.is_none() => {
                // Un .html abierto desde el Explorador llega como ruta.
                let p = PathBuf::from(&a);
                args.url = Some(if p.is_absolute() && p.is_file() {
                    url::Url::from_file_path(&p).map_or(a, |u| u.to_string())
                } else {
                    a
                });
            }
            _ => {}
        }
    }
    args
}

/// Error de arranque: queda anotado en `%TEMP%\astro-error.log` (la app no tiene consola) y se cierra.
pub fn fail(msg: &str) {
    let _ = std::fs::write(std::env::temp_dir().join("astro-error.log"), msg);
    let _ = slint::quit_event_loop();
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse_args();
    if let Some(register) = args.register {
        if register {
            astro_win::default_browser::register(&std::env::current_exe()?)?;
        } else {
            astro_win::default_browser::unregister()?;
        }
        return Ok(());
    }
    let root = args.data_dir.clone().or_else(AppPaths::default_root).ok_or("sin LOCALAPPDATA")?;
    let paths = AppPaths::new(root);

    // Una sola instancia por carpeta de datos: el segundo arranque le pasa su pedido al primero y termina.
    let request = Request { url: args.url.clone(), private: args.private };
    let mut instance: SingleInstance = match SingleInstance::try_acquire(&paths.root, &request) {
        Ok(Some(i)) => i,
        Ok(None) => return Ok(()),
        Err(single_instance::Error::Timeout) => {
            unsafe {
                MessageBoxW(
                    None,
                    &HSTRING::from("Astro ya está abierto pero no responde. Cerralo desde el Administrador de tareas y volvé a abrirlo."),
                    w!("Astro"),
                    MB_OK | MB_ICONWARNING,
                );
            }
            return Ok(());
        }
        Err(e) => return Err(format!("instancia única: {e:?}").into()),
    };

    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let automation = args.automation;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(move |a| if automation { window::hidden_attributes(a) } else { a })
        .select()?;

    let app = Rc::new(AppServices::new(paths, automation));
    if automation {
        app.ensure_log(); // la prueba siempre deja log (también arrancando en privada)
    }
    app.delete_private_profiles(1);
    window::set_app(app.clone());
    instance.listen(|request| {
        let _ = slint::invoke_from_event_loop(move || window::handle_request(request));
    });
    window::open(app.clone(), args.url.clone(), args.private);

    slint::run_event_loop_until_quit()?;
    window::close_all();
    if app.normal_window_opened.get() {
        app.save_data();
    }
    if app.private_window_opened.get() {
        // WebView2 suelta los archivos del perfil un poco después de cerrar: se reintenta unos segundos.
        app.delete_private_profiles(20);
    }
    app.event("record_stop", &[]);
    drop(instance);
    Ok(())
}
