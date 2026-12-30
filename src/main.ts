import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import languages from "../shared/languages.json";

type VoiceMode = "Multilingual" | "Offline" | "GeminiAudio" | "LocalUnsloth";

interface Binding {
  vk: number;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  win: boolean;
}

interface AppConfig {
  voiceMode: VoiceMode;
  voiceLanguage: string;
  autoInsertIntoApp: boolean;
  ramblerCleanupEnabled: boolean;
  s1MiniEnabled: boolean;
  optionalGeminiKey: string;
  globalHotkey: Binding;
  singleTapHotkey: Binding | null;
  lowerOtherAppAudio: boolean;
  holdThresholdMs: number;
  doubleTapWindowMs: number;
  microphoneDevice: string;
  smartFormattingEnabled: boolean;
  smartFormatEndpoint: string;
  smartFormatModel: string;
  smartFormatApiKey: string;
  smartFormatTimeoutSecs: number;
  localAsrModel: string;
  keepSpeechModelLoaded: boolean;
  startWithWindows: boolean;
  settingsShown: boolean;
  statusIndicator: "smoothPill" | "off";
}

interface Language {
  name: string;
  code: string;
}

const LANGUAGE_LIST = languages as Language[];

const CTRL_SHIFT_SPACE: Binding = { vk: 0x20, ctrl: true, alt: false, shift: true, win: false };
const CTRL_ALT_V: Binding = { vk: 0x56, ctrl: true, alt: true, shift: false, win: false };

function defaultConfig(): AppConfig {
  return {
    voiceMode: "Multilingual",
    voiceLanguage: "en-US",
    autoInsertIntoApp: true,
    ramblerCleanupEnabled: true,
    s1MiniEnabled: false,
    optionalGeminiKey: "",
    globalHotkey: { ...CTRL_SHIFT_SPACE },
    singleTapHotkey: { ...CTRL_ALT_V },
    lowerOtherAppAudio: true,
    holdThresholdMs: 300,
    doubleTapWindowMs: 400,
    microphoneDevice: "",
    smartFormattingEnabled: false,
    smartFormatEndpoint: "http://127.0.0.1:8888/v1",
    smartFormatModel: "local",
    smartFormatApiKey: "",
    smartFormatTimeoutSecs: 20,
    localAsrModel: "qwen3-asr-0.6b",
    keepSpeechModelLoaded: false,
    startWithWindows: false,
    settingsShown: true,
    statusIndicator: "smoothPill",
  };
}

function keyName(vk: number): string {
  if (vk >= 0x70 && vk <= 0x87) return `F${vk - 0x70 + 1}`;
  if (vk >= 0x41 && vk <= 0x5a) return String.fromCharCode(vk);
  if (vk >= 0x30 && vk <= 0x39) return String.fromCharCode(vk);
  const named: Record<number, string> = {
    0x08: "Backspace",
    0x09: "Tab",
    0x0d: "Enter",
    0x1b: "Esc",
    0x20: "Space",
    0x2d: "Insert",
    0x2e: "Delete",
  };
  return named[vk] ?? `VK_${vk.toString(16).toUpperCase()}`;
}

function formatBinding(binding: Binding): string {
  const parts: string[] = [];
  if (binding.ctrl) parts.push("Ctrl");
  if (binding.alt) parts.push("Alt");
  if (binding.shift) parts.push("Shift");
  if (binding.win) parts.push("Win");
  parts.push(keyName(binding.vk));
  return parts.join("+");
}

function sameBinding(a: Binding, b: Binding): boolean {
  return a.vk === b.vk && a.ctrl === b.ctrl && a.alt === b.alt && a.shift === b.shift && a.win === b.win;
}

function codeToVk(code: string): number | null {
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return 0x70 + Number(code.slice(1)) - 1;
  if (/^Key[A-Z]$/.test(code)) return code.charCodeAt(3);
  if (/^Digit[0-9]$/.test(code)) return code.charCodeAt(5);
  const map: Record<string, number> = {
    Space: 0x20,
    Enter: 0x0d,
    Tab: 0x09,
    Backspace: 0x08,
    Escape: 0x1b,
    Insert: 0x2d,
    Delete: 0x2e,
  };
  return map[code] ?? null;
}

const appRoot = document.querySelector("#app");
if (!appRoot) throw new Error("missing app root");
const app: Element = appRoot;

const state = {
  config: defaultConfig(),
  draft: defaultConfig(),
  view: pageView(),
  query: "",
  langOpen: false,
  listening: false,
  mode: "idle",
  status: "Ready",
  session: "",
  chooser: null as null | "global" | "single",
  recording: false,
  error: "",
  tauri: Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__),
  devices: [] as string[],
  formatTest: "",
  asrModels: [] as string[],
  asrError: "",
  micLevel: 0,
};

function pageView(): "settings" {
  return "settings";
}

function languageName(code: string): string {
  return LANGUAGE_LIST.find((item) => item.code === code)?.name ?? code;
}

function filteredLanguages(): Language[] {
  const query = state.query.trim().toLowerCase();
  if (!query) return LANGUAGE_LIST;
  return LANGUAGE_LIST.filter(
    (item) => item.name.toLowerCase().includes(query) || item.code.toLowerCase().includes(query),
  );
}

function render(): void {
  app.innerHTML = settingsHtml();
  bind();
}

function shortcutControl(kind: "global" | "single"): string {
  const binding = kind === "global" ? state.draft.globalHotkey : state.draft.singleTapHotkey;
  if (!binding) {
    return `<button class="add-btn" type="button" data-choose="${kind}" data-ui="add-${kind}">+ Add</button>`;
  }
  return `<button class="pill" type="button" data-choose="${kind}" data-ui="hotkey-${kind}">${escapeHtml(formatBinding(binding))} <span class="caret">▾</span></button>`;
}

function settingsHtml(): string {
  const chooser = state.chooser ? chooserHtml(state.chooser) : "";
  return `
    <main class="shell" data-ui="settings">
      <header class="titles">
        <h1>Settings</h1>
        <p>Changes save automatically. Closing hides Voice Type to the tray.</p>
      </header>
      <section class="settings-card" data-ui="settings-card">
        <h2 class="section-title">Dictation</h2>
        <div class="group">
          <div class="row" data-ui="global-dictation">
            <div class="row-copy">
              <div class="row-title">Global dictation</div>
              <div class="row-sub">Hold to dictate in any app. Double-tap for hands-free</div>
            </div>
            ${shortcutControl("global")}
          </div>
          ${state.chooser === "global" ? chooser : ""}
          <div class="subrow" data-ui="single-tap">
            <span class="elbow" aria-hidden="true"></span>
            <div class="row-copy">
              <div class="row-title">Single-tap shortcut</div>
              <div class="row-sub">Tap once to start, again to stop</div>
            </div>
            ${shortcutControl("single")}
          </div>
          ${state.chooser === "single" ? chooser : ""}
          <div class="row" data-ui="duck-audio">
            <div class="row-copy">
              <div class="row-title">Lower other app audio</div>
              <div class="row-sub">Lower the volume of other apps while dictating</div>
            </div>
            ${switchHtml("duck", state.draft.lowerOtherAppAudio)}
          </div>
          <div class="row" data-ui="start-windows">
            <div class="row-copy">
              <div class="row-title">Start with Windows</div>
              <div class="row-sub">Launch hidden in the tray when you sign in. Off by default.</div>
            </div>
            ${switchHtml("startup", state.draft.startWithWindows)}
          </div>
          <div class="row" data-ui="status-indicator">
            <div class="row-copy">
              <div class="row-title">Status indicator</div>
              <div class="row-sub">Shows Listening and Transcribing in <button type="button" class="link" data-action="satinbar-page" title="Open the Satinbar page in your browser">Satinbar</button>, or as a quiet Windows notification if Satinbar has no direct link. Off shows no status.</div>
            </div>
            <select class="select" data-field="statusIndicator" aria-label="Status indicator">
              <option value="smoothPill" ${state.draft.statusIndicator === "smoothPill" ? "selected" : ""}>Satinbar</option>
              <option value="off" ${state.draft.statusIndicator === "off" ? "selected" : ""}>Off</option>
            </select>
          </div>
        </div>
        <h2 class="section-title">Voice</h2>
        <div class="group">
          <div class="row">
            <div class="row-copy">
              <div class="row-title">Language</div>
              <div class="row-sub">Used by every speech engine</div>
            </div>
            <div class="lang-box" data-ui="language">
              <input class="search" data-ui="language-search" value="${escapeAttr(state.langOpen ? state.query : languageName(state.draft.voiceLanguage))}" placeholder="Search languages" aria-label="Search languages" />
              <div class="lang-list" data-ui="language-list" ${state.langOpen ? "" : "hidden"}>${languageButtons()}</div>
            </div>
          </div>
          <div class="row">
            <div class="row-copy">
              <div class="row-title">Engine</div>
              <div class="row-sub">Local (Unsloth) keeps your speech on this PC, or on the server you choose. Multilingual uses Chrome or Edge, which send it to their online speech service. Gemini sends it to Google and needs a key. Windows speech sends it to Microsoft.</div>
            </div>
            <select class="select" data-field="voiceMode" aria-label="Voice engine">
              ${option("Multilingual", "Multilingual (Chrome / Edge)", state.draft.voiceMode)}
              ${option("LocalUnsloth", "Local (Unsloth)", state.draft.voiceMode)}
              ${option("GeminiAudio", "Gemini audio", state.draft.voiceMode)}
              ${option("Offline", "Windows speech (online)", state.draft.voiceMode)}
            </select>
          </div>
          <div class="row" data-ui="microphone">
            <div class="row-copy">
              <div class="row-title">Microphone input device</div>
              <div class="row-sub">Used for local and Gemini recording, the live level meter, and the speech bridge profile</div>
            </div>
            <div class="mic-controls">
              <select class="select" data-field="microphoneDevice" aria-label="Microphone input device">
                ${micOptions()}
              </select>
              <button class="ghost refresh-btn" type="button" data-action="refresh-mics">Refresh</button>
            </div>
          </div>
          ${micNote()}
          ${asrModelField()}
          ${keepLoadedField()}
          <div class="row">
            <div class="row-copy">
              <div class="row-title">Auto-type into the active app</div>
              <div class="row-sub">Insert each phrase, then restore the clipboard</div>
            </div>
            ${switchHtml("auto", state.draft.autoInsertIntoApp)}
          </div>
          <div class="row">
            <div class="row-copy">
              <div class="row-title">Rambler cleanup</div>
              <div class="row-sub">Strip um/uh, fix stutters and self-corrections, lay out clear lists</div>
            </div>
            ${switchHtml("rambler", state.draft.ramblerCleanupEnabled)}
          </div>
          <div class="row">
            <div class="row-copy">
              <div class="row-title">S1-mini by Superwhisper</div>
              <div class="row-sub">Cleans up English with a small local model. Load S1-mini in your local server first. If it is missing, slow, or changes what you said, Rambler cleanup is used. Turns smart formatting off.</div>
            </div>
            ${switchHtml("s1mini", state.draft.s1MiniEnabled)}
          </div>
          <div class="row" data-ui="smart-format">
            <div class="row-copy">
              <div class="row-title">Smart formatting (local LLM)</div>
              <div class="row-sub">Turn a rambling spoken list into a heading and dashed items. Uses your local server, not a paid API.</div>
            </div>
            ${switchHtml("smart", state.draft.smartFormattingEnabled)}
          </div>
          <label class="stack">
            <span class="label">Local model endpoint</span>
            <input class="text-input" data-field="smartEndpoint" value="${escapeAttr(state.draft.smartFormatEndpoint)}" />
          </label>
          <label class="stack">
            <span class="label">Local model name</span>
            <input class="text-input" data-field="smartModel" value="${escapeAttr(state.draft.smartFormatModel)}" />
          </label>
          <label class="stack">
            <span class="label">Optional local API key</span>
            <input class="text-input" type="password" data-field="smartKey" autocomplete="off" value="${escapeAttr(state.draft.smartFormatApiKey)}" />
          </label>
          <label class="stack">
            <span class="label">Smart formatting timeout (seconds)</span>
            <input class="text-input" type="number" min="5" max="120" data-field="smartTimeout" value="${escapeAttr(String(state.draft.smartFormatTimeoutSecs))}" />
          </label>
          <div class="mic-controls">
            <button class="ghost refresh-btn" type="button" data-action="test-llm">Test</button>
            <span class="hint" data-ui="format-test">${escapeHtml(state.formatTest)}</span>
          </div>
          <label class="stack">
            <span class="label">Optional Gemini key</span>
            <input class="text-input" type="password" data-field="gemini" autocomplete="off" value="${escapeAttr(state.draft.optionalGeminiKey)}" />
          </label>
        </div>
        <p class="form-error" data-ui="settings-error">${escapeHtml(state.error)}</p>
        <p class="hint" data-ui="save-status">${escapeHtml(state.status)}</p>
      </section>
    </main>`;
}

function languageButtons(): string {
  const langs = filteredLanguages()
    .map(
      (item) =>
        `<button type="button" data-lang="${item.code}" aria-selected="${item.code === state.draft.voiceLanguage}">
          <span>${escapeHtml(item.name)}</span><em>${escapeHtml(item.code)}</em>
        </button>`,
    )
    .join("");
  return langs || "<button type='button' disabled>No matches</button>";
}

function option(value: VoiceMode, label: string, current: VoiceMode): string {
  return `<option value="${value}" ${value === current ? "selected" : ""}>${label}</option>`;
}

function micOptions(): string {
  const selected = state.draft.microphoneDevice;
  const names = [...state.devices];
  if (selected && !names.includes(selected)) names.unshift(selected);
  const options = [`<option value="" ${selected ? "" : "selected"}>System default</option>`];
  for (const name of names) {
    options.push(`<option value="${escapeAttr(name)}" ${name === selected ? "selected" : ""}>${escapeHtml(name)}</option>`);
  }
  return options.join("");
}

function micNote(): string {
  const specific = Boolean(state.draft.microphoneDevice);
  const bridgeOrOffline = state.draft.voiceMode === "Multilingual" || state.draft.voiceMode === "Offline";
  if (!specific || !bridgeOrOffline) return "";
  return `<p class="hint mic-note" data-ui="mic-note">This microphone is passed to the speech bridge profile and the live level meter. Local (Unsloth) and Gemini audio use it directly.</p>`;
}

function asrModelField(): string {
  if (state.draft.voiceMode !== "LocalUnsloth") return "";
  const selected = state.draft.localAsrModel || "qwen3-asr-0.6b";
  const names = [...state.asrModels];
  if (selected && !names.includes(selected)) names.unshift(selected);
  const note = state.asrError ? `<span class="hint" data-ui="asr-note">${escapeHtml(state.asrError)}</span>` : "";
  if (state.asrModels.length === 0) {
    return `<label class="stack">
      <span class="label">Local speech model</span>
      <input class="text-input" data-field="asrModel" value="${escapeAttr(selected)}" />
      ${note}
    </label>`;
  }
  const options = names
    .map((name) => `<option value="${escapeAttr(name)}" ${name === selected ? "selected" : ""}>${escapeHtml(name)}</option>`)
    .join("");
  return `<label class="stack">
    <span class="label">Local speech model</span>
    <select class="select" data-field="asrModel" aria-label="Local speech model">${options}</select>
  </label>`;
}

function keepLoadedField(): string {
  if (state.draft.voiceMode !== "LocalUnsloth") return "";
  return `<div class="row" data-ui="keep-loaded">
    <div class="row-copy">
      <div class="row-title">Keep the speech model loaded</div>
      <div class="row-sub">Unsloth unloads it after 5 idle minutes. This keeps it ready, so short dictations start faster. It holds about 2 GB of memory the whole time, except while the PC is locked or asleep.</div>
    </div>
    ${switchHtml("keepLoaded", state.draft.keepSpeechModelLoaded)}
  </div>`;
}

function switchHtml(name: string, on: boolean): string {
  return `<button class="switch" type="button" role="switch" aria-checked="${on}" data-switch="${name}" aria-label="${name}"><i></i></button>`;
}

function chooserHtml(kind: "global" | "single"): string {
  const current = kind === "global" ? state.draft.globalHotkey : state.draft.singleTapHotkey;
  const keys = Array.from({ length: 12 }, (_, index) => {
    const vk = 0x7c + index;
    const pressed = current?.vk === vk && !current.ctrl && !current.alt && !current.shift && !current.win;
    return `<button type="button" data-fkey="${vk}" aria-pressed="${pressed}">F${13 + index}</button>`;
  }).join("");
  const remove = kind === "single" ? `<button type="button" data-action="remove-single">Remove</button>` : "";
  return `
    <div class="chooser" data-ui="chooser">
      <div class="fkey-grid">${keys}</div>
      <div class="chooser-actions">
        <button type="button" class="${state.recording ? "recording" : ""}" data-action="record">${state.recording ? "Press a shortcut…" : "Record a shortcut"}</button>
        ${remove}
      </div>
      <p class="hint">F13–F24 include F17. A recorded shortcut can use Ctrl, Alt, Shift, and Win.</p>
    </div>`;
}

function bind(): void {
  document.querySelectorAll<HTMLButtonElement>("[data-action]").forEach((button) => {
    button.addEventListener("click", () => {
      void onAction(button.dataset.action ?? "");
    });
  });
  document.querySelectorAll<HTMLButtonElement>("[data-choose]").forEach((button) => {
    button.addEventListener("click", () => {
      const kind = button.dataset.choose === "single" ? "single" : "global";
      state.chooser = state.chooser === kind ? null : kind;
      state.recording = false;
      render();
    });
  });
  document.querySelectorAll<HTMLButtonElement>("[data-fkey]").forEach((button) => {
    button.addEventListener("click", () => {
      const vk = Number(button.dataset.fkey);
      assignBinding({ vk, ctrl: false, alt: false, shift: false, win: false });
    });
  });
  document.querySelectorAll<HTMLButtonElement>("[data-switch]").forEach((button) => {
    button.addEventListener("click", () => {
      const on = button.getAttribute("aria-checked") !== "true";
      const name = button.dataset.switch;
      if (name === "duck") state.draft.lowerOtherAppAudio = on;
      if (name === "auto") state.draft.autoInsertIntoApp = on;
      if (name === "rambler") state.draft.ramblerCleanupEnabled = on;
      if (name === "smart") {
        state.draft.smartFormattingEnabled = on;
        if (on) state.draft.s1MiniEnabled = false;
      }
      if (name === "s1mini") {
        state.draft.s1MiniEnabled = on;
        if (on) state.draft.smartFormattingEnabled = false;
      }
      if (name === "keepLoaded") state.draft.keepSpeechModelLoaded = on;
      if (name === "startup") state.draft.startWithWindows = on;
      render();
      void persistDraft();
    });
  });
  const search = document.querySelector<HTMLInputElement>("[data-ui='language-search']");
  search?.addEventListener("focus", () => {
    if (state.langOpen) return;
    state.langOpen = true;
    state.query = "";
    render();
    document.querySelector<HTMLInputElement>("[data-ui='language-search']")?.focus();
  });
  search?.addEventListener("input", () => {
    state.query = search.value;
    state.langOpen = true;
    render();
    const next = document.querySelector<HTMLInputElement>("[data-ui='language-search']");
    if (next) {
      next.focus();
      next.setSelectionRange(next.value.length, next.value.length);
    }
  });
  document.querySelectorAll<HTMLButtonElement>("[data-lang]").forEach((button) => {
    button.addEventListener("click", () => {
      state.draft.voiceLanguage = button.dataset.lang ?? "en-US";
      state.query = "";
      state.langOpen = false;
      render();
      void persistDraft();
    });
  });
  const mode = document.querySelector<HTMLSelectElement>("[data-field='voiceMode']");
  mode?.addEventListener("change", () => {
    state.draft.voiceMode = mode.value as VoiceMode;
    render();
    void persistDraft();
    if (state.draft.voiceMode === "LocalUnsloth") void refreshAsrModels();
  });
  const asrModel = document.querySelector<HTMLInputElement | HTMLSelectElement>("[data-field='asrModel']");
  asrModel?.addEventListener("change", () => {
    state.draft.localAsrModel = asrModel.value;
    void persistDraft();
  });
  asrModel?.addEventListener("input", () => {
    state.draft.localAsrModel = asrModel.value;
    schedulePersist();
  });
  const smartTimeout = document.querySelector<HTMLInputElement>("[data-field='smartTimeout']");
  smartTimeout?.addEventListener("input", () => {
    const parsed = Number(smartTimeout.value);
    if (Number.isFinite(parsed)) state.draft.smartFormatTimeoutSecs = parsed;
    schedulePersist();
  });
  const statusIndicator = document.querySelector<HTMLSelectElement>("[data-field='statusIndicator']");
  statusIndicator?.addEventListener("change", () => {
    state.draft.statusIndicator = statusIndicator.value === "off" ? "off" : "smoothPill";
    void persistDraft();
  });
  const microphone = document.querySelector<HTMLSelectElement>("[data-field='microphoneDevice']");
  microphone?.addEventListener("change", () => {
    state.draft.microphoneDevice = microphone.value;
    render();
    void persistDraft();
  });
  const gemini = document.querySelector<HTMLInputElement>("[data-field='gemini']");
  gemini?.addEventListener("input", () => {
    state.draft.optionalGeminiKey = gemini.value;
    schedulePersist();
  });
  const smartEndpoint = document.querySelector<HTMLInputElement>("[data-field='smartEndpoint']");
  smartEndpoint?.addEventListener("input", () => {
    state.draft.smartFormatEndpoint = smartEndpoint.value;
    schedulePersist();
  });
  const smartModel = document.querySelector<HTMLInputElement>("[data-field='smartModel']");
  smartModel?.addEventListener("input", () => {
    state.draft.smartFormatModel = smartModel.value;
    schedulePersist();
  });
  const smartKey = document.querySelector<HTMLInputElement>("[data-field='smartKey']");
  smartKey?.addEventListener("input", () => {
    state.draft.smartFormatApiKey = smartKey.value;
    schedulePersist();
  });
}

async function onAction(action: string): Promise<void> {
  switch (action) {
    case "refresh-mics":
      await refreshDevices();
      render();
      break;
    case "test-llm":
      await testLocalModel();
      break;
    case "satinbar-page":
      if (!state.tauri) break;
      try {
        await invoke("open_satinbar_page");
      } catch (err) {
        state.error = String(err);
        render();
      }
      break;
    case "record":
      state.recording = true;
      render();
      break;
    case "remove-single":
      state.draft.singleTapHotkey = null;
      state.chooser = null;
      state.recording = false;
      render();
      void persistDraft();
      break;
    default:
      break;
  }
}

async function reloadSettings(): Promise<void> {
  if (state.tauri) {
    try {
      state.config = await invoke<AppConfig>("get_config");
    } catch {
      state.config = defaultConfig();
    }
  }
  state.draft = structuredClone(state.config);
  state.view = "settings";
  state.error = "";
  state.chooser = null;
  render();
  void refreshDevices().then(() => {
    if (state.view === "settings" && !editingField()) render();
  });
  void refreshAsrModels();
}

function editingField(): boolean {
  const active = document.activeElement;
  return (
    active instanceof HTMLInputElement ||
    active instanceof HTMLTextAreaElement ||
    active instanceof HTMLSelectElement
  );
}

async function testLocalModel(): Promise<void> {
  state.formatTest = "Testing…";
  render();
  if (!state.tauri) {
    state.formatTest = "Test runs in the desktop app.";
    render();
    return;
  }
  try {
    state.formatTest = await invoke<string>("test_smart_format", {
      endpoint: state.draft.smartFormatEndpoint,
      model: state.draft.smartFormatModel,
      apiKey: state.draft.smartFormatApiKey,
    });
  } catch (err) {
    state.formatTest = String(err);
  }
  render();
}

async function refreshAsrModels(): Promise<void> {
  if (!state.tauri || state.draft.voiceMode !== "LocalUnsloth") {
    state.asrModels = [];
    return;
  }
  try {
    state.asrModels = await invoke<string[]>("list_asr_models", {
      endpoint: state.draft.smartFormatEndpoint,
      apiKey: state.draft.smartFormatApiKey,
    });
    state.asrError = state.asrModels.length ? "" : "The server lists no speech models. Type the name of the one to use.";
  } catch (err) {
    state.asrModels = [];
    state.asrError = String(err);
  }
  if (state.view === "settings" && !editingField()) render();
}

async function refreshDevices(): Promise<void> {
  if (!state.tauri) {
    state.devices = [];
    return;
  }
  try {
    state.devices = await invoke<string[]>("list_input_devices");
  } catch {
    state.devices = [];
  }
}

function assignBinding(binding: Binding): void {
  if (state.chooser === "global") state.draft.globalHotkey = binding;
  if (state.chooser === "single") state.draft.singleTapHotkey = binding;
  state.chooser = null;
  state.recording = false;
  state.error = "";
  render();
  void persistDraft();
}

let persistTimer: number | undefined;

function schedulePersist(): void {
  if (persistTimer !== undefined) window.clearTimeout(persistTimer);
  persistTimer = window.setTimeout(() => {
    persistTimer = undefined;
    void persistDraft();
  }, 250);
}

async function persistDraft(): Promise<void> {
  const draft = state.draft;
  if (draft.singleTapHotkey && sameBinding(draft.singleTapHotkey, draft.globalHotkey)) {
    state.error = "Single-tap shortcut must be different from global dictation.";
    render();
    return;
  }
  if (state.tauri) {
    try {
      state.config = await invoke<AppConfig>("save_config", { config: draft });
    } catch (err) {
      state.error = String(err);
      render();
      return;
    }
  } else {
    state.config = structuredClone(draft);
  }
  state.error = "";
  state.status = "Settings saved.";
  const status = document.querySelector("[data-ui='save-status']");
  if (status) status.textContent = state.status;
}

function escapeHtml(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;");
}

function escapeAttr(value: string): string {
  return escapeHtml(value).replaceAll('"', "&quot;");
}

window.addEventListener("keydown", (event) => {
  if (!state.recording || !state.chooser) return;
  if (["Control", "Alt", "Shift", "Meta"].includes(event.key)) return;
  const vk = codeToVk(event.code);
  if (vk == null) return;
  event.preventDefault();
  assignBinding({
    vk,
    ctrl: event.ctrlKey,
    alt: event.altKey,
    shift: event.shiftKey,
    win: event.metaKey,
  });
});

async function boot(): Promise<void> {
  if (state.tauri) {
    try {
      state.config = await invoke<AppConfig>("get_config");
    } catch {
      state.config = defaultConfig();
    }
    state.draft = structuredClone(state.config);
    const unlisten: UnlistenFn[] = [];
    unlisten.push(
      await listen<string>("dictation-status", (event) => {
        state.status = event.payload;
      }),
    );
    unlisten.push(
      await listen<{ active: boolean; mode: string }>("dictation-listening", (event) => {
        state.listening = event.payload.active;
        state.mode = event.payload.mode;
        if (event.payload.active) {
          state.session = "";
          state.micLevel = 0;
        }
      }),
    );
    unlisten.push(
      await listen<{ text: string; isFinal: boolean; cancelled: boolean }>("dictation-transcript", (event) => {
        if (event.payload.cancelled) {
          state.session = "";
          return;
        }
        state.session = event.payload.text;
        if (event.payload.isFinal) {
          state.session = "";
          state.listening = false;
        }
      }),
    );
    unlisten.push(
      await listen("open-settings", () => {
        void reloadSettings();
      }),
    );
    unlisten.push(
      await listen("persist-settings", () => {
        void persistDraft();
      }),
    );
    unlisten.push(
      await listen<number>("mic-level", (event) => {
        state.micLevel = Math.min(1, Math.max(0, event.payload));
      }),
    );
    void unlisten;
  }
  if (state.view === "settings") {
    state.draft = structuredClone(state.config);
    void refreshDevices().then(() => {
      if (!editingField()) render();
    });
    void refreshAsrModels();
  }
  render();
}

void boot();
