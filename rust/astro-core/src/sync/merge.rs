//! Mezcla de lo local con lo que hay en la cuenta. Función pura: mismas entradas, mismo resultado, en C#
//! (`SyncMerge.Merge`) y en Rust.
//!
//! - Sólo entran URL http/https, normalizadas como `Uri.AbsoluteUri` de .NET (esquema y host en minúsculas, `/` si
//!   no hay ruta, sin el puerto por defecto).
//! - Favoritos: por URL. Queda si su `addedUtc` más nuevo es posterior a la lápida más nueva (empate: queda borrado);
//!   si queda, su lápida se borra. Título del agregado más nuevo (empate: el local). Orden: los locales en su orden y
//!   después los remotos nuevos por `addedUtc`. Las lápidas de más de 90 días se descartan.
//! - Historial: `historyClearedUtc` = el más nuevo de los dos, y se descarta lo visitado hasta esa fecha. Por URL:
//!   última visita y visitas = el máximo, título de la visita más reciente (empate: el local; un título vacío no pisa).
//!   Queda ordenado de la visita más nueva a la más vieja, recortado a 2000.
//! - Ajustes: gana el `settingsUpdatedUtc` más nuevo (null pierde; empate o los dos null: el local). Si gana el
//!   local, sus claves pisan las del objeto remoto y las claves que esta versión no conoce se conservan.
//! - Un tipo apagado en esta PC no se sube ni se baja: queda lo que había en la cuenta.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use serde_json::Value;

use super::dates;
use super::payload::{Payload, RemovedBookmark, SyncBookmark, SyncHistoryEntry};

pub const MAX_HISTORY: usize = 2000;
pub const TOMBSTONE_DAYS: i64 = 90;

/// Qué se sincroniza en esta PC (`SyncBookmarks`, `SyncHistory`, `SyncSettings` de los ajustes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncKinds {
    pub bookmarks: bool,
    pub history: bool,
    pub settings: bool,
}

impl Default for SyncKinds {
    fn default() -> Self {
        SyncKinds { bookmarks: true, history: true, settings: true }
    }
}

/// Mezcla `local` (lo de esta PC, armado como payload) con `remote` (lo descifrado de la cuenta, `None` si todavía no
/// hay nada). Devuelve lo que se sube; de ahí esta PC toma los tipos que tiene prendidos.
pub fn merge(local: &Payload, remote: Option<&Payload>, kinds: SyncKinds, now: DateTime<Utc>) -> Payload {
    let now = dates::truncate(now);
    let mut out = Payload::empty(local.device.clone(), now);

    if kinds.bookmarks {
        let (b, r) = merge_bookmarks(
            &local.bookmarks,
            &local.removed_bookmarks,
            remote.map_or(&[][..], |r| &r.bookmarks),
            remote.map_or(&[][..], |r| &r.removed_bookmarks),
            now,
        );
        out.bookmarks = b;
        out.removed_bookmarks = r;
    } else if let Some(r) = remote {
        out.bookmarks = r.bookmarks.clone();
        out.removed_bookmarks = r.removed_bookmarks.clone();
    }

    if kinds.history {
        let cleared = latest(local.history_cleared_utc, remote.and_then(|r| r.history_cleared_utc));
        out.history = merge_history(&local.history, remote.map_or(&[][..], |r| &r.history), cleared);
        out.history_cleared_utc = cleared;
    } else if let Some(r) = remote {
        out.history = r.history.clone();
        out.history_cleared_utc = r.history_cleared_utc;
    }

    match remote {
        Some(r) if !kinds.settings || newer(r.settings_updated_utc, local.settings_updated_utc) => {
            out.settings = r.settings.clone();
            out.settings_updated_utc = r.settings_updated_utc;
        }
        None if !kinds.settings => {}
        _ => {
            out.settings = overlay(remote.and_then(|r| r.settings.as_ref()), local.settings.as_ref());
            out.settings_updated_utc = local.settings_updated_utc;
        }
    }
    out
}

/// `a` es más nueva que `b` (null siempre pierde; empate: no).
fn newer(a: Option<DateTime<Utc>>, b: Option<DateTime<Utc>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a > b,
        (Some(_), None) => true,
        _ => false,
    }
}

fn latest(a: Option<DateTime<Utc>>, b: Option<DateTime<Utc>>) -> Option<DateTime<Utc>> {
    a.max(b)
}

/// Objeto remoto con las claves locales encima (las existentes quedan en su lugar, las nuevas al final).
fn overlay(remote: Option<&Value>, local: Option<&Value>) -> Option<Value> {
    match (remote, local) {
        (Some(Value::Object(r)), Some(Value::Object(l))) => {
            let mut m = r.clone();
            for (k, v) in l {
                m.insert(k.clone(), v.clone());
            }
            Some(Value::Object(m))
        }
        (_, l) => l.cloned(),
    }
}

pub fn merge_bookmarks(
    local: &[SyncBookmark],
    local_removed: &[RemovedBookmark],
    remote: &[SyncBookmark],
    remote_removed: &[RemovedBookmark],
    now: DateTime<Utc>,
) -> (Vec<SyncBookmark>, Vec<RemovedBookmark>) {
    // Lápidas: la más nueva por URL, en orden de aparición (locales primero).
    let mut tomb_order: Vec<String> = Vec::new();
    let mut tombs: HashMap<String, DateTime<Utc>> = HashMap::new();
    for t in local_removed.iter().chain(remote_removed) {
        let Some(url) = normalize_url(&t.url) else { continue };
        match tombs.get_mut(&url) {
            Some(at) => *at = (*at).max(t.removed_utc),
            None => {
                tombs.insert(url.clone(), t.removed_utc);
                tomb_order.push(url);
            }
        }
    }

    // Favoritos: el agregado más nuevo por URL; empate: el primero que apareció (el local).
    let mut adds: HashMap<String, SyncBookmark> = HashMap::new();
    let mut local_order: Vec<String> = Vec::new();
    let mut remote_new: Vec<String> = Vec::new();
    for (b, is_local) in local.iter().map(|b| (b, true)).chain(remote.iter().map(|b| (b, false))) {
        let Some(url) = normalize_url(&b.url) else { continue };
        match adds.get_mut(&url) {
            Some(cur) => {
                if b.added_utc > cur.added_utc {
                    cur.added_utc = b.added_utc;
                    cur.title = b.title.clone();
                }
            }
            None => {
                adds.insert(url.clone(), SyncBookmark { url: url.clone(), title: b.title.clone(), added_utc: b.added_utc });
                if is_local { local_order.push(url) } else { remote_new.push(url) }
            }
        }
    }
    // Los remotos nuevos van por fecha de agregado (orden estable: empate, el orden en que venían).
    remote_new.sort_by_key(|u| adds[u].added_utc);

    let alive = |u: &String| tombs.get(u).is_none_or(|removed| adds[u].added_utc > *removed);
    let bookmarks: Vec<SyncBookmark> =
        local_order.iter().chain(&remote_new).filter(|u| alive(u)).map(|u| adds[u].clone()).collect();

    // Si el favorito volvió a agregarse después, su lápida ya no sirve (igual que al volver a marcarlo).
    let limit = now - Duration::days(TOMBSTONE_DAYS);
    let mut removed: Vec<RemovedBookmark> = tomb_order
        .into_iter()
        .filter(|u| tombs[u] >= limit && !(adds.contains_key(u) && alive(u)))
        .map(|u| RemovedBookmark { removed_utc: tombs[&u], url: u })
        .collect();
    // Mismo orden que C#: por fecha de borrado y después por URL (ordinal).
    removed.sort_by(|a, b| a.removed_utc.cmp(&b.removed_utc).then_with(|| a.url.cmp(&b.url)));
    (bookmarks, removed)
}

/// Mismo contenido, sin mirar `updatedUtc`, `device` ni el orden de las listas (como `SyncPayload.SameContent` de
/// C#). Si lo mezclado es igual a lo que ya está en la cuenta, no hace falta subirlo: si no, dos PCs con los favoritos
/// en distinto orden se re-suben en cada vuelta.
pub fn same_content(a: &Payload, b: &Payload) -> bool {
    fn set<T: Ord + Clone>(v: &[T]) -> Vec<T> {
        let mut v = v.to_vec();
        v.sort();
        v.dedup();
        v
    }
    let bk = |p: &Payload| set(&p.bookmarks.iter().map(|b| (b.url.clone(), b.title.clone(), b.added_utc)).collect::<Vec<_>>());
    let rm = |p: &Payload| set(&p.removed_bookmarks.iter().map(|r| (r.url.clone(), r.removed_utc)).collect::<Vec<_>>());
    let hs = |p: &Payload| {
        set(&p.history.iter().map(|h| (h.url.clone(), h.title.clone(), h.last_visit_utc, h.visits)).collect::<Vec<_>>())
    };
    bk(a) == bk(b)
        && rm(a) == rm(b)
        && hs(a) == hs(b)
        && a.settings == b.settings
        && a.settings_updated_utc == b.settings_updated_utc
        && a.history_cleared_utc == b.history_cleared_utc
}

/// Junta el historial de los dos lados descartando lo visitado hasta `cleared` (inclusive).
pub fn merge_history(
    local: &[SyncHistoryEntry],
    remote: &[SyncHistoryEntry],
    cleared: Option<DateTime<Utc>>,
) -> Vec<SyncHistoryEntry> {
    let mut order: Vec<String> = Vec::new();
    let mut by_url: HashMap<String, SyncHistoryEntry> = HashMap::new();
    for h in local.iter().chain(remote) {
        if cleared.is_some_and(|c| h.last_visit_utc <= c) {
            continue;
        }
        let Some(url) = normalize_url(&h.url) else { continue };
        match by_url.get_mut(&url) {
            Some(cur) => {
                if h.last_visit_utc > cur.last_visit_utc {
                    cur.last_visit_utc = h.last_visit_utc;
                    if !h.title.trim().is_empty() {
                        cur.title = h.title.clone();
                    }
                } else if cur.title.trim().is_empty() {
                    cur.title = h.title.clone();
                }
                cur.visits = cur.visits.max(h.visits);
            }
            None => {
                by_url.insert(url.clone(), SyncHistoryEntry { url: url.clone(), ..h.clone() });
                order.push(url);
            }
        }
    }
    let mut out: Vec<SyncHistoryEntry> = order.into_iter().map(|u| by_url.remove(&u).unwrap()).collect();
    // Orden estable: con la misma fecha queda primero el que apareció antes (el local).
    out.sort_by(|a, b| b.last_visit_utc.cmp(&a.last_visit_utc));
    out.truncate(MAX_HISTORY);
    out
}

/// Clave de una página: `None` si no es http/https (no se sincroniza). Normaliza con WHATWG, que para http/https da
/// lo mismo que `Uri.AbsoluteUri` de .NET; si no se puede leer, queda tal cual.
pub fn normalize_url(url: &str) -> Option<String> {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return None;
    }
    Some(url::Url::parse(url).map_or_else(|_| url.to_string(), String::from))
}
