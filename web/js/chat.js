import { formatNumber, t } from "./i18n.js";

export function createChat(container) {
  let partial = null;
  let partialTurn = 0;
  let assistant = null;
  let assistantTurn = 0;
  let status = null;
  const pendingMetrics = new Map();
  let errorCount = 0;

  function nearBottom() {
    return (
      container.scrollHeight - container.scrollTop - container.clientHeight < 90
    );
  }

  function scroll(force = false) {
    if (force || nearBottom()) {
      container.scrollTop = container.scrollHeight;
    }
  }

  function article(role, className = "") {
    const element = document.createElement("article");
    element.className = `msg msg-${role}${className ? ` ${className}` : ""}`;
    const text = document.createElement("p");
    element.append(text);
    container.append(element);
    scroll(true);
    return { element, text };
  }

  function addUser(text) {
    const message = article("user");
    message.text.textContent = text;
    return message;
  }

  function addError(message) {
    if (errorCount >= 3) return;
    errorCount += 1;
    const element = document.createElement("p");
    element.className = "msg msg-error";
    element.setAttribute("role", "alert");
    element.textContent = message;
    container.append(element);
    scroll(true);
  }

  function showStatus(text) {
    if (status) {
      status.text.textContent = text;
      scroll();
      return;
    }
    status = article("assistant", "msg-status");
    status.text.textContent = text;
  }

  function hideStatus() {
    status?.element.remove();
    status = null;
  }

  function beginAssistant(turn) {
    if (assistant && assistantTurn === turn) return assistant;
    hideStatus();
    assistantTurn = turn;
    assistant = article("assistant");
    assistant.element.dataset.turn = String(turn);
    applyMetrics(turn);
    return assistant;
  }

  function appendAssistant(turn, delta) {
    const message = beginAssistant(turn);
    message.text.textContent += delta;
    scroll();
  }

  function finishAssistant(turn, text) {
    if (!text) {
      if (assistant && assistantTurn === turn && !assistant.text.textContent) {
        assistant.element.remove();
        assistant = null;
      }
      hideStatus();
      return;
    }
    const message = beginAssistant(turn);
    message.text.textContent = text;
    hideStatus();
    applyMetrics(turn);
    scroll();
  }

  function setPartial(turn, text) {
    hideStatus();
    if (!partial || partialTurn !== turn) {
      clearPartial();
      partialTurn = turn;
      partial = article("user", "msg-partial");
    }
    partial.text.textContent = text;
    scroll();
  }

  function clearPartial(turn = 0) {
    if (!partial) return;
    if (turn && partialTurn !== turn) return;
    partial.element.remove();
    partial = null;
    partialTurn = 0;
  }

  function setMetrics(turn, metrics) {
    pendingMetrics.set(turn, metrics);
    if (assistant && assistantTurn === turn) applyMetrics(turn);
  }

  function applyMetrics(turn) {
    const metrics = pendingMetrics.get(turn);
    if (!metrics || !assistant || assistantTurn !== turn) return;
    if (assistant.element.querySelector(".msg-metrics")) return;
    const total = formatNumber((metrics.total_ms || 0) / 1000, {
      maximumFractionDigits: 1,
      minimumFractionDigits: 1,
    });
    const voice = Number(metrics.tts_first_audio_ms);
    const text = Number.isFinite(voice)
      ? t("chat.metricsVoice", {
          total,
          voice: formatNumber(voice / 1000, {
            maximumFractionDigits: 1,
            minimumFractionDigits: 1,
          }),
        })
      : t("chat.metrics", { total });
    const line = document.createElement("span");
    line.className = "msg-metrics";
    line.textContent = text;
    assistant.element.append(line);
  }

  function reset() {
    clearPartial();
    assistant = null;
    assistantTurn = 0;
    hideStatus();
    pendingMetrics.clear();
    errorCount = 0;
  }

  return {
    addUser,
    addError,
    showStatus,
    hideStatus,
    appendAssistant,
    finishAssistant,
    setPartial,
    clearPartial,
    setMetrics,
    reset,
  };
}
