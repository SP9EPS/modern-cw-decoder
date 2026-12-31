// "Magic selection" on the page (M50, T50.7, F08): the panel and the flow of one selection. The rectangle, its limits and the comparison of the two readings
// are `magnify.js` (the rules of `cw_lang::magnify` of the program); the sound is made by the decoder worker with `cw_stretch::magnify` (the code of the
// program) and played here; the re-reading is a second session in the worker (`magnify` message), which never touches the main one. The page gets the
// parts it needs from `d` (see `app.js`), so this file has no globals of the page.
import { Latest, HeardLog, centreHz, check, compare, defaultAround, fit, lenS, nudge, panelPlace, refusalKey, startNotBefore, widthHz } from './magnify.js';

/** The speeds of the listening, as the Learn area. */
export const SPEEDS = [1, 0.75, 0.5, 0.35];

export class MagnifyUi {
  /**
   * @param d `{ $, t, wf, monitor, worker, config, tone, audioCtx, tuningHz, monitorCommand, monitorOn }`: the element getter, the translator, the waterfall,
   * the monitor `{node, view, offsetS}` or null, the worker or null, `config(centreHz)` the configuration of the re-reading, `tone()` the tone of the Learn
   * area `{on, hz}`, the audio context or null, the tuning, the command to the monitor, and whether its listening is on.
   */
  constructor(d) {
    this.d = d;
    this.heard = new HeardLog();
    this.latest = new Latest();
    this.open = false;
    this.sel = null;
    this.clip = null; // {samples, lead, len} of the confirmed selection
    this.original = '';
    this.reread = null; // null (none or being read), a string, or {error}
    this.refusal = null;
    this.speedIdx = 0;
    this.ownTone = null; // null until the first opening: the setting of the Learn area
    this.source = null; // the AudioBufferSourceNode that plays
    this.waiting = false; // a clip was asked for and has not come
    this.bound = false;
    this.opener = null; // the element that had the focus when the panel opened: it gets it back at the close (T61.2)
  }

  /** The stream time of the newest sound of the monitor (null without a monitor). */
  head() {
    const m = this.d.monitor();
    if (!m || !m.view || !Number.isFinite(m.view.headS)) return null;
    const since = Math.min(0.15, Math.max(0, (performance.now() - (m.viewAt || 0)) / 1000));
    return m.view.headS - (m.offsetS || 0) + since;
  }

  /** The stream time of the oldest sound the monitor holds. */
  oldest() {
    const m = this.d.monitor();
    return m && m.view && Number.isFinite(m.view.oldestS) ? m.view.oldestS - (m.offsetS || 0) : null;
  }

  /** Whether the selection can be made now: a live monitor (the sound comes from its buffer). */
  available() {
    return this.head() !== null;
  }

  bind() {
    if (this.bound) return;
    this.bound = true;
    const { $ } = this.d;
    $('mg-confirm').addEventListener('click', () => this.confirm());
    $('mg-play').addEventListener('click', () => (this.source ? this.stop() : this.play()));
    $('mg-close').addEventListener('click', () => this.close());
    // the panel stands left of the side panel and follows its width and the window (T50.10, P3)
    window.addEventListener('resize', () => this.place());
    if (typeof ResizeObserver === 'function') new ResizeObserver(() => this.place()).observe($('side'));
    $('mg-tone').addEventListener('change', () => {
      this.ownTone = $('mg-tone').checked;
      if (this.clip) this.play();
    });
    for (const b of document.querySelectorAll('#mg-speeds button')) {
      b.addEventListener('click', () => {
        this.speedIdx = SPEEDS.indexOf(Number(b.dataset.speed));
        this.render();
        if (this.clip) this.play();
      });
    }
  }

  /** `Z` and the menu: opens the panel with the last 6 s round the tuning, or closes it. */
  toggle() {
    if (this.open) return this.close();
    this.bind();
    const had = document.activeElement;
    this.opener = had instanceof HTMLElement && had !== document.body && !this.d.$('mg-panel').contains(had) ? had : null;
    this.open = true;
    const head = this.head();
    if (this.ownTone === null) this.ownTone = this.d.tone().on;
    // (in a stopped picture, FUNC8.5, the first rectangle stands at its newest edge)
    const seen = head === null ? null : head - (this.d.wf()?.pastAgeS?.() ?? 0);
    // (of a picture older than the kept sound there is none: it would stand somewhere else than what is looked at)
    if (!this.sel && head !== null && seen > this.oldest()) this.sel = startNotBefore(defaultAround(seen, Number(this.d.tuningHz())), this.oldest(), head);
    this.sync();
    this.render();
    // T61.2: the panel takes the focus (a dialog that does not is not announced by a screen reader and Tab goes on at the top of the
    // page); its keys work from there as without it (the panel is not a text field or a button)
    this.d.$('mg-panel').focus({ preventScroll: true });
    return undefined;
  }

  close() {
    const panel = this.d.$('mg-panel');
    const active = document.activeElement;
    const inside = panel.contains(active) || active === document.body || active === null;
    this.stop();
    this.open = false;
    this.sel = null;
    this.clip = null;
    this.reread = null;
    this.refusal = null;
    this.original = '';
    this.waiting = false;
    this.latest.cancel();
    this.sync();
    this.render();
    // the focus goes back to where it was; when that is gone, to the button of the waterfall menu's owner, never to the body
    const back = this.opener;
    this.opener = null;
    if (inside) {
      if (back && back.isConnected && back.getClientRects().length > 0) back.focus();
      else this.d.$('run-btn')?.focus();
    }
  }

  /** Tells the waterfall about the rectangle, and whether a drag makes one. */
  sync() {
    const wf = this.d.wf();
    if (!wf) return;
    wf.headS = () => this.head();
    wf.onSelect = (s, done) => this.dragged(s, done);
    wf.setSelection(this.open ? this.sel : null, this.open);
  }

  /** A rectangle dragged on the picture: it is shown as it grows and confirmed when the pointer is up. */
  dragged(s, done) {
    this.sel = s;
    this.reread = null;
    this.refusal = null;
    this.sync();
    if (done) this.confirm();
    else this.render();
  }

  /** Confirms the selection: the monitor cuts the sound out, and the worker reads it and makes the sound. */
  confirm() {
    const m = this.d.monitor();
    const head = this.head();
    if (!m || head === null || !this.sel) return;
    this.sel = fit(this.sel, head);
    this.sync();
    const r = check(this.sel, this.oldest(), head);
    this.refusal = r;
    this.reread = null;
    if (r) {
      this.render();
      return;
    }
    const id = this.latest.advance();
    const off = m.offsetS || 0;
    this.waiting = true;
    this.clip = null;
    m.node.port.postMessage({ cmd: 'clip', id, t0: this.sel.t0 + off, t1: this.sel.t1 + off, fLo: this.sel.fLo, fHi: this.sel.fHi });
    this.render();
  }

  /** The answer of the monitor: the sound of the selection. */
  onClip(c) {
    if (!this.latest.isCurrent(c.id) || !this.open) return;
    this.waiting = false;
    if (c.refusal) {
      this.refusal = c.refusal;
      this.render();
      return;
    }
    this.clip = { samples: c.samples, lead: c.lead, len: c.len };
    this.original = this.heard.textIn(this.sel);
    this.post(true, true);
    this.render();
  }

  /** Asks the worker for the sound (`play`) and the re-reading (`read`) of the confirmed selection. */
  post(read, play) {
    const w = this.d.worker();
    if (!w || !this.clip || !this.sel) return;
    const tone = this.ownTone ? this.d.tone().hz : null;
    const copy = this.clip.samples.slice();
    w.postMessage(
      { type: 'magnify', id: this.latest.current(), samples: copy, lead: this.clip.lead, len: this.clip.len, fLo: this.sel.fLo, fHi: this.sel.fHi, tone, speed: SPEEDS[this.speedIdx], play, config: read ? this.d.config(centreHz(this.sel)) : null },
      [copy.buffer],
    );
  }

  /** Plays the selection again (the speed or the tone may have changed). */
  play() {
    if (!this.clip) return;
    this.stop();
    this.post(false, true);
  }

  /** The answer of the worker: the sound to play, or the text read. */
  onMagnified(m) {
    if (!this.latest.isCurrent(m.id) || !this.open) return;
    if (m.audio) this.playAudio(m.audio);
    if (m.text !== undefined) this.reread = m.text;
    if (m.error) this.reread = { error: m.error };
    this.render();
  }

  playAudio(audio) {
    const ctx = this.d.audioCtx();
    if (!ctx || audio.length === 0) return;
    const buf = ctx.createBuffer(1, audio.length, 8000);
    buf.copyToChannel(audio, 0);
    const src = ctx.createBufferSource();
    src.buffer = buf;
    src.connect(ctx.destination);
    // the live sound is silent meanwhile, so the two do not mix
    this.d.monitorCommand({ cmd: 'on', on: false });
    src.onended = () => {
      if (this.source === src) {
        this.source = null;
        this.d.monitorCommand({ cmd: 'on', on: this.d.monitorOn() });
        this.render();
      }
    };
    this.source = src;
    src.start();
  }

  stop() {
    const src = this.source;
    if (!src) return;
    this.source = null;
    try {
      src.stop();
    } catch {
      /* it ended */
    }
    this.d.monitorCommand({ cmd: 'on', on: this.d.monitorOn() });
    this.render();
  }

  /** The keys of the open panel; true when the key was taken. */
  key(e) {
    if (!this.open || e.ctrlKey || e.metaKey || e.altKey) return false;
    const head = this.head();
    const arrows = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] };
    if (e.key in arrows) {
      if (!this.sel || head === null) return false;
      const [dx, dy] = arrows[e.key];
      this.sel = nudge(this.sel, dx, dy, e.shiftKey, head);
      this.refusal = null;
      this.sync();
      this.render();
      return true;
    }
    switch (e.key) {
      case 'Enter':
        this.confirm();
        return true;
      case ' ':
        if (this.source) this.stop();
        else this.play();
        return true;
      case 's':
      case 'S':
        this.speedIdx = (this.speedIdx + 1) % SPEEDS.length;
        this.render();
        if (this.clip) this.play();
        return true;
      case 'Escape':
        this.close();
        return true;
      default:
        return false;
    }
  }

  /** The width of the side panel when it stands on the right of the window, 0 otherwise (hidden, or below the text in a narrow window). */
  sideWidth() {
    const side = this.d.$('side');
    if (!side || side.hidden) return 0;
    const r = side.getBoundingClientRect();
    return r.width > 0 && r.left > window.innerWidth / 2 ? window.innerWidth - r.left : 0;
  }

  /** Puts the panel left of the side panel (`panelPlace`). */
  place() {
    const panel = this.d.$('mg-panel');
    if (panel.hidden) return;
    const [right, width] = panelPlace(window.innerWidth, this.sideWidth());
    panel.style.right = `${right}px`;
    panel.style.width = `${width}px`;
  }

  /** Draws the panel. */
  render() {
    const { $, t } = this.d;
    const panel = $('mg-panel');
    panel.hidden = !this.open;
    if (!this.open) return;
    this.place();
    const avail = this.available();
    $('mg-sel').textContent = !avail ? t('mg_no_monitor_page') : this.sel ? t('mg_sel', lenS(this.sel).toFixed(1), Math.round(this.sel.fLo), Math.round(this.sel.fHi)) : t('mg_hint');
    $('mg-sel').classList.toggle('mg-error', !avail);
    $('mg-note').textContent = this.refusal ? t(refusalKey(this.refusal)) : '';
    $('mg-note').hidden = !this.refusal;
    $('mg-play').textContent = this.source ? t('mg_stop') : t('mg_play');
    $('mg-play').disabled = !this.clip;
    $('mg-confirm').disabled = !avail || !this.sel;
    $('mg-tone').checked = !!this.ownTone;
    for (const b of document.querySelectorAll('#mg-speeds button')) b.setAttribute('aria-pressed', String(Number(b.dataset.speed) === SPEEDS[this.speedIdx]));
    const text = typeof this.reread === 'string' ? this.reread : '';
    const [a, b] = compare(this.original, text);
    this.fill($('mg-orig'), this.clip || this.original ? a : [], this.original ? '' : t('mg_empty'));
    const waiting = this.clip && this.reread === null;
    if (this.reread && typeof this.reread === 'object') {
      $('mg-new').textContent = this.reread.error;
      $('mg-new').classList.add('mg-error');
    } else {
      $('mg-new').classList.remove('mg-error');
      this.fill($('mg-new'), b, waiting ? t('mg_reading') : this.clip ? t('mg_empty') : '');
    }
  }

  /** Writes the words of a reading, the ones the other reading lacks marked; `empty` stands where there is no word. */
  fill(el, words, empty) {
    el.textContent = '';
    if (words.length === 0) {
      el.textContent = empty;
      el.classList.add('mg-dim');
      return;
    }
    el.classList.remove('mg-dim');
    for (const w of words) {
      const span = document.createElement('span');
      span.textContent = `${w.text} `;
      if (w.differs) span.className = 'mg-diff';
      el.appendChild(span);
    }
  }

  /** The width of the band of the confirmed selection (read by the tests). */
  bandWidth() {
    return this.sel ? widthHz(this.sel) : 0;
  }
}
