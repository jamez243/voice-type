use super::online::trouble;
use base64::Engine;
use serde_json::{json, Value};
use std::time::Duration;

pub const DEFAULT_GEMINI_MODEL: &str = "gemini-2.5-flash";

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

/// Gemini's address for other apps ends in "/openai". Its speech format is beside that.
pub fn transcribe_gemini(address: &str, model: &str, key: &str, language: &str, wav: &[u8]) -> Result<String, String> {
    let base = address.strip_suffix("/openai").unwrap_or(address);
    let response = crate::services::client(address, Duration::from_secs(60))
        .map_err(|err| trouble(&err))?
        .post(format!("{base}/models/{}:generateContent", percent_encode(model)))
        .header("x-goog-api-key", key)
        .json(&gemini_request_body(&gemini_prompt(language), wav))
        .send()
        .map_err(|err| trouble(&err))?;
    let status = response.status().as_u16();
    let text = response.text().map_err(|err| trouble(&err))?;
    if status != 200 {
        return Err(ai_providers::refusal(status, &text, key));
    }
    let parsed: Value = serde_json::from_str(&text).map_err(|_| "the answer could not be read.".to_string())?;
    let transcript = extract_gemini_text(&parsed);
    if transcript.is_empty() {
        return Err("the answer held no text.".into());
    }
    Ok(transcript)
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
    fn extracts_text() {
        let value = json!({
            "candidates": [{
                "content": { "parts": [{ "text": "  Hello there.  " }] }
            }]
        });
        assert_eq!(extract_gemini_text(&value), "Hello there.");
        assert_eq!(extract_gemini_text(&json!({})), "");
        assert_eq!(percent_encode("a/b?c"), "a%2Fb%3Fc");
    }
}