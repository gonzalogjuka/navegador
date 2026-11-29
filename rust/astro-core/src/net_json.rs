//! Escritura de JSON byte a byte igual que System.Text.Json (.NET 8): sangría de 2 espacios, salto de línea del
//! sistema, escapes del codificador elegido y números `double` con el formato corto de .NET (`0.5`, `1`, `1E+21`).
//! La versión C# y la de Rust leen y escriben los mismos archivos: todo JSON que escribe Astro pasa por acá.

use serde_json::{Number, Value};

/// `Environment.NewLine`: System.Text.Json lo usa en la salida indentada.
pub const NEWLINE: &str = if cfg!(windows) { "\r\n" } else { "\n" };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Escaping {
    /// `JavaScriptEncoder.Default`: escapa todo lo que no es ASCII imprimible y `"&'+<>\``.
    Default,
    /// `JavaScriptEncoder.UnsafeRelaxedJsonEscaping`: sólo `"`, `\`, controles y lo que está fuera del plano básico.
    Relaxed,
}

pub fn to_string(v: &Value, indented: bool, esc: Escaping) -> String {
    let mut out = String::new();
    write_value(&mut out, v, indented, esc, 0);
    out
}

fn write_value(out: &mut String, v: &Value, indented: bool, esc: Escaping, depth: usize) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_number(out, n),
        Value::String(s) => write_str(out, s, esc),
        Value::Array(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                line(out, indented, depth + 1);
                write_value(out, item, indented, esc, depth + 1);
            }
            line(out, indented, depth);
            out.push(']');
        }
        Value::Object(o) => {
            if o.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, item)) in o.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                line(out, indented, depth + 1);
                write_str(out, k, esc);
                out.push_str(if indented { ": " } else { ":" });
                write_value(out, item, indented, esc, depth + 1);
            }
            line(out, indented, depth);
            out.push('}');
        }
    }
}

fn line(out: &mut String, indented: bool, depth: usize) {
    if indented {
        out.push_str(NEWLINE);
        for _ in 0..depth {
            out.push_str("  ");
        }
    }
}

fn write_number(out: &mut String, n: &Number) {
    match n.as_f64().filter(|_| n.is_f64()) {
        Some(f) => out.push_str(&format_double(f)),
        None => out.push_str(&n.to_string()),
    }
}

/// `double.ToString()` de .NET Core 3.0+: el texto más corto que vuelve al mismo número, en notación científica
/// (`1E+15`, `1E-05`) si el exponente es 15 o más, o menor que -5.
pub fn format_double(f: f64) -> String {
    let sci = format!("{f:e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    if f == 0.0 || (-5..15).contains(&exp) {
        return format!("{f}");
    }
    let sign = if exp < 0 { '-' } else { '+' };
    format!("{mantissa}E{sign}{:02}", exp.abs())
}

fn write_str(out: &mut String, s: &str, esc: Escaping) {
    out.push('"');
    let mut units = [0u16; 2];
    for c in s.chars() {
        let keep = match esc {
            Escaping::Default => (' '..='~').contains(&c) && !"\"&'+<>\\`".contains(c),
            Escaping::Relaxed => {
                c != '"'
                    && c != '\\'
                    && !c.is_control()
                    && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{e000}'..='\u{f8ff}' | '\u{fffe}' | '\u{ffff}')
                    && (c as u32) < 0x10000
            }
        };
        if keep {
            out.push(c);
            continue;
        }
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\\' => out.push_str("\\\\"),
            '"' if esc == Escaping::Relaxed => out.push_str("\\\""),
            _ => {
                for u in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{:04X}", u));
                }
            }
        }
    }
    out.push('"');
}

/// Serializa cualquier tipo con [`to_string`] (pasando por `serde_json::Value`, que con `preserve_order` conserva el
/// orden de los campos).
pub fn to_string_of<T: serde::Serialize + ?Sized>(v: &T, indented: bool, esc: Escaping) -> String {
    serde_json::to_value(v).map(|v| to_string(&v, indented, esc)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_are_written_like_dotnet() {
        let f = format_double;
        assert_eq!(f(0.0), "0");
        assert_eq!(f(1.0), "1");
        assert_eq!(f(0.35), "0.35");
        assert_eq!(f(-2.5), "-2.5");
        assert_eq!(f(1e14), "100000000000000");
        assert_eq!(f(1e15), "1E+15");
        assert_eq!(f(1.5e-7), "1.5E-07");
        assert_eq!(f(0.0001), "0.0001");
    }

    #[test]
    fn default_escaping_matches_dotnet() {
        let s = to_string(&Value::String("a\"<>&'+`\\\n\u{1}ñ😀".into()), false, Escaping::Default);
        assert_eq!(s, r#""a\u0022\u003C\u003E\u0026\u0027\u002B\u0060\\\n\u0001\u00F1\uD83D\uDE00""#);
    }

    #[test]
    fn relaxed_escaping_keeps_accents_and_symbols() {
        let s = to_string(&Value::String("a\"<ñ😀".into()), false, Escaping::Relaxed);
        assert_eq!(s, r#""a\"<ñ\uD83D\uDE00""#);
    }

    #[test]
    fn indented_uses_two_spaces_and_empty_containers_stay_inline() {
        let v = serde_json::json!({"a": [], "b": {}, "c": [1]});
        let nl = NEWLINE;
        assert_eq!(to_string(&v, true, Escaping::Default), format!("{{{nl}  \"a\": [],{nl}  \"b\": {{}},{nl}  \"c\": [{nl}    1{nl}  ]{nl}}}"));
    }
}
