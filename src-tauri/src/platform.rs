use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertPlan {
    Empty,
    CopyOnly,
    Paste { target: isize },
}

pub fn plan_insert(text: &str, target: Option<isize>, own: Option<isize>) -> InsertPlan {
    if text.trim().is_empty() {
        return InsertPlan::Empty;
    }
    match target {
        Some(hwnd) if hwnd != 0 && Some(hwnd) != own => InsertPlan::Paste { target: hwnd },
        _ => InsertPlan::CopyOnly,
    }
}

/// True when `GetClipboardData` returns an HGLOBAL for this format.
/// GDI handles such as `CF_BITMAP` must not be passed to `GlobalSize`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn clipboard_uses_global_memory(format: u32) -> bool {
    !matches!(
        format,
        2 | 9 | 14 | 0x0080 | 0x0082 | 0x008E
    )
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn clipboard_copy_len(size: usize, max: usize) -> Option<usize> {
    if size == 0 || size > max {
        None
    } else {
        Some(size)
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn utf16_clipboard_bytes(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len().saturating_mul(2).saturating_add(2));
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes
}

pub fn next_target(
    current: Option<isize>,
    observed: Option<isize>,
    own: Option<isize>,
    listening: bool,
) -> Option<isize> {
    if listening {
        return current;
    }
    match observed {
        Some(hwnd) if hwnd != 0 && Some(hwnd) != own => Some(hwnd),
        _ => current,
    }
}

pub struct TargetState {
    pub hwnd: Option<isize>,
    pub own: Option<isize>,
    pub listening: bool,
}

impl Default for TargetState {
    fn default() -> Self {
        Self {
            hwnd: None,
            own: None,
            listening: false,
        }
    }
}

static CLIPBOARD: Mutex<()> = Mutex::new(());

pub fn insert_text(text: &str, target: Option<isize>, own: Option<isize>) -> Result<String, String> {
    let _guard = CLIPBOARD.lock().unwrap_or_else(|err| err.into_inner());
    match plan_insert(text, target, own) {
        InsertPlan::Empty => Err("Nothing to insert.".into()),
        InsertPlan::CopyOnly => {
            set_clipboard_text(text)?;
            Ok("Copied to clipboard (no external app tracked).".into())
        }
        InsertPlan::Paste { target } => {
            paste_into(text, target)?;
            Ok("Inserted into the active app.".into())
        }
    }
}

pub fn copy_text(text: &str) -> Result<(), String> {
    let _guard = CLIPBOARD.lock().unwrap_or_else(|err| err.into_inner());
    if text.is_empty() {
        return Err("Nothing to copy.".into());
    }
    set_clipboard_text(text)
}

#[cfg(target_os = "windows")]
pub fn init_com() {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe {
            let _hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
    }
}

/// Opens a page built into the app in the user's own browser.
pub fn open_in_browser(page: &'static str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows::core::{w, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let page = wide(page);
        let result = unsafe {
            ShellExecuteW(None, w!("open"), PCWSTR(page.as_ptr()), None, None, SW_SHOWNORMAL)
        };
        // Windows reports success as any value above 32.
        if result.0 as usize > 32 {
            Ok(())
        } else {
            Err("Windows could not open the page in your browser.".into())
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = page;
        Err("Opening a page needs Windows.".into())
    }
}

pub fn foreground_hwnd() -> Option<isize> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.0.is_null() {
            None
        } else {
            Some(hwnd.0 as isize)
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Windows 11 paints the title bar in this color. Windows 10 keeps its own dark one.
pub fn color_title_bar(hwnd: isize, (red, green, blue): (u8, u8, u8)) {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR};
        let color = u32::from_le_bytes([red, green, blue, 0]);
        let _ = DwmSetWindowAttribute(
            HWND(hwnd as *mut _),
            DWMWA_CAPTION_COLOR,
            &color as *const u32 as *const _,
            size_of::<u32>() as u32,
        );
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, red, green, blue);
}

/// True while the Windows lock screen is up. False if Windows does not say.
pub fn session_locked() -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::core::PWSTR;
        use windows::Win32::System::RemoteDesktop::{
            WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW,
            WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK,
        };
        let mut buffer = PWSTR::null();
        let mut size = 0u32;
        if WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut buffer, &mut size).is_err()
            || buffer.is_null()
        {
            return false;
        }
        let locked = size as usize >= std::mem::size_of::<WTSINFOEXW>() && {
            let info = std::ptr::read_unaligned(buffer.0 as *const WTSINFOEXW);
            info.Level == 1 && info.Data.WTSInfoExLevel1.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK as u32
        };
        WTSFreeMemory(buffer.0 as *mut core::ffi::c_void);
        locked
    }
    #[cfg(not(target_os = "windows"))]
    false
}

pub fn try_claim_single_instance() -> bool {
    #[cfg(target_os = "windows")]
    {
        claim_windows_mutex()
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

#[cfg(target_os = "windows")]
static INSTANCE_MUTEX: std::sync::Mutex<Option<isize>> = std::sync::Mutex::new(None);

#[cfg(target_os = "windows")]
fn claim_windows_mutex() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    let name = wide("Local\\VoiceTyper.SingleInstance");
    unsafe {
        match CreateMutexW(None, false, PCWSTR(name.as_ptr())) {
            Ok(handle) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(handle);
                    signal_existing_instance();
                    false
                } else {
                    *INSTANCE_MUTEX.lock().unwrap_or_else(|err| err.into_inner()) =
                        Some(handle.0 as isize);
                    prepare_show_event();
                    true
                }
            }
            Err(_) => true,
        }
    }
}

#[cfg(target_os = "windows")]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
static SHOW_EVENT: std::sync::Mutex<Option<isize>> = std::sync::Mutex::new(None);

#[cfg(target_os = "windows")]
fn prepare_show_event() {
    use windows::core::PCWSTR;
    use windows::Win32::System::Threading::CreateEventW;
    let name = wide("Local\\VoiceTyper.ShowSettings");
    unsafe {
        if let Ok(handle) = CreateEventW(None, false, false, PCWSTR(name.as_ptr())) {
            *SHOW_EVENT.lock().unwrap_or_else(|err| err.into_inner()) = Some(handle.0 as isize);
        }
    }
}

/// Ask the already-running Voice Type process to show Settings.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn signal_existing_instance() {
    #[cfg(target_os = "windows")]
    {
        use windows::core::PCWSTR;
        use windows::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
        let name = wide("Local\\VoiceTyper.ShowSettings");
        unsafe {
            if let Ok(handle) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) {
                let _ = SetEvent(handle);
                let _ = windows::Win32::Foundation::CloseHandle(handle);
            }
        }
    }
}

/// True when another launch asked this process to show Settings.
pub fn take_show_request() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::WaitForSingleObject;
        let handle = *SHOW_EVENT.lock().unwrap_or_else(|err| err.into_inner());
        let Some(raw) = handle else {
            return false;
        };
        unsafe { WaitForSingleObject(HANDLE(raw as *mut _), 0) == WAIT_OBJECT_0 }
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn set_start_with_windows(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        set_start_with_windows_registry(enabled)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enabled;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn set_start_with_windows_registry(enabled: bool) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_SZ,
    };

    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let value = wide("VoiceTyper");
    unsafe {
        let mut key = Default::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut key,
        )
        .ok()
        .map_err(|err| format!("Could not open the startup registry key: {err}"))?;
        let result = if enabled {
            let exe = std::env::current_exe().map_err(|err| format!("Could not find the app path: {err}"))?;
            let mut path = wide(&exe.to_string_lossy());
            let bytes = std::slice::from_raw_parts(path.as_mut_ptr() as *const u8, path.len() * 2);
            RegSetValueExW(key, PCWSTR(value.as_ptr()), Some(0), REG_SZ, Some(bytes))
                .ok()
                .map_err(|err| format!("Could not set start with Windows: {err}"))
        } else {
            match RegDeleteValueW(key, PCWSTR(value.as_ptr())).ok() {
                Ok(()) => Ok(()),
                Err(_) => Ok(()),
            }
        };
        let _ = RegCloseKey(key);
        result
    }
}

fn set_clipboard_text(text: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        with_clipboard(|| {
            let snapshot = capture_clipboard()?;
            replace_clipboard_text(text)?;
            drop(snapshot);
            Ok(())
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = text;
        Err("Clipboard access is available on Windows.".into())
    }
}

#[cfg(target_os = "windows")]
fn paste_into(text: &str, target: isize) -> Result<(), String> {
    use std::thread;
    use std::time::Duration;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::Input::KeyboardAndMouse::SendInput;
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId,
        SetForegroundWindow, ASFW_ANY,
    };

    let mut snapshot = with_clipboard(|| {
        let snapshot = capture_clipboard()?;
        replace_clipboard_text(text)?;
        Ok(snapshot)
    })?;
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let hwnd = HWND(target as *mut core::ffi::c_void);
        if GetForegroundWindow() == hwnd {
            thread::sleep(Duration::from_millis(30));
            send_ctrl_v();
            thread::sleep(Duration::from_millis(250));
        } else {
            let foreground_thread = GetWindowThreadProcessId(hwnd, None);
            let this_thread = GetCurrentThreadId();
            let attached = foreground_thread != 0 && foreground_thread != this_thread;
            if attached {
                let _ = AttachThreadInput(this_thread, foreground_thread, true);
            }
            let _ = SetForegroundWindow(hwnd);
            let _ = BringWindowToTop(hwnd);
            thread::sleep(Duration::from_millis(80));
            send_ctrl_v();
            thread::sleep(Duration::from_millis(250));
            if attached {
                let _ = AttachThreadInput(this_thread, foreground_thread, false);
            }
        }
        let _ = SendInput;
    }
    with_clipboard(|| restore_clipboard(&mut snapshot))
}

#[cfg(not(target_os = "windows"))]
fn paste_into(text: &str, target: isize) -> Result<(), String> {
    let _ = (text, target);
    Err("Insert into another app is available on Windows.".into())
}

#[cfg(target_os = "windows")]
enum ClipPayload {
    Bytes(Vec<u8>),
    Bitmap(isize),
    Palette(isize),
    EnhMetafile(isize),
}

#[cfg(target_os = "windows")]
struct ClipFormat {
    format: u32,
    payload: ClipPayload,
}

#[cfg(target_os = "windows")]
struct ClipSnapshot {
    formats: Vec<ClipFormat>,
}

#[cfg(target_os = "windows")]
impl Drop for ClipSnapshot {
    fn drop(&mut self) {
        for format in &mut self.formats {
            release_payload(&mut format.payload);
        }
    }
}

#[cfg(target_os = "windows")]
fn release_payload(payload: &mut ClipPayload) {
    use windows::Win32::Graphics::Gdi::{DeleteEnhMetaFile, DeleteObject, HENHMETAFILE, HGDIOBJ};
    match payload {
        ClipPayload::Bytes(_) => {}
        ClipPayload::Bitmap(handle) | ClipPayload::Palette(handle) => {
            if *handle != 0 {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(*handle as *mut _));
                }
                *handle = 0;
            }
        }
        ClipPayload::EnhMetafile(handle) => {
            if *handle != 0 {
                unsafe {
                    let _ = DeleteEnhMetaFile(Some(HENHMETAFILE(*handle as *mut _)));
                }
                *handle = 0;
            }
        }
    }
}

#[cfg(target_os = "windows")]
struct ClipGuard;

#[cfg(target_os = "windows")]
impl Drop for ClipGuard {
    fn drop(&mut self) {
        use windows::Win32::System::DataExchange::CloseClipboard;
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

#[cfg(target_os = "windows")]
fn with_clipboard<T>(body: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    use std::thread;
    use std::time::Duration;
    use windows::Win32::System::DataExchange::OpenClipboard;

    let mut last = "Could not open the clipboard.".to_string();
    for _ in 0..8 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            let _guard = ClipGuard;
            return body();
        }
        last = "Could not open the clipboard.".into();
        thread::sleep(Duration::from_millis(20));
    }
    Err(last)
}

#[cfg(target_os = "windows")]
fn capture_clipboard() -> Result<ClipSnapshot, String> {
    use windows::Win32::Foundation::{HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{EnumClipboardFormats, GetClipboardData};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize};

    const MAX_BYTES: usize = 2 * 1024 * 1024;
    let mut formats = Vec::new();
    let mut format = 0u32;
    loop {
        format = unsafe { EnumClipboardFormats(format) };
        if format == 0 {
            break;
        }
        let Ok(handle) = (unsafe { GetClipboardData(format) }) else {
            continue;
        };
        if handle.0.is_null() {
            continue;
        }
        if !clipboard_uses_global_memory(format) {
            if let Some(payload) = duplicate_gdi_format(format, handle) {
                formats.push(ClipFormat { format, payload });
            }
            continue;
        }
        let global = HGLOBAL(handle.0);
        let size = unsafe { GlobalSize(global) };
        let Some(size) = clipboard_copy_len(size, MAX_BYTES) else {
            continue;
        };
        let ptr = unsafe { GlobalLock(global) };
        if ptr.is_null() {
            continue;
        }
        let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, size).to_vec() };
        unsafe {
            unlock_global(global);
        }
        let _ = HANDLE(handle.0);
        formats.push(ClipFormat {
            format,
            payload: ClipPayload::Bytes(bytes),
        });
    }
    Ok(ClipSnapshot { formats })
}

#[cfg(target_os = "windows")]
fn duplicate_gdi_format(
    format: u32,
    handle: windows::Win32::Foundation::HANDLE,
) -> Option<ClipPayload> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Graphics::Gdi::{
        CopyEnhMetaFileW, CreatePalette, GetPaletteEntries, HENHMETAFILE, LOGPALETTE, PALETTEENTRY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{CopyImage, IMAGE_BITMAP, LR_CREATEDIBSECTION};

    unsafe {
        match format {
            2 | 0x0082 => {
                let copied = CopyImage(handle, IMAGE_BITMAP, 0, 0, LR_CREATEDIBSECTION).ok()?;
                if copied.0.is_null() {
                    None
                } else {
                    Some(ClipPayload::Bitmap(copied.0 as isize))
                }
            }
            14 | 0x008E => {
                let copied = CopyEnhMetaFileW(HENHMETAFILE(handle.0), None);
                if copied.0.is_null() {
                    None
                } else {
                    Some(ClipPayload::EnhMetafile(copied.0 as isize))
                }
            }
            9 => {
                let count = GetPaletteEntries(windows::Win32::Graphics::Gdi::HPALETTE(handle.0), 0, None);
                if count == 0 || count > 1024 {
                    return None;
                }
                let mut entries = vec![PALETTEENTRY::default(); count as usize];
                let written = GetPaletteEntries(
                    windows::Win32::Graphics::Gdi::HPALETTE(handle.0),
                    0,
                    Some(&mut entries),
                );
                if written == 0 {
                    return None;
                }
                entries.truncate(written as usize);
                // LOGPALETTE is a variable-length struct. Build it in a byte buffer.
                let header = 4usize;
                let mut raw = vec![0u8; header + entries.len() * std::mem::size_of::<PALETTEENTRY>()];
                raw[0..2].copy_from_slice(&0x0300u16.to_le_bytes());
                raw[2..4].copy_from_slice(&(written as u16).to_le_bytes());
                for (index, entry) in entries.iter().enumerate() {
                    let start = header + index * 4;
                    raw[start] = entry.peRed;
                    raw[start + 1] = entry.peGreen;
                    raw[start + 2] = entry.peBlue;
                    raw[start + 3] = entry.peFlags;
                }
                let created = CreatePalette(raw.as_ptr() as *const LOGPALETTE);
                if created.0.is_null() {
                    None
                } else {
                    Some(ClipPayload::Palette(created.0 as isize))
                }
            }
            _ => {
                let _ = HANDLE(handle.0);
                None
            }
        }
    }
}

#[cfg(target_os = "windows")]
unsafe fn unlock_global(global: windows::Win32::Foundation::HGLOBAL) {
    use windows::Win32::Foundation::{GetLastError, NO_ERROR};
    use windows::Win32::System::Memory::GlobalUnlock;
    // A lock count of zero makes GlobalUnlock return FALSE with NO_ERROR.
    if unsafe { GlobalUnlock(global) }.is_err() {
        let _ = unsafe { GetLastError() } == NO_ERROR;
    }
}

#[cfg(target_os = "windows")]
fn replace_clipboard_text(text: &str) -> Result<(), String> {
    use windows::Win32::System::DataExchange::EmptyClipboard;
    unsafe {
        EmptyClipboard().map_err(|err| format!("Could not update the clipboard: {err}"))?;
    }
    put_unicode(text)
}

#[cfg(target_os = "windows")]
fn restore_clipboard(snapshot: &mut ClipSnapshot) -> Result<(), String> {
    use windows::Win32::System::DataExchange::EmptyClipboard;
    unsafe {
        EmptyClipboard().map_err(|err| format!("Could not restore the clipboard: {err}"))?;
    }
    if snapshot.formats.is_empty() {
        return Ok(());
    }
    for format in &mut snapshot.formats {
        restore_format(format)?;
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn restore_format(format: &mut ClipFormat) -> Result<(), String> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::SetClipboardData;

    match &mut format.payload {
        ClipPayload::Bytes(bytes) => put_bytes(format.format, bytes),
        ClipPayload::Bitmap(handle) | ClipPayload::Palette(handle) | ClipPayload::EnhMetafile(handle) => {
            if *handle == 0 {
                return Ok(());
            }
            let raw = *handle;
            unsafe {
                match SetClipboardData(format.format, Some(HANDLE(raw as *mut _))) {
                    Ok(_) => {
                        // The clipboard owns the GDI object after a successful set.
                        *handle = 0;
                        Ok(())
                    }
                    Err(err) => Err(format!("Could not restore the clipboard: {err}")),
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn put_unicode(text: &str) -> Result<(), String> {
    put_bytes(13, &utf16_clipboard_bytes(text))
}

#[cfg(target_os = "windows")]
fn put_bytes(format: u32, bytes: &[u8]) -> Result<(), String> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::SetClipboardData;
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GMEM_MOVEABLE};

    if bytes.is_empty() {
        return Ok(());
    }
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())
            .map_err(|err| format!("Could not update the clipboard: {err}"))?;
        let ptr = GlobalLock(memory);
        if ptr.is_null() {
            global_free(memory.0);
            return Err("Could not update the clipboard.".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        unlock_global(memory);
        match SetClipboardData(format, Some(HANDLE(memory.0))) {
            Ok(_) => Ok(()),
            Err(err) => {
                global_free(memory.0);
                Err(format!("Could not update the clipboard: {err}"))
            }
        }
    }
}

#[cfg(target_os = "windows")]
extern "system" {
    fn GlobalFree(hmem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
}

#[cfg(target_os = "windows")]
fn global_free(handle: *mut core::ffi::c_void) {
    unsafe {
        GlobalFree(handle);
    }
}

#[cfg(target_os = "windows")]
fn send_ctrl_v() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT};

    let inputs = [
        key_input(0x11, false),
        key_input(0x56, false),
        key_input(0x56, true),
        key_input(0x11, true),
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(target_os = "windows")]
fn key_input(vk: u16, up: bool) -> windows::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: crate::hotkey::SELF_INJECTED_EXTRA_INFO,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_plan_copies_when_there_is_no_external_window() {
        assert_eq!(plan_insert("   ", Some(5), Some(1)), InsertPlan::Empty);
        assert_eq!(plan_insert("Hello", None, Some(1)), InsertPlan::CopyOnly);
        assert_eq!(plan_insert("Hello", Some(0), Some(1)), InsertPlan::CopyOnly);
        assert_eq!(plan_insert("Hello", Some(7), Some(7)), InsertPlan::CopyOnly);
        assert_eq!(
            plan_insert("Hello", Some(9), Some(7)),
            InsertPlan::Paste { target: 9 }
        );
    }

    #[test]
    fn target_tracking_ignores_our_window_and_freezes_while_listening() {
        assert_eq!(next_target(None, Some(4), Some(2), false), Some(4));
        assert_eq!(next_target(Some(4), Some(2), Some(2), false), Some(4));
        assert_eq!(next_target(Some(4), Some(8), Some(2), true), Some(4));
        assert_eq!(next_target(Some(4), None, Some(2), false), Some(4));
    }

    #[test]
    fn gdi_clipboard_formats_are_not_global_memory() {
        assert!(!clipboard_uses_global_memory(2)); // CF_BITMAP
        assert!(!clipboard_uses_global_memory(9)); // CF_PALETTE
        assert!(!clipboard_uses_global_memory(14)); // CF_ENHMETAFILE
        assert!(!clipboard_uses_global_memory(0x0080)); // CF_OWNERDISPLAY
        assert!(!clipboard_uses_global_memory(0x0082)); // CF_DSPBITMAP
        assert!(!clipboard_uses_global_memory(0x008E)); // CF_DSPENHMETAFILE
        assert!(clipboard_uses_global_memory(3)); // CF_METAFILEPICT is an HGLOBAL
        assert!(clipboard_uses_global_memory(8)); // CF_DIB
        assert!(clipboard_uses_global_memory(13)); // CF_UNICODETEXT
        assert!(clipboard_uses_global_memory(15)); // CF_HDROP
        assert!(clipboard_uses_global_memory(49372)); // registered format
    }

    #[test]
    fn clipboard_copy_length_rejects_empty_and_oversized_blocks() {
        assert_eq!(clipboard_copy_len(0, 2 * 1024 * 1024), None);
        assert_eq!(clipboard_copy_len(2 * 1024 * 1024 + 1, 2 * 1024 * 1024), None);
        assert_eq!(clipboard_copy_len(174_656, 2 * 1024 * 1024), Some(174_656));
    }

    #[test]
    fn unicode_clipboard_bytes_include_the_terminating_nul() {
        assert_eq!(utf16_clipboard_bytes(""), vec![0, 0]);
        assert_eq!(utf16_clipboard_bytes("Hi"), vec![b'H', 0, b'i', 0, 0, 0]);
        let wide = utf16_clipboard_bytes("é");
        assert_eq!(wide.len(), 4);
        assert_eq!(&wide[2..], &[0, 0]);
    }
}
