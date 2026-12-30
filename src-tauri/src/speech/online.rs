//! Speech to text by any service other than Unsloth Studio. The recording goes
//! only to the address in Settings, and so does the key.

use super::gemini::transcribe_gemini;
use super::local::{extract_transcription_text, should_retry_without_language, transcription_url};
use crate::services::{client, GOOGLE};
use ai_providers::{check_address, refusal, Server};
use base64::Engine;
use serde_json::json;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(60);

pub fn transcribe_online(service: &str, server: &Server, key: &str, language: &str, wav: &[u8]) -> Result<String, String> {
    if wav.len() < 100 {
        return Err("No audio was recorded.".into());
    }
    let address = check_address(&server.address)?;
    let result = if service == GOOGLE {
        transcribe_gemini(&address, &server.model, key, language, wav)
    } else {
        // These services know "en", not "en-US".
        let short = language.split('-').next().unwrap_or("");
        match post(service, &address, &server.model, key, Some(short), wav) {
            Err((400, body)) if should_retry_without_language(400, &body) => post(service, &address, &server.model, key, None, wav),
            other => other,
        }
        .map_err(|(status, body)| match status {
            0 => body,
            413 => "the recording is too long for this service.".into(),
            _ => refusal(status, &body, key),
        })
        .and_then(|body| extract_transcription_text(&body).ok_or_else(|| "the answer held no text.".into()))
    };
    result.map_err(|err| format!("{}: {err}", crate::services::name(service)))
}

/// The answer's body, or its status and body. Status 0 is an error of our own.
fn post(service: &str, address: &str, model: &str, key: &str, language: Option<&str>, wav: &[u8]) -> Result<String, (u16, String)> {
    let own = |err: reqwest::Error| (0, trouble(&err));
    let request = client(address, LIMIT).map_err(own)?.post(transcription_url(address));
    let language = language.filter(|language| !language.is_empty());
    let mut request = if service == "openrouter" {
        let mut body = json!({
            "model": model,
            "input_audio": { "data": base64::engine::general_purpose::STANDARD.encode(wav), "format": "wav" }
        });
        if let Some(language) = language {
            body["language"] = json!(language);
        }
        request.json(&body)
    } else {
        let file = reqwest::blocking::multipart::Part::bytes(wav.to_vec())
            .file_name("dictation.wav")
            .mime_str("audio/wav")
            .map_err(own)?;
        let mut form = reqwest::blocking::multipart::Form::new().text("model", model.to_string()).part("file", file);
        if let Some(language) = language {
            form = form.text("language", language.to_string());
        }
        request.multipart(form)
    };
    if !key.is_empty() {
        request = request.bearer_auth(key);
    }
    let response = request.send().map_err(own)?;
    let status = response.status().as_u16();
    let body = response.text().map_err(own)?;
    if status == 200 { Ok(body) } else { Err((status, body)) }
}

/// Without the address, which reqwest would add.
pub fn trouble(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        format!("no answer within {} seconds.", LIMIT.as_secs())
    } else if err.is_connect() {
        "the server does not answer. Is it running, and is the address right?".into()
    } else {
        "the request failed.".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAV: [u8; 120] = [1; 120];

    /// A pretend service that gives the answers in turn and records each request.
    fn serve(answers: &'static [(u16, &'static str)]) -> (Server, std::thread::JoinHandle<Vec<String>>) {
        let http = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let server = Server { address: format!("http://{}/v1", http.server_addr()), model: "m".into() };
        let worker = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, body) in answers {
                let Ok(Some(mut request)) = http.recv_timeout(Duration::from_secs(5)) else { break };
                let mut sent = Vec::new();
                let _ = request.as_reader().read_to_end(&mut sent);
                let headers: String = request.headers().iter().map(|header| format!("{}: {}\n", header.field.as_str().as_str().to_lowercase(), header.value)).collect();
                seen.push(format!("{}\n{headers}\n{}", request.url(), String::from_utf8_lossy(&sent)));
                let moved = tiny_http::Header::from_bytes("Location", "http://127.0.0.1:1/").unwrap();
                let _ = request.respond(tiny_http::Response::from_string(*body).with_status_code(*status).with_header(moved));
            }
            seen
        });
        (server, worker)
    }

    #[test]
    fn sends_a_file_and_a_short_language() {
        let (server, worker) = serve(&[(200, r#"{"text":" Hello. "}"#)]);
        assert_eq!(transcribe_online("groq", &server, "test-key", "en-US", &WAV).unwrap(), "Hello.");
        let seen = worker.join().unwrap().remove(0);
        assert!(seen.starts_with("/v1/audio/transcriptions\n") && seen.contains("authorization: Bearer test-key"), "{seen}");
        assert!(seen.contains("name=\"language\"\r\n\r\nen\r\n") && seen.contains("name=\"model\"\r\n\r\nm\r\n") && seen.contains("dictation.wav"));
    }

    #[test]
    fn openrouter_gets_json() {
        let (server, worker) = serve(&[(200, r#"{"text":"Hello."}"#)]);
        assert_eq!(transcribe_online("openrouter", &server, "test-key", "de-DE", &WAV).unwrap(), "Hello.");
        let seen = worker.join().unwrap().remove(0);
        let body: serde_json::Value = serde_json::from_str(seen.split_once("\n\n").unwrap().1).unwrap();
        assert_eq!((&body["input_audio"]["format"], &body["language"], &body["model"]), (&json!("wav"), &json!("de"), &json!("m")));
    }

    #[test]
    fn asks_again_without_a_language_the_model_does_not_take() {
        let (server, worker) = serve(&[(400, r#"{"error":{"message":"language is not supported"}}"#), (200, r#"{"text":"Hi."}"#)]);
        assert_eq!(transcribe_online("custom", &server, "", "en-US", &WAV).unwrap(), "Hi.");
        let seen = worker.join().unwrap();
        assert!(!seen[1].contains("name=\"language\"") && !seen[1].contains("authorization"));
    }

    #[test]
    fn errors_name_the_service_and_hide_the_key() {
        let (server, worker) = serve(&[
            (401, r#"{"error":{"message":"bad key test-key"}}"#),
            (302, ""),
            (413, r#"{"error":{"message":"test-key: too big"}}"#),
            (200, r#"{"text":""}"#),
        ]);
        for want in ["did not accept the API key", "another address", "recording is too long", "held no text"] {
            let err = transcribe_online("groq", &server, "test-key", "en-US", &WAV).unwrap_err();
            assert!(err.starts_with("Groq: ") && err.contains(want) && !err.contains("test-key"), "{err}");
        }
        worker.join().unwrap();
        let nobody = Server { address: "http://127.0.0.1:1/v1".into(), model: "m".into() };
        assert!(transcribe_online("custom", &nobody, "", "en-US", &WAV).unwrap_err().contains("does not answer"));
        assert!(transcribe_online("custom", &nobody, "", "en-US", b"tiny").unwrap_err().contains("No audio"));
        let open = Server { address: "http://example.com/v1".into(), model: "m".into() };
        assert!(transcribe_online("custom", &open, "k", "en-US", &WAV).unwrap_err().contains("https://"));
    }

    #[test]
    fn gemini_has_its_own_format_with_the_key_in_a_header() {
        let (mut server, worker) = serve(&[(200, r#"{"candidates":[{"content":{"parts":[{"text":" Hi. "}]}}]}"#), (400, r#"{"error":{"message":"test-key is wrong"}}"#)]);
        server.address = server.address.replace("/v1", "/v1beta/openai");
        assert_eq!(transcribe_online(GOOGLE, &server, "test-key", "en-US", &WAV).unwrap(), "Hi.");
        let err = transcribe_online(GOOGLE, &server, "test-key", "en-US", &WAV).unwrap_err();
        assert!(err.starts_with("Google Gemini: ") && !err.contains("test-key"), "{err}");
        let seen = worker.join().unwrap().remove(0);
        assert!(seen.starts_with("/v1beta/models/m:generateContent\n") && seen.contains("x-goog-api-key: test-key"), "{seen}");
    }
}
