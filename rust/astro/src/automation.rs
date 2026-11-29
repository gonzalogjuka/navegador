//! `--automation`: prueba oculta (regla: las pruebas nunca molestan). La ventana queda fuera de pantalla, sin activarse
//! ni aparecer en la barra de tareas, y corre un recorrido fijo: abre la URL pedida, una pestaña nueva, escribe una
//! dirección en esa pestaña, vuelve a la primera, guarda una captura de la interfaz (sólo lo que dibuja Slint, no la
//! página) y sale. Todo queda anotado en `%TEMP%\astro-automation.log`.

use std::cell::Cell;
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use slint::ComponentHandle;

use crate::AppWindow;
use crate::browser::Browser;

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

    /// Avanza el recorrido cada vez que una navegación termina.
    pub fn navigation_completed(&self, b: &mut Browser) {
        let step = self.step.get();
        self.step.set(step + 1);
        match step {
            0 => b.new_tab(astro_core::internal_pages::NEW_TAB),
            1 => b.navigate_active("example.org"),
            2 => {
                b.select(0);
                let ui = self.ui.clone();
                let summary: Vec<String> = b
                    .tab_summary()
                    .into_iter()
                    .map(|(title, url, loading)| format!("pestaña {title:?} {url} cargando={loading}"))
                    .collect();
                let active = b.active_index();
                let log_path = self.log_path.clone();
                let hwnd = self.hwnd;
                slint::Timer::single_shot(Duration::from_millis(600), move || {
                    let Some(ui) = ui.upgrade() else { return };
                    let mut lines = summary;
                    lines.push(format!("activa {active}"));
                    lines.push(format!("direccion {:?}", ui.get_address().as_str()));
                    lines.push(format!("primer plano propio={}", crate::is_foreground(hwnd)));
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
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log_path) {
                        for l in lines {
                            let _ = writeln!(f, "{l}");
                        }
                        let _ = writeln!(f, "fin");
                    }
                    let _ = ui.window().hide();
                    let _ = slint::quit_event_loop();
                });
            }
            _ => {}
        }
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
