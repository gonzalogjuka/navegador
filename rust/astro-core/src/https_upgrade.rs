//! HTTPS primero (`HttpsUpgrade.cs`): una navegación a http:// se reintenta como https://. Si el sitio no tiene HTTPS,
//! el host queda exceptuado (con sus subdominios) y se vuelve a http://. No se tocan redes locales: localhost, IPs,
//! nombres sin punto (intranet), .local/.lan/.home.arpa ni direcciones con puerto explícito.

use std::collections::HashSet;

use url::{Host, Url};

const LOCAL_SUFFIXES: [&str; 5] = [".local", ".lan", ".home.arpa", ".internal", ".localhost"];

/// URL https equivalente, o `None` si no corresponde subirla.
pub fn upgrade(url: &str, exempt_hosts: &HashSet<String>) -> Option<String> {
    let mut u = Url::parse(url).ok()?;
    if u.scheme() != "http" {
        return None;
    }
    // Con el puerto 80 escrito, url lo descarta igual que .NET lo considera el puerto por defecto.
    if u.port().is_some() {
        return None;
    }
    let host = match u.host()? {
        Host::Domain(d) => d.to_lowercase(),
        Host::Ipv4(_) | Host::Ipv6(_) => return None,
    };
    if is_exempt(&host, exempt_hosts) {
        return None;
    }
    if host == "localhost" || !host.contains('.') || crate::url_input::ip_address_try_parse(host.trim_matches(['[', ']'])) {
        return None;
    }
    if LOCAL_SUFFIXES.iter().any(|s| host.ends_with(s)) {
        return None;
    }
    u.set_scheme("https").ok()?;
    Some(u.into())
}

/// Un host está exceptuado si él o un dominio padre lo está (neverssl.com cubre x.neverssl.com).
fn is_exempt(host: &str, exempt_hosts: &HashSet<String>) -> bool {
    let mut h = host;
    loop {
        if exempt_hosts.contains(h) {
            return true;
        }
        match h.find('.') {
            Some(dot) => h = &h[dot + 1..],
            None => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_only_public_default_port_http() {
        let cases: [(&str, Option<&str>); 10] = [
            ("http://example.com/a?b=1", Some("https://example.com/a?b=1")),
            ("http://www.infobae.com", Some("https://www.infobae.com/")),
            ("https://example.com", None),
            ("http://localhost/x", None),
            ("http://192.168.0.1/", None),
            ("http://[::1]/", None),
            ("http://router/", None),
            ("http://nas.local/", None),
            ("http://example.com:8080/", None),
            ("ftp://example.com/", None),
        ];
        for (url, expected) in cases {
            assert_eq!(upgrade(url, &HashSet::new()).as_deref(), expected, "{url}");
        }
    }

    #[test]
    fn exempt_host_and_its_subdomains_stay_on_http() {
        let exempt: HashSet<String> = ["neverssl.com".to_string()].into();
        assert_eq!(upgrade("http://neverssl.com/", &exempt), None);
        assert_eq!(upgrade("http://abc.neverssl.com/", &exempt), None);
        assert!(upgrade("http://notneverssl.com/", &exempt).is_some());
    }

    #[test]
    fn explicit_default_port_still_upgrades() {
        assert_eq!(upgrade("http://Example.com:80/x", &HashSet::new()).as_deref(), Some("https://example.com/x"));
    }
}
