//! Keeps the local speech model loaded, if the user asked for that.
//!
//! Unsloth Studio unloads a speech model after five idle minutes and has no
//! setting for it. Asking it to load the model again restarts those minutes and
//! takes a few hundredths of a second. This runs on its own thread, away from
//! recording and typing.

use crate::config::AppConfig;
use crate::services::{Use, UNSLOTH};
use crate::speech::{self, Load};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Safely inside Unsloth's five minutes.
const EVERY: Duration = Duration::from_secs(240);
/// How soon to ask again when no server answered.
const RETRY: Duration = Duration::from_secs(30);
/// How often to look for a lock, an unlock, or the end of a sleep.
const LOOK: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    endpoint: String,
    model: String,
    api_key: String,
}

fn target(config: &AppConfig) -> Option<Target> {
    if !config.keep_speech_model_loaded || config.speech.service() != UNSLOTH {
        return None;
    }
    let server = config.speech.server(Use::Speech, UNSLOTH);
    Some(Target {
        endpoint: ai_providers::check_address(&server.address).ok()?,
        model: server.model,
        api_key: config.speech.key(UNSLOTH).into(),
    })
}

struct Keeper {
    target: Option<Target>,
    next: Instant,
    paused: bool,
    refused: Option<u16>,
}

impl Keeper {
    fn new(now: Instant) -> Self {
        Self { target: None, next: now, paused: false, refused: None }
    }

    /// Asks for the model when it is due. After a sleep it is overdue, so the
    /// first look after the unlock asks once.
    fn step(
        &mut self,
        now: Instant,
        target: Option<Target>,
        locked: bool,
        last_use: Option<Instant>,
        load: impl FnOnce(&Target) -> Option<Load>,
    ) {
        if target != self.target {
            self.target = target;
            self.next = now;
            self.refused = None;
        }
        let Some(target) = self.target.as_ref() else {
            return;
        };
        if locked {
            self.paused = true;
            return;
        }
        if std::mem::take(&mut self.paused) {
            self.next = now;
        }
        if let Some(used) = last_use {
            self.next = self.next.max(used + EVERY);
        }
        if now < self.next {
            return;
        }
        let answer = load(target);
        self.next = now + if answer == Some(Load::NoAnswer) { RETRY } else { EVERY };
        let refused = match answer {
            Some(Load::Refused(status)) => Some(status),
            // A closed server says nothing about the last refusal.
            Some(Load::NoAnswer) => self.refused,
            Some(Load::Loaded) | None => None,
        };
        if refused != self.refused {
            if let Some(status) = refused {
                crate::log::warn(format!("keeping the speech model loaded: HTTP {status}"));
            }
            self.refused = refused;
        }
    }
}

/// Starts the thread. A message on the returned channel makes it read the
/// settings at once.
pub fn spawn(config: Arc<Mutex<AppConfig>>) -> Sender<()> {
    spawn_with(config, crate::platform::session_locked)
}

fn spawn_with(config: Arc<Mutex<AppConfig>>, locked: fn() -> bool) -> Sender<()> {
    let (changed, inbox) = channel();
    std::thread::spawn(move || run(&config, &inbox, locked));
    changed
}

fn run(config: &Mutex<AppConfig>, inbox: &Receiver<()>, session_locked: fn() -> bool) {
    let mut keeper = Keeper::new(Instant::now());
    loop {
        let target = target(&config.lock().unwrap_or_else(|err| err.into_inner()));
        let locked = target.is_some() && session_locked();
        let used = target.as_ref().and_then(|target| speech::last_use(&target.endpoint, &target.model));
        keeper.step(Instant::now(), target, locked, used, |target| {
            speech::load(&target.endpoint, &target.model, &target.api_key)
        });
        // With the switch off there is nothing to look for until the settings change.
        let woken = if keeper.target.is_some() {
            inbox.recv_timeout(LOOK)
        } else {
            inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        if woken == Err(RecvTimeoutError::Disconnected) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::Choice;

    fn on(model: &str) -> Option<Target> {
        Some(Target { endpoint: "http://127.0.0.1:1/v1".into(), model: model.into(), api_key: String::new() })
    }

    /// Steps the keeper at `at` seconds and says which model it asked for.
    struct Bench {
        keeper: Keeper,
        start: Instant,
        answer: Load,
    }

    impl Bench {
        fn new() -> Self {
            let start = Instant::now();
            Self { keeper: Keeper::new(start), start, answer: Load::Loaded }
        }

        fn at(&mut self, at: u64, target: Option<Target>, locked: bool, used: Option<u64>) -> Option<String> {
            let time = |seconds| self.start + Duration::from_secs(seconds);
            let mut asked = None;
            self.keeper.step(time(at), target, locked, used.map(time), |target| {
                asked = Some(target.model.clone());
                Some(self.answer)
            });
            asked
        }
    }

    #[test]
    fn is_off_by_default_and_only_for_the_local_engine() {
        let mut config = AppConfig::default();
        config.speech = Choice::of(UNSLOTH);
        assert_eq!(target(&config), None);
        config.keep_speech_model_loaded = true;
        assert_eq!(target(&config).unwrap().model, speech::DEFAULT_ASR_MODEL);
        config.speech = Choice::of("custom");
        assert_eq!(target(&config), None);
    }

    #[test]
    fn asks_at_once_and_then_every_four_minutes() {
        let mut bench = Bench::new();
        let asked: Vec<u64> = (0..=600).step_by(2).filter(|at| bench.at(*at, on("a"), false, None).is_some()).collect();
        assert_eq!(asked, [0, 240, 480]);
    }

    #[test]
    fn a_recent_dictation_puts_it_off() {
        let mut bench = Bench::new();
        assert!(bench.at(0, on("a"), false, None).is_some());
        assert!(bench.at(240, on("a"), false, Some(200)).is_none());
        assert!(bench.at(438, on("a"), false, Some(200)).is_none());
        assert!(bench.at(440, on("a"), false, Some(200)).is_some());
    }

    #[test]
    fn switching_off_stops_it_and_another_model_is_asked_for_at_once() {
        let mut bench = Bench::new();
        assert_eq!(bench.at(0, on("a"), false, None).as_deref(), Some("a"));
        assert_eq!(bench.at(1, on("b"), false, None).as_deref(), Some("b"));
        for at in 2..600 {
            assert_eq!(bench.at(at, None, false, None), None);
        }
        assert_eq!(bench.at(600, on("b"), false, None).as_deref(), Some("b"));
    }

    #[test]
    fn a_locked_pc_pauses_it_and_the_unlock_asks_once() {
        let mut bench = Bench::new();
        assert!(bench.at(0, on("a"), false, None).is_some());
        for at in 10..1000 {
            assert!(bench.at(at, on("a"), true, None).is_none());
        }
        assert!(bench.at(1000, on("a"), false, None).is_some());
        assert!(bench.at(1002, on("a"), false, None).is_none());
        // Asleep for hours without a lock: no steps ran, and one load follows.
        assert!(bench.at(20_000, on("a"), false, None).is_some());
        assert!(bench.at(20_002, on("a"), false, None).is_none());
    }

    #[test]
    fn a_closed_server_is_asked_again_soon_and_a_refusal_is_not() {
        let mut bench = Bench::new();
        bench.answer = Load::NoAnswer;
        let asked: Vec<u64> = (0..=60).filter(|at| bench.at(*at, on("a"), false, None).is_some()).collect();
        assert_eq!(asked, [0, 30, 60]);
        bench.answer = Load::Refused(409);
        assert!(bench.at(90, on("a"), false, None).is_some());
        assert_eq!(bench.keeper.refused, Some(409));
        assert!(bench.at(329, on("a"), false, None).is_none());
        assert!(bench.at(330, on("a"), false, None).is_some());
    }

    #[test]
    fn saving_the_settings_starts_it_right_away() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let mut settings = AppConfig::default();
        settings.speech = Choice::of(UNSLOTH);
        settings.speech.set_address(Use::Speech, UNSLOTH, &format!("http://{}/v1", server.server_addr())).unwrap();
        let config = Arc::new(Mutex::new(settings));
        let changed = spawn_with(config.clone(), || false);
        assert!(server.recv_timeout(Duration::from_millis(300)).unwrap().is_none());
        config.lock().unwrap().keep_speech_model_loaded = true;
        changed.send(()).unwrap();
        let request = server.recv_timeout(Duration::from_secs(5)).unwrap().expect("a load request");
        assert_eq!(request.url(), "/api/inference/audio/stt/load");
        let _ = request.respond(tiny_http::Response::from_string("{}"));
        // Loaded: no second request while it is fresh.
        assert!(server.recv_timeout(Duration::from_secs(3)).unwrap().is_none());
    }
}