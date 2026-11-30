//! `--automation`: prueba oculta (regla: las pruebas nunca molestan). La ventana queda fuera de pantalla, sin activarse
//! ni aparecer en la barra de tareas, y corre un recorrido fijo por lo que hace el navegador:
//!
//! 1. abre la URL pedida; 2. pestaña nueva y escribe `http://example.org` en la barra (HTTPS primero la sube a https);
//! 3. busca "Example" en la página, acerca y vuelve al 100 %, abre el menú (no se muestra: se anota); 4. duerme la
//! primera pestaña y la despierta (con su foto si la hubo); 5. guarda la sesión, captura la interfaz y cierra.
//!
//! Todo queda en `%TEMP%\astro-automation.log` (también los eventos del log de la app). La captura es sólo lo que
//! dibuja Slint, no la página.

use std::cell::Cell;
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;
use slint::ComponentHandle;

use crate::AppWindow;
use crate::browser::{Browser, defer};

pub struct Automation {
    log_path: PathBuf,
    step: Cell<u32>,
    ui: slint::Weak<AppWindow>,
    hwnd: isize,
}

impl Automation {
    pub fn new(ui: &AppWindow, hwnd: isize) -> Automation {
        let log_path = std::env::temp_dir().join("astro-automation.log");
        let _ = std::fs::remove_file(&log_path);
        Automation { log_path, step: Cell::new(0), ui: ui.as_weak(), hwnd }
    }

    pub fn log(&self, line: &str) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.log_path) {
            let _ = writeln!(f, "{line}");
        }
    }

    /// Copia de los eventos del log de la app.
    pub fn note(&self, name: &str, fields: &[(&str, Value)]) {
        let detail: Vec<String> = fields.iter().map(|(k, v)| format!("{k}={v}")).collect();
        self.log(&format!("evento {name} {}", detail.join(" ")));
    }

    pub fn menu_shown(&self, name: &str, labels: &[String]) {
        self.log(&format!("menu {name}: {}", labels.join(" | ")));
    }

    /// Avanza el recorrido cada vez que una navegación termina.
    pub fn navigation_completed(&self, b: &mut Browser, ok: bool) {
        let step = self.step.get();
        self.step.set(step + 1);
        let me = b.me.clone();
        let after = |ms: u64, f: Box<dyn FnOnce(&mut Browser)>| {
            let me = me.clone();
            slint::Timer::single_shot(Duration::from_millis(ms), move || defer(&me, f));
        };
        match step {
            0 => {
                self.log(&format!("paso 1: primera pagina ok={ok}"));
                b.new_tab(astro_core::internal_pages::NEW_TAB);
            }
            1 => {
                self.log("paso 2: escribe http://example.org en la barra");
                b.navigate_active("http://example.org");
            }
            2 => {
                let url = b.active_tab().map(|t| t.url.clone()).unwrap_or_default();
                self.log(&format!("paso 2: termino en {url} (https primero: {})", url.starts_with("https://")));
                let log_path = self.log_path.clone();
                let ui = self.ui.clone();
                // 3 s: la foto de esta pestaña se saca 2 s después de cargar.
                after(3000, Box::new(move |b| {
                    b.open_find();
                    if let Some(u) = ui.upgrade() {
                        u.set_find_text("Example".into());
                    }
                    b.start_find("Example");
                    let me = b.me.clone();
                    slint::Timer::single_shot(Duration::from_millis(1500), move || {
                        defer(&me, move |b| {
                            let count = ui.upgrade().map(|u| u.get_find_count().to_string()).unwrap_or_default();
                            append(&log_path, &format!("paso 3: buscar \"Example\" → {count:?}"));
                            b.close_find();
                            b.zoom(1);
                            let zoom = ui.upgrade().map(|u| u.get_zoom_text().to_string()).unwrap_or_default();
                            append(&log_path, &format!("paso 3: acercar → {zoom:?}"));
                            b.zoom(0);
                            let zoom = ui.upgrade().map(|u| u.get_zoom_text().to_string()).unwrap_or_default();
                            append(&log_path, &format!("paso 3: tamaño normal → {zoom:?}"));
                            b.sample();
                            b.open_menu();
                            let (summary, _) = b.memory_summary();
                            append(&log_path, &format!("paso 3: {summary}"));
                            // Duerme la segunda (la que tiene foto) y la despierta.
                            b.select(0);
                            let second = b.tabs[1].id;
                            b.sleep_now(second);
                            let state = format!("{:?}", b.tabs[1].state);
                            let snapshot = b.tabs[1].snapshot_file.is_some();
                            append(&log_path, &format!("paso 4: segunda pestaña dormida: {state}, foto={snapshot}"));
                            b.select(1);
                            let showing = ui.upgrade().is_some_and(|u| u.get_snapshot_visible());
                            append(&log_path, &format!("paso 4: despertando, se ve la foto={showing}"));
                        })
                    });
                }));
            }
            3 => {
                let t = &b.tabs[1];
                self.log(&format!("paso 4: desperto {} {:?} cargando={} foto_visible_aun={}", t.url, t.state, t.loading, t.reveal_pending));
                b.save_session();
                let session = std::fs::read_to_string(b.app.paths.session()).unwrap_or_default();
                self.log(&format!("paso 5: sesion {} bytes, {} pestañas", session.len(), session.matches("\"Url\"").count()));
                let log_path = self.log_path.clone();
                let ui = self.ui.clone();
                let hwnd = self.hwnd;
                after(800, Box::new(move |b| {
                    let Some(ui) = ui.upgrade() else { return };
                    let mut lines: Vec<String> = b
                        .tabs
                        .iter()
                        .map(|t| format!("pestaña {:?} {} {:?} cargando={}", t.title, t.url, t.state, t.loading))
                        .collect();
                    lines.push(format!("activa {:?}", b.active_index()));
                    lines.push(format!("direccion {:?}", ui.get_address().as_str()));
                    lines.push(format!("candado {:?} escudo visible={} bloqueados={}", ui.get_security().as_str(), ui.get_shield_visible(), b.blocked_total.get()));
                    lines.push(format!("primer plano propio={}", crate::window::is_foreground_owner(windows::Win32::Foundation::HWND(hwnd as *mut _))));
                    match ui.window().take_snapshot() {
                        Ok(px) => {
                            let path = std::env::temp_dir().join("astro-ui.bmp");
                            match write_bmp(&path, px.width(), px.height(), px.as_bytes()) {
                                Ok(()) => lines.push(format!("captura {} {}x{}", path.display(), px.width(), px.height())),
                                Err(e) => lines.push(format!("captura fallo {e}")),
                            }
                        }
                        Err(e) => lines.push(format!("captura fallo {e}")),
                    }
                    for l in lines {
                        append(&log_path, &l);
                    }
                    // Paso 6: ventana privada (Ctrl+Shift+N); a los 3 s se anota y se cierra todo.
                    b.run(crate::shortcuts::Command::PrivateWindow);
                    let log_path = log_path.clone();
                    slint::Timer::single_shot(Duration::from_secs(3), move || {
                        for line in crate::window::summary() {
                            append(&log_path, &format!("paso 6: {line}"));
                        }
                        append(&log_path, "fin");
                        crate::window::close_all();
                        let _ = slint::quit_event_loop();
                    });
                }));
            }
            _ => {}
        }
    }
}

fn append(path: &PathBuf, line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// BMP de 32 bits (BGRA, de abajo hacia arriba) a partir de RGBA.
fn write_bmp(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    let row = w as usize * 4;
    let size = 54 + row * h as usize;
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for y in (0..h as usize).rev() {
        for px in rgba[y * row..(y + 1) * row].chunks_exact(4) {
            out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }
    std::fs::write(path, out)
}
