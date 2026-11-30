export function createRecorder() {
  let ctx = null;
  let stream = null;
  let source = null;
  let node = null;

  async function start({ onFrame }) {
    if (!navigator.mediaDevices?.getUserMedia) {
      throw new Error("mic_unavailable");
    }
    const AudioContext = window.AudioContext || window.webkitAudioContext;
    if (!AudioContext) throw new Error("mic_unavailable");

    stream = await navigator.mediaDevices.getUserMedia({
      audio: {
        channelCount: 1,
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
      },
    });

    ctx = new AudioContext();
    await ctx.audioWorklet.addModule("/static/js/audio/capture-worklet.js");
    source = ctx.createMediaStreamSource(stream);
    node = new AudioWorkletNode(ctx, "orbis-capture", {
      numberOfInputs: 1,
      numberOfOutputs: 1,
      outputChannelCount: [1],
      channelCount: 1,
      processorOptions: { targetRate: 16000, frameSamples: 320 },
    });
    node.port.onmessage = (event) => {
      const { frame, level } = event.data || {};
      if (frame) onFrame?.(frame, level || 0);
    };
    node.port.start();
    source.connect(node);
    node.connect(ctx.destination);
    if (ctx.state === "suspended") ctx.resume().catch(() => {});
  }

  async function resume() {
    if (ctx && ctx.state === "suspended") await ctx.resume();
  }

  async function stop() {
    if (node) {
      node.port.onmessage = null;
      node.disconnect();
      node = null;
    }
    if (source) {
      source.disconnect();
      source = null;
    }
    if (stream) {
      for (const track of stream.getTracks()) track.stop();
      stream = null;
    }
    if (ctx) {
      const closing = ctx;
      ctx = null;
      try {
        await closing.close();
      } catch {
        /* contexte deja ferme */
      }
    }
  }

  function active() {
    return Boolean(stream);
  }

  return { start, stop, resume, active };
}
