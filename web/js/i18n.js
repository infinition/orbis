const SUPPORTED = ["fr", "en"];
const FALLBACK = "fr";
const STORAGE_KEY = "orbis.language";

let catalog = {};
let fallbackCatalog = {};
let current = FALLBACK;

function normalizeLanguage(value) {
  if (!value) return FALLBACK;
  const code = String(value).toLowerCase().split("-")[0];
  return SUPPORTED.includes(code) ? code : FALLBACK;
}

function detectLanguage() {
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    if (stored) return normalizeLanguage(stored);
  } catch {
    /* stockage indisponible */
  }
  return normalizeLanguage(navigator.language);
}

async function loadCatalog(language) {
  const response = await fetch(`/static/locales/${language}.json`, {
    headers: { Accept: "application/json" },
  });
  if (!response.ok) throw new Error(`locale ${language}: ${response.status}`);
  return response.json();
}

function lookup(source, key) {
  return key.split(".").reduce((value, part) => (value == null ? undefined : value[part]), source);
}

function interpolate(template, vars) {
  return template.replace(/\{(\w+)\}/g, (match, name) => {
    if (vars[name] === undefined || vars[name] === null) return match;
    return String(vars[name]);
  });
}

export function t(key, vars = {}) {
  let value = lookup(catalog, key);
  if (value === undefined) value = lookup(fallbackCatalog, key);
  if (value === undefined) return key;

  if (vars.count !== undefined) {
    try {
      const rule = new Intl.PluralRules(current).select(Number(vars.count));
      const plural = lookup(catalog, `${key}_${rule}`) ?? lookup(fallbackCatalog, `${key}_${rule}`);
      if (typeof plural === "string") value = plural;
    } catch {
      /* pas de règle de pluriel */
    }
  }

  return typeof value === "string" ? interpolate(value, vars) : key;
}

export function getLanguage() {
  return current;
}

export function formatNumber(value, options = {}) {
  return new Intl.NumberFormat(current, options).format(value);
}

export function formatDate(value, options = { dateStyle: "medium", timeStyle: "short" }) {
  const date = value instanceof Date ? value : new Date(value);
  return new Intl.DateTimeFormat(current, options).format(date);
}

export function applyTranslations(root = document) {
  for (const node of root.querySelectorAll("[data-i18n]")) {
    const key = node.dataset.i18n;
    if (!key) continue;
    node.textContent = t(key);
  }
  for (const node of root.querySelectorAll("[data-i18n-content]")) {
    node.setAttribute("content", t(node.dataset.i18nContent));
  }
  for (const node of root.querySelectorAll("[data-i18n-placeholder]")) {
    node.setAttribute("placeholder", t(node.dataset.i18nPlaceholder));
  }
  for (const node of root.querySelectorAll("[data-i18n-title]")) {
    node.setAttribute("title", t(node.dataset.i18nTitle));
    if (!node.hasAttribute("aria-label")) {
      node.setAttribute("aria-label", t(node.dataset.i18nTitle));
    }
  }
  document.documentElement.lang = current;
  document.title = t("app.title");
}

export async function setLanguage(language, { persist = true } = {}) {
  const next = normalizeLanguage(language);
  if (next !== current || !Object.keys(catalog).length) {
    catalog = await loadCatalog(next);
    current = next;
  }
  if (!Object.keys(fallbackCatalog).length) {
    fallbackCatalog = next === FALLBACK ? catalog : await loadCatalog(FALLBACK);
  }
  if (persist) {
    try {
      localStorage.setItem(STORAGE_KEY, current);
    } catch {
      /* stockage indisponible */
    }
  }
  applyTranslations();
  window.dispatchEvent(new CustomEvent("orbis:language", { detail: { language: current } }));
  return current;
}

export async function initI18n() {
  return setLanguage(detectLanguage(), { persist: false });
}
