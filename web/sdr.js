// The SDR of the page (M44, T44.12): the receiver is the one of the local bridge (`cw-cli bridge --sdr`, `/api/sdr/*`); the page never opens a
// device. The bridge keeps the audio (8 kHz, the DDC of the dial) in a ring and the page polls it (`since=N`): the body is 16 bytes (the number
// of the first sample as u64 and the dial of its axis as f64, little endian) and the samples as i16 little endian. A NaN dial says that the chunk
// straddles a change of the axis (the page does not label it). The settings go with a key (`X-CW-Sdr`), as the radio's (docs/web.md, docs/sdr.md).

export const AUDIO_RATE = 8000;
export const POLL_MS = 100;
export const STATE_MS = 500;
export const RETRY_MS = 2000;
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

  /** The audio from sample `since` on (`null`: the oldest kept): `{start, dial, samples}`. */
  async audio(since) {
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), RETRY_MS);
    try {
      const q = since === null || since === undefined ? '' : `?since=${since}`;
      const r = await this.fetchFn(`${this.base}/api/sdr/audio${q}`, { cache: 'no-store', signal: ctl.signal });
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      const body = parseAudio(await r.arrayBuffer());
      if (!body) throw new Error('bad answer');
      return body;
    } finally {
      clearTimeout(timer);
    }
  }

  /** Sets `{dial_hz, gain_db, agc}` (any of them): one key per request. Rejects with the reason of the bridge. */
  async set(fields) {
    const k = await this.fetchFn(`${this.base}/api/sdr/key`, { cache: 'no-store' });
    if (!k.ok) throw new Error(`key: HTTP ${k.status}`);
    const { key } = await k.json();
    const r = await this.fetchFn(`${this.base}/api/sdr/set`, {
      method: 'POST',
      headers: { 'X-CW-Sdr': key, 'Content-Type': 'application/json' },
      body: JSON.stringify(fields),
    });
    const j = await r.json().catch(() => ({}));
    if (!r.ok) throw new Error(j.error ?? `HTTP ${r.status}`);
    return j;
  }
}
