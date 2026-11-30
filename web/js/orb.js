const REDUCED = window.matchMedia("(prefers-reduced-motion: reduce)");
const SLEEP_DELAY_MS = 60000;
const STATES = ["idle", "listening", "thinking", "speaking", "offline"];
const REACTIONS = ["happy", "love", "surprised"];

const MARKUP = `
  <div class="orbis-rings" aria-hidden="true">
    <i class="orbis-ring"></i>
    <i class="orbis-ring"></i>
    <i class="orbis-ring"></i>
  </div>
  <div class="orbis-fx" aria-hidden="true">
    <svg class="orbis-fx-item orbis-fx-heart slot-1" viewBox="0 0 24 24">
      <path d="M12 21.35l-1.45-1.32C5.4 15.36 2 12.28 2 8.5 2 5.42 4.42 3 7.5 3c1.74 0 3.41.81 4.5 2.09C13.09 3.81 14.76 3 16.5 3 19.58 3 22 5.42 22 8.5c0 3.78-3.4 6.86-8.55 11.54L12 21.35z"/>
    </svg>
    <svg class="orbis-fx-item orbis-fx-heart slot-2" viewBox="0 0 24 24">
      <path d="M12 21.35l-1.45-1.32C5.4 15.36 2 12.28 2 8.5 2 5.42 4.42 3 7.5 3c1.74 0 3.41.81 4.5 2.09C13.09 3.81 14.76 3 16.5 3 19.58 3 22 5.42 22 8.5c0 3.78-3.4 6.86-8.55 11.54L12 21.35z"/>
    </svg>
    <svg class="orbis-fx-item orbis-fx-heart slot-3" viewBox="0 0 24 24">
      <path d="M12 21.35l-1.45-1.32C5.4 15.36 2 12.28 2 8.5 2 5.42 4.42 3 7.5 3c1.74 0 3.41.81 4.5 2.09C13.09 3.81 14.76 3 16.5 3 19.58 3 22 5.42 22 8.5c0 3.78-3.4 6.86-8.55 11.54L12 21.35z"/>
    </svg>
    <svg class="orbis-fx-item orbis-fx-spark slot-1" viewBox="0 0 24 24">
      <path d="M12 2l2.4 7.6L22 12l-7.6 2.4L12 22l-2.4-7.6L2 12l7.6-2.4L12 2z"/>
    </svg>
    <svg class="orbis-fx-item orbis-fx-spark slot-2" viewBox="0 0 24 24">
      <path d="M12 2l2.4 7.6L22 12l-7.6 2.4L12 22l-2.4-7.6L2 12l7.6-2.4L12 2z"/>
    </svg>
    <svg class="orbis-fx-item orbis-fx-spark slot-3" viewBox="0 0 24 24">
      <path d="M12 2l2.4 7.6L22 12l-7.6 2.4L12 22l-2.4-7.6L2 12l7.6-2.4L12 2z"/>
    </svg>
    <span class="orbis-fx-item orbis-fx-z slot-1">Z</span>
    <span class="orbis-fx-item orbis-fx-z slot-2">Z</span>
    <span class="orbis-fx-item orbis-fx-z slot-3">Z</span>
  </div>
  <svg class="orbis-svg" viewBox="0 0 240 230" data-state="idle" aria-hidden="true" focusable="false">
    <defs>
      <radialGradient id="orbis-body-gradient" cx="35%" cy="30%" r="80%">
        <stop offset="0" stop-color="#ffb785"/>
        <stop offset=".55" stop-color="#ff7a2f"/>
        <stop offset="1" stop-color="#a8470f"/>
      </radialGradient>
    </defs>
    <ellipse class="orbis-shadow" cx="120" cy="206" rx="70" ry="9"/>
    <g class="orbis-bob">
      <circle class="orbis-aura" cx="120" cy="104" r="96"/>
      <circle class="orbis-orbit-path" cx="120" cy="104" r="100"/>
      <g class="orbis-arm orbis-arm-left"><circle class="orbis-limb" cx="30" cy="114" r="15"/></g>
      <g class="orbis-arm orbis-arm-right"><circle class="orbis-limb" cx="210" cy="114" r="15"/></g>
      <circle class="orbis-body" cx="120" cy="104" r="84"/>
      <ellipse class="orbis-shine" cx="84" cy="56" rx="22" ry="11" transform="rotate(-35 84 56)"/>
      <ellipse class="orbis-cheek" cx="70" cy="100" rx="13" ry="8"/>
      <ellipse class="orbis-cheek" cx="170" cy="100" rx="13" ry="8"/>
      <g class="orbis-gaze">
        <g class="orbis-look">
          <g class="orbis-eyes">
            <g class="orbis-eye-open">
              <rect class="orbis-eye-fill" x="80" y="62" width="16" height="28" rx="8"/>
              <rect class="orbis-eye-fill" x="144" y="62" width="16" height="28" rx="8"/>
            </g>
            <g class="orbis-eye-happy">
              <polyline class="orbis-eye-line" points="80,62 100,76 80,90"/>
              <polyline class="orbis-eye-line" points="160,62 140,76 160,90"/>
            </g>
            <g class="orbis-eye-sleep">
              <path class="orbis-eye-line" d="M80 74 Q90 84 100 74"/>
              <path class="orbis-eye-line" d="M140 74 Q150 84 160 74"/>
            </g>
          </g>
        </g>
      </g>
      <path class="orbis-smile" d="M108 104 Q120 116 132 104"/>
      <path class="orbis-mouth-flat" d="M112 108 Q120 112 128 108"/>
      <ellipse class="orbis-mouth" cx="120" cy="108" rx="8" ry="3"/>
      <g class="orbis-satellite"><circle class="orbis-sat" cx="120" cy="4" r="7"/></g>
    </g>
  </svg>
`;

function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

function ease(current, target, speed, dt) {
  return current + (target - current) * (1 - Math.exp(-speed * dt));
}

export function createOrb(container, options = {}) {
  if (!container) throw new Error("Conteneur Orbis introuvable");

  container.innerHTML = MARKUP;

  const svg = container.querySelector(".orbis-svg");
  const gaze = container.querySelector(".orbis-gaze");
  const mouth = container.querySelector(".orbis-mouth");
  const frame = container.closest(".orb-frame");

  let baseState = "idle";
  let visualState = "idle";
  let level = 0;
  let sleeping = false;
  let reactionTimer = 0;
  let sleepTimer = 0;
  let gazeRaf = 0;
  let gazeHoldTimer = 0;
  let lastActivityAt = 0;
  let lastGazeAt = 0;
  const gazeCurrent = { x: 0, y: 0 };
  const gazeTarget = { x: 0, y: 0 };

  function resetMouth() {
    mouth.setAttribute("rx", "8");
    mouth.setAttribute("ry", "3");
  }

  function setVisualState(next) {
    visualState = next;
    svg.dataset.state = next;
    container.dataset.state = next;
    if (frame) frame.dataset.state = next;
    svg.classList.remove("is-voice");
    resetMouth();
  }

  function updateSleeping(next) {
    if (sleeping === next) return;
    sleeping = next;
    options.onSleepChange?.(next);
  }

  function clearReaction() {
    clearTimeout(reactionTimer);
    reactionTimer = 0;
  }

  function settle() {
    reactionTimer = 0;
    setVisualState(sleeping && baseState === "idle" ? "sleep" : baseState);
  }

  function react(name, duration = 1100) {
    if (!REACTIONS.includes(name)) return;
    clearReaction();
    setVisualState(name);
    reactionTimer = window.setTimeout(settle, duration);
  }

  function sleep() {
    if (baseState !== "idle") return;
    clearTimeout(sleepTimer);
    sleepTimer = 0;
    updateSleeping(true);
    setVisualState("sleep");
  }

  function sleepNow() {
    sleepTimer = 0;
    if (baseState !== "idle") return;
    if (reactionTimer) {
      sleepTimer = window.setTimeout(sleepNow, 4000);
      return;
    }
    sleep();
  }

  function noteActivity() {
    clearTimeout(sleepTimer);
    sleepTimer = 0;
    if (sleeping) {
      updateSleeping(false);
      if (visualState === "sleep") setVisualState(baseState);
    }
    if (baseState === "idle") {
      sleepTimer = window.setTimeout(sleepNow, SLEEP_DELAY_MS);
    }
  }

  function wake() {
    noteActivity();
    react("surprised", 900);
  }

  function setState(next) {
    if (!STATES.includes(next)) return;
    baseState = next;
    clearTimeout(sleepTimer);
    sleepTimer = 0;
    if (next === "idle") {
      sleepTimer = window.setTimeout(sleepNow, SLEEP_DELAY_MS);
    } else {
      updateSleeping(false);
    }
    if (reactionTimer) {
      if (next === "offline") {
        clearReaction();
        setVisualState("offline");
      }
      return;
    }
    setVisualState(sleeping && next === "idle" ? "sleep" : next);
  }

  function setLevel(value) {
    level = clamp(Number(value) || 0, 0, 1);
    if (visualState === "speaking") {
      const open = 2.4 + level * 9.5;
      mouth.setAttribute("rx", (7 + level * 3.2).toFixed(1));
      mouth.setAttribute("ry", open.toFixed(1));
      svg.classList.remove("is-voice");
      return;
    }
    if (visualState === "listening" && level > 0.045) {
      mouth.setAttribute("rx", (7 + level * 2.4).toFixed(1));
      mouth.setAttribute("ry", (2.4 + level * 7.5).toFixed(1));
      svg.classList.add("is-voice");
      return;
    }
    resetMouth();
    svg.classList.remove("is-voice");
  }

  function startGaze() {
    if (REDUCED.matches || gazeRaf) return;
    lastGazeAt = performance.now();
    gazeRaf = requestAnimationFrame(stepGaze);
  }

  function stepGaze(now) {
    const dt = Math.min(0.05, (now - lastGazeAt) / 1000);
    lastGazeAt = now;
    gazeCurrent.x = ease(gazeCurrent.x, gazeTarget.x, 9, dt);
    gazeCurrent.y = ease(gazeCurrent.y, gazeTarget.y, 9, dt);
    gaze.setAttribute(
      "transform",
      `translate(${gazeCurrent.x.toFixed(2)} ${gazeCurrent.y.toFixed(2)})`,
    );
    if (
      Math.abs(gazeCurrent.x - gazeTarget.x) > 0.05 ||
      Math.abs(gazeCurrent.y - gazeTarget.y) > 0.05
    ) {
      gazeRaf = requestAnimationFrame(stepGaze);
    } else {
      gazeRaf = 0;
    }
  }

  function onPointerMove(event) {
    if (visualState !== "idle" && visualState !== "listening") return;
    const rect = container.getBoundingClientRect();
    if (!rect.width) return;
    const centerX = rect.left + rect.width / 2;
    const centerY = rect.top + rect.height * 0.45;
    const dx = clamp((event.clientX - centerX) / (window.innerWidth * 0.55), -1, 1);
    const dy = clamp((event.clientY - centerY) / (window.innerHeight * 0.55), -1, 1);
    gazeTarget.x = dx * 6;
    gazeTarget.y = dy * 4;
    startGaze();
    clearTimeout(gazeHoldTimer);
    gazeHoldTimer = window.setTimeout(() => {
      gazeTarget.x = 0;
      gazeTarget.y = 0;
      startGaze();
    }, 2200);
  }

  function onPointerLeave() {
    gazeTarget.x = 0;
    gazeTarget.y = 0;
    startGaze();
  }

  function onGlobalActivity() {
    const now = performance.now();
    if (now - lastActivityAt < 2000) return;
    lastActivityAt = now;
    noteActivity();
  }

  function pet() {
    noteActivity();
    if (sleeping) {
      wake();
      return;
    }
    if (visualState !== "idle" && visualState !== "listening") return;
    react("love", 1300);
    options.onPet?.();
  }

  function onActivate(event) {
    if (event.type === "keydown") {
      if (event.key !== "Enter" && event.key !== " ") return;
      event.preventDefault();
    }
    pet();
  }

  function onReducedChange() {
    if (!REDUCED.matches) return;
    gazeTarget.x = 0;
    gazeTarget.y = 0;
    gazeCurrent.x = 0;
    gazeCurrent.y = 0;
    gaze.setAttribute("transform", "translate(0 0)");
    cancelAnimationFrame(gazeRaf);
    gazeRaf = 0;
  }

  function destroy() {
    clearTimeout(reactionTimer);
    clearTimeout(sleepTimer);
    clearTimeout(gazeHoldTimer);
    cancelAnimationFrame(gazeRaf);
    window.removeEventListener("pointermove", onPointerMove);
    window.removeEventListener("pointermove", onGlobalActivity);
    window.removeEventListener("pointerleave", onPointerLeave);
    window.removeEventListener("keydown", onGlobalActivity);
    container.removeEventListener("click", onActivate);
    container.removeEventListener("keydown", onActivate);
    REDUCED.removeEventListener("change", onReducedChange);
    container.innerHTML = "";
  }

  container.addEventListener("click", onActivate);
  container.addEventListener("keydown", onActivate);
  window.addEventListener("pointermove", onPointerMove, { passive: true });
  window.addEventListener("pointermove", onGlobalActivity, { passive: true });
  window.addEventListener("pointerleave", onPointerLeave, { passive: true });
  window.addEventListener("keydown", onGlobalActivity);
  REDUCED.addEventListener("change", onReducedChange);

  setVisualState("idle");
  noteActivity();

  return {
    setState,
    setLevel,
    react,
    wake,
    pet,
    sleep,
    isSleeping() {
      return sleeping;
    },
    getState() {
      return visualState;
    },
    destroy,
  };
}
