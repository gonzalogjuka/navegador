//! Qué voz escuchan los demás en una reunión con modo reunión, y la mezcla que arma el micrófono virtual.

use std::str::FromStr;

/// Qué voz escuchan los demás en una reunión con modo reunión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MeetingVoice {
    /// Traducida si hay un traductor conectado; si no, la original.
    #[default]
    Auto,
    Original,
    Translated,
    /// La traducida con la original bajita de fondo, como un doblaje.
    Both,
}

impl FromStr for MeetingVoice {
    type Err = ();

    /// Como `Enum.Parse<MeetingVoice>(s, ignoreCase: true)`: el nombre sin distinguir mayúsculas o el número.
    fn from_str(s: &str) -> Result<Self, ()> {
        let s = s.trim();
        let all = [Self::Auto, Self::Original, Self::Translated, Self::Both];
        if let Ok(n) = s.parse::<usize>() {
            return all.get(n).copied().ok_or(());
        }
        all.into_iter().find(|v| format!("{v:?}").eq_ignore_ascii_case(s)).ok_or(())
    }
}

/// Mezcla que arma el micrófono virtual: ganancia de la voz original, de la traducida y si la voz original se manda al
/// traductor. Regla: la reunión nunca queda muda. Sin traductor conectado va la voz original, aunque se haya pedido la
/// traducida (`translator_missing` avisa en la interfaz).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeetingMix {
    pub original: f64,
    pub translated: f64,
    pub capture: bool,
    pub translator_missing: bool,
}

impl MeetingMix {
    pub const BACKGROUND_ORIGINAL: f64 = 0.35;

    pub const fn new(original: f64, translated: f64, capture: bool, translator_missing: bool) -> Self {
        Self { original, translated, capture, translator_missing }
    }

    /// La mezcla para la voz elegida (`MeetingMix.For` de C#).
    pub fn for_voice(voice: MeetingVoice, translator_connected: bool) -> Self {
        match (voice, translator_connected) {
            (MeetingVoice::Original, _) => Self::new(1.0, 0.0, false, false),
            (MeetingVoice::Auto, false) => Self::new(1.0, 0.0, false, false),
            (_, false) => Self::new(1.0, 0.0, false, true),
            (MeetingVoice::Both, true) => Self::new(Self::BACKGROUND_ORIGINAL, 1.0, true, false),
            _ => Self::new(0.0, 1.0, true, false), // Auto o Translated con traductor
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [MeetingVoice; 4] = [MeetingVoice::Auto, MeetingVoice::Original, MeetingVoice::Translated, MeetingVoice::Both];

    #[test]
    fn without_translator_the_meeting_hears_the_original_voice() {
        for voice in ALL {
            let mix = MeetingMix::for_voice(voice, false);
            assert_eq!(mix.original, 1.0);
            assert_eq!(mix.translated, 0.0);
            assert!(!mix.capture); // nadie escucha: no se manda el micrófono
        }
    }

    #[test]
    fn missing_translator_is_flagged_only_when_the_translation_was_asked_for() {
        assert!(!MeetingMix::for_voice(MeetingVoice::Auto, false).translator_missing);
        assert!(!MeetingMix::for_voice(MeetingVoice::Original, false).translator_missing);
        assert!(MeetingMix::for_voice(MeetingVoice::Translated, false).translator_missing);
        assert!(MeetingMix::for_voice(MeetingVoice::Both, false).translator_missing);
    }

    #[test]
    fn with_translator_auto_sends_only_the_translation() {
        assert_eq!(MeetingMix::new(0.0, 1.0, true, false), MeetingMix::for_voice(MeetingVoice::Auto, true));
        assert_eq!(MeetingMix::new(0.0, 1.0, true, false), MeetingMix::for_voice(MeetingVoice::Translated, true));
    }

    #[test]
    fn both_keeps_the_original_low_under_the_translation() {
        let mix = MeetingMix::for_voice(MeetingVoice::Both, true);
        assert!(mix.original > 0.0 && mix.original < 1.0);
        assert_eq!(mix.translated, 1.0);
        assert!(mix.capture);
    }

    #[test]
    fn original_never_sends_the_microphone_to_the_translator() {
        assert_eq!(MeetingMix::new(1.0, 0.0, false, false), MeetingMix::for_voice(MeetingVoice::Original, true));
    }

    #[test]
    fn parses_like_enum_parse_ignore_case() {
        assert_eq!("both".parse(), Ok(MeetingVoice::Both));
        assert_eq!("TRANSLATED".parse(), Ok(MeetingVoice::Translated));
        assert_eq!("1".parse(), Ok(MeetingVoice::Original));
        assert_eq!("otra".parse::<MeetingVoice>(), Err(()));
    }
}
