// The "tape recorder" of the Learn area (M49, T49.4): the last five minutes of the input as 8 kHz audio in a ring buffer, and the
// transport that decides what the learner hears: the live sound, a replay of the past, or a pause with the way back to live. It is
// the same logic as `cw_audio::monitor` of the program (the two are kept alike on purpose: the same names and the same rules).
//
// The core is plain code with no Web Audio in it: the worklet (`monitor-processor.js`) calls `write` with the input and `render` for
// the output, and the tests call the same two. `write` allocates nothing, nor does `render` but for the request of a slow replay to the
// stretcher (`pumpStretch`, one piece of at most STRETCH_CHUNK samples at a time). The live sound and a replay never play together:
// there is one stream to the output, the one at `pos`, and while a replay or a pause is in force the live sound is not played.
//
// The own tone (T49.10): with a station and a tone known (`{cmd: 'tone', station, target}`) the sound is played at the chosen tone, whichever tone the
// station sends (`ToneShifter`, `tone-shift.js`, the same arithmetic as `cw_stretch::ToneShifter` of the program). The shift is made on the source
// samples at 8 kHz before the interpolation to the rate of the output, and before the time stretch: the stretcher is sent shifted pieces.

import { ToneShifter } from './tone-shift.js';
import { cutClip } from './magnify.js';

/** The rate of the buffer, Hz (the rate of the decoder). */
export const RATE = 8000;
/** Seconds the buffer holds (2.4 million samples; 9.6 MB of Float32). */
export const BUFFER_S = 300;
/** Seconds the live sound is behind the input (the room the interpolation needs, and a little against jitter). */
export const LIVE_MARGIN_S = 0.02;
/** How much earlier than the first letter of a word "from the last word" starts, seconds. */
export const WORD_LEAD_S = 0.4;
/** The speeds of a replay the page offers (T49.5): 100, 75, 50 and 35 % of the speed of the sound. */
export const SPEEDS = [1, 0.75, 0.5, 0.35];
/** Seconds of stretched sound the replay keeps made ahead of the play position, and the longest piece of the source sent at a time. */
export const STRETCH_AHEAD_S = 0.7;
export const STRETCH_CHUNK = 1600;
/** How far (samples) the play position may run ahead of the shifted sound before it counts as a jump: the filter of the own tone starts again. */
export const TONE_JUMP = 4096;
/** The shortest fragment a loop may have, seconds (T49.11). */
export const MIN_LOOP_S = 0.5;
/** The length of the fade at each end of the fragment of a loop, samples (10 ms). */
export const LOOP_FADE = 80;
/** The modes of the transport. */
export const LIVE = 'live';
export const REPLAY = 'replay';
export const PAUSED = 'paused';

/** A ring buffer of the newest samples; the samples are numbered from the first one written and the number never wraps. */
export class ReplayBuffer {
  constructor(capacity = BUFFER_S * RATE) {
    this.data = new Float32Array(Math.max(1, capacity));
    this.head = 0; // the number of samples written: the number of the next one
  }

  /** The number of the oldest sample still in the buffer. */
  get oldest() {
    return Math.max(0, this.head - this.data.length);
  }

  push(s) {
    this.data[this.head % this.data.length] = s;
    this.head += 1;
  }

  /** The sample with the number `i` (0 when it is not in the buffer). */
  at(i) {
    return i < this.oldest || i >= this.head ? 0 : this.data[i % this.data.length];
  }

  /** Copies the samples from `start` into `out`; returns how many (none when `start` is not in the buffer). */
  read(start, out) {
    if (start < this.oldest || start >= this.head) return 0;
    const n = Math.min(out.length, this.head - start);
    for (let k = 0; k < n; k++) out[k] = this.data[(start + k) % this.data.length];
    return n;
  }
}

/** The core: the buffer, the decimator and the transport, with the volume and the live switch. */
export class MonitorCore {
  /** `rate` is the rate of the input, Hz; `seconds` the length of the buffer. */
  constructor(rate, { seconds = BUFFER_S, volume = 0.5, on = false, marginS = LIVE_MARGIN_S } = {}) {
    this.rate = rate;
    this.buf = new ReplayBuffer(Math.round(seconds * RATE));
    this.ratio = rate / RATE; // input samples per buffer sample
    this.sum = 0;
    this.filled = 0;
    this.margin = Math.max(4, Math.round(marginS * RATE));
    this.mode = LIVE;
    this.pos = 0; // the place that plays, in samples of the buffer (fractional)
    this.step = RATE / rate; // buffer samples per output sample
    this.speed = 1; // the speed of a replay (T49.5): 1, or one of SPEEDS; the live sound is always at 1
    // the time stretch of a slow replay (T49.5): `cw_stretch::Stretcher`, run by the decoder worker (the same wasm code as the program).
    // The core sends it pieces of the buffer (`stretch.request`) and gets the stretched sound back (`onStretched`); without a client
    // (`stretch` null) every replay is at full speed.
    this.stretch = null;
    this.sbuf = new ReplayBuffer(Math.round(40 * RATE)); // the stretched sound made so far (the newest 40 s: a gap made longer by Farnsworth comes in one piece)
    // Farnsworth (T49.20): the factor by which the gaps of a replay are made longer (1: off). A replay with it goes through the stretch client
    // (`cw_stretch::Farnsworth` in the worker, before the stretcher), also at full speed; the live sound never does.
    this.farns = 1;
    this.spos = 0; // the place that plays in `sbuf`, in samples (fractional)
    this.sact = false; // a stretched replay is in progress
    this.sgen = 0; // numbers the stretchers: an answer from an old one is dropped
    this.sreq = false; // a request is out
    this.sread = 0; // the number of the next source sample to send
    this.marks = []; // [{o0, s0, r}]: output sample o0 of `sbuf` is at source sample s0, then r source samples per output sample (r 0: it stands still)
    // the own tone (T49.10): one shifter for the sound played from the buffer (live and a replay at full speed), one for what is sent to the stretcher
    this.shift = new ToneShifter();
    this.sshift = new ToneShifter();
    this.tbuf = new ReplayBuffer(16384); // the shifted sound just ahead of and behind the play position, numbered as the source
    this.tnext = -1; // the number of the next source sample to shift (-1: begin again at the play position)
    this.tscratch = new Float32Array(256);
    // a loop (T49.11): the fragment `{start, end}` (samples of the buffer) that is played again and again, or null. The stretcher is sent the
    // fragment end to end as one unbroken stream (`sread` counts on past the end), so it never starts again at the join; `inLoop` maps
    // such a number to the place in the fragment.
    this.loop = null;
    this.volume = volume;
    this.on = on;
    this.gain = 0;
  }

  /** The station's tone and the tone to play, Hz (null: none, the sound is played as it is). A shifter that becomes active begins with no history. */
  setTone(station, target) {
    for (const sh of [this.shift, this.sshift]) {
      const was = sh.busy();
      sh.setStation(station);
      sh.setTarget(target);
      if (!was && sh.active()) sh.reset();
    }
    if (!this.shift.busy()) this.tnext = -1;
  }

  /** The buffer the sound at `pos` is played from: the source, or the source shifted to the chosen tone, made as far as the interpolation at `pos` reaches. */
  playBuffer(pos) {
    if (!this.shift.busy()) return this.buf;
    const first = Math.floor(pos) - 1;
    const need = first + 5;
    const tb = this.tbuf;
    if (this.tnext < 0 || this.tnext < this.buf.oldest || need - this.tnext > TONE_JUMP || need < this.tnext || first < tb.oldest) {
      // the play position jumped (a replay, "Live", the first block, the wrap of a loop): the filter begins again here, so what is
      // played is shifted with the tone of now (a short loop would otherwise play the shifted sound of its first pass for ever)
      this.shift.reset();
      tb.data.fill(0);
      this.tnext = Math.max(this.buf.oldest, first);
      tb.head = this.tnext;
    }
    while (this.tnext < need && this.tnext < this.buf.head) {
      const n = Math.min(this.tscratch.length, need - this.tnext, this.buf.head - this.tnext);
      for (let j = 0; j < n; j++) this.tscratch[j] = this.buf.at(this.tnext + j);
      this.shift.process(this.tscratch, n);
      for (let j = 0; j < n; j++) tb.push(this.tscratch[j]);
      this.tnext += n;
    }
    return tb;
  }

  /** The place `p` (which may be past the end of the fragment of a loop, or before its start) mapped into the fragment; without a loop `p` itself. */
  inLoop(p) {
    const lp = this.loop;
    if (!lp) return p;
    const len = lp.end - lp.start;
    return lp.start + ((((p - lp.start) % len) + len) % len);
  }

  /** The gain of the fade at the ends of the fragment of a loop, for the source place `p` (1 in the middle and without a loop). */
  fadeAt(p) {
    const lp = this.loop;
    if (!lp) return 1;
    const up = (p - lp.start + 1) / (LOOP_FADE + 1);
    const down = (lp.end - p) / (LOOP_FADE + 1);
    return Math.max(0, Math.min(1, up, down));
  }

  /** A fragment that fell off the old end of the buffer is cut to what is left, and the loop ends (the replay goes on) when less than MIN_LOOP_S is left. */
  normalizeLoop() {
    const lp = this.loop;
    if (!lp || lp.start >= this.buf.oldest) return;
    if (lp.end >= this.buf.oldest + Math.round(MIN_LOOP_S * RATE)) lp.start = this.buf.oldest;
    else this.loop = null;
  }

  /** Writes input samples (any block size) to the buffer by averaging; allocates nothing. */
  write(input, n = input.length) {
    const ratio = this.ratio;
    for (let i = 0; i < n; i++) {
      const x = input[i];
      let left = 1;
      while (left > 1e-12) {
        const take = Math.min(left, ratio - this.filled);
        this.sum += x * take;
        this.filled += take;
        left -= take;
        if (this.filled >= ratio - 1e-12) {
          this.buf.push(this.sum / ratio);
          this.sum = 0;
          this.filled = 0;
        }
      }
    }
  }

  /** How far behind the live sound the play position is, in samples of the buffer. */
  lagSamples() {
    return Math.max(0, this.buf.head - (this.mode === REPLAY && this.sact ? this.heardSource() : this.pos));
  }

  /** The value of `b` at `pos` (Catmull-Rom between the four samples around it). */
  sampleOf(b, pos) {
    const i = Math.floor(pos);
    const f = pos - i;
    const p0 = b.at(i - 1);
    const p1 = b.at(i);
    const p2 = b.at(i + 1);
    const p3 = b.at(i + 2);
    return p1 + 0.5 * f * (p2 - p0 + f * (2 * p0 - 5 * p1 + 4 * p2 - p3 + f * (3 * (p1 - p2) + p3 - p0)));
  }

  /** Makes `n` output samples into `out`; moves the play position; allocates nothing but the request of a slow replay (`pumpStretch`). */
  render(out, n = out.length) {
    const head = this.buf.head;
    this.normalizeLoop();
    // what the live sound needs between the writes: the place of one block of output, the interpolation, and the margin
    const need = n * this.step + 4;
    if (this.mode === LIVE) {
      const lag = head - this.pos;
      // the live sound keeps its place behind the head; the first block, a jump or a start of the buffer put it back there
      if (lag < need + 2 || lag > need + 3 * this.margin) this.pos = Math.max(0, head - need - this.margin);
    } else if (this.mode === REPLAY && !this.loop && head - this.pos <= this.margin) {
      this.mode = LIVE; // the replay has caught up with the live sound (there is no input any more, or Live was nearly there)
    }
    const stretched = this.mode === REPLAY && this.sact;
    if (stretched) this.pumpStretch();
    for (let k = 0; k < n; k++) {
      const lp = this.loop;
      if (lp && !stretched && this.pos >= lp.end) this.pos = this.inLoop(this.pos); // the loop wraps
      const playing = this.mode !== PAUSED && (stretched ? this.sbuf.head - this.spos >= 4 : lp ? true : head - this.pos >= 4);
      const target = this.mode === LIVE ? (this.on ? this.volume : 0) : this.mode === PAUSED ? 0 : this.volume;
      this.gain += (target - this.gain) * 0.01;
      if (playing) {
        if (stretched) {
          out[k] = this.gain * this.sampleOf(this.sbuf, this.spos);
          this.spos += this.step;
        } else {
          out[k] = this.gain * this.fadeAt(this.pos) * this.sampleOf(this.playBuffer(this.pos), this.pos);
          this.pos += this.step;
        }
      } else {
        out[k] = 0;
      }
    }
    // a stretched replay that has made and played all the buffer holds is the live sound again
    if (stretched && !this.loop && !this.sreq && this.sread >= this.buf.head - this.margin && this.sbuf.head - this.spos < 4) {
      this.pos = Math.max(0, this.buf.head - this.margin);
      this.mode = LIVE;
      this.endStretch();
    }
  }

  /** Whether a replay at the chosen speed is made by the stretcher (it needs one, and a speed below 1). */
  slow() {
    return !!this.stretch && this.speed < 0.999;
  }

  /** Whether a replay goes through the stretch client: slow, or with Farnsworth (T49.20). */
  staged() {
    return !!this.stretch && (this.speed < 0.999 || this.farns > 1.001);
  }

  /** Starts a stretched replay from source sample `start` (the old one, if any, is dropped; its answers are ignored). */
  startStretch(start) {
    this.sgen++;
    this.sact = true;
    this.sreq = false;
    this.sread = Math.max(this.buf.oldest, Math.floor(start));
    this.pos = this.sread;
    this.sbuf.head = 0;
    this.spos = 0;
    this.marks.length = 0;
    this.stretchStart = true;
    this.sshift.reset();
  }

  /** Ends a stretched replay. */
  endStretch() {
    this.sact = false;
    this.sreq = false;
    this.sgen++;
  }

  /** Asks the stretcher for more sound when the stretched sound made ahead of the play position is short. */
  pumpStretch() {
    if (this.sreq || this.sbuf.head - this.spos >= STRETCH_AHEAD_S * RATE) return;
    // in a loop `sread` runs on past the end of the fragment: the piece is read from the place of the fragment it stands for, up to its end
    const at = this.inLoop(this.sread);
    const avail = (this.loop ? this.loop.end : this.buf.head) - at;
    if (avail <= 0 || at < this.buf.oldest) return;
    const n = Math.min(avail, STRETCH_CHUNK);
    const samples = new Float32Array(n);
    this.buf.read(at, samples);
    if (this.loop) for (let j = 0; j < n; j++) samples[j] *= this.fadeAt(at + j);
    this.sshift.process(samples);
    const m = { gen: this.sgen, r: this.speed, start: this.stretchStart ? this.sread : -1, samples, farns: this.farns > 1.001 ? 1 : 0, src: at };
    this.stretchStart = false;
    this.sread += n;
    this.sreq = true;
    this.stretch.request(m);
  }

  /** The answer of the stretcher: `{gen, out, src0, r}` (`src0` the source sample the first of `out` belongs to), or `{gen, failed}`. */
  onStretched(m) {
    if (!m || m.gen !== this.sgen || !this.sact) return;
    this.sreq = false;
    if (m.failed) {
      // the stretcher cannot be had (the worker is not ready): the replay goes on at full speed from where it was heard
      const at = this.heardSource();
      this.stretch = null;
      this.endStretch();
      this.replayFrom(at);
      return;
    }
    const o0 = this.sbuf.head;
    for (let i = 0; i < m.out.length; i++) this.sbuf.push(m.out[i]);
    if (m.out.length > 0) {
      if (m.marks) {
        // Farnsworth: the places where the source moves with the output or stands still (the added sound of a gap)
        for (let i = 0; i + 2 < m.marks.length; i += 3) this.marks.push({ o0: o0 + Math.round(m.marks[i]), s0: m.marks[i + 1], r: m.marks[i + 2] });
      } else {
        this.marks.push({ o0, s0: m.src0, r: m.r });
      }
      while (this.marks.length > 64) this.marks.shift();
    }
  }

  /** The source sample that is heard now (the play position of the buffer, or of the stretched sound mapped back to it). */
  heardSource() {
    if (!(this.mode === REPLAY && this.sact) && !(this.mode === PAUSED && this.sact)) return this.pos;
    let m = null;
    for (const x of this.marks) if (x.o0 <= this.spos) m = x;
    return this.inLoop(m ? m.s0 + (this.spos - m.o0) * m.r : this.pos);
  }

  /** The play position as the stream time of the sound that is heard, seconds. */
  heardS() {
    return (this.mode === REPLAY && this.sact ? this.heardSource() : this.pos) / RATE;
  }

  /** Plays on from sample number `start` (clamped to the buffer); a start at the head is the live sound. */
  replayFrom(start) {
    this.loop = null;
    const lo = this.buf.oldest;
    const hi = this.buf.head;
    this.pos = Math.min(Math.max(start, lo), hi);
    this.endStretch();
    if (hi - this.pos <= this.margin) {
      this.mode = LIVE;
      this.pos = Math.max(0, hi - this.margin);
    } else {
      this.mode = REPLAY;
      if (this.staged()) this.startStretch(this.pos);
    }
  }

  /**
   * Starts a loop on the fragment `start..end` (samples, cut to what the buffer holds) from its beginning; a fragment shorter than MIN_LOOP_S is
   * refused (false, nothing changes). The loop ends on `live`, on a new replay, or on `loopEnd`.
   */
  startLoop(start, end) {
    const s = Math.max(this.buf.oldest, Math.floor(start));
    const e = Math.min(this.buf.head, Math.floor(end));
    if (e < s + Math.round(MIN_LOOP_S * RATE)) return false;
    this.endStretch();
    this.loop = { start: s, end: e };
    this.pos = s;
    this.mode = REPLAY;
    if (this.staged()) this.startStretch(s);
    return true;
  }

  /** The end of a new loop: the sound that is heard now (the head of the buffer while it is the live sound), as `Core::loop_end_sample` of the program. */
  loopEndSample() {
    return this.mode === LIVE ? this.buf.head : Math.floor(this.heardSource());
  }

  /** Loops the last `seconds` before the sound that is heard now. */
  loopLast(seconds) {
    const end = this.loopEndSample();
    return this.startLoop(end - Math.round(Math.max(0, seconds) * RATE), end);
  }

  /** Loops from the stream time `t` seconds, a little before it (a word of the text), to the sound that is heard now. */
  loopFromTime(t, lead = WORD_LEAD_S) {
    return this.startLoop(Math.round(Math.max(0, t - lead) * RATE), this.loopEndSample());
  }

  /** The same sound, but a position inside a loop is kept inside it (a change of the speed during a loop). */
  seek(start) {
    const lp = this.loop;
    if (!lp) return this.replayFrom(start);
    this.endStretch();
    this.pos = Math.min(Math.max(start, lp.start), Math.max(lp.start, lp.end - 1));
    this.mode = REPLAY;
    if (this.staged()) this.startStretch(this.pos);
  }

  /** Plays the last `seconds` again. */
  replayLast(seconds) {
    this.replayFrom(this.buf.head - Math.round(Math.max(0, seconds) * RATE));
  }

  /** Plays on from the stream time `t` seconds, a little before it (a word of the text). */
  replayFromTime(t, lead = WORD_LEAD_S) {
    this.replayFrom(Math.round(Math.max(0, t - lead) * RATE));
  }

  /** Stops where it is; a pause at the live sound lets the lag grow. */
  pause() {
    // a pause in a stretched replay stops at the sound that is heard (the source sample it maps to)
    if (this.mode === REPLAY && this.sact) this.pos = this.heardSource();
    this.endStretch();
    this.mode = PAUSED;
  }

  /** Goes on after a pause; it does nothing in the other modes. */
  resume() {
    if (this.mode !== PAUSED) return;
    this.mode = REPLAY;
    if (this.staged()) this.startStretch(this.pos);
  }

  /** Sets the Farnsworth factor (T49.20, 1 = off). A replay that is playing goes on from the sound that is heard now. */
  setFarns(x) {
    const v = Number(x);
    const farns = Number.isFinite(v) ? Math.min(4, Math.max(1, v)) : 1;
    if (Math.abs(farns - this.farns) < 1e-9) return;
    const at = this.mode === REPLAY ? this.heardSource() : this.pos;
    this.farns = farns;
    if (this.mode === REPLAY) this.seek(at);
    else if (this.mode === PAUSED) this.endStretch();
  }

  /** Sets the speed of a replay (T49.5, one of SPEEDS). A replay that is playing goes on from the sound that is heard now at the new speed. */
  setSpeed(x) {
    const v = Number(x);
    const speed = Number.isFinite(v) ? Math.min(1, Math.max(0.2, v)) : 1;
    if (Math.abs(speed - this.speed) < 1e-9) return;
    const at = this.mode === REPLAY ? this.heardSource() : this.pos;
    this.speed = speed;
    if (this.mode === REPLAY) this.seek(at);
  }

  /** Pause, or resume when paused. */
  togglePause() {
    if (this.mode === PAUSED) this.resume();
    else this.pause();
  }

  /** Back to the live sound. */
  live() {
    this.loop = null;
    this.pos = Math.max(0, this.buf.head - this.margin); // `render` puts it at its place behind the head
    this.mode = LIVE;
    this.endStretch();
  }

  /** The sound of a selection (T50.7) cut out of the buffer, with a margin each side: `{samples, lead, len}` or `{refusal}`. The buffer is not changed. */
  clip(sel) {
    return cutClip(this.buf, RATE, sel);
  }

  /** Applies a command of the page: `{cmd, ...}`. */
  command(m) {
    switch (m.cmd) {
      case 'on':
        this.on = !!m.on;
        break;
      case 'volume':
        this.volume = Math.min(1, Math.max(0, Number(m.volume) || 0));
        break;
      case 'replay':
        this.replayLast(m.seconds);
        break;
      case 'replayfrom':
        this.replayFromTime(m.t);
        break;
      case 'seek': // exactly from this time, no lead before it (a click on the trace of the Learn area, T49.15)
        this.replayFromTime(m.t, 0);
        break;
      case 'loop':
        this.loopLast(m.seconds);
        break;
      case 'loopfrom':
        this.loopFromTime(m.t);
        break;
      case 'loopend':
        this.live();
        break;
      case 'pause':
        this.togglePause();
        break;
      case 'live':
        this.live();
        break;
      case 'speed':
        this.setSpeed(m.speed);
        break;
      case 'farns':
        this.setFarns(m.farns);
        break;
      case 'tone':
        this.setTone(m.station ?? null, m.target ?? null);
        break;
      default:
        break;
    }
  }

  /** What the page shows: the mode, how far behind the live sound the sound is (seconds), and the stream time that is heard (null when live). */
  view() {
    const live = this.mode === LIVE;
    return { mode: this.mode, lagS: live ? 0 : this.lagSamples() / RATE, heardS: live ? null : this.heardS(), headS: this.buf.head / RATE, oldestS: this.buf.oldest / RATE, speed: this.stretch ? this.speed : 1, looping: !!this.loop, slow: !!this.stretch };
  }
}
