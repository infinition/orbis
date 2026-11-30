import { initI18n, setLanguage, getLanguage, t } from "./i18n.js";
import { createOrb } from "./orb.js";
import { createChat } from "./chat.js";
import { createSocket } from "./socket.js";
import { createPlayer } from "./audio/player.js";
import { createRecorder } from "./audio/recorder.js";
import { errorMessage } from "./errors.js";

const els = {
  orb: document.getElementById("orb"),
  orbCaption: document.getElementById("orb-caption"),
  statusPill: document.getElementById("status-pill"),
  brandProvider: document.getElementById("brand-provider"),
  dockHint: document.getElementById("dock-hint"),
  statusLabel: document.getElementById("status-label"),
  language: document.getElementById("language-select"),
  settingsOpen: document.getElementById("settings-open"),
  settingsDialog: document.getElementById("settings-dialog"),
  settingsClose: document.getElementById("settings-close"),
  settingsForm: document.getElementById("settings-form"),
  settingLanguage: document.getElementById("setting-language"),
  settingSttLocale: document.getElementById("setting-stt-locale"),
  settingContinuous: document.getElementById("setting-continuous"),
  settingWake: document.getElementById("setting-wake"),
  settingWakeWord: document.getElementById("setting-wake-word"),
  settingProvider: document.getElementById("setting-provider"),
  settingApiKey: document.getElementById("setting-api-key"),
  settingApiKeyState: document.getElementById("setting-api-key-state"),
  settingApiKeyClear: document.getElementById("setting-api-key-clear"),
  settingVad: document.getElementById("setting-vad"),
  settingSpeed: document.getElementById("setting-speed"),
  settingBargeIn: document.getElementById("setting-barge-in"),
  mic: document.getElementById("mic"),
  wakeMode: document.getElementById("wake-mode"),
  mute: document.getElementById("mute"),
  voicesOpen: document.getElementById("voices-open"),
  voicesDialog: document.getElementById("voices-dialog"),
  voicesClose: document.getElementById("voices-close"),
  voicesText: document.getElementById("voices-text"),
  voicesRead: document.getElementById("voices-read"),
  voicesList: document.getElementById("voices-list"),
  messages: document.getElementById("messages"),
  composer: document.getElementById("composer"),
  prompt: document.getElementById("prompt"),
  send: document.getElementById("send"),
  toast: document.getElementById("toast"),
};

const orb = createOrb(els.orb, {
  onSleepChange: () => renderOrbCaption(),
  onPet: () => showOrbCaption("orb.pet", 1600),
});
const chat = createChat(els.messages);
const player = createPlayer();
const recorder = createRecorder();

let socket = null;
let appState = "idle";
let settings = null;
let toastTimer = 0;
let orbCaptionTimer = 0;
let voices = [];
let previewAudio = null;
let previewUrl = "";
let micActive = false;
let micStarting = false;
let micToken = 0;
let pendingState = null;
let pendingReply = null;
let wakeTimer = 0;
let wakeArmedTimer = 0;
let wakeArmedUntil = 0;
let bargeRing = [];
let bargeHot = 0;
let bargeArmedAt = 0;
let bargeTriggered = false;
let micUserStopped = false;

const BARGE_FRAMES = 24;
const BARGE_HOT_FRAMES = 15;
const BARGE_ARM_MS = 450;
const WAKE_SESSION_MS = 8000;

const MUTE_KEY = "orbis.muted";

function wakeWord() {
  return (settings?.stt?.wake_word || "Orbis").trim();
}

function isMuted() {
  try {
    return localStorage.getItem(MUTE_KEY) === "1";
  } catch {
    return false;
  }
}

function showToast(message) {
  if (!message) return;
  els.toast.textContent = message;
  els.toast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    els.toast.hidden = true;
  }, 2800);
}

function renderState() {
  const known = ["idle", "listening", "thinking", "speaking", "offline"];
  const state = known.includes(appState) ? appState : "idle";
  els.statusPill.dataset.state = state;
  els.statusLabel.textContent = t(`status.${state}`);
  orb.setState(state);
  renderOrbCaption();
}

function renderOrbCaption() {
  const known = ["idle", "listening", "thinking", "speaking", "offline"];
  const state = known.includes(appState) ? appState : "idle";
  const key = state === "idle" && orb.isSleeping() ? "orb.sleeping" : `orb.${state}`;
  els.orbCaption.textContent = t(key);
}

function showOrbCaption(key, duration = 1600) {
  els.orbCaption.textContent = t(key);
  clearTimeout(orbCaptionTimer);
  orbCaptionTimer = window.setTimeout(renderOrbCaption, duration);
}

function setAppState(next) {
  appState = next;
  renderState();
  renderDockHint();
}

function setServerState(state) {
  if (!["idle", "listening", "thinking", "speaking", "offline"].includes(state)) {
    return;
  }
  setAppState(state);
}

function armWakeSession() {
  if (!settings?.stt?.wake_enabled) return;
  wakeArmedUntil = performance.now() + WAKE_SESSION_MS;
  clearTimeout(wakeArmedTimer);
  wakeArmedTimer = window.setTimeout(() => {
    wakeArmedUntil = 0;
    renderDockHint();
  }, WAKE_SESSION_MS);
  renderDockHint();
}

function clearWakeSession() {
  clearTimeout(wakeArmedTimer);
  wakeArmedUntil = 0;
  renderDockHint();
}

function showWakeCue(turn) {
  orb.wake();
  chat.clearPartial(turn);
  chat.showStatus(t("chat.wake"));
  armWakeSession();
  clearTimeout(wakeTimer);
  wakeTimer = window.setTimeout(() => {
    if (appState === "listening") chat.hideStatus();
  }, 4000);
}

function applyServerState(state, turn) {
  const previous = appState;
  setServerState(state);
  if (state === "thinking") {
    chat.showStatus(t("chat.thinking"));
  }
  if (state === "thinking" || state === "speaking") {
    chat.clearPartial();
  }
  if (state === "speaking") {
    bargeRing = [];
    bargeHot = 0;
    bargeTriggered = false;
    bargeArmedAt = performance.now();
  }
  if (state === "idle") {
    chat.hideStatus();
    if (
      micActive &&
      settings &&
      settings.conversation?.continuous === false &&
      !settings.stt?.wake_enabled
    ) {
      stopMic({ notify: false });
    }
  }
  if (previous === "speaking" && (state === "listening" || state === "idle")) {
    orb.react("happy", 1100);
  }
}

function finishReplyPlayback() {
  const reply = pendingReply;
  pendingReply = null;
  if (!reply || !reply.followup) return;
  if (!micActive || !settings?.stt?.wake_enabled) return;
  if (!socket?.isOpen()) return;
  socket.send({ type: "playback_end", turn_id: reply.turn });
  armWakeSession();
}

function onServerState(state, turn) {
  if (
    (state === "idle" || state === "listening") &&
    player.active()
  ) {
    pendingState = { state, turn };
    return;
  }
  applyServerState(state, turn);
}

function handleAudio(buffer) {
  if (buffer.byteLength < 5) return;
  const view = new DataView(buffer);
  if (view.getUint8(0) !== 2) return;
  player.push(buffer.slice(5));
}

function handleEvent(event) {
  switch (event.type) {
    case "ready":
      pendingState = null;
      pendingReply = null;
      break;
    case "state":
      onServerState(event.state, event.turn_id);
      break;
    case "partial":
      chat.setPartial(event.turn_id, event.text);
      break;
    case "final":
      chat.clearPartial(event.turn_id);
      if (event.text && event.text.trim()) chat.addUser(event.text.trim());
      break;
    case "wake":
      showWakeCue(event.turn_id);
      break;
    case "assistant_delta":
      chat.appendAssistant(event.turn_id, event.text);
      break;
    case "assistant_done":
      chat.finishAssistant(event.turn_id, event.text);
      pendingReply = { turn: event.turn_id, followup: Boolean(event.followup) };
      if (!player.active()) finishReplyPlayback();
      break;
    case "audio_begin":
      player.ensure().catch(() => {});
      break;
    case "metrics":
      chat.setMetrics(event.turn_id, event);
      break;
    case "error":
      handleServerError(event.code);
      break;
    case "pong":
      break;
    default:
      break;
  }
}

function handleServerError(code) {
  const message = errorMessage(code);
  chat.addError(message);
  if (
    code.startsWith("speech_") ||
    code.startsWith("locale_") ||
    code.startsWith("asset_")
  ) {
    if (micActive || micStarting) stopMic({ notify: false, silent: true });
    showToast(message);
  }
}

function handleSocketOpen() {
  socket?.send({ type: "config", language: getLanguage() });
  if (appState === "offline") setAppState("idle");
  if (micActive) socket?.send({ type: "start" });
  else ensureWakeMic();
}

async function ensureWakeMic() {
  if (micActive || micStarting || micUserStopped) return;
  if (!settings?.stt?.wake_enabled) return;
  await startMic({ passive: true });
}

function handleSocketClose() {
  pendingState = null;
  pendingReply = null;
  player.clear();
  if (appState !== "offline") setAppState("offline");
  if (micActive || micStarting) {
    stopMic({ notify: false, silent: true });
  }
}

function syncSocketLanguage() {
  socket?.send({ type: "config", language: getLanguage() });
}

async function checkHealth() {
  try {
    const response = await fetch("/api/health", {
      headers: { Accept: "application/json" },
      signal: AbortSignal.timeout(3000),
    });
    if (!response.ok) throw new Error("health");
    if (appState === "offline") setAppState("idle");
  } catch {
    if (appState !== "listening" && appState !== "thinking" && appState !== "speaking") {
      setAppState("offline");
    }
  }
}

function fillSettings(data) {
  settings = data;
  const language = data.conversation?.language || getLanguage();
  els.settingLanguage.value = language;
  els.settingSttLocale.value = data.stt?.locale || "fr-FR";
  els.settingContinuous.checked = Boolean(data.conversation?.continuous);
  els.settingWake.checked = Boolean(data.stt?.wake_enabled);
  els.settingWakeWord.value = data.stt?.wake_word || "";
  els.settingProvider.value = data.llm?.provider || "local";
  renderProviderBadge(data.llm?.provider || "local");
  els.settingApiKey.value = "";
  els.settingVad.value = String(data.stt?.vad_sensitivity ?? 0.5);
  els.settingSpeed.value = String(data.tts?.speed ?? 1);
  els.settingBargeIn.checked = Boolean(data.conversation?.barge_in);
  syncWakeInput();
  syncLlmInputs();
  renderWakeMode();
  renderDockHint();
}

function renderWakeMode() {
  if (!els.wakeMode) return;
  const armed = Boolean(settings?.stt?.wake_enabled) && (micActive || micStarting);
  els.wakeMode.setAttribute("aria-pressed", String(armed));
  els.wakeMode.setAttribute(
    "aria-label",
    t(armed ? "dock.wakeModeStop" : "dock.wakeMode")
  );
  els.wakeMode.title = t(armed ? "dock.wakeModeStop" : "dock.wakeMode");
  els.wakeMode.disabled = !settings;
}

function renderDockHint() {
  if (!els.dockHint) return;
  if (settings?.stt?.wake_enabled) {
    if (micActive && performance.now() < wakeArmedUntil) {
      els.dockHint.textContent = t("dock.hintArmed");
      return;
    }
    const key = micActive ? "dock.hintWake" : "dock.hintWakeIdle";
    els.dockHint.textContent = t(key, { word: wakeWord() });
    return;
  }
  els.dockHint.textContent = t("dock.hint");
}

function syncWakeInput() {
  els.settingWakeWord.disabled = !els.settingWake.checked;
}

function renderProviderBadge(provider) {
  if (!els.brandProvider) return;
  const key = provider === "deepseek" ? "app.deepseek" : "app.local";
  els.brandProvider.dataset.i18n = key;
  els.brandProvider.textContent = t(key);
}

function syncLlmInputs() {
  const deepseek = els.settingProvider.value === "deepseek";
  const hasKey = Boolean(settings?.llm?.deepseek_api_key_set);
  if (els.settingApiKeyState) {
    els.settingApiKeyState.textContent = hasKey
      ? t("settings.apiKeyStored")
      : t(deepseek ? "settings.apiKeyMissing" : "settings.apiKeyEmpty");
  }
  els.settingApiKeyClear.hidden = !hasKey;
  els.settingApiKey.placeholder = hasKey
    ? t("settings.apiKeySavedPlaceholder")
    : "sk-...";
}

async function loadSettings() {
  try {
    const response = await fetch("/api/settings", {
      headers: { Accept: "application/json" },
      signal: AbortSignal.timeout(3000),
    });
    if (!response.ok) throw new Error("settings");
    fillSettings(await response.json());
  } catch {
    showToast(t("errors.network"));
  }
}

async function patchSettings(patch) {
  const response = await fetch("/api/settings", {
    method: "PUT",
    headers: { "Content-Type": "application/json", Accept: "application/json" },
    body: JSON.stringify(patch),
  });
  if (!response.ok) throw new Error("settings");
  const data = await response.json();
  fillSettings(data);
  return data;
}

async function clearApiKey() {
  try {
    const response = await fetch("/api/settings/llm-key", {
      method: "DELETE",
      headers: { Accept: "application/json" },
    });
    if (!response.ok) throw new Error("settings");
    fillSettings(await response.json());
    showToast(t("settings.apiKeyCleared"));
  } catch {
    showToast(t("errors.save"));
  }
}

async function saveSettings(event) {
  event.preventDefault();
  const language = els.settingLanguage.value;
  const provider = els.settingProvider.value;
  const apiKey = els.settingApiKey.value.trim();
  if (
    provider === "deepseek" &&
    !apiKey &&
    !settings?.llm?.deepseek_api_key_set
  ) {
    showToast(t("errors.llmKeyMissing"));
    els.settingApiKey.focus();
    return;
  }
  const llm = { provider };
  if (apiKey) llm.deepseek_api_key = apiKey;
  try {
    await patchSettings({
      conversation: {
        language,
        continuous: els.settingContinuous.checked,
        barge_in: els.settingBargeIn.checked,
      },
      stt: {
        locale: els.settingSttLocale.value,
        vad_sensitivity: Number(els.settingVad.value),
        wake_enabled: els.settingWake.checked,
        wake_word: els.settingWakeWord.value.trim() || "Orbis",
      },
      llm,
      tts: { speed: Number(els.settingSpeed.value) },
    });
    if (language !== getLanguage()) await setLanguage(language);
    els.language.value = getLanguage();
    syncSocketLanguage();
    els.settingsDialog.close();
    showToast(t("settings.saved"));
  } catch {
    showToast(t("errors.save"));
  }
}

function renderVoices() {
  els.voicesList.replaceChildren();
  if (!voices.length) {
    const empty = document.createElement("p");
    empty.className = "sheet-intro";
    empty.textContent = t("voices.empty");
    els.voicesList.append(empty);
    return;
  }

  for (const voice of voices) {
    const row = document.createElement("div");
    row.className = "voice-row";

    const meta = document.createElement("div");
    meta.className = "voice-meta";
    const name = document.createElement("span");
    name.className = "voice-name";
    name.textContent = voice.name || voice.id;
    const sub = document.createElement("span");
    sub.className = "voice-sub";
    sub.textContent = `${voice.engine || ""} · ${voice.locale || ""}`;
    meta.append(name, sub);

    const play = document.createElement("button");
    play.type = "button";
    play.className = "text-btn voice-play";
    play.textContent = t("voices.read");
    play.addEventListener("click", () => previewVoice(voice, play));

    const choose = document.createElement("button");
    choose.type = "button";
    choose.className = "text-btn voice-play";
    choose.textContent = t("voices.choose");
    choose.addEventListener("click", () => chooseVoice(voice));

    row.append(meta, play, choose);
    els.voicesList.append(row);
  }
}

async function loadVoices() {
  els.voicesList.replaceChildren();
  const loading = document.createElement("p");
  loading.className = "sheet-intro";
  loading.textContent = t("voices.loading");
  els.voicesList.append(loading);
  try {
    const response = await fetch("/api/tts/voices?refresh=1", {
      headers: { Accept: "application/json" },
      signal: AbortSignal.timeout(20000),
    });
    if (!response.ok) throw new Error("voices");
    const data = await response.json();
    voices = Array.isArray(data.voices) ? data.voices : [];
    renderVoices();
  } catch {
    voices = [];
    els.voicesList.replaceChildren();
    const empty = document.createElement("p");
    empty.className = "sheet-intro";
    empty.textContent = t("voices.empty");
    els.voicesList.append(empty);
  }
}

async function previewVoice(voice, button) {
  const text = els.voicesText.value.trim() || t("voices.sample");
  if (!text) {
    showToast(t("errors.emptyText"));
    return;
  }
  button.disabled = true;
  const original = button.textContent;
  button.textContent = t("voices.loading");
  try {
    const started = performance.now();
    const response = await fetch("/api/tts/preview", {
      method: "POST",
      headers: { "Content-Type": "application/json", Accept: "audio/wav" },
      body: JSON.stringify({
        text,
        engine: voice.engine,
        voice: voice.id,
        speed: Number(els.settingSpeed.value) || 1,
      }),
    });
    if (!response.ok) {
      let code = "tts_failed";
      try {
        const data = await response.json();
        if (data?.error) code = data.error;
      } catch {
        /* réponse sans code */
      }
      throw new Error(code);
    }
    const blob = await response.blob();
    const elapsed = Math.round(performance.now() - started);

    if (previewAudio) {
      previewAudio.pause();
      previewAudio = null;
    }
    if (previewUrl) URL.revokeObjectURL(previewUrl);
    previewUrl = URL.createObjectURL(blob);
    previewAudio = new Audio(previewUrl);
    previewAudio.addEventListener("ended", () => {
      URL.revokeObjectURL(previewUrl);
      previewUrl = "";
    });
    player.clear();
    await previewAudio.play();
    const sub = button.parentElement?.querySelector(".voice-sub");
    if (sub) sub.textContent = `${voice.engine || ""} · ${voice.locale || ""} · ${elapsed} ms`;
  } catch (error) {
    showToast(errorMessage(error.message) || t("errors.audio"));
  } finally {
    button.disabled = false;
    button.textContent = original;
  }
}

async function chooseVoice(voice) {
  try {
    await patchSettings({ tts: { engine: voice.engine, voice: voice.id } });
    showToast(t("settings.saved"));
  } catch {
    showToast(t("errors.save"));
  }
}

function openDialog(dialog) {
  if (typeof dialog.showModal === "function") dialog.showModal();
  else dialog.setAttribute("open", "");
}

function syncManifest() {
  const link = document.querySelector('link[rel="manifest"]');
  if (link) link.href = `/manifest.webmanifest?lang=${getLanguage()}`;
}

function autoGrow() {
  els.prompt.style.height = "auto";
  els.prompt.style.height = `${Math.min(els.prompt.scrollHeight, 132)}px`;
  els.send.disabled = !els.prompt.value.trim();
}

function submitPrompt() {
  const text = els.prompt.value.trim();
  if (!text) return;
  if (!socket?.isOpen()) {
    showToast(t("errors.connection"));
    return;
  }
  player.ensure().catch(() => {});
  player.clear();
  pendingState = null;
  pendingReply = null;
  chat.clearPartial();
  chat.addUser(text);
  socket.send({ type: "text", text });
  els.prompt.value = "";
  autoGrow();
}

async function startMic(options = {}) {
  if (micStarting || micActive) return;
  if (!socket?.isOpen()) {
    if (!options.passive) showToast(t("errors.connection"));
    return;
  }
  const token = ++micToken;
  micStarting = true;
  micUserStopped = false;
  els.mic.disabled = true;
  try {
    if (options.passive) {
      player.ensure().catch(() => {});
    } else {
      await player.ensure();
    }
    await recorder.start({ onFrame: handleMicFrame });
    if (token !== micToken) {
      await recorder.stop();
      return;
    }
    micActive = true;
    micStarting = false;
    els.mic.setAttribute("aria-pressed", "true");
    els.mic.setAttribute("aria-label", t("dock.micStop"));
    socket.send({ type: "start" });
    setAppState("listening");
    renderWakeMode();
    renderDockHint();
  } catch {
    if (token !== micToken) return;
    micActive = false;
    micStarting = false;
    await recorder.stop();
    socket.send({ type: "stop" });
    showToast(t("errors.micDenied"));
    chat.addError(t("errors.micDenied"));
  } finally {
    els.mic.disabled = false;
  }
}

async function stopMic(options = {}) {
  micToken += 1;
  const wasActive = micActive || micStarting;
  micActive = false;
  micStarting = false;
  if (options.notify !== false) micUserStopped = true;
  els.mic.setAttribute("aria-pressed", "false");
  els.mic.setAttribute("aria-label", t("dock.mic"));
  clearWakeSession();
  pendingReply = null;
  await recorder.stop();
  if (options.notify !== false && socket?.isOpen()) {
    socket.send({ type: "stop" });
  }
  if (wasActive && !options.silent && appState === "listening") {
    setAppState("idle");
  }
  renderWakeMode();
  renderDockHint();
}

function bargeEnabled() {
  return Boolean(micActive && settings?.conversation?.barge_in);
}

function handleMicFrame(frame, level) {
  if (appState === "speaking") {
    if (!bargeEnabled() || bargeTriggered) return;
    bargeRing.push(frame);
    if (bargeRing.length > BARGE_FRAMES) bargeRing.shift();
    if (performance.now() - bargeArmedAt < BARGE_ARM_MS) return;
    const threshold = Math.max(0.05, player.level() * 0.18);
    if (level > threshold) {
      bargeHot += 1;
      if (bargeHot >= BARGE_HOT_FRAMES) {
        bargeTriggered = true;
        triggerBarge();
      }
    } else {
      bargeHot = 0;
    }
    return;
  }

  bargeRing = [];
  bargeHot = 0;
  if (appState === "listening" && socket?.isOpen()) {
    socket.sendBytes(frame);
  }
}

function triggerBarge() {
  const frames = bargeRing.slice();
  bargeRing = [];
  bargeHot = 0;
  player.clear();
  pendingState = null;
  pendingReply = null;
  chat.hideStatus();
  chat.clearPartial();
  socket?.send({ type: "interrupt", listen: true });
  setAppState("listening");
  armWakeSession();
  if (!socket?.isOpen()) return;
  for (const frame of frames) socket.sendBytes(frame);
  window.setTimeout(() => {
    bargeTriggered = false;
  }, 1000);
}

function toggleMic() {
  if (appState === "thinking" || appState === "speaking") {
    interrupt();
    return;
  }
  if (micActive || micStarting) {
    stopMic();
  } else {
    startMic();
  }
}

async function toggleWakeMode() {
  if (!settings) return;
  if (micActive || micStarting) {
    if (settings.stt?.wake_enabled) {
      await stopMic();
      showToast(t("dock.wakeOff"));
      return;
    }
    try {
      await patchSettings({ stt: { wake_enabled: true } });
      showToast(t("dock.wakeOn", { word: wakeWord() }));
    } catch {
      showToast(t("errors.save"));
    }
    return;
  }
  if (!settings.stt?.wake_enabled) {
    try {
      await patchSettings({ stt: { wake_enabled: true } });
    } catch {
      showToast(t("errors.save"));
      return;
    }
  }
  await startMic();
  showToast(t("dock.wakeOn", { word: wakeWord() }));
}

function interrupt() {
  player.clear();
  pendingState = null;
  pendingReply = null;
  bargeRing = [];
  bargeHot = 0;
  bargeTriggered = false;
  chat.hideStatus();
  chat.clearPartial();
  socket?.send({ type: "interrupt" });
  if (!micActive) setAppState("idle");
}

function animate() {
  orb.setLevel(appState === "speaking" ? player.level() : 0);
  requestAnimationFrame(animate);
}

function bindEvents() {
  els.language.addEventListener("change", async () => {
    const language = els.language.value;
    try {
      await setLanguage(language);
      els.settingLanguage.value = language;
      await patchSettings({ conversation: { language } });
      syncSocketLanguage();
    } catch {
      showToast(t("errors.save"));
    }
  });

  els.settingsOpen.addEventListener("click", () => openDialog(els.settingsDialog));
  els.settingsClose.addEventListener("click", () => els.settingsDialog.close());
  els.settingsForm.addEventListener("submit", saveSettings);
  els.settingProvider.addEventListener("change", syncLlmInputs);
  els.settingApiKeyClear.addEventListener("click", clearApiKey);

  els.voicesOpen.addEventListener("click", () => {
    openDialog(els.voicesDialog);
    loadVoices();
  });
  els.voicesClose.addEventListener("click", () => els.voicesDialog.close());
  els.voicesRead.addEventListener("click", () => {
    const voice = voices[0];
    if (voice) previewVoice(voice, els.voicesRead);
    else showToast(t("voices.empty"));
  });

  for (const dialog of [els.settingsDialog, els.voicesDialog]) {
    dialog.addEventListener("click", (event) => {
      if (event.target === dialog) dialog.close();
    });
  }

  els.mic.addEventListener("click", toggleMic);
  els.wakeMode.addEventListener("click", toggleWakeMode);
  els.settingWake.addEventListener("change", syncWakeInput);

  els.composer.addEventListener("submit", (event) => {
    event.preventDefault();
    submitPrompt();
  });
  els.prompt.addEventListener("input", autoGrow);
  els.prompt.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      submitPrompt();
    }
  });

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      if (els.settingsDialog.open || els.voicesDialog.open) return;
      if (appState === "thinking" || appState === "speaking") interrupt();
    }
  });

  const mute = isMuted();
  player.setMuted(mute);
  els.mute.setAttribute("aria-pressed", String(mute));
  els.mute.setAttribute("aria-label", t("dock.mute"));
  els.mute.addEventListener("click", () => {
    const next = els.mute.getAttribute("aria-pressed") !== "true";
    els.mute.setAttribute("aria-pressed", String(next));
    player.setMuted(next);
    try {
      localStorage.setItem(MUTE_KEY, next ? "1" : "0");
    } catch {
      /* stockage indisponible */
    }
  });

  window.addEventListener("orbis:language", () => {
    els.language.value = getLanguage();
    renderState();
    if (voices.length) renderVoices();
    els.mute.setAttribute("aria-label", t("dock.mute"));
    els.mic.setAttribute(
      "aria-label",
      micActive ? t("dock.micStop") : t("dock.mic")
    );
    autoGrow();
    renderWakeMode();
    renderDockHint();
    syncLlmInputs();
    syncManifest();
  });

  player.onDrained(() => {
    finishReplyPlayback();
    if (!pendingState) return;
    const { state, turn } = pendingState;
    pendingState = null;
    applyServerState(state, turn);
  });
}

async function boot() {
  bindEvents();
  try {
    await initI18n();
  } catch {
    /* les clés restent visibles si les catalogues manquent */
  }
  els.language.value = getLanguage();
  els.settingLanguage.value = getLanguage();
  autoGrow();
  syncManifest();
  renderState();
  renderWakeMode();
  requestAnimationFrame(animate);

  socket = createSocket({
    onEvent: handleEvent,
    onAudio: handleAudio,
    onOpen: handleSocketOpen,
    onClose: handleSocketClose,
  });
  socket.connect();

  await loadSettings();
  await ensureWakeMic();
  await checkHealth();
  window.setInterval(checkHealth, 20000);
  window.addEventListener(
    "pointerdown",
    () => {
      player.ensure().catch(() => {});
      recorder.resume().catch(() => {});
      ensureWakeMic();
    },
    { once: true }
  );
}

boot();
