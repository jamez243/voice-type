mod bridge;
mod browser;
mod gemini;
mod local;
mod offline;

use crate::config::VoiceMode;

pub use bridge::{BridgeEvent, BridgeServer};
pub use browser::find_browser;
pub use gemini::transcribe_gemini;
pub use local::{last_use, list_asr_models, load, preload, transcribe_local, Load, DEFAULT_ASR_MODEL};
pub use offline::OfflineRecognizer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    Bridge,
    Gemini,
    Offline,
    Local,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineChoice {
    pub kind: EngineKind,
    pub note: Option<String>,
}

pub fn speech_language_tag(code: &str) -> String {
    if code.eq_ignore_ascii_case("hi-Latn") {
        "en-IN".to_string()
    } else {
        code.to_string()
    }
}

pub fn select_engine(mode: VoiceMode, has_key: bool, browser_available: bool) -> EngineChoice {
    match mode {
        VoiceMode::GeminiAudio if has_key => EngineChoice {
            kind: EngineKind::Gemini,
            note: None,
        },
        VoiceMode::GeminiAudio => {
            let note = Some(
                "Gemini key missing, so Voice Type is using the multilingual speech engine."
                    .to_string(),
            );
            if browser_available {
                EngineChoice {
                    kind: EngineKind::Bridge,
                    note,
                }
            } else {
                EngineChoice {
                    kind: EngineKind::Offline,
                    note: Some(
                        "Gemini key missing and no browser was found, so Voice Type is using Windows speech, which is an online Microsoft service."
                            .to_string(),
                    ),
                }
            }
        }
        VoiceMode::Offline => EngineChoice {
            kind: EngineKind::Offline,
            note: None,
        },
        VoiceMode::LocalUnsloth => EngineChoice {
            kind: EngineKind::Local,
            note: None,
        },
        VoiceMode::Multilingual if browser_available => EngineChoice {
            kind: EngineKind::Bridge,
            note: None,
        },
        VoiceMode::Multilingual => EngineChoice {
            kind: EngineKind::Offline,
            note: Some(
                "Chrome or Edge was not found, so Voice Type is using Windows speech, which is an online Microsoft service."
                    .to_string(),
            ),
        },
    }
}

pub fn listening_status(language: &str, kind: EngineKind, mode_label: &str) -> String {
    let engine = match kind {
        EngineKind::Bridge => "",
        EngineKind::Gemini => ", Gemini",
        EngineKind::Offline => ", Windows speech",
        EngineKind::Local => ", local",
    };
    match mode_label {
        "hands-free" => format!("Listening hands-free ({language}{engine}) — tap again to stop"),
        "toggle" => format!("Listening ({language}{engine}) — tap again to stop"),
        _ => format!("Listening ({language}{engine}) — release to insert"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hinglish_uses_indian_english_for_the_speech_engine() {
        assert_eq!(speech_language_tag("hi-Latn"), "en-IN");
        assert_eq!(speech_language_tag("HI-LATN"), "en-IN");
        assert_eq!(speech_language_tag("ja-JP"), "ja-JP");
    }

    #[test]
    fn engine_selection_matches_the_reference_pipeline() {
        assert_eq!(
            select_engine(VoiceMode::GeminiAudio, true, true).kind,
            EngineKind::Gemini
        );
        assert_eq!(
            select_engine(VoiceMode::GeminiAudio, false, true).kind,
            EngineKind::Bridge
        );
        assert_eq!(
            select_engine(VoiceMode::GeminiAudio, false, false).kind,
            EngineKind::Offline
        );
        assert_eq!(
            select_engine(VoiceMode::Multilingual, false, true).kind,
            EngineKind::Bridge
        );
        assert_eq!(
            select_engine(VoiceMode::Multilingual, true, false).kind,
            EngineKind::Offline
        );
        assert_eq!(
            select_engine(VoiceMode::Offline, true, true).kind,
            EngineKind::Offline
        );
        assert_eq!(
            select_engine(VoiceMode::LocalUnsloth, false, false).kind,
            EngineKind::Local
        );
    }

    #[test]
    fn status_mentions_the_gesture() {
        let hold = listening_status("en-US", EngineKind::Bridge, "hold");
        assert!(hold.contains("release"));
        let hands = listening_status("hi-Latn", EngineKind::Gemini, "hands-free");
        assert!(hands.contains("hands-free"));
        assert!(hands.contains("Gemini"));
        let local = listening_status("en-US", EngineKind::Local, "hold");
        assert!(local.contains("local"));
    }
}
