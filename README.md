# Voice Type

[![Release](https://img.shields.io/github/v/release/jamez243/voice-type)](https://github.com/jamez243/voice-type/releases/latest)
[![Tests](https://github.com/jamez243/voice-type/actions/workflows/build-windows.yml/badge.svg?branch=main)](https://github.com/jamez243/voice-type/actions/workflows/build-windows.yml)
[![License: MIT](https://img.shields.io/github/license/jamez243/voice-type)](LICENSE)

Voice Type types what you say into any Windows app. Hold a shortcut, talk, and let go. It fixes "um", repeated words and corrections such as "Tuesday, no, Wednesday", and lays out spoken lists.

You choose who turns your voice into text and who cleans the text up: a model on your own PC, or an online service with your own key. It can run fully on your own PC. It shows its status in [Satinbar](#satinbar) (formerly Smooth) or in Windows notifications.

![The Dictation settings: a shortcut to hold, a shortcut to tap, and switches for other apps' audio, starting with Windows and the status display](docs/settings-dictation.png)

## Install

1. Download `VoiceType_1.1.0_x64-setup.exe` from the [release page](https://github.com/jamez243/voice-type/releases) and run it. It installs for your user only and needs no administrator rights.
2. The installer is not signed, so Windows SmartScreen may warn you. Compare its SHA-256 with the one on the release page, then choose **More info** and **Run anyway**.
3. Settings opens the first time. After that, Voice Type starts hidden in the tray.

Your first shortcut is `Ctrl+Shift+Space`. Some apps use it too; you can pick another key in Settings, including F13 to F24.

To install without any window, run the installer with `/S`. That leaves "Start with Windows" off and does not start the app; add `/R` to start it. The uninstaller is in **Settings > Apps** in Windows and also accepts `/S`. It keeps your settings unless you tick the box to delete them.

## What you need

- Windows 10 or 11, 64-bit. It has been tested only on Windows 11.
- A microphone.
- Microsoft WebView2, which Windows 11 includes. The installer gets it if it is missing.
- One speech service, see below. A new install uses Chrome or Edge, which needs no setup but **sends your voice online**.

## Two choices

![The Voice settings with Unsloth Studio and the Parakeet speech model chosen, and the result of a test](docs/settings-voice.png)

Settings has two menus: **Speech to text** and **Clean up the text**. Each service has its own address, model and API key, and most have a **Test** button that does the real job once with a built-in sample. A line under each menu says where your voice or text goes. It is amber when it leaves this PC.

### Speech to text

| Service | What to set up | Where your voice goes | Tried by us |
|---|---|---|---|
| **Chrome or Edge** (first choice after install) | Chrome or Edge | The browser's online speech service: Google for Chrome, Microsoft for Edge | Not with this version |
| **Windows speech** | **Online speech recognition** turned on in Windows' privacy settings | Microsoft | No |
| **Unsloth Studio** | A speech model in [Unsloth Studio](https://unsloth.ai) | Only to the address you set, by default this PC | Yes |
| **Ollama**, **OpenAI compatible** | A server with OpenAI's `/audio/transcriptions`, and a model | Only to the address you set | No |
| **OpenAI, Groq, OpenRouter, Together AI, Google Gemini** | An API key and a model | That company. It may charge you | No |

### Clean up the text

![The Cleanup settings with S1-mini chosen, and the result of a test](docs/settings-cleanup.png)

| Service | What to set up | Where your text goes | Tried by us |
|---|---|---|---|
| **Built-in rules** (first choice after install), **Off** | Nothing | Nowhere | Yes |
| **S1-mini by Superwhisper** (English) | The model, loaded in Unsloth Studio | Only to the address you set, by default this PC | Yes |
| **Unsloth Studio** | A chat model | Only to the address you set, by default this PC | Not with this version |
| **Ollama, LM Studio, OpenAI compatible** | A server and a model | Only to the address you set | No |
| **OpenAI, Claude API, Google Gemini, Groq, OpenRouter, Together AI** | An API key and a model | That company. It may charge you | No |

"No" and "Not with this version" mean that we tested the code against a stand-in server only, never the real service. Please open an issue if one does not work.

### Speech on your own PC

1. Install [Unsloth Studio](https://unsloth.ai) and download a speech model there. `qwen3-asr-0.6b` is the default. Parakeet (`audiocpp-parakeet-tdt-0.6b-v3`) was faster in our tests and covers 25 European languages, which it detects itself.
2. In Voice Type, choose **Unsloth Studio** under **Speech to text**, press **List models** and pick the model. You can always type a name instead.
3. If your server uses another address or needs a key, set them there. The usual address is `http://127.0.0.1:8888/v1`.
4. Press **Test**.

Loading a model early and keeping it loaded work only with Unsloth Studio.

### Better cleanup with S1-mini (optional, English)

Download `superwhisper/s1-mini-GGUF` in Unsloth Studio (Q4_K_M runs well on a CPU), load it with a context of 2048 or more, and choose **S1-mini by Superwhisper** under **Clean up the text**. Voice Type contains no models; you download them yourself, under their own licences.

### If something is missing

If a speech service is not set up or fails, Voice Type says so and types nothing. It never sends your voice to another service instead. If a cleanup service is missing, slow or wrong, the built-in rules clean up the text.

### Coming from 1.0

Your settings move to the new menus by themselves, keys included. The old file is kept beside the new one as `config-before-services-1.json`. The engine called **Multilingual** is now **Chrome or Edge**, **Local (Unsloth)** is **Unsloth Studio**, and **Gemini audio** is **Google Gemini**. **Rambler cleanup** is **Built-in rules**, and **Smart formatting** is **Unsloth Studio** under **Clean up the text**.

## Privacy

- Voice Type has no account, no telemetry and no update check.
- Your voice and text go only where the tables above say. Only the services you choose get anything.
- An address must start with `https://`, except on this PC and your home network.
- Recordings stay in memory and are not saved. The log never holds what you said or your keys. The last dictation can be copied from the tray menu until you quit.
- API keys are encrypted with Windows' own data protection, so only your Windows account on this PC can read them. Each service has its own key. Settings never shows a saved key, and a new address removes the key that belonged to the old one.
- Satinbar gets fixed status words such as "Listening…", never your text.

## Satinbar

[Satinbar][satinbar] is a separate Windows taskbar app. If it is running, Voice Type shows "Listening…", "Transcribing…" and "Done" there for as long as each step takes. There is nothing to set up. Without Satinbar you get quiet Windows notifications, or nothing if you turn **Status indicator** off.

## Shortcuts

- **Global dictation:** hold to record and let go to type. Tap twice for hands-free, then tap once to stop.
- **Single-tap shortcut:** `Ctrl+Alt+V` by default. Tap once to start and again to stop. You can change or remove it.

## Details

- **Chrome or Edge** listens through a hidden Chrome or Edge window and the Web Speech API. It uses its own browser profile under `%LOCALAPPDATA%\VoiceTyper\bridge-profile`.
- **Unsloth Studio** is asked for the speech model as soon as you press the key, so it loads while you talk. It unloads it after five idle minutes. **Keep the speech model loaded** asks for it every four minutes instead. That holds the memory the whole time, about 2 GB, and pauses while the PC is locked or asleep. It is off by default.
- Settings and logs are in folders called `VoiceTyper`, the app's first name.
- **Status indicator** defaults to Satinbar. Voice Type talks to Satinbar directly over the named pipe `\\.\pipe\smooth-status-v1`, so "Listening…" stays up for as long as the key is held. The pipe opens when recording starts and closes when the dictation ends; a closed pipe clears the pill. Only fixed status words are sent, never dictated text. If the pipe is missing, busy, refuses, breaks, or does not answer within 100 ms, that dictation uses Windows notifications instead: a quiet toast for "Listening…", "Transcribing…" and "Done", and a short toast on errors such as no transcript, an engine failure, or a paste failure. It removes "Done" after 2 seconds and an error after 10, and clears anything left over when it starts. Windows drops a leftover after 10 minutes in any case. Toasts use `SuppressPopup`, so Windows does not show its own banner; Satinbar reads the notification from the Action Center. A new step shows at once; repeats and errors wait up to 2.5 seconds. Set the indicator to Off to disable these notifications.
- **Built-in rules** remove fillers, repeated words, and self-corrections, then add sentence punctuation. They also lay out lists that are spoken with plain cues, such as "first, … second, … third, …", "number one … number two …", "bullet …", "next item …", and "new line" (not with Chrome, Edge or Windows speech, which type as you talk). There is no language model, and the rules leave the text alone when they are unsure.
- **S1-mini by Superwhisper** is a small cleanup model for English, used when the whole transcript arrives at once (not with Chrome, Edge or Windows speech). Voice Type asks for it by name, and only when the server says it is already loaded. It waits at most 1.5 seconds, and dictations over 90 words go straight to the rules. S1-mini has its own license; see `licenses/s1-mini/`.
- **Other cleanup models** get your text after the rules. **Longest wait** sets the time limit, 5 seconds at first. Text from Chrome, Edge or Windows speech is then held until you stop and pasted once.
- **Every model's text is checked.** The rules' text is used instead if the model is late or gives an error, if it drops words without a spoken correction, loses or adds a negation, adds words, or changes a number, and for spoken addresses and paths. The log says which one was used and why, never the text.
- **Auto-type** pastes into the previously active app and then restores the clipboard.
- **Lower other app audio** ducks other Windows playback sessions while dictating and restores their volume afterward.

Hinglish (`hi-Latn`) is in the language list. The speech engine hears it as `en-IN`, and Gemini is asked to write Latin-script Hinglish.

Settings are stored in `%APPDATA%\VoiceTyper\config.json`. Changes in Settings save automatically, including when the window is closed. Launching Voice Type again shows the existing Settings window.

The tray menu has Settings, Pause dictation, Copy last transcript, and Quit. **Start with Windows** is optional and starts off.

Diagnostics are written to `%LOCALAPPDATA%\VoiceTyper\logs\voice-typer.log`. The keyboard hook callback only posts key events. Voice Type reinstalls the hook periodically, recovers a missed key-up, and returns to idle after a dictation error so the next press can start again.

## Build on Windows

Install [Node.js 22](https://nodejs.org/), the [Rust stable toolchain](https://rustup.rs/) (1.92 or newer), and Visual Studio Build Tools with the **Desktop development with C++** workload.

```powershell
npm ci
cargo test --workspace --manifest-path src-tauri/Cargo.toml
npm run release
```

`npm run release` builds `src-tauri\target\release\VoiceType.exe` and the installer in `src-tauri\target\release\bundle\nsis\`, and prints the installer's SHA-256. It keeps your own folder names out of the program. Tauri downloads the NSIS installer tool the first time.

After a change to the libraries, run `node scripts/third-party.mjs` to renew `THIRD-PARTY-NOTICES.md`.

`npm run tauri dev` starts the app against the Vite dev server. GitHub Actions runs the tests and a release build.

## Project layout

- `src/` is the HiDPI dark Settings window.
- `src-tauri/ai/` is the list of AI providers and how to ask them. It is shared with Mrkdwn, a notes app; its README says where it comes from.
- `src-tauri/src/services.rs` holds the two choices: services, addresses, keys, and where things go.
- `src-tauri/src/hotkey/` is the shortcut state machine and the Windows keyboard hook.
- `src-tauri/src/rambler.rs` is the cleanup by rules.
- `src-tauri/src/lists.rs` lays out spoken lists by rule.
- `src-tauri/src/keep_loaded.rs` keeps the speech model loaded when that switch is on.
- `src-tauri/src/s1_mini.rs` asks S1-mini for a cleanup, and `src-tauri/src/fidelity.rs` checks that it kept what was said.
- `src-tauri/src/ask.rs` asks any other model for a cleanup.
- `src-tauri/src/secret.rs` encrypts the API keys in the settings file.
- `src-tauri/src/speech/` turns speech into text: Unsloth Studio, the browser, Windows speech, and other services.
- `src-tauri/src/audio/` captures the microphone and ducks other apps.
- `src-tauri/src/platform.rs` inserts text and restores the clipboard.
- `src-tauri/src/smooth.rs` is the direct link to Satinbar's pill and holds its message format.
- `src-tauri/src/toast.rs` picks the link or Windows notifications for each dictation, and throttles the notifications.
- `shared/languages.json` is the language list used by the interface and the Rust crate.

## Licence

Voice Type is under the [MIT licence](LICENSE). `src-tauri/ai/` comes from Mrkdwn, also MIT. The libraries inside Voice Type are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). S1-mini by Superwhisper is a separate download with its own licence; see `licenses/s1-mini/`.

[satinbar]: https://github.com/jamez243/satinbar
