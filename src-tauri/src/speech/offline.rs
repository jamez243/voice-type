#[cfg(target_os = "windows")]
use crate::rambler;
#[cfg(target_os = "windows")]
use crate::speech::speech_language_tag;
#[cfg(target_os = "windows")]
use windows::core::HSTRING;
#[cfg(target_os = "windows")]
use windows::Media::SpeechRecognition::{
    SpeechRecognitionResultStatus, SpeechRecognitionScenario, SpeechRecognitionTopicConstraint,
    SpeechRecognizer,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(target_os = "windows")]
use std::thread;
use std::thread::JoinHandle;
#[cfg(target_os = "windows")]
use std::time::Duration;

pub struct OfflineRecognizer {
    stop: Arc<AtomicBool>,
    text: Arc<Mutex<String>>,
    thread: Option<JoinHandle<Result<(), String>>>,
}

impl OfflineRecognizer {
    pub fn start(language: &str, cleanup: bool) -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        {
            start_windows(language, cleanup)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (language, cleanup);
            Err("Windows speech is available on Windows.".into())
        }
    }

    pub fn snapshot(&self) -> String {
        self.text
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn finish(mut self) -> Result<String, String> {
        self.request_stop();
        let joined = match self.thread.take() {
            Some(thread) => thread
                .join()
                .map_err(|_| "Windows speech stopped unexpectedly.".to_string())?,
            None => Ok(()),
        };
        let text = self.snapshot();
        match joined {
            Ok(()) => Ok(text),
            Err(err) if text.is_empty() => Err(err),
            Err(_) => Ok(text),
        }
    }
}

impl Drop for OfflineRecognizer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(target_os = "windows")]
fn start_windows(language: &str, cleanup: bool) -> Result<OfflineRecognizer, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let text = Arc::new(Mutex::new(String::new()));
    let stop_thread = stop.clone();
    let text_thread = text.clone();
    let language = language.to_string();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let thread = thread::spawn(move || {
        let recognizer = match prepare(&language) {
            Ok(recognizer) => recognizer,
            Err(err) => {
                let _ = ready_tx.send(Err(err.clone()));
                return Err(err);
            }
        };
        let _ = ready_tx.send(Ok(()));
        listen(recognizer, cleanup, &stop_thread, &text_thread)
    });
    match ready_rx.recv_timeout(Duration::from_secs(8)) {
        Ok(Ok(())) => Ok(OfflineRecognizer {
            stop,
            text,
            thread: Some(thread),
        }),
        Ok(Err(err)) => {
            stop.store(true, Ordering::Relaxed);
            let _ = thread.join();
            Err(err)
        }
        Err(_) => {
            stop.store(true, Ordering::Relaxed);
            let _ = thread.join();
            Err("Windows speech did not start.".into())
        }
    }
}

#[cfg(target_os = "windows")]
fn prepare(language: &str) -> Result<SpeechRecognizer, String> {
    use windows::Foundation::TimeSpan;

    crate::platform::init_com();
    let tag = speech_language_tag(language);
    let recognizer = open_recognizer(&tag)?;
    ensure_dictation(&recognizer)?;
    if let Ok(timeouts) = recognizer.Timeouts() {
        let _ = timeouts.SetEndSilenceTimeout(TimeSpan {
            Duration: 4_000_000,
        });
        let _ = timeouts.SetInitialSilenceTimeout(TimeSpan {
            Duration: 12_000_000,
        });
    }
    let compiled = recognizer
        .CompileConstraintsAsync()
        .map_err(|err| format!("Windows speech could not prepare: {err}"))?
        .join()
        .map_err(|err| format!("Windows speech could not prepare: {err}"))?;
    if compiled.Status().ok() != Some(SpeechRecognitionResultStatus::Success) {
        let _ = recognizer.Close();
        return Err(
            "Windows speech could not compile a dictation grammar for this language.".into(),
        );
    }
    Ok(recognizer)
}

#[cfg(target_os = "windows")]
fn ensure_dictation(recognizer: &SpeechRecognizer) -> Result<(), String> {
    let constraints = recognizer
        .Constraints()
        .map_err(|err| format!("Windows speech could not prepare: {err}"))?;
    if constraints.Size().unwrap_or(0) > 0 {
        return Ok(());
    }
    let hint = HSTRING::from("dictation");
    let topic = SpeechRecognitionTopicConstraint::Create(
        SpeechRecognitionScenario::Dictation,
        &hint,
    )
    .map_err(|err| format!("Windows speech could not prepare: {err}"))?;
    constraints
        .Append(&topic)
        .map_err(|err| format!("Windows speech could not prepare: {err}"))
}

#[cfg(target_os = "windows")]
fn listen(
    recognizer: SpeechRecognizer,
    cleanup: bool,
    stop: &AtomicBool,
    text: &Mutex<String>,
) -> Result<(), String> {
    while !stop.load(Ordering::Relaxed) {
        let result = match recognizer.RecognizeAsync() {
            Ok(operation) => match operation.join() {
                Ok(result) => result,
                Err(err) => {
                    let _ = recognizer.Close();
                    if stop.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    return Err(format!("Windows speech failed: {err}"));
                }
            },
            Err(err) => {
                let _ = recognizer.Close();
                return Err(format!("Windows speech failed: {err}"));
            }
        };
        if let Some(phrase) = accepted_phrase(&result, cleanup) {
            let mut guard = text.lock().unwrap_or_else(|err| err.into_inner());
            if !guard.is_empty() {
                guard.push(' ');
            }
            guard.push_str(&phrase);
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
    }
    let _ = recognizer.Close();
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_recognizer(
    tag: &str,
) -> Result<SpeechRecognizer, String> {
    use windows::Globalization::Language;

    let requested = HSTRING::from(tag);
    if let Ok(language) = Language::CreateLanguage(&requested) {
        if let Ok(recognizer) = SpeechRecognizer::Create(&language) {
            return Ok(recognizer);
        }
    }
    if let Ok(system) = SpeechRecognizer::SystemSpeechLanguage() {
        if let Ok(recognizer) = SpeechRecognizer::Create(&system) {
            return Ok(recognizer);
        }
    }
    SpeechRecognizer::new().map_err(|err| format!("Windows speech is unavailable: {err}"))
}

#[cfg(target_os = "windows")]
fn accepted_phrase(
    result: &windows::Media::SpeechRecognition::SpeechRecognitionResult,
    cleanup: bool,
) -> Option<String> {
    let status = result.Status().ok()?;
    if status != SpeechRecognitionResultStatus::Success {
        return None;
    }
    let raw = result.Text().ok()?.to_string();
    let trimmed = raw.trim();
    if trimmed.chars().count() < 2 {
        return None;
    }
    let cleaned = if cleanup {
        rambler::clean(trimmed)
    } else {
        trimmed.to_string()
    };
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}
