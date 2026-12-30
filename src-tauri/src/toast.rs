//! Dictation status for the Satinbar taskbar pill: straight to Satinbar when its
//! pipe is there, otherwise as quiet Windows notifications.
//! XML building and throttling stay platform-independent so they can be tested.

use crate::smooth::{self, Link, Message, State};
use std::time::{Duration, Instant};

pub const TOAST_GAP: Duration = Duration::from_millis(2500);
pub const TOAST_TITLE: &str = "Voice Type";
/// How long "Done" stays before Voice Type removes it.
const DONE_FOR: Duration = Duration::from_secs(2);
/// Errors stay long enough to read.
const ERROR_FOR: Duration = Duration::from_secs(10);
/// Windows drops a leftover status after this, even if Voice Type has quit.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const EXPIRES_AFTER: Duration = Duration::from_secs(10 * 60);
/// How long Satinbar keeps an error, about as long as it shows a notification.
const ERROR_LINGER: Duration = Duration::from_secs(6);
const DONE: &str = "Done";
const LISTENING: &str = "Listening…";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastMessage {
    pub title: String,
    pub body: String,
    /// A dictation step, such as "Transcribing…". A new step skips the gap.
    pub step: bool,
}

impl ToastMessage {
    /// How long it stays. `None` while the dictation is still going.
    fn shown_for(&self) -> Option<Duration> {
        if !self.step {
            Some(ERROR_FOR)
        } else if self.body == DONE {
            Some(DONE_FOR)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastCommand {
    Show(ToastMessage),
    /// The dictation was cancelled, so take its status away.
    Clear,
    /// The dictation ended with the error that was just shown.
    Failed,
}

impl From<ToastMessage> for ToastCommand {
    fn from(message: ToastMessage) -> Self {
        Self::Show(message)
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn toast_xml(title: &str, body: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        xml_escape(title),
        xml_escape(body)
    )
}

fn step_toast(body: &str) -> ToastMessage {
    ToastMessage {
        title: TOAST_TITLE.to_string(),
        body: body.to_string(),
        step: true,
    }
}

pub fn listening_toast() -> ToastMessage {
    step_toast(LISTENING)
}

pub fn transcribing_toast() -> ToastMessage {
    step_toast("Transcribing…")
}

/// Satinbar keeps showing a message after it is removed, so success replaces
/// "Transcribing…" instead of only taking it away.
pub fn done_toast() -> ToastMessage {
    step_toast(DONE)
}

pub fn error_toast(detail: &str) -> ToastMessage {
    ToastMessage {
        title: TOAST_TITLE.to_string(),
        body: short_error_body(detail).to_string(),
        step: false,
    }
}

/// One short line. Never includes transcript text or secrets.
pub fn short_error_body(detail: &str) -> &'static str {
    let lower = detail.to_ascii_lowercase();
    if lower.contains("in settings") {
        "Check the settings"
    } else if lower.contains("no transcript")
        || lower.contains("held no text")
        || lower.contains("no speech")
        || lower.contains("nothing to insert")
    {
        "No transcript"
    } else if lower.contains("paste")
        || lower.contains("clipboard")
        || lower.contains("insert")
        || lower.contains("typed")
    {
        "Paste failed"
    } else if lower.contains("microphone") || lower.contains("audio") {
        "Microphone failed"
    } else {
        "Dictation failed"
    }
}

#[derive(Debug)]
pub struct ToastThrottle {
    gap: Duration,
    last_sent: Option<Instant>,
    last_step: Option<String>,
    pending: Option<ToastMessage>,
    /// When to remove the message on screen. Each new message replaces it.
    remove_at: Option<Instant>,
}

impl ToastThrottle {
    pub fn new(gap: Duration) -> Self {
        Self {
            gap,
            last_sent: None,
            last_step: None,
            pending: None,
            remove_at: None,
        }
    }

    /// Accept a toast. Returns the message to show now, or stores the latest
    /// one until the gap has passed. Older pending toasts are replaced.
    /// Only repeats and errors wait: a new step is shown at once.
    pub fn offer(&mut self, now: Instant, message: ToastMessage) -> Option<ToastMessage> {
        let new_step = message.step && self.last_step.as_ref() != Some(&message.body);
        if new_step || self.ready(now) {
            self.pending = None;
            self.mark_sent(now, &message);
            Some(message)
        } else {
            self.pending = Some(message);
            None
        }
    }

    pub fn take_due(&mut self, now: Instant) -> Option<ToastMessage> {
        if !self.ready(now) {
            return None;
        }
        let message = self.pending.take()?;
        self.mark_sent(now, &message);
        Some(message)
    }

    /// Drop what is waiting. The next step counts as new.
    pub fn clear(&mut self) {
        self.pending = None;
        self.last_step = None;
        self.remove_at = None;
    }

    /// True once, when the finished message on screen has been up long enough.
    pub fn take_finished(&mut self, now: Instant) -> bool {
        let finished = self.remove_at.is_some_and(|at| now >= at);
        if finished {
            self.remove_at = None;
        }
        finished
    }

    fn mark_sent(&mut self, now: Instant, message: &ToastMessage) {
        self.last_sent = Some(now);
        self.last_step = message.step.then(|| message.body.clone());
        self.remove_at = message.shown_for().map(|time| now + time);
    }

    pub fn wait(&self, now: Instant) -> Duration {
        match self.last_sent {
            Some(last) if self.pending.is_some() => self.gap.saturating_sub(now.saturating_duration_since(last)),
            _ => Duration::from_millis(250),
        }
    }

    fn ready(&self, now: Instant) -> bool {
        match self.last_sent {
            Some(last) => now.saturating_duration_since(last) >= self.gap,
            None => true,
        }
    }
}

pub fn spawn_worker(
    config: std::sync::Arc<std::sync::Mutex<crate::config::AppConfig>>,
) -> std::sync::mpsc::Sender<ToastCommand> {
    let (tx, rx) = std::sync::mpsc::channel::<ToastCommand>();
    std::thread::Builder::new()
        .name("voice-typer-toast".into())
        .spawn(move || worker_loop(rx, config))
        .expect("toast thread");
    tx
}

fn worker_loop(
    rx: std::sync::mpsc::Receiver<ToastCommand>,
    config: std::sync::Arc<std::sync::Mutex<crate::config::AppConfig>>,
) {
    #[cfg(target_os = "windows")]
    let aumid = windows_toast::prepare();
    #[cfg(not(target_os = "windows"))]
    let aumid = String::new();
    let enabled = || {
        config
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .status_indicator
            .toasts_enabled()
    };
    let mut status = Router::new(smooth::PIPE, SystemToasts { aumid });
    loop {
        match rx.recv_timeout(status.wait()) {
            Ok(command) if enabled() => status.handle(command),
            // Turned off mid-dictation: do not leave "Listening…" behind.
            Ok(_) => status.switch_off(),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if enabled() {
                    status.tick();
                } else {
                    status.switch_off();
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// Where Windows notifications go. Tests record them instead.
trait Toasts {
    fn show(&mut self, message: &ToastMessage);
    fn clear(&mut self);
}

struct SystemToasts {
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    aumid: String,
}

impl Toasts for SystemToasts {
    fn show(&mut self, message: &ToastMessage) {
        #[cfg(target_os = "windows")]
        windows_toast::show(&self.aumid, message);
        #[cfg(not(target_os = "windows"))]
        let _ = message;
    }

    fn clear(&mut self) {
        #[cfg(target_os = "windows")]
        windows_toast::clear(&self.aumid);
    }
}

/// Sends each dictation's status one way only: straight to Satinbar, or as
/// Windows notifications if Satinbar's pipe is missing, silent or breaks.
/// Runs on the status thread, so a slow Satinbar never holds up a dictation.
struct Router<T: Toasts> {
    pipe: String,
    link: Option<Link>,
    /// This dictation uses notifications.
    on_toasts: bool,
    /// Satinbar served the last dictation.
    smooth_works: bool,
    last: Option<ToastMessage>,
    /// A notification of ours may be on screen or waiting.
    toast_up: bool,
    throttle: ToastThrottle,
    toasts: T,
}

impl<T: Toasts> Router<T> {
    fn new(pipe: &str, toasts: T) -> Self {
        Self {
            pipe: pipe.to_string(),
            link: None,
            on_toasts: false,
            smooth_works: false,
            last: None,
            toast_up: false,
            throttle: ToastThrottle::new(TOAST_GAP),
            toasts,
        }
    }

    fn wait(&self) -> Duration {
        self.throttle.wait(Instant::now())
    }

    fn handle(&mut self, command: ToastCommand) {
        match command {
            ToastCommand::Show(message) => {
                let done = message.step && message.body == DONE;
                self.show(message);
                if done {
                    self.finish();
                }
            }
            ToastCommand::Failed => {
                // The error is already on screen. Satinbar is told how long to keep it.
                if let (Some(link), Some(error)) = (self.link.as_mut(), self.last.as_ref()) {
                    let sent = link.send(Message::End { text: &error.body, linger: ERROR_LINGER });
                    if let Err(reason) = sent {
                        self.fall_back(&reason);
                    }
                }
                self.finish();
            }
            ToastCommand::Clear => {
                if let Some(link) = self.link.as_mut() {
                    // If this fails, closing the pipe clears the pill anyway.
                    let _ = link.send(Message::Clear);
                }
                self.clear_toasts();
                self.finish();
            }
        }
    }

    fn show(&mut self, message: ToastMessage) {
        let repeat = self.last.as_ref() == Some(&message);
        self.last = Some(message.clone());
        if self.on_toasts {
            self.show_toast(message);
        } else if let Some(link) = self.link.as_mut() {
            if !repeat {
                if let Err(reason) = link.send(wire(&message)) {
                    self.fall_back(&reason);
                }
            }
        } else {
            match Link::open(&self.pipe, wire(&message), self.smooth_works) {
                Ok(link) => {
                    if !self.smooth_works {
                        crate::log::info("status goes straight to Satinbar");
                    }
                    self.smooth_works = true;
                    self.link = Some(link);
                    self.clear_toasts();
                }
                Err(reason) => self.fall_back(&reason),
            }
        }
    }

    /// Use notifications for the rest of this dictation.
    fn fall_back(&mut self, reason: &str) {
        if self.smooth_works {
            crate::log::warn(format!("status uses Windows notifications: {reason}"));
        }
        self.smooth_works = false;
        self.link = None;
        self.on_toasts = true;
        if let Some(message) = self.last.clone() {
            self.show_toast(message);
        }
    }

    fn show_toast(&mut self, message: ToastMessage) {
        self.toast_up = true;
        if let Some(ready) = self.throttle.offer(Instant::now(), message) {
            self.toasts.show(&ready);
        }
    }

    fn clear_toasts(&mut self) {
        self.throttle.clear();
        if self.toast_up {
            self.toast_up = false;
            self.toasts.clear();
        }
    }

    /// The dictation is over, so the next one picks its own way.
    fn finish(&mut self) {
        self.link = None;
        self.on_toasts = false;
        self.last = None;
    }

    fn switch_off(&mut self) {
        self.clear_toasts();
        self.finish();
    }

    fn tick(&mut self) {
        if self.link.as_ref().is_some_and(|link| !link.alive()) {
            self.fall_back("Satinbar closed the pipe");
        }
        let now = Instant::now();
        if self.throttle.take_finished(now) {
            self.toast_up = false;
            self.toasts.clear();
        }
        if let Some(ready) = self.throttle.take_due(now) {
            self.toast_up = true;
            self.toasts.show(&ready);
        }
    }
}

fn wire(message: &ToastMessage) -> Message<'_> {
    let text = message.body.as_str();
    let state = match text {
        DONE if message.step => return Message::End { text, linger: DONE_FOR },
        LISTENING => State::Listening,
        _ if message.step => State::Working,
        _ => State::Error,
    };
    Message::Status { state, text }
}

#[cfg(target_os = "windows")]
mod windows_toast {
    use super::{toast_xml, ToastMessage, EXPIRES_AFTER};
    use windows::core::{Interface, HSTRING};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::{DateTime, IReference, PropertyValue};
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_SINGLETHREADED};

    const OWN_AUMID: &str = "VoiceTyper";
    /// One tag for every message, so each replaces the one before it.
    const TAG: &str = "status";
    const POWERSHELL_AUMID: &str =
        "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe";

    pub fn prepare() -> String {
        unsafe {
            // Shell shortcut APIs need an STA thread. WinRT toasts work there too.
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
        }
        match register_own_aumid() {
            Ok(()) => {
                crate::log::info(format!("toast AUMID {OWN_AUMID}"));
                clear_leftovers();
                OWN_AUMID.to_string()
            }
            Err(err) => {
                crate::log::warn(format!(
                    "toast AUMID registration failed ({err}); using PowerShell AUMID"
                ));
                POWERSHELL_AUMID.to_string()
            }
        }
    }

    pub fn show(aumid: &str, message: &ToastMessage) {
        let xml = toast_xml(&message.title, &message.body);
        if let Err(err) = show_xml(aumid, &xml) {
            crate::log::warn(format!("toast Show failed for {aumid}: {err}"));
        }
    }

    pub fn clear(aumid: &str) {
        let id = HSTRING::from(TAG);
        let removed = ToastNotificationManager::History()
            .and_then(|history| history.RemoveGroupedTagWithId(&id, &id, &HSTRING::from(aumid)));
        if let Err(err) = removed {
            crate::log::warn(format!("toast remove failed for {aumid}: {err}"));
        }
    }

    /// Remove what an earlier run left, such as "Listening…" after a crash.
    /// Older versions set no tag, so this clears everything under our own name.
    fn clear_leftovers() {
        let cleared = ToastNotificationManager::History()
            .and_then(|history| history.ClearWithId(&HSTRING::from(OWN_AUMID)));
        if let Err(err) = cleared {
            crate::log::warn(format!("toast cleanup failed: {err}"));
        }
    }

    /// Windows counts time in 100 ns steps from the year 1601.
    fn expiry() -> windows::core::Result<IReference<DateTime>> {
        const UNIX_EPOCH_SECS: u64 = 11_644_473_600;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let at = now + EXPIRES_AFTER + std::time::Duration::from_secs(UNIX_EPOCH_SECS);
        let time = DateTime { UniversalTime: (at.as_nanos() / 100) as i64 };
        PropertyValue::CreateDateTime(time)?.cast()
    }

    fn show_xml(aumid: &str, xml: &str) -> windows::core::Result<()> {
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        toast.SetSuppressPopup(true)?;
        toast.SetTag(&HSTRING::from(TAG))?;
        toast.SetGroup(&HSTRING::from(TAG))?;
        toast.SetExpirationTime(&expiry()?)?;
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(aumid))?;
        notifier.Show(&toast)?;
        Ok(())
    }

    fn register_own_aumid() -> Result<(), String> {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

        let id = wide(OWN_AUMID);
        unsafe {
            SetCurrentProcessExplicitAppUserModelID(PCWSTR(id.as_ptr()))
                .map_err(|err| format!("SetCurrentProcessExplicitAppUserModelID: {err}"))?;
        }
        write_start_menu_shortcut()?;
        Ok(())
    }

    fn write_start_menu_shortcut() -> Result<(), String> {
        use windows::core::{Interface, PCWSTR};
        use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
        use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let exe = std::env::current_exe().map_err(|err| format!("current exe: {err}"))?;
        let link_path = start_menu_shortcut_path()?;
        if let Some(parent) = link_path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("start menu folder: {err}"))?;
        }
        let exe_wide = wide(&exe.to_string_lossy());
        let link_wide = wide(&link_path.to_string_lossy());
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|err| format!("ShellLink: {err}"))?;
            link.SetPath(PCWSTR(exe_wide.as_ptr()))
                .map_err(|err| format!("shortcut path: {err}"))?;
            let store: IPropertyStore = link
                .cast()
                .map_err(|err| format!("shortcut property store: {err}"))?;
            let value = PROPVARIANT::from(OWN_AUMID);
            store
                .SetValue(&PKEY_AppUserModel_ID, &value)
                .map_err(|err| format!("shortcut AUMID: {err}"))?;
            store.Commit().map_err(|err| format!("shortcut commit: {err}"))?;
            let file: IPersistFile = link
                .cast()
                .map_err(|err| format!("shortcut persist: {err}"))?;
            file.Save(PCWSTR(link_wide.as_ptr()), true)
                .map_err(|err| format!("shortcut save: {err}"))?;
        }
        Ok(())
    }

    fn start_menu_shortcut_path() -> Result<std::path::PathBuf, String> {
        let appdata = std::env::var_os("APPDATA").ok_or_else(|| "APPDATA is not set".to_string())?;
        Ok(std::path::PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Voice Type.lnk"))
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_xml_escapes_title_and_body() {
        assert_eq!(xml_escape("A&B<C>\"D\"'E'"), "A&amp;B&lt;C&gt;&quot;D&quot;&apos;E&apos;");
        let xml = toast_xml("Voice Type", "Listening…");
        assert!(xml.contains("template=\"ToastGeneric\""));
        assert!(xml.contains("<text>Voice Type</text>"));
        assert!(xml.contains("<text>Listening…</text>"));
        let hostile = toast_xml("A&B", "<secret>");
        assert!(hostile.contains("<text>A&amp;B</text>"));
        assert!(hostile.contains("<text>&lt;secret&gt;</text>"));
        assert!(!hostile.contains("<secret>"));
    }

    #[test]
    fn error_toasts_stay_short_and_omit_transcript_text() {
        assert_eq!(short_error_body("The local speech server returned no transcript."), "No transcript");
        assert_eq!(short_error_body("Could not open the clipboard."), "Paste failed");
        assert_eq!(short_error_body("engine exploded"), "Dictation failed");
        assert_eq!(short_error_body("Groq needs an API key in Settings"), "Check the settings");
        assert_eq!(short_error_body("Groq: the answer held no text."), "No transcript");
        let toast = error_toast("Typed: a very long transcript that must not appear");
        assert_eq!(toast.body, "Paste failed");
        assert!(!toast.body.contains("transcript"));
    }

    #[test]
    fn a_new_step_skips_the_gap_and_drops_what_was_waiting() {
        let mut throttle = ToastThrottle::new(TOAST_GAP);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(throttle.offer(at(0), listening_toast()).is_some());
        assert!(throttle.offer(at(100), listening_toast()).is_none());
        assert_eq!(throttle.offer(at(400), transcribing_toast()).unwrap().body, "Transcribing…");
        assert_eq!(throttle.offer(at(800), done_toast()).unwrap().body, "Done");
        assert_eq!(throttle.offer(at(900), listening_toast()).unwrap().body, "Listening…");
        assert!(throttle.take_due(at(900) + TOAST_GAP).is_none());
    }

    #[test]
    fn an_error_after_a_step_waits_but_is_not_lost() {
        let mut throttle = ToastThrottle::new(TOAST_GAP);
        let start = Instant::now();
        assert!(throttle.offer(start, transcribing_toast()).is_some());
        assert!(throttle.offer(start, error_toast("no speech")).is_none());
        assert_eq!(throttle.take_due(start + TOAST_GAP).unwrap().body, "No transcript");
    }

    #[test]
    fn a_cancelled_dictation_leaves_nothing_waiting() {
        let mut throttle = ToastThrottle::new(TOAST_GAP);
        let start = Instant::now();
        assert!(throttle.offer(start, listening_toast()).is_some());
        assert!(throttle.offer(start, listening_toast()).is_none());
        throttle.clear();
        assert!(throttle.take_due(start + TOAST_GAP).is_none());
        assert!(throttle.offer(start, listening_toast()).is_some());
    }

    #[test]
    fn done_is_removed_after_two_seconds_and_an_error_after_ten() {
        let mut throttle = ToastThrottle::new(TOAST_GAP);
        let start = Instant::now();
        assert!(throttle.offer(start, done_toast()).is_some());
        assert!(!throttle.take_finished(start + Duration::from_millis(1900)));
        assert!(throttle.take_finished(start + DONE_FOR));
        assert!(!throttle.take_finished(start + DONE_FOR * 2), "removed only once");

        let later = start + Duration::from_secs(60);
        assert!(throttle.offer(later, error_toast("no speech")).is_some());
        assert!(!throttle.take_finished(later + Duration::from_secs(9)));
        assert!(throttle.take_finished(later + ERROR_FOR));
    }

    #[test]
    fn an_old_timer_never_removes_a_new_dictation() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for ended in [done_toast(), error_toast("no speech")] {
            let mut throttle = ToastThrottle::new(TOAST_GAP);
            assert!(throttle.offer(at(0), ended).is_some());
            assert!(throttle.offer(at(500), listening_toast()).is_some());
            assert!(!throttle.take_finished(at(60_000)));
            assert!(throttle.offer(at(60_000), transcribing_toast()).is_some());
            assert!(!throttle.take_finished(at(120_000)));
        }
    }

    #[test]
    fn an_error_that_waited_gets_its_full_time() {
        let mut throttle = ToastThrottle::new(TOAST_GAP);
        let start = Instant::now();
        assert!(throttle.offer(start, done_toast()).is_some());
        assert!(throttle.offer(start, error_toast("no speech")).is_none());
        assert!(throttle.take_finished(start + DONE_FOR));
        let shown = start + TOAST_GAP;
        assert!(throttle.take_due(shown).is_some());
        assert!(!throttle.take_finished(shown + ERROR_FOR - Duration::from_millis(1)));
        assert!(throttle.take_finished(shown + ERROR_FOR));
    }

    #[test]
    fn throttle_sends_one_toast_then_coalesces_until_the_gap() {
        let mut throttle = ToastThrottle::new(TOAST_GAP);
        let start = Instant::now();
        let first = throttle.offer(start, listening_toast());
        assert_eq!(first.unwrap().body, "Listening…");
        assert!(throttle
            .offer(start + Duration::from_millis(400), error_toast("no transcript"))
            .is_none());
        assert!(throttle
            .offer(start + Duration::from_millis(800), error_toast("clipboard"))
            .is_none());
        assert!(throttle.take_due(start + Duration::from_millis(2000)).is_none());
        let due = throttle.take_due(start + TOAST_GAP).unwrap();
        assert_eq!(due.body, "Paste failed");
        assert!(throttle.take_due(start + TOAST_GAP + Duration::from_millis(10)).is_none());
        assert!(throttle
            .offer(start + TOAST_GAP + Duration::from_millis(10), error_toast("clipboard"))
            .is_none());
        let later = throttle
            .take_due(start + TOAST_GAP + TOAST_GAP)
            .unwrap();
        assert_eq!(later.body, "Paste failed");
    }
}

/// The whole status path against a stand-in for Satinbar.
#[cfg(all(test, target_os = "windows"))]
mod link_tests {
    use super::*;
    use crate::smooth::fake::{serve, Act, Server};

    const YES: &str = r#"{"ok":true}"#;

    #[derive(Default)]
    struct Seen(Vec<String>);

    impl Toasts for Seen {
        fn show(&mut self, message: &ToastMessage) {
            self.0.push(message.body.clone());
        }
        fn clear(&mut self) {
            self.0.push("(cleared)".into());
        }
    }

    fn router(server: &Server) -> Router<Seen> {
        Router::new(&server.name, Seen::default())
    }

    fn dictate(status: &mut Router<Seen>) {
        status.handle(listening_toast().into());
        status.handle(transcribing_toast().into());
        status.handle(done_toast().into());
    }

    /// The state and text of the next line, or its type if it has no state.
    fn next(server: &Server) -> String {
        let line = server.next();
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            return line;
        };
        let kind = value["state"].as_str().or(value["type"].as_str()).unwrap();
        format!("{kind} {}", value["text"].as_str().unwrap_or("-"))
    }

    fn expect(server: &Server, lines: &[&str]) {
        for line in lines {
            assert_eq!(next(server), *line);
        }
    }

    const NORMAL: [&str; 4] = ["listening Listening…", "working Transcribing…", "end Done", "(closed)"];

    #[test]
    fn a_dictation_goes_to_smooth_only() {
        let server = serve(1, |_, _| Act::Answer(YES));
        let mut status = router(&server);
        dictate(&mut status);
        expect(&server, &NORMAL);
        assert!(status.toasts.0.is_empty());
    }

    #[test]
    fn quick_taps_each_get_their_own_connection() {
        let server = serve(12, |_, _| Act::Answer(YES));
        let mut status = router(&server);
        for _ in 0..6 {
            status.handle(listening_toast().into());
            status.handle(ToastCommand::Clear);
            dictate(&mut status);
        }
        for _ in 0..6 {
            expect(&server, &["listening Listening…", "end -", "(closed)"]);
            expect(&server, &NORMAL);
        }
        assert!(status.toasts.0.is_empty());
    }

    #[test]
    fn an_error_is_shown_and_then_ends() {
        let server = serve(1, |_, _| Act::Answer(YES));
        let mut status = router(&server);
        status.handle(listening_toast().into());
        status.handle(error_toast("no speech heard: secret words").into());
        status.handle(ToastCommand::Failed);
        expect(&server, &["listening Listening…", "error No transcript", "end No transcript", "(closed)"]);
        assert!(status.toasts.0.is_empty());
        assert!(ERROR_LINGER <= Duration::from_secs(10), "Satinbar caps it at 10 s");
    }

    #[test]
    fn no_pipe_means_notifications_at_once() {
        let mut status = Router::new(r"\\.\pipe\voice-typer-test-missing", Seen::default());
        let start = Instant::now();
        dictate(&mut status);
        assert!(start.elapsed() < Duration::from_millis(50));
        assert_eq!(status.toasts.0, ["Listening…", "Transcribing…", "Done"]);
    }

    #[test]
    fn a_silent_smooth_costs_a_moment_and_is_asked_once_per_dictation() {
        let server = serve(1, |_, _| Act::Silence(Duration::from_millis(400)));
        let mut status = router(&server);
        let start = Instant::now();
        dictate(&mut status);
        let took = start.elapsed();
        assert!(took >= Duration::from_millis(80) && took < Duration::from_millis(250), "{took:?}");
        assert_eq!(status.toasts.0, ["Listening…", "Transcribing…", "Done"]);
        expect(&server, &["listening Listening…", "(closed)"]);
    }

    #[test]
    fn refusals_and_nonsense_mean_notifications() {
        for answer in [r#"{"ok":false,"error":"off"}"#, r#"{"ok":false}"#, "nonsense", "", r#"{"ok":1}"#] {
            let server = serve(1, move |_, _| Act::Answer(answer));
            let mut status = router(&server);
            dictate(&mut status);
            assert_eq!(status.toasts.0, ["Listening…", "Transcribing…", "Done"], "{answer}");
            expect(&server, &["listening Listening…", "(closed)"]);
        }
    }

    #[test]
    fn a_busy_or_forbidden_pipe_means_notifications() {
        let server = serve(1, |_, _| Act::Answer(YES));
        let mut first = router(&server);
        first.handle(listening_toast().into());
        let mut second = router(&server);
        let start = Instant::now();
        dictate(&mut second);
        assert!(start.elapsed() < Duration::from_millis(250));
        assert_eq!(second.toasts.0, ["Listening…", "Transcribing…", "Done"]);
        assert!(first.toasts.0.is_empty());

        let mut denied = Router::new(&crate::smooth::fake::forbidden(), Seen::default());
        dictate(&mut denied);
        assert_eq!(denied.toasts.0, ["Listening…", "Transcribing…", "Done"]);
    }

    #[test]
    fn smooth_dying_during_a_hold_switches_to_a_notification_once() {
        let server = serve(1, |_, _| Act::Die);
        let mut status = router(&server);
        // It dies after reading the line, so the answer never comes.
        status.handle(listening_toast().into());
        assert_eq!(status.toasts.0, ["Listening…"]);

        let server = serve(1, |_, at| if at == 0 { Act::Answer(YES) } else { Act::Die });
        let mut status = router(&server);
        status.handle(listening_toast().into());
        assert!(status.toasts.0.is_empty());
        status.handle(transcribing_toast().into());
        status.tick();
        status.handle(done_toast().into());
        assert_eq!(status.toasts.0, ["Transcribing…", "Done"]);
    }

    #[test]
    fn a_pipe_that_closes_while_the_key_is_held_is_noticed() {
        let (name, close) = crate::smooth::fake::answers_then_closes();
        let mut status = Router::new(&name, Seen::default());
        status.handle(listening_toast().into());
        status.tick();
        assert!(status.toasts.0.is_empty());
        close.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        for _ in 0..3 {
            status.tick();
        }
        assert_eq!(status.toasts.0, ["Listening…"]);
    }

    #[test]
    fn the_next_dictation_tries_smooth_again_and_drops_the_old_notification() {
        let server = serve(2, |client, _| Act::Answer(if client == 0 { "no" } else { YES }));
        let mut status = router(&server);
        dictate(&mut status);
        std::thread::sleep(Duration::from_millis(50));
        dictate(&mut status);
        assert_eq!(status.toasts.0, ["Listening…", "Transcribing…", "Done", "(cleared)"]);
        expect(&server, &["listening Listening…", "(closed)"]);
        expect(&server, &NORMAL);
    }

    #[test]
    fn turning_the_indicator_off_closes_the_pipe() {
        let server = serve(1, |_, _| Act::Answer(YES));
        let mut status = router(&server);
        status.handle(listening_toast().into());
        status.switch_off();
        expect(&server, &["listening Listening…", "(closed)"]);
    }

    /// Takes over a minute, so run it by name with `--ignored`.
    #[test]
    #[ignore]
    fn a_hold_of_over_a_minute_keeps_the_same_connection() {
        let server = serve(1, |_, _| Act::Answer(YES));
        let mut status = router(&server);
        status.handle(listening_toast().into());
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(65) {
            std::thread::sleep(status.wait());
            status.tick();
        }
        status.handle(transcribing_toast().into());
        status.handle(done_toast().into());
        expect(&server, &NORMAL);
        assert!(status.toasts.0.is_empty());
    }
}
