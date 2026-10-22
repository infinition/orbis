const LEAD_SECONDS = 0.08;
const GAP_SECONDS = 0.02;

export function createPlayer() {
  let ctx = null;
  let gain = null;
  let analyser = null;
  let muted = false;
  let nextTime = 0;
  let sources = new Set();
  let wasActive = false;
  let drained = null;

  async function ensure() {
    if (!ctx) {
      const AudioContext = window.AudioContext || window.webkitAudioContext;
      if (!AudioContext) throw new Error("audio_unavailable");
      ctx = new AudioContext();
      gain = ctx.createGain();
      analyser = ctx.createAnalyser();
      analyser.fftSize = 1024;
      gain.gain.value = muted ? 0 : 1;
      gain.connect(analyser);
      analyser.connect(ctx.destination);
    }
    if (ctx.state === "suspended") await ctx.resume();
    return ctx;
  }

  function active() {
    return sources.size > 0;
  }

  function push(buffer) {
    if (!ctx || !buffer || buffer.byteLength < 4) return;
    const samples = new Int16Array(buffer);
    const audio = ctx.createBuffer(1, samples.length, 24000);
    const channel = audio.getChannelData(0);
    for (let index = 0; index < samples.length; index += 1) {
      channel[index] = samples[index] / 32768;
    }
    const source = ctx.createBufferSource();
    source.buffer = audio;
    source.connect(gain);
    const now = ctx.currentTime;
    if (nextTime < now + GAP_SECONDS) nextTime = now + LEAD_SECONDS;
    source.start(nextTime);
    nextTime += audio.duration;
    sources.add(source);
    wasActive = true;
    source.addEventListener("ended", () => {
      sources.delete(source);
      if (!sources.size && wasActive) {
        wasActive = false;
        if (drained) drained();
      }
    });
  }

  function clear() {
    for (const source of sources) {
      try {
        source.stop();
      } catch {
        /* source deja terminee */
      }
    }
    sources.clear();
    wasActive = false;
    nextTime = 0;
  }

  function level() {
    if (!analyser || !active()) return 0;
    const data = new Uint8Array(analyser.fftSize);
    analyser.getByteTimeDomainData(data);
    let sum = 0;
    for (const value of data) {
      const sample = (value - 128) / 128;
      sum += sample * sample;
    }
    return Math.min(1, Math.sqrt(sum / data.length) * 3.2);
  }

  function setMuted(value) {
    muted = Boolean(value);
    if (gain) gain.gain.value = muted ? 0 : 1;
  }

  function onDrained(callback) {
    drained = callback;
  }

  return { ensure, push, clear, level, active, setMuted, onDrained };
}
