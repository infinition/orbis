import { initI18n, setLanguage, getLanguage, t } from "./i18n.js";
import { createOrb } from "./orb.js";

const els = {
  orb: document.getElementById("orb"),
  orbCaption: document.getElementById("orb-caption"),
  statusPill: document.getElementById("status-pill"),
  statusLabel: document.getElementById("status-label"),
  language: document.getElementById("language-select"),
  settingsOpen: document.getElementById("settings-open"),
  settingsDialog: document.getElementById("settings-dialog"),
  settingsClose: document.getElementById("settings-close"),
  settingsForm: document.getElementById("settings-form"),
  settingLanguage: document.getElementById("setting-language"),
  settingSttLocale: document.getElementById("setting-stt-locale"),
  settingContinuous: document.getElementById("setting-continuous"),
  settingThinking: document.getElementById("setting-thinking"),
  settingVad: document.getElementById("setting-vad"),
  settingSpeed: document.getElementById("setting-speed"),
  settingBargeIn: document.getElementById("setting-barge-in"),
  mic: document.getElementById("mic"),
  mute: document.getElementById("mute"),
  voicesOpen: document.getElementById("voices-open"),
  voicesDialog: document.getElementById("voices-dialog"),
  voicesClose: document.getElementById("voices-close"),
  voicesText: document.getElementById("voices-text"),
  voicesRead: document.getElementById("voices-read"),
  voicesList: document.getElementById("voices-list"),
  messages: document.getElementById("messages"),
  toast: document.getElementById("toast"),
};

const orb = createOrb(els.orb);

let appState = "idle";
let settings = null;
let toastTimer = 0;
let voices = [];
let previewAudio = null;
let previewUrl = "";

const MUTE_KEY = "orbis.muted";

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
  els.orbCaption.textContent = t(`orb.${state === "offline" ? "idle" : state}`);
  if (state !== "offline") orb.setState(state);
}

function setAppState(next) {
  appState = next;
  renderState();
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
  els.settingThinking.checked = Boolean(data.llm?.thinking);
  els.settingVad.value = String(data.stt?.vad_sensitivity ?? 0.5);
  els.settingSpeed.value = String(data.tts?.speed ?? 1);
  els.settingBargeIn.checked = Boolean(data.conversation?.barge_in);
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

async function saveSettings(event) {
  event.preventDefault();
  const language = els.settingLanguage.value;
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
      },
      llm: { thinking: els.settingThinking.checked },
      tts: { speed: Number(els.settingSpeed.value) },
    });
    if (language !== getLanguage()) await setLanguage(language);
    els.language.value = getLanguage();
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
    const response = await fetch("/api/tts/voices", {
      headers: { Accept: "application/json" },
      signal: AbortSignal.timeout(10000),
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
    if (!response.ok) throw new Error("preview");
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
    await previewAudio.play();
    const sub = button.parentElement?.querySelector(".voice-sub");
    if (sub) sub.textContent = `${voice.engine || ""} · ${voice.locale || ""} · ${elapsed} ms`;
  } catch {
    showToast(t("errors.audio"));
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

function bindEvents() {
  els.language.addEventListener("change", async () => {
    const language = els.language.value;
    try {
      await setLanguage(language);
      els.settingLanguage.value = language;
      await patchSettings({ conversation: { language } });
    } catch {
      showToast(t("errors.save"));
    }
  });

  els.settingsOpen.addEventListener("click", () => openDialog(els.settingsDialog));
  els.settingsClose.addEventListener("click", () => els.settingsDialog.close());
  els.settingsForm.addEventListener("submit", saveSettings);

  els.voicesOpen.addEventListener("click", () => {
    openDialog(els.voicesDialog);
    if (!voices.length) loadVoices();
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

  els.mic.addEventListener("click", () => {
    showToast(t("errors.micPending"));
  });

  const mute = isMuted();
  els.mute.setAttribute("aria-pressed", String(mute));
  els.mute.setAttribute("aria-label", t("dock.mute"));
  els.mute.addEventListener("click", () => {
    const next = els.mute.getAttribute("aria-pressed") !== "true";
    els.mute.setAttribute("aria-pressed", String(next));
    try {
      localStorage.setItem(MUTE_KEY, next ? "1" : "0");
    } catch {
      /* stockage indisponible */
    }
    window.dispatchEvent(new CustomEvent("orbis:muted", { detail: { muted: next } }));
  });

  window.addEventListener("orbis:language", () => {
    els.language.value = getLanguage();
    renderState();
    if (voices.length) renderVoices();
    els.mute.setAttribute("aria-label", t("dock.mute"));
    syncManifest();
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
  els.voicesText.placeholder = t("voices.placeholder");
  syncManifest();
  renderState();
  await loadSettings();
  await checkHealth();
  window.setInterval(checkHealth, 20000);
}

boot();
