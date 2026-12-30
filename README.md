# Voice Type

Voice Type types what you say into any Windows app. Hold a shortcut, talk, and let go. It fixes "um", repeated words and corrections such as "Tuesday, no, Wednesday", and lays out spoken lists.

It can run fully on your own PC with a local speech model. It shows its status in [Satinbar](#satinbar) (formerly Smooth) or in Windows notifications.

![The Dictation settings: a shortcut to hold, a shortcut to tap, and switches for other apps' audio, starting with Windows and the status display](docs/settings-dictation.png)

## Install

1. Download `VoiceType_1.0.1_x64-setup.exe` from the [release page](https://github.com/jamez243/voice-type/releases) and run it. It installs for your user only and needs no administrator rights.
2. The installer is not signed, so Windows SmartScreen may warn you. Compare its SHA-256 with the one on the release page, then choose **More info** and **Run anyway**.
3. Settings opens the first time. After that, Voice Type starts hidden in the tray.

Your first shortcut is `Ctrl+Shift+Space`. Some apps use it too; you can pick another key in Settings, including F13 to F24.

To install without any window, run the installer with `/S`. That leaves "Start with Windows" off and does not start the app; add `/R` to start it. The uninstaller is in **Settings > Apps** in Windows and also accepts `/S`. It keeps your settings unless you tick the box to delete them.

## What you need

- Windows 10 or 11, 64-bit. It has been tested only on Windows 11.
- A microphone.
- Microsoft WebView2, which Windows 11 includes. The installer gets it if it is missing.
- One speech engine:

| Engine | What to set up | Where your voice goes |
|---|---|---|
| **Multilingual** (first choice after install) | Chrome or Edge | The browser's online speech service: Google for Chrome, Microsoft for Edge |
| **Local (Unsloth)** | A local speech server and model, see below | Only to the server address you set, by default this PC |
| **Gemini audio** | A Gemini API key | Google |
| **Windows speech (online)** | **Online speech recognition** turned on in Windows' privacy settings | Microsoft |

### Local speech

![The Voice settings with the Local engine and the Parakeet speech model chosen](docs/settings-voice.png)

1. Install [Unsloth Studio](https://unsloth.ai) and download a speech model there. `qwen3-asr-0.6b` is the default. Parakeet (`audiocpp-parakeet-tdt-0.6b-v3`) was faster in our tests and covers 25 European languages, which it detects itself.
2. In Voice Type, choose **Local (Unsloth)** and pick the model.
3. If your server uses another address or needs a key, set **Local model endpoint** and **Optional local API key**. The default address is `http://127.0.0.1:8888/v1`.

Another server works if it offers OpenAI's `/v1/audio/transcriptions`. If it does not say which of its models are for speech, type the model's name. Loading a model early and keeping it loaded work only with Unsloth Studio.

### Better cleanup with S1-mini (optional, English)

Download `superwhisper/s1-mini-GGUF` in your local server (Q4_K_M runs well on a CPU), load it with a context of 2048 or more, and turn on **S1-mini by Superwhisper** in Settings. Voice Type contains no models; you download them yourself, under their own licences.

### If something is missing

If the server is closed, the model is not loaded, or a key is missing, Voice Type says so and types nothing. If S1-mini is missing or slow, its built-in rules clean up the text instead.

## Privacy

- Voice Type has no account, no telemetry and no update check.
- Your voice goes only where the table above says. Cleanup with S1-mini and smart formatting send the text to the server address you set, and nowhere else.
- Recordings stay in memory and are not saved. The log never holds what you said or your keys. The last dictation can be copied from the tray menu until you quit.
- API keys are encrypted with Windows' own data protection, so only your Windows account on this PC can read them.
- Satinbar gets fixed status words such as "Listening…", never your text.

## Satinbar

[Satinbar][satinbar] is a separate Windows taskbar app. If it is running, Voice Type shows "Listening…", "Transcribing…" and "Done" there for as long as each step takes. There is nothing to set up. Without Satinbar you get quiet Windows notifications, or nothing if you turn **Status indicator** off.

## Shortcuts

- **Global dictation:** hold to record and let go to type. Tap twice for hands-free, then tap once to stop.
- **Single-tap shortcut:** `Ctrl+Alt+V` by default. Tap once to start and again to stop. You can change or remove it.

## Details

- **Multilingual** listens through a hidden Chrome or Edge window and the Web Speech API. It uses its own browser profile under `%LOCALAPPDATA%\VoiceTyper\bridge-profile`.
- **Local (Unsloth)** asks for the speech model as soon as you press the key, so it loads while you talk. Unsloth Studio unloads it after five idle minutes. **Keep the speech model loaded** asks for it every four minutes instead. That holds the memory the whole time, about 2 GB, and pauses while the PC is locked or asleep. It is off by default.
- Settings and logs are in folders called `VoiceTyper`, the app's first name.
- **Status indicator** defaults to Satinbar. Voice Type talks to Satinbar directly over the named pipe `\\.\pipe\smooth-status-v1`, so "Listening…" stays up for as long as the key is held. The pipe opens when recording starts and closes when the dictation ends; a closed pipe clears the pill. Only fixed status words are sent, never dictated text. If the pipe is missing, busy, refuses, breaks, or does not answer within 100 ms, that dictation uses Windows notifications instead: a quiet toast for "Listening…", "Transcribing…" and "Done", and a short toast on errors such as no transcript, an engine failure, or a paste failure. It removes "Done" after 2 seconds and an error after 10, and clears anything left over when it starts. Windows drops a leftover after 10 minutes in any case. Toasts use `SuppressPopup`, so Windows does not show its own banner; Satinbar reads the notification from the Action Center. A new step shows at once; repeats and errors wait up to 2.5 seconds. Set the indicator to Off to disable these notifications.
- **Rambler cleanup** removes fillers, repeated words, and self-corrections, then adds sentence punctuation. It can be turned off. In the local and Gemini modes it also lays out lists that are spoken with plain cues, such as "first, … second, … third, …", "number one … number two …", "bullet …", "next item …", and "new line". This uses rules only, with no language model, and leaves the text alone when it is unsure.
- **S1-mini by Superwhisper** is an optional cleanup model for English, used in the local and Gemini modes. Voice Type does not include it: load `superwhisper/s1-mini-GGUF` in the local server. Voice Type asks for it by name, and only when the server says it is already loaded. It waits at most 1.5 seconds, and dictations over 90 words go straight to the Rambler result. It uses the Rambler result instead if S1-mini is not loaded, is slow, or drops words without a spoken correction, loses or adds a negation, adds words, or changes a number, and for spoken addresses and paths. The log says which one was used and why, never the text. Turning it on turns smart formatting off. S1-mini has its own license; see `licenses/s1-mini/`.
- **Smart formatting** is optional and uses a local OpenAI-compatible server, not a paid API. After Rambler cleanup, Voice Type can turn a rambling spoken list into a heading and dashed items. Ordinary sentences stay as cleaned text. The default endpoint is `http://127.0.0.1:8888/v1` and the default model is `local`. The request asks for the lowest reasoning level the model advertises, or `low` if the server does not say, and still asks the model not to think. The default timeout is 20 seconds and can be changed in Settings. When the toggle is on, Voice Type sends a short warm-up request at startup and after Settings are saved so the first dictation is less likely to pay the cold-start cost. While the toggle is on, phrases are held until dictation ends, then the full text is formatted and pasted once so a list is not split across live inserts. Formatting still happens before the paste. If the server is down, times out, or returns only reasoning text, Voice Type pastes the Rambler result so the dictation is not lost. Turn the toggle on in Settings; it starts off.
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
cargo test --manifest-path src-tauri/Cargo.toml
npm run release
```

`npm run release` builds `src-tauri\target\release\VoiceType.exe` and the installer in `src-tauri\target\release\bundle\nsis\`, and prints the installer's SHA-256. It keeps your own folder names out of the program. Tauri downloads the NSIS installer tool the first time.

After a change to the libraries, run `node scripts/third-party.mjs` to renew `THIRD-PARTY-NOTICES.md`.

`npm run tauri dev` starts the app against the Vite dev server. GitHub Actions runs the tests and a release build.
## Project layout

- `src/` is the HiDPI dark Settings window.
- `src-tauri/src/hotkey/` is the shortcut state machine and the Windows keyboard hook.
- `src-tauri/src/rambler.rs` is the speech cleanup.
- `src-tauri/src/lists.rs` lays out spoken lists by rule.
- `src-tauri/src/keep_loaded.rs` keeps the speech model loaded when that switch is on.
- `src-tauri/src/s1_mini.rs` asks S1-mini for a cleanup, and `src-tauri/src/fidelity.rs` checks that it kept what was said.
- `src-tauri/src/format.rs` sends cleaned text to the local model for smart formatting.
- `src-tauri/src/secret.rs` encrypts the API keys in the settings file.
- `src-tauri/src/speech/` selects the multilingual bridge, local Unsloth transcription, Gemini, or Windows speech.
- `src-tauri/src/audio/` captures the microphone and ducks other apps.
- `src-tauri/src/platform.rs` inserts text and restores the clipboard.
- `src-tauri/src/smooth.rs` is the direct link to Satinbar's pill and holds its message format.
- `src-tauri/src/toast.rs` picks the link or Windows notifications for each dictation, and throttles the notifications.
- `shared/languages.json` is the language list used by the interface and the Rust crate.

## Licence

Voice Type is under the [MIT licence](LICENSE). The libraries inside it are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). S1-mini by Superwhisper is a separate download with its own licence; see `licenses/s1-mini/`.

[satinbar]: https://github.com/jamez243/satinbar
