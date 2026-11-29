use chrono::{DateTime, Duration, Utc};
use serde_json::json;

use super::crypto::KDF_ITERATIONS;
use super::*;

fn t(s: &str) -> DateTime<Utc> {
    dates::parse(s).unwrap()
}

fn bm(url: &str, title: &str, added: &str) -> SyncBookmark {
    SyncBookmark { url: url.into(), title: title.into(), added_utc: t(added) }
}

fn rm(url: &str, removed: &str) -> RemovedBookmark {
    RemovedBookmark { url: url.into(), removed_utc: t(removed) }
}

fn hist(url: &str, title: &str, last: &str, visits: u32) -> SyncHistoryEntry {
    SyncHistoryEntry { url: url.into(), title: title.into(), last_visit_utc: t(last), visits }
}

fn now() -> DateTime<Utc> {
    t("2026-11-29T12:00:00Z")
}

// Clave con pocas vueltas para las pruebas que no miran la derivación (la de 600.000 se prueba aparte).
fn quick_key(pass: &str) -> SyncKey {
    SyncKey::derive(pass, [7u8; 16], 1000)
}

#[test]
fn fechas_como_dotnet() {
    assert_eq!(dates::format(&t("2026-11-29T12:00:00Z")), "2026-11-29T12:00:00Z");
    assert_eq!(dates::format(&t("2026-11-29T12:00:00.5Z")), "2026-11-29T12:00:00.5Z");
    assert_eq!(dates::format(&t("2026-11-29T12:00:00.1234567Z")), "2026-11-29T12:00:00.1234567Z");
    // Más de 7 dígitos: se trunca a 100 ns como DateTime.
    assert_eq!(dates::format(&t("2026-11-29T12:00:00.123456789Z")), "2026-11-29T12:00:00.1234567Z");
    assert_eq!(dates::format(&t("2026-11-29T09:00:00-03:00")), "2026-11-29T12:00:00Z");
    assert_eq!(dates::format(&t("2026-11-29T12:00:00")), "2026-11-29T12:00:00Z");
}

#[test]
fn ida_y_vuelta() {
    let key = quick_key("una frase larga");
    let mut p = Payload::empty("PC-UNO", now());
    p.bookmarks.push(bm("https://a.com/", "A ñandú", "2026-11-01T10:00:00Z"));
    p.history.push(hist("https://b.com/", "B", "2026-11-02T10:00:00.25Z", 3));
    p.settings = Some(json!({"SearchUrl": "https://duckduckgo.com/?q={0}", "BlockingEnabled": true}));
    p.settings_updated_utc = Some(t("2026-11-03T00:00:00Z"));

    let env = key.seal(p.to_json().as_bytes()).unwrap();
    let file = env.to_json();
    assert!(file.starts_with(r#"{"format":"astro-sync","v":1,"kdf":{"alg":"PBKDF2-SHA256","iter":1000,"salt":""#));

    let back = Envelope::from_json(&file).unwrap();
    let again = SyncKey::for_envelope("una frase larga", &back).unwrap();
    let plain = again.open(&back).unwrap();
    assert_eq!(Payload::from_json(&plain).unwrap(), p);
    // El texto plano conserva el orden de las claves de los ajustes y los nulos explícitos.
    let text = String::from_utf8(plain).unwrap();
    assert!(text.contains(r#""settings":{"SearchUrl":"https://duckduckgo.com/?q={0}","BlockingEnabled":true}"#));
    assert!(text.ends_with(r#""historyClearedUtc":null}"#));
}

#[test]
fn nonce_nuevo_en_cada_escritura() {
    let key = quick_key("x");
    let a = key.seal(b"hola").unwrap();
    let b = key.seal(b"hola").unwrap();
    assert_ne!(a.nonce, b.nonce);
    assert_eq!(a.kdf.salt, b.kdf.salt);
}

#[test]
fn frase_incorrecta() {
    let env = quick_key("la buena").seal(b"{}").unwrap();
    let wrong = SyncKey::for_envelope("la mala", &env).unwrap();
    assert_eq!(wrong.open(&env), Err(SyncError::WrongPassphrase));
    // Un dato tocado tampoco abre.
    let mut tampered = env.clone();
    tampered.data = {
        use base64::Engine;
        let e = base64::engine::general_purpose::STANDARD;
        let mut d = e.decode(&tampered.data).unwrap();
        d[0] ^= 1;
        e.encode(d)
    };
    assert_eq!(quick_key("la buena").open(&tampered), Err(SyncError::WrongPassphrase));
}

#[test]
fn formato_desconocido_o_nuevo() {
    let mut env = quick_key("x").seal(b"{}").unwrap();
    env.v = 2;
    assert_eq!(Envelope::from_json(&env.to_json()), Err(SyncError::NewerFormat(2)));
    assert!(matches!(Envelope::from_json(r#"{"format":"otro"}"#), Err(SyncError::BadFormat(_))));
}

#[test]
fn pbkdf2_vector_rfc7914() {
    // RFC 7914 §11: PBKDF2-HMAC-SHA256("passwd", "salt", 1, 64): los primeros 32 bytes.
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(b"passwd", b"salt", 1, &mut out);
    assert_eq!(hex(&out), "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc");
}

#[test]
fn deriva_con_600000_vueltas() {
    let key = SyncKey::create("frase").unwrap();
    let env = key.seal(b"{}").unwrap();
    assert_eq!(env.kdf.iter, KDF_ITERATIONS);
    assert_eq!(SyncKey::for_envelope("frase", &env).unwrap().open(&env).unwrap(), b"{}");
}

/// Vector calculado con otra implementación (Python: `hashlib.pbkdf2_hmac` + `cryptography` AESGCM): frase
/// "frase de prueba", salt 00..0f, nonce 64..6f, texto `{"hola":"mundo"}`.
#[test]
fn vector_independiente() {
    let salt: [u8; 16] = core::array::from_fn(|i| i as u8);
    let nonce: [u8; 12] = core::array::from_fn(|i| 100 + i as u8);
    let key = SyncKey::derive("frase de prueba", salt, KDF_ITERATIONS);
    let env = key.seal_with_nonce(br#"{"hola":"mundo"}"#, nonce).unwrap();
    let expected = r#"{"format":"astro-sync","v":1,"kdf":{"alg":"PBKDF2-SHA256","iter":600000,"salt":"AAECAwQFBgcICQoLDA0ODw=="},"nonce":"ZGVmZ2hpamtsbW5v","data":"my0MhC374474jchFvQ/H+5LhErDrn4ZXQUViz7UdFCU="}"#;
    assert_eq!(env.to_json(), expected);
    assert_eq!(key.open(&Envelope::from_json(expected).unwrap()).unwrap(), br#"{"hola":"mundo"}"#);
}

// Vector fijo compartido con C# (`tests/Navegador.Tests/SyncTests.cs`, VectorPhrase/VectorKeyHex/VectorPlaintext/
// VectorEnvelope): frase con tilde (UTF-8), salt 00..0f, nonce f0..fb, texto plano exacto de `SyncPayload`.
const VECTOR_PHRASE: &str = "correcto caballo batería grapa";
const VECTOR_KEY_HEX: &str = "68ed78862075d0d85aa40b030d1ba95ce55a8c36050851856c53ccfa8833ebd4";
const VECTOR_PLAINTEXT: &str = r#"{"updatedUtc":"2026-11-29T12:00:00Z","device":"PC-PRUEBA","bookmarks":[{"url":"https://a.com/","title":"A","addedUtc":"2026-11-29T10:00:00Z"}],"removedBookmarks":[{"url":"https://b.com/","removedUtc":"2026-11-28T10:00:00.5Z"}],"history":[{"url":"https://a.com/","title":"A","lastVisitUtc":"2026-11-29T11:00:00Z","visits":3}],"settings":{"SearchUrl":"https://duckduckgo.com/?q="},"settingsUpdatedUtc":"2026-11-29T09:00:00Z","historyClearedUtc":null}"#;
const VECTOR_ENVELOPE: &str = r#"{"format":"astro-sync","v":1,"kdf":{"alg":"PBKDF2-SHA256","iter":600000,"salt":"AAECAwQFBgcICQoLDA0ODw=="},"nonce":"8PHy8/T19vf4+fr7","data":"FujreeB0Q5jcre8QGjmhA6ttXXDpmW2PKJAnJtSNDJ//ttC/0+vw0tSQRp3ddyV4eMbJBjt26yYBr8KYgFhMGVr/+EyeRSKBytj8pYpI22tu9i7912/hSVYd5pvDgFytLjrBTG7pdNZWHNi531Fz/BtxKayvLaqy4rlwdV8zreuR0hm3u1x/tn5NoYm9tWA458oiuYC4Ocwgp0gTKOJbzcUuddoKf3BvbdfudFmeu1FPDkAgsl4g3AeHvA4YO96u6e/MmbC6SFz7Py5zxOeRevEXYICHQBcYHOPrbfeSqyZQs56VAtSGE7ZGTyP5zsLc0RMAvnQD4sHyaQK/ibaTHHyuiEzrwzmWdQbDVgou+/Y0oJOBgDII/gOQbVuVQuuNX3MqbXdw65z5C+4bbTpXTCpqdgayNAniFkJ/SYZx/RkG9ClEgYXRbAsh8iLARY4EPmDAUr2uWsS8vtRhEXj+92rSJeHxz7iMtjl/qMjQNCCvRadOVDOd5/MoSa5ZoyZraczyUxxT+6kM36yxUABIR2X2zWRQrUc0wxHxNDwulu2xCItTNjU3hNSEb93OpXwiRg4Cd6ZqEZTLwEsnFhQg7uzQ/hkwdT0cxGTWZT7HumI="}"#;

#[test]
fn vector_fijo_csharp() {
    let salt: [u8; 16] = core::array::from_fn(|i| i as u8);
    let nonce: [u8; 12] = core::array::from_fn(|i| 0xf0 + i as u8);
    let key = SyncKey::derive(VECTOR_PHRASE, salt, KDF_ITERATIONS);
    assert_eq!(hex(key.key_bytes()), VECTOR_KEY_HEX);

    // Cifrar el mismo texto con el mismo nonce da el mismo archivo, byte a byte.
    assert_eq!(key.seal_with_nonce(VECTOR_PLAINTEXT.as_bytes(), nonce).unwrap().to_json(), VECTOR_ENVELOPE);

    // Abrir el archivo de C# con la frase (salt y vueltas salen del sobre) da el texto exacto.
    let env = Envelope::from_json(VECTOR_ENVELOPE).unwrap();
    let plain = SyncKey::for_envelope(VECTOR_PHRASE, &env).unwrap().open(&env).unwrap();
    assert_eq!(plain, VECTOR_PLAINTEXT.as_bytes());

    // El payload de Rust se lee y se vuelve a escribir igual que lo escribe C#.
    let p = Payload::from_json(&plain).unwrap();
    assert_eq!(p.removed_bookmarks[0].removed_utc, t("2026-11-28T10:00:00.5Z"));
    assert_eq!(p.history_cleared_utc, None);
    assert_eq!(p.to_json(), VECTOR_PLAINTEXT);

    assert_eq!(SyncKey::for_envelope("correcto caballo bateria grapa", &env).unwrap().open(&env), Err(SyncError::WrongPassphrase));
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

// ---------- Mezcla ----------

fn payload(device: &str) -> Payload {
    Payload::empty(device, now())
}

#[test]
fn favoritos_union_y_orden() {
    let mut l = payload("L");
    l.bookmarks = vec![bm("https://Z.com", "Z", "2026-11-10T00:00:00Z"), bm("https://a.com/", "A", "2026-11-01T00:00:00Z")];
    let mut r = payload("R");
    r.bookmarks = vec![
        bm("https://c.com/", "C", "2026-11-20T00:00:00Z"),
        bm("https://b.com/", "B", "2026-11-05T00:00:00Z"),
        bm("https://a.com/", "A nuevo", "2026-11-02T00:00:00Z"),
        bm("chrome://settings", "x", "2026-11-02T00:00:00Z"),
    ];
    let m = merge(&l, Some(&r), SyncKinds::default(), now());
    let urls: Vec<_> = m.bookmarks.iter().map(|b| b.url.as_str()).collect();
    assert_eq!(urls, ["https://z.com/", "https://a.com/", "https://b.com/", "https://c.com/"]);
    assert_eq!(m.bookmarks[1].title, "A nuevo");
    assert_eq!(m.device, "L");
    assert_eq!(m.updated_utc, now());
}

#[test]
fn favoritos_lapidas() {
    let mut l = payload("L");
    // Se quitó en esta PC después de que la otra lo agregó: queda borrado.
    l.removed_bookmarks = vec![rm("https://a.com/", "2026-11-10T00:00:00Z"), rm("https://viejo.com/", "2026-08-01T00:00:00Z")];
    l.bookmarks = vec![bm("https://b.com/", "B", "2026-11-12T00:00:00Z")];
    let mut r = payload("R");
    r.bookmarks = vec![
        bm("https://a.com/", "A", "2026-11-05T00:00:00Z"),
        bm("https://b.com/", "B", "2026-11-11T00:00:00Z"),
        bm("https://e.com/", "E", "2026-11-09T00:00:00Z"),
    ];
    // b: la lápida remota es anterior al agregado local → vuelve y su lápida se borra.
    // e: empate entre agregado y lápida → queda borrado.
    r.removed_bookmarks = vec![rm("https://b.com/", "2026-11-11T12:00:00Z"), rm("https://e.com/", "2026-11-09T00:00:00Z")];
    let m = merge(&l, Some(&r), SyncKinds::default(), now());
    let urls: Vec<_> = m.bookmarks.iter().map(|b| b.url.as_str()).collect();
    assert_eq!(urls, ["https://b.com/"]);
    // La lápida de más de 90 días se descarta; la de b se borra porque b ganó.
    // Salen por fecha de borrado y después por URL.
    assert_eq!(m.removed_bookmarks, vec![rm("https://e.com/", "2026-11-09T00:00:00Z"), rm("https://a.com/", "2026-11-10T00:00:00Z")]);
}

#[test]
fn lapida_justo_en_90_dias_queda() {
    let mut l = payload("L");
    let edge = now() - Duration::days(90);
    l.removed_bookmarks = vec![RemovedBookmark { url: "https://a.com/".into(), removed_utc: edge }];
    let m = merge(&l, None, SyncKinds::default(), now());
    assert_eq!(m.removed_bookmarks.len(), 1);
}

#[test]
fn historial_maximos_titulo_y_orden() {
    let mut l = payload("L");
    l.history = vec![
        hist("https://a.com", "A local", "2026-11-10T00:00:00Z", 2),
        hist("https://b.com/", "B", "2026-11-01T00:00:00Z", 9),
        hist("https://d.com/", "D local", "2026-11-03T00:00:00Z", 1),
    ];
    let mut r = payload("R");
    r.history = vec![
        hist("https://a.com/", "A remoto", "2026-11-05T00:00:00Z", 7),
        hist("https://b.com/", "", "2026-11-20T00:00:00Z", 1),
        hist("https://c.com/", "C", "2026-11-03T00:00:00Z", 1),
        hist("https://d.com/", "D remoto", "2026-11-03T00:00:00Z", 4),
    ];
    let m = merge(&l, Some(&r), SyncKinds::default(), now());
    assert_eq!(
        m.history,
        vec![
            hist("https://b.com/", "B", "2026-11-20T00:00:00Z", 9),
            hist("https://a.com/", "A local", "2026-11-10T00:00:00Z", 7),
            hist("https://d.com/", "D local", "2026-11-03T00:00:00Z", 4),
            hist("https://c.com/", "C", "2026-11-03T00:00:00Z", 1),
        ]
    );
}

#[test]
fn historial_borrado_no_vuelve() {
    let mut l = payload("L");
    l.history_cleared_utc = Some(t("2026-11-15T00:00:00Z"));
    l.history = vec![hist("https://nuevo.com/", "N", "2026-11-16T00:00:00Z", 1)];
    let mut r = payload("R");
    r.history = vec![hist("https://viejo.com/", "V", "2026-11-15T00:00:00Z", 3), hist("https://otro.com/", "O", "2026-11-20T00:00:00Z", 1)];
    let m = merge(&l, Some(&r), SyncKinds::default(), now());
    let urls: Vec<_> = m.history.iter().map(|h| h.url.as_str()).collect();
    assert_eq!(urls, ["https://otro.com/", "https://nuevo.com/"]);
    assert_eq!(m.history_cleared_utc, Some(t("2026-11-15T00:00:00Z")));
}

#[test]
fn historial_recorte_2000() {
    let base = t("2026-01-01T00:00:00Z");
    let mk = |i: i64| SyncHistoryEntry {
        url: format!("https://s{i}.com/"),
        title: String::new(),
        last_visit_utc: base + Duration::minutes(i),
        visits: 1,
    };
    let mut l = payload("L");
    l.history = (0..1500).map(mk).collect();
    let mut r = payload("R");
    r.history = (1500..2600).map(mk).collect();
    let m = merge(&l, Some(&r), SyncKinds::default(), now());
    assert_eq!(m.history.len(), merge::MAX_HISTORY);
    assert_eq!(m.history[0].url, "https://s2599.com/");
    assert_eq!(m.history.last().unwrap().url, "https://s600.com/");
}

#[test]
fn ajustes_gana_el_mas_nuevo() {
    let mut l = payload("L");
    l.settings = Some(json!({"SearchUrl": "local", "Zoom": 1}));
    l.settings_updated_utc = Some(t("2026-11-10T00:00:00Z"));
    let mut r = payload("R");
    r.settings = Some(json!({"SearchUrl": "remoto", "Nueva": "x"}));
    r.settings_updated_utc = Some(t("2026-11-11T00:00:00Z"));
    let m = merge(&l, Some(&r), SyncKinds::default(), now());
    assert_eq!(m.settings, r.settings);

    // Gana el local (y en empate también): sus claves pisan, las desconocidas del remoto quedan.
    r.settings_updated_utc = l.settings_updated_utc;
    let m = merge(&l, Some(&r), SyncKinds::default(), now());
    assert_eq!(m.settings, Some(json!({"SearchUrl": "local", "Nueva": "x", "Zoom": 1})));
    assert_eq!(m.settings_updated_utc, l.settings_updated_utc);

    // null pierde.
    r.settings_updated_utc = None;
    let mut l2 = l.clone();
    l2.settings_updated_utc = None;
    r.settings_updated_utc = Some(t("2020-01-01T00:00:00Z"));
    assert_eq!(merge(&l2, Some(&r), SyncKinds::default(), now()).settings, r.settings);
}

#[test]
fn tipos_apagados_conservan_el_remoto() {
    let mut l = payload("L");
    l.bookmarks = vec![bm("https://local.com/", "L", "2026-11-10T00:00:00Z")];
    l.history = vec![hist("https://local.com/", "L", "2026-11-10T00:00:00Z", 1)];
    l.settings = Some(json!({"A": 1}));
    l.settings_updated_utc = Some(t("2026-11-28T00:00:00Z"));
    l.history_cleared_utc = Some(t("2026-11-28T00:00:00Z"));
    let mut r = payload("R");
    r.bookmarks = vec![bm("https://remoto.com/", "R", "2026-11-01T00:00:00Z")];
    r.removed_bookmarks = vec![rm("https://x.com/", "2020-01-01T00:00:00Z")];
    r.history = vec![hist("https://remoto.com/", "R", "2026-11-01T00:00:00Z", 1)];
    r.settings = Some(json!({"A": 2}));
    r.settings_updated_utc = Some(t("2026-11-01T00:00:00Z"));
    let off = SyncKinds { bookmarks: false, history: false, settings: false };
    let m = merge(&l, Some(&r), off, now());
    assert_eq!(m.bookmarks, r.bookmarks);
    assert_eq!(m.removed_bookmarks, r.removed_bookmarks);
    assert_eq!(m.history, r.history);
    assert_eq!(m.history_cleared_utc, None);
    assert_eq!(m.settings, r.settings);
    assert_eq!(m.settings_updated_utc, r.settings_updated_utc);

    // Sin nada en la cuenta, lo apagado no se sube.
    let m = merge(&l, None, off, now());
    assert!(m.bookmarks.is_empty() && m.history.is_empty() && m.settings.is_none());
}

// ---------- Cuenta (sin red) ----------

#[test]
fn dos_pcs_por_el_mismo_gist() {
    let gh = MemoryGitHub::new("tok", "gonza");
    *gh.pending_polls.borrow_mut() = 2;
    let code = gh.request_device_code().unwrap();
    assert_eq!(gh.poll_token(&code.device_code).unwrap(), TokenPoll::Pending);
    assert_eq!(gh.poll_token(&code.device_code).unwrap(), TokenPoll::Pending);
    let TokenPoll::Token(token) = gh.poll_token(&code.device_code).unwrap() else { panic!() };
    assert_eq!(gh.login(&token).unwrap(), "gonza");

    // PC 1: cuenta vacía, crea la clave y sube.
    let k1 = unlock(&gh, &token, "frase compartida").unwrap();
    let mut p1 = payload("PC-1");
    p1.bookmarks = vec![bm("https://uno.com/", "Uno", "2026-11-01T00:00:00Z")];
    sync_once(&gh, &token, &k1, &p1, SyncKinds::default(), now()).unwrap();
    let file = gh.gist.borrow().clone().unwrap().content;
    assert!(!file.contains("uno.com"), "el gist nunca tiene datos en claro");

    // PC 2: frase equivocada, después la buena; baja lo de la PC 1 y suma lo suyo.
    assert_eq!(unlock(&gh, &token, "otra").unwrap_err(), SyncError::WrongPassphrase);
    let k2 = unlock(&gh, &token, "frase compartida").unwrap();
    assert_eq!(k2.salt(), k1.salt());
    let mut p2 = payload("PC-2");
    p2.bookmarks = vec![bm("https://dos.com/", "Dos", "2026-11-02T00:00:00Z")];
    let m = sync_once(&gh, &token, &k2, &p2, SyncKinds::default(), now() + Duration::seconds(1)).unwrap();
    let urls: Vec<_> = m.bookmarks.iter().map(|b| b.url.as_str()).collect();
    assert_eq!(urls, ["https://dos.com/", "https://uno.com/"]);
    assert_eq!(*gh.writes.borrow(), 2);

    // PC 1 vuelve a sincronizar con sus favoritos en otro orden y otra fecha: lo mezclado es igual a lo de la cuenta
    // salvo el orden, así que no se sube de nuevo.
    let mut again = m.clone();
    again.device = "PC-1".into();
    again.bookmarks.reverse();
    sync_once(&gh, &token, &k1, &again, SyncKinds::default(), now() + Duration::seconds(30)).unwrap();
    assert_eq!(*gh.writes.borrow(), 2);

    // Token vencido.
    assert_eq!(sync_once(&gh, "otro", &k2, &p2, SyncKinds::default(), now()).unwrap_err(), SyncError::Unauthorized);
}
