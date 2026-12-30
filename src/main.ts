import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import languages from "../shared/languages.json";

type Use = "speech" | "cleanup";

interface Choice {
  service: string;
  servers: Record<string, { address: string; model: string }>;
  /** Which services have a key. The keys themselves never come to this page. */
  savedKeys: string[];
}

interface Service {
  id: string;
  slot: string;
  name: string;
  server: boolean;
  address: string;
  hint: string;
  needsKey: boolean;
  model: string;
}

interface Info {
  place: string;
  leaves: boolean;
  problem: string | null;
  home: boolean;
}

interface Binding {
  vk: number;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  win: boolean;
}

interface AppConfig {
  speech: Choice;
  cleanup: Choice;
  cleanupTimeoutSecs: number;
  info: Record<Use, Info>;
  voiceLanguage: string;
  autoInsertIntoApp: boolean;
  globalHotkey: Binding;
  singleTapHotkey: Binding | null;
  lowerOtherAppAudio: boolean;
  holdThresholdMs: number;
  doubleTapWindowMs: number;
  microphoneDevice: string;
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
    speech: { service: "browser", servers: {}, savedKeys: [] },
    cleanup: { service: "rules", servers: {}, savedKeys: [] },
    cleanupTimeoutSecs: 5,
    info: {
      speech: { place: "", leaves: false, problem: null, home: false },
      cleanup: { place: "", leaves: false, problem: null, home: false },
    },
    voiceLanguage: "en-US",
    autoInsertIntoApp: true,
    globalHotkey: { ...CTRL_SHIFT_SPACE },
    singleTapHotkey: { ...CTRL_ALT_V },
    lowerOtherAppAudio: true,
    holdThresholdMs: 300,
    doubleTapWindowMs: 400,
    microphoneDevice: "",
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
  services: { speech: [], cleanup: [] } as Record<Use, Service[]>,
  /** The answer to Test, or an error about the address or the key. */
  note: { speech: "", cleanup: "" } as Record<Use, string>,
  models: { speech: [], cleanup: [] } as Record<Use, string[]>,
  typing: { speech: false, cleanup: false } as Record<Use, boolean>,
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
              <div class="row-sub">Used by every speech service</div>
            </div>
            <div class="lang-box" data-ui="language">
              <input class="search" data-ui="language-search" value="${escapeAttr(state.langOpen ? state.query : languageName(state.draft.voiceLanguage))}" placeholder="Search languages" aria-label="Search languages" />
              <div class="lang-list" data-ui="language-list" ${state.langOpen ? "" : "hidden"}>${languageButtons()}</div>
            </div>
          </div>
          ${serviceHtml("speech", "Speech to text", "Who turns your voice into text")}
          <div class="row" data-ui="microphone">
            <div class="row-copy">
              <div class="row-title">Microphone input device</div>
              <div class="row-sub">Records your voice. Chrome, Edge and Windows speech may use the system default instead</div>
            </div>
            <div class="mic-controls">
              <select class="select" data-field="microphoneDevice" aria-label="Microphone input device">
                ${micOptions()}
              </select>
              <button class="ghost refresh-btn" type="button" data-action="refresh-mics">Refresh</button>
            </div>
          </div>
          ${micNote()}
          ${keepLoadedField()}
          <div class="row">
            <div class="row-copy">
              <div class="row-title">Auto-type into the active app</div>
              <div class="row-sub">Insert each phrase, then restore the clipboard</div>
            </div>
            ${switchHtml("auto", state.draft.autoInsertIntoApp)}
          </div>
        </div>
        <h2 class="section-title">Cleanup</h2>
        <div class="group">
          ${serviceHtml("cleanup", "Clean up the text", "Takes out um and uh, stutters and corrections, and lays out lists. A model's text is checked: if it is late or changes what you said, the built-in rules are used.")}
          ${timeoutField()}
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

function current(use: Use): Service | undefined {
  return state.services[use].find((item) => item.id === state.draft[use].service);
}

function serverOf(use: Use, service: Service): { address: string; model: string } {
  const saved = state.draft[use].servers[service.slot];
  return { address: saved?.address || service.address, model: saved?.model || service.model };
}

function serviceHtml(use: Use, title: string, sub: string): string {
  const service = current(use);
  const options = (online: boolean): string =>
    state.services[use]
      .filter((item) => (item.needsKey || (use === "speech" && !item.server)) === online)
      .map((item) => `<option value="${item.id}" ${item.id === service?.id ? "selected" : ""}>${escapeHtml(item.name)}</option>`)
      .join("");
  const info = state.draft.info[use];
  return `
    <div class="row" data-ui="${use}-service">
      <div class="row-copy">
        <div class="row-title">${title}</div>
        <div class="row-sub">${sub}</div>
      </div>
      <select class="select" data-service="${use}" aria-label="${title}">
        <optgroup label="On this PC, or a server you choose">${options(false)}</optgroup>
        <optgroup label="Online">${options(true)}</optgroup>
      </select>
    </div>
    <div class="service" data-ui="${use}-panel">
      <p class="place ${info.leaves ? "leaves" : ""}" data-ui="${use}-place">${escapeHtml(info.place)}</p>
      <p class="form-error" data-ui="${use}-problem" ${info.problem ? "" : "hidden"}>${escapeHtml(problemText(info))}</p>
      ${service?.server ? serverHtml(use, service) : ""}
      <div class="mic-controls">
        <button class="ghost refresh-btn" type="button" data-test="${use}">Test</button>
        <span class="hint" role="status" data-ui="${use}-note">${escapeHtml(state.note[use])}</span>
      </div>
    </div>`;
}

function serverHtml(use: Use, service: Service): string {
  const saved = state.draft[use].savedKeys.includes(service.slot);
  const s1Mini = service.id === "s1-mini";
  const model = s1Mini
    ? `<p class="hint">For English. Load S1-mini in Unsloth first.</p>`
    : `<div class="stack"><span class="label">Model</span><div class="mic-controls" data-ui="${use}-model">${modelHtml(use)}</div></div>`;
  return `
    <label class="stack">
      <span class="label">Address</span>
      <input class="text-input" data-address="${use}" spellcheck="false" value="${escapeAttr(serverOf(use, service).address)}" placeholder="${escapeAttr(service.hint)}" />
    </label>
    <div class="stack">
      <span class="label">API key${service.needsKey ? "" : " (if the server wants one)"}</span>
      <div class="mic-controls">
        <input class="text-input" type="password" data-key="${use}" aria-label="API key" autocomplete="off" placeholder="${keyHint(saved)}" />
        <button class="ghost refresh-btn" type="button" data-remove-key="${use}" ${saved ? "" : "hidden"}>Remove</button>
      </div>
    </div>
    ${model}`;
}

/** The same words are shown while dictating, where "in Settings" helps. */
function problemText(info: Info): string {
  return (info.problem ?? "").replace(/ in Settings$/, ".");
}

function keyHint(saved: boolean): string {
  return saved ? "Saved and encrypted. Type to replace it" : "No key saved";
}

/** A list when the server gave one. A name can always be typed instead. */
function modelHtml(use: Use): string {
  const service = current(use);
  if (!service) return "";
  const model = serverOf(use, service).model;
  const names = [...state.models[use]];
  const refresh = `<button class="ghost refresh-btn" type="button" data-models="${use}">List models</button>`;
  if (names.length === 0 || state.typing[use]) {
    return `<input class="text-input" data-model="${use}" aria-label="Model" spellcheck="false" value="${escapeAttr(model)}" placeholder="Type a model name" />${refresh}`;
  }
  if (!names.includes(model)) names.unshift(model);
  const options = names
    .map((name) => `<option value="${escapeAttr(name)}" ${name === model ? "selected" : ""}>${escapeHtml(name || "Choose a model")}</option>`)
    .join("");
  return `<select class="select" data-model="${use}" aria-label="Model">${options}<option value="${TYPE_A_NAME}">Type another name…</option></select>${refresh}`;
}

// Saved names are trimmed, so none can equal this.
const TYPE_A_NAME = " type";

function timeoutField(): string {
  const service = current("cleanup");
  if (!service?.server || service.id === "s1-mini") return "";
  return `<label class="row">
    <span class="row-copy">
      <span class="row-title">Longest wait</span>
      <span class="row-sub">Seconds to wait for the model before the built-in rules are used (2 to 30)</span>
    </span>
    <input class="text-input seconds" type="number" min="2" max="30" data-field="cleanupTimeout" value="${state.draft.cleanupTimeoutSecs}" />
  </label>`;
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
  const bridgeOrOffline = ["browser", "windows"].includes(state.draft.speech.service);
  if (!specific || !bridgeOrOffline) return "";
  return `<p class="hint mic-note" data-ui="mic-note">Chrome, Edge and Windows speech may ignore this choice. The other services record from it directly.</p>`;
}

function keepLoadedField(): string {
  if (state.draft.speech.service !== "unsloth") return "";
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
  bindServices();
  const timeout = document.querySelector<HTMLInputElement>("[data-field='cleanupTimeout']");
  timeout?.addEventListener("change", () => {
    const parsed = Math.round(Number(timeout.value));
    state.draft.cleanupTimeoutSecs = Math.min(30, Math.max(2, parsed || 5));
    timeout.value = String(state.draft.cleanupTimeoutSecs);
    void persistDraft();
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
}

function each<T extends HTMLElement>(name: string, act: (element: T, use: Use) => void): void {
  document.querySelectorAll<T>(`[data-${name}]`).forEach((element) => {
    act(element, element.getAttribute(`data-${name}`) === "speech" ? "speech" : "cleanup");
  });
}

function bindServices(): void {
  each<HTMLSelectElement>("service", (select, use) => {
    select.addEventListener("change", () => void chooseService(use, select.value));
  });
  // On "change", so that a half-typed address is never saved and never drops the key.
  each<HTMLInputElement>("address", (input, use) => {
    input.addEventListener("change", () => void change(use, "set_address", { address: input.value }));
  });
  each<HTMLInputElement>("key", (input, use) => {
    input.addEventListener("change", () => {
      if (input.value.trim()) void change(use, "set_key", { address: addressShown(use), key: input.value });
    });
  });
  each("remove-key", (button, use) => {
    button.addEventListener("click", () => void change(use, "set_key", { address: addressShown(use), key: "" }));
  });
  each("test", (button, use) => {
    button.addEventListener("click", () => void testService(use));
  });
  bindModels();
}

function bindModels(): void {
  each<HTMLInputElement | HTMLSelectElement>("model", (field, use) => {
    field.onchange = () => {
      const service = current(use);
      if (!service) return;
      if (field.value === TYPE_A_NAME) {
        state.typing[use] = true;
        showModels(use);
        document.querySelector<HTMLInputElement>(`[data-model='${use}']`)?.select();
        return;
      }
      state.draft[use].servers[service.slot] = {
        address: state.draft[use].servers[service.slot]?.address ?? "",
        model: field.value.trim(),
      };
      state.note[use] = "";
      void persistDraft();
    };
  });
  each("models", (button, use) => {
    button.onclick = () => void listModels(use, true);
  });
}

function addressShown(use: Use): string {
  return document.querySelector<HTMLInputElement>(`[data-address='${use}']`)?.value ?? "";
}

/** Updates one service's lines in place. A full redraw could swallow a click. */
function showService(use: Use): void {
  const service = current(use);
  const info = state.draft.info[use];
  const part = <T extends HTMLElement>(name: string): T | null => document.querySelector<T>(`[data-ui='${use}-${name}']`);
  const place = part("place");
  if (place) {
    place.textContent = info.place;
    place.classList.toggle("leaves", info.leaves);
  }
  const problem = part("problem");
  if (problem) {
    problem.textContent = problemText(info);
    problem.hidden = !info.problem;
  }
  const note = part("note");
  if (note) note.textContent = state.note[use];
  if (!service?.server) return;
  const saved = state.draft[use].savedKeys.includes(service.slot);
  const key = document.querySelector<HTMLInputElement>(`[data-key='${use}']`);
  if (key) key.placeholder = keyHint(saved);
  const remove = document.querySelector<HTMLElement>(`[data-remove-key='${use}']`);
  if (remove) remove.hidden = !saved;
}

function showModels(use: Use): void {
  const slot = document.querySelector<HTMLElement>(`[data-ui='${use}-model']`);
  if (!slot) return;
  slot.innerHTML = modelHtml(use);
  bindModels();
}

async function chooseService(use: Use, id: string): Promise<void> {
  state.draft[use].service = id;
  state.models[use] = [];
  state.typing[use] = false;
  state.note[use] = "";
  await persistDraft();
  render();
  await listModels(use, false);
}

/** Saves an address or a key. The app decides what that does to the other. */
async function change(use: Use, command: string, values: Record<string, string>): Promise<void> {
  const service = current(use);
  if (!state.tauri || !service) return;
  await persistDraft();
  try {
    await inOrder(async () => {
      const view = await invoke<AppConfig>(command, { part: use, service: service.id, ...values });
      state.config = view;
      state.draft[use] = structuredClone(view[use]);
      state.draft.info = view.info;
    });
    state.note[use] = "";
    const field = document.querySelector<HTMLInputElement>(command === "set_key" ? `[data-key='${use}']` : `[data-address='${use}']`);
    if (field && current(use)?.id === service.id) field.value = command === "set_key" ? "" : serverOf(use, service).address;
  } catch (err) {
    state.note[use] = String(err);
  }
  showService(use);
  if (!state.note[use]) await listModels(use, command === "set_key" && Boolean(values.key));
}

/** Lists by itself only from servers at home. Others are asked after a key or a click. */
async function listModels(use: Use, asked: boolean): Promise<void> {
  const service = current(use);
  if (!state.tauri || !service?.server || service.id === "s1-mini") return;
  if (!asked && !state.draft.info[use].home) return;
  let names: string[] = [];
  try {
    await saved;
    names = await invoke<string[]>("list_models", { part: use });
    if (asked) state.note[use] = names.length ? "" : "The server listed no models. Type a name.";
  } catch (err) {
    if (asked) state.note[use] = String(err);
  }
  if (current(use)?.id !== service.id) return;
  state.models[use] = names;
  if (asked) state.typing[use] = false;
  const field = document.querySelector(`[data-model='${use}']`);
  if (field !== document.activeElement) showModels(use);
  showService(use);
}

async function testService(use: Use): Promise<void> {
  const service = state.draft[use].service;
  state.note[use] = "Testing…";
  showService(use);
  let note = "Test runs in the desktop app.";
  if (state.tauri) {
    try {
      await saved;
      note = await invoke<string>("test_service", { part: use });
    } catch (err) {
      note = String(err);
    }
  }
  if (state.draft[use].service !== service) return;
  state.note[use] = note;
  showService(use);
}

async function onAction(action: string): Promise<void> {
  switch (action) {
    case "refresh-mics":
      await refreshDevices();
      render();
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
  void listModels("speech", false);
  void listModels("cleanup", false);
}

function editingField(): boolean {
  const active = document.activeElement;
  return (
    active instanceof HTMLInputElement ||
    active instanceof HTMLTextAreaElement ||
    active instanceof HTMLSelectElement
  );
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

/** The last save. Saves run one after another, and tests wait for them. */
let saved: Promise<void> = Promise.resolve();

function inOrder(save: () => Promise<void>): Promise<void> {
  const next = saved.then(save);
  saved = next.catch(() => undefined);
  return next;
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
      await inOrder(async () => {
        const view = await invoke<AppConfig>("save_config", { config: draft });
        state.config = view;
        state.draft.info = view.info;
      });
      showService("speech");
      showService("cleanup");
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
      state.services = await invoke<Record<Use, Service[]>>("list_services");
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
        // Leaving a field saves what was typed in it.
        if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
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
    void listModels("speech", false);
    void listModels("cleanup", false);
  }
  render();
}

void boot();
