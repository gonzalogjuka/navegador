//! Lista de dominios bloqueados (`BlockList.cs`). Un dominio bloquea también todos sus subdominios
//! ("doubleclick.net" bloquea "ad.doubleclick.net", no "notdoubleclick.net").
//!
//! La lista integrada es `blocklist.txt`, que se copia junto al ejecutable (en C#: `src/Navegador/blocklist.txt`,
//! leído desde `AppContext.BaseDirectory`); si no está, la lista queda vacía.

use std::collections::HashSet;

#[derive(Debug, Clone, Default)]
pub struct BlockList {
    /// En el orden en que aparecen (el mismo en que C# recorre su HashSet sin borrados).
    order: Vec<String>,
    set: HashSet<String>,
}

impl BlockList {
    pub fn new<I, S>(domains: I) -> BlockList
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut list = BlockList::default();
        for raw in domains {
            if let Some(d) = normalize(raw.as_ref())
                && list.set.insert(d.clone())
            {
                list.order.push(d);
            }
        }
        list
    }

    /// Dominios cargados, en minúsculas y sin repetir.
    pub fn domains(&self) -> &[String] {
        &self.order
    }

    /// Formato: un dominio por línea; '#' inicia comentario; acepta líneas estilo hosts ("0.0.0.0 dominio").
    pub fn parse(text: &str) -> BlockList {
        BlockList::new(text.split('\n'))
    }

    pub fn is_blocked(&self, host: &str) -> bool {
        if host.is_empty() {
            return false;
        }
        let lower = host.trim_end_matches('.').to_lowercase();
        let mut h = lower.as_str();
        loop {
            if self.set.contains(h) {
                return true;
            }
            match h.find('.') {
                Some(dot) => h = &h[dot + 1..],
                None => return false,
            }
        }
    }

    /// Filtros de URL para el motor web: dominio exacto y subdominios.
    pub fn url_filters(&self) -> impl Iterator<Item = String> + '_ {
        self.order.iter().flat_map(|d| [format!("*://{d}/*"), format!("*://*.{d}/*")])
    }
}

fn normalize(line: &str) -> Option<String> {
    let line = line.find('#').map_or(line, |hash| &line[..hash]);
    let last = line.split([' ', '\t']).filter(|p| !p.is_empty()).next_back()?;
    let d = last.trim().trim_end_matches('.').to_lowercase();
    if d.is_empty() || !d.contains('.') || d == "localhost" {
        return None;
    }
    if !d.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
        return None;
    }
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> BlockList {
        BlockList::parse(
            "# comentario\ndoubleclick.net\n0.0.0.0 tracker.example.com   # estilo hosts\nnot a domain!\nlocalhost",
        )
    }

    #[test]
    fn matches_domain_and_subdomains_only() {
        let list = list();
        let cases = [
            ("doubleclick.net", true),
            ("ad.g.doubleclick.net", true),
            ("DoubleClick.NET.", true),
            ("notdoubleclick.net", false),
            ("tracker.example.com", true),
            ("example.com", false),
            ("localhost", false),
            ("", false),
        ];
        for (host, blocked) in cases {
            assert_eq!(list.is_blocked(host), blocked, "{host:?}");
        }
    }

    #[test]
    fn ignores_invalid_lines() {
        let mut d = list().domains().to_vec();
        d.sort();
        assert_eq!(d, ["doubleclick.net", "tracker.example.com"]);
    }

    #[test]
    fn crlf_lines_and_url_filters() {
        let list = BlockList::parse("a.com\r\nb.net.\r\na.com\r\n");
        assert_eq!(list.domains(), ["a.com", "b.net"]);
        let filters: Vec<String> = list.url_filters().collect();
        assert_eq!(filters, ["*://a.com/*", "*://*.a.com/*", "*://b.net/*", "*://*.b.net/*"]);
    }

    #[test]
    fn bundled_list_parses() {
        let text = include_str!("../../../src/Navegador/blocklist.txt");
        let list = BlockList::parse(text);
        assert!(list.is_blocked("ad.doubleclick.net"));
        assert!(list.domains().len() > 20);
    }
}
