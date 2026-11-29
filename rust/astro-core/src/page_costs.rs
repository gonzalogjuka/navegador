//! Cuánta memoria de páginas (renderers + GPU) sumó cargar cada sitio (el `PageCosts` de C#): la subida máxima en
//! los `WINDOW` segundos después de empezar a cargarlo. Sirve para hacer lugar antes de la próxima carga del mismo
//! sitio. Sólo en memoria (no se guarda en disco). Los hosts se comparan sin mayúsculas.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};

pub const WINDOW: Duration = Duration::seconds(15);

#[derive(Debug, Clone, Copy)]
struct Loading {
    start: f64,
    peak: f64,
    until: DateTime<Utc>,
}

#[derive(Debug, Default, Clone)]
pub struct PageCosts {
    cost: HashMap<String, f64>,
    loading: HashMap<String, Loading>,
}

fn key(host: &str) -> String {
    host.to_uppercase()
}

impl PageCosts {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cost_of(&self, host: Option<&str>) -> Option<f64> {
        host.and_then(|h| self.cost.get(&key(h)).copied())
    }

    /// Empieza a cargar `host` con `pages_mb` de memoria de páginas medida.
    pub fn start(&mut self, host: &str, pages_mb: f64, now_utc: DateTime<Utc>) {
        // Si ya se está midiendo una carga de este sitio, sigue esa.
        self.loading.entry(key(host)).or_insert(Loading { start: pages_mb, peak: pages_mb, until: now_utc + WINDOW });
    }

    /// Nueva muestra: actualiza los picos y cierra las cargas que ya cumplieron la ventana.
    pub fn observe(&mut self, pages_mb: f64, now_utc: DateTime<Utc>) {
        let mut done = Vec::new();
        for (host, l) in self.loading.iter_mut() {
            l.peak = l.peak.max(pages_mb);
            if now_utc >= l.until {
                done.push(host.clone());
            }
        }
        for host in done {
            let Some(l) = self.loading.remove(&host) else { continue };
            // La última medición manda (la página pudo cambiar), pero sin olvidar de golpe un sitio pesado.
            let rise = (l.peak - l.start).max(0.0);
            let c = match self.cost.get(&host) {
                Some(old) => rise.max(old / 2.0),
                None => rise,
            };
            self.cost.insert(host, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 8, 12, 0, 0).unwrap()
    }

    #[test]
    fn cost_is_the_peak_rise_within_the_window_and_only_known_after_it() {
        let mut c = PageCosts::new();
        c.start("www.google.com", 300.0, t0());
        c.observe(850.0, t0() + Duration::seconds(5));
        c.observe(700.0, t0() + Duration::seconds(10));
        assert_eq!(None, c.cost_of(Some("www.google.com")));
        c.observe(1200.0, t0() + Duration::seconds(16));
        assert_eq!(Some(900.0), c.cost_of(Some("WWW.GOOGLE.COM")));
        assert_eq!(None, c.cost_of(Some("example.com")));
    }

    #[test]
    fn a_lighter_reload_halves_a_heavy_cost_at_most() {
        let mut c = PageCosts::new();
        c.start("maps", 200.0, t0());
        c.observe(800.0, t0() + Duration::seconds(15));
        c.start("maps", 500.0, t0() + Duration::seconds(60));
        c.observe(550.0, t0() + Duration::seconds(75));
        assert_eq!(Some(300.0), c.cost_of(Some("maps")));
    }
}
