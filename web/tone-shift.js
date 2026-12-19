// Pitch placement of the sound of a station: the "own tone" of the Learn area (M49, T49.10). The same arithmetic as
// `cw_stretch::shift::ToneShifter` of the program (crates/cw-stretch/src/shift.rs, which describes the method); the page runs it here
// because the audio worklet cannot load wasm. `tools/web/test-tone-shift.mjs` compares this code with the wasm build of the Rust one.
//
// A station at `station` Hz is played at `target` Hz: the sound is mixed down by the station's tone with a complex oscillator, a narrow
// low-pass filter (+-150 Hz, 191 taps) keeps the station, and the result is mixed up with the target tone; the real part is the sound.
// One sample at a time with state only, so the blocks do not matter; it allocates when it is made and never again.
// Switching the shift on or off (the chosen tone taken away, the station gone, or both back) is a linear cross-fade of FADE_SAMPLES samples (10 ms) between
// the plain input and the shifted sound (T49.21); while it fades out `busy()` is true and the sound has to go on through `process`.

export const RATE = 8000;
export const TAPS = 191;
export const CUTOFF_HZ = 150;
export const FADE_SAMPLES = 80;
export const SLEW_HZ_PER_S = 4000;
export const MIN_STATION_HZ = 200;
export const MAX_STATION_HZ = 3700;
export const MIN_TARGET_HZ = 200;
export const MAX_TARGET_HZ = 1500;
const TWO_PI = 2 * Math.PI;

/** The coefficients of the low-pass filter (Hamming window, gain 1 at 0 Hz). */
export function filterTaps() {
  const m = (TAPS - 1) / 2;
  const wc = (2 * CUTOFF_HZ) / RATE;
  const h = new Float64Array(TAPS);
  let sum = 0;
  for (let k = 0; k < TAPS; k++) {
    const x = k - m;
    const sinc = x === 0 ? 1 : Math.sin(Math.PI * wc * x) / (Math.PI * wc * x);
    const w = 0.54 - 0.46 * Math.cos((TWO_PI * k) / (TAPS - 1));
    h[k] = wc * sinc * w;
    sum += h[k];
  }
  for (let k = 0; k < TAPS; k++) h[k] /= sum;
  return h;
}

/** An oscillator whose frequency moves to its target at a limited speed, with a continuous phase. */
class Osc {
  constructor(freq) {
    this.freq = freq;
    this.target = freq;
    this.phase = 0;
    this.c = 1;
    this.s = 0;
  }

  next() {
    const maxStep = SLEW_HZ_PER_S / RATE;
    this.freq += Math.min(maxStep, Math.max(-maxStep, this.target - this.freq));
    this.phase += (TWO_PI * this.freq) / RATE;
    if (this.phase >= TWO_PI) this.phase -= TWO_PI;
    this.c = Math.cos(this.phase);
    this.s = Math.sin(this.phase);
  }
}

/** Plays a station at a tone of its own choice. */
export class ToneShifter {
  constructor() {
    this.h = filterTaps();
    this.histI = new Float64Array(2 * TAPS);
    this.histQ = new Float64Array(2 * TAPS);
    this.pos = 0;
    this.src = new Osc(MIN_STATION_HZ);
    this.dst = new Osc(MIN_TARGET_HZ);
    this.station = null;
    this.target = null;
    this.fade = 0;
    this.dirty = false;
  }

  /** The delay of the filter, samples. */
  get delaySamples() {
    return (TAPS - 1) / 2;
  }

  /** The tone of the station, Hz (null, NaN or a tone outside the range: the sound is played as it is). */
  setStation(hz) {
    const f = Number.isFinite(hz) && hz >= MIN_STATION_HZ && hz <= MAX_STATION_HZ ? hz : null;
    if (this.station === null && this.fade === 0 && f !== null) this.src.freq = f;
    if (f !== null) this.src.target = f;
    this.station = f;
  }

  /** The tone to play, Hz (null or NaN: the sound is played as it is; a tone is put into its range). */
  setTarget(hz) {
    const f = Number.isFinite(hz) ? Math.min(MAX_TARGET_HZ, Math.max(MIN_TARGET_HZ, hz)) : null;
    if (this.target === null && this.fade === 0 && f !== null) this.dst.freq = f;
    if (f !== null) this.dst.target = f;
    this.target = f;
  }

  /** Whether the sound is shifted now (a station and a tone are known). */
  active() {
    return this.station !== null && this.target !== null;
  }

  /** Whether the sound is still changed: active, or fading out after it was (the sound has to go on through `process` until this is false). */
  busy() {
    return this.active() || this.fade > 0;
  }

  /** Forgets the history of the filter (the place of the sound jumped). */
  reset() {
    this.histI.fill(0);
    this.histQ.fill(0);
    this.pos = 0;
  }

  /** Shifts the first `n` samples of `x` in place; does nothing while it is not busy; fades in or out in FADE_SAMPLES samples. */
  process(x, n = x.length) {
    const on = this.active();
    const { h, histI, histQ, src, dst } = this;
    for (let k = 0; k < n; k++) {
      if (on) {
        if (this.fade < FADE_SAMPLES) this.fade++;
      } else if (this.fade > 0) {
        this.fade--;
      } else {
        if (this.dirty) {
          this.reset();
          this.dirty = false;
        }
        continue;
      }
      this.dirty = true;
      src.next();
      const xin = x[k];
      this.pos = this.pos === 0 ? TAPS - 1 : this.pos - 1;
      const i = xin * src.c;
      const q = -xin * src.s;
      histI[this.pos] = i;
      histI[this.pos + TAPS] = i;
      histQ[this.pos] = q;
      histQ[this.pos + TAPS] = q;
      let bi = 0;
      let bq = 0;
      const p = this.pos;
      for (let j = 0; j < TAPS; j++) {
        bi += h[j] * histI[p + j];
        bq += h[j] * histQ[p + j];
      }
      dst.next();
      const shifted = 2 * (bi * dst.c - bq * dst.s);
      const w = this.fade / FADE_SAMPLES;
      x[k] = w * shifted + (1 - w) * xin;
    }
  }
}
