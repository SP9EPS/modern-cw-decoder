// "A place for CQ" on the page (FUNC4.3): the panel that says how long nothing has been heard where the radio stands. The rule is
// `cw_lang::cqplace::QuietHere` in the decoder worker, the code of the program; here are the words and the panel. The page has no wide reception, so
// it has no list of places and tunes nothing (docs/web.md). Nothing here says that a place is free: only that nothing is heard there.
const SURE_S = 120; // a shorter silence does not tell a quiet place from a station that pauses (`MIN_LISTENED_S`)
const MOVED_HZ = 50; // the radio went elsewhere: the time starts again (P9)

/** `45 s`, `6 min` (the program's `span_text`). */
export function spanText(seconds) {
  return seconds < 60 ? `${Math.floor(Math.max(0, seconds))} s` : `${Math.floor(seconds / 60)} min`;
}

/** `700 Hz`, `2.5 kHz`: no finer than the spectrum tells (the program's `distance_text`). */
export function distanceText(hz, decimal) {
  const r = Math.round(Math.abs(hz) / 50) * 50;
  return r < 1000 ? `${r} Hz` : `${decimal(r / 1000, 1)} kHz`;
}

/** Where the nearest signal is; `sign` turns the distance of the tones into that of the radio frequency, null when that is not known. */
export function nearText(near, sign, t, decimal) {
  if (!near) return t('cq_no_near');
  const hz = near.hz * (sign ?? 1);
  const key = sign === null ? 'cq_beside' : hz < 0 ? 'cq_down' : 'cq_up';
  return t(key, distanceText(hz, decimal), t(near.strong ? 'cq_strong' : 'cq_weak'));
}

export class CqPanel {
  /**
   * @param d `{ $, t, decimal, worker, live, reading, tone, khz, rtty }`: the element getter, the translator, the number with the decimal mark, the worker or null,
   * whether live sound is received, the fresh reading of the radio or null (`{state, typed}`), the tone the operator listens to, the kHz as text,
   * whether RTTY is received.
   */
  constructor(d) {
    this.d = d;
    this.open = false;
    this.here = null; // the last answer of the worker
    this.asked = ''; // the last question
    this.radioHz = null;
    d.$('cq-btn').addEventListener('click', () => this.toggle());
    d.$('cq-close').addEventListener('click', () => this.close());
    window.addEventListener('resize', () => this.place());
  }

  toggle() {
    if (this.open) return this.close();
    this.open = true;
    this.here = null;
    this.asked = '';
    this.d.$('cq-panel').hidden = false;
    this.step();
    this.place();
  }

  close() {
    if (!this.open) return;
    const { $, worker } = this.d;
    const inside = $('cq-panel').contains(document.activeElement);
    this.open = false;
    $('cq-panel').hidden = true;
    worker()?.postMessage({ type: 'quiet', hz: null });
    if (inside && !$('cq-btn').hidden) $('cq-btn').focus();
    this.render();
  }

  /** The radio may have moved, the tone may have changed, the reception may have ended: called often. */
  step() {
    const d = this.d;
    const r = d.reading();
    const hz = r && r.state.ptt !== true ? r.state.freq_hz : null;
    const moved = hz !== null && (this.radioHz === null || Math.abs(hz - this.radioHz) > MOVED_HZ);
    if (hz !== null && moved) this.radioHz = hz;
    if (moved) d.worker()?.postMessage({ type: 'quiet', hz: this.open ? d.tone() : null, reset: true });
    if (!this.open) return;
    if (!d.live()) this.here = null;
    const ask = `${d.live()}|${d.tone()}`;
    if (moved || ask !== this.asked) {
      this.asked = ask;
      this.here = null;
      if (!moved && d.live()) d.worker()?.postMessage({ type: 'quiet', hz: d.tone() });
    }
    this.render();
  }

  /** The answer of the worker. */
  onQuiet(m) {
    if (!this.open) return;
    this.here = m.json ? JSON.parse(m.json) : null;
    this.render();
  }

  render() {
    const { $, t, decimal, live, reading, khz } = this.d;
    $('cq-btn').setAttribute('aria-expanded', String(this.open));
    $('cq-btn').setAttribute('aria-pressed', String(this.open));
    if (!this.open) return;
    const on = live();
    const set = (id, text) => {
      if ($(id).textContent !== text) $(id).textContent = text;
    };
    const r = reading();
    const sending = r?.state.ptt === true;
    const here = sending ? null : this.here;
    const rtty = this.d.rtty();
    for (const id of ['cq-filter', 'cq-ask']) $(id).hidden = !on;
    // nobody asks QRL? in RTTY, and the list of the program has the CW segments only
    $('cq-sdr').hidden = !on || rtty;
    $('cq-near').hidden = !on || !here;
    if (!on) return set('cq-here', t('cq_live'));
    set('cq-ask', t(rtty ? 'cq_ask_rtty' : 'cq_ask'));
    const at = r ? ` (${khz(r.state.freq_hz)} kHz)` : '';
    if (sending) set('cq-here', t('cq_here_tx'));
    else if (!here) set('cq-here', t('cq_here_none', at));
    else if (here.busy) set('cq-here', t('cq_here_busy', at));
    else set('cq-here', t(here.quiet_s < SURE_S ? 'cq_here_early' : 'cq_here', at, spanText(here.quiet_s)));
    if (!here) return;
    // the tone falls as the frequency rises on the lower sideband; a typed frequency has no sideband
    const mode = r?.typed ? null : r?.state.mode;
    const sign = ['CW-R', 'LSB'].includes(mode) ? -1 : ['CW', 'USB'].includes(mode) ? 1 : null;
    set('cq-near', here.near ? nearText(here.near, sign, t, decimal) : t('cq_here_no_near'));
  }

  /** Under the waterfall, on the right, inside the window. */
  place() {
    if (!this.open) return;
    const panel = this.d.$('cq-panel');
    const wf = this.d.$('wf-panel').getBoundingClientRect();
    const top = Math.max(8, Math.min(wf.bottom + 8, window.innerHeight - panel.offsetHeight - 8));
    panel.style.top = `${Math.round(top)}px`;
  }
}
