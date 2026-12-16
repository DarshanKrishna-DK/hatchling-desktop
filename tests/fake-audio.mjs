// A stand in for the Web Audio API, just enough for the music code to run in Node. It makes no
// sound: it records when each oscillator and noise burst is told to start, which is what the
// tests about timing need.
class Param {
  constructor(value = 0) {
    this.value = value;
    this.automationRate = "a-rate";
  }
  setValueAtTime() {
    return this;
  }
  linearRampToValueAtTime() {
    return this;
  }
  exponentialRampToValueAtTime() {
    return this;
  }
  setTargetAtTime() {
    return this;
  }
  cancelScheduledValues() {
    return this;
  }
}

class Node {
  constructor(ctx, kind) {
    this.ctx = ctx;
    this.kind = kind;
    for (const p of ["gain", "frequency", "detune", "Q", "delayTime", "pan", "threshold", "knee", "ratio", "attack", "release", "playbackRate"]) this[p] = new Param();
    this.onended = null;
  }
  connect(to) {
    return to;
  }
  disconnect() {}
  setPeriodicWave() {}
  start(when, offset, length) {
    this.ctx.starts.push({ kind: this.kind, when, length });
  }
  stop() {}
}

export class FakeContext {
  constructor(sampleRate = 32000) {
    this.sampleRate = sampleRate;
    this.currentTime = 0;
    this.state = "running";
    this.destination = new Node(this, "destination");
    /** Every start() call: { kind, when, length }. `when` is undefined for things started "now". */
    this.starts = [];
  }
  createGain() {
    return new Node(this, "gain");
  }
  createOscillator() {
    return new Node(this, "osc");
  }
  createBufferSource() {
    return new Node(this, "noise");
  }
  createBiquadFilter() {
    return new Node(this, "filter");
  }
  createDelay() {
    return new Node(this, "delay");
  }
  createWaveShaper() {
    return new Node(this, "shaper");
  }
  createDynamicsCompressor() {
    return new Node(this, "compressor");
  }
  createStereoPanner() {
    return new Node(this, "panner");
  }
  createChannelMerger() {
    return new Node(this, "merger");
  }
  createPeriodicWave() {
    return {};
  }
  createBuffer(channels, length, sampleRate) {
    const data = Array.from({ length: channels }, () => new Float32Array(length));
    return { numberOfChannels: channels, length, sampleRate, duration: length / sampleRate, getChannelData: (i) => data[i] };
  }
  /** The times notes were scheduled for, sorted, without the things started "now". */
  noteTimes(after = -Infinity) {
    return this.starts
      .filter((s) => typeof s.when === "number" && s.when > after)
      .map((s) => s.when)
      .sort((a, b) => a - b);
  }
}
