//! Apps locales autorizadas a usar la API (integrations.json), el paquete binario de audio de la API y la apertura de
//! su WebSocket. Una app se conecta la primera vez sin token, la persona la aprueba en el navegador y recibe un token
//! que guarda para las próximas veces. Del token sólo se guarda su SHA-256 (no hay DPAPI: el archivo no tiene secretos).

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD};
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use crate::net_json;
use crate::sync::dates;

/// Permiso que la persona le dio a una app local. Del token sólo se guarda su SHA-256.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntegrationGrant {
    #[serde(rename = "App", default, deserialize_with = "null_as_default")]
    pub app: String,
    #[serde(rename = "TokenSha256", default, deserialize_with = "null_as_default")]
    pub token_sha256: String,
    #[serde(rename = "Scopes", default, deserialize_with = "null_as_default")]
    pub scopes: Vec<String>,
    #[serde(rename = "CreatedUtc", with = "dates", default = "default_date")]
    pub created_utc: DateTime<Utc>,
    /// Permisos que la app pidió después y la persona rechazó: no se le vuelven a preguntar.
    #[serde(rename = "Denied", default, deserialize_with = "null_as_default")]
    pub denied: Vec<String>,
}

/// Apps locales autorizadas a usar la API (integrations.json).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IntegrationStore {
    #[serde(rename = "Grants", default, deserialize_with = "null_as_default")]
    pub grants: Vec<IntegrationGrant>,
}

/// `null` de JSON (archivo tocado a mano) = el valor vacío, como hace C# después de leer.
fn null_as_default<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// `default(DateTime)` de C#: 0001-01-01.
fn default_date() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(1, 1, 1, 0, 0, 0).single().unwrap_or(DateTime::<Utc>::MIN_UTC)
}

impl IntegrationStore {
    /// Recibir la voz de las pestañas en reunión y mandar la voz traducida.
    pub const MEETING_AUDIO: &'static str = "meeting.audio";

    /// Crea un token nuevo para la app y lo devuelve (es la única vez que se ve en claro). Sólo falla si el sistema no
    /// da números al azar.
    pub fn grant<I, S>(&mut self, app: &str, scopes: I, now: DateTime<Utc>) -> Result<String, getrandom::Error>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes)?;
        let token = URL_SAFE_NO_PAD.encode(bytes);
        let mut distinct: Vec<String> = Vec::new();
        for s in scopes {
            if !distinct.iter().any(|d| d == s.as_ref()) {
                distinct.push(s.as_ref().to_owned());
            }
        }
        self.grants.push(IntegrationGrant {
            app: app.to_owned(),
            token_sha256: hash(&token),
            scopes: distinct,
            created_utc: dates::truncate(now),
            denied: Vec::new(),
        });
        Ok(token)
    }

    pub fn find(&self, token: Option<&str>) -> Option<&IntegrationGrant> {
        self.find_index(token).map(|i| &self.grants[i])
    }

    fn find_index(&self, token: Option<&str>) -> Option<usize> {
        let token = token.filter(|t| !t.is_empty())?;
        let h = hash(token);
        self.grants.iter().position(|g| fixed_time_equals(g.token_sha256.as_bytes(), h.as_bytes()))
    }

    /// Amplía el permiso de una app ya conectada (mismo token): la persona aprobó los permisos nuevos que pidió.
    /// Devuelve false si el token no existe.
    pub fn add_scopes<I, S>(&mut self, token: Option<&str>, scopes: I) -> bool
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let Some(i) = self.find_index(token) else { return false };
        let grant = &mut self.grants[i];
        for s in scopes {
            let s = s.as_ref();
            if !grant.scopes.iter().any(|x| x == s) {
                grant.scopes.push(s.to_owned());
            }
            // List.Remove de C#: saca sólo la primera vez que aparece.
            if let Some(p) = grant.denied.iter().position(|x| x == s) {
                grant.denied.remove(p);
            }
        }
        true
    }

    /// La persona rechazó los permisos nuevos: la app sigue con los que tenía y no se le vuelven a preguntar.
    pub fn deny_scopes<I, S>(&mut self, token: Option<&str>, scopes: I) -> bool
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let Some(i) = self.find_index(token) else { return false };
        let grant = &mut self.grants[i];
        for s in scopes {
            let s = s.as_ref();
            if !grant.scopes.iter().any(|x| x == s) && !grant.denied.iter().any(|x| x == s) {
                grant.denied.push(s.to_owned());
            }
        }
        true
    }

    pub fn revoke_all(&mut self) {
        self.grants.clear();
    }

    /// El JSON tal como lo escribe C# (`WriteIndented`, nombres en PascalCase, escapes por defecto, sin salto final).
    pub fn to_json(&self) -> String {
        let value = serde_json::to_value(self).unwrap_or_default();
        net_json::to_string(&value, true, net_json::Escaping::Default)
    }

    /// Escribe el archivo (directo, sin temporal: igual que C#).
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(path, self.to_json())
    }

    /// Lee el archivo; si no existe o no es JSON válido, un almacén vacío. Los errores de lectura se devuelven.
    pub fn load(path: &Path) -> io::Result<Self> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let bytes = fs::read(path)?;
        Ok(Self::from_json(&String::from_utf8_lossy(&bytes)))
    }

    /// Lee el JSON; vacío si no es válido.
    pub fn from_json(text: &str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        serde_json::from_str::<Option<Self>>(text).ok().flatten().unwrap_or_default()
    }
}

/// SHA-256 del token en hexadecimal mayúscula (`Convert.ToHexString`).
fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02X}")).collect()
}

/// `CryptographicOperations.FixedTimeEquals`: el tiempo no depende de dónde difieren.
fn fixed_time_equals(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Paquete binario de audio de la API: `[tipo 1 byte][pestaña i32][frecuencia i32][PCM mono 16 bits]`, todo
/// little-endian. Mic = voz original (navegador → app, siempre 16 kHz). Play = voz traducida (app → navegador).
pub mod audio_frame {
    pub const MIC: u8 = 1;
    pub const PLAY: u8 = 2;
    pub const HEADER_SIZE: usize = 9;

    /// Un paquete ya leído.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct AudioFrame {
        pub kind: u8,
        pub tab_id: i32,
        pub sample_rate: i32,
        pub pcm: Vec<u8>,
    }

    pub fn encode(kind: u8, tab_id: i32, sample_rate: i32, pcm: &[u8]) -> Vec<u8> {
        let mut frame = Vec::with_capacity(HEADER_SIZE + pcm.len());
        frame.push(kind);
        frame.extend_from_slice(&tab_id.to_le_bytes());
        frame.extend_from_slice(&sample_rate.to_le_bytes());
        frame.extend_from_slice(pcm);
        frame
    }

    /// `None` si es corto, de tipo desconocido, con frecuencia fuera de 8–48 kHz o con PCM de largo impar.
    pub fn try_decode(frame: &[u8]) -> Option<AudioFrame> {
        if frame.len() < HEADER_SIZE || !matches!(frame[0], MIC | PLAY) {
            return None;
        }
        let int = |at: usize| i32::from_le_bytes([frame[at], frame[at + 1], frame[at + 2], frame[at + 3]]);
        let sample_rate = int(5);
        if !(8000..=48000).contains(&sample_rate) || (frame.len() - HEADER_SIZE) % 2 != 0 {
            return None;
        }
        Some(AudioFrame { kind: frame[0], tab_id: int(1), sample_rate, pcm: frame[HEADER_SIZE..].to_vec() })
    }
}

/// Apertura de WebSocket de la API local (RFC 6455), sin servidor HTTP: sólo `GET /v1` con Upgrade, desde la propia
/// PC. Se rechaza cualquier pedido con Origin (lo mandan siempre los navegadores: una página web nunca puede usar la
/// API) y cualquier Host que no sea local (contra DNS rebinding).
pub mod web_socket_handshake {
    use super::*;

    pub const PATH: &str = "/v1";
    const MAGIC: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    const FORBIDDEN: &str = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct HandshakeResult {
        pub ok: bool,
        pub response: String,
        pub reason: Option<&'static str>,
    }

    fn fail(why: &'static str) -> HandshakeResult {
        HandshakeResult { ok: false, response: FORBIDDEN.to_owned(), reason: Some(why) }
    }

    pub fn check(request_head: &str) -> HandshakeResult {
        let mut lines = request_head.split("\r\n");
        let first: Vec<&str> = lines.next().unwrap_or("").split(' ').collect();
        if first.len() != 3 || first[0] != "GET" {
            return fail("not_get");
        }
        if first[1] != PATH {
            return fail("path");
        }
        // Encabezados sin distinguir mayúsculas; si se repite, gana el último.
        let mut headers: HashMap<String, &str> = HashMap::new();
        for line in lines {
            if let Some(colon) = line.find(':').filter(|&c| c > 0) {
                headers.insert(line[..colon].trim().to_lowercase(), line[colon + 1..].trim());
            }
        }
        if headers.contains_key("origin") {
            return fail("origin");
        }
        if !headers.get("host").is_some_and(|h| is_local_host(h)) {
            return fail("host");
        }
        if !headers.get("upgrade").is_some_and(|u| u.eq_ignore_ascii_case("websocket")) {
            return fail("upgrade");
        }
        let Some(key) = headers.get("sec-websocket-key").filter(|k| !k.is_empty()) else { return fail("key") };
        // Encoding.ASCII de C#: lo que no es ASCII pasa como '?'.
        let ascii: Vec<u8> = key.chars().chain(MAGIC.chars()).map(|c| if c.is_ascii() { c as u8 } else { b'?' }).collect();
        let accept = B64.encode(sha1(&ascii));
        HandshakeResult {
            ok: true,
            response: format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            ),
            reason: None,
        }
    }

    fn is_local_host(host: &str) -> bool {
        let name = if host.starts_with('[') {
            host.find(']').map_or("", |end| &host[..=end])
        } else {
            host.split(':').next().unwrap_or("")
        };
        matches!(name, "localhost" | "127.0.0.1" | "[::1]")
    }

    /// SHA-1 (sólo para `Sec-WebSocket-Accept`, que lo exige el RFC; no se usa como protección).
    fn sha1(data: &[u8]) -> [u8; 20] {
        let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
        let mut msg = data.to_vec();
        msg.push(0x80);
        while msg.len() % 64 != 56 {
            msg.push(0);
        }
        msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
        for block in msg.chunks_exact(64) {
            let mut w = [0u32; 80];
            for (i, word) in block.chunks_exact(4).enumerate() {
                w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
            }
            for i in 16..80 {
                w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
            }
            let [mut a, mut b, mut c, mut d, mut e] = h;
            for (i, wi) in w.iter().enumerate() {
                let (f, k) = match i {
                    0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                    20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                    40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                    _ => (b ^ c ^ d, 0xCA62_C1D6),
                };
                let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
                e = d;
                d = c;
                c = b.rotate_left(30);
                b = a;
                a = t;
            }
            for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
                *x = x.wrapping_add(y);
            }
        }
        let mut out = [0u8; 20];
        for (chunk, x) in out.chunks_exact_mut(4).zip(h) {
            chunk.copy_from_slice(&x.to_be_bytes());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::audio_frame::{self, AudioFrame};
    use super::web_socket_handshake as ws;
    use super::*;
    use std::path::PathBuf;

    fn temp_file() -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        std::env::temp_dir().join(format!("nav-int-{}-{nanos}.json", std::process::id()))
    }

    struct TempFile(PathBuf);
    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[test]
    fn granted_token_is_found_and_only_a_hash_is_stored() {
        let mut store = IntegrationStore::default();
        let token = store.grant("Traductor", ["meeting.audio"], Utc::now()).unwrap();
        let grant = store.find(Some(&token)).unwrap();
        assert_eq!(grant.app, "Traductor");
        assert!(grant.scopes.iter().any(|s| s == "meeting.audio"));
        assert!(!store.grants.iter().any(|g| g.token_sha256.contains(&token)));
        assert_eq!(token.len(), 43); // 32 bytes en base64url sin '='
        assert!(!token.contains(['+', '/', '=']));
    }

    #[test]
    fn unknown_token_is_rejected() {
        let mut store = IntegrationStore::default();
        store.grant("Traductor", ["meeting.audio"], Utc::now()).unwrap();
        for token in ["", "no-existe"] {
            assert!(store.find(Some(token)).is_none());
        }
        assert!(store.find(None).is_none());
    }

    #[test]
    fn survives_save_and_load_and_revoke_all_forgets_everything() {
        let path = TempFile(temp_file());
        let mut store = IntegrationStore::default();
        let token = store.grant("Traductor", ["meeting.audio"], Utc::now()).unwrap();
        store.save(&path.0).unwrap();
        let mut loaded = IntegrationStore::load(&path.0).unwrap();
        assert!(loaded.find(Some(&token)).is_some());
        loaded.revoke_all();
        assert!(loaded.find(Some(&token)).is_none());
    }

    #[test]
    fn corrupt_file_loads_empty() {
        let path = TempFile(temp_file());
        fs::write(&path.0, "{no es json").unwrap();
        assert!(IntegrationStore::load(&path.0).unwrap().grants.is_empty());
        assert!(IntegrationStore::load(&temp_file()).unwrap().grants.is_empty()); // sin archivo
    }

    #[test]
    fn add_scopes_widens_the_same_grant_and_keeps_the_token() {
        let mut store = IntegrationStore::default();
        let token = store.grant("Astro MCP", ["tabs.read", "tabs.control"], Utc::now()).unwrap();
        assert!(store.add_scopes(Some(&token), ["data.read", "tabs.read", "data.write"]));
        assert_eq!(store.grants.len(), 1);
        assert!(std::ptr::eq(&store.grants[0], store.find(Some(&token)).unwrap()));
        assert_eq!(store.grants[0].scopes, ["tabs.read", "tabs.control", "data.read", "data.write"]);
    }

    #[test]
    fn add_scopes_with_unknown_token_changes_nothing() {
        let mut store = IntegrationStore::default();
        store.grant("Astro MCP", ["tabs.read"], Utc::now()).unwrap();
        assert!(!store.add_scopes(Some("no-existe"), ["data.write"]));
        assert!(!store.add_scopes(None, ["data.write"]));
        assert_eq!(store.grants[0].scopes, ["tabs.read"]);
    }

    #[test]
    fn denied_scopes_are_remembered_until_granted_and_survive_save_and_load() {
        let path = TempFile(temp_file());
        let mut store = IntegrationStore::default();
        let token = store.grant("Astro MCP", ["tabs.read"], Utc::now()).unwrap();
        assert!(store.deny_scopes(Some(&token), ["data.write", "tabs.read"])); // lo que ya tiene no cuenta como rechazo
        store.save(&path.0).unwrap();
        let mut loaded = IntegrationStore::load(&path.0).unwrap();
        let grant = loaded.find(Some(&token)).unwrap();
        assert_eq!(grant.denied, ["data.write"]);
        assert_eq!(grant.scopes, ["tabs.read"]);
        loaded.add_scopes(Some(&token), ["data.write"]);
        let grant = loaded.find(Some(&token)).unwrap();
        assert!(grant.denied.is_empty());
        assert!(grant.scopes.iter().any(|s| s == "data.write"));
    }

    #[test]
    fn files_from_before_denied_existed_load_with_an_empty_list() {
        let path = TempFile(temp_file());
        fs::write(
            &path.0,
            r#"{"Grants":[{"App":"Eco","TokenSha256":"AB","Scopes":["meeting.audio"],"CreatedUtc":"2026-01-01T00:00:00Z"}]}"#,
        )
        .unwrap();
        let store = IntegrationStore::load(&path.0).unwrap();
        assert_eq!(store.grants.len(), 1);
        assert!(store.grants[0].denied.is_empty());
        let nulls = IntegrationStore::from_json(r#"{"Grants":[{"App":"Eco","Denied":null,"Otro":1}],"Extra":true}"#);
        assert!(nulls.grants[0].denied.is_empty());
        assert!(IntegrationStore::from_json(r#"{"Grants":null}"#).grants.is_empty());
        assert!(IntegrationStore::from_json("null").grants.is_empty());
    }

    #[test]
    fn round_trips_what_csharp_writes() {
        let nl = net_json::NEWLINE;
        let csharp = [
            "{",
            "  \"Grants\": [",
            "    {",
            "      \"App\": \"Traducci\\u00F3n \\u0022Eco\\u0022 \\u003C1\\u003E\",",
            "      \"TokenSha256\": \"0A1B2C3D4E5F60718293A4B5C6D7E8F90A1B2C3D4E5F60718293A4B5C6D7E8F9\",",
            "      \"Scopes\": [",
            "        \"meeting.audio\",",
            "        \"tabs.read\"",
            "      ],",
            "      \"CreatedUtc\": \"2026-11-29T12:34:56.1234567Z\",",
            "      \"Denied\": []",
            "    },",
            "    {",
            "      \"App\": \"Astro MCP\",",
            "      \"TokenSha256\": \"AB\",",
            "      \"Scopes\": [],",
            "      \"CreatedUtc\": \"2026-01-01T00:00:00Z\",",
            "      \"Denied\": [",
            "        \"data.write\"",
            "      ]",
            "    }",
            "  ]",
            "}",
        ]
        .join(nl);
        let store = IntegrationStore::from_json(&csharp);
        assert_eq!(store.grants[0].app, "Traducción \"Eco\" <1>");
        assert_eq!(store.to_json(), csharp);
        assert_eq!(IntegrationStore::default().to_json(), format!("{{{nl}  \"Grants\": []{nl}}}"));
    }

    #[test]
    fn token_hash_is_uppercase_hex_sha256() {
        assert_eq!(hash("abc"), "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD");
    }

    #[test]
    fn audio_frame_round_trips_kind_tab_rate_and_pcm() {
        let pcm = [1u8, 2, 3, 4];
        let frame = audio_frame::encode(audio_frame::PLAY, 42, 24000, &pcm);
        assert_eq!(
            audio_frame::try_decode(&frame),
            Some(AudioFrame { kind: audio_frame::PLAY, tab_id: 42, sample_rate: 24000, pcm: pcm.to_vec() })
        );
    }

    #[test]
    fn audio_frame_rejects_malformed_frames() {
        let frames: [&[u8]; 4] = [
            &[2, 0, 0, 0],                             // corto
            &[9, 1, 0, 0, 0, 0x80, 0x3E, 0, 0, 0, 0], // tipo desconocido
            &[2, 1, 0, 0, 0, 0x10, 0, 0, 0, 0, 0],    // 16 Hz: fuera de rango
            &[2, 1, 0, 0, 0, 0x80, 0x3E, 0, 0, 0],    // 16 kHz pero cantidad impar de bytes
        ];
        for f in frames {
            assert!(audio_frame::try_decode(f).is_none(), "{f:?}");
        }
    }

    const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

    fn request(host: &str, origin: Option<&str>, path: &str) -> String {
        format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {KEY}\r\nSec-WebSocket-Version: 13\r\n{}\r\n",
            origin.map(|o| format!("Origin: {o}\r\n")).unwrap_or_default()
        )
    }

    #[test]
    fn handshake_accepts_local_apps() {
        for host in ["localhost:47800", "127.0.0.1:47800", "[::1]:47800"] {
            let r = ws::check(&request(host, None, "/v1"));
            assert!(r.ok, "{:?}", r.reason);
            assert!(r.response.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")); // ejemplo del RFC 6455
        }
    }

    #[test]
    fn handshake_rejects_web_pages_which_always_send_origin() {
        assert!(!ws::check(&request("localhost:47800", Some("https://evil.example"), "/v1")).ok);
    }

    #[test]
    fn handshake_rejects_other_hosts_against_dns_rebinding() {
        assert!(!ws::check(&request("evil.example:47800", None, "/v1")).ok);
    }

    #[test]
    fn handshake_rejects_unknown_paths_and_plain_http() {
        assert!(!ws::check(&request("localhost:47800", None, "/otra")).ok);
        assert!(!ws::check("GET /v1 HTTP/1.1\r\nHost: localhost\r\n\r\n").ok);
    }
}
