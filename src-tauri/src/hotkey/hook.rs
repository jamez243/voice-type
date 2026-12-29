//! Global dictation keys.
//!
//! `RegisterHotKey` only reports key-down, so Windows uses a low-level
//! keyboard hook (`WH_KEYBOARD_LL`) and this module's pure state machine
//! decides hold versus double-tap. The hook callback only posts key events.
//! A worker thread runs the state machine so a slow dictation cannot make
//! Windows silently remove the hook.

use super::binding::Binding;
#[cfg(target_os = "windows")]
use super::binding::{is_modifier_vk, matches_binding, KeyEvent, Mods};
use super::state::{DictationCommand, HotkeyInput, Machine, Timing};
#[cfg(target_os = "windows")]
use super::state::Phase;
#[cfg(target_os = "windows")]
use super::state::classify;
use std::sync::atomic::AtomicBool;
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
#[cfg(target_os = "windows")]
use std::sync::mpsc::SyncSender;
#[cfg(target_os = "windows")]
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Stamp on keys Voice Type injects itself, such as Ctrl+V.
/// Peripheral software (Logi Options+, G HUB, Razer Synapse, AutoHotkey)
/// also marks remapped keys as injected, so the hook ignores only this stamp.
#[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
pub const SELF_INJECTED_EXTRA_INFO: usize = 0x5654_5950;

/// A new down this long after the last event for a key we still think is held
/// means the key-up was missed. Auto-repeat arrives much sooner than this.
#[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
pub const STUCK_DOWN_GAP_MS: u64 = 700;

/// True when a low-level hook event came from Voice Type's own `SendInput`.
#[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
pub fn is_self_injected(extra_info: usize) -> bool {
    extra_info == SELF_INJECTED_EXTRA_INFO
}

/// True when a down should close a press whose key-up never arrived.
#[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
pub fn missed_key_up(already_down: bool, last_event_ms: u64, now_ms: u64) -> bool {
    already_down && now_ms.saturating_sub(last_event_ms) >= STUCK_DOWN_GAP_MS
}

pub struct ActiveBindings {
    pub global: Binding,
    pub single: Option<Binding>,
    pub timing: Timing,
}

impl Default for ActiveBindings {
    fn default() -> Self {
        Self {
            global: Binding::f17(),
            single: Some(Binding::ctrl_alt_v()),
            timing: Timing::default(),
        }
    }
}

pub enum HookInbox {
    Button,
    Update(ActiveBindings),
    Shutdown,
}

pub fn spawn(
    initial: ActiveBindings,
    out: Sender<DictationCommand>,
    inbox: Receiver<HookInbox>,
    paused: std::sync::Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        #[cfg(target_os = "windows")]
        if !cfg!(test) {
            run_windows(initial, out, inbox, paused);
            return;
        }
        let _ = paused;
        run_inbox(initial, out, inbox);
    })
}

fn run_inbox(initial: ActiveBindings, out: Sender<DictationCommand>, inbox: Receiver<HookInbox>) {
    let mut machine = Machine::new(initial.timing);
    let bindings = initial;
    let started = Instant::now();
    let _ = (&bindings.global, &bindings.single);
    loop {
        let now = elapsed_ms(started);
        emit(&mut machine, &out, HotkeyInput::Tick { time_ms: now });
        match inbox.recv_timeout(Duration::from_millis(30)) {
            Ok(HookInbox::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
            Ok(HookInbox::Update(next)) => {
                machine.set_timing(next.timing);
            }
            Ok(HookInbox::Button) => {
                let time_ms = elapsed_ms(started);
                emit(&mut machine, &out, HotkeyInput::ToggleDown { time_ms });
            }
        }
    }
}

fn emit(machine: &mut Machine, out: &Sender<DictationCommand>, input: HotkeyInput) {
    let before = machine.phase();
    let commands = machine.handle(input);
    if machine.phase() != before || !commands.is_empty() {
        crate::log::info(format!(
            "hotkey {:?} -> {:?} commands={commands:?}",
            before,
            machine.phase()
        ));
    }
    for command in commands {
        let _ = out.send(command);
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis() as u64
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
struct RawKey {
    vk: u32,
    down: bool,
    injected: bool,
    extra_info: usize,
}

#[cfg(target_os = "windows")]
static GLOBAL_VK: AtomicU32 = AtomicU32::new(0x80);
#[cfg(target_os = "windows")]
static GLOBAL_MODS: AtomicU32 = AtomicU32::new(0);
#[cfg(target_os = "windows")]
static SINGLE_VK: AtomicU32 = AtomicU32::new(0x56);
#[cfg(target_os = "windows")]
static SINGLE_MODS: AtomicU32 = AtomicU32::new(0b0011);
#[cfg(target_os = "windows")]
static HOOK_STOP: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "windows")]
fn store_swallow(bindings: &ActiveBindings) {
    GLOBAL_VK.store(bindings.global.vk, Ordering::Relaxed);
    GLOBAL_MODS.store(pack_mods(&bindings.global), Ordering::Relaxed);
    if let Some(single) = bindings.single {
        SINGLE_VK.store(single.vk, Ordering::Relaxed);
        SINGLE_MODS.store(pack_mods(&single), Ordering::Relaxed);
    } else {
        SINGLE_VK.store(0, Ordering::Relaxed);
        SINGLE_MODS.store(0, Ordering::Relaxed);
    }
}

#[cfg(target_os = "windows")]
fn pack_mods(binding: &Binding) -> u32 {
    (binding.ctrl as u32)
        | ((binding.alt as u32) << 1)
        | ((binding.shift as u32) << 2)
        | ((binding.win as u32) << 3)
}

#[cfg(target_os = "windows")]
fn current_mod_bits() -> u32 {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let down = |vk: i32| unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 };
    (down(0x11) as u32)
        | ((down(0x12) as u32) << 1)
        | ((down(0x10) as u32) << 2)
        | (((down(0x5B) || down(0x5C)) as u32) << 3)
}

#[cfg(target_os = "windows")]
fn should_swallow(vk: u32) -> bool {
    let mods = current_mod_bits();
    let global = vk == GLOBAL_VK.load(Ordering::Relaxed) && mods == GLOBAL_MODS.load(Ordering::Relaxed);
    let single_vk = SINGLE_VK.load(Ordering::Relaxed);
    let single = single_vk != 0 && vk == single_vk && mods == SINGLE_MODS.load(Ordering::Relaxed);
    global || single
}

#[cfg(target_os = "windows")]
#[derive(Default)]
struct ModTrack {
    ctrl: u8,
    alt: u8,
    shift: u8,
    win: u8,
}

#[cfg(target_os = "windows")]
impl ModTrack {
    fn snapshot(&self) -> Mods {
        Mods {
            ctrl: self.ctrl > 0,
            alt: self.alt > 0,
            shift: self.shift > 0,
            win: self.win > 0,
        }
    }

    fn update(&mut self, vk: u32, down: bool) {
        let slot = match vk {
            0x11 | 0xA2 | 0xA3 => Some(&mut self.ctrl),
            0x12 | 0xA4 | 0xA5 => Some(&mut self.alt),
            0x10 | 0xA0 | 0xA1 => Some(&mut self.shift),
            0x5B | 0x5C => Some(&mut self.win),
            _ => None,
        };
        if let Some(slot) = slot {
            if down {
                *slot = slot.saturating_add(1);
            } else {
                *slot = slot.saturating_sub(1);
            }
        }
    }
}

#[cfg(target_os = "windows")]
static KEY_TX: OnceLock<SyncSender<RawKey>> = OnceLock::new();
#[cfg(target_os = "windows")]
static KEY_DROPPED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "windows")]
fn run_windows(
    initial: ActiveBindings,
    out: Sender<DictationCommand>,
    inbox: Receiver<HookInbox>,
    paused: Arc<AtomicBool>,
) {
    let (key_tx, key_rx) = std::sync::mpsc::sync_channel::<RawKey>(256);
    let _ = KEY_TX.set(key_tx);
    HOOK_STOP.store(false, Ordering::Relaxed);
    store_swallow(&initial);
    let worker = thread::spawn(move || {
        run_key_worker(initial, out, inbox, key_rx, paused);
    });
    pump_hook_thread();
    let _ = worker.join();
}

#[cfg(target_os = "windows")]
fn run_key_worker(
    initial: ActiveBindings,
    out: Sender<DictationCommand>,
    inbox: Receiver<HookInbox>,
    keys: Receiver<RawKey>,
    paused: Arc<AtomicBool>,
) {
    let mut machine = Machine::new(initial.timing);
    let mut bindings = initial;
    let mut mods = ModTrack::default();
    let mut held: Vec<(u32, u64, bool)> = Vec::new();
    let started = Instant::now();
    let mut was_paused = false;
    crate::log::info("hotkey worker started");
    loop {
        let now = elapsed_ms(started);
        if KEY_DROPPED.swap(false, Ordering::Relaxed) {
            crate::log::warn("keyboard hook dropped a key event because the queue was full");
        }
        let paused_now = paused.load(Ordering::Relaxed);
        if paused_now && !was_paused {
            for command in machine.force_idle() {
                let _ = out.send(command);
            }
            held.clear();
            crate::log::info("hotkey machine returned to idle because dictation was paused");
        }
        was_paused = paused_now;
        if !paused_now {
            emit(&mut machine, &out, HotkeyInput::Tick { time_ms: now });
        }
        recover_released_keys(&mut held, &mut mods, &mut machine, &bindings, &out, now, &paused);
        recover_stuck_hold(&held, &mut machine, &bindings, &out, now, &paused);
        loop {
            match inbox.try_recv() {
                Ok(HookInbox::Shutdown) => {
                    crate::log::info("hotkey worker stopped");
                    HOOK_STOP.store(true, Ordering::Relaxed);
                    return;
                }
                Ok(HookInbox::Update(next)) => {
                    machine.set_timing(next.timing);
                    store_swallow(&next);
                    bindings = next;
                    crate::log::info("hotkey bindings updated");
                }
                Ok(HookInbox::Button) => {
                    if !paused.load(Ordering::Relaxed) {
                        let time_ms = elapsed_ms(started);
                        emit(&mut machine, &out, HotkeyInput::ToggleDown { time_ms });
                    }
                }
                Err(_) => break,
            }
        }
        match keys.recv_timeout(Duration::from_millis(20)) {
            Ok(key) => on_raw_key(
                key,
                &mut held,
                &mut mods,
                &mut machine,
                &bindings,
                &out,
                elapsed_ms(started),
                &paused,
            ),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(target_os = "windows")]
fn on_raw_key(
    key: RawKey,
    held: &mut Vec<(u32, u64, bool)>,
    mods: &mut ModTrack,
    machine: &mut Machine,
    bindings: &ActiveBindings,
    out: &Sender<DictationCommand>,
    now: u64,
    paused: &AtomicBool,
) {
    let configured = key.vk == bindings.global.vk
        || bindings.single.is_some_and(|binding| binding.vk == key.vk);
    let last = held
        .iter()
        .find(|(vk, _, _)| *vk == key.vk)
        .map(|(_, at, _)| *at);
    let repeat_down = key.down
        && last.is_some_and(|last_ms| !missed_key_up(true, last_ms, now));
    if configured && !repeat_down {
        crate::log::info(format!(
            "key vk={} down={} injected={} extra={}",
            key.vk, key.down, key.injected, key.extra_info
        ));
    }
    if key.down {
        if let Some(last_ms) = last {
            if missed_key_up(true, last_ms, now) {
                crate::log::warn(format!("missed key-up for vk={}, recovering", key.vk));
                held.retain(|(vk, _, _)| *vk != key.vk);
                if !paused.load(Ordering::Relaxed) {
                    dispatch_key(key.vk, false, false, mods, machine, bindings, out, now);
                }
            } else {
                if let Some(slot) = held.iter_mut().find(|(vk, _, _)| *vk == key.vk) {
                    slot.1 = now;
                }
                return;
            }
        }
        held.push((key.vk, now, key.injected));
    } else {
        held.retain(|(vk, _, _)| *vk != key.vk);
    }
    if paused.load(Ordering::Relaxed) {
        if is_modifier_vk(key.vk) {
            mods.update(key.vk, key.down);
        }
        return;
    }
    dispatch_key(key.vk, key.down, false, mods, machine, bindings, out, now);
}

#[cfg(target_os = "windows")]
fn dispatch_key(
    vk: u32,
    down: bool,
    repeat: bool,
    mods: &mut ModTrack,
    machine: &mut Machine,
    bindings: &ActiveBindings,
    out: &Sender<DictationCommand>,
    now: u64,
) {
    if is_modifier_vk(vk) {
        mods.update(vk, down);
        return;
    }
    let event = KeyEvent {
        vk,
        down,
        repeat,
        mods: mods.snapshot(),
        time_ms: now,
    };
    if let Some(input) = classify(&bindings.global, bindings.single.as_ref(), &event) {
        emit(machine, out, input);
    } else {
        let _ = matches_binding(&bindings.global, bindings.single.as_ref(), &event);
    }
}

#[cfg(target_os = "windows")]
fn recover_released_keys(
    held: &mut Vec<(u32, u64, bool)>,
    mods: &mut ModTrack,
    machine: &mut Machine,
    bindings: &ActiveBindings,
    out: &Sender<DictationCommand>,
    now: u64,
    paused: &AtomicBool,
) {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // Injected remapper keys often do not update GetAsyncKeyState, so only
    // physical keys use this check. Injected keys recover from a later down.
    let stuck: Vec<u32> = held
        .iter()
        .filter(|(vk, last, injected)| {
            if *injected {
                return false;
            }
            let async_down = unsafe { GetAsyncKeyState(*vk as i32) } as u16 & 0x8000 != 0;
            !async_down && now.saturating_sub(*last) >= STUCK_DOWN_GAP_MS
        })
        .map(|(vk, _, _)| *vk)
        .collect();
    for vk in stuck {
        crate::log::warn(format!("vk={vk} is up but was still marked held; recovering"));
        held.retain(|(held_vk, _, _)| *held_vk != vk);
        release_missed(vk, mods, machine, bindings, out, now, paused);
    }
}

/// Act on a key-up that never arrived. Win+L is the common case: the lock
/// screen gets the Win key-up, and Win must not stay marked as held after it,
/// or the dictation key no longer matches.
#[cfg(target_os = "windows")]
fn release_missed(
    vk: u32,
    mods: &mut ModTrack,
    machine: &mut Machine,
    bindings: &ActiveBindings,
    out: &Sender<DictationCommand>,
    now: u64,
    paused: &AtomicBool,
) {
    if is_modifier_vk(vk) {
        mods.update(vk, false);
    } else if !paused.load(Ordering::Relaxed) {
        let mut none = ModTrack::default();
        dispatch_key(vk, false, false, &mut none, machine, bindings, out, now);
    }
}

#[cfg(target_os = "windows")]
fn recover_stuck_hold(
    held: &[(u32, u64, bool)],
    machine: &mut Machine,
    bindings: &ActiveBindings,
    out: &Sender<DictationCommand>,
    now: u64,
    paused: &AtomicBool,
) {
    if paused.load(Ordering::Relaxed) {
        return;
    }
    if !matches!(machine.phase(), Phase::Holding { .. }) {
        return;
    }
    if held.iter().any(|(vk, _, _)| *vk == bindings.global.vk) {
        return;
    }
    crate::log::warn("dictation was still holding after the global key was released; committing");
    emit(
        machine,
        out,
        HotkeyInput::GlobalUp { time_ms: now },
    );
}

#[cfg(target_os = "windows")]
fn pump_hook_thread() {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, TranslateMessage, MSG,
        PM_REMOVE, QS_ALLINPUT, WM_QUIT,
    };

    let mut hook = install_hook();
    let mut last_install = Instant::now();
    loop {
        if HOOK_STOP.load(Ordering::Relaxed) {
            if let Some(existing) = hook.take() {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx(existing);
                }
            }
            crate::log::info("keyboard hook stopped");
            return;
        }
        if hook.is_none() {
            crate::log::warn("keyboard hook missing; reinstalling");
            hook = install_hook();
            last_install = Instant::now();
        } else if last_install.elapsed() >= Duration::from_secs(20) {
            crate::log::info("periodic keyboard hook reinstall");
            if let Some(existing) = hook.take() {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx(existing);
                }
            }
            hook = install_hook();
            last_install = Instant::now();
        }
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    if let Some(existing) = hook.take() {
                        let _ = windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx(existing);
                    }
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = MsgWaitForMultipleObjects(None, false, 15, QS_ALLINPUT);
        }
    }
}

#[cfg(target_os = "windows")]
fn install_hook() -> Option<windows::Win32::UI::WindowsAndMessaging::HHOOK> {
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowsHookExW, WH_KEYBOARD_LL};

    unsafe {
        let module = match GetModuleHandleW(None) {
            Ok(module) => module,
            Err(err) => {
                crate::log::warn(format!("GetModuleHandleW failed: {err}"));
                return None;
            }
        };
        let instance = HINSTANCE(module.0);
        match SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), Some(instance), 0) {
            Ok(hook) => {
                crate::log::info("keyboard hook installed");
                Some(hook)
            }
            Err(err) => {
                crate::log::warn(format!("keyboard hook install failed: {err}"));
                None
            }
        }
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn hook_proc(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_UP, HC_ACTION,
    };

    let mut swallow = false;
    if code == HC_ACTION as i32 {
        let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if !is_self_injected(info.dwExtraInfo) {
            let key = RawKey {
                vk: info.vkCode,
                down: !info.flags.contains(LLKHF_UP),
                injected: info.flags.contains(LLKHF_INJECTED),
                extra_info: info.dwExtraInfo,
            };
            if let Some(tx) = KEY_TX.get() {
                if tx.try_send(key).is_err() {
                    KEY_DROPPED.store(true, Ordering::Relaxed);
                }
            }
            swallow = should_swallow(key.vk);
        }
        let _ = wparam;
    }
    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(None, code, wparam, lparam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn button_toggles_through_the_hook_thread() {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (in_tx, in_rx) = mpsc::channel();
        let paused = std::sync::Arc::new(AtomicBool::new(false));
        let handle = spawn(ActiveBindings::default(), cmd_tx, in_rx, paused);
        in_tx.send(HookInbox::Button).unwrap();
        let first = cmd_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(first, DictationCommand::ToggleOn);
        in_tx.send(HookInbox::Button).unwrap();
        let second = cmd_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(second, DictationCommand::ToggleOff);
        in_tx.send(HookInbox::Shutdown).unwrap();
        handle.join().unwrap();
    }

    #[test]
    fn only_voice_typer_extra_info_is_ignored() {
        assert_eq!(SELF_INJECTED_EXTRA_INFO, 0x5654_5950);
        assert!(is_self_injected(SELF_INJECTED_EXTRA_INFO));
        assert!(!is_self_injected(0));
        assert!(!is_self_injected(1));
        assert!(!is_self_injected(0x5654_5951));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn f17_still_works_after_win_l_hides_the_key_ups() {
        let (out, commands) = mpsc::channel();
        let bindings = ActiveBindings::default();
        let mut machine = Machine::new(bindings.timing);
        let mut mods = ModTrack::default();
        let running = AtomicBool::new(false);
        for vk in [0x5B, 0x4C] {
            dispatch_key(vk, true, false, &mut mods, &mut machine, &bindings, &out, 0);
        }
        for vk in [0x5B, 0x4C] {
            release_missed(vk, &mut mods, &mut machine, &bindings, &out, 1_000, &running);
        }
        dispatch_key(0x80, true, false, &mut mods, &mut machine, &bindings, &out, 2_000);
        dispatch_key(0x80, false, false, &mut mods, &mut machine, &bindings, &out, 3_000);
        let sent: Vec<_> = commands.try_iter().collect();
        assert_eq!(sent, [DictationCommand::StartHold, DictationCommand::CommitHold]);
    }

    #[test]
    fn a_late_down_counts_as_a_missed_key_up() {
        assert!(!missed_key_up(false, 0, 5_000));
        assert!(!missed_key_up(true, 1_000, 1_200));
        assert!(missed_key_up(true, 1_000, 1_000 + STUCK_DOWN_GAP_MS));
    }
}
