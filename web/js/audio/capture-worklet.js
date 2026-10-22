class CaptureProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super();
    const settings = (options && options.processorOptions) || {};
    this.targetRate = settings.targetRate || 16000;
    this.frameSamples = settings.frameSamples || 320;
    this.pending = new Float32Array(0);
    this.position = 0;
    this.output = new Int16Array(this.frameSamples);
    this.outputIndex = 0;
  }

  flush() {
    const frame = this.output.slice(0);
    let sum = 0;
    for (let index = 0; index < frame.length; index += 1) {
      const value = frame[index] / 32768;
      sum += value * value;
    }
    const level = Math.sqrt(sum / frame.length);
    this.port.postMessage({ frame: frame.buffer, level }, [frame.buffer]);
    this.output = new Int16Array(this.frameSamples);
    this.outputIndex = 0;
  }

  process(inputs) {
    const input = inputs[0];
    if (!input || !input.length || !input[0]) return true;
    const length = input[0].length;
    let mono = input[0];
    if (input.length > 1) {
      mono = new Float32Array(length);
      for (let channel = 0; channel < input.length; channel += 1) {
        const data = input[channel];
        for (let index = 0; index < length; index += 1) {
          mono[index] += data[index] / input.length;
        }
      }
    }

    const merged = new Float32Array(this.pending.length + length);
    merged.set(this.pending);
    merged.set(mono, this.pending.length);
    this.pending = merged;

    const step = sampleRate / this.targetRate;
    let position = this.position;
    while (position + 1 < this.pending.length) {
      const index = Math.floor(position);
      const fraction = position - index;
      const sample =
        this.pending[index] * (1 - fraction) + this.pending[index + 1] * fraction;
      const value = Math.max(-1, Math.min(1, sample));
      this.output[this.outputIndex] = Math.round(value * 32767);
      this.outputIndex += 1;
      if (this.outputIndex >= this.frameSamples) this.flush();
      position += step;
    }

    const consumed = Math.floor(position);
    if (consumed > 0) {
      this.pending = this.pending.slice(consumed);
      position -= consumed;
    }
    this.position = position;
    return true;
  }
}

registerProcessor("orbis-capture", CaptureProcessor);
