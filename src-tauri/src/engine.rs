use crate::ask;
use crate::audio::{AudioDucker, MicCapture, MicMeter};
use crate::config::AppConfig;
use crate::hotkey::{ActiveBindings, DictationCommand};
use crate::lists;
use crate::platform::{self, TargetState};
use crate::rambler;
use crate::s1_mini;
use crate::services::{self, Choice, Use};
use crate::speech::{
    engine_kind, engine_note, listening_status, speech_language_tag, transcribe_local,
    transcribe_online, BridgeEvent, BridgeServer, EngineKind, OfflineRecognizer,
};
use ai_providers::Server;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    Hold,
    HandsFree,
    Toggle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionOp {
    Begin(Gesture),
    Promote(Gesture),
    Arm,
    Abort,
    Finish,
    Ignore,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    Status(String),
    Listening { active: bool, mode: String },
    Transcript {
        text: String,
        is_final: bool,
        cancelled: bool,
    },
    MicLevel(f32),
    /// The key was released: recording ends and the speech server starts.
    Transcribing,
    HudNote(String),
    HudEnd { flash: Option<String> },
    Failed(String),
}

pub fn bindings_from(config: &AppConfig) -> ActiveBindings {
    ActiveBindings {
        global: config.global_hotkey,
        single: config.single_tap_hotkey,
        timing: config.timing(),
    }
}

pub fn op_for(listening: bool, command: DictationCommand) -> SessionOp {
    match command {
        DictationCommand::StartHold => SessionOp::Begin(Gesture::Hold),
        DictationCommand::ToggleOn => SessionOp::Begin(Gesture::Toggle),
        DictationCommand::StartHandsFree if listening => SessionOp::Promote(Gesture::HandsFree),
        DictationCommand::StartHandsFree => SessionOp::Begin(Gesture::HandsFree),
        DictationCommand::ArmDoubleTap if listening => SessionOp::Arm,
        DictationCommand::ArmDoubleTap => SessionOp::Ignore,
        DictationCommand::CancelShortPress if listening => SessionOp::Abort,
        DictationCommand::CancelShortPress => SessionOp::Ignore,
        DictationCommand::CommitHold | DictationCommand::StopHandsFree | DictationCommand::ToggleOff
            if listening =>
        {
            SessionOp::Finish
        }
        DictationCommand::CommitHold
        | DictationCommand::StopHandsFree
        | DictationCommand::ToggleOff => SessionOp::Ignore,
    }
}

pub fn mode_label(gesture: Gesture) -> &'static str {
    match gesture {
        Gesture::Hold => "hold",
        Gesture::HandsFree => "hands-free",
        Gesture::Toggle => "toggle",
    }
}

/// The model that cleans up, if the user chose one and it is set up.
#[derive(Clone)]
enum Polish {
    None,
    S1Mini(s1_mini::Settings),
    Ask(ask::Settings),
}

impl Polish {
    fn from(config: &AppConfig) -> Result<Self, String> {
        let choice = &config.cleanup;
        let service = choice.service();
        services::ready(Use::Cleanup, choice)?;
        if matches!(service, services::OFF | services::RULES) {
            return Ok(Self::None);
        }
        let mut server = choice.server(Use::Cleanup, service);
        server.address = ai_providers::check_address(&server.address)?;
        let key = choice.key(service).to_string();
        Ok(if service == services::S1_MINI {
            Self::S1Mini(s1_mini::Settings { endpoint: server.address, api_key: key })
        } else {
            Self::Ask(ask::Settings { service: service.into(), server, key, limit: Duration::from_secs(config.cleanup_timeout_secs) })
        })
    }
}

/// Loads a local cleanup model at startup and after a change in Settings.
pub fn warm_up(config: &AppConfig) {
    if let Ok(Polish::Ask(settings)) = Polish::from(config) {
        std::thread::spawn(move || ask::warm_up(&settings));
    }
}

/// Computer-made speech that says "This is a test."
const TEST_SPEECH: &[u8] = include_bytes!("../assets/test-speech.wav");
const TEST_TEXT: &str = "um so this is a uh test";

/// Does the chosen service's real job once, with a built-in sample.
pub fn test(for_: Use, config: &AppConfig) -> Result<String, String> {
    let started = Instant::now();
    let done = |text: &str| format!("Works, {:.1} seconds: “{text}”", started.elapsed().as_secs_f32());
    if for_ == Use::Speech {
        let server = speech_server(&config.speech)?;
        let service = config.speech.service();
        let key = config.speech.key(service);
        return match engine_kind(service) {
            EngineKind::Bridge if crate::speech::find_browser().is_none() => Err("Chrome or Edge was not found".into()),
            EngineKind::Bridge => Ok("The browser is there. Dictate something to try it.".into()),
            EngineKind::Offline => Ok("Dictate something to try it.".into()),
            EngineKind::Local => transcribe_local(&server.address, &server.model, key, "en-US", TEST_SPEECH).map(|text| done(&text)),
            EngineKind::Online => transcribe_online(service, &server, key, "en-US", TEST_SPEECH).map(|text| done(&text)),
        };
    }
    let changed = |reason: &str| format!("The built-in rules would be used: {reason}.");
    match Polish::from(config)? {
        Polish::None => Ok(done(&if config.cleanup.service() == services::OFF { TEST_TEXT.into() } else { rambler::clean(TEST_TEXT) })),
        Polish::S1Mini(settings) => {
            let rules = rambler::clean(TEST_TEXT);
            let ask = || s1_mini::clean(&settings, TEST_TEXT, &rules, s1_mini::BUDGET);
            // After a pause the server is slow once. A dictation wakes it while the user talks.
            ask().or_else(|reason| if reason == "too slow" { ask() } else { Err(reason) }).map(|text| done(&text)).map_err(changed)
        }
        Polish::Ask(settings) => {
            let text = ask::request(&settings, TEST_TEXT)?;
            crate::fidelity::check(TEST_TEXT, &text).map_err(changed)?;
            Ok(done(&text))
        }
    }
}

/// The server for speech, checked and with its usual address filled in.
fn speech_server(choice: &Choice) -> Result<Server, String> {
    services::ready(Use::Speech, choice)?;
    let mut server = choice.server(Use::Speech, choice.service());
    if !server.address.is_empty() {
        server.address = ai_providers::check_address(&server.address)?;
    }
    Ok(server)
}

struct Session {
    kind: EngineKind,
    service: String,
    gesture: Gesture,
    language: String,
    cleanup: bool,
    auto_insert: bool,
    bridge: Option<BridgeServer>,
    mic: Option<MicCapture>,
    meter: Option<MicMeter>,
    offline: Option<OfflineRecognizer>,
    // Held so other apps stay quiet until the session is dropped.
    #[allow(dead_code)]
    duck: Option<AudioDucker>,
    committed: String,
    interim: String,
    inserted_offline: String,
    polish: Polish,
    server: Server,
    key: String,
}

pub struct Runtime<F> {
    config: Arc<Mutex<AppConfig>>,
    targets: Arc<Mutex<TargetState>>,
    emit: F,
    session: Option<Session>,
    last_level: Instant,
}

impl<F> Runtime<F>
where
    F: Fn(EngineEvent),
{
    pub fn new(config: Arc<Mutex<AppConfig>>, targets: Arc<Mutex<TargetState>>, emit: F) -> Self {
        Self {
            config,
            targets,
            emit,
            session: None,
            last_level: Instant::now(),
        }
    }

    pub fn handle(&mut self, command: DictationCommand) {
        match op_for(self.session.is_some(), command) {
            SessionOp::Begin(gesture) => self.begin(gesture),
            SessionOp::Promote(gesture) => self.promote(gesture),
            SessionOp::Arm => self.arm(),
            SessionOp::Abort => self.abort(),
            SessionOp::Finish => self.finish(),
            SessionOp::Ignore => {}
        }
    }

    pub fn tick(&mut self) {
        self.poll_bridge();
        self.poll_offline();
        self.emit_level();
    }

    fn begin(&mut self, gesture: Gesture) {
        if self.session.is_some() {
            self.finish();
        }
        let began = Instant::now();
        let config = self.config.lock().unwrap_or_else(|err| err.into_inner()).clone();
        self.capture_target();
        let service = config.speech.service().to_string();
        let kind = engine_kind(&service);
        let server = match speech_server(&config.speech) {
            Ok(_) if kind == EngineKind::Bridge && crate::speech::find_browser().is_none() => {
                Err("Chrome or Edge was not found. Choose another speech service in Settings.".to_string())
            }
            other => other,
        };
        let server = match server {
            Ok(server) => server,
            Err(err) => return self.not_started(gesture, err),
        };
        let mut duck_failed = false;
        let duck = if config.lower_other_app_audio {
            match AudioDucker::duck_others() {
                Ok(ducker) => Some(ducker),
                Err(_) => {
                    duck_failed = true;
                    None
                }
            }
        } else {
            None
        };
        let language = config.voice_language.clone();
        let device = config.microphone_device.clone();
        let device_ref = if device.is_empty() {
            None
        } else {
            Some(device.as_str())
        };
        let before_mic = began.elapsed().as_millis();
        let started = match kind {
            EngineKind::Bridge => {
                BridgeServer::start(&speech_language_tag(&language), true, &device).map(|bridge| {
                    SessionParts {
                        bridge: Some(bridge),
                        mic: None,
                        meter: Some(MicMeter::start(device_ref)),
                        offline: None,
                        opened: None,
                    }
                })
            }
            EngineKind::Local | EngineKind::Online => MicCapture::start(device_ref).map(|mic| {
                let opened = mic.opened_device().to_string();
                SessionParts {
                    bridge: None,
                    mic: Some(mic),
                    meter: None,
                    offline: None,
                    opened: Some(opened),
                }
            }),
            EngineKind::Offline => {
                OfflineRecognizer::start(&language, config.cleanup.service() != services::OFF).map(|offline| {
                    SessionParts {
                        bridge: None,
                        mic: None,
                        meter: Some(MicMeter::start(device_ref)),
                        offline: Some(offline),
                        opened: None,
                    }
                })
            }
        };
        let parts = match started {
            Ok(parts) => parts,
            Err(err) => {
                drop(duck);
                return self.not_started(gesture, err);
            }
        };
        let (polish, polish_note) = match Polish::from(&config) {
            Ok(polish) => (polish, None),
            Err(err) => (Polish::None, Some(err)),
        };
        let opened = parts.opened.clone();
        crate::log::info(format!(
            "engine start {:?} {:?}, {} ms ({before_mic} ms before the microphone)",
            kind,
            gesture,
            began.elapsed().as_millis()
        ));
        self.session = Some(Session {
            kind,
            service: service.clone(),
            gesture,
            language: language.clone(),
            cleanup: config.cleanup.service() != services::OFF,
            auto_insert: config.auto_insert_into_app,
            bridge: parts.bridge,
            mic: parts.mic,
            meter: parts.meter,
            offline: parts.offline,
            duck,
            committed: String::new(),
            interim: String::new(),
            inserted_offline: String::new(),
            polish,
            server,
            key: config.speech.key(&service).into(),
        });
        if let Some(session) = self.session.as_ref().filter(|session| session.kind == EngineKind::Local) {
            crate::speech::preload(&session.server.address, &session.server.model, &session.key);
        }
        if let Some(settings) = self.session.as_ref().and_then(s1_mini_for) {
            s1_mini::prepare(settings.clone());
        }
        let mut status = listening_status(&language, &service, mode_label(gesture));
        if let Some(note) = polish_note {
            crate::log::info("cleanup is not set up, so the rules are used");
            status = format!("{status} {note}. Until then the built-in rules clean up.");
        }
        if let Some(opened) = opened {
            if !device.is_empty() && opened != device {
                status = format!("{status} Using {opened}.");
            }
        }
        if duck_failed {
            status = format!("{status} Couldn't lower other app audio.");
        }
        self.listening(true, mode_label(gesture));
        self.status(status);
    }

    fn not_started(&mut self, gesture: Gesture, err: String) {
        self.session = None;
        self.set_listening(false);
        crate::log::warn(format!("engine start failed: {err}"));
        self.status(err.clone());
        self.listening(false, mode_label(gesture));
        (self.emit)(EngineEvent::Failed(err.clone()));
        self.hud_end(Some(err));
    }

    fn promote(&mut self, gesture: Gesture) {
        let info = self.session.as_mut().map(|session| {
            session.gesture = gesture;
            (session.language.clone(), session.service.clone())
        });
        let Some((language, service)) = info else {
            return;
        };
        self.listening(true, mode_label(gesture));
        self.status(listening_status(&language, &service, mode_label(gesture)));
    }

    fn arm(&mut self) {
        let info = self.session.as_ref().map(|session| (session.language.clone(), engine_note(&session.service)));
        let Some((language, engine)) = info else {
            return;
        };
        self.status(format!(
            "Listening ({language}{engine}) — tap again for hands-free"
        ));
    }

    fn abort(&mut self) {
        self.session = None;
        self.set_listening(false);
        self.listening(false, "idle");
        (self.emit)(EngineEvent::Transcript {
            text: String::new(),
            is_final: false,
            cancelled: true,
        });
        (self.emit)(EngineEvent::MicLevel(0.0));
        self.status("Ready");
        self.hud_end(None);
    }

    fn finish(&mut self) {
        let Some(mut session) = self.session.take() else {
            return;
        };
        // Sent before any server work, so the user sees the release was noticed.
        (self.emit)(EngineEvent::Transcribing);
        if whole(session.kind) {
            self.status("Transcribing…");
        }
        let mut outcome = match session.kind {
            EngineKind::Bridge => finish_bridge(&mut session),
            EngineKind::Offline => finish_offline(&mut session),
            EngineKind::Local | EngineKind::Online => finish_recording(&mut session),
        };
        // These two type as you talk, except when a model cleans up the whole text.
        if holds(&session) && !whole(session.kind) {
            if let Ok(finished) = outcome.as_mut() {
                self.status("Cleaning up…");
                let rules = lists::layout(&finished.text);
                finished.text = polished(&session, &finished.text, rules);
                finished.insert = (session.auto_insert && !finished.text.trim().is_empty()).then(|| finished.text.clone());
            }
        }
        drop(session);
        self.set_listening(false);
        self.listening(false, "idle");
        (self.emit)(EngineEvent::MicLevel(0.0));
        match outcome {
            Ok(Finished { text, insert }) => {
                crate::log::info(format!("engine finish ok chars={}", text.chars().count()));
                let mut paste_error = None;
                if let Some(extra) = insert {
                    if let Err(err) = self.type_into_app(&extra) {
                        paste_error = Some(err);
                    }
                }
                let inserted = !text.trim().is_empty();
                (self.emit)(EngineEvent::Transcript {
                    text,
                    is_final: true,
                    cancelled: false,
                });
                if let Some(err) = paste_error {
                    self.status(err.clone());
                    (self.emit)(EngineEvent::Failed(err.clone()));
                    self.hud_end(Some(err));
                } else {
                    self.status("Ready");
                    self.hud_end(inserted.then(|| INSERTED.to_string()));
                }
            }
            Err(err) => {
                crate::log::warn(format!("engine finish error: {}", without_server_words(&err)));
                (self.emit)(EngineEvent::Transcript {
                    text: String::new(),
                    is_final: false,
                    cancelled: true,
                });
                self.status(err.clone());
                (self.emit)(EngineEvent::Failed(err.clone()));
                self.hud_end(Some(err));
            }
        }
        self.session = None;
        self.set_listening(false);
    }

    fn recover_idle(&mut self, reason: &str) {
        crate::log::warn(format!("engine recovered to idle: {reason}"));
        self.session = None;
        self.set_listening(false);
        self.listening(false, "idle");
        (self.emit)(EngineEvent::MicLevel(0.0));
        self.status("Ready");
        self.hud_end(None);
    }

    #[cfg(test)]
    fn is_idle(&self) -> bool {
        self.session.is_none()
    }

    fn poll_bridge(&mut self) {
        let events = {
            let Some(session) = self.session.as_ref() else {
                return;
            };
            let Some(bridge) = session.bridge.as_ref() else {
                return;
            };
            let mut events = Vec::new();
            while let Some(event) = bridge.try_recv() {
                events.push(event);
            }
            events
        };
        if events.is_empty() {
            return;
        }
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let cleanup = session.cleanup;
        let auto_insert = session.auto_insert && !holds(session);
        let mut inserts = Vec::new();
        let mut notes = Vec::new();
        let mut fatal = None;
        for event in events {
            match event {
                BridgeEvent::Interim(text) => session.interim = text,
                BridgeEvent::Final(text) => {
                    let cleaned = rambler::apply(cleanup, &text);
                    if !cleaned.is_empty() {
                        if !session.committed.is_empty() {
                            session.committed.push(' ');
                        }
                        session.committed.push_str(&cleaned);
                        if auto_insert {
                            inserts.push(format!("{cleaned} "));
                        }
                    }
                    session.interim.clear();
                }
                BridgeEvent::Stopped => {}
                BridgeEvent::Error(code) => {
                    let message = bridge_error_message(&code);
                    if bridge_error_is_fatal(&code) {
                        fatal = Some(message);
                    } else {
                        notes.push(message);
                    }
                }
            }
        }
        let display = session_display(session);
        let _ = session;
        (self.emit)(EngineEvent::Transcript {
            text: display,
            is_final: false,
            cancelled: false,
        });
        for text in inserts {
            let _ = self.type_into_app(&text);
        }
        for note in notes {
            self.status(note.clone());
            (self.emit)(EngineEvent::HudNote(note));
        }
        if let Some(message) = fatal {
            self.session = None;
            self.set_listening(false);
            self.listening(false, "idle");
            (self.emit)(EngineEvent::MicLevel(0.0));
            self.status(message.clone());
            (self.emit)(EngineEvent::Failed(message.clone()));
            self.hud_end(Some(message));
        }
    }

    fn emit_level(&mut self) {
        if self.session.is_none() {
            return;
        }
        if self.last_level.elapsed() < Duration::from_millis(50) {
            return;
        }
        self.last_level = Instant::now();
        let level = self.session.as_ref().map(session_level).unwrap_or(0.0);
        (self.emit)(EngineEvent::MicLevel(level));
    }

    fn hud_end(&self, flash: Option<String>) {
        (self.emit)(EngineEvent::HudEnd { flash });
    }

    fn poll_offline(&mut self) {
        let polled = {
            let Some(session) = self.session.as_ref() else {
                return;
            };
            let Some(offline) = session.offline.as_ref() else {
                return;
            };
            let text = offline.snapshot();
            if text == session.inserted_offline {
                return;
            }
            Some((text, session.auto_insert && !holds(session)))
        };
        let Some((text, auto_insert)) = polled else {
            return;
        };
        let delta = {
            let session = self.session.as_mut().expect("session");
            let delta = text[session.inserted_offline.len()..].trim().to_string();
            session.inserted_offline = text.clone();
            session.committed = text.clone();
            delta
        };
        (self.emit)(EngineEvent::Transcript {
            text,
            is_final: false,
            cancelled: false,
        });
        if auto_insert && !delta.is_empty() {
            let _ = self.type_into_app(&format!("{delta} "));
        }
    }

    fn capture_target(&self) {
        let mut targets = self.targets.lock().unwrap_or_else(|err| err.into_inner());
        let observed = platform::foreground_hwnd();
        targets.hwnd = platform::next_target(targets.hwnd, observed, targets.own, false);
        targets.listening = true;
    }

    fn set_listening(&self, listening: bool) {
        self.targets.lock().unwrap_or_else(|err| err.into_inner()).listening = listening;
    }

    fn listening(&self, active: bool, mode: &str) {
        (self.emit)(EngineEvent::Listening {
            active,
            mode: mode.to_string(),
        });
    }

    fn status(&self, text: impl Into<String>) {
        (self.emit)(EngineEvent::Status(text.into()));
    }

    fn type_into_app(&self, text: &str) -> Result<(), String> {
        if text.trim().is_empty() {
            return Ok(());
        }
        let (hwnd, own) = {
            let targets = self.targets.lock().unwrap_or_else(|err| err.into_inner());
            (targets.hwnd, targets.own)
        };
        match platform::insert_text(text, hwnd, own) {
            Ok(message) => {
                if message.starts_with("Copied") {
                    self.status(message);
                } else {
                    self.status(format!("Typed: {}", text.trim()));
                }
                Ok(())
            }
            Err(err) => {
                self.status(err.clone());
                (self.emit)(EngineEvent::Failed(err.clone()));
                Err(err)
            }
        }
    }
}

struct SessionParts {
    bridge: Option<BridgeServer>,
    mic: Option<MicCapture>,
    meter: Option<MicMeter>,
    offline: Option<OfflineRecognizer>,
    opened: Option<String>,
}

fn session_level(session: &Session) -> f32 {
    if let Some(mic) = session.mic.as_ref() {
        return mic.level();
    }
    if let Some(meter) = session.meter.as_ref() {
        return meter.level();
    }
    0.0
}

pub fn bridge_error_message(code: &str) -> String {
    match code {
        "not-allowed" | "service-not-allowed" => "Microphone access was blocked.".into(),
        "audio-capture" => "The microphone could not be opened.".into(),
        "no-speech" => "No speech detected.".into(),
        "network" => "Speech recognition needs a network connection.".into(),
        "speech-recognition-unavailable" => "Speech recognition is unavailable in this browser.".into(),
        "start-failed" => "Speech recognition could not start.".into(),
        other => format!("Speech recognition error: {other}"),
    }
}

fn bridge_error_is_fatal(code: &str) -> bool {
    matches!(
        code,
        "not-allowed"
            | "service-not-allowed"
            | "audio-capture"
            | "speech-recognition-unavailable"
            | "start-failed"
    )
}

#[derive(Debug)]
struct Finished {
    text: String,
    insert: Option<String>,
}

/// The HudEnd flash for a dictation that worked.
pub const INSERTED: &str = "Inserted";

const NO_SPEECH_TEXT: &str =
    "No speech text received — check your microphone, or choose another engine in Settings.";

fn append_phrase(target: &mut String, phrase: &str) {
    let phrase = phrase.trim();
    if phrase.is_empty() {
        return;
    }
    if !target.is_empty() && !target.ends_with(' ') {
        target.push(' ');
    }
    target.push_str(phrase);
}

fn finish_bridge(session: &mut Session) -> Result<Finished, String> {
    let mut pending = String::new();
    let mut stopped = false;
    if let Some(bridge) = session.bridge.as_ref() {
        bridge.begin_stop();
        let deadline = Instant::now() + Duration::from_millis(1200);
        while !stopped && Instant::now() < deadline {
            while let Some(event) = bridge.try_recv() {
                match event {
                    BridgeEvent::Interim(text) => session.interim = text,
                    BridgeEvent::Final(text) => {
                        let cleaned = rambler::apply(session.cleanup, &text);
                        if !cleaned.is_empty() {
                            append_phrase(&mut session.committed, &cleaned);
                            append_phrase(&mut pending, &cleaned);
                        }
                        session.interim.clear();
                    }
                    BridgeEvent::Stopped => stopped = true,
                    BridgeEvent::Error(_) => {}
                }
            }
            if stopped {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let leftover = session.interim.trim().to_string();
    if !leftover.is_empty() {
        let cleaned = rambler::apply(session.cleanup, &leftover);
        if !cleaned.is_empty() {
            append_phrase(&mut session.committed, &cleaned);
            append_phrase(&mut pending, &cleaned);
        }
        session.interim.clear();
    }
    if let Some(mut bridge) = session.bridge.take() {
        bridge.request_stop();
    }
    let text = session.committed.trim().to_string();
    if text.is_empty() {
        return Err(NO_SPEECH_TEXT.into());
    }
    let insert = if session.auto_insert && !holds(session) && !pending.trim().is_empty() {
        Some(format!("{} ", pending.trim()))
    } else {
        None
    };
    Ok(Finished { text, insert })
}

/// Cleanup by rule.
fn tidy(session: &Session, transcript: &str) -> String {
    let text = rambler::apply(session.cleanup, transcript);
    if session.cleanup {
        lists::layout(&text)
    } else {
        text
    }
}

/// Keeps what a server wrote in its error out of the log.
fn without_server_words(err: &str) -> &str {
    let end = |mark: &str, stop: char| {
        let from = err.find(mark)?;
        err[from..].find(stop).map(|at| from + at)
    };
    end("(code ", ')').map(|at| at + 1).or_else(|| end("HTTP ", ':')).map_or(err, |at| &err[..at])
}

/// These give the transcript at the end, not phrase by phrase.
fn whole(kind: EngineKind) -> bool {
    matches!(kind, EngineKind::Local | EngineKind::Online)
}

/// True when phrases wait for the end, so that a model can clean up all of them.
fn holds(session: &Session) -> bool {
    matches!(session.polish, Polish::Ask(_))
}

/// S1-mini knows English only, and needs the whole transcript at once.
fn s1_mini_for(session: &Session) -> Option<&s1_mini::Settings> {
    match &session.polish {
        Polish::S1Mini(settings) if whole(session.kind) && session.language.to_lowercase().starts_with("en") => Some(settings),
        _ => None,
    }
}

fn cleaned(session: &Session, transcript: &str) -> String {
    polished(session, transcript, tidy(session, transcript))
}

/// The model's text when it is on, in time, and faithful. Otherwise the rules' text.
fn polished(session: &Session, transcript: &str, rules: String) -> String {
    if rules.trim().is_empty() {
        return rules;
    }
    let started = Instant::now();
    let (name, result) = match &session.polish {
        Polish::Ask(settings) => (services::name(&settings.service), ask::clean(settings, transcript, &rules)),
        _ => match s1_mini_for(session) {
            Some(settings) => ("S1-mini", s1_mini::clean(settings, transcript, &rules, s1_mini::BUDGET)),
            None => return rules,
        },
    };
    let took = started.elapsed().as_millis();
    // The dictated text itself never goes in the log.
    match result {
        Ok(text) => {
            crate::log::info(format!("cleanup used {name}, {took} ms"));
            text
        }
        Err(reason) => {
            crate::log::info(format!("cleanup used rules, {took} ms: {reason}"));
            rules
        }
    }
}
/// Stops the microphone and returns the recording. A silent one stops here:
/// a speech model needs about a second per ten to find that nothing was said.
fn recorded(session: &mut Session) -> Result<Vec<u8>, String> {
    let wav = match session.mic.take() {
        Some(mic) => mic.stop()?,
        None => Vec::new(),
    };
    let (secs, peak) = crate::audio::length_and_peak(&wav);
    crate::log::info(format!("recorded {secs:.1} s, peak {:.0} dB", 20.0 * peak.max(0.000_01).log10()));
    if secs > 0.0 && crate::audio::is_silent(peak) {
        return Err("The microphone picked up no sound. Check that it isn't muted.".into());
    }
    Ok(wav)
}

fn finish_recording(session: &mut Session) -> Result<Finished, String> {
    let wav = recorded(session)?;
    let transcript = if session.kind == EngineKind::Local {
        transcribe_local(&session.server.address, &session.server.model, &session.key, &session.language, &wav)
    } else {
        transcribe_online(&session.service, &session.server, &session.key, &session.language, &wav)
    }?;
    let text = cleaned(session, &transcript);
    let insert = (session.auto_insert && !text.trim().is_empty()).then(|| text.clone());
    Ok(Finished { text, insert })
}
fn finish_offline(session: &mut Session) -> Result<Finished, String> {
    let text = match session.offline.take() {
        Some(offline) => offline.finish()?,
        None => session.committed.clone(),
    };
    let seen = session.inserted_offline.len().min(text.len());
    let delta = text[seen..].trim().to_string();
    let insert = if session.auto_insert && !holds(session) && !delta.is_empty() {
        Some(format!("{delta} "))
    } else {
        None
    };
    Ok(Finished {
        text: text.trim().to_string(),
        insert,
    })
}

pub fn run<F>(
    commands: Receiver<DictationCommand>,
    config: Arc<Mutex<AppConfig>>,
    targets: Arc<Mutex<TargetState>>,
    emit: F,
) where
    F: Fn(EngineEvent) + Send,
{
    let mut runtime = Runtime::new(config, targets, emit);
    crate::log::info("engine thread started");
    loop {
        let wait = if runtime.session.is_some() {
            Duration::from_millis(40)
        } else {
            Duration::from_millis(400)
        };
        match commands.recv_timeout(wait) {
            Ok(command) => {
                crate::log::info(format!("engine command {command:?}"));
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    runtime.handle(command);
                }));
                if result.is_err() {
                    let recovered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        runtime.recover_idle("panic during a dictation session");
                    }));
                    if recovered.is_err() {
                        crate::log::warn("engine could not recover after a session panic");
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    runtime.tick();
                }));
                if result.is_err() {
                    let recovered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        runtime.recover_idle("panic during a dictation session");
                    }));
                    if recovered.is_err() {
                        crate::log::warn("engine could not recover after a session panic");
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn session_display(session: &Session) -> String {
    match (session.committed.is_empty(), session.interim.trim().is_empty()) {
        (true, true) => String::new(),
        (false, true) => session.committed.clone(),
        (true, false) => session.interim.trim().to_string(),
        (false, false) => format!("{} {}", session.committed, session.interim.trim()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_start_and_repeated_errors_leave_the_engine_idle() {
        let config = Arc::new(Mutex::new(AppConfig { lower_other_app_audio: false, ..AppConfig::default() }));
        let targets = Arc::new(Mutex::new(TargetState::default()));
        let mut runtime = Runtime::new(config, targets, |_| {});
        assert!(runtime.is_idle());
        runtime.handle(DictationCommand::StartHold);
        if !runtime.is_idle() {
            runtime.handle(DictationCommand::CancelShortPress);
        }
        assert!(runtime.is_idle());
        runtime.handle(DictationCommand::CommitHold);
        assert!(runtime.is_idle());
        runtime.handle(DictationCommand::StartHold);
        runtime.recover_idle("test error");
        assert!(runtime.is_idle());
        runtime.handle(DictationCommand::ToggleOn);
        if !runtime.is_idle() {
            runtime.handle(DictationCommand::ToggleOff);
        }
        assert!(runtime.is_idle());
    }

    #[test]
    fn commands_map_to_hold_double_tap_and_toggle() {
        assert_eq!(
            op_for(false, DictationCommand::StartHold),
            SessionOp::Begin(Gesture::Hold)
        );
        assert_eq!(
            op_for(true, DictationCommand::ArmDoubleTap),
            SessionOp::Arm
        );
        assert_eq!(
            op_for(true, DictationCommand::StartHandsFree),
            SessionOp::Promote(Gesture::HandsFree)
        );
        assert_eq!(
            op_for(false, DictationCommand::StartHandsFree),
            SessionOp::Begin(Gesture::HandsFree)
        );
        assert_eq!(
            op_for(true, DictationCommand::CancelShortPress),
            SessionOp::Abort
        );
        assert_eq!(op_for(true, DictationCommand::CommitHold), SessionOp::Finish);
        assert_eq!(
            op_for(false, DictationCommand::ToggleOn),
            SessionOp::Begin(Gesture::Toggle)
        );
        assert_eq!(op_for(true, DictationCommand::ToggleOff), SessionOp::Finish);
        assert_eq!(op_for(false, DictationCommand::ToggleOff), SessionOp::Ignore);
        assert_eq!(mode_label(Gesture::Hold), "hold");
    }

    #[test]
    fn bridge_errors_are_readable() {
        assert_eq!(bridge_error_message("not-allowed"), "Microphone access was blocked.");
        assert_eq!(bridge_error_message("no-speech"), "No speech detected.");
        assert!(bridge_error_is_fatal("audio-capture"));
        assert!(!bridge_error_is_fatal("no-speech"));
    }

    fn bridge_session(bridge: BridgeServer, interim: &str, auto_insert: bool) -> Session {
        Session {
            kind: EngineKind::Bridge,
            gesture: Gesture::Hold,
            language: "en-US".into(),
            cleanup: false,
            auto_insert,
            service: services::BROWSER.into(),
            bridge: Some(bridge),
            mic: None,
            meter: None,
            offline: None,
            duck: None,
            committed: String::new(),
            interim: interim.into(),
            inserted_offline: String::new(),
            polish: Polish::None,
            server: Server::default(),
            key: String::new(),
        }
    }

    fn post_json(port: u16, path: &str, body: &str) {
        use std::io::{Read, Write};
        use std::net::TcpStream;
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("bridge port");
        stream.write_all(request.as_bytes()).unwrap();
        let mut buffer = String::new();
        let _ = stream.read_to_string(&mut buffer);
    }

    fn wait_for_stop(port: u16) {
        use std::io::{Read, Write};
        use std::net::TcpStream;
        for _ in 0..50 {
            if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
                let _ = stream.write_all(b"GET /state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
                let mut buffer = String::new();
                let _ = stream.read_to_string(&mut buffer);
                if buffer.contains("\"stop\":true") {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("bridge never reported stop");
    }

    fn recorded_events(command: DictationCommand, interim: &str) -> Vec<EngineEvent> {
        let bridge = BridgeServer::start_on(0, 0, "en-US", false, "").expect("bridge");
        let events = std::cell::RefCell::new(Vec::new());
        let config = Arc::new(Mutex::new(AppConfig { lower_other_app_audio: false, ..AppConfig::default() }));
        let targets = Arc::new(Mutex::new(TargetState::default()));
        let mut runtime = Runtime::new(config, targets, |event| events.borrow_mut().push(event));
        runtime.session = Some(bridge_session(bridge, interim, false));
        runtime.handle(command);
        assert!(runtime.is_idle());
        drop(runtime);
        events.into_inner()
    }

    #[test]
    fn releasing_the_key_reports_transcribing_first_and_then_ends() {
        let events = recorded_events(DictationCommand::CommitHold, "hello there");
        assert_eq!(events.first(), Some(&EngineEvent::Transcribing));
        assert_eq!(
            events.last(),
            Some(&EngineEvent::HudEnd {
                flash: Some(INSERTED.into())
            })
        );
        let failed = recorded_events(DictationCommand::CommitHold, "");
        assert_eq!(failed.first(), Some(&EngineEvent::Transcribing));
        assert!(failed.iter().any(|event| matches!(event, EngineEvent::Failed(_))));
    }

    #[test]
    fn a_short_tap_ends_without_transcribing() {
        let events = recorded_events(DictationCommand::CancelShortPress, "");
        assert!(!events.contains(&EngineEvent::Transcribing));
        assert_eq!(events.last(), Some(&EngineEvent::HudEnd { flash: None }));
    }

    #[test]
    fn tidy_lays_out_lists_when_cleanup_is_on() {
        let bridge = BridgeServer::start_on(0, 0, "en-US", false, "").expect("bridge");
        let mut session = bridge_session(bridge, "", false);
        let spoken = "bullet milk, bullet eggs";
        assert_eq!(tidy(&session, spoken), spoken);
        session.cleanup = true;
        assert_eq!(tidy(&session, spoken), "- Milk\n- Eggs");
    }

    #[test]
    fn s1_mini_runs_only_for_whole_english_transcripts_and_falls_back() {
        let bridge = BridgeServer::start_on(0, 0, "en-US", false, "").expect("bridge");
        let mut session = bridge_session(bridge, "", false);
        session.cleanup = true;
        session.polish = Polish::S1Mini(s1_mini::Settings { endpoint: "http://127.0.0.1:1/v1".into(), api_key: String::new() });
        assert!(s1_mini_for(&session).is_none() && !holds(&session));
        session.kind = EngineKind::Local;
        session.language = "de-DE".into();
        assert!(s1_mini_for(&session).is_none());
        session.language = "en-US".into();
        assert!(s1_mini_for(&session).is_some());
        let started = Instant::now();
        assert_eq!(cleaned(&session, "bullet milk, bullet eggs"), "- Milk\n- Eggs");
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    /// A chat server that always gives the same answer.
    fn model_server(reply: &'static str) -> (Polish, std::thread::JoinHandle<usize>) {
        let http = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let mut config = AppConfig { cleanup: Choice::of("custom"), ..AppConfig::default() };
        config.cleanup.set_address(Use::Cleanup, "custom", &format!("http://{}/v1", http.server_addr())).unwrap();
        config.cleanup.setup.servers.get_mut("custom").unwrap().model = "m".into();
        let worker = std::thread::spawn(move || {
            let mut count = 0;
            while let Ok(Some(request)) = http.recv_timeout(Duration::from_millis(1500)) {
                count += 1;
                let body = serde_json::json!({"choices": [{"message": {"content": reply}}]});
                let _ = request.respond(tiny_http::Response::from_string(body.to_string()));
            }
            count
        });
        (Polish::from(&config).unwrap(), worker)
    }

    #[test]
    fn a_chosen_model_cleans_up_any_language_and_a_changed_text_uses_the_rules() {
        let bridge = BridgeServer::start_on(0, 0, "en-US", false, "").expect("bridge");
        let mut session = bridge_session(bridge, "", false);
        session.cleanup = true;
        session.kind = EngineKind::Online;
        session.language = "de-DE".into();
        let (polish, worker) = model_server("Bis Freitag!");
        session.polish = polish;
        assert_eq!(cleaned(&session, "bis freitag"), "Bis Freitag!");
        assert_eq!(cleaned(&session, "bis montag"), "Bis montag.");
        assert_eq!(worker.join().unwrap(), 2);
    }

    #[test]
    fn typed_as_you_talk_waits_for_the_model_and_goes_in_once() {
        let bridge = BridgeServer::start_on(0, 0, "en-US", false, "").expect("bridge");
        let port = bridge.port();
        let mut session = bridge_session(bridge, "see you on friday", true);
        let (polish, model) = model_server("See you on Friday!");
        session.polish = polish;
        let stop = std::thread::spawn(move || {
            wait_for_stop(port);
            post_json(port, "/stopped", "{}");
        });
        let finished = finish_bridge(&mut session).unwrap();
        stop.join().unwrap();
        assert!(finished.insert.is_none());
        assert_eq!(polished(&session, &finished.text, finished.text.clone()), "See you on Friday!");
        model.join().unwrap();
    }

    #[test]
    fn the_log_gets_no_words_from_a_server() {
        for (err, logged) in [
            ("Groq: The server refused (code 400): hello there", "Groq: The server refused (code 400)"),
            ("Local speech server HTTP 500: hello there", "Local speech server HTTP 500"),
            ("Local speech server HTTP 500.", "Local speech server HTTP 500."),
            ("No audio was recorded.", "No audio was recorded."),
        ] {
            assert_eq!(without_server_words(err), logged);
        }
    }

    #[test]
    fn a_missing_setup_is_said_and_no_other_service_steps_in() {
        let events = std::cell::RefCell::new(Vec::new());
        let config = AppConfig { lower_other_app_audio: false, speech: Choice::of(services::GOOGLE), ..AppConfig::default() };
        let mut runtime = Runtime::new(Arc::new(Mutex::new(config)), Arc::default(), |event| events.borrow_mut().push(event));
        runtime.handle(DictationCommand::StartHold);
        assert!(runtime.is_idle());
        drop(runtime);
        assert!(events.into_inner().iter().any(|event| matches!(event, EngineEvent::Failed(text) if text.contains("Google Gemini needs an API key"))));
        let config = AppConfig { cleanup: Choice::of("groq"), ..AppConfig::default() };
        assert!(Polish::from(&config).is_err());
    }
    #[test]
    fn finish_bridge_flushes_a_late_final_and_inserts_it() {
        let bridge = BridgeServer::start_on(0, 0, "en-US", false, "").expect("bridge");
        let port = bridge.port();
        let mut session = bridge_session(bridge, "hello", true);
        let worker = std::thread::spawn(move || {
            wait_for_stop(port);
            post_json(port, "/phrase", r#"{"text":"hello there","final":true}"#);
            post_json(port, "/stopped", "{}");
        });
        let finished = finish_bridge(&mut session).expect("flush");
        worker.join().unwrap();
        assert_eq!(finished.text, "hello there");
        assert_eq!(finished.insert.as_deref(), Some("hello there "));
    }

    #[test]
    fn finish_bridge_inserts_cleaned_interim_when_no_final_arrives() {
        let bridge = BridgeServer::start_on(0, 0, "en-US", false, "").expect("bridge");
        let port = bridge.port();
        let mut session = bridge_session(bridge, "um hello there", true);
        session.cleanup = true;
        let worker = std::thread::spawn(move || {
            wait_for_stop(port);
            post_json(port, "/stopped", "{}");
        });
        let finished = finish_bridge(&mut session).expect("interim fallback");
        worker.join().unwrap();
        assert!(!finished.text.to_lowercase().contains("um"));
        assert!(finished.text.to_lowercase().contains("hello"));
        let insert = finished.insert.expect("auto insert");
        assert!(insert.ends_with(' '));
        assert!(insert.to_lowercase().contains("hello"));
    }

    #[test]
    fn finish_bridge_reports_when_no_speech_text_arrives() {
        let bridge = BridgeServer::start_on(0, 0, "en-US", false, "").expect("bridge");
        let port = bridge.port();
        let mut session = bridge_session(bridge, "", true);
        let worker = std::thread::spawn(move || {
            wait_for_stop(port);
            post_json(port, "/stopped", "{}");
        });
        let err = finish_bridge(&mut session).expect_err("empty bridge");
        worker.join().unwrap();
        assert!(err.contains("No speech text received"));
    }
}
