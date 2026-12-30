mod bridge;
mod browser;
mod gemini;
mod local;
mod offline;
mod online;

pub use bridge::{BridgeEvent, BridgeServer};
pub use browser::find_browser;
pub use gemini::DEFAULT_GEMINI_MODEL;
pub use local::{last_use, list_asr_models, load, preload, transcribe_local, Load, DEFAULT_ASR_MODEL};
pub use offline::OfflineRecognizer;
pub use online::transcribe_online;

use crate::services;

/// How a service gets the speech.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    Bridge,
    Offline,
    /// Unsloth Studio, which can also load a model ahead of time.
    Local,
    /// Any other server, wherever it is.
    Online,
}

pub fn speech_language_tag(code: &str) -> String {
    if code.eq_ignore_ascii_case("hi-Latn") {
        "en-IN".to_string()
    } else {
        code.to_string()
    }
}

/// Never swaps one service for another: that could send speech elsewhere.
pub fn engine_kind(service: &str) -> EngineKind {
    match service {
        services::BROWSER => EngineKind::Bridge,
        services::WINDOWS => EngineKind::Offline,
        services::UNSLOTH => EngineKind::Local,
        _ => EngineKind::Online,
    }
}

/// The service as the status line shows it.
pub fn engine_note(service: &str) -> String {
    match engine_kind(service) {
        EngineKind::Bridge => String::new(),
        EngineKind::Local => ", local".into(),
        EngineKind::Offline | EngineKind::Online => format!(", {}", services::name(service)),
    }
}

pub fn listening_status(language: &str, service: &str, mode_label: &str) -> String {
    let engine = engine_note(service);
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
    fn status_mentions_the_gesture_and_the_service() {
        assert_eq!(listening_status("en-US", services::BROWSER, "hold"), "Listening (en-US) — release to insert");
        let hands = listening_status("hi-Latn", services::GOOGLE, "hands-free");
        assert!(hands.contains("hands-free") && hands.contains("Gemini"));
        assert!(listening_status("en-US", services::UNSLOTH, "hold").contains("local"));
        assert!(listening_status("en-US", services::WINDOWS, "toggle").contains("Windows speech"));
    }
}
