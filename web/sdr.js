// The SDR of the page (M44, T44.12): the receiver is the one of the local bridge (`cw-cli bridge --sdr`, `/api/sdr/*`); the page never opens a
// device. The bridge keeps the audio (8 kHz, the DDC of the dial) in a ring and the page polls it (`since=N`): the body is 16 bytes (the number
// of the first sample as u64 and the dial of its axis as f64, little endian) and the samples as i16 little endian. A NaN dial says that the chunk
// straddles a change of the axis (the page does not label it). The settings go with a key (`X-CW-Sdr`), as the radio's (docs/web.md, docs/sdr.md).

export const AUDIO_RATE = 8000;
export const POLL_MS = 100;
export const STATE_MS = 500;
export const RETRY_MS = 2000;
/** How long a setting may take, ms: the bridge itself waits up to 6 s for the receiver to do it or to refuse, and its answer must be heard. */
export const SET_MS = 8000;
/** The most a chunk of audio may hold (the bridge's is 2 s); a longer body is refused. */
export const MAX_BODY_BYTES = 16 + 2 * 4 * AUDIO_RATE;
export const DIAL_MIN_HZ = 100000;
export const DIAL_MAX_HZ = 60000000;
/** The dial a click on the waterfall sets: the signal under the click lands on this tone (as the program's: dial + tone - 600). */
export const LISTEN_TONE_HZ = 600;

/**
 * The dial typed by the operator, Hz: kHz without a unit (`7030`, `7030,5`), but a decimal number below 100 is MHz (`7.030`), or with `Hz`, `kHz` or `MHz` (`7.03 MHz`); `null` for text that is not
 * a frequency or a frequency out of 0.1-60 MHz.
 */
export function parseDial(text) {
  const m = /^\s*([0-9]+(?:[.,][0-9]*)?|[.,][0-9]+)\s*(hz|khz|mhz)?\s*$/i.exec(String(text));
  if (!m) return null;
  const v = Number(m[1].replace(',', '.'));
  // `7.030` or `14,025` (a decimal mark, no unit, below 100) is what an operator writes for megahertz
  const bare = m[2] === undefined && /[.,]/.test(m[1]) && v < 100;
  const unit = bare ? 'mhz' : (m[2] ?? 'khz').toLowerCase();
  const hz = v * (unit === 'hz' ? 1 : unit === 'mhz' ? 1e6 : 1e3);
  return hz >= DIAL_MIN_HZ && hz <= DIAL_MAX_HZ ? hz : null;
}

/** The dial as the field shows it: kHz with three decimals, the decimal mark of the page's language (`comma`). */
export function dialText(hz, comma = false) {
  const s = (hz / 1000).toFixed(3);
  return comma ? s.replace('.', ',') : s;
}

/** The dial a click at `audioHz` sets so that the signal lands on the listening tone. */
export function dialForClick(dialHz, audioHz) {
  return dialHz + audioHz - LISTEN_TONE_HZ;
}

/** `{start, dial, samples}` of the body of `/api/sdr/audio`, or null for a body that is not one (shorter than the prefix, an odd count of bytes). */
export function parseAudio(buffer) {
  if (buffer.byteLength < 16 || buffer.byteLength > MAX_BODY_BYTES || (buffer.byteLength - 16) % 2 !== 0) return null;
  const view = new DataView(buffer);
  const start = Number(view.getBigUint64(0, true));
  const dial = view.getFloat64(8, true);
  const samples = new Float32Array((buffer.byteLength - 16) / 2);
  for (let i = 0; i < samples.length; i += 1) samples[i] = view.getInt16(16 + 2 * i, true) / 32768;
  return { start, dial: Number.isFinite(dial) ? dial : null, samples };
}

/** Lost sound as the page says it (the program's `lost_text`): `frames` at `rate` a second; under 10 s one decimal and at least 0.1, under 120 s whole seconds, from there minutes. */
export function lostText(frames, rate, comma, t) {
  const s = frames / Math.max(1, rate);
  if (s < 9.95) {
    const v = Math.max(0.1, s).toFixed(1);
    return t('sdr_lost', comma ? v.replace('.', ',') : v);
  }
  return s < 119.5 ? t('sdr_lost', String(Math.round(s))) : t('sdr_lost_min', String(Math.round(s / 60)));
}

/** Watches the bridge's count of losses (the program's `LostWatch`): losses within one second of the stream are one hole; five of them within a minute say that callsigns are missing, until a minute after the last one. */
export class LostWatch {
  constructor() {
    this.seen = 0;
    this.holes = []; // the seconds of the stream that had a hole, the oldest first
  }

  look(count, now) {
    if (count < this.seen || (this.holes.length > 0 && now < this.holes.at(-1))) {
      this.seen = 0;
      this.holes = [];
    }
    const second = Math.floor(now);
    if (count > this.seen && this.holes.at(-1) !== second) this.holes.push(second);
    this.seen = count;
    if (this.holes.length > 0 && now - this.holes.at(-1) >= 60) this.holes = [];
    this.holes = this.holes.slice(-20);
    return this.holes.some((h, i) => i >= 4 && h - this.holes[i - 4] < 60);
  }
}

/** `[{sample, filled}]` of the header `X-CW-Holes` ("<sample>:<seconds> …", T44.43): sound is missing before the sample, and so many seconds of silence stand in its place from it on. */
export function parseHoles(text) {
  const all = (text ?? '').split(' ').map((h) => /^(\d{1,15}):(\d{1,2}(?:\.\d{1,6})?)$/.exec(h));
  return all.every(Boolean) ? all.map((m) => ({ sample: Number(m[1]), filled: Number(m[2]) })) : [];
}

/** `{sample, unix}` of the header `X-CW-Clock` ("<sample> <Unix seconds>"): the hour of a sample since the receiver came back after an outage; else null. */
export function parseClock(text) {
  const m = /^(\d{1,15}) (\d{1,11}(?:\.\d{1,6})?)$/.exec(text ?? '');
  return m ? { sample: Number(m[1]), unix: Number(m[2]) } : null;
}

/** The Unix time (s) of the second `t` of a stream that began at `startUnix`: after each point `{t, unix}` it counts from that point (T44.41). */
export function unixAt(startUnix, points, t) {
  const p = points.findLast((x) => x.t <= t);
  return p ? p.unix + t - p.t : startUnix + t;
}

/** How long (s) the receiver was away between the seconds `from` and `to` of the stream: 0 without an outage between them (`StreamClock::away_s`). */
export function awayBetween(startUnix, points, from, to) {
  if (!points.some((p) => p.t > from && p.t <= to)) return 0;
  const first = points.findLast((p) => p.t <= from);
  const before = first ? first.unix - first.t : startUnix;
  const last = points.findLast((p) => p.t <= to);
  return Math.max(0, last.unix - last.t - before);
}

/** How long the receiver has been away, by the clock of the computer, until the clock of the stream knows it (the program's `Outage` in utc.rs). */
export class Outage {
  constructor() {
    this.last = null; // {t, wall}: when the sound came last
    this.since = null; // the same, of the outage that goes on
  }

  /** One look: the receiver brings nothing (`lost`), the sound is at `t`, a steady clock at `wall` (s). The seconds that neither the sound nor `points` has. */
  look(lost, t, wall, points) {
    if (this.last?.t !== t) this.last = { t, wall };
    if (this.since === null) {
      if (lost) this.since = this.last;
      return this.since ? Math.max(0, wall - this.since.wall) : 0;
    }
    const s = this.since;
    // (without a new hour a receiver that sounds again for 3 s was not away)
    if (points.some((p) => p.t > s.t && p.t <= t) || t < s.t || (!lost && t - s.t > 3)) {
      this.since = null;
      return 0;
    }
    return Math.max(0, wall - s.wall - (t - s.t));
  }
}

/** The sound dies away into that silence and comes back out of it over so many samples (10 ms), as the receiver's own (`SOFT_EDGE` of cw_sdr). */
const SOFT_EDGE = 80;
const edgeGain = (k) => 0.5 + 0.5 * Math.cos((Math.PI * (k + 0.5)) / SOFT_EDGE);

/** The silence that stands for the time a bridge was away (its samples), as the receiver's own after an outage. */
/** A loss of sound up to this long (s) is no hole for the decoder (`SHORT_HOLE_S` of the engine). */
const SHORT_HOLE_S = 0.05;
const AWAY = 3 * AUDIO_RATE;

/**
 * The audio between the answers of the bridge and the blocks of the decoder: what waits (at most `limit` samples, the oldest goes first), where to go on
 * asking (`since`) and how many samples were lost (`lost`): dropped here, or gone from the ring of the bridge before the page asked for them.
 * It keeps the hours of the samples too (`takePoints`): an outage of the receiver is not in the count of the samples.
 */
export class SdrQueue {
  constructor(since, limit) {
    this.since = since;
    this.limit = limit;
    this.parts = [];
    this.waiting = 0;
    this.lost = 0;
    this.gone = 0; // samples that have left it, to the decoder or lost here
    this.last = new Float32Array(0); // the end of the sound that came last
    this.rising = 0; // the samples of the edge after a silence that are still to come
    this.holes = []; // {at, filled}: sound is missing before the sample number `at`, counted as `gone`; `filled` seconds of silence stand in its place from there on
    this.points = []; // {at, unix, late?}: the hour of the sample number `at`, counted as `gone`; `late`: seconds that `at` lies after the sample the hour was told for
    this.told = since ?? 0; // the last sample of the bridge whose hour was taken; the hours before the start are in the session's own clock
  }

  /**
   * Takes an answer `{start, samples, clock, holes}`. A `start` before `since` is a bridge that was started again and counts from zero: the page follows it,
   * with a silence and the hour `now` (Unix seconds) between the two.
   */
  take(got, now = Date.now() / 1000) {
    if (got.start > this.since) {
      this.lost += got.start - this.since;
      if (got.start - this.since > SHORT_HOLE_S * AUDIO_RATE) this.holes.push({ at: this.gone + this.waiting, filled: 0 });
    }
    if (got.start < this.since) {
      const silence = this.waiting + AWAY <= this.limit ? AWAY : 0; // no sound is given up for it
      this.points.push({ at: this.gone + this.waiting + silence / 2, unix: now - (got.samples.length + silence / 2) / AUDIO_RATE });
      this.holes.push({ at: this.gone + this.waiting, filled: silence / AUDIO_RATE });
      const quiet = new Float32Array(silence);
      if (silence > 0) {
        for (let k = 0; k < this.last.length; k++) quiet[k] = this.last[this.last.length - 1 - k] * edgeGain(k);
      }
      this.put(quiet);
      this.told = got.start;
      this.rising = silence > 0 ? SOFT_EDGE : 0;
    }
    if (got.clock && got.clock.sample > this.told && got.clock.sample < got.start + got.samples.length) {
      const late = Math.max(0, got.start - got.clock.sample); // the sample itself never came: the hour of the first one after it
      this.points.push({ at: this.gone + this.waiting + got.clock.sample + late - got.start, unix: got.clock.unix + late / AUDIO_RATE, ...(late > 0 && { late: late / AUDIO_RATE }) });
      this.told = got.clock.sample;
    }
    for (const { sample, filled } of got.holes ?? []) {
      if (sample >= got.start && sample < got.start + got.samples.length) this.holes.push({ at: this.gone + this.waiting + sample - got.start, filled });
    }
    this.since = got.start + got.samples.length;
    for (let i = 0; i < got.samples.length && this.rising > 0; i++) got.samples[i] *= edgeGain(--this.rising);
    if (got.samples.length > 0) this.last = got.samples.slice(-SOFT_EDGE);
    this.put(got.samples);
  }

  put(samples) {
    if (samples.length === 0) return;
    this.parts.push(samples);
    this.waiting += samples.length;
    if (this.waiting <= this.limit) return;
    while (this.waiting > this.limit) {
      const n = this.parts.shift().length;
      this.waiting -= n;
      this.gone += n;
      this.lost += n;
    }
    this.holes.unshift({ at: this.gone, filled: 0 });
  }

  /** The holes in the next `n` samples, taken out: `{offset, filled}`, the offset in samples from the next one, the first one first. */
  takeHoles(n) {
    const due = this.holes.filter((h) => h.at < this.gone + n);
    this.holes = this.holes.filter((h) => h.at >= this.gone + n);
    const all = due.map((h) => {
      const late = Math.max(0, this.gone - h.at); // (what was lost of the silence)
      return { offset: h.at + late - this.gone, filled: Math.max(0, h.filled - late / AUDIO_RATE) };
    });
    return all.sort((a, b) => a.offset - b.offset);
  }

  /**
   * The hours of the next `n` samples, taken out: `{offset, unix, late?}`, the offset in samples from the next one. One whose sample was lost is that of the
   * next, and so is one whose sample was fetched before its hour came: `late` is then the seconds that its place was moved on (T44.45 l).
   */
  takePoints(n) {
    const due = this.points.filter((p) => p.at < this.gone + n);
    this.points = this.points.slice(due.length);
    return due.map((p) => {
      const offset = Math.max(0, p.at - this.gone);
      const moved = (this.gone + offset - p.at) / AUDIO_RATE;
      return { offset, unix: p.unix + moved, ...(p.late && { late: p.late + moved }) };
    });
  }

  /** Fills `out` with the oldest samples; false (and nothing taken) when fewer wait. */
  fill(out) {
    if (this.waiting < out.length) return false;
    let at = 0;
    while (at < out.length) {
      const head = this.parts[0];
      const take = Math.min(head.length, out.length - at);
      out.set(head.subarray(0, take), at);
      at += take;
      if (take === head.length) this.parts.shift();
      else this.parts[0] = head.subarray(take);
    }
    this.waiting -= out.length;
    this.gone += out.length;
    return true;
  }
}

/** Talks to the SDR of the bridge at `base` ("" = the server the page came from). */
export class SdrLink {
  constructor(base = '', { fetchFn = (...a) => fetch(...a), now = () => performance.now() } = {}) {
    this.base = base.replace(/\/$/, '');
    this.fetchFn = fetchFn;
    this.now = now;
    this.state = null;
    this.error = null;
    this.timer = null;
    this.stopped = false;
    this.onChange = null;
    this.queue = Promise.resolve(); // the settings on their way, see `set`
  }

  async getJson(path) {
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), RETRY_MS);
    try {
      const r = await this.fetchFn(`${this.base}${path}`, { cache: 'no-store', signal: ctl.signal });
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      return await r.json();
    } finally {
      clearTimeout(timer);
    }
  }

  /** Reads the state once: the SDR's name, rate, link, dial, gain, overload and the number of the end of the audio. Throws when the bridge has no SDR. */
  async readState() {
    const j = await this.getJson('/api/sdr/state');
    const num = (v) => typeof v === 'number' && Number.isFinite(v);
    if (typeof j.link !== 'string' || !num(j.rate) || !(j.rate > 0) || !num(j.dial_hz) || !(j.dial_hz >= DIAL_MIN_HZ) || !num(j.audio_end)) throw new Error('bad answer');
    if (typeof j.name !== 'string' || !num(j.lost_frames ?? 0)) throw new Error('bad answer');
    this.state = j;
    this.error = null;
    return j;
  }

  /** Polls the state every [STATE_MS] (the retry is slower after an error). */
  start() {
    this.stopped = false;
    const tick = async () => {
      if (this.stopped) return;
      let wait = STATE_MS;
      try {
        await this.readState();
      } catch (e) {
        this.error = String(e.message ?? e);
        wait = RETRY_MS;
      }
      this.onChange?.();
      if (!this.stopped) this.timer = setTimeout(tick, wait);
    };
    tick();
  }

  stop() {
    this.stopped = true;
    clearTimeout(this.timer);
  }

  /** The audio from sample `since` on (`null`: the oldest kept): `{start, dial, samples, clock, holes}`. */
  async audio(since) {
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), RETRY_MS);
    try {
      const q = since === null || since === undefined ? '' : `?since=${since}`;
      const r = await this.fetchFn(`${this.base}/api/sdr/audio${q}`, { cache: 'no-store', signal: ctl.signal });
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      const body = parseAudio(await r.arrayBuffer());
      if (!body) throw new Error('bad answer');
      body.clock = parseClock(r.headers?.get('X-CW-Clock'));
      body.holes = parseHoles(r.headers?.get('X-CW-Holes'));
      return body;
    } finally {
      clearTimeout(timer);
    }
  }

  /**
   * Sets `{dial_hz, gain_db, agc}` (any of them): one key per request. Resolves when the receiver has done it (the state then has the gain and the
   * AGC in force); rejects with the reason, `refused` true when it is the receiver's own (nothing has changed then). One setting at a time, in the
   * order asked: two requests in flight on separate connections can reach the bridge the other way round, and the receiver would keep the older value.
   */
  set(fields) {
    const turn = this.queue.then(() => this.send(fields));
    this.queue = turn.catch(() => {}); // a refused setting does not stop the next one
    return turn;
  }

  /**
   * Asks the bridge for one new try to open a receiver that did not open (T44.41); `readState` then says what comes of it. The bridge
   * leaves one that works, or is being opened, alone. False when no try began: a bridge from before this request does not know it.
   */
  async open() {
    const r = await this.post('/api/sdr/open', {}, RETRY_MS);
    const j = await r.json().catch(() => ({}));
    return r.ok && j.opening === true;
  }

  /** One request with a key of its own; each step has its limit, so that a bridge that does not answer does not hold the settings that wait. */
  async post(path, body, limitMs) {
    const k = await this.fetchFn(`${this.base}/api/sdr/key`, { cache: 'no-store', signal: AbortSignal.timeout(RETRY_MS) });
    if (!k.ok) throw new Error(`key: HTTP ${k.status}`);
    const { key } = await k.json();
    return this.fetchFn(`${this.base}${path}`, {
      method: 'POST',
      headers: { 'X-CW-Sdr': key, 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(limitMs),
    });
  }

  /** One request of `set`. */
  async send(fields) {
    const r = await this.post('/api/sdr/set', fields, SET_MS);
    const j = await r.json().catch(() => ({}));
    if (!r.ok) throw Object.assign(new Error(j.error ?? `HTTP ${r.status}`), { refused: r.status === 409 });
    if (this.state) for (const k of ['gain_db', 'agc']) if (k in j) this.state[k] = j[k];
    return j;
  }
}
