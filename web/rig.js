// The radio of the page (M40, T40.11b): the frequency, mode and transmit state come from the bridge (`/api/rig/*`, tools/web/rig-bridge.mjs;
// docs/web.md), the page never opens a socket. The rules are the program's (SPEC "Synchronizacja z radiem", cw-app/src/rig.rs): the radio is
// set only on the operator's action, never when the radio transmits or does not say, from a fresh reading, within 0.1-60 MHz, read back.

export const POLL_MS = 250;
export const RETRY_MS = 2000;
export const STALE_AFTER_S = 2.0;
export const TUNE_GIVE_UP_MS = 3000;
export const FREQ_MIN_HZ = 100000;
export const FREQ_MAX_HZ = 60000000;
export const LOG_STEP_HZ = 100;
export const DEFAULT_PITCH_HZ = 600;

const sign = (mode) => (mode === 'CW-R' || mode === 'LSB' ? -1 : 1);

/** The RF frequency of a tone `audioHz` in the audio: `f = qrg + s (a - d)` (cw-rig `audio_to_rf`); `null` for a mode without a rule or a result out of range. */
export function audioToRf(state, audioHz, conv) {
  if (!['CW', 'CW-R', 'USB', 'LSB'].includes(state.mode)) return null;
  const d = conv.display === 'signal' && (state.mode === 'CW' || state.mode === 'CW-R') ? conv.pitchHz : 0;
  const f = state.freq_hz + sign(state.mode) * (audioHz - d);
  return f >= FREQ_MIN_HZ && f <= FREQ_MAX_HZ ? f : null;
}

/** The frequency the radio must be set to so that the signal at `audioHz` lands on the pitch (cw-rig `tune_target`). */
export function tuneTarget(state, audioHz, conv) {
  const f = audioToRf(state, audioHz, conv);
  if (f === null) return null;
  const d = conv.display === 'signal' && (state.mode === 'CW' || state.mode === 'CW-R') ? conv.pitchHz : 0;
  const q = f - sign(state.mode) * (conv.pitchHz - d);
  return q >= FREQ_MIN_HZ && q <= FREQ_MAX_HZ ? q : null;
}

/**
 * The rules of "Tune radio here" (cw-app `plan_tune`): `{ok: true, targetHz, shiftAudioHz}` or `{ok: false, why}` with `why` one of
 * `off`, `noradio`, `stale`, `tx`, `ptt`, `range`, in that order. `reading` is `{state, ageS}` or null.
 */
export function planTune({ enabled, connected, reading, audioHz, conv }) {
  if (!enabled) return { ok: false, why: 'off' };
  if (!connected) return { ok: false, why: 'noradio' };
  if (!reading || reading.ageS > STALE_AFTER_S) return { ok: false, why: 'stale' };
  if (reading.state.ptt === true) return { ok: false, why: 'tx' };
  if (reading.state.ptt !== false) return { ok: false, why: 'ptt' };
  const targetHz = tuneTarget(reading.state, audioHz, conv);
  if (targetHz === null) return { ok: false, why: 'range' };
  return { ok: true, targetHz, shiftAudioHz: -sign(reading.state.mode) * (targetHz - reading.state.freq_hz) };
}

/**
 * Whether the radio says the operator transmits (T40.9; the program's `operator_transmits`): a live capture, a fresh reading of a real radio
 * (not a typed frequency: `typed`) and its PTT on. Anything else, a stale reading or an unknown PTT included, is "not transmitting".
 */
export function operatorTransmits(live, reading, typed = false) {
  return Boolean(live && reading && !typed && reading.ageS <= STALE_AFTER_S && reading.state.ptt === true);
}

/**
 * The tone of the radio's own axis at which the radio hears the signal on `rfHz` (cw-app `radio_tone_of_rf`): the pitch plus the distance from the
 * signal at the pitch, with the sign of the mode. `null` for a mode without a rule. Used when an SDR in front of the radio gets the click.
 */
export function radioToneOfRf(state, rfHz, conv) {
  const atPitch = audioToRf(state, conv.pitchHz, conv);
  if (atPitch === null) return null;
  return conv.pitchHz + sign(state.mode) * (rfHz - atPitch);
}

const MODES = { CW: 'cw', 'CW-R': 'cwr', USB: 'usb', LSB: 'lsb' };
/** A reading of the radio as the decoder takes it (cw-web `parse_radio`), a JSON text; `more` = further fields. */
export const radioJson = (state, conv, more = {}) => JSON.stringify({ freq_hz: state.freq_hz, mode: MODES[state.mode] ?? 'other', display: conv.display, pitch_hz: conv.pitchHz, ...more });

/** The kHz with a tenth, `7030.1`. */
export const khzText = (hz) => (hz / 1000).toFixed(1);

/** Reads `/api/rig/state` of the bridge at `base` ("" = the page's own server) every [POLL_MS]; `tune(hz)` asks it to tune the radio. */
export class RigLink {
  constructor(base = '', { fetchFn = (...a) => fetch(...a), now = () => performance.now() } = {}) {
    this.base = base.replace(/\/$/, '');
    this.fetchFn = fetchFn;
    this.now = now;
    this.state = null;
    this.readAt = null;
    this.errors = 0;
    this.error = null;
    this.timer = null;
    this.stopped = false;
    this.onChange = null;
    this.tunes = 0; // the tunings that ended
  }

  /** The last reading as `{state, ageS}`, or null before the first. */
  reading() {
    return this.state ? { state: this.state, ageS: (this.now() - this.readAt) / 1000 } : null;
  }

  start() {
    this.stopped = false;
    const tick = async () => {
      if (this.stopped) return;
      let wait = POLL_MS;
      const tunes = this.tunes;
      try {
        const ctl = new AbortController();
        const timer = setTimeout(() => ctl.abort(), RETRY_MS);
        let r;
        try {
          r = await this.fetchFn(`${this.base}/api/rig/state`, { cache: 'no-store', signal: ctl.signal });
        } finally {
          clearTimeout(timer);
        }
        if (!r.ok) throw new Error(`HTTP ${r.status}`);
        const j = await r.json();
        const okMode = typeof j.mode === 'string' && /^[A-Za-z0-9-]{1,16}$/.test(j.mode);
        if (!(j.freq_hz >= FREQ_MIN_HZ && j.freq_hz <= FREQ_MAX_HZ) || !okMode) throw new Error('bad answer');
        // asked before a tuning ended, answered after it: the frequency can be the one from before it
        if (tunes === this.tunes) {
          this.state = { freq_hz: j.freq_hz, mode: j.mode, ptt: j.ptt === true ? true : j.ptt === false ? false : null };
          this.readAt = this.now();
        }
        this.error = null;
      } catch (e) {
        this.errors += 1;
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

  /** Tunes the radio: resolves the frequency the radio reported after the setting, rejects with the reason (text). One key per tune. */
  async tune(hz) {
    const k = await this.fetchFn(`${this.base}/api/rig/key`, { cache: 'no-store' });
    if (!k.ok) throw new Error(`key: HTTP ${k.status}`);
    const { key } = await k.json();
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), TUNE_GIVE_UP_MS);
    try {
      const r = await this.fetchFn(`${this.base}/api/rig/tune`, {
        method: 'POST',
        headers: { 'X-CW-Rig': key, 'Content-Type': 'application/json' },
        body: JSON.stringify({ freq_hz: hz }),
        signal: ctl.signal,
      });
      const j = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(j.error ?? `HTTP ${r.status}`);
      return j.freq_hz;
    } finally {
      clearTimeout(timer);
      this.tunes += 1;
    }
  }
}
