import { t } from "./i18n.js";

const KEYS = {
  speech_permission_denied: "errors.speechPermission",
  locale_unsupported: "errors.speechLocale",
  asset_unavailable: "errors.speechAsset",
  asset_install_failed: "errors.speechAsset",
  speech_unavailable: "errors.speechUnavailable",
  wake_model_missing: "errors.wakeUnavailable",
  wake_model_invalid: "errors.wakeUnavailable",
  wake_runtime_missing: "errors.wakeUnavailable",
  speech_helper_missing: "errors.helperMissing",
  speech_helper_failed: "errors.helperMissing",
  speech_start_timeout: "errors.speechStart",
  speech_timeout: "errors.speechTimeout",
  speech_not_running: "errors.speechUnavailable",
  speech_pipe_closed: "errors.speechUnavailable",
  speech_exited: "errors.speechUnavailable",
  mlx_missing: "errors.mlxMissing",
  llm_unreachable: "errors.llmOffline",
  llm_start_failed: "errors.llmStart",
  llm_timeout: "errors.llmTimeout",
  llm_stream_failed: "errors.llmFailed",
  llm_failed: "errors.llmFailed",
  llm_key_missing: "errors.llmKeyMissing",
  llm_key_invalid: "errors.llmKeyInvalid",
  llm_credit: "errors.llmCredit",
  llm_busy: "errors.llmBusy",
  deepseek_unreachable: "errors.deepseekUnreachable",
  turn_failed: "errors.generic",
  tts_failed: "errors.ttsFailed",
  voicebox_unavailable: "errors.voiceboxUnavailable",
  voicebox_invalid_audio: "errors.voiceboxUnavailable",
  voicebox_failed: "errors.voiceboxUnavailable",
  empty_text: "errors.emptyText",
};

export function errorMessage(code) {
  if (!code) return t("errors.generic");
  if (KEYS[code]) return t(KEYS[code]);
  if (code.startsWith("llm_http_")) return t("errors.llmFailed");
  if (code.startsWith("speech_")) return t("errors.speechUnavailable");
  if (code.startsWith("voicebox_")) return t("errors.voiceboxUnavailable");
  if (code.startsWith("voice_")) return t("errors.ttsFailed");
  return t("errors.generic");
}
