const TAU = Math.PI * 2;
const REDUCED = window.matchMedia("(prefers-reduced-motion: reduce)");

function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

function ease(current, target, speed, dt) {
  return current + (target - current) * (1 - Math.exp(-speed * dt));
}

export function createOrb(canvas) {
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("Canvas 2D indisponible");

  let width = 0;
  let height = 0;
  let dpr = 1;
  let state = "idle";
  let level = 0;
  let amplitude = 0;
  let time = 0;
  let raf = 0;
  let last = performance.now();
  let nextBlink = 3;
  let blinkStart = -10;
  let running = false;

  const pointer = { x: 0, y: 0, tx: 0, ty: 0 };

  const particles = Array.from({ length: 14 }, (_, index) => ({
    angle: (index / 14) * TAU,
    speed: 0.12 + (index % 4) * 0.035,
    radius: 1.12 + (index % 3) * 0.11,
    size: 1.2 + (index % 3) * 0.6,
  }));

  function resize() {
    const rect = canvas.getBoundingClientRect();
    dpr = Math.min(window.devicePixelRatio || 1, 2);
    width = Math.max(1, rect.width);
    height = Math.max(1, rect.height);
    canvas.width = Math.round(width * dpr);
    canvas.height = Math.round(height * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    if (!running) draw();
  }

  function drawGlow(cx, cy, r) {
    const intensity = 0.1 + amplitude * 0.16 + (state === "listening" ? 0.04 : 0);
    const glow = ctx.createRadialGradient(cx, cy, r * 0.2, cx, cy, r * 1.9);
    glow.addColorStop(0, `rgba(255, 179, 71, ${intensity.toFixed(3)})`);
    glow.addColorStop(0.45, `rgba(242, 112, 93, ${(intensity * 0.4).toFixed(3)})`);
    glow.addColorStop(1, "rgba(242, 112, 93, 0)");
    ctx.save();
    ctx.globalCompositeOperation = "lighter";
    ctx.fillStyle = glow;
    ctx.beginPath();
    ctx.arc(cx, cy, r * 1.9, 0, TAU);
    ctx.fill();
    ctx.restore();
  }

  function drawListeningRings(cx, cy, r) {
    if (state !== "listening" && state !== "thinking") return;
    const base = state === "listening" ? 0.34 : 0.18;
    ctx.save();
    ctx.lineCap = "round";
    for (let index = 0; index < 2; index += 1) {
      const radius = r * (1.17 + index * 0.1) + amplitude * r * 0.06;
      const rotation = time * (index === 0 ? 0.35 : -0.24);
      const arc = Math.PI * (0.34 + index * 0.12) + amplitude * 0.5;
      ctx.strokeStyle = `rgba(255, 190, 120, ${(base - index * 0.1).toFixed(3)})`;
      ctx.lineWidth = 1.2;
      ctx.beginPath();
      ctx.arc(cx, cy, radius, rotation, rotation + arc);
      ctx.stroke();
      ctx.beginPath();
      ctx.arc(cx, cy, radius, rotation + Math.PI, rotation + Math.PI + arc * 0.7);
      ctx.stroke();
    }
    ctx.restore();
  }

  function drawParticles(cx, cy, r) {
    if (state !== "thinking") return;
    ctx.save();
    for (const particle of particles) {
      const angle = particle.angle + time * particle.speed;
      const radius = r * particle.radius;
      const x = cx + Math.cos(angle) * radius;
      const y = cy + Math.sin(angle) * radius * 0.94;
      const twinkle = 0.25 + 0.55 * (0.5 + 0.5 * Math.sin(time * 2.4 + particle.angle * 3));
      ctx.fillStyle = `rgba(255, 208, 150, ${twinkle.toFixed(3)})`;
      ctx.beginPath();
      ctx.arc(x, y, particle.size, 0, TAU);
      ctx.fill();
    }
    ctx.restore();
  }

  function drawEyes(cx, cy, r) {
    let open = 1;
    const blinkElapsed = time - blinkStart;
    if (blinkElapsed >= 0 && blinkElapsed < 0.18) {
      open = Math.max(0.07, Math.abs(Math.cos((blinkElapsed / 0.18) * Math.PI)));
    }

    const thinking = state === "thinking";
    const eyeY = cy - r * 0.09 - (thinking ? r * 0.025 : 0);
    const eyeX = r * 0.235;
    const eyeR = r * 0.066;
    const look = pointer.x * r * 0.022;

    for (const side of [-1, 1]) {
      const x = cx + side * eyeX + look;
      ctx.save();
      ctx.translate(x, eyeY);
      ctx.scale(1, open);
      ctx.fillStyle = "rgba(52, 20, 15, 0.92)";
      ctx.beginPath();
      ctx.ellipse(0, 0, eyeR, eyeR * (thinking ? 0.82 : 1), 0, 0, TAU);
      ctx.fill();
      ctx.fillStyle = "rgba(255, 240, 220, 0.72)";
      ctx.beginPath();
      ctx.arc(eyeR * 0.28, -eyeR * 0.32, eyeR * 0.26, 0, TAU);
      ctx.fill();
      ctx.restore();
    }
  }

  function drawMouth(cx, cy, r) {
    const mouthY = cy + r * 0.24;
    ctx.save();
    ctx.lineCap = "round";
    ctx.strokeStyle = "rgba(58, 22, 16, 0.75)";
    ctx.fillStyle = "rgba(58, 22, 16, 0.82)";

    if (state === "speaking" || (state === "listening" && amplitude > 0.08)) {
      const open = clamp(0.008 + amplitude * 0.075, 0.008, 0.085);
      const halfWidth = r * (0.115 + amplitude * 0.035);
      ctx.beginPath();
      ctx.ellipse(cx, mouthY, halfWidth, r * open, 0, 0, TAU);
      ctx.fill();
      ctx.strokeStyle = "rgba(255, 226, 196, 0.22)";
      ctx.lineWidth = r * 0.012;
      ctx.beginPath();
      ctx.ellipse(cx, mouthY - r * open * 0.18, halfWidth * 0.72, r * open * 0.5, 0, 0, TAU);
      ctx.stroke();
    } else if (state === "thinking") {
      ctx.lineWidth = r * 0.028;
      ctx.beginPath();
      ctx.moveTo(cx - r * 0.07, mouthY);
      ctx.quadraticCurveTo(cx, mouthY + r * 0.008, cx + r * 0.06, mouthY - r * 0.004);
      ctx.stroke();
    } else {
      ctx.lineWidth = r * 0.03;
      ctx.beginPath();
      ctx.moveTo(cx - r * 0.12, mouthY - r * 0.012);
      ctx.quadraticCurveTo(cx, mouthY + r * 0.075, cx + r * 0.12, mouthY - r * 0.012);
      ctx.stroke();
    }
    ctx.restore();
  }

  function drawSparkle(cx, cy, r) {
    const x = cx - r * 0.36 + pointer.x * r * 0.03;
    const y = cy - r * 0.42 + pointer.y * r * 0.03;
    const radius = r * 0.11;
    const shine = ctx.createRadialGradient(x, y, 0, x, y, radius);
    shine.addColorStop(0, "rgba(255, 250, 240, 0.55)");
    shine.addColorStop(0.55, "rgba(255, 235, 205, 0.16)");
    shine.addColorStop(1, "rgba(255, 235, 205, 0)");
    ctx.fillStyle = shine;
    ctx.beginPath();
    ctx.arc(x, y, radius, 0, TAU);
    ctx.fill();
  }

  function draw() {
    if (!width || !height) return;
    ctx.clearRect(0, 0, width, height);

    const cx = width / 2 + pointer.x * width * 0.012;
    const cy = height / 2 + pointer.y * height * 0.012;
    const base = Math.min(width, height) * 0.29;
    const breathing = REDUCED ? 0 : Math.sin(time * 1.15) * 0.012;
    const r = base * (1 + breathing + amplitude * 0.05);

    drawGlow(cx, cy, r);
    drawListeningRings(cx, cy, r);
    drawParticles(cx, cy, r);

    const sphere = ctx.createRadialGradient(
      cx - r * 0.32 + pointer.x * r * 0.05,
      cy - r * 0.38 + pointer.y * r * 0.05,
      r * 0.08,
      cx,
      cy,
      r * 1.12,
    );
    sphere.addColorStop(0, "#fff1d6");
    sphere.addColorStop(0.2, "#ffc878");
    sphere.addColorStop(0.48, "#f79c55");
    sphere.addColorStop(0.76, "#e07050");
    sphere.addColorStop(1, "#a2463b");

    ctx.save();
    ctx.shadowColor = "rgba(255, 150, 90, 0.28)";
    ctx.shadowBlur = r * 0.5;
    ctx.fillStyle = sphere;
    ctx.beginPath();
    ctx.arc(cx, cy, r, 0, TAU);
    ctx.fill();
    ctx.restore();

    const rim = ctx.createLinearGradient(cx - r, cy - r, cx + r, cy + r);
    rim.addColorStop(0, "rgba(255, 245, 225, 0.42)");
    rim.addColorStop(0.45, "rgba(255, 220, 180, 0.05)");
    rim.addColorStop(1, "rgba(120, 40, 30, 0.28)");
    ctx.strokeStyle = rim;
    ctx.lineWidth = Math.max(1, r * 0.012);
    ctx.beginPath();
    ctx.arc(cx, cy, r * 0.995, 0, TAU);
    ctx.stroke();

    drawSparkle(cx, cy, r);
    drawEyes(cx, cy, r);
    drawMouth(cx, cy, r);
  }

  function frame(now) {
    const dt = Math.min(0.05, (now - last) / 1000);
    last = now;
    time += dt;

    amplitude = ease(amplitude, level, 9, dt);
    pointer.x = ease(pointer.x, pointer.tx, 4, dt);
    pointer.y = ease(pointer.y, pointer.ty, 4, dt);

    if (time > nextBlink) {
      blinkStart = time;
      nextBlink = time + 3.6 + Math.random() * 3.4;
    }

    draw();
    raf = requestAnimationFrame(frame);
  }

  function start() {
    if (running || REDUCED.matches) return;
    running = true;
    last = performance.now();
    raf = requestAnimationFrame(frame);
  }

  function stop() {
    running = false;
    cancelAnimationFrame(raf);
    raf = 0;
  }

  function onVisibility() {
    if (document.hidden) stop();
    else start();
  }

  function onPointerMove(event) {
    pointer.tx = clamp((event.clientX / window.innerWidth) * 2 - 1, -1, 1);
    pointer.ty = clamp((event.clientY / window.innerHeight) * 2 - 1, -1, 1);
  }

  function onPointerLeave() {
    pointer.tx = 0;
    pointer.ty = 0;
  }

  function onReducedChange() {
    stop();
    if (REDUCED.matches) draw();
    else start();
  }

  const observer = new ResizeObserver(resize);
  observer.observe(canvas);
  document.addEventListener("visibilitychange", onVisibility);
  window.addEventListener("pointermove", onPointerMove, { passive: true });
  window.addEventListener("pointerleave", onPointerLeave, { passive: true });
  REDUCED.addEventListener("change", onReducedChange);

  resize();
  start();

  return {
    setState(next) {
      if (!["idle", "listening", "thinking", "speaking"].includes(next)) return;
      state = next;
      if (next !== "speaking") level = 0;
      if (REDUCED.matches) draw();
    },
    setLevel(value) {
      level = clamp(Number(value) || 0, 0, 1);
    },
    getState() {
      return state;
    },
    destroy() {
      stop();
      observer.disconnect();
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerleave", onPointerLeave);
      REDUCED.removeEventListener("change", onReducedChange);
    },
  };
}
