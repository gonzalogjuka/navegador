//! Mensajes del named pipe entre Astro y su traductor (astro-voz.exe): 1 byte de tipo, 4 bytes de largo
//! (little-endian) y el contenido. El audio va en binario (PCM); los estados, en JSON corto con los nombres en
//! camelCase, igual que `JsonSerializerDefaults.Web` de C#.

use std::fmt;
use std::io::{self, Read};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::net_json;

/// Tipo de mensaje entre Astro y su traductor. Es un byte cualquiera (como el `enum : byte` de C#): un tipo
/// desconocido se lee igual y el que lo recibe decide qué hacer.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct VozFrame(pub u8);

impl VozFrame {
    // Astro → traductor
    /// Voz original: i32 pestaña + PCM 16 kHz mono de 16 bits.
    pub const MIC: Self = Self(1);
    /// La pestaña dejó la reunión o soltó el micrófono: i32 pestaña.
    pub const TAB_CLOSED: Self = Self(2);
    /// Terminar.
    pub const BYE: Self = Self(3);
    /// Lo que se diga en esta pestaña no se aprende (ventana privada): i32 pestaña.
    pub const NO_LEARN: Self = Self(4);
    /// Lo que suena en la reunión (la voz de los demás): i32 pestaña + PCM 16 kHz mono de 16 bits.
    pub const REMOTE: Self = Self(5);

    // Traductor → Astro
    /// JSON [`VozStatus`]: qué está preparando.
    pub const STATUS: Self = Self(16);
    /// JSON [`VozReady`]: listo para traducir.
    pub const READY: Self = Self(17);
    /// Voz traducida: i32 pestaña + i32 Hz + PCM mono de 16 bits.
    pub const PLAY: Self = Self(18);
    /// JSON [`VozPhrase`]: una frase detectada y sus tiempos (sin el texto).
    pub const PHRASE: Self = Self(19);
    /// JSON [`VozError`].
    pub const ERROR: Self = Self(20);
    /// JSON [`VozStats`]: cada pocos segundos mientras llega voz, para ver que todo el camino anda.
    pub const STATS: Self = Self(21);
    /// JSON [`VozInterpreter`]: el intérprete terminó de cargar (o no se pudo).
    pub const INTERPRETER: Self = Self(22);
    /// JSON [`VozNotes`]: se guardaron los apuntes de la reunión.
    pub const NOTES: Self = Self(23);

    /// El nombre del tipo en C#, o `None` si es desconocido.
    pub fn name(self) -> Option<&'static str> {
        Some(match self.0 {
            1 => "Mic",
            2 => "TabClosed",
            3 => "Bye",
            4 => "NoLearn",
            5 => "Remote",
            16 => "Status",
            17 => "Ready",
            18 => "Play",
            19 => "Phrase",
            20 => "Error",
            21 => "Stats",
            22 => "Interpreter",
            23 => "Notes",
            _ => return None,
        })
    }
}

impl fmt::Debug for VozFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some(n) => f.write_str(n),
            None => write!(f, "VozFrame({})", self.0),
        }
    }
}

/// Contadores del traductor desde que arrancó.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VozStats {
    /// Pedazos de voz recibidos de Astro.
    pub mic_frames: i64,
    /// Ventanas de 32 ms pasadas por el detector de voz.
    pub windows: i64,
    /// Ventanas en las que el detector oyó voz.
    pub voiced: i64,
    /// Frases cortadas.
    pub phrases: i32,
    /// Frases terminadas (traducidas, con o sin algo para decir).
    pub done: i32,
    /// Pedazos de audio de los demás recibidos de Astro.
    pub remote_frames: i64,
    /// Frases de los demás ya escritas.
    pub heard: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VozStatus {
    /// "downloading" (con `progress` 0..1) o "loading".
    pub phase: String,
    pub detail: String,
    pub progress: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VozReady {
    pub asr: String,
    pub voice: Option<String>,
    pub threads: i32,
    pub load_ms: i32,
    /// El proceso quedó con prioridad alta y sin ahorro de energía.
    pub high_priority: bool,
    /// Los hilos de audio quedaron anotados en el planificador multimedia de Windows.
    pub mmcss: bool,
    /// Términos del glosario y aprendidos que van de pista al reconocedor.
    pub glossary_terms: i32,
    /// Expresiones del libro de frases del intérprete.
    pub phrasebook: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VozInterpreter {
    /// El intérprete (modelo de lenguaje) quedó cargado; false: se sigue con la traducción directa.
    pub loaded: bool,
    /// Por qué no se cargó, o el nombre del modelo.
    pub detail: String,
    pub load_ms: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VozNotes {
    /// Expresiones de los demás que se anotaron (la cuenta; el texto no viaja).
    pub expressions: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VozPhrase {
    pub tab: i32,
    /// false: la frase no tenía nada para decir (ruido, silencio) y no se mandó voz.
    pub spoken: bool,
    pub reason: String,
    pub audio_ms: i32,
    pub asr_ms: i32,
    /// Lo que tardó en estar lista la voz del primer tramo.
    pub tts_ms: i32,
    /// De tu última palabra a que sale la voz traducida (el primer tramo).
    pub total_ms: i32,
    /// Frases atrasadas que se juntaron en una (1 = ninguna).
    pub merged: i32,
    /// Frases esperando turno cuando salió esta.
    pub pending: i32,
    /// Largo del texto en inglés (el texto no viaja ni se guarda).
    pub chars: i32,
    /// Se empezó a traducir antes de confirmar que la frase había terminado (adelanto).
    pub speculated: bool,
    /// La dijo el intérprete (modelo de lenguaje); false: traducción directa de Whisper.
    pub interpreted: bool,
    /// Lo que tardó el intérprete en tener el primer tramo.
    pub llm_ms: i32,
    /// Expresiones del libro de frases que se usaron de pista.
    pub hints: i32,
    /// Se usó de contexto lo que venían diciendo los demás.
    pub context: bool,
    /// Lo que esperó la frase a que el traductor terminara lo que estaba haciendo.
    pub queue_ms: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VozError {
    pub message: String,
    /// true: el traductor no puede seguir (la reunión lleva la voz original).
    pub fatal: bool,
}

/// Un mensaje JSON del protocolo. `Default` da los nombres y tipos de los campos para leer como C# (sin distinguir
/// mayúsculas y con números escritos como texto).
pub trait VozMessage: Serialize + DeserializeOwned + Default {}

impl VozMessage for VozStats {}
impl VozMessage for VozStatus {}
impl VozMessage for VozReady {}
impl VozMessage for VozInterpreter {}
impl VozMessage for VozNotes {}
impl VozMessage for VozPhrase {}
impl VozMessage for VozError {}

/// Error del protocolo.
#[derive(Debug)]
pub enum VozProtocolError {
    /// El mensaje supera [`MAX_PAYLOAD`] (`ArgumentException` de C#).
    TooLarge,
    /// El otro lado cerró el pipe a mitad de un mensaje (`EndOfStreamException`).
    EndOfStream,
    /// Contenido mal formado (`InvalidDataException`).
    InvalidData(String),
    /// JSON inválido o con un tipo equivocado (`JsonException`).
    Json(serde_json::Error),
    Io(io::Error),
}

impl fmt::Display for VozProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("mensaje demasiado grande"),
            Self::EndOfStream => f.write_str("mensaje cortado"),
            Self::InvalidData(m) => f.write_str(m),
            Self::Json(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for VozProtocolError {}

impl From<io::Error> for VozProtocolError {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::UnexpectedEof { Self::EndOfStream } else { Self::Io(e) }
    }
}

type Result<T, E = VozProtocolError> = std::result::Result<T, E>;

pub const HEADER_SIZE: usize = 5;
/// Tope de un mensaje: una frase de 30 s a 48 kHz ocupa 2,9 MB.
pub const MAX_PAYLOAD: usize = 8 * 1024 * 1024;

/// Un mensaje con este contenido.
pub fn frame(frame_type: VozFrame, payload: &[u8]) -> Result<Vec<u8>> {
    let mut f = new_frame(frame_type, payload.len())?;
    f.extend_from_slice(payload);
    Ok(f)
}

/// Voz original: pestaña + PCM 16 kHz.
pub fn mic(tab: i32, pcm16k: &[u8]) -> Result<Vec<u8>> {
    tab_and_pcm(VozFrame::MIC, tab, pcm16k)
}

pub fn tab_closed(tab: i32) -> Vec<u8> {
    tab_frame(VozFrame::TAB_CLOSED, tab)
}

pub fn no_learn(tab: i32) -> Vec<u8> {
    tab_frame(VozFrame::NO_LEARN, tab)
}

/// Lo que suena en la reunión: pestaña + PCM 16 kHz.
pub fn remote(tab: i32, pcm16k: &[u8]) -> Result<Vec<u8>> {
    tab_and_pcm(VozFrame::REMOTE, tab, pcm16k)
}

/// Voz traducida: pestaña, Hz y PCM.
pub fn play(tab: i32, rate: i32, pcm: &[u8]) -> Result<Vec<u8>> {
    let mut f = new_frame(VozFrame::PLAY, 8 + pcm.len())?;
    f.extend_from_slice(&tab.to_le_bytes());
    f.extend_from_slice(&rate.to_le_bytes());
    f.extend_from_slice(pcm);
    Ok(f)
}

fn tab_and_pcm(frame_type: VozFrame, tab: i32, pcm: &[u8]) -> Result<Vec<u8>> {
    let mut f = new_frame(frame_type, 4 + pcm.len())?;
    f.extend_from_slice(&tab.to_le_bytes());
    f.extend_from_slice(pcm);
    Ok(f)
}

fn tab_frame(frame_type: VozFrame, tab: i32) -> Vec<u8> {
    let mut f = Vec::with_capacity(HEADER_SIZE + 4);
    f.push(frame_type.0);
    f.extend_from_slice(&4i32.to_le_bytes());
    f.extend_from_slice(&tab.to_le_bytes());
    f
}

fn new_frame(frame_type: VozFrame, payload_length: usize) -> Result<Vec<u8>> {
    if payload_length > MAX_PAYLOAD {
        return Err(VozProtocolError::TooLarge);
    }
    let mut f = Vec::with_capacity(HEADER_SIZE + payload_length);
    f.push(frame_type.0);
    f.extend_from_slice(&(payload_length as i32).to_le_bytes());
    Ok(f)
}

/// Un mensaje JSON, con los mismos bytes que escribe C# (camelCase, compacto, escapes por defecto de .NET).
pub fn message<T: Serialize>(frame_type: VozFrame, value: &T) -> Result<Vec<u8>> {
    let value = serde_json::to_value(value).map_err(VozProtocolError::Json)?;
    frame(frame_type, net_json::to_string(&value, false, net_json::Escaping::Default).as_bytes())
}

/// Lee un mensaje JSON como C#: nombres sin distinguir mayúsculas, números escritos como texto, campos que faltan con
/// su valor por omisión y campos desconocidos ignorados.
pub fn parse<T: VozMessage>(payload: &[u8]) -> Result<T> {
    let payload = payload.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(payload);
    let mut value: Value = serde_json::from_slice(payload).map_err(VozProtocolError::Json)?;
    match &mut value {
        Value::Null => return Err(VozProtocolError::InvalidData("mensaje vacío".to_owned())),
        Value::Object(obj) => {
            let template = serde_json::to_value(T::default()).map_err(VozProtocolError::Json)?;
            if let Value::Object(fields) = template {
                let mut fixed = serde_json::Map::with_capacity(obj.len());
                for (key, v) in std::mem::take(obj) {
                    match fields.iter().find(|(f, _)| f.eq_ignore_ascii_case(&key)) {
                        Some((name, default)) => {
                            fixed.insert(name.clone(), number_from_string(v, default));
                        }
                        None => {
                            fixed.insert(key, v);
                        }
                    }
                }
                *obj = fixed;
            }
        }
        _ => {}
    }
    serde_json::from_value(value).map_err(VozProtocolError::Json)
}

/// `JsonNumberHandling.AllowReadingFromString`: `"12"` vale para un campo numérico.
fn number_from_string(v: Value, default: &Value) -> Value {
    let (Value::String(s), Value::Number(d)) = (&v, default) else { return v };
    let n = if d.is_f64() {
        s.parse::<f64>().ok().and_then(serde_json::Number::from_f64)
    } else {
        s.parse::<i64>().ok().map(serde_json::Number::from)
    };
    n.map_or(v, Value::Number)
}

/// La pestaña al principio del contenido.
pub fn tab_of(payload: &[u8]) -> Result<i32> {
    match payload {
        [a, b, c, d, ..] => Ok(i32::from_le_bytes([*a, *b, *c, *d])),
        _ => Err(VozProtocolError::InvalidData("falta la pestaña".to_owned())),
    }
}

/// Contenido de [`VozFrame::MIC`] o [`VozFrame::REMOTE`]: pestaña y PCM (largo par).
pub fn parse_mic(payload: &[u8]) -> Result<(i32, &[u8])> {
    let tab = tab_of(payload)?;
    Ok((tab, &payload[4..4 + ((payload.len() - 4) & !1)]))
}

/// Contenido de [`VozFrame::PLAY`]: pestaña, Hz y PCM (largo par).
pub fn parse_play(payload: &[u8]) -> Result<(i32, i32, &[u8])> {
    if payload.len() < 8 {
        return Err(VozProtocolError::InvalidData("mensaje de voz incompleto".to_owned()));
    }
    let rate = tab_of(&payload[4..])?;
    if !(8000..=96000).contains(&rate) {
        return Err(VozProtocolError::InvalidData("frecuencia inválida".to_owned()));
    }
    Ok((tab_of(payload)?, rate, &payload[8..8 + ((payload.len() - 8) & !1)]))
}

/// Lee un mensaje entero. `None` si el otro lado cerró el pipe entre dos mensajes.
pub fn read<R: Read + ?Sized>(stream: &mut R) -> Result<Option<(VozFrame, Vec<u8>)>> {
    let mut header = [0u8; HEADER_SIZE];
    let mut got = 0;
    while got < HEADER_SIZE {
        match stream.read(&mut header[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    if got == 0 {
        return Ok(None);
    }
    if got < HEADER_SIZE {
        return Err(VozProtocolError::EndOfStream);
    }
    let length = i32::from_le_bytes([header[1], header[2], header[3], header[4]]);
    if length < 0 || length as usize > MAX_PAYLOAD {
        return Err(VozProtocolError::InvalidData(format!("largo de mensaje inválido: {length}")));
    }
    let mut payload = vec![0u8; length as usize];
    stream.read_exact(&mut payload)?;
    Ok(Some((VozFrame(header[0]), payload)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn read_one(bytes: &[u8]) -> Result<Option<(VozFrame, Vec<u8>)>> {
        read(&mut Cursor::new(bytes))
    }

    #[test]
    fn mic_frame_round_trips_through_a_stream() {
        let pcm = [1u8, 2, 3, 4, 5, 6];
        let mut stream = Cursor::new(mic(42, &pcm).unwrap());
        let (frame_type, payload) = read(&mut stream).unwrap().unwrap();
        assert_eq!(frame_type, VozFrame::MIC);
        let (tab, audio) = parse_mic(&payload).unwrap();
        assert_eq!(tab, 42);
        assert_eq!(audio, pcm);
        assert!(read(&mut stream).unwrap().is_none()); // fin limpio entre dos mensajes
    }

    #[test]
    fn play_frame_round_trips_and_keeps_the_rate() {
        let pcm = [10u8, 20, 30, 40];
        let (frame_type, payload) = read_one(&play(7, 24000, &pcm).unwrap()).unwrap().unwrap();
        assert_eq!(frame_type, VozFrame::PLAY);
        let (tab, rate, audio) = parse_play(&payload).unwrap();
        assert_eq!((tab, rate), (7, 24000));
        assert_eq!(audio, pcm);
    }

    #[test]
    fn several_frames_are_read_in_order() {
        let mut bytes = Vec::new();
        let status = VozStatus { phase: "downloading".into(), detail: "reconocimiento de voz".into(), progress: 0.5 };
        bytes.extend(message(VozFrame::STATUS, &status).unwrap());
        bytes.extend(tab_closed(3));
        bytes.extend(frame(VozFrame::BYE, &[]).unwrap());
        let mut stream = Cursor::new(bytes);

        let (t, p) = read(&mut stream).unwrap().unwrap();
        assert_eq!(t, VozFrame::STATUS);
        let s: VozStatus = parse(&p).unwrap();
        assert_eq!((s.phase.as_str(), s.detail.as_str(), s.progress), ("downloading", "reconocimiento de voz", 0.5));
        let (t, p) = read(&mut stream).unwrap().unwrap();
        assert_eq!((t, tab_of(&p).unwrap()), (VozFrame::TAB_CLOSED, 3));
        assert_eq!(read(&mut stream).unwrap().unwrap().0, VozFrame::BYE);
        assert!(read(&mut stream).unwrap().is_none());
    }

    #[test]
    fn odd_pcm_length_drops_the_last_byte() {
        let (_, payload) = read_one(&mic(1, &[1, 2, 3]).unwrap()).unwrap().unwrap();
        assert_eq!(parse_mic(&payload).unwrap().1.len(), 2);
    }

    #[test]
    fn a_cut_frame_is_an_error_not_a_clean_end() {
        let f = mic(1, &[0u8; 100]).unwrap();
        assert!(matches!(read_one(&f[..3]), Err(VozProtocolError::EndOfStream)));
        assert!(matches!(read_one(&f[..50]), Err(VozProtocolError::EndOfStream)));
    }

    #[test]
    fn a_frame_with_an_absurd_length_is_rejected() {
        for length in [-1i32, MAX_PAYLOAD as i32 + 1] {
            let mut header = [0u8; HEADER_SIZE];
            header[0] = VozFrame::PLAY.0;
            header[1..].copy_from_slice(&length.to_le_bytes());
            assert!(matches!(read_one(&header), Err(VozProtocolError::InvalidData(_))), "{length}");
        }
    }

    #[test]
    fn play_with_an_invalid_rate_or_too_short_is_rejected() {
        let (_, bad) = read_one(&play(1, 100, &[0u8; 4]).unwrap()).unwrap().unwrap();
        assert!(matches!(parse_play(&bad), Err(VozProtocolError::InvalidData(_))));
        assert!(matches!(parse_play(&[0u8; 6]), Err(VozProtocolError::InvalidData(_))));
        assert!(matches!(tab_of(&[0u8; 2]), Err(VozProtocolError::InvalidData(_))));
    }

    #[test]
    fn frames_have_the_csharp_layout() {
        assert_eq!(tab_closed(3), [2, 4, 0, 0, 0, 3, 0, 0, 0]);
        assert_eq!(no_learn(-1), [4, 4, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
        assert_eq!(frame(VozFrame::BYE, &[]).unwrap(), [3, 0, 0, 0, 0]);
        assert_eq!(remote(1, &[9, 8]).unwrap(), [5, 6, 0, 0, 0, 1, 0, 0, 0, 9, 8]);
        assert_eq!(play(2, 24000, &[7, 7]).unwrap(), [18, 10, 0, 0, 0, 2, 0, 0, 0, 0xC0, 0x5D, 0, 0, 7, 7]);
        assert!(matches!(frame(VozFrame::BYE, &vec![0u8; MAX_PAYLOAD + 1]), Err(VozProtocolError::TooLarge)));
        assert!(matches!(mic(1, &vec![0u8; MAX_PAYLOAD - 3]), Err(VozProtocolError::TooLarge)));
        assert_eq!(format!("{:?} {:?}", VozFrame::NOTES, VozFrame(99)), "Notes VozFrame(99)");
    }

    /// El JSON tal como lo escribe C# (`JsonSerializerDefaults.Web`) → leer → escribir → los mismos bytes.
    fn round_trip<T: VozMessage + PartialEq + fmt::Debug>(csharp: &str, expected: T) {
        let (t, payload) = read_one(&frame(VozFrame::STATUS, csharp.as_bytes()).unwrap()).unwrap().unwrap();
        assert_eq!(t, VozFrame::STATUS);
        let parsed: T = parse(&payload).unwrap();
        assert_eq!(parsed, expected);
        let again = message(VozFrame::STATUS, &parsed).unwrap();
        assert_eq!(&again[HEADER_SIZE..], csharp.as_bytes());
    }

    #[test]
    fn json_messages_round_trip_byte_for_byte() {
        round_trip(
            r#"{"phase":"downloading","detail":"reconocimiento de voz \u00F3 \u0022x\u0022","progress":0.5}"#,
            VozStatus { phase: "downloading".into(), detail: "reconocimiento de voz ó \"x\"".into(), progress: 0.5 },
        );
        round_trip(
            r#"{"phase":"loading","detail":"","progress":0}"#,
            VozStatus { phase: "loading".into(), detail: String::new(), progress: 0.0 },
        );
        round_trip(
            r#"{"asr":"whisper","voice":null,"threads":4,"loadMs":1200,"highPriority":true,"mmcss":false,"glossaryTerms":3,"phrasebook":0}"#,
            VozReady { asr: "whisper".into(), threads: 4, load_ms: 1200, high_priority: true, glossary_terms: 3, ..Default::default() },
        );
        round_trip(
            r#"{"tab":7,"spoken":true,"reason":"ok","audioMs":1500,"asrMs":300,"ttsMs":200,"totalMs":900,"merged":1,"pending":0,"chars":42,"speculated":false,"interpreted":true,"llmMs":250,"hints":2,"context":true,"queueMs":10}"#,
            VozPhrase {
                tab: 7,
                spoken: true,
                reason: "ok".into(),
                audio_ms: 1500,
                asr_ms: 300,
                tts_ms: 200,
                total_ms: 900,
                merged: 1,
                chars: 42,
                interpreted: true,
                llm_ms: 250,
                hints: 2,
                context: true,
                queue_ms: 10,
                ..Default::default()
            },
        );
        round_trip(r#"{"message":"sin modelo","fatal":true}"#, VozError { message: "sin modelo".into(), fatal: true });
        round_trip(
            r#"{"micFrames":10,"windows":20,"voiced":5,"phrases":2,"done":1,"remoteFrames":3,"heard":1}"#,
            VozStats { mic_frames: 10, windows: 20, voiced: 5, phrases: 2, done: 1, remote_frames: 3, heard: 1 },
        );
        round_trip(r#"{"loaded":false,"detail":"falta","loadMs":0}"#, VozInterpreter { loaded: false, detail: "falta".into(), load_ms: 0 });
        round_trip(r#"{"expressions":4}"#, VozNotes { expressions: 4 });
    }

    #[test]
    fn parse_is_lenient_like_web_defaults() {
        let s: VozStatus = parse(br#"{"Phase":"loading","DETAIL":"x","progress":"0.25","otro":1}"#).unwrap();
        assert_eq!(s, VozStatus { phase: "loading".into(), detail: "x".into(), progress: 0.25 });
        let n: VozNotes = parse(br#"{"expressions":"3"}"#).unwrap();
        assert_eq!(n.expressions, 3);
        let e: VozError = parse(b"{}").unwrap(); // lo que falta queda con su valor por omisión
        assert_eq!(e, VozError::default());
        assert!(matches!(parse::<VozNotes>(b"null"), Err(VozProtocolError::InvalidData(_))));
        assert!(matches!(parse::<VozNotes>(br#"{"expressions":1.5}"#), Err(VozProtocolError::Json(_))));
        assert!(matches!(parse::<VozNotes>(b"{roto"), Err(VozProtocolError::Json(_))));
    }
}
