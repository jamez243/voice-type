mod ask;
mod audio;
mod config;
mod engine;
mod fidelity;
mod hotkey;
mod keep_loaded;
mod languages;
mod lists;
mod log;
mod platform;
mod rambler;
mod s1_mini;
mod secret;
mod services;
mod smooth;
mod speech;
mod toast;

use crate::config::AppConfig;
use crate::engine::{bindings_from, EngineEvent};
use crate::hotkey::HookInbox;
use crate::languages::Language;
use crate::platform::TargetState;
use crate::services::Use;
use raw_window_handle::HasWindowHandle;
#[cfg(target_os = "windows")]
use raw_window_handle::RawWindowHandle;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tauri::{Emitter, Manager, WindowEvent};

/// The page background, --bg in styles.css, so the title bar matches it.
const PAGE_COLOR: (u8, u8, u8) = (0x14, 0x15, 0x1f);

struct AppState {
    config: Arc<Mutex<AppConfig>>,
    targets: Arc<Mutex<TargetState>>,
    hook: Sender<HookInbox>,
    paused: Arc<AtomicBool>,
    last_transcript: Arc<Mutex<String>>,
    settings_changed: Sender<()>,
}

#[derive(Clone, Serialize)]
struct ListeningPayload {
    active: bool,
    mode: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TranscriptPayload {
    text: String,
    is_final: bool,
    cancelled: bool,
}

/// The settings for the page: which keys are saved, but never the keys.
fn page_view(config: &AppConfig) -> Value {
    let mut view = json!(config);
    let mut info = json!({});
    for (name, for_, choice) in [("speech", Use::Speech, &config.speech), ("cleanup", Use::Cleanup, &config.cleanup)] {
        if let Some(part) = view[name].as_object_mut() {
            part.remove("keys");
            part.insert("savedKeys".into(), json!(choice.keys.keys().collect::<Vec<_>>()));
        }
        let place = services::place(for_, choice);
        let address = choice.server(for_, choice.service()).address;
        info[name] = json!({
            "place": place.text,
            "leaves": place.leaves,
            "problem": services::ready(for_, choice).err(),
            "home": ai_providers::on_home_network(&address),
        });
    }
    view["info"] = info;
    view
}

/// Changes the settings, saves them, and tells the parts that use them.
fn edit(state: &AppState, change: impl FnOnce(&mut AppConfig) -> Result<(), String>) -> Result<Value, String> {
    let mut current = state.config.lock().unwrap_or_else(|err| err.into_inner());
    let mut config = current.clone();
    change(&mut config)?;
    let config = config::normalize(config)?;
    config::save(&config)?;
    let new_cleanup = current.cleanup != config.cleanup;
    *current = config.clone();
    drop(current);
    let _ = state.hook.send(HookInbox::Update(bindings_from(&config)));
    let _ = state.settings_changed.send(());
    if new_cleanup {
        engine::warm_up(&config);
    }
    crate::log::info("settings saved");
    Ok(page_view(&config))
}

#[tauri::command]
fn get_config(state: tauri::State<'_, AppState>) -> Value {
    page_view(&state.config.lock().unwrap_or_else(|err| err.into_inner()))
}

#[tauri::command]
fn save_config(state: tauri::State<'_, AppState>, config: AppConfig) -> Result<Value, String> {
    let startup = config.start_with_windows;
    let view = edit(&state, |saved| {
        let (mut speech, mut cleanup) = (saved.speech.clone(), saved.cleanup.clone());
        speech.take_page(config.speech.clone());
        cleanup.take_page(config.cleanup.clone());
        *saved = AppConfig { speech, cleanup, ..config };
        Ok(())
    })?;
    if let Err(err) = platform::set_start_with_windows(startup) {
        crate::log::warn(err);
    }
    Ok(view)
}

#[tauri::command]
fn list_services() -> Value {
    json!({ "speech": services::entries(Use::Speech), "cleanup": services::entries(Use::Cleanup) })
}

#[tauri::command]
fn set_address(state: tauri::State<'_, AppState>, part: Use, service: String, address: String) -> Result<Value, String> {
    edit(&state, |config| config.choice_mut(part).set_address(part, &service, &address))
}

#[tauri::command]
fn set_key(state: tauri::State<'_, AppState>, part: Use, service: String, address: String, key: String) -> Result<Value, String> {
    edit(&state, |config| config.choice_mut(part).set_key(part, &service, &address, &key))
}

/// Runs away from the window, which would freeze while a server is slow.
async fn in_background(state: &AppState, work: impl FnOnce(AppConfig) -> Result<Value, String> + Send + 'static) -> Result<Value, String> {
    let config = state.config.lock().unwrap_or_else(|err| err.into_inner()).clone();
    tauri::async_runtime::spawn_blocking(move || work(config)).await.map_err(|_| "The check stopped early".to_string())?
}

#[tauri::command]
async fn list_models(state: tauri::State<'_, AppState>, part: Use) -> Result<Value, String> {
    in_background(&state, move |config| services::models(part, config.choice(part)).map(|names| json!(names))).await
}

#[tauri::command]
async fn test_service(state: tauri::State<'_, AppState>, part: Use) -> Result<Value, String> {
    in_background(&state, move |config| engine::test(part, &config).map(|text| json!(text))).await
}
#[tauri::command]
fn list_languages(query: String) -> Vec<Language> {
    languages::filter(&query)
}

#[tauri::command]
fn list_input_devices() -> Vec<String> {
    audio::list_input_devices()
}

#[tauri::command]
fn toggle_dictation(state: tauri::State<'_, AppState>) {
    let _ = state.hook.send(HookInbox::Button);
}

#[tauri::command]
fn insert_into_app(state: tauri::State<'_, AppState>, text: String) -> Result<String, String> {
    let targets = state.targets.lock().unwrap_or_else(|err| err.into_inner());
    platform::insert_text(&text, targets.hwnd, targets.own)
}

#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    platform::copy_text(&text)
}

/// Takes no address, so the settings page cannot open anything else.
#[tauri::command]
fn open_satinbar_page() -> Result<(), String> {
    platform::open_in_browser(smooth::PAGE)
}


#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    release_hotkey(&app);
    app.exit(0);
}

fn release_hotkey(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        let _ = state.hook.send(HookInbox::Shutdown);
    }
}

/// The installer calls this if the user wants Voice Type to start at sign-in.
const START_AT_SIGN_IN: &str = "--start-at-sign-in";

fn start_at_sign_in() -> Result<(), String> {
    let mut config = config::load();
    config.start_with_windows = true;
    config::save(&config)?;
    platform::set_start_with_windows(true)
}

pub fn run() {
    if std::env::args().any(|arg| arg == START_AT_SIGN_IN) {
        if let Err(err) = start_at_sign_in() {
            crate::log::warn(err);
        }
        return;
    }
    crate::log::info("Voice Type starting");
    if !platform::try_claim_single_instance() {
        crate::log::info("another instance is already running; asked it to show Settings");
        return;
    }
    tauri::Builder::default()
        .setup(|app| {
            let mut loaded = config::load();
            // It starts hidden in the tray, so a new user would see nothing.
            let first_start = !loaded.settings_shown;
            if first_start {
                loaded.settings_shown = true;
                if let Err(err) = config::save(&loaded) {
                    crate::log::warn(err);
                }
            } else {
                match config::update_file(&config::config_path(), &loaded) {
                    Ok(true) => crate::log::info("brought the settings file up to date"),
                    Ok(false) => {}
                    Err(err) => crate::log::warn(err),
                }
            }
            if let Err(err) = platform::set_start_with_windows(loaded.start_with_windows) {
                crate::log::warn(err);
            }
            engine::warm_up(&loaded);
            let config = Arc::new(Mutex::new(loaded.clone()));
            let targets = Arc::new(Mutex::new(TargetState::default()));
            let paused = Arc::new(AtomicBool::new(false));
            let last_transcript = Arc::new(Mutex::new(String::new()));
            if let Some(window) = app.get_webview_window("main") {
                if let Some(hwnd) = own_hwnd(&window) {
                    targets.lock().unwrap_or_else(|err| err.into_inner()).own = Some(hwnd);
                    platform::color_title_bar(hwnd, PAGE_COLOR);
                }
                let _ = window.hide();
                let watched = window.clone();
                let hide_app = app.handle().clone();
                window.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = hide_app.emit("persist-settings", ());
                        let _ = watched.hide();
                        crate::log::info("settings window hidden to tray");
                    }
                });
            }
            let (hook_tx, hook_rx) = std::sync::mpsc::channel();
            let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
            hotkey::spawn(
                bindings_from(&loaded),
                cmd_tx,
                hook_rx,
                paused.clone(),
            );
            let app_handle = app.handle().clone();
            let engine_config = config.clone();
            let engine_targets = targets.clone();
            let transcript_slot = last_transcript.clone();
            let toasts = toast::spawn_worker(config.clone());
            let settings_changed = keep_loaded::spawn(config.clone());
            thread::spawn(move || {
                engine::run(cmd_rx, engine_config, engine_targets, move |event| {
                    if let EngineEvent::Transcript {
                        text,
                        is_final: true,
                        cancelled: false,
                    } = &event
                    {
                        *transcript_slot.lock().unwrap_or_else(|err| err.into_inner()) = text.clone();
                    }
                    emit_engine(&app_handle, event, &toasts);
                });
            });
            let poll_targets = targets.clone();
            thread::spawn(move || loop {
                thread::sleep(Duration::from_millis(400));
                let mut state = poll_targets.lock().unwrap_or_else(|err| err.into_inner());
                let observed = platform::foreground_hwnd();
                state.hwnd = platform::next_target(state.hwnd, observed, state.own, state.listening);
            });
            let show_app = app.handle().clone();
            thread::spawn(move || loop {
                thread::sleep(Duration::from_millis(250));
                if platform::take_show_request() {
                    show_settings(&show_app);
                }
            });
            app.manage(AppState {
                config,
                targets,
                hook: hook_tx,
                paused,
                last_transcript,
                settings_changed,
            });
            if let Err(err) = install_tray(app.handle()) {
                crate::log::warn(format!("tray: {err}"));
            }
            if first_start {
                show_settings(app.handle());
            }
            crate::log::info("started hidden in the tray");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            list_languages,
            list_input_devices,
            list_services,
            set_address,
            set_key,
            list_models,
            test_service,
            toggle_dictation,
            insert_into_app,
            copy_text,
            open_satinbar_page,
            quit_app
        ])
        .run(tauri::generate_context!())
        .expect("error while running Voice Type");
}

fn emit_engine(
    app: &tauri::AppHandle,
    event: EngineEvent,
    toasts: &std::sync::mpsc::Sender<toast::ToastCommand>,
) {
    match event {
        EngineEvent::Status(text) => {
            let _ = app.emit("dictation-status", text);
        }
        EngineEvent::Listening { active, mode } => {
            if active {
                let _ = toasts.send(toast::listening_toast().into());
            }
            let _ = app.emit("dictation-listening", ListeningPayload { active, mode });
        }
        EngineEvent::Transcript {
            text,
            is_final,
            cancelled,
        } => {
            let _ = app.emit(
                "dictation-transcript",
                TranscriptPayload {
                    text,
                    is_final,
                    cancelled,
                },
            );
        }
        EngineEvent::MicLevel(level) => {
            let _ = app.emit("mic-level", level.clamp(0.0, 1.0));
        }
        EngineEvent::HudNote(text) => {
            let _ = toasts.send(toast::error_toast(&text).into());

        }
        EngineEvent::Transcribing => {
            let _ = toasts.send(toast::transcribing_toast().into());
        }
        EngineEvent::HudEnd { flash } => {
            let end = match flash.as_deref() {
                None => toast::ToastCommand::Clear,
                Some(engine::INSERTED) => toast::done_toast().into(),
                Some(_) => toast::ToastCommand::Failed,
            };
            let _ = toasts.send(end);
        }
        EngineEvent::Failed(text) => {
            let _ = toasts.send(toast::error_toast(&text).into());
        }
    }
}

fn own_hwnd(window: &tauri::WebviewWindow) -> Option<isize> {
    let Ok(handle) = window.window_handle() else {
        return None;
    };
    match handle.as_raw() {
        #[cfg(target_os = "windows")]
        RawWindowHandle::Win32(win) => Some(win.hwnd.get() as isize),
        _ => None,
    }
}


/// Tray icon width Windows wants at the current display scaling.
fn small_icon_px() -> i32 {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
        GetSystemMetrics(SM_CXSMICON)
    }
    #[cfg(not(target_os = "windows"))]
    32
}

/// The smallest drawing that is at least `px` wide, so Windows never enlarges it.
fn tray_icon_png(px: i32) -> &'static [u8] {
    match px {
        ..=16 => include_bytes!("../icons/tray/16.png"),
        17..=20 => include_bytes!("../icons/tray/20.png"),
        21..=24 => include_bytes!("../icons/tray/24.png"),
        25..=32 => include_bytes!("../icons/tray/32.png"),
        33..=40 => include_bytes!("../icons/tray/40.png"),
        _ => include_bytes!("../icons/tray/48.png"),
    }
}

fn install_tray(app: &tauri::AppHandle) -> Result<(), String> {
    use tauri::image::Image;
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)
        .map_err(|err| err.to_string())?;
    let pause = MenuItem::with_id(app, "pause", "Pause dictation", true, None::<&str>)
        .map_err(|err| err.to_string())?;
    let copy = MenuItem::with_id(app, "copy", "Copy last transcript", true, None::<&str>)
        .map_err(|err| err.to_string())?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)
        .map_err(|err| err.to_string())?;
    let menu = Menu::with_items(app, &[&settings, &pause, &copy, &quit])
        .map_err(|err| err.to_string())?;
    let pause_item = pause.clone();
    let icon = Image::from_bytes(tray_icon_png(small_icon_px())).map_err(|err| err.to_string())?;
    TrayIconBuilder::with_id("main-tray")
        .tooltip("Voice Type")
        .icon(icon)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "settings" => show_settings(app),
            "pause" => {
                if let Some(state) = app.try_state::<AppState>() {
                    let paused = !state.paused.load(Ordering::Relaxed);
                    state.paused.store(paused, Ordering::Relaxed);
                    let _ = pause_item.set_text(if paused {
                        "Resume dictation"
                    } else {
                        "Pause dictation"
                    });
                    crate::log::info(if paused {
                        "dictation paused"
                    } else {
                        "dictation resumed"
                    });
                }
            }
            "copy" => {
                if let Some(state) = app.try_state::<AppState>() {
                    let text = state
                        .last_transcript
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .clone();
                    if text.trim().is_empty() {
                        crate::log::info("copy last transcript: nothing to copy");
                    } else if let Err(err) = platform::copy_text(&text) {
                        crate::log::warn(format!("copy last transcript failed: {err}"));
                    }
                }
            }
            "quit" => {
                release_hotkey(app);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_settings(tray.app_handle());
            }
        })
        .build(app)
        .map_err(|err| err.to_string())?;
    Ok(())
}

fn show_settings(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        let _ = app.emit("open-settings", ());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_learns_which_keys_are_saved_but_not_the_keys() {
        let mut config = AppConfig { speech: services::Choice::of("groq"), ..AppConfig::default() };
        let address = config.speech.server(Use::Speech, "groq").address;
        config.speech.set_key(Use::Speech, "groq", &address, "made-up-key").unwrap();
        let view = page_view(&config);
        assert!(!view.to_string().contains("made-up-key"));
        assert_eq!(view["speech"]["savedKeys"], json!(["groq"]));
        assert_eq!(view["info"]["speech"]["leaves"], true);
        // What the page sends back is this view, and it holds no keys.
        let back: AppConfig = serde_json::from_value(view).unwrap();
        assert!(back.speech.keys.is_empty());
    }

    #[test]
    fn tray_icon_matches_the_display_scaling() {
        for (px, width) in [(16, 16), (20, 20), (24, 24), (28, 32), (32, 32), (40, 40), (48, 48), (64, 48)] {
            let icon = tauri::image::Image::from_bytes(tray_icon_png(px)).unwrap();
            assert_eq!((icon.width(), icon.height()), (width, width), "asked for {px}");
        }
    }
}
