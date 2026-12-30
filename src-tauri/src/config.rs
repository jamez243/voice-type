use crate::hotkey::{Binding, Timing};
use crate::languages::is_well_formed_tag;
use crate::services::{self, Choice};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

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

fn default_speech() -> Choice {
    Choice::of(services::BROWSER)
}
fn default_cleanup() -> Choice {
    Choice::of(services::RULES)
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    /// Who turns speech into text.
    #[serde(default = "default_speech")]
    pub speech: Choice,
    /// Who cleans the text up: no one, the built-in rules, or a model.
    #[serde(default = "default_cleanup")]
    pub cleanup: Choice,
    /// The longest a dictation waits for a cleanup model. S1-mini has its own limit.
    #[serde(default = "default_cleanup_limit")]
    pub cleanup_timeout_secs: u64,
    #[serde(default = "default_language")]
    pub voice_language: String,
    #[serde(default = "default_true")]
    pub auto_insert_into_app: bool,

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

fn default_cleanup_limit() -> u64 {
    crate::ask::DEFAULT_LIMIT_SECS
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            speech: default_speech(),
            cleanup: default_cleanup(),
            cleanup_timeout_secs: default_cleanup_limit(),
            voice_language: default_language(),
            auto_insert_into_app: default_true(),
            global_hotkey: Binding::ctrl_shift_space(),
            single_tap_hotkey: default_single(),
            lower_other_app_audio: default_true(),
            hold_threshold_ms: default_hold(),
            double_tap_window_ms: default_double(),
            microphone_device: String::new(),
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
}

pub fn normalize(mut config: AppConfig) -> Result<AppConfig, String> {
    config.microphone_device = config.microphone_device.trim().to_string();
    config.cleanup_timeout_secs = config.cleanup_timeout_secs.clamp(2, 30);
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
    read(path).map(with_services).and_then(|saved| serde_json::from_value::<AppConfig>(saved).ok())
        .and_then(|config| normalize(with_keys(config, crate::secret::open)).ok())
        .unwrap_or_default()
}

fn read(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// Settings from before the two service menus.
fn is_old(saved: &Value) -> bool {
    saved.is_object() && saved.get("speech").is_none() && saved.get("cleanup").is_none()
}

/// Turns the old engine, switches and shared local server into the two choices.
/// The keys move as they are, encrypted or not.
fn with_services(mut saved: Value) -> Value {
    if !is_old(&saved) {
        return saved;
    }
    let text = |name: &str| saved[name].as_str().unwrap_or("").trim().to_string();
    let on = |name: &str, usual: bool| saved[name].as_bool().unwrap_or(usual);
    let mode = text("voiceMode").to_lowercase();
    let speech = match mode.as_str() {
        "offline" => services::WINDOWS,
        "geminiaudio" | "gemini" => services::GOOGLE,
        "localunsloth" | "local" | "unsloth" => services::UNSLOTH,
        _ => services::BROWSER,
    };
    let smart = on("smartFormattingEnabled", false);
    let cleanup = if on("s1MiniEnabled", false) {
        services::S1_MINI
    } else if smart {
        services::UNSLOTH
    } else if on("ramblerCleanupEnabled", true) {
        services::RULES
    } else {
        services::OFF
    };
    // An address that is not allowed now stays, so that Settings can show it.
    let typed = text("smartFormatEndpoint");
    let address = ai_providers::check_address(&typed).unwrap_or(typed);
    let usual = ai_providers::find(services::UNSLOTH).map_or("", |known| known.address);
    let address = if address == usual { "" } else { &address };
    let key = text("smartFormatApiKey");
    let gemini = text("optionalGeminiKey");
    let new = json!({
        "speech": {
            "service": speech,
            "servers": { services::UNSLOTH: { "address": address, "model": text("localAsrModel") } },
            "keys": { services::UNSLOTH: &key, services::GOOGLE: gemini },
        },
        "cleanup": {
            "service": cleanup,
            "servers": { services::UNSLOTH: { "address": address, "model": text("smartFormatModel") } },
            "keys": { services::UNSLOTH: &key },
        },
    });
    let limit = saved["smartFormatTimeoutSecs"].as_u64().filter(|_| smart);
    saved["speech"] = new["speech"].clone();
    saved["cleanup"] = new["cleanup"].clone();
    if let Some(limit) = limit {
        saved["cleanupTimeoutSecs"] = json!(limit);
    }
    saved
}

/// The API keys are encrypted only in the file. The app works with plain ones.
fn with_keys(mut config: AppConfig, change: fn(&str) -> String) -> AppConfig {
    config.speech.change_keys(change);
    config.cleanup.change_keys(change);
    config
}

/// Brings a file from an older version up to date: the new layout, and no key
/// as plain text. A file in the old layout is copied first. The file is replaced
/// only after the new one has been read back with the same settings.
pub fn update_file(path: &Path, config: &AppConfig) -> Result<bool, String> {
    let Some(saved) = read(path) else {
        return Ok(false);
    };
    let old = is_old(&saved);
    if !old && !has_plain_key(&saved) {
        return Ok(false);
    }
    if old {
        back_up(path, saved)?;
    }
    let checked = path.with_extension("check.json");
    save_to(&checked, config)?;
    if read(&checked).is_none_or(|new| has_plain_key(&new)) || load_from(&checked) != *config {
        let _ = fs::remove_file(&checked);
        return Err("The updated settings did not read back correctly, so the settings file was left as it was".into());
    }
    fs::rename(&checked, path).map_err(|err| format!("Could not save settings: {err}"))?;
    Ok(true)
}

impl AppConfig {
    pub fn choice(&self, for_: services::Use) -> &Choice {
        if for_ == services::Use::Speech { &self.speech } else { &self.cleanup }
    }

    pub fn choice_mut(&mut self, for_: services::Use) -> &mut Choice {
        if for_ == services::Use::Speech { &mut self.speech } else { &mut self.cleanup }
    }
}

/// Copies the old layout beside the settings, with its keys encrypted, and never
/// over an earlier copy.
fn back_up(path: &Path, mut saved: Value) -> Result<(), String> {
    for name in OLD_KEYS {
        if let Some(key) = saved[name].as_str().filter(|key| crate::secret::is_plain(key)) {
            saved[name] = json!(crate::secret::seal(key));
        }
    }
    let copy = (1..)
        .map(|number| path.with_file_name(format!("config-before-services-{number}.json")))
        .find(|copy| !copy.exists())
        .ok_or("No free name for the settings copy")?;
    write_private(&copy, &saved)
}

const OLD_KEYS: [&str; 2] = ["optionalGeminiKey", "smartFormatApiKey"];

fn has_plain_key(saved: &Value) -> bool {
    let kept = ["speech", "cleanup"].iter().filter_map(|part| saved[part]["keys"].as_object()).flat_map(|keys| keys.values());
    kept.chain(OLD_KEYS.iter().map(|name| &saved[name])).filter_map(Value::as_str).any(crate::secret::is_plain)
}
pub fn save(config: &AppConfig) -> Result<(), String> {
    save_to(&config_path(), config)
}

pub fn save_to(path: &Path, config: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("Could not create the config folder: {err}"))?;
    }
    let temp = path.with_extension("json.tmp");
    write_private(&temp, &with_keys(config.clone(), crate::secret::seal))?;
    fs::rename(&temp, path).map_err(|err| format!("Could not save settings: {err}"))?;
    Ok(())
}

fn write_private(path: &Path, settings: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(settings).map_err(|err| format!("Could not write settings: {err}"))?;
    open_private(path)?.write_all(&json).map_err(|err| format!("Could not write settings: {err}"))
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
    use crate::services::Use;

    /// The layout that version 1.0.1 writes, with a made-up key.
    const OLD: &str = r#"{
        "voiceMode": "LocalUnsloth",
        "voiceLanguage": "en-US",
        "autoInsertIntoApp": true,
        "ramblerCleanupEnabled": true,
        "s1MiniEnabled": true,
        "optionalGeminiKey": "",
        "globalHotkey": {"vk":128,"ctrl":false,"alt":false,"shift":false,"win":false},
        "singleTapHotkey": null,
        "lowerOtherAppAudio": false,
        "holdThresholdMs": 300,
        "doubleTapWindowMs": 400,
        "microphoneDevice": "Desk Microphone (USB Audio Device)",
        "smartFormattingEnabled": false,
        "smartFormatEndpoint": "http://127.0.0.1:8888/v1",
        "smartFormatModel": "local",
        "smartFormatApiKey": "KEY",
        "smartFormatTimeoutSecs": 20,
        "localAsrModel": "audiocpp-parakeet-tdt-0.6b-v3",
        "keepSpeechModelLoaded": true,
        "startWithWindows": false,
        "statusIndicator": "smoothPill"
    }"#;

    fn parse(text: &str) -> AppConfig {
        serde_json::from_value(with_services(serde_json::from_str(text).unwrap())).unwrap()
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("voice-type-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn defaults_roundtrip_and_partial_json() {
        let config = AppConfig::default();
        let restored: AppConfig = serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(restored, config);

        let partial = parse(r#"{"voiceLanguage":"hi-Latn"}"#);
        assert_eq!(partial.voice_language, "hi-Latn");
        assert_eq!(partial.global_hotkey, Binding::f17());
        assert_eq!(partial.single_tap_hotkey, Some(Binding::ctrl_alt_v()));
        assert!(partial.lower_other_app_audio && !partial.start_with_windows && !partial.keep_speech_model_loaded);
        assert_eq!((partial.speech.service(), partial.cleanup.service()), ("browser", "rules"));
        assert_eq!(partial.microphone_device, "");
        assert_eq!(partial.status_indicator, StatusIndicator::SmoothPill);
        let server = partial.speech.server(Use::Speech, "unsloth");
        assert_eq!((server.address.as_str(), server.model.as_str()), ("http://127.0.0.1:8888/v1", "qwen3-asr-0.6b"));
        assert_eq!(partial.cleanup.server(Use::Cleanup, "unsloth").model, "local");
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn a_file_from_1_0_1_moves_over_with_everything_it_said() {
        let dir = folder("move");
        let path = dir.join("config.json");
        let sealed = crate::secret::seal("made-up-key");
        let before = OLD.replace("KEY", &sealed.replace('\\', "\\\\"));
        fs::write(&path, &before).unwrap();
        let config = load_from(&path);
        let speech = config.speech.server(Use::Speech, "unsloth");
        assert_eq!((config.speech.service(), config.cleanup.service()), ("unsloth", "s1-mini"));
        assert_eq!((speech.address.as_str(), speech.model.as_str()), ("http://127.0.0.1:8888/v1", "audiocpp-parakeet-tdt-0.6b-v3"));
        assert_eq!(config.cleanup.server(Use::Cleanup, "s1-mini").address, "http://127.0.0.1:8888/v1");
        assert_eq!((config.speech.key("unsloth"), config.cleanup.key("s1-mini")), ("made-up-key", "made-up-key"));
        assert!(config.keep_speech_model_loaded && config.auto_insert_into_app && !config.lower_other_app_audio);
        assert_eq!((config.global_hotkey, config.single_tap_hotkey), (Binding::f17(), None));
        assert!(config.microphone_device.starts_with("Desk Microphone"));

        assert_eq!(update_file(&path, &config), Ok(true));
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("made-up-key") && !text.contains("smartFormat") && !text.contains("voiceMode"));
        assert_eq!(load_from(&path), config);
        assert_eq!(update_file(&path, &config), Ok(false));
        // The copy says what the old file said.
        let copy = dir.join("config-before-services-1.json");
        assert_eq!(read(&copy), serde_json::from_str(&before).ok());
        // Going back and updating again keeps the first copy.
        fs::copy(&copy, &path).unwrap();
        assert_eq!(update_file(&path, &load_from(&path)), Ok(true));
        assert!(dir.join("config-before-services-2.json").exists());
        let _ = fs::remove_dir_all(dir);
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
    fn no_file_keeps_a_plain_key_and_a_bad_update_changes_nothing() {
        let dir = folder("keys");
        let path = dir.join("config.json");
        fs::write(&path, r#"{"smartFormatApiKey":"plain-local","optionalGeminiKey":"plain-gemini"}"#).unwrap();
        let config = load_from(&path);
        assert_eq!((config.speech.key("unsloth"), config.speech.key("google")), ("plain-local", "plain-gemini"));
        let mut odd = config.clone();
        odd.microphone_device = " padded ".into();
        assert!(update_file(&path, &odd).is_err());
        assert!(fs::read_to_string(&path).unwrap().contains("plain-local"));
        assert_eq!(update_file(&path, &config), Ok(true));
        for file in fs::read_dir(&dir).unwrap().flatten().filter(|file| file.path() != path.with_extension("check.json")) {
            let text = fs::read_to_string(file.path()).unwrap();
            assert!(!text.contains("plain-local") && !text.contains("plain-gemini"), "{:?}", file.path());
        }
        assert_eq!(load_from(&path), config);
        let mut plain: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        plain["cleanup"]["keys"]["groq"] = json!("plain-groq");
        fs::write(&path, plain.to_string()).unwrap();
        assert_eq!(update_file(&path, &load_from(&path)), Ok(true));
        assert!(!fs::read_to_string(&path).unwrap().contains("plain-groq"));
        assert_eq!(load_from(&path).cleanup.key("groq"), "plain-groq");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_old_engines_and_switches_have_a_new_place() {
        for (old, speech, cleanup) in [
            (r#"{"voiceMode":"Multilingual"}"#, "browser", "rules"),
            (r#"{"voiceMode":"Offline","ramblerCleanupEnabled":false}"#, "windows", "off"),
            (r#"{"voiceMode":"GeminiAudio","smartFormattingEnabled":true}"#, "google", "unsloth"),
            (r#"{"voiceMode":"nope","smartFormattingEnabled":true,"s1MiniEnabled":true}"#, "browser", "s1-mini"),
        ] {
            let config = parse(old);
            assert_eq!((config.speech.service(), config.cleanup.service()), (speech, cleanup), "{old}");
        }
        assert_eq!(parse(OLD).cleanup_timeout_secs, 5);
        assert_eq!(parse(r#"{"smartFormattingEnabled":true,"smartFormatTimeoutSecs":20}"#).cleanup_timeout_secs, 20);
        assert_eq!(parse(r#"{"voiceMode":"GeminiAudio"}"#).speech.server(Use::Speech, "google").model, "gemini-2.5-flash");
        let other = parse(r#"{"smartFormatEndpoint":"http://10.0.0.5:8888/v1/","smartFormatModel":"m"}"#);
        let server = other.cleanup.server(Use::Cleanup, "unsloth");
        assert_eq!((server.address.as_str(), server.model.as_str()), ("http://10.0.0.5:8888/v1", "m"));
        // Not allowed any more: kept for Settings to show, and refused when used.
        let open = parse(r#"{"voiceMode":"LocalUnsloth","smartFormatEndpoint":"http://example.com/v1"}"#);
        assert!(services::ready(Use::Speech, &open.speech).unwrap_err().contains("https://"));
    }

    #[test]
    fn microphone_device_is_trimmed() {
        assert_eq!(normalize(parse(r#"{"microphoneDevice":"  "}"#)).unwrap().microphone_device, "");
        assert_eq!(normalize(parse(r#"{"microphoneDevice":" USB Microphone"}"#)).unwrap().microphone_device, "USB Microphone");
    }

    #[test]
    fn validation_rejects_duplicate_keys_and_clamps_times() {
        let mut config = AppConfig::default();
        config.single_tap_hotkey = Some(config.global_hotkey);
        assert!(normalize(config).is_err());
        let config = AppConfig { hold_threshold_ms: 1, double_tap_window_ms: 10_000, cleanup_timeout_secs: 500, ..AppConfig::default() };
        let config = normalize(config).unwrap();
        assert_eq!((config.hold_threshold_ms, config.double_tap_window_ms, config.cleanup_timeout_secs), (120, 800, 30));
    }
}
