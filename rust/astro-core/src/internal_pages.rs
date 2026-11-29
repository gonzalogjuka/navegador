//! Páginas propias del navegador (`InternalPages.cs`): about:blank = nueva pestaña, about:history = historial. Se
//! generan como HTML sin JavaScript y con una CSP que sólo permite estilos en línea y formularios: los títulos y URLs
//! vienen de sitios ajenos y se escapan siempre; sólo se enlazan URLs http/https. El HTML es el mismo, carácter por
//! carácter, que el de la versión C#.
//!
//! La hora local la pone quien llama (`local`): convierte una fecha UTC a la hora de la PC, como `ToLocalTime()`.

use std::fmt::Write as _;

use chrono::{DateTime, Datelike, NaiveDateTime, Utc};
use url::Url;

use crate::browser_data::{BrowserData, HistoryEntry, is_blank};

pub const NEW_TAB: &str = "about:blank";
pub const HISTORY: &str = "about:history";

pub fn is_internal(url: &str) -> bool {
    url == NEW_TAB || url == HISTORY
}

// Mismo texto que la constante `Head` de C# (con `{{`/`}}` y `{0}` del formato de .NET, que coincide con format!).
macro_rules! head {
    () => {
        r#"<!doctype html><html lang="es"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; form-action https: http:">
<title>{0}</title><style>
body{{margin:0;background:#202124;color:#e8eaed;font:15px 'Segoe UI',sans-serif}}
main{{max-width:760px;margin:0 auto;padding:12vh 24px 48px}}
h1{{font-weight:300;font-size:30px;margin:0 0 24px;letter-spacing:.5px}} h1 i{{font-style:normal;color:#8ab4f8}}
h2{{font-size:12px;font-weight:600;letter-spacing:.8px;color:#9aa0a6;text-transform:uppercase;margin:40px 0 12px}}
form{{display:flex}} input{{flex:1;background:#303134;color:#e8eaed;border:1px solid #3c4043;border-radius:24px;padding:13px 22px;font:16px 'Segoe UI';outline:none;box-shadow:0 1px 6px #0006;transition:border-color .15s,background .15s}}
input:hover{{background:#35363a}} input:focus{{border-color:#8ab4f8;background:#303134}} input::placeholder{{color:#80868b}}
.grid{{display:grid;grid-template-columns:repeat(auto-fill,minmax(160px,1fr));gap:10px}}
.tile{{display:flex;align-items:center;background:#292a2d;border:1px solid #3c4043;border-radius:12px;padding:12px;color:#e8eaed;text-decoration:none;transition:background .15s,border-color .15s,transform .15s}}
.tile span{{overflow:hidden;white-space:nowrap;text-overflow:ellipsis}}
.tile:hover{{background:#35363a;border-color:#5f6368;transform:translateY(-1px)}} .row:hover{{background:#2d2e31}}
.tile b{{flex:none;display:inline-block;width:28px;height:28px;line-height:28px;text-align:center;border-radius:8px;background:#8ab4f8;color:#202124;margin-right:10px}}
.row{{display:flex;gap:12px;padding:9px 12px;border-radius:8px;color:#e8eaed;text-decoration:none;transition:background .15s}}
.row span{{overflow:hidden;white-space:nowrap;text-overflow:ellipsis}} .t{{color:#9aa0a6;min-width:90px}} .h{{color:#9aa0a6;margin-left:auto;padding-left:12px}}
.muted{{color:#9aa0a6}}
</style></head><body><main>"#
    };
}

const TAIL: &str = "</main></body></html>";

/// Nueva pestaña: búsqueda, favoritos y las 8 visitas más recientes.
pub fn build_new_tab(data: &BrowserData, search_url: &str, local: impl Fn(DateTime<Utc>) -> NaiveDateTime) -> String {
    let mut sb = format!(head!(), "Nueva pestaña");
    sb.push_str("<h1><i>✦</i> Astro</h1>");
    append_search(&mut sb, search_url);

    if !data.bookmarks.is_empty() {
        sb.push_str("<h2>Favoritos</h2><div class=\"grid\">");
        for b in &data.bookmarks {
            if let Some(href) = safe_href(&b.url) {
                let _ = write!(
                    sb,
                    "<a class=\"tile\" href=\"{href}\" title=\"{}\"><b>{}</b><span>{}</span></a>",
                    enc(&b.url),
                    enc(&initial(&b.title, &b.url)),
                    enc(&b.title)
                );
            }
        }
        sb.push_str("</div>");
    }

    let recent = data.recent(8);
    if !recent.is_empty() {
        sb.push_str("<h2>Recientes</h2>");
        for h in recent {
            let time = local(h.last_visit_utc).format("%H:%M").to_string();
            append_row(&mut sb, h, &time);
        }
    }
    sb.push_str(TAIL);
    sb
}

/// Nueva pestaña de la ventana privada: no recibe datos del perfil normal, así que no puede mostrar ninguno.
pub fn build_private_new_tab(search_url: &str) -> String {
    let mut sb = format!(head!(), "Nueva pestaña");
    sb.push_str("<h1>Ventana privada</h1><p class=\"muted\">No trae nada de la ventana normal (favoritos, historial, cookies, sesiones, permisos, zoom) y no deja nada al cerrar.</p>");
    append_search(&mut sb, search_url);
    sb.push_str(TAIL);
    sb
}

/// Historial agrupado por día (hasta `max` entradas; C# usa 500 por defecto).
pub fn build_history(data: &BrowserData, max: usize, local: impl Fn(DateTime<Utc>) -> NaiveDateTime) -> String {
    let mut sb = format!(head!(), "Historial");
    sb.push_str("<h1>Historial</h1><p class=\"muted\">Se guarda sólo en esta PC. Para borrarlo: menú ⋮ → Borrar datos de navegación.</p>");
    let mut day: Option<String> = None;
    for h in data.recent(max) {
        let l = local(h.last_visit_utc);
        let d = day_es_ar(&l);
        if day.as_deref() != Some(d.as_str()) {
            let _ = write!(sb, "<h2>{}</h2>", enc(&d));
            day = Some(d);
        }
        append_row(&mut sb, h, &l.format("%H:%M").to_string());
    }
    if day.is_none() {
        sb.push_str("<p class=\"muted\">Todavía no hay nada.</p>");
    }
    sb.push_str(TAIL);
    sb
}

/// `ToString("dddd d 'de' MMMM", es-AR)`: "sábado 7 de noviembre".
fn day_es_ar(t: &NaiveDateTime) -> String {
    const DAYS: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
    const MONTHS: [&str; 12] = [
        "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre",
        "diciembre",
    ];
    format!(
        "{} {} de {}",
        DAYS[t.weekday().num_days_from_monday() as usize],
        t.day(),
        MONTHS[t.month0() as usize]
    )
}

fn append_search(sb: &mut String, search_url: &str) {
    // "https://www.google.com/search?q=" → action "https://www.google.com/search", campo "q".
    let (action, query) = match search_url.split_once('?') {
        Some((a, q)) => (a, Some(q)),
        None => (search_url, None),
    };
    let mut hidden = String::new();
    let mut field = "q";
    if let Some(query) = query {
        let pairs: Vec<&str> = query.split('&').filter(|p| !p.is_empty()).collect();
        for (i, pair) in pairs.iter().enumerate() {
            let (name, value) = match pair.split_once('=') {
                Some((k, v)) => (k, url_decode(v)),
                None => (*pair, String::new()),
            };
            if i == pairs.len() - 1 && value.is_empty() {
                field = name;
            } else {
                let _ = write!(hidden, "<input type=\"hidden\" name=\"{}\" value=\"{}\">", enc(name), enc(&value));
            }
        }
    }
    let Some(safe_action) = safe_href(action) else { return };
    let _ = write!(
        sb,
        "<form action=\"{safe_action}\" method=\"get\">{hidden}<input name=\"{}\" placeholder=\"Buscar en la web\" autofocus autocomplete=\"off\"></form>",
        enc(field)
    );
}

fn append_row(sb: &mut String, h: &HistoryEntry, time: &str) {
    let Some(href) = safe_href(&h.url) else { return };
    let title = if is_blank(&h.title) { &h.url } else { &h.title };
    let host = Url::parse(&h.url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    let _ = write!(
        sb,
        "<a class=\"row\" href=\"{href}\"><span class=\"t\">{}</span><span>{}</span><span class=\"h\">{}</span></a>",
        enc(time),
        enc(title),
        enc(&host)
    );
}

/// Sólo http/https, escapado para atributo. Cualquier otra cosa (javascript:, data:) no se enlaza.
fn safe_href(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    matches!(u.scheme(), "http" | "https").then(|| enc(u.as_str()))
}

/// Primera letra en mayúscula (`Trim()[..1].ToUpperInvariant()`): como C# toma una unidad UTF-16, un carácter fuera
/// del plano básico (un emoji) queda como U+FFFD al escaparlo.
fn initial(title: &str, url: &str) -> String {
    let s = if is_blank(title) { url } else { title };
    let Some(c) = s.trim().chars().next() else { return String::new() };
    if (c as u32) > 0xFFFF {
        return '\u{FFFD}'.to_string();
    }
    let mut up = c.to_uppercase();
    match (up.next(), up.next()) {
        (Some(u), None) => u.to_string(),
        _ => c.to_string(),
    }
}

/// `WebUtility.UrlDecode`: `+` es espacio y `%XX` un byte UTF-8; las secuencias inválidas quedan como están.
fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'+', _, _) => out.push(b' '),
            (b'%', Some(h), Some(l)) => {
                out.push(h * 16 + l);
                i += 2;
            }
            (c, _, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

/// `WebUtility.HtmlEncode`: `< > " ' &` como entidades y los caracteres U+00A0–U+00FF y los de fuera del plano
/// básico como `&#N;`.
fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '&' => out.push_str("&amp;"),
            c if ('\u{A0}'..='\u{FF}').contains(&c) || (c as u32) > 0xFFFF => {
                let _ = write!(out, "&#{};", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser_data::Bookmark;
    use chrono::TimeZone;

    fn utc(t: DateTime<Utc>) -> NaiveDateTime {
        t.naive_utc()
    }

    #[test]
    fn site_controlled_text_is_escaped_and_unsafe_links_are_dropped() {
        let mut d = BrowserData::default();
        d.add_visit("https://evil.com/?q=\"><script>alert(1)</script>", "<img src=x onerror=alert(1)>", Utc::now());
        d.toggle_bookmark("https://ok.com/", "\"><b>x</b>", Utc::now());
        // p. ej. data.json editado a mano
        d.bookmarks.push(Bookmark {
            url: "javascript:alert(1)".into(),
            title: "malo".into(),
            added_utc: crate::browser_data::net_default_date(),
        });

        let html = build_new_tab(&d, "https://www.google.com/search?q=", utc) + &build_history(&d, 500, utc);

        assert!(!html.contains("<script"));
        assert!(!html.contains("<img"));
        assert!(!html.contains("<b>x</b>"));
        assert!(!html.contains("javascript:"));
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
    }

    #[test]
    fn search_form_targets_engine_with_its_query_field() {
        let html = build_new_tab(&BrowserData::default(), "https://duckduckgo.com/?kp=-2&q=", utc);
        assert!(html.contains("action=\"https://duckduckgo.com/\""));
        assert!(html.contains("<input type=\"hidden\" name=\"kp\" value=\"-2\">"));
        assert!(html.contains("<input name=\"q\""));
    }

    #[test]
    fn private_new_tab_is_the_same_html_as_csharp() {
        let html = build_private_new_tab("https://www.google.com/search?q=");
        assert!(html.starts_with("<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\">\n<meta http-equiv="));
        assert!(html.contains("<title>Nueva pestaña</title><style>\nbody{margin:0;background:#202124;"));
        assert!(html.contains("\n.muted{color:#9aa0a6}\n</style></head><body><main><h1>Ventana privada</h1>"));
        assert!(html.ends_with(
            "<form action=\"https://www.google.com/search\" method=\"get\"><input name=\"q\" placeholder=\"Buscar en la web\" autofocus autocomplete=\"off\"></form></main></body></html>"
        ));
        assert!(!html.contains('\r'));
    }

    #[test]
    fn history_groups_by_local_day_in_spanish() {
        let mut d = BrowserData::default();
        d.add_visit("https://a.com/x", "Café", Utc.with_ymd_and_hms(2026, 11, 7, 12, 5, 0).unwrap());
        let html = build_history(&d, 500, utc);
        assert!(html.contains(
            "<h2>s&#225;bado 7 de noviembre</h2><a class=\"row\" href=\"https://a.com/x\"><span class=\"t\">12:05</span><span>Caf&#233;</span><span class=\"h\">a.com</span></a></main>"
        ));
        assert!(build_history(&BrowserData::default(), 500, utc).contains("<p class=\"muted\">Todavía no hay nada.</p>"));
    }

    #[test]
    fn bookmark_tile_initial_and_decoding() {
        let mut d = BrowserData::default();
        d.add_bookmark("https://a.com/", Some(" ñandú"), Utc::now());
        let html = build_new_tab(&d, "https://s/?a=x%20y+z&q=", utc);
        assert!(html.contains(
            "<a class=\"tile\" href=\"https://a.com/\" title=\"https://a.com/\"><b>&#209;</b><span> &#241;and&#250;</span></a>"
        ));
        assert!(html.contains("<input type=\"hidden\" name=\"a\" value=\"x y z\">"));
        assert!(is_internal("about:history") && !is_internal("about:config"));
    }
}
