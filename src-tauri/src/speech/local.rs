use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const DEFAULT_ASR_MODEL: &str = "qwen3-asr-0.6b";
const TIMEOUT: Duration = Duration::from_secs(60);

pub fn transcription_url(endpoint: &str) -> String {
    format!("{}/audio/transcriptions", trim_endpoint(endpoint))
}

pub fn models_url(endpoint: &str) -> String {
    format!("{}/models", trim_endpoint(endpoint))
}

pub fn extract_transcription_text(body: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    let text = parsed.get("text").and_then(|value| value.as_str())?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn asr_model_ids(body: &str) -> Vec<String> {
    let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let Some(items) = parsed.get("data").and_then(|data| data.as_array()) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for item in items {
        let task = item
            .get("task")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if !task.eq_ignore_ascii_case("automatic-speech-recognition") {
            continue;
        }
        if let Some(id) = item.get("id").and_then(|value| value.as_str()) {
            let id = id.trim();
            if !id.is_empty() && !ids.iter().any(|existing| existing == id) {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

pub fn local_speech_error(status: u16, body: &str) -> String {
    let detail = error_detail(body);
    let lower = detail.to_ascii_lowercase();
    if lower.contains("no model loaded") || lower.contains("model is not loaded") {
        return "No local speech model is loaded. Load one in your speech server, such as Unsloth Studio.".into();
    }
    if detail.is_empty() {
        format!("Local speech server HTTP {status}.")
    } else {
        format!("Local speech server HTTP {status}: {detail}")
    }
}

pub fn should_retry_without_language(status: u16, body: &str) -> bool {
    status == 400 && error_detail(body).to_ascii_lowercase().contains("language")
}

pub fn list_asr_models(endpoint: &str, api_key: &str) -> Result<Vec<String>, String> {
    let client = client(Duration::from_secs(8))?;
    let mut request = client.get(models_url(endpoint));
    if !api_key.trim().is_empty() {
        request = request.bearer_auth(api_key.trim());
    }
    let response = request
        .send()
        .map_err(|_| "Could not reach the local speech server. Start it, or check its address in Settings.".to_string())?;
    let status = response.status();
    let body = response.text().unwrap_or_default();
    if !status.is_success() {
        return Err(local_speech_error(status.as_u16(), &body));
    }
    Ok(asr_model_ids(&body))
}

/// Unsloth Studio's own address for loading a speech model, beside `/v1`.
fn load_url(endpoint: &str) -> Option<String> {
    let base = trim_endpoint(endpoint);
    let root = base.strip_suffix("/v1")?;
    Some(format!("{root}/api/inference/audio/stt/load"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load {
    Loaded,
    /// The server answered with this HTTP status instead.
    Refused(u16),
    NoAnswer,
}

/// The last time a server used or loaded a speech model for this app.
struct LastUse {
    endpoint: String,
    model: String,
    at: Instant,
}

static LAST_USE: Mutex<Option<LastUse>> = Mutex::new(None);

fn note_use(endpoint: &str, model: &str) {
    *LAST_USE.lock().unwrap_or_else(|err| err.into_inner()) = Some(LastUse {
        endpoint: endpoint.trim().to_string(),
        model: model.trim().to_string(),
        at: Instant::now(),
    });
}

/// When this model was last used here, if no other model was used since.
pub fn last_use(endpoint: &str, model: &str) -> Option<Instant> {
    let last = LAST_USE.lock().unwrap_or_else(|err| err.into_inner());
    last.as_ref()
        .filter(|last| last.endpoint == endpoint.trim() && last.model == model.trim())
        .map(|last| last.at)
}

/// Loads the model, or restarts Unsloth Studio's five idle minutes if it is
/// loaded already. None if the endpoint is not an Unsloth-style server.
pub fn load(endpoint: &str, model: &str, api_key: &str) -> Option<Load> {
    let url = load_url(endpoint)?;
    // Unsloth cancels the load if this request goes away, so wait as long as for speech.
    let Ok(client) = client(TIMEOUT) else {
        return Some(Load::NoAnswer);
    };
    let mut request = client.post(url).json(&serde_json::json!({ "model": model.trim() }));
    if !api_key.trim().is_empty() {
        request = request.bearer_auth(api_key.trim());
    }
    Some(match request.send() {
        Ok(response) if response.status().is_success() => {
            note_use(endpoint, model);
            Load::Loaded
        }
        Ok(response) => Load::Refused(response.status().as_u16()),
        Err(_) => Load::NoAnswer,
    })
}

/// Loads the speech model while the user talks. Unsloth Studio unloads it after
/// five idle minutes, and loading takes over a second. Errors are only logged:
/// the transcription request loads the model anyway, and waits for a running load.
pub fn preload(endpoint: &str, model: &str, api_key: &str) {
    let (endpoint, model, api_key) = (endpoint.to_string(), model.to_string(), api_key.to_string());
    std::thread::spawn(move || match load(&endpoint, &model, &api_key) {
        Some(Load::Refused(status)) => crate::log::info(format!("speech preload: HTTP {status}")),
        Some(Load::NoAnswer) => crate::log::info("speech preload: no answer"),
        Some(Load::Loaded) | None => {}
    });
}

pub fn transcribe_local(
    endpoint: &str,
    model: &str,
    api_key: &str,
    language: &str,
    wav: &[u8],
) -> Result<String, String> {
    if wav.len() < 100 {
        return Err("No audio was recorded.".into());
    }
    let model = if model.trim().is_empty() {
        DEFAULT_ASR_MODEL
    } else {
        model.trim()
    };
    match post_transcription(endpoint, model, api_key, Some(language), wav) {
        Ok(text) => Ok(text),
        Err(Failure::Http { status, body }) if should_retry_without_language(status, &body) => {
            post_transcription(endpoint, model, api_key, None, wav).map_err(Failure::into_message)
        }
        Err(err) => Err(err.into_message()),
    }
}

enum Failure {
    Message(String),
    Http { status: u16, body: String },
}

impl Failure {
    fn into_message(self) -> String {
        match self {
            Self::Message(message) => message,
            Self::Http { status, body } => local_speech_error(status, &body),
        }
    }
}

fn post_transcription(
    endpoint: &str,
    model: &str,
    api_key: &str,
    language: Option<&str>,
    wav: &[u8],
) -> Result<String, Failure> {
    let client = client(TIMEOUT).map_err(Failure::Message)?;
    let file = reqwest::blocking::multipart::Part::bytes(wav.to_vec())
        .file_name("dictation.wav")
        .mime_str("audio/wav")
        .map_err(|err| Failure::Message(err.to_string()))?;
    let mut form = reqwest::blocking::multipart::Form::new()
        .text("model", model.to_string())
        .part("file", file);
    if let Some(language) = language.map(str::trim).filter(|value| !value.is_empty()) {
        form = form.text("language", language.to_string());
    }
    let mut request = client.post(transcription_url(endpoint)).multipart(form);
    if !api_key.trim().is_empty() {
        request = request.bearer_auth(api_key.trim());
    }
    let response = request.send().map_err(|_| {
        Failure::Message(
            "Could not reach the local speech server. Start it, or check its address in Settings.".into(),
        )
    })?;
    let status = response.status();
    let body = response.text().map_err(|err| Failure::Message(err.to_string()))?;
    if !status.is_success() {
        return Err(Failure::Http {
            status: status.as_u16(),
            body,
        });
    }
    note_use(endpoint, model);
    extract_transcription_text(&body).ok_or_else(|| {
        Failure::Message("The local speech server returned no transcript.".into())
    })
}

fn client(timeout: Duration) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|err| err.to_string())
}

fn trim_endpoint(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        crate::format::DEFAULT_ENDPOINT.to_string()
    } else {
        trimmed.to_string()
    }
}

fn error_detail(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
        if let Some(message) = parsed
            .get("error")
            .and_then(|error| error.get("message").or(Some(error)))
            .and_then(|value| value.as_str())
        {
            return message.trim().to_string();
        }
        if let Some(message) = parsed.get("message").and_then(|value| value.as_str()) {
            return message.trim().to_string();
        }
        if let Some(message) = parsed.get("detail").and_then(|value| value.as_str()) {
            return message.trim().to_string();
        }
    }
    trimmed.chars().take(240).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preload_asks_only_an_unsloth_style_server_to_load_the_model() {
        assert_eq!(
            load_url("http://127.0.0.1:8888/v1/").as_deref(),
            Some("http://127.0.0.1:8888/api/inference/audio/stt/load")
        );
        assert_eq!(load_url("http://127.0.0.1:8888/openai"), None);

        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let started = std::time::Instant::now();
        preload(&format!("http://{}/v1", server.server_addr()), " qwen3-asr-0.6b ", "test");
        assert!(started.elapsed() < Duration::from_millis(200), "must not hold up recording");
        let mut request = server.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        let mut body = String::new();
        request.as_reader().read_to_string(&mut body).unwrap();
        assert_eq!(request.url(), "/api/inference/audio/stt/load");
        assert_eq!(body, r#"{"model":"qwen3-asr-0.6b"}"#);
        assert!(request.headers().iter().any(|header| header.value.as_str() == "Bearer test"));
        let _ = request.respond(tiny_http::Response::from_string("{}"));
    }

    #[test]
    fn reads_the_verified_transcription_body() {
        let body = r#"{"text":"Okay, so the things I need from the store are milk, eggs, and bread. Oh, and some coffee too."}"#;
        assert_eq!(
            extract_transcription_text(body).as_deref(),
            Some("Okay, so the things I need from the store are milk, eggs, and bread. Oh, and some coffee too.")
        );
        assert_eq!(extract_transcription_text(r#"{"text":"  "}"#), None);
        assert_eq!(extract_transcription_text("not json"), None);
        assert_eq!(
            transcription_url("http://127.0.0.1:8888/v1/"),
            "http://127.0.0.1:8888/v1/audio/transcriptions"
        );
    }

    #[test]
    fn filters_asr_models_and_explains_a_missing_model() {
        let body = r#"{
            "data": [
                {"id":"unsloth/Muse-Glimmer-1.5-30B-GGUF","task":"text-generation"},
                {"id":"qwen3-asr-0.6b","task":"automatic-speech-recognition"},
                {"id":"unsloth/whisper-large-v3-turbo","task":"automatic-speech-recognition"}
            ]
        }"#;
        assert_eq!(
            asr_model_ids(body),
            vec![
                "qwen3-asr-0.6b".to_string(),
                "unsloth/whisper-large-v3-turbo".to_string()
            ]
        );
        let message = local_speech_error(400, r#"{"error":{"message":"No model loaded. Load an ASR model first."}}"#);
        assert!(message.contains("No local speech model is loaded"));
        assert!(should_retry_without_language(400, "language is not supported"));
        assert!(!should_retry_without_language(400, "No model loaded"));
    }

    #[test]
    fn rejects_empty_audio_and_reports_a_down_server() {
        let err = transcribe_local(
            "http://127.0.0.1:8888/v1",
            DEFAULT_ASR_MODEL,
            "",
            "en-US",
            b"tiny",
        )
        .unwrap_err();
        assert!(err.contains("No audio"));
        let err = transcribe_local(
            "http://127.0.0.1:1/v1",
            DEFAULT_ASR_MODEL,
            "",
            "en-US",
            &vec![0; 120],
        )
        .unwrap_err();
        assert!(err.contains("Could not reach the local speech server"));
    }
}
