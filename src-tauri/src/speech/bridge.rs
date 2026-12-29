use serde::Deserialize;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::io::Read;
#[cfg(target_os = "windows")]
use windows::core::BOOL;
#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{HWND, LPARAM};
#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, ShowWindow, SW_HIDE,
};
use std::net::TcpStream;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tiny_http::{Header, Method, Response, Server, StatusCode};

pub const BRIDGE_TITLE: &str = "Voice Type Speech Bridge";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeEvent {
    Interim(String),
    Final(String),
    Stopped,
    Error(String),
}

pub struct BridgeServer {
    shutdown: Arc<AtomicBool>,
    stop_signal: Arc<AtomicBool>,
    events: Receiver<BridgeEvent>,
    thread: Option<JoinHandle<()>>,
    child: Option<Child>,
    port: u16,
}

impl BridgeServer {
    pub fn start(language: &str, launch_browser: bool, microphone: &str) -> Result<Self, String> {
        Self::start_on(47832, 47840, language, launch_browser, microphone)
    }

    pub fn start_on(
        first: u16,
        last: u16,
        language: &str,
        launch_browser: bool,
        microphone: &str,
    ) -> Result<Self, String> {
        let (server, port) = bind_server(first, last)?;
        let addr = format!("127.0.0.1:{port}");
        let shutdown = Arc::new(AtomicBool::new(false));
        let stop_signal = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let shutdown_thread = shutdown.clone();
        let signal_thread = stop_signal.clone();
        let html_lang = sanitize_lang(language);
        let thread = thread::spawn(move || serve(server, shutdown_thread, signal_thread, tx, html_lang));
        let child = if launch_browser {
            Some(launch_hidden_browser(&addr, language, port, microphone)?)
        } else {
            None
        };
        Ok(Self {
            shutdown,
            stop_signal,
            events: rx,
            thread: Some(thread),
            child,
            port,
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn try_recv(&self) -> Option<BridgeEvent> {
        self.events.try_recv().ok()
    }

    /// Ask the hidden page to call `rec.stop()` without closing the server yet.
    pub fn begin_stop(&self) {
        self.stop_signal.store(true, Ordering::Relaxed);
    }

    pub fn request_stop(&mut self) {
        self.stop_signal.store(true, Ordering::Relaxed);
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
        }
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

impl Drop for BridgeServer {
    fn drop(&mut self) {
        self.request_stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.wait();
        }
    }
}

fn bind_server(first: u16, last: u16) -> Result<(Server, u16), String> {
    let mut ports: Vec<u16> = Vec::new();
    if first == 0 {
        ports.push(0);
    } else {
        ports.extend(first..=last);
    }
    for port in ports {
        let address = format!("127.0.0.1:{port}");
        if let Ok(server) = Server::http(&address) {
            let actual = server
                .server_addr()
                .to_ip()
                .map(|addr| addr.port())
                .unwrap_or(port);
            return Ok((server, actual));
        }
    }
    Err("Could not start the local voice bridge.".into())
}

fn serve(
    server: Server,
    shutdown: Arc<AtomicBool>,
    stop_signal: Arc<AtomicBool>,
    tx: Sender<BridgeEvent>,
    language: String,
) {
    while !shutdown.load(Ordering::Relaxed) {
        let mut request = match server.recv_timeout(Duration::from_millis(200)) {
            Ok(Some(request)) => request,
            Ok(None) | Err(_) => continue,
        };
        let url = request.url().to_string();
        let method = request.method().clone();
        let path = url.split('?').next().unwrap_or("/");
        let result = match (&method, path) {
            (&Method::Get, "/") => {
                let html = bridge_html(&language);
                request.respond(html_response(html))
            }
            (&Method::Get, "/state") => {
                let stopping = stop_signal.load(Ordering::Relaxed) || shutdown.load(Ordering::Relaxed);
                let body = if stopping {
                    r#"{"stop":true}"#
                } else {
                    r#"{"stop":false}"#
                };
                request.respond(json_response(body))
            }
            (&Method::Post, "/phrase") => {
                let body = read_limited(request.as_reader(), 1_000_000);
                if let Some(phrase) = parse_phrase(&body) {
                    let event = if phrase.is_final {
                        BridgeEvent::Final(phrase.text)
                    } else {
                        BridgeEvent::Interim(phrase.text)
                    };
                    let _ = tx.send(event);
                }
                request.respond(json_response(r#"{"ok":true}"#))
            }
            (&Method::Post, "/stopped") => {
                let _ = tx.send(BridgeEvent::Stopped);
                request.respond(json_response(r#"{"ok":true}"#))
            }
            (&Method::Post, "/error") => {
                let body = read_limited(request.as_reader(), 16_384);
                if let Some(error) = parse_error(&body) {
                    let _ = tx.send(BridgeEvent::Error(error));
                }
                request.respond(json_response(r#"{"ok":true}"#))
            }
            _ => request.respond(Response::empty(StatusCode(404))),
        };
        let _ = result;
    }
}

#[derive(Debug, Deserialize)]
struct PhraseBody {
    text: String,
    #[serde(rename = "final")]
    is_final: bool,
}

fn parse_phrase(body: &str) -> Option<PhraseBody> {
    serde_json::from_str(body).ok()
}

#[derive(Debug, Deserialize)]
struct ErrorBody {
    error: String,
}

pub fn parse_error(body: &str) -> Option<String> {
    let parsed: ErrorBody = serde_json::from_str(body).ok()?;
    let error = parsed.error.trim();
    if error.is_empty() {
        None
    } else {
        Some(error.chars().take(180).collect())
    }
}

fn read_limited(reader: &mut dyn Read, max: usize) -> String {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    while buffer.len() < max {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                let room = max - buffer.len();
                buffer.extend_from_slice(&chunk[..count.min(room)]);
            }
        }
    }
    String::from_utf8_lossy(&buffer).into_owned()
}

fn html_response(body: String) -> Response<std::io::Cursor<Vec<u8>>> {
    let bytes = body.into_bytes();
    let header = Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
        .expect("content type");
    Response::from_data(bytes).with_header(header)
}

fn json_response(body: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    let header = Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).expect("json type");
    Response::from_data(body.as_bytes().to_vec()).with_header(header)
}

fn encode_query(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub fn sanitize_lang(language: &str) -> String {
    language
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
        .take(32)
        .collect()
}

pub fn bridge_html(language: &str) -> String {
    let safe = sanitize_lang(language);
    format!(
        r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<title>{title}</title>
</head>
<body>
<script>
  const SpeechRec = window.SpeechRecognition || window.webkitSpeechRecognition;
  let rec = null;
  let manualStop = false;
  let stopPosted = false;
  let queue = Promise.resolve();
  function post(path, obj) {{
    queue = queue.then(() => fetch(path, {{
      method: "POST",
      headers: {{ "Content-Type": "application/json" }},
      body: JSON.stringify(obj || {{}})
    }}).catch(() => {{}}));
    return queue;
  }}
  function finishStop() {{
    if (stopPosted) return;
    stopPosted = true;
    post("/stopped", {{}}).then(() => {{ setTimeout(() => window.close(), 120); }});
  }}
  function stopNow() {{
    if (manualStop) return;
    manualStop = true;
    if (!rec) {{ finishStop(); return; }}
    let ended = false;
    const done = () => {{
      if (ended) return;
      ended = true;
      finishStop();
    }};
    rec.onend = () => {{ done(); }};
    try {{ rec.stop(); }} catch (e) {{ done(); }}
    setTimeout(done, 900);
  }}
  setInterval(() => {{
    if (manualStop) return;
    fetch("/state").then(r => r.json()).then(d => {{
      if (d && d.stop) stopNow();
    }}).catch(() => {{}});
  }}, 80);
  window.addEventListener("beforeunload", () => {{ post("/stopped", {{}}); }});
  const micName = new URLSearchParams(location.search).get("mic") || "";
  async function preferMic() {{
    if (!micName || !navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) return;
    try {{
      const probe = await navigator.mediaDevices.getUserMedia({{ audio: true }});
      probe.getTracks().forEach((track) => track.stop());
      const devices = await navigator.mediaDevices.enumerateDevices();
      const match = devices.find((item) => item.kind === "audioinput" && item.label === micName);
      if (!match) return;
      const chosen = await navigator.mediaDevices.getUserMedia({{ audio: {{ deviceId: {{ exact: match.deviceId }} }} }});
      chosen.getTracks().forEach((track) => track.stop());
    }} catch (e) {{
      post("/error", {{ error: "audio-capture" }});
    }}
  }}
  function startRecognition() {{
    rec = new SpeechRec();
    rec.lang = "{lang}";
    rec.continuous = true;
    rec.interimResults = true;
    rec.maxAlternatives = 1;
    rec.onresult = (ev) => {{
      let finalBatch = "";
      let interim = "";
      for (let i = ev.resultIndex; i < ev.results.length; i++) {{
        const t = ev.results[i][0].transcript;
        if (ev.results[i].isFinal) finalBatch += (finalBatch ? " " : "") + t.trim();
        else interim += t;
      }}
      if (finalBatch) post("/phrase", {{ text: finalBatch, final: true }});
      if (interim) post("/phrase", {{ text: interim, final: false }});
    }};
    rec.onerror = (ev) => {{
      post("/error", {{ error: (ev && ev.error) || "unknown" }});
    }};
    rec.onend = () => {{
      if (!manualStop) setTimeout(() => {{ if (!manualStop) {{ try {{ rec.start(); }} catch (e) {{}} }} }}, 50);
    }};
    try {{ rec.start(); }} catch (e) {{ post("/error", {{ error: "start-failed" }}); }}
  }}
  if (SpeechRec) {{
    preferMic().finally(startRecognition);
  }} else {{
    post("/error", {{ error: "speech-recognition-unavailable" }});
  }}
</script>
</body>
</html>"#,
        title = BRIDGE_TITLE,
        lang = safe
    )
}

pub fn bridge_profile_dir() -> std::path::PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("VoiceTyper")
        .join("bridge-profile")
}

/// Merge microphone permission and the chosen capture device into Chrome preferences.
/// Invalid existing JSON is replaced with a fresh object so the file stays valid.
pub fn merge_bridge_preferences(existing: &str, port: u16, device_name: &str) -> String {
    let mut root = serde_json::from_str::<serde_json::Value>(existing).unwrap_or_else(|_| serde_json::json!({}));
    if !root.is_object() {
        root = serde_json::json!({});
    }
    set_pref(
        &mut root,
        &["profile", "default_content_setting_values", "media_stream_mic"],
        serde_json::json!(1),
    );
    for origin in [
        format!("http://127.0.0.1:{port}:*,*"),
        format!("http://127.0.0.1:{port},*"),
        format!("http://localhost:{port}:*,*"),
        format!("http://localhost:{port},*"),
    ] {
        set_pref(
            &mut root,
            &[
                "profile",
                "content_settings",
                "exceptions",
                "media_stream_mic",
                &origin,
                "setting",
            ],
            serde_json::json!(1),
        );
    }
    let device = device_name.trim();
    if !device.is_empty() {
        set_pref(
            &mut root,
            &["media", "default_audio_capture_device"],
            serde_json::json!(device),
        );
    }
    serde_json::to_string_pretty(&root).unwrap_or_else(|_| "{}".into())
}

fn set_pref(root: &mut serde_json::Value, path: &[&str], value: serde_json::Value) {
    let mut cursor = root;
    for (index, key) in path.iter().enumerate() {
        if index + 1 == path.len() {
            if let Some(object) = cursor.as_object_mut() {
                object.insert((*key).to_string(), value);
            }
            return;
        }
        if !cursor.get(*key).map(|child| child.is_object()).unwrap_or(false) {
            if let Some(object) = cursor.as_object_mut() {
                object.insert((*key).to_string(), serde_json::json!({}));
            }
        }
        let Some(next) = cursor.get_mut(*key) else {
            return;
        };
        cursor = next;
    }
}

fn prepare_bridge_profile(port: u16, microphone: &str) -> Result<std::path::PathBuf, String> {
    let profile = bridge_profile_dir();
    let default_dir = profile.join("Default");
    std::fs::create_dir_all(&default_dir)
        .map_err(|err| format!("Could not create the speech bridge profile: {err}"))?;
    let prefs = default_dir.join("Preferences");
    let existing = std::fs::read_to_string(&prefs).unwrap_or_default();
    let merged = merge_bridge_preferences(&existing, port, microphone);
    std::fs::write(&prefs, merged)
        .map_err(|err| format!("Could not update the speech bridge profile: {err}"))?;
    Ok(profile)
}

fn launch_hidden_browser(addr: &str, language: &str, port: u16, microphone: &str) -> Result<Child, String> {
    let browser = crate::speech::browser::find_browser()
        .ok_or_else(|| "Google Chrome or Microsoft Edge is required for multilingual voice typing.".to_string())?;
    let profile = prepare_bridge_profile(port, microphone)?;
    let mut url = format!("http://{addr}/?lang={}", sanitize_lang(language));
    let device = microphone.trim();
    if !device.is_empty() {
        url.push_str("&mic=");
        url.push_str(&encode_query(device));
    }
    let mut command = Command::new(browser);
    command
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(format!("--app={url}"))
        .arg("--window-position=-32000,-32000")
        .arg("--window-size=10,10")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--use-fake-ui-for-media-stream")
        .arg("--autoplay-policy=no-user-gesture-required")
        .arg("--disable-background-timer-throttling");
    #[cfg(target_os = "windows")]
    {
        command.creation_flags(0x08000000);
    }
    let child = command
        .spawn()
        .map_err(|err| format!("Could not open the speech browser: {err}"))?;
    #[cfg(target_os = "windows")]
    hide_bridge_window();
    Ok(child)
}

#[cfg(target_os = "windows")]
fn hide_bridge_window() {
    thread::spawn(|| {
        for _ in 0..40 {
            unsafe {
                let _ = EnumWindows(Some(hide_enum), LPARAM(0));
            }
            thread::sleep(Duration::from_millis(50));
        }
    });
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn hide_enum(hwnd: HWND, _lparam: LPARAM) -> BOOL {
    let mut buffer = [0u16; 256];
    let count = GetWindowTextW(hwnd, &mut buffer);
    if count > 0 {
        let title = String::from_utf16_lossy(&buffer[..count as usize]);
        if title.contains(BRIDGE_TITLE) {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
    BOOL(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn html_sets_the_language_and_strips_markup() {
        let html = bridge_html("en-IN");
        assert!(html.contains("rec.lang = \"en-IN\""));
        assert!(html.contains(BRIDGE_TITLE));
        let hostile = bridge_html("en\"><script>");
        assert!(hostile.contains("rec.lang = \"enscript\""));
        assert!(!hostile.contains("rec.lang = \"en\""));
        assert!(html.contains("rec.onerror"));
        assert!(html.contains("/error"));
        assert!(html.contains("}, 80);"));
        assert!(html.contains("rec.onend"));
        assert!(html.contains("900"));
    }

    #[test]
    fn begin_stop_asks_the_page_to_stop_without_closing_the_server() {
        let server = BridgeServer::start_on(0, 0, "en-US", false, "").expect("bridge");
        let port = server.port();
        server.begin_stop();
        let state = http_get(port, "/state");
        assert!(state.contains("\"stop\":true") || state.contains("true"));
        let response = http_post(port, "/phrase", r#"{"text":"still open","final":true}"#);
        assert!(response.contains("200") || response.contains("ok"));
        let mut found = None;
        for _ in 0..30 {
            if let Some(event) = server.try_recv() {
                found = Some(event);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(found, Some(BridgeEvent::Final("still open".into())));
    }

    #[test]
    fn bridge_preferences_keep_existing_keys_and_allow_the_microphone() {
        let merged = merge_bridge_preferences(
            r#"{"profile":{"name":"Voice"},"bookmark_bar":{"show":false}}"#,
            47832,
            "USB Microphone",
        );
        let value: serde_json::Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(value["profile"]["name"], "Voice");
        assert_eq!(value["bookmark_bar"]["show"], false);
        assert_eq!(
            value["profile"]["content_settings"]["exceptions"]["media_stream_mic"]["http://127.0.0.1:47832:*,*"]["setting"],
            1
        );
        assert_eq!(value["media"]["default_audio_capture_device"], "USB Microphone");
        let recovered = merge_bridge_preferences("not-json", 47833, "");
        let value: serde_json::Value = serde_json::from_str(&recovered).unwrap();
        assert_eq!(
            value["profile"]["content_settings"]["exceptions"]["media_stream_mic"]["http://127.0.0.1:47833:*,*"]["setting"],
            1
        );
        assert!(value.get("media").is_none());
    }

    #[test]
    fn parses_bridge_errors() {
        assert_eq!(parse_error(r#"{"error":"not-allowed"}"#).as_deref(), Some("not-allowed"));
        assert_eq!(parse_error(r#"{"error":"  "}"#), None);
        assert_eq!(parse_error("nope"), None);
    }

    #[test]
    fn posts_a_final_phrase_to_the_local_bridge() {
        let server = BridgeServer::start_on(0, 0, "en-US", false, "").expect("bridge");
        let port = server.port();
        let body = r#"{"text":"hello world","final":true}"#;
        let response = http_post(port, "/phrase", body);
        assert!(response.contains("200") || response.contains("ok"));
        let mut found = None;
        for _ in 0..30 {
            if let Some(event) = server.try_recv() {
                found = Some(event);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(found, Some(BridgeEvent::Final("hello world".into())));
        let state = http_get(port, "/state");
        assert!(state.contains("false"));

        let response = http_post(port, "/error", r#"{"error":"audio-capture"}"#);
        assert!(response.contains("200") || response.contains("ok"));
        let mut found = None;
        for _ in 0..30 {
            if let Some(event) = server.try_recv() {
                found = Some(event);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(found, Some(BridgeEvent::Error("audio-capture".into())));
    }

    fn http_get(port: u16, path: &str) -> String {
        http(port, &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"))
    }

    fn http_post(port: u16, path: &str, body: &str) -> String {
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        http(port, &request)
    }

    fn http(port: u16, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut buffer = String::new();
        let _ = stream.read_to_string(&mut buffer);
        buffer
    }
}
