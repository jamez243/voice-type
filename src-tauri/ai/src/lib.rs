//! Asks an AI service one question and lists its models. No window code, no
//! async: call it from a thread of your own.
//!
//! Keys are the app's business. They come in with each call and are never
//! written, logged or put in an error.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv6Addr},
    time::Duration,
};

pub struct Provider {
    /// Stands in settings. Never change one.
    pub id: &'static str,
    pub name: &'static str,
    /// The usual address. Empty when only the user can know it.
    pub address: &'static str,
    /// Shown while the address is empty.
    pub hint: &'static str,
    pub needs_key: bool,
}

const fn provider(id: &'static str, name: &'static str, address: &'static str, needs_key: bool) -> Provider {
    Provider { id, name, address, hint: address, needs_key }
}

pub const PROVIDERS: &[Provider] = &[
    provider("openai", "OpenAI", "https://api.openai.com/v1", true),
    provider(CLAUDE, "Claude API", "https://api.anthropic.com/v1", true),
    provider("google", "Google Gemini", "https://generativelanguage.googleapis.com/v1beta/openai", true),
    provider("openrouter", "OpenRouter", "https://openrouter.ai/api/v1", true),
    provider("groq", "Groq", "https://api.groq.com/openai/v1", true),
    provider("together", "Together AI", "https://api.together.xyz/v1", true),
    Provider { id: "azure", name: "Azure OpenAI", address: "", hint: "https://NAME.openai.azure.com/openai/v1", needs_key: true },
    provider("unsloth", "Unsloth Studio", "http://127.0.0.1:8888/v1", false),
    provider("ollama", "Ollama", "http://127.0.0.1:11434/v1", false),
    provider("lmstudio", "LM Studio", "http://127.0.0.1:1234/v1", false),
    Provider { id: "custom", name: "OpenAI compatible", address: "", hint: "http://10.0.0.5:8000/v1", needs_key: false },
];

/// The one service here that does not speak OpenAI's format.
const CLAUDE: &str = "anthropic";

pub fn find(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// What an app keeps in its settings. Keep that file on this computer: whoever
/// can change an address can have the key sent there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    /// Id of the chosen provider, or a name of the app's own.
    pub service: String,
    pub servers: BTreeMap<String, Server>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    /// Empty for the provider's usual address.
    pub address: String,
    pub model: String,
}

impl Setup {
    pub fn server(&self, id: &str) -> Server {
        let mut server = self.servers.get(id).cloned().unwrap_or_default();
        if server.address.is_empty() {
            server.address = find(id).map_or("", |p| p.address).into();
        }
        server
    }
}

/// Tidies an address the user typed, or says what is wrong with it.
pub fn check_address(typed: &str) -> Result<String, String> {
    let typed = typed.trim().trim_end_matches('/');
    let (scheme, rest) = typed.split_once("://").ok_or("The address must start with https:// or http://")?;
    let scheme = scheme.to_ascii_lowercase();
    if rest.contains(['@', '?', '#', '\\']) || rest.contains(char::is_whitespace) {
        return Err("The address must hold only a server and a path, with no key or password".into());
    }
    let (server, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host(server);
    if host.is_empty() {
        return Err("The address has no server name".into());
    }
    match scheme.as_str() {
        "https" => {}
        "http" if at_home(host) => {}
        "http" => return Err("Use https:// here. Plain http is only for this computer and your home network, as others could read the key and the text".into()),
        _ => return Err("The address must start with https:// or http://".into()),
    }
    let path = ["chat/completions", "messages", "models"].iter().find_map(|end| path.strip_suffix(end)).unwrap_or(path).trim_matches('/');
    Ok(format!("{scheme}://{server}/{}", if path.is_empty() { "v1" } else { path }))
}

fn host(server: &str) -> &str {
    match server.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => server.split(':').next().unwrap_or(""),
    }
}

/// Whether text sent to this address stays on this computer.
pub fn on_this_computer(address: &str) -> bool {
    let host = host_of(address);
    host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Whether text sent to this address stays on the home network.
pub fn on_home_network(address: &str) -> bool {
    at_home(host_of(address))
}

fn host_of(address: &str) -> &str {
    host(address.split_once("://").map_or("", |(_, rest)| rest.split('/').next().unwrap_or("")))
}

fn at_home(host: &str) -> bool {
    match host.parse::<IpAddr>() {
        // 100.64.0.0/10 is what Tailscale gives out.
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64,
        Ok(IpAddr::V6(ip)) => ip == Ipv6Addr::LOCALHOST || ip.segments()[0] & 0xfe00 == 0xfc00 || ip.segments()[0] & 0xffc0 == 0xfe80,
        Err(_) => {
            let name = host.to_ascii_lowercase();
            // A name of digits and dots is some other way to write an IP address.
            let odd = name.starts_with(|c: char| c.is_ascii_digit()) && !name.contains(char::is_alphabetic) || name.starts_with("0x");
            !odd && (!name.contains('.') || [".local", ".lan", ".home.arpa", ".internal"].iter().any(|end| name.ends_with(end)))
        }
    }
}

/// The names of the models the service offers, sorted.
pub fn models(id: &str, server: &Server, key: &str) -> Result<Vec<String>, String> {
    let path = if id == CLAUDE { "models?limit=1000" } else { "models" };
    // Unsloth Studio can take many seconds, as it looks through its folders.
    let answer = call(id, server, key, path, None, Duration::from_secs(60))?;
    // Together gives a bare list, the others wrap it.
    let list = answer.as_array().or(answer["data"].as_array()).ok_or("The server gave no list of models")?;
    let mut names: Vec<String> = list.iter().filter_map(|m| m["id"].as_str()).map(|n| n.trim_start_matches("models/").to_string()).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    Ok(names)
}

/// Sends one question and waits for the whole answer. `rules` says how to
/// answer, `text` what to work on.
pub fn ask(id: &str, server: &Server, key: &str, rules: &str, text: &str, limit: Duration) -> Result<String, String> {
    ask_with(id, server, key, rules, text, &Value::Null, limit)
}

/// Like `ask`, with more fields for the request, such as `{"temperature": 0}`.
/// Only for a server known to take them: others refuse fields they don't know.
pub fn ask_with(id: &str, server: &Server, key: &str, rules: &str, text: &str, more: &Value, limit: Duration) -> Result<String, String> {
    if server.model.trim().is_empty() {
        return Err("No model is chosen".into());
    }
    let user = json!({ "role": "user", "content": text });
    if id == CLAUDE {
        let body = json!({ "model": server.model, "max_tokens": 32000, "system": rules, "messages": [user] });
        return read_claude(&call(id, server, key, "messages", Some(body), limit)?);
    }
    let mut body = json!({ "model": server.model, "messages": [{ "role": "system", "content": rules }, user], "stream": false });
    for (name, value) in more.as_object().into_iter().flatten() {
        body[name.as_str()] = value.clone();
    }
    read_openai(&call(id, server, key, "chat/completions", Some(body), limit)?)
}

const CUT: &str = "The answer was cut off, as it was too long for this model";
const REFUSED: &str = "The model refused to answer this";

fn read_openai(answer: &Value) -> Result<String, String> {
    let choice = &answer["choices"][0];
    match choice["finish_reason"].as_str() {
        Some("length") => return Err(CUT.into()),
        Some("content_filter") => return Err(REFUSED.into()),
        _ => {}
    }
    let content = &choice["message"]["content"];
    finish(content.as_str().map(String::from).unwrap_or_else(|| texts(content)))
}

fn read_claude(answer: &Value) -> Result<String, String> {
    match answer["stop_reason"].as_str() {
        Some("max_tokens" | "model_context_window_exceeded") => Err(CUT.into()),
        Some("refusal") => Err(REFUSED.into()),
        _ => finish(texts(&answer["content"])),
    }
}

/// Joins the text parts and leaves out the model's thinking.
fn texts(parts: &Value) -> String {
    parts.as_array().into_iter().flatten().filter(|p| p["type"] == "text").filter_map(|p| p["text"].as_str()).collect()
}

fn finish(text: String) -> Result<String, String> {
    // Some local models think aloud before the answer.
    let text = text.rsplit_once("</think>").map_or(text.as_str(), |(_, a)| a).trim();
    if text.is_empty() { Err("The model gave an empty answer".into()) } else { Ok(text.into()) }
}

fn call(id: &str, server: &Server, key: &str, path: &str, body: Option<Value>, limit: Duration) -> Result<Value, String> {
    let key = key.trim();
    let address = check_address(&server.address)?;
    if key.is_empty() && find(id).is_some_and(|p| p.needs_key) {
        return Err("No API key is set".into());
    }
    if !key.chars().all(|c| c.is_ascii_graphic()) {
        return Err("The API key has a character that no key has. Copy it again".into());
    }
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let mut config = ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        // Following one could hand the key to another server.
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(limit));
    if on_home_network(&address) {
        config = config.proxy(None);
    }
    let agent = config.build().new_agent();
    let url = format!("{address}/{path}");
    let (name, value) = if id == CLAUDE { ("x-api-key", key.to_string()) } else { ("authorization", format!("Bearer {key}")) };
    let sent = match body {
        Some(body) => {
            let mut r = agent.post(&url).header("content-type", "application/json").header("anthropic-version", VERSION);
            if !key.is_empty() {
                r = r.header(name, value);
            }
            r.send(body.to_string())
        }
        None => {
            let mut r = agent.get(&url).header("anthropic-version", VERSION);
            if !key.is_empty() {
                r = r.header(name, value);
            }
            r.call()
        }
    };
    let mut answer = sent.map_err(|e| trouble(e, limit))?;
    let status = answer.status().as_u16();
    let text = answer.body_mut().with_config().limit(32 << 20).read_to_string().map_err(|e| trouble(e, limit))?;
    if status != 200 {
        return Err(refusal(status, &text, key));
    }
    serde_json::from_str(&text).map_err(|_| "The server answered, but not as an AI service does. Check the address".into())
}

const VERSION: &str = "2026-10-21";

fn trouble(e: ureq::Error, limit: Duration) -> String {
    match e {
        ureq::Error::Timeout(ureq::Timeout::Global | ureq::Timeout::RecvResponse | ureq::Timeout::RecvBody) => format!("No answer within {} seconds", limit.as_secs()),
        ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed => "The server does not answer. Is it running, and is the address right?".into(),
        ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => "Nothing answers at this address. Is the server running?".into(),
        ureq::Error::HostNotFound => "There is no server with this name".into(),
        e => format!("Could not reach the server: {e}"),
    }
}

/// What to tell the user when a server answers with an error, without the key.
pub fn refusal(status: u16, body: &str, key: &str) -> String {
    let what = match status {
        // Some services repeat part of the key here, so their words stay out.
        401 | 403 => return "The server did not accept the API key".into(),
        300..=399 => return "The server points to another address. Use that one instead".into(),
        404 => "Not found. Check the address and the model",
        413 => "The text is too long for this service",
        429 => "Too many requests, or the credit is used up",
        500..=599 => "The server has a problem",
        _ => "The server refused",
    };
    let said: Value = serde_json::from_str(body).unwrap_or_default();
    let said = [&said["error"]["message"], &said["error"], &said["message"], &said["detail"]].iter().find_map(|v| v.as_str()).unwrap_or("").to_string();
    let said = if key.is_empty() { said } else { said.replace(key, "(key)") };
    let said: String = said.chars().take(300).collect();
    if said.is_empty() { format!("{what} (code {status})") } else { format!("{what} (code {status}): {said}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    /// A server for one request. Gives its address and what it was sent.
    fn serve(status: &str, body: &str) -> (Server, std::thread::JoinHandle<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1", l.local_addr().unwrap());
        let reply = format!("HTTP/1.1 {status}\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        let seen = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let (mut got, mut buf) = (Vec::new(), [0; 4096]);
            loop {
                let n = s.read(&mut buf).unwrap();
                got.extend(&buf[..n]);
                let text = String::from_utf8_lossy(&got).to_lowercase();
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text.lines().find_map(|l| l.strip_prefix("content-length: ")?.parse().ok()).unwrap_or(0);
                    if got.len() >= end + 4 + len || n == 0 {
                        break;
                    }
                }
            }
            s.write_all(reply.as_bytes()).unwrap();
            String::from_utf8(got).unwrap()
        });
        (Server { address, model: "m".into() }, seen)
    }

    fn ask_once(id: &str, s: &Server) -> Result<String, String> {
        ask(id, s, "sk-secret", "rules", "text", Duration::from_secs(5))
    }

    #[test]
    fn openai_format() {
        let (s, seen) = serve("200 OK", r#"{"choices":[{"finish_reason":"stop","message":{"content":"<think>hm</think>\n# Hi é"}}]}"#);
        assert_eq!(ask_once("custom", &s).unwrap(), "# Hi é");
        let seen = seen.join().unwrap();
        assert!(seen.starts_with("POST /v1/chat/completions ") && seen.contains("Bearer sk-secret"), "{seen}");
        let body: Value = serde_json::from_str(seen.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!((&body["messages"][0]["content"], &body["messages"][1]["content"]), (&json!("rules"), &json!("text")));
    }

    #[test]
    fn more_fields_go_into_the_request() {
        let (s, seen) = serve("200 OK", r#"{"choices":[{"message":{"content":"Hi"}}]}"#);
        ask_with("custom", &s, "", "rules", "text", &json!({ "temperature": 0 }), Duration::from_secs(5)).unwrap();
        let seen = seen.join().unwrap();
        let body: Value = serde_json::from_str(seen.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!((&body["temperature"], &body["model"]), (&json!(0), &json!("m")));
    }

    #[test]
    fn claude_format() {
        let (s, seen) = serve("200 OK", r#"{"stop_reason":"end_turn","content":[{"type":"thinking","thinking":""},{"type":"text","text":"Hi"}]}"#);
        assert_eq!(ask_once(CLAUDE, &s).unwrap(), "Hi");
        let seen = seen.join().unwrap().to_lowercase();
        assert!(seen.starts_with("post /v1/messages ") && seen.contains("x-api-key: sk-secret") && seen.contains("anthropic-version") && !seen.contains("bearer"), "{seen}");
        let (s, _seen) = serve("200 OK", r#"{"stop_reason":"max_tokens","content":[{"type":"text","text":"Hal"}]}"#);
        assert_eq!(ask_once(CLAUDE, &s).unwrap_err(), CUT);
    }

    #[test]
    fn model_lists() {
        let (s, seen) = serve("200 OK", r#"{"data":[{"id":"models/b"},{"id":"A"}]}"#);
        assert_eq!(models("custom", &s, "").unwrap(), ["A", "b"]);
        assert!(!seen.join().unwrap().to_lowercase().contains("authorization"));
        let (s, _seen) = serve("200 OK", r#"[{"id":"x"}]"#);
        assert_eq!(models("together", &s, "k").unwrap(), ["x"]);
    }

    #[test]
    fn errors_are_plain_and_hide_the_key() {
        for (status, body, want) in [
            ("401 No", r#"{"error":{"message":"bad key sk-secret"}}"#, "did not accept the API key"),
            ("302 Found", "", "another address"),
            ("400 Bad", r#"{"error":{"message":"no sk-secret here"}}"#, "(code 400): no (key) here"),
            ("404 No", r#"{"detail":"no such model"}"#, "no such model"),
            ("200 OK", "<html>", "not as an AI service does"),
            ("200 OK", r#"{"choices":[{"message":{"content":""}}]}"#, "empty answer"),
            ("200 OK", r#"{"choices":[{"finish_reason":"length","message":{"content":"x"}}]}"#, "cut off"),
        ] {
            let (s, _seen) = serve(status, body);
            let e = ask_once("custom", &s).unwrap_err();
            assert!(e.contains(want) && !e.contains("sk-secret"), "{status}: {e}");
        }
        let nobody = Server { address: "http://127.0.0.1:1/v1".into(), model: "m".into() };
        assert!(ask_once("custom", &nobody).unwrap_err().contains("Nothing answers"));
        let s = Server { model: "m".into(), ..Setup::default().server("openai") };
        assert!(ask("openai", &s, " ", "", "", Duration::from_secs(1)).unwrap_err().contains("No API key"));
    }

    #[test]
    fn addresses() {
        for (typed, want) in [
            ("http://192.168.1.20:8888", "http://192.168.1.20:8888/v1"),
            (" https://a.example/openai/v1/chat/completions ", "https://a.example/openai/v1"),
            ("http://nas:8000/v1/", "http://nas:8000/v1"),
            ("HTTP://[::1]:80/api", "http://[::1]:80/api"),
        ] {
            assert_eq!(check_address(typed).unwrap(), want);
        }
        for bad in ["192.168.1.20:8888", "http://example.com/v1", "http://8.8.8.8/v1", "http://127.0.0.1.evil.com", "http://134744072", "http://0x08080808", "https://u:p@a.b/v1", "https://a.b/v1?key=1", "ftp://nas/", "https://"] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
        assert!(on_this_computer("http://127.0.0.1:8888/v1") && !on_this_computer("http://192.168.1.20/v1"));
        assert!(on_home_network("http://192.168.1.20:8888/v1") && !on_home_network("https://api.openai.com/v1"));
        for p in PROVIDERS.iter().filter(|p| !p.address.is_empty()) {
            assert_eq!(check_address(p.address).unwrap(), p.address);
        }
    }

    /// Needs the internet, sends no key: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn real_list() {
        let list = models("custom", &Server { address: "https://openrouter.ai/api/v1".into(), model: String::new() }, "").unwrap();
        assert!(list.len() > 5, "{list:?}");
    }
}
