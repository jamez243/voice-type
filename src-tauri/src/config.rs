use crate::hotkey::{Binding, Timing};
use crate::languages::is_well_formed_tag;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoiceMode {
    #[default]
    Multilingual,
    Offline,
    GeminiAudio,
    LocalUnsloth,
}

impl VoiceMode {
    pub fn parse(value: &str) -> Self {
        if value.eq_ignore_ascii_case("offline") {
            Self::Offline
        } else if value.eq_ignore_ascii_case("geminiaudio") || value.eq_ignore_ascii_case("gemini") {
            Self::GeminiAudio
        } else if value.eq_ignore_ascii_case("localunsloth")
            || value.eq_ignore_ascii_case("local")
            || value.eq_ignore_ascii_case("unsloth")
        {
            Self::LocalUnsloth
        } else {
            Self::Multilingual
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Multilingual => "Multilingual",
            Self::Offline => "Offline",
            Self::GeminiAudio => "GeminiAudio",
            Self::LocalUnsloth => "LocalUnsloth",
        }
    }
}

fn serialize_mode<S>(mode: &VoiceMode, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.serialize_str(mode.as_str())
}

fn deserialize_mode<'de, D>(deserializer: D) -> Result<VoiceMode, D::Error>
where
    D: Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    Ok(VoiceMode::parse(&value))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusIndicator {
    #[default]
    SmoothPill,
    Off,
}

impl StatusIndicator {
    pub fn parse(value: &str) -> Self {
        if value.eq_ignore_ascii_case("off") {
            Self::Off
        } else {
            Self::SmoothPill
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SmoothPill => "smoothPill",
            Self::Off => "off",
        }
    }

    pub fn toasts_enabled(self) -> bool {
        matches!(self, Self::SmoothPill)
    }
}

fn serialize_status<S>(value: &StatusIndicator, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.serialize_str(value.as_str())
}

fn deserialize_status<'de, D>(deserializer: D) -> Result<StatusIndicator, D::Error>
where
    D: Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    Ok(StatusIndicator::parse(&value))
}

fn default_mode() -> VoiceMode {
    VoiceMode::Multilingual
}
fn default_language() -> String {
    "en-US".to_string()
}
fn default_true() -> bool {
    true
}
/// For a settings file from an older version that names no shortcut. New
/// installs get Ctrl+Shift+Space from `AppConfig::default`.
fn default_global() -> Binding {
    Binding::f17()
}
fn default_single() -> Option<Binding> {
    Some(Binding::ctrl_alt_v())
}
fn default_hold() -> u64 {
    300
}
fn default_double() -> u64 {
    400
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(
        serialize_with = "serialize_mode",
        deserialize_with = "deserialize_mode",
        default = "default_mode"
    )]
    pub voice_mode: VoiceMode,
    #[serde(default = "default_language")]
    pub voice_language: String,
    #[serde(default = "default_true")]
    pub auto_insert_into_app: bool,
    #[serde(default = "default_true")]
    pub rambler_cleanup_enabled: bool,
    /// Cleanup with "S1-mini" by "Superwhisper". Smart formatting rests while on.
    #[serde(default)]
    pub s1_mini_enabled: bool,
    #[serde(default)]
    pub optional_gemini_key: String,
    #[serde(default = "default_global")]
    pub global_hotkey: Binding,
    #[serde(default = "default_single")]
    pub single_tap_hotkey: Option<Binding>,
    #[serde(default = "default_true")]
    pub lower_other_app_audio: bool,
    #[serde(default = "default_hold")]
    pub hold_threshold_ms: u64,
    #[serde(default = "default_double")]
    pub double_tap_window_ms: u64,
    /// Empty means the system default input device.
    #[serde(default)]
    pub microphone_device: String,
    #[serde(default)]
    pub smart_formatting_enabled: bool,
    #[serde(default = "default_llm_endpoint")]
    pub smart_format_endpoint: String,
    #[serde(default = "default_llm_model")]
    pub smart_format_model: String,
    #[serde(default)]
    pub smart_format_api_key: String,
    #[serde(default = "default_format_timeout")]
    pub smart_format_timeout_secs: u64,
    #[serde(default = "default_asr_model")]
    pub local_asr_model: String,
    /// Asks Unsloth Studio every few minutes to keep the speech model loaded.
    #[serde(default)]
    pub keep_speech_model_loaded: bool,
    #[serde(default)]
    pub start_with_windows: bool,
    /// False until the first start has opened Settings. A file from an older
    /// version says nothing, and its owner has seen Settings.
    #[serde(default = "default_true")]
    pub settings_shown: bool,
    #[serde(
        serialize_with = "serialize_status",
        deserialize_with = "deserialize_status",
        default
    )]
    pub status_indicator: StatusIndicator,
}

fn default_llm_endpoint() -> String {
    crate::format::DEFAULT_ENDPOINT.to_string()
}
fn default_llm_model() -> String {
    crate::format::DEFAULT_MODEL.to_string()
}
fn default_format_timeout() -> u64 {
    crate::format::DEFAULT_TIMEOUT_SECS
}
fn default_asr_model() -> String {
    crate::speech::DEFAULT_ASR_MODEL.to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            voice_mode: default_mode(),
            voice_language: default_language(),
            auto_insert_into_app: default_true(),
            rambler_cleanup_enabled: default_true(),
            s1_mini_enabled: false,
            optional_gemini_key: String::new(),
            global_hotkey: Binding::ctrl_shift_space(),
            single_tap_hotkey: default_single(),
            lower_other_app_audio: default_true(),
            hold_threshold_ms: default_hold(),
            double_tap_window_ms: default_double(),
            microphone_device: String::new(),
            smart_formatting_enabled: false,
            smart_format_endpoint: default_llm_endpoint(),
            smart_format_model: default_llm_model(),
            smart_format_api_key: String::new(),
            smart_format_timeout_secs: default_format_timeout(),
            local_asr_model: default_asr_model(),
            keep_speech_model_loaded: false,
            settings_shown: false,
            start_with_windows: false,
            status_indicator: StatusIndicator::SmoothPill,
        }
    }
}

impl AppConfig {
    pub fn timing(&self) -> Timing {
        Timing {
            hold_threshold_ms: self.hold_threshold_ms,
            double_tap_window_ms: self.double_tap_window_ms,
        }
    }

    /// S1-mini lays out lists itself, so the two never run on the same text.
    pub fn smart_formatting_active(&self) -> bool {
        self.smart_formatting_enabled && !self.s1_mini_enabled
    }

    pub fn has_gemini_key(&self) -> bool {
        !self.optional_gemini_key.trim().is_empty()
    }
}

pub fn normalize(mut config: AppConfig) -> Result<AppConfig, String> {
    config.optional_gemini_key = config.optional_gemini_key.trim().to_string();
    config.microphone_device = config.microphone_device.trim().to_string();
    config.smart_format_endpoint = config.smart_format_endpoint.trim().trim_end_matches('/').to_string();
    if config.smart_format_endpoint.is_empty() {
        config.smart_format_endpoint = default_llm_endpoint();
    }
    config.smart_format_model = config.smart_format_model.trim().to_string();
    if config.smart_format_model.is_empty() {
        config.smart_format_model = default_llm_model();
    }
    config.smart_format_api_key = config.smart_format_api_key.trim().to_string();
    config.smart_format_timeout_secs = config.smart_format_timeout_secs.clamp(5, 120);
    config.local_asr_model = config.local_asr_model.trim().to_string();
    if config.local_asr_model.is_empty() {
        config.local_asr_model = default_asr_model();
    }
    config.voice_language = config.voice_language.trim().to_string();
    if config.voice_language.is_empty() {
        config.voice_language = default_language();
    }
    if !is_well_formed_tag(&config.voice_language) {
        return Err("Language code must look like en-US or hi-Latn.".into());
    }
    config.hold_threshold_ms = config.hold_threshold_ms.clamp(120, 1500);
    config.double_tap_window_ms = config.double_tap_window_ms.clamp(150, 800);
    if !crate::hotkey::binding_is_usable(&config.global_hotkey) {
        return Err("Choose a key for global dictation.".into());
    }
    if let Some(single) = &config.single_tap_hotkey {
        if !crate::hotkey::binding_is_usable(single) {
            return Err("Single-tap shortcut key is not valid.".into());
        }
        if single == &config.global_hotkey {
            return Err("Single-tap shortcut must be different from global dictation.".into());
        }
    }
    Ok(config)
}

pub fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("VoiceTyper")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn load() -> AppConfig {
    load_from(&config_path())
}

pub fn load_from(path: &Path) -> AppConfig {
    let Ok(text) = fs::read_to_string(path) else {
        return AppConfig::default();
    };
    match serde_json::from_str::<AppConfig>(&text) {
        Ok(config) => normalize(with_keys(config, crate::secret::open)).unwrap_or_else(|_| AppConfig::default()),
        Err(_) => AppConfig::default(),
    }
}

/// The API keys are encrypted only in the file. The app works with plain ones.
fn with_keys(mut config: AppConfig, change: fn(&str) -> String) -> AppConfig {
    config.optional_gemini_key = change(&config.optional_gemini_key);
    config.smart_format_api_key = change(&config.smart_format_api_key);
    config
}

/// Encrypts keys that an older version saved as plain text. The old file is
/// replaced only after the new one has been read back with the same settings.
pub fn protect_saved_keys(path: &Path, config: &AppConfig) -> Result<bool, String> {
    if !has_plain_key(path) {
        return Ok(false);
    }
    let checked = path.with_extension("check.json");
    save_to(&checked, config)?;
    if has_plain_key(&checked) || load_from(&checked) != *config {
        let _ = fs::remove_file(&checked);
        return Err("Encrypted API keys did not read back correctly, so the settings file was left as it was".into());
    }
    fs::rename(&checked, path).map_err(|err| format!("Could not save settings: {err}"))?;
    Ok(true)
}

fn has_plain_key(path: &Path) -> bool {
    let saved = fs::read_to_string(path).ok().and_then(|text| serde_json::from_str::<AppConfig>(&text).ok());
    saved.is_some_and(|saved| {
        [saved.optional_gemini_key, saved.smart_format_api_key].iter().any(|key| crate::secret::is_plain(key))
    })
}
pub fn save(config: &AppConfig) -> Result<(), String> {
    save_to(&config_path(), config)
}

pub fn save_to(path: &Path, config: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("Could not create the config folder: {err}"))?;
    }
    let stored = with_keys(config.clone(), crate::secret::seal);
    let json = serde_json::to_vec_pretty(&stored).map_err(|err| format!("Could not write settings: {err}"))?;
    let temp = path.with_extension("json.tmp");
    {
        let mut file = open_private(&temp)?;
        file.write_all(&json).map_err(|err| format!("Could not write settings: {err}"))?;
    }
    fs::rename(&temp, path).map_err(|err| format!("Could not save settings: {err}"))?;
    Ok(())
}

fn open_private(path: &Path) -> Result<fs::File, String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(|err| format!("Could not write settings: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_roundtrip_and_partial_json() {
        let config = AppConfig::default();
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains("\"voiceMode\":\"Multilingual\""));
        assert!(json.contains("\"voiceLanguage\":\"en-US\""));
        assert!(json.contains("\"globalHotkey\""));
        assert!(!json.contains("AIza"));
        let restored: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, config);

        let partial: AppConfig = serde_json::from_str(r#"{"voiceLanguage":"hi-Latn"}"#).unwrap();
        assert_eq!(partial.voice_language, "hi-Latn");
        assert_eq!(partial.global_hotkey, Binding::f17());
        assert_eq!(partial.single_tap_hotkey, Some(Binding::ctrl_alt_v()));
        assert!(partial.lower_other_app_audio);
        assert_eq!(partial.voice_mode, VoiceMode::Multilingual);
        assert_eq!(partial.microphone_device, "");
        assert!(!partial.smart_formatting_enabled);
        assert_eq!(partial.smart_format_endpoint, "http://127.0.0.1:8888/v1");
        assert_eq!(partial.smart_format_model, "local");
        assert_eq!(partial.smart_format_api_key, "");
        assert_eq!(partial.smart_format_timeout_secs, 20);
        assert_eq!(partial.local_asr_model, "qwen3-asr-0.6b");
        assert!(!partial.start_with_windows);
        assert_eq!(partial.status_indicator, StatusIndicator::SmoothPill);
    }

    #[test]
    fn saved_choices_round_trip_including_local_engine_fields() {
        let parsed: AppConfig = serde_json::from_str(
            r#"{
                "voiceMode":"LocalUnsloth",
                "smartFormattingEnabled":true,
                "smartFormatApiKey":"local-key",
                "microphoneDevice":"Desk Microphone (USB Audio Device)",
                "localAsrModel":"qwen3-asr-0.6b",
                "smartFormatTimeoutSecs":20,
                "globalHotkey":{"vk":128,"ctrl":false,"alt":false,"shift":false,"win":false}
            }"#,
        )
        .unwrap();
        let normalized = normalize(parsed).unwrap();
        assert_eq!(normalized.voice_mode, VoiceMode::LocalUnsloth);
        assert!(normalized.smart_formatting_enabled);
        assert_eq!(normalized.smart_format_api_key, "local-key");
        assert_eq!(
            normalized.microphone_device,
            "Desk Microphone (USB Audio Device)"
        );
        assert_eq!(normalized.local_asr_model, "qwen3-asr-0.6b");
        assert_eq!(normalized.smart_format_timeout_secs, 20);
        assert_eq!(normalized.global_hotkey.vk, 128);
        let json = serde_json::to_string(&normalized).unwrap();
        let restored: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, normalized);
    }

    #[test]
    fn smart_format_settings_default_and_roundtrip() {
        let missing: AppConfig = serde_json::from_str("{}").unwrap();
        assert!(!missing.smart_formatting_enabled);
        assert_eq!(missing.smart_format_endpoint, crate::format::DEFAULT_ENDPOINT);
        assert_eq!(missing.smart_format_model, "local");
        let mut config = AppConfig::default();
        config.smart_formatting_enabled = true;
        config.smart_format_endpoint = "http://127.0.0.1:8888/v1/".into();
        let normalized = normalize(config).unwrap();
        assert_eq!(normalized.smart_format_endpoint, "http://127.0.0.1:8888/v1");
        let json = serde_json::to_string(&normalized).unwrap();
        assert!(json.contains("\"smartFormattingEnabled\":true"));
        assert!(json.contains("\"smartFormatModel\":\"local\""));
        assert!(!json.contains("smartFormatApiKey\":\"secret"));
        assert!(json.contains("\"smartFormatTimeoutSecs\":20"));
        let local: AppConfig = serde_json::from_str(r#"{"voiceMode":"LocalUnsloth"}"#).unwrap();
        assert_eq!(local.voice_mode, VoiceMode::LocalUnsloth);
        let mut config = AppConfig::default();
        config.smart_format_timeout_secs = 2;
        config.local_asr_model = "  ".into();
        let normalized = normalize(config).unwrap();
        assert_eq!(normalized.smart_format_timeout_secs, 5);
        assert_eq!(normalized.local_asr_model, "qwen3-asr-0.6b");
    }

    #[test]
    fn a_new_install_gets_a_common_shortcut_and_shows_settings_once() {
        let new = AppConfig::default();
        assert_eq!(new.global_hotkey, Binding::ctrl_shift_space());
        assert!(!new.settings_shown);
        let old: AppConfig = serde_json::from_str(r#"{"voiceMode":"LocalUnsloth"}"#).unwrap();
        assert_eq!(old.global_hotkey, Binding::f17());
        assert!(old.settings_shown);
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn keys_are_encrypted_in_the_file_and_plain_ones_are_replaced() {
        let dir = std::env::temp_dir().join(format!("voice-type-keys-{}", std::process::id()));
        let path = dir.join("config.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, r#"{"smartFormatApiKey":"plain-local","optionalGeminiKey":"plain-gemini"}"#).unwrap();
        let config = load_from(&path);
        assert_eq!(config.smart_format_api_key, "plain-local");
        // Settings that would not come back the same leave the old file alone.
        let mut odd = config.clone();
        odd.smart_format_model = " padded ".into();
        assert!(protect_saved_keys(&path, &odd).is_err());
        assert!(fs::read_to_string(&path).unwrap().contains("plain-local"));
        assert_eq!(protect_saved_keys(&path, &config), Ok(true));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("plain-local") && !text.contains("plain-gemini"));
        assert_eq!(load_from(&path), config);
        assert_eq!(protect_saved_keys(&path, &config), Ok(false));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn keeping_the_speech_model_loaded_starts_off() {
        let old: AppConfig = serde_json::from_str(r#"{"voiceMode":"LocalUnsloth"}"#).unwrap();
        assert!(!old.keep_speech_model_loaded);
        let on: AppConfig = serde_json::from_str(r#"{"keepSpeechModelLoaded":true}"#).unwrap();
        assert!(on.keep_speech_model_loaded);
        assert!(serde_json::to_string(&on).unwrap().contains("\"keepSpeechModelLoaded\":true"));
    }

    #[test]
    fn s1_mini_starts_off_and_rests_smart_formatting() {
        let old: AppConfig = serde_json::from_str(r#"{"smartFormattingEnabled":true}"#).unwrap();
        assert!(!old.s1_mini_enabled);
        assert!(old.smart_formatting_active());
        let both: AppConfig =
            serde_json::from_str(r#"{"smartFormattingEnabled":true,"s1MiniEnabled":true}"#).unwrap();
        assert!(both.s1_mini_enabled);
        assert!(!both.smart_formatting_active());
        assert!(serde_json::to_string(&both).unwrap().contains("\"s1MiniEnabled\":true"));
    }

    #[test]
    fn microphone_device_defaults_and_roundtrips() {
        let missing: AppConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.microphone_device, "");
        let mut config = AppConfig::default();
        config.microphone_device = "USB Microphone".into();
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains("\"microphoneDevice\":\"USB Microphone\""));
        let restored: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.microphone_device, "USB Microphone");
        let blank: AppConfig = serde_json::from_str(r#"{"microphoneDevice":"  "}"#).unwrap();
        assert_eq!(normalize(blank).unwrap().microphone_device, "");
    }

    #[test]
    fn unknown_mode_falls_back_and_validation_rejects_duplicate_keys() {
        let parsed: AppConfig = serde_json::from_str(r#"{"voiceMode":"nope"}"#).unwrap();
        assert_eq!(parsed.voice_mode, VoiceMode::Multilingual);

        let mut config = AppConfig::default();
        config.single_tap_hotkey = Some(config.global_hotkey);
        assert!(normalize(config).is_err());

        let mut config = AppConfig::default();
        config.hold_threshold_ms = 1;
        config.double_tap_window_ms = 10_000;
        let normalized = normalize(config).unwrap();
        assert_eq!(normalized.hold_threshold_ms, 120);
        assert_eq!(normalized.double_tap_window_ms, 800);
    }

    #[test]
    fn save_and_load_roundtrip_without_leaking_into_the_real_config() {
        let dir = std::env::temp_dir().join(format!("voice-typer-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let mut config = AppConfig::default();
        config.voice_language = "fr-FR".to_string();
        config.optional_gemini_key = "test-key".to_string();
        config.voice_mode = VoiceMode::GeminiAudio;
        save_to(&path, &config).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.voice_language, "fr-FR");
        assert_eq!(loaded.optional_gemini_key, "test-key");
        assert_eq!(loaded.voice_mode, VoiceMode::GeminiAudio);
        let _ = fs::remove_dir_all(&dir);
    }
}
