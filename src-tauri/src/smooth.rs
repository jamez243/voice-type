//! The direct link to Satinbar's taskbar pill: one named pipe per dictation.
//! The message format lives only in this file.
//!
//! Each message is one line of JSON and Satinbar answers each line. A closed pipe
//! clears the pill, so a crash here never leaves "Listening…" on screen.
//! Only fixed status words are sent, never dictated text.

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use serde_json::json;
use std::time::Duration;

pub const PIPE: &str = r"\\.\pipe\smooth-status-v1";

/// Satinbar's page, the only address the app opens in a browser. The README
/// has it once too, at the end.
pub const PAGE: &str = "https://github.com/jamez243/satinbar";
/// Opening the pipe and getting an answer must fit in this, or the dictation
/// uses Windows notifications instead.
const ANSWER_WITHIN: Duration = Duration::from_millis(100);
const MAX_LINE: usize = 1024;
const APP: &str = "Voice Type";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Listening,
    Working,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message<'a> {
    Status { state: State, text: &'a str },
    /// The dictation is over. The text stays for `linger`, then the pill clears.
    End { text: &'a str, linger: Duration },
    /// The dictation is over and the pill clears at once.
    Clear,
}

impl Message<'_> {
    fn to_line(self) -> String {
        let value = match self {
            Message::Status { state, text } => {
                let state = match state {
                    State::Listening => "listening",
                    State::Working => "working",
                    State::Error => "error",
                };
                json!({"v": 1, "type": "status", "app": APP, "state": state, "text": text})
            }
            Message::End { text, linger } => {
                json!({"v": 1, "type": "end", "text": text, "linger_ms": linger.as_millis() as u64})
            }
            Message::Clear => json!({"v": 1, "type": "end"}),
        };
        format!("{value}\n")
    }
}

fn check_answer(line: &[u8]) -> Result<(), String> {
    match serde_json::from_slice::<serde_json::Value>(line) {
        Ok(value) if value["ok"] == true => Ok(()),
        Ok(value) if value["ok"] == false => Err("Satinbar refused the message".into()),
        _ => Err("Satinbar sent an unknown answer".into()),
    }
}

#[cfg(target_os = "windows")]
pub use pipe::Link;

#[cfg(not(target_os = "windows"))]
pub struct Link;

#[cfg(not(target_os = "windows"))]
impl Link {
    pub fn open(_name: &str, _first: Message, _expected: bool) -> Result<Self, String> {
        Err("no pipe on this system".into())
    }
    pub fn send(&mut self, _message: Message) -> Result<(), String> {
        Err("no pipe on this system".into())
    }
    pub fn alive(&self) -> bool {
        false
    }
}

#[cfg(target_os = "windows")]
mod pipe {
    use super::{check_answer, Message, ANSWER_WITHIN, MAX_LINE};
    use std::time::{Duration, Instant};
    use windows::core::{Owned, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE, HANDLE,
        WAIT_OBJECT_0,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING,
        SECURITY_ANONYMOUS, SECURITY_SQOS_PRESENT,
    };
    use windows::Win32::System::Pipes::PeekNamedPipe;
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

    pub struct Link {
        pipe: Owned<HANDLE>,
        event: Owned<HANDLE>,
    }

    impl Link {
        /// `expected`: Satinbar served the last dictation, so a missing pipe may
        /// only be Satinbar getting ready for the next one.
        pub fn open(name: &str, first: Message, expected: bool) -> Result<Self, String> {
            let deadline = Instant::now() + ANSWER_WITHIN;
            let wide = HSTRING::from(name);
            let pipe = loop {
                // Anonymous: whoever serves the pipe cannot act as this user.
                let opened = unsafe {
                    CreateFileW(
                        &wide,
                        (GENERIC_READ | GENERIC_WRITE).0,
                        FILE_SHARE_NONE,
                        None,
                        OPEN_EXISTING,
                        FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
                        None,
                    )
                };
                match opened {
                    Ok(handle) => break unsafe { Owned::new(handle) },
                    Err(err) => {
                        let retry = err.code() == ERROR_PIPE_BUSY.to_hresult()
                            || expected && err.code() == ERROR_FILE_NOT_FOUND.to_hresult();
                        if !retry || Instant::now() >= deadline {
                            return Err("Satinbar's status pipe is not there".into());
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            };
            let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
                .map(|handle| unsafe { Owned::new(handle) })
                .map_err(|err| format!("pipe event: {err}"))?;
            let mut link = Self { pipe, event };
            link.exchange(first, deadline)?;
            Ok(link)
        }

        pub fn send(&mut self, message: Message) -> Result<(), String> {
            self.exchange(message, Instant::now() + ANSWER_WITHIN)
        }

        /// False once Satinbar has closed its end, such as after a crash.
        pub fn alive(&self) -> bool {
            unsafe { PeekNamedPipe(*self.pipe, None, 0, None, None, None) }.is_ok()
        }

        fn exchange(&mut self, message: Message, deadline: Instant) -> Result<(), String> {
            let line = message.to_line();
            if line.len() > MAX_LINE {
                return Err("status message is too long".into());
            }
            let bytes = line.as_bytes();
            let mut sent = 0;
            while sent < bytes.len() {
                let part = &bytes[sent..];
                sent += self.timed(deadline, |pipe, io| unsafe {
                    WriteFile(pipe, Some(part), None, Some(io))
                })?;
            }
            let mut answer = Vec::new();
            loop {
                let mut chunk = [0u8; 256];
                let read = self.timed(deadline, |pipe, io| unsafe {
                    ReadFile(pipe, Some(&mut chunk), None, Some(io))
                })?;
                answer.extend_from_slice(&chunk[..read]);
                if let Some(end) = answer.iter().position(|byte| *byte == b'\n') {
                    return check_answer(&answer[..end]);
                }
                if answer.len() > MAX_LINE {
                    return Err("Satinbar's answer is too long".into());
                }
            }
        }

        /// Run one read or write, and give up at the deadline.
        fn timed(
            &self,
            deadline: Instant,
            start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> windows::core::Result<()>,
        ) -> Result<usize, String> {
            let mut io = OVERLAPPED { hEvent: *self.event, ..Default::default() };
            let closed = |_| "Satinbar closed the pipe".to_string();
            if let Err(err) = start(*self.pipe, &mut io) {
                if err.code() != ERROR_IO_PENDING.to_hresult() {
                    return Err(closed(err));
                }
            }
            let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
            let in_time = unsafe { WaitForSingleObject(*self.event, left) } == WAIT_OBJECT_0;
            if !in_time {
                let _ = unsafe { CancelIoEx(*self.pipe, Some(&io)) };
            }
            // Waits for the cancel too: Windows must be done with the buffers.
            let mut moved = 0;
            let result = unsafe { GetOverlappedResult(*self.pipe, &io, &mut moved, true) };
            if !in_time {
                return Err("Satinbar did not answer in time".into());
            }
            result.map_err(closed)?;
            if moved == 0 {
                return Err("Satinbar closed the pipe".into());
            }
            Ok(moved as usize)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_a_plain_github_address() {
        let path = PAGE.strip_prefix("https://github.com/jamez243/").unwrap();
        assert!(!path.is_empty());
        assert!(path.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    }

    #[test]
    fn lines_match_the_agreed_format() {
        let parse = |message: Message| -> serde_json::Value {
            let line = message.to_line();
            assert!(line.ends_with('\n') && line.matches('\n').count() == 1 && line.len() <= MAX_LINE);
            serde_json::from_str(&line).unwrap()
        };
        assert_eq!(
            parse(Message::Status { state: State::Listening, text: "Listening…" }),
            json!({"v":1,"type":"status","app":"Voice Type","state":"listening","text":"Listening…"})
        );
        assert_eq!(
            parse(Message::Status { state: State::Working, text: "Transcribing…" }),
            json!({"v":1,"type":"status","app":"Voice Type","state":"working","text":"Transcribing…"})
        );
        assert_eq!(
            parse(Message::End { text: "Done", linger: Duration::from_secs(2) }),
            json!({"v":1,"type":"end","text":"Done","linger_ms":2000})
        );
        assert_eq!(parse(Message::Clear), json!({"v":1,"type":"end"}));
    }

    #[test]
    fn only_a_clear_yes_counts_as_an_answer() {
        assert!(check_answer(br#"{"ok":true}"#).is_ok());
        for bad in [r#"{"ok":false,"error":"x"}"#, r#"{"ok":"true"}"#, "{}", "[]", "hello", ""] {
            assert!(check_answer(bad.as_bytes()).is_err(), "{bad}");
        }
    }
}

/// A stand-in for Satinbar that tests can script.
#[cfg(all(test, target_os = "windows"))]
pub mod fake {
    use std::fs::File;
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::io::FromRawHandle;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::time::Duration;
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{PIPE_ACCESS_DUPLEX, PIPE_ACCESS_OUTBOUND};
    use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT};

    pub enum Act {
        Answer(&'static str),
        /// Keep the pipe open and say nothing for this long.
        Silence(Duration),
        Die,
    }

    pub struct Server {
        pub name: String,
        /// Every line received; "(closed)" when the client hangs up.
        pub lines: Receiver<String>,
    }

    /// Serves `clients` connections one after another, then goes away.
    /// `act` gets the connection number and the line number.
    pub fn serve(clients: usize, act: impl Fn(usize, usize) -> Act + Send + 'static) -> Server {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            r"\\.\pipe\voice-typer-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let (tx, lines) = channel();
        let (ready_tx, ready) = channel();
        let wide = HSTRING::from(&name);
        std::thread::spawn(move || {
            for client in 0..clients {
                let handle = unsafe {
                    CreateNamedPipeW(&wide, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, None)
                };
                assert!(!handle.is_invalid());
                let _ = ready_tx.send(());
                let _ = unsafe { ConnectNamedPipe(handle, None) };
                let file = unsafe { File::from_raw_handle(handle.0) };
                let mut out = file.try_clone().unwrap();
                for (at, line) in BufReader::new(file).lines().enumerate() {
                    let Ok(line) = line else { break };
                    let _ = tx.send(line);
                    match act(client, at) {
                        Act::Answer(text) => {
                            let _ = out.write_all(format!("{text}\n").as_bytes());
                        }
                        Act::Silence(time) => std::thread::sleep(time),
                        Act::Die => break,
                    }
                }
                let _ = tx.send("(closed)".into());
            }
        });
        ready.recv().unwrap();
        Server { name, lines }
    }

    /// A pipe that exists but refuses to be opened for writing.
    pub fn forbidden() -> String {
        let name = format!(r"\\.\pipe\voice-typer-test-{}-forbidden", std::process::id());
        let handle = unsafe {
            CreateNamedPipeW(&HSTRING::from(&name), PIPE_ACCESS_OUTBOUND, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, None)
        };
        assert!(!handle.is_invalid());
        name
    }

    /// Answers one line, then hangs up when told to.
    pub fn answers_then_closes() -> (String, Sender<()>) {
        let name = format!(r"\\.\pipe\voice-typer-test-{}-closes", std::process::id());
        let handle = unsafe {
            CreateNamedPipeW(&HSTRING::from(&name), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, None)
        };
        assert!(!handle.is_invalid());
        let file = unsafe { File::from_raw_handle(handle.0) };
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            use std::os::windows::io::AsRawHandle;
            let raw = windows::Win32::Foundation::HANDLE(file.as_raw_handle());
            let _ = unsafe { ConnectNamedPipe(raw, None) };
            let mut reader = BufReader::new(file);
            reader.read_line(&mut String::new()).unwrap();
            reader.get_mut().write_all(b"{\"ok\":true}\n").unwrap();
            let _ = rx.recv();
        });
        (name, tx)
    }

    impl Server {
        pub fn next(&self) -> String {
            self.lines.recv_timeout(Duration::from_secs(5)).expect("a line")
        }
    }
}
