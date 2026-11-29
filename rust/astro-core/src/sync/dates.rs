//! Fechas del archivo de sincronización: ISO 8601 en UTC con `Z`, escritas igual que el formato "o" de .NET
//! (System.Text.Json): fracción de hasta 7 dígitos (décimas de microsegundo) sin ceros al final, y nada de fracción
//! si es cero. Así el mismo dato da los mismos bytes en C# y en Rust.

use chrono::{DateTime, NaiveDateTime, SecondsFormat, Timelike, Utc};
use serde::{Deserialize, Deserializer, Serializer};

/// Escribe la fecha como la escribe .NET: `2026-11-29T12:00:00Z`, `2026-11-29T12:00:00.5Z`.
pub fn format(t: &DateTime<Utc>) -> String {
    // .NET guarda ticks de 100 ns: lo que sobra se descarta (truncado, no redondeo).
    let ticks = t.nanosecond() % 1_000_000_000 / 100;
    let base = t.to_rfc3339_opts(SecondsFormat::Secs, true);
    if ticks == 0 {
        return base;
    }
    let frac = format!("{ticks:07}");
    let frac = frac.trim_end_matches('0');
    format!("{}.{}Z", &base[..base.len() - 1], frac)
}

/// Lee ISO 8601 con zona (`Z` u offset) o sin zona (se toma como UTC).
pub fn parse(s: &str) -> Option<DateTime<Utc>> {
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Some(truncate(t.with_timezone(&Utc)));
    }
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f").ok().map(|n| truncate(n.and_utc()))
}

/// Lleva la fecha a la precisión de .NET (100 ns), para que comparar y volver a escribir dé lo mismo que en C#.
pub fn truncate(t: DateTime<Utc>) -> DateTime<Utc> {
    let n = t.nanosecond();
    t.with_nanosecond(n - n % 100).unwrap_or(t)
}

pub fn serialize<S: Serializer>(t: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format(t))
}

pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
    let s = String::deserialize(d)?;
    parse(&s).ok_or_else(|| serde::de::Error::custom(format!("fecha inválida: {s}")))
}

/// Igual que el módulo de arriba, para `Option<DateTime<Utc>>` (null de JSON = `None`).
pub mod option {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(t: &Option<DateTime<Utc>>, s: S) -> Result<S::Ok, S::Error> {
        match t {
            Some(t) => s.serialize_str(&super::format(t)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateTime<Utc>>, D::Error> {
        match Option::<String>::deserialize(d)? {
            None => Ok(None),
            Some(s) => super::parse(&s)
                .map(Some)
                .ok_or_else(|| serde::de::Error::custom(format!("fecha inválida: {s}"))),
        }
    }
}
