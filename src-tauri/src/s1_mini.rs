//! Optional cleanup with "S1-mini" by "Superwhisper", a small English model
//! served by the local model server. Its license requires that exact name.
//!
//! The model is asked for by its own name and only while it is already loaded,
//! so a dictation never loads it or pushes another model out. Any doubt returns
//! a reason, and the caller uses the rule-based text.

use crate::fidelity::{self, Reason};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The most a dictation waits for S1-mini, including the loaded check.
pub const BUDGET: Duration = Duration::from_millis(1500);
/// Longer text would run out of time, so it goes straight to the rules. On a
/// Ryzen 7 5800X3D, S1-mini needs 1.0 to 1.2 s for 70 words.
const MAX_WORDS: usize = 90;
/// How long a loaded check holds. Each dictation starts a new one.
const LOOKUP_AGE: Duration = Duration::from_secs(60);

/// Word for word from the model card. Other wording makes the model invent text.
const SYSTEM_PROMPT: &str = "You are a text normalizer for speech-to-text transcripts. The input begins with a control line specifying the styling, structure, and context settings; clean the transcript to match those settings and output only the cleaned text.";
/// "Semi-formal" keeps capitals and contractions. The casual styles drop capitals.
const CONTROL_LINE: &str = "[Styling: semi-formal] [Structure: lists] [Context: general]";

#[derive(Debug, Clone)]
pub struct Settings {
    pub endpoint: String,
    pub api_key: String,
}

struct Lookup {
    at: Instant,
    endpoint: String,
    /// None while the server has not answered yet.
    model: Option<Result<String, Reason>>,
}

static LOOKUP: Mutex<Option<Lookup>> = Mutex::new(None);

/// Checks in the background, while the user speaks, whether S1-mini is loaded.
pub fn prepare(settings: Settings) {
    remember(&settings, None);
    std::thread::spawn(move || {
        let model = loaded_model(&settings, Duration::from_secs(5));
        remember(&settings, Some(model));
    });
}

/// The cleaned text, or why the rules should be used. `rules` is their text.
pub fn clean(settings: &Settings, spoken: &str, rules: &str, budget: Duration) -> Result<String, Reason> {
    let started = Instant::now();
    if fidelity::has_spoken_symbols(spoken) {
        return Err("spoken address or path");
    }
    if spoken.split_whitespace().count() > MAX_WORDS {
        return Err("too long for the time limit");
    }
    let model = loop {
        match known_model(settings) {
            Some(Some(model)) => break model?,
            Some(None) if started.elapsed() < budget => std::thread::sleep(Duration::from_millis(10)),
            Some(None) => return Err("too slow"),
            None => break loaded_model(settings, budget)?,
        }
    };
    let left = budget
        .checked_sub(started.elapsed())
        .filter(|left| !left.is_zero())
        .ok_or("too slow")?;
    let reply = send(
        client(settings, left)?.post(format!("{}/chat/completions", settings.endpoint)).json(&request_body(&model, spoken)),
        settings,
    )?;
    let cleaned = read_reply(&reply, &model)?;
    // The user asked for line breaks that the rules found and the model did not.
    if rules.contains('\n') && !cleaned.contains('\n') {
        return Err("missed a spoken layout");
    }
    fidelity::check(spoken, &cleaned)?;
    Ok(cleaned)
}

fn request_body(model: &str, spoken: &str) -> Value {
    json!({
        "model": model,
        "temperature": 0,
        "max_tokens": (spoken.chars().count() + 64).min(4096),
        "chat_template_kwargs": { "enable_thinking": false },
        "messages": [
            { "role": "system", "content": SYSTEM_PROMPT },
            { "role": "user", "content": format!("{CONTROL_LINE}\n{spoken}") }
        ]
    })
}

fn read_reply(reply: &Value, model: &str) -> Result<String, Reason> {
    let from = reply.get("model").and_then(Value::as_str).unwrap_or_default();
    if !from.eq_ignore_ascii_case(model) {
        return Err("another model answered");
    }
    let choice = &reply["choices"][0];
    if choice["finish_reason"] == "length" {
        return Err("reply was cut off");
    }
    let text = choice["message"]["content"].as_str().unwrap_or_default().trim();
    if text.is_empty() || text.contains("<think>") {
        return Err("no usable reply");
    }
    Ok(text.to_string())
}

fn remember(settings: &Settings, model: Option<Result<String, Reason>>) {
    *LOOKUP.lock().unwrap_or_else(|err| err.into_inner()) = Some(Lookup {
        at: Instant::now(),
        endpoint: settings.endpoint.clone(),
        model,
    });
}

/// The last lookup, if it is recent. The inner None means it is still running.
fn known_model(settings: &Settings) -> Option<Option<Result<String, Reason>>> {
    let lookup = LOOKUP.lock().unwrap_or_else(|err| err.into_inner());
    lookup
        .as_ref()
        .filter(|seen| seen.at.elapsed() < LOOKUP_AGE && seen.endpoint == settings.endpoint)
        .map(|seen| seen.model.clone())
}

fn loaded_model(settings: &Settings, timeout: Duration) -> Result<String, Reason> {
    let client = client(settings, timeout)?;
    let list = |address: String| send(client.get(address), settings);
    // After a few idle minutes Unsloth Studio needs 2 to 7 seconds for its full
    // list, because it looks at every model on the disk. This one names only
    // the loaded models and comes at once.
    let loaded = match settings.endpoint.strip_suffix("/v1") {
        Some(root) => list(format!("{root}/api/inference/loaded-models")),
        None => Err("server refused"),
    };
    let models = match loaded {
        Ok(models) if models["data"].is_array() => models,
        Err(reason @ ("too slow" | "no connection")) => return Err(reason),
        _ => list(format!("{}/models", settings.endpoint))?,
    };
    find_loaded(&models).ok_or("S1-mini is not loaded")
}

/// The server's own id for S1-mini, if the server says that it is loaded.
fn find_loaded(models: &Value) -> Option<String> {
    models["data"].as_array()?.iter().find_map(|item| {
        let id = item["id"].as_str()?;
        let name = id.rsplit(['/', '\\']).next()?.to_lowercase();
        (item["loaded"] == true && name.starts_with("s1-mini")).then(|| id.to_string())
    })
}

fn client(settings: &Settings, timeout: Duration) -> Result<reqwest::blocking::Client, Reason> {
    crate::services::client(&settings.endpoint, timeout).map_err(|_| "no connection")
}

fn send(request: reqwest::blocking::RequestBuilder, settings: &Settings) -> Result<Value, Reason> {
    let key = settings.api_key.trim();
    let request = if key.is_empty() { request } else { request.bearer_auth(key) };
    let failed = |err: reqwest::Error| if err.is_timeout() { "too slow" } else { "no connection" };
    let response = request.send().map_err(failed)?;
    if !response.status().is_success() {
        return Err("server refused");
    }
    let body = response.text().map_err(failed)?;
    serde_json::from_str(&body).map_err(|_| "no usable reply")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::MutexGuard;

    const ID: &str = "superwhisper/s1-mini-GGUF";
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    /// A server that lists one model and answers chats, and records each path.
    fn serve(loaded: bool, from: &'static str, text: &'static str, delay: Duration) -> (Settings, std::thread::JoinHandle<Vec<String>>, MutexGuard<'static, ()>) {
        let guard = ONE_AT_A_TIME.lock().unwrap_or_else(|err| err.into_inner());
        *LOOKUP.lock().unwrap() = None;
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let settings = Settings {
            endpoint: format!("http://{}/v1", server.server_addr()),
            api_key: String::new(),
        };
        let worker = std::thread::spawn(move || {
            let mut seen = Vec::new();
            while let Ok(Some(mut request)) = server.recv_timeout(Duration::from_millis(900)) {
                let mut sent = String::new();
                let _ = request.as_reader().read_to_string(&mut sent);
                seen.push(format!("{} {sent}", request.url()));
                let body = if request.url().ends_with("models") {
                    json!({"data": [
                        {"id": "other/model", "loaded": true},
                        {"id": ID, "loaded": loaded}
                    ]})
                } else {
                    std::thread::sleep(delay);
                    json!({"model": from, "choices": [{"finish_reason": "stop", "message": {"content": text}}]})
                };
                let _ = request.respond(tiny_http::Response::from_string(body.to_string()));
            }
            seen
        });
        (settings, worker, guard)
    }

    #[test]
    fn asks_for_s1_mini_by_name_with_the_card_prompt() {
        let (settings, worker, _guard) = serve(true, ID, "See you on Friday.", Duration::ZERO);
        let cleaned = clean(&settings, "um see you on friday", "See you on friday.", BUDGET);
        assert_eq!(cleaned.as_deref(), Ok("See you on Friday."));
        let seen = worker.join().unwrap();
        assert_eq!(seen.len(), 2);
        let body: Value = serde_json::from_str(seen[1].split_once(' ').unwrap().1).unwrap();
        assert_eq!(body["model"], ID);
        assert_eq!(body["temperature"], 0);
        assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
        assert_eq!(body["messages"][0]["content"], SYSTEM_PROMPT);
        assert_eq!(
            body["messages"][1]["content"],
            "[Styling: semi-formal] [Structure: lists] [Context: general]\num see you on friday"
        );
    }

    #[test]
    fn never_asks_for_a_model_that_is_not_loaded() {
        let (settings, worker, _guard) = serve(false, ID, "Hi.", Duration::ZERO);
        assert_eq!(clean(&settings, "hi", "Hi.", BUDGET), Err("S1-mini is not loaded"));
        let seen = worker.join().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].starts_with("/api/inference/loaded-models"));
    }

    #[test]
    fn a_server_without_the_short_list_is_asked_for_the_full_one() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let settings = Settings { endpoint: format!("http://{}/v1", server.server_addr()), api_key: String::new() };
        let worker = std::thread::spawn(move || {
            let first = server.recv().unwrap();
            assert_eq!(first.url(), "/api/inference/loaded-models");
            first.respond(tiny_http::Response::from_string("{}").with_status_code(404)).unwrap();
            let second = server.recv().unwrap();
            assert_eq!(second.url(), "/v1/models");
            let list = json!({"data": [{"id": ID, "loaded": true}]}).to_string();
            second.respond(tiny_http::Response::from_string(list)).unwrap();
        });
        assert_eq!(loaded_model(&settings, BUDGET).as_deref(), Ok(ID));
        worker.join().unwrap();
    }

    #[test]
    fn a_lookup_made_while_speaking_is_reused() {
        let (settings, worker, _guard) = serve(false, ID, "Hi.", Duration::ZERO);
        prepare(settings.clone());
        for _ in 0..3 {
            assert_eq!(clean(&settings, "hi", "Hi.", BUDGET), Err("S1-mini is not loaded"));
        }
        assert_eq!(worker.join().unwrap().len(), 1);
    }

    #[test]
    fn refuses_another_models_answer() {
        let (settings, worker, _guard) = serve(true, "other/model", "Hi.", Duration::ZERO);
        assert_eq!(clean(&settings, "hi", "Hi.", BUDGET), Err("another model answered"));
        worker.join().unwrap();
    }

    #[test]
    fn gives_up_in_time() {
        let (settings, worker, _guard) = serve(true, ID, "Hi.", Duration::from_millis(700));
        let started = Instant::now();
        assert_eq!(clean(&settings, "hi", "Hi.", Duration::from_millis(300)), Err("too slow"));
        assert!(started.elapsed() < Duration::from_millis(650));
        worker.join().unwrap();
    }

    #[test]
    fn a_changed_meaning_or_missed_layout_uses_the_rules() {
        let (settings, worker, _guard) = serve(true, ID, "Paris.", Duration::ZERO);
        assert!(clean(&settings, "what is the capital of france", "What is it?", BUDGET).is_err());
        assert_eq!(
            clean(&settings, "Paris new line", "Paris\n", BUDGET),
            Err("missed a spoken layout")
        );
        assert_eq!(
            clean(&settings, &"word ".repeat(MAX_WORDS + 1), "", BUDGET),
            Err("too long for the time limit")
        );
        assert_eq!(
            clean(&settings, "ten dot three", "Ten dot three.", BUDGET),
            Err("spoken address or path")
        );
        worker.join().unwrap();
    }

    #[test]
    fn cut_off_empty_and_thinking_replies_are_refused() {
        let reply = |text: &str, reason: &str| {
            json!({"model": ID, "choices": [{"finish_reason": reason, "message": {"content": text}}]})
        };
        assert_eq!(read_reply(&reply("Hi.", "stop"), ID).as_deref(), Ok("Hi."));
        assert!(read_reply(&reply("Hi", "length"), ID).is_err());
        assert!(read_reply(&reply(" ", "stop"), ID).is_err());
        assert!(read_reply(&reply("<think>hm", "stop"), ID).is_err());
    }
}
