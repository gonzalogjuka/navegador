//! Convierte lo que se escribe en la barra de direcciones en una URL navegable (`UrlInput.cs`).

const KNOWN_SCHEMES: [&str; 7] = ["http", "https", "file", "about", "edge", "data", "view-source"];

/// Dirección a la que navegar: la URL tal cual si trae un esquema conocido, `https://` + el texto si parece un
/// dominio o una IP, `http://` para localhost y, si no, una búsqueda con `search_url` + el texto escapado.
pub fn resolve(input: &str, search_url: &str) -> String {
    let text = input.trim();
    if text.is_empty() {
        return "about:blank".into();
    }

    if let Some(colon) = text.find(':')
        && colon > 0
        && KNOWN_SCHEMES.contains(&text[..colon].to_lowercase().as_str())
    {
        return text.to_string();
    }

    if !text.contains(' ') && looks_like_host(text) {
        return format!("https://{text}");
    }
    if !text.contains(' ') && is_localhost(text) {
        return format!("http://{text}");
    }

    format!("{search_url}{}", escape_data_string(text))
}

fn is_localhost(text: &str) -> bool {
    let host = host_part(text);
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1"
}

fn looks_like_host(text: &str) -> bool {
    let host = host_part(text);
    if host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" {
        return false;
    }
    let Some(dot) = host.rfind('.') else { return false };
    if dot == 0 || dot == host.len() - 1 {
        return false;
    }
    let tld = &host[dot + 1..];
    (tld.chars().all(|c| c.is_ascii_alphabetic()) && tld.chars().count() >= 2) || ip_address_try_parse(host)
}

fn host_part(text: &str) -> &str {
    let host = text.find(['/', '?', '#']).map_or(text, |end| &text[..end]);
    match host.rfind(':') {
        Some(port) if port > 0 => &host[..port],
        _ => host,
    }
}

/// `Uri.EscapeDataString`: deja sólo los no reservados de RFC 3986 (`A-Z a-z 0-9 - . _ ~`) y escapa el resto en
/// UTF-8 con hex en mayúsculas.
pub fn escape_data_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `IPAddress.TryParse` de .NET: con `:` es IPv6; si no, IPv4 en la forma laxa de `inet_aton` (de 1 a 4 partes,
/// decimales, octales con `0` adelante o hexadecimales con `0x`; la última parte llena los bytes que faltan).
pub(crate) fn ip_address_try_parse(s: &str) -> bool {
    if s.contains(':') {
        let inner = s.strip_prefix('[').and_then(|r| r.split_once(']')).map_or(s, |(a, _)| a);
        let addr = inner.split_once('%').map_or(inner, |(a, _)| a);
        return addr.parse::<std::net::Ipv6Addr>().is_ok();
    }
    parse_ipv4_non_canonical(s).is_some()
}

fn parse_ipv4_non_canonical(s: &str) -> Option<u32> {
    let bytes = s.as_bytes();
    let mut parts = [0u64; 4];
    let mut dots = 0usize;
    let mut i = 0usize;
    loop {
        let mut base = 10u64;
        let mut value = 0u64;
        let mut any = false;
        if bytes.get(i) == Some(&b'0') {
            base = 8;
            any = true;
            i += 1;
            if matches!(bytes.get(i), Some(b'x' | b'X')) {
                base = 16;
                any = false;
                i += 1;
            }
        }
        while let Some(&c) = bytes.get(i) {
            let digit = match c {
                b'0'..=b'9' => (c - b'0') as u64,
                b'a'..=b'f' if base == 16 => (c - b'a' + 10) as u64,
                b'A'..=b'F' if base == 16 => (c - b'A' + 10) as u64,
                _ => break,
            };
            if digit >= base {
                break;
            }
            value = value * base + digit;
            if value > 0xFFFF_FFFF {
                return None;
            }
            any = true;
            i += 1;
        }
        if bytes.get(i) == Some(&b'.') {
            if dots >= 3 || !any || value > 0xFF {
                return None;
            }
            parts[dots] = value;
            dots += 1;
            i += 1;
            continue;
        }
        if !any || i != bytes.len() {
            return None;
        }
        parts[dots] = value;
        break;
    }
    let max_last = [0xFFFF_FFFFu64, 0xFF_FFFF, 0xFFFF, 0xFF][dots];
    if parts[dots] > max_last {
        return None;
    }
    let mut addr = 0u64;
    for (k, p) in parts[..dots].iter().enumerate() {
        addr |= p << (24 - 8 * k);
    }
    Some((addr | parts[dots]) as u32)
}

/// Host en minúsculas de una URL absoluta, o `None` (`BrowserTab.HostOf` de C#).
pub fn host_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    u.host_str().filter(|h| !h.is_empty()).map(str::to_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &str = "https://s/?q=";

    #[test]
    fn resolves_typed_text() {
        let cases = [
            ("example.com", "https://example.com"),
            ("example.com/path?x=1", "https://example.com/path?x=1"),
            ("https://example.com", "https://example.com"),
            ("localhost:5173", "http://localhost:5173"),
            ("192.168.0.1", "https://192.168.0.1"),
            ("about:blank", "about:blank"),
            ("  ", "about:blank"),
            ("como hacer pan", "https://s/?q=como%20hacer%20pan"),
            ("hola", "https://s/?q=hola"),
            ("node.js vs deno", "https://s/?q=node.js%20vs%20deno"),
            ("v1.2", "https://s/?q=v1.2"),
        ];
        for (input, expected) in cases {
            assert_eq!(resolve(input, SEARCH), expected, "{input:?}");
        }
    }

    #[test]
    fn ip_parsing_is_as_lenient_as_dotnet() {
        assert!(ip_address_try_parse("1.2"));
        assert!(ip_address_try_parse("0x7f.1"));
        assert!(ip_address_try_parse("010.0.0.1"));
        assert!(!ip_address_try_parse("08.0.0.1"));
        assert!(!ip_address_try_parse("1.2.3.256"));
        assert!(!ip_address_try_parse("1.2."));
        assert!(ip_address_try_parse("::ffff:1.2.3.4"));
        assert_eq!(resolve("1.2", SEARCH), "https://1.2");
        assert_eq!(resolve("año nuevo", SEARCH), "https://s/?q=a%C3%B1o%20nuevo");
    }
}
