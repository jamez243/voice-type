use base64::Engine;
use serde_json::{json, Value};
use std::time::Duration;

const MODEL: &str = "gemini-2.5-flash";

pub fn gemini_prompt(language: &str) -> String {
    format!(
        "Transcribe the spoken audio with 100% accuracy in language/style '{language}' \
(if 'hi-Latn' / Hinglish, write natural Hinglish in Latin script). \
Apply Rambler cleanup: remove filler words (um, uh, ah, er), resolve self-corrections, \
and add accurate capitalization and punctuation. Return ONLY the clean final text."
    )
}

pub fn gemini_request_body(prompt: &str, wav: &[u8]) -> Value {
    json!({
        "contents": [{
            "parts": [
                { "text": prompt },
                {
                    "inline_data": {
                        "mime_type": "audio/wav",
                        "data": base64::engine::general_purpose::STANDARD.encode(wav)
                    }
                }
            ]
        }]
    })
}

pub fn extract_gemini_text(value: &Value) -> String {
    value
        .get("candidates")
        .and_then(|candidates| candidates.get(0))
        .and_then(|candidate| candidate.get("content"))
        .and_then(|content| content.get("parts"))
        .and_then(|parts| parts.get(0))
        .and_then(|part| part.get("text"))
        .and_then(|text| text.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

pub fn transcribe_gemini(key: &str, language: &str, wav: &[u8]) -> Result<String, String> {
    if wav.len() < 100 {
        return Err("No audio was recorded.".into());
    }
    let key = key.trim();
    if key.is_empty() {
        return Err("Optional Gemini key is required for Gemini audio mode.".into());
    }
    let body = gemini_request_body(&gemini_prompt(language), wav);
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{MODEL}:generateContent?key={}",
        percent_encode(key)
    );
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|err| format!("HTTP client error: {err}"))?;
    let response = client
        .post(&url)
        .json(&body)
        .send()
        .map_err(|err| redact(&err.to_string()))?;
    let status = response.status();
    let text = response.text().map_err(|err| redact(&err.to_string()))?;
    if !status.is_success() {
        return Err(format!("Gemini API HTTP {}", status.as_u16()));
    }
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|_| "Gemini returned a response Voice Type could not read.".to_string())?;
    let transcript = extract_gemini_text(&parsed);
    if transcript.is_empty() {
        return Err("Gemini returned no transcript.".into());
    }
    Ok(transcript)
}

pub fn redact(message: &str) -> String {
    let mut redacted = String::new();
    let mut rest = message;
    while let Some(index) = rest.find("key=") {
        redacted.push_str(&rest[..index]);
        redacted.push_str("key=REDACTED");
        rest = &rest[index + 4..];
        let end = rest.find(['&', ' ', '"', '\'']).unwrap_or(rest.len());
        rest = &rest[end..];
    }
    redacted.push_str(rest);
    redacted
}

fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_mentions_hinglish_and_body_has_wav_not_the_key() {
        let prompt = gemini_prompt("hi-Latn");
        assert!(prompt.contains("hi-Latn"));
        assert!(prompt.contains("Hinglish"));
        let body = gemini_request_body(&prompt, b"RIFFwav");
        let encoded = body.to_string();
        assert!(encoded.contains("audio/wav"));
        assert!(!encoded.contains("api-key"));
        assert!(encoded.contains(&base64::engine::general_purpose::STANDARD.encode(b"RIFFwav")));
    }

    #[test]
    fn extracts_text_and_redacts_keys() {
        let value = json!({
            "candidates": [{
                "content": { "parts": [{ "text": "  Hello there.  " }] }
            }]
        });
        assert_eq!(extract_gemini_text(&value), "Hello there.");
        assert_eq!(extract_gemini_text(&json!({})), "");
        let err = redact("error calling https://example.test/generateContent?key=secret-value&x=1");
        assert!(!err.contains("secret-value"));
        assert!(err.contains("key=REDACTED"));
    }

    #[test]
    fn rejects_empty_audio_without_calling_the_network() {
        let err = transcribe_gemini("key", "en-US", b"tiny").unwrap_err();
        assert!(err.contains("No audio"));
        let err = transcribe_gemini("  ", "en-US", &vec![0; 120]).unwrap_err();
        assert!(err.contains("Gemini key"));
    }
}
