// The decoded text: rows (one per transmission and channel), characters coloured by confidence.
// Thresholds as in the desktop program (settings.rs): grey below 0.6, "?" below 0.3.
export const UNCERTAIN_BELOW = 0.6;
export const UNREADABLE_BELOW = 0.3;
// Runner-up readings (T15.15): shown from this probability of
// the alternative, for characters with a confidence below the second value.
export const ALT_MIN_PROB = 0.25;
export const ALT_MAX_CONF = 0.9;
/** At most this many rows are in the document; the text of the others stays in the transcript (T23.14). */
export const DOM_ROWS_MAX = 3000;
/** The rows taken out of the document at once, while the view is at the bottom. */
export const DOM_ROWS_TRIM = 200;
const TRIM_STEP = 1000; // characters a channel may go over the history length before it is cut (as the desktop)
/**
 * B2, dimming of a closed transmission of a low mean confidence: the rule of `cw_engine::paragraph` (`DIM_BELOW`, `mean_confidence`,
 * `is_dimmed`, `is_closed`), checked against the same vectors (testdata/ui/dim-vectors.json, tools/web/test-dim.mjs). The mean is
 * in f32 as in the program: every sum and the division are rounded with `Math.fround`, and the threshold is the f32 of 0.7.
 */
export const DIM_BELOW = Math.fround(0.7);
/** A pause of exactly this many stream seconds still belongs to the paragraph (`cw_lang::over::PARAGRAPH_GAP_S`). */
export const PARAGRAPH_GAP_S = 3.0;
/** The longest gap between two characters that still belong to one word when dimmed text is pulled back to the start of a word (T48.5; as the program). */
export const WORD_GAP_MAX_S = 2.0;

/** The mean of the confidences (no spaces among them), summed in order in f32; `null` for none. */
export function meanConfidence(confs) {
  if (confs.length === 0) return null;
  let sum = 0;
  for (const c of confs) sum = Math.fround(sum + Math.fround(c));
  return Math.fround(sum / confs.length);
}

/** Whether a paragraph is drawn dimmed: closed, no alarm, and a mean of its RAW confidences strictly below `DIM_BELOW`. */
export function isDimmed(confs, closed, alarm) {
  if (!closed || alarm) return false;
  const mean = meanConfidence(confs);
  return mean !== null && mean < DIM_BELOW;
}

/** Whether a paragraph is closed: a successor, a closed channel, or more than the gap of stream time since its last letter. */
export function isClosed(hasSuccessor, channelClosed, tEnd, now) {
  return hasSuccessor || channelClosed || now - tEnd > PARAGRAPH_GAP_S;
}

/**
 * The mean for the tooltip of the sign of a dimmed transmission (as the program's `dim_mean_text`): two decimals, halves up (computed
 * in f64 from the exact f32 value, as there), never 0.70 (a dimmed transmission has a mean below 0.7, one that rounds up to it shows
 * 0.69). `decimal` is the decimal mark of the language.
 */
export function dimMeanText(mean, decimal = '.') {
  let hundredths = Math.floor(mean * 100 + 0.5);
  if (mean < DIM_BELOW) hundredths = Math.min(hundredths, 69);
  return (hundredths / 100).toFixed(2).replace('.', decimal);
}

/** The marking presets as in the desktop program: [grey below, "?" below (0 = never)]. */
export const MARKING = { off: [0, 0], soft: [0.45, 0.2], strong: [UNCERTAIN_BELOW, UNREADABLE_BELOW] };

/** The preset name for two thresholds, or `custom`. */
export function markingName(uncertain, unreadable) {
  const near = (a, b) => Math.abs(a - b) < 0.005;
  for (const [name, [u, r]] of Object.entries(MARKING)) {
    if (near(uncertain, u) && (name === 'off' ? unreadable <= 0.005 : near(unreadable, r))) return name;
  }
  return 'custom';
}
// Where a paragraph (one transmission) starts and its clock text come from the decoder (the
// `paragraph` event); this file only builds the rows.

export class Transcript {
  constructor(container) {
    this.container = container;
    this.rows = [];
    this.detachedUpTo = 0;
    this.session = 0;
    this.focus = null;
    this.last = new Map(); // channel -> latest row
    this.freq = new Map(); // channel -> Hz
    this.marks = []; // the operator's marks: {t, session, clock, text, count}
    this.cut = new Map(); // channel -> the row that Clear cut in the middle of a transmission (T59.3): its clock and sender go on
    this.onContent = null; // called when the text gains or loses its first or last line (the copy buttons follow it, T59.5)
    this.highlights = []; // the "my callsign" alarms: {channel, t_start, t_end, kind}
    this.altMode = 'inline'; // off | hover | inline
    this.historyChars = 0; // 0 = keep everything; else the oldest rows of a channel go when its text is longer
    this.sinceTrim = 0;
    this.uncertainBelow = UNCERTAIN_BELOW;
    this.unreadableBelow = UNREADABLE_BELOW; // 0 = no "?"
    this.altMinProb = ALT_MIN_PROB;
    this.altMaxConf = ALT_MAX_CONF;
    this.onParagraph = null; // called when a paragraph is added (the page counts the new ones)
    this.onRowDone = null; // called with the new text of a row that is closed (T61.4: what a screen reader is told; the open row changes at every revision)
    this.hideNoise = false; // RTTY: a paragraph of nothing but "?" is not drawn (PC-4)
    this.dimOn = false; // B2: closed transmissions of a low mean confidence are drawn dimmed (the setting is on)
    this.dimApplicable = false; // B2: the receiver is the neural CW decoder in the single-signal mode (rows made now are of it)
    this.dimTip = (mean) => `${mean}`; // the tooltip of the sign of a dimmed row, set by the page (language)
    this.now = 0; // the stream time of the last status message (a pause makes the newest transmission closed)
    this.settled = new Map(); // channel -> "settled up to" stream time (T48.5): the text after it may still change (class `unsettled`)
    this.rollingActive = false; // "revise as it goes" is in force in the running session: a channel without a time yet is dimmed whole
    this.boundary = new Map(); // channel -> the span that carries the thin line before the first dimmed word (class `unsettled-start`)
  }

  /**
   * B2: switches the dimming of closed transmissions whose mean confidence is below 0.7. Only the look changes: the text, the copy,
   * the file, the alarms and the cards keep everything. `on` is the setting, `applicable` whether the receiver is the neural CW
   * decoder in the single-signal mode: nothing is dimmed while it is not, and a row remembers it when it is made, so only a row of the
   * neural decoder is ever judged (a classic or RTTY row stays plain after a switch back to the neural decoder, as the program's `DimScope`). While the dimming is
   * active the rows have the slot for the sign (class `dim-on` of the container), so the text starts at the same place in every row.
   */
  setDim(on, applicable = on) {
    this.dimOn = Boolean(on);
    this.dimApplicable = Boolean(applicable);
    this.container.classList.toggle('dim-on', this.dimOn && this.dimApplicable);
    this.refreshAllDim();
  }

  /**
   * A row is closed: nothing more will change in it (unless a letter comes after a pause that closed it, then it opens again). The text of it
   * that was not told yet goes to `onRowDone` (T61.4), once: the live region of the page does not hear the rows that are redrawn at every
   * correction of the decoder, only the finished ones.
   */
  closeRow(row, tell = true) {
    row.closed = true;
    this.refreshDim(row);
    if (!tell || !this.onRowDone || row.el.hidden) return;
    const text = row.text.trim();
    const told = row.told || 0;
    if (text.length > told) {
      row.told = text.length;
      this.onRowDone(text.slice(told).trim(), row);
    }
  }

  /** The stream time now: the newest transmission of a channel is closed once more than the gap of silence has passed. */
  setNow(t) {
    this.now = t;
    for (const row of this.last.values()) {
      if (!row.closed && isClosed(false, false, row.lastLetter, t)) this.closeRow(row);
    }
  }

  /** The run ended: the rows that are still open are finished, and are told. */
  closeAll() {
    for (const row of this.last.values()) if (!row.closed) this.closeRow(row);
  }

  /** Looks of all rows again (the switch, the language of the tooltip). */
  refreshAllDim() {
    for (const row of this.rows) this.refreshDim(row);
  }

  /** The look of one row by the rule: the class `dim` and the sign in its slot, with the mean in its tooltip. */
  refreshDim(row) {
    const dim = this.dimOn && this.dimApplicable && row.dimScope && isDimmed(row.rawConfs, row.closed, row.alarm);
    row.el.classList.toggle('dim', dim);
    row.dimMark.hidden = !dim;
    if (dim) {
      const tip = this.dimTip(meanConfidence(row.rawConfs));
      row.dimSlot.title = tip;
      row.dimMark.setAttribute('aria-label', tip);
    } else {
      row.dimSlot.removeAttribute('title');
      row.dimMark.removeAttribute('aria-label');
    }
  }

  /** Remembers the frequency of a channel for the label of its rows. */
  setFreq(channel, hz) {
    this.freq.set(channel, hz);
    for (const row of this.rows) {
      if (row.session === this.session && row.channel === channel) {
        row.label.textContent = this.freqText(hz);
        this.markListened(row);
      }
    }
  }

  /** The text of the frequency of a row: set by the page (over an IQ file it is kHz with three decimals, as the program); `Hz` of an audio tone by default. */
  freqText(hz) {
    return `${Math.round(hz)} Hz`;
  }

  /** The tip of the frequency label of the rows (over an IQ file: how a row is picked and what it does); '' = none. */
  setLabelTip(text) {
    this.labelTip = text;
    for (const row of this.rows) row.label.title = text;
  }

  /** The track that is listened to has its radio frequency here (or null): its rows are marked, as the row of the table in the program. */
  setListenedFreq(hz) {
    this.listenedHz = hz;
    for (const row of this.rows) this.markListened(row);
  }

  markListened(row) {
    const hz = this.freq.get(row.channel);
    const on = this.listenedHz !== null && this.listenedHz !== undefined && hz !== undefined && Math.abs(hz - this.listenedHz) < 0.5;
    row.el.classList.toggle('listened', on);
    row.label.setAttribute('aria-pressed', on ? 'true' : 'false');
  }

  newRow(channel, time, clock) {
    this.cut.delete(channel); // a paragraph of its own: nothing is left to continue
    const stick = this.atBottom();
    const el = document.createElement('div');
    el.className = 'row';
    const t = document.createElement('span');
    t.className = 'time';
    t.textContent = clock;
    t.dataset.short = String(clock).slice(0, 5); // HH:MM, shown instead of HH:MM:SS on a narrow screen (style.css)
    const sender = document.createElement('span');
    sender.className = 'sender';
    const label = document.createElement('span');
    label.className = 'chan';
    const hz = this.freq.get(channel);
    label.textContent = hz === undefined ? '' : this.freqText(hz);
    // over an IQ file a click on the frequency picks the track to listen to (T43.8); the label is a button for the keyboard and a
    // screen reader (Enter or Space picks, the up and down arrows go to the label of the row above or below)
    label.setAttribute('role', 'button');
    label.tabIndex = 0;
    if (this.labelTip) label.title = this.labelTip;
    label.addEventListener('click', () => {
      if (this.onChannelClick) this.onChannelClick(channel);
    });
    label.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        if (this.onChannelClick) this.onChannelClick(channel);
      } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        const all = [...this.container.querySelectorAll('.row:not([hidden]) .chan')];
        const next = all[all.indexOf(label) + (e.key === 'ArrowDown' ? 1 : -1)];
        if (next) {
          e.preventDefault();
          next.focus();
        }
      }
    });
    const body = document.createElement('span');
    body.className = 'txt';
    // the slot of the sign of a dimmed transmission: a drawn circle, not a character (it is not selected and copied with the text);
    // it takes room only while the dimming is active (`.dim-on`), in every row, so the text does not move when a row closes
    const dimSlot = document.createElement('span');
    dimSlot.className = 'dim-slot';
    const dimMark = document.createElement('span');
    dimMark.className = 'dim-mark';
    dimMark.setAttribute('role', 'img');
    dimMark.hidden = true;
    dimSlot.append(dimMark);
    el.append(dimSlot, t, sender, label, body);
    this.container.append(el);
    const row = { session: this.session, channel, el, body, label, sender, time, clock, lastTime: time, text: '', chars: [], time_el: t, rawConfs: [], lastLetter: time, closed: false, alarm: false, dimSlot, dimMark, dimScope: this.dimApplicable };
    el.hidden = this.focus !== null && channel !== this.focus;
    this.rows.push(row);
    this.markListened(row);
    // the transmission before it on the channel is closed now (B2)
    const before = this.last.get(channel);
    if (before) this.closeRow(before);
    this.last.set(channel, row);
    this.trimDom(stick);
    if (this.onParagraph && !el.hidden) this.onParagraph(stick);
    if (this.onContent) this.onContent();
    return row;
  }

  /**
   * Keeps at most `DOM_ROWS_MAX` rows in the document: while the view is at the bottom, the oldest `DOM_ROWS_TRIM` of them are
   * taken out in one go (the view stays at the bottom). Their text stays in `this.rows`, so the copy and the download keep all of it.
   */
  trimDom(stick) {
    // the rows before `this.detachedUpTo` are out of the document already; the others are in it (a row only leaves from the top)
    if (!stick || this.rows.length - this.detachedUpTo <= DOM_ROWS_MAX) return;
    let left = DOM_ROWS_TRIM;
    while (this.detachedUpTo < this.rows.length && left > 0) {
      const row = this.rows[this.detachedUpTo++];
      if (row.el.isConnected) {
        row.el.remove();
        left--;
      }
    }
  }

  /**
   * RTTY: a paragraph with nothing but "?" in it (the receiver's noise between two overs) is not drawn; the text of the file, the journal
   * and the copy are not changed (PC-4). Off for CW, where a "?" is what the decoder could not read of a real signal.
   */
  setHideNoise(on) {
    this.hideNoise = Boolean(on);
    for (const row of this.rows) this.refreshNoise(row);
  }

  /** Shows or hides one paragraph by the rule of [setHideNoise]. */
  refreshNoise(row) {
    // "?" only, or one or two characters of a mean confidence below 0.7 (RU5-17, RU6-11; the program's `is_noise`)
    const signs = row.chars.filter((c) => c.shown !== ' ');
    const mean = signs.length ? signs.reduce((a, c) => a + c.conf, 0) / signs.length : 1;
    const noise = row.text.length > 0 && (/^[?\s]*$/.test(row.text) || (signs.length > 0 && signs.length <= 2 && mean < 0.7));
    row.el.classList.toggle('noise', this.hideNoise && noise);
  }

  /** The sender of a paragraph is known (the `sender` event): the label of the ragchew column. */
  setSender(e, meText = 'JA') {
    for (let r = this.rows.length - 1; r >= 0; r--) {
      const row = this.rows[r];
      if (row.session === this.session && row.channel === e.channel && Math.abs(row.time - e.t_start) < 1e-6) {
        row.sender.textContent = e.mine ? meText : e.label;
        row.sender.title = e.label;
        row.sender.classList.toggle('mine', !!e.mine);
        return;
      }
    }
  }

  /**
   * The rest of a transmission that Clear cut (T59.3): a row with the clock, the start time and the sender of the cut one, so that the
   * copy has no line without a time. Null when the channel has no cut row (the caller opens a row of its own).
   */
  continueCut(e) {
    const cut = this.cut.get(e.channel);
    if (!cut) return null;
    const row = this.newRow(e.channel, cut.time, cut.clock);
    row.sender.textContent = cut.senderText;
    row.sender.title = cut.senderTitle;
    row.sender.classList.toggle('mine', cut.mine);
    return row;
  }

  /** The decoder says a transmission starts (the `paragraph` event). */
  startParagraph(e) {
    this.newRow(e.channel, e.t_start, e.clock);
  }

  /** Adds one decoded character (the `char` event of the decoder). */
  addChar(e) {
    const stick = this.atBottom();
    let row = this.last.get(e.channel);
    // a space before the first letter of a paragraph belongs to no paragraph
    if (e.text === ' ' && (!row || row.chars.length === 0)) return;
    if (!row) row = this.continueCut(e) || this.newRow(e.channel, e.time_s, '');
    row.lastTime = e.time_s;
    if (e.text !== ' ') {
      // the raw confidence of the decoder, kept apart from the characters (a revision replaces those and has no confidence)
      row.rawConfs.push(Math.fround(e.conf));
      row.lastLetter = e.time_s;
      row.closed = false; // a letter after a pause that already closed the row (the status time ran ahead of the decoder)
      this.refreshDim(row);
    }
    const unreadable = e.text !== ' ' && e.conf < this.unreadableBelow;
    const shown = unreadable ? '?' : e.text;
    const span = document.createElement('span');
    span.textContent = shown;
    if (unreadable) span.className = 'q';
    else if (e.conf < this.uncertainBelow) span.className = 'u';
    row.body.append(span);
    row.text += shown;
    const entry = { span, time: e.time_s, raw: e.text, shown, conf: e.conf, alt: e.alt, altProb: e.alt_prob, kind: undefined, sup: null };
    row.chars.push(entry);
    // after the push: the newest character counts (it was left out, so that "UV" was judged by "U" alone, RU6-11)
    this.refreshNoise(row);
    this.decorate(entry);
    if (this.settledLimit(e.channel) !== undefined) this.restyle(e.channel, row);
    if (this.historyChars > 0 && ++this.sinceTrim >= 50) {
      this.sinceTrim = 0;
      this.trim(TRIM_STEP);
    }
    if (stick) this.scrollToEnd();
  }

  /**
   * A transmission was revised with context: the characters of the revised stretch are replaced
   * by the context text. Changed characters are underlined and show the raw text under the
   * mouse. Nothing changes when the characters on the page are not exactly the raw text of the
   * revision (the page never guesses). Returns whether the revision was applied.
   */
  applyRevision(rev, tooltip = 'revised') {
    const eps = 1e-6;
    for (let r = this.rows.length - 1; r >= 0; r--) {
      const row = this.rows[r];
      if (row.session !== this.session || row.channel !== rev.channel) continue;
      const idx = [];
      row.chars.forEach((c, i) => {
        if (c.time >= rev.t_start - eps && c.time <= rev.t_end + eps) idx.push(i);
      });
      if (idx.length === 0) continue;
      const first = idx[0];
      const last = idx[idx.length - 1];
      const shown = row.chars.slice(first, last + 1);
      if (shown.map((c) => c.raw).join('') !== rev.raw) return false;
      const parts = diffText(rev.raw, rev.ctx);
      const times = shown.map((c) => c.time);
      const replacement = [];
      let k = 0;
      for (const part of parts) {
        for (const ch of part.text) {
          const span = document.createElement('span');
          span.textContent = ch;
          if (part.was !== null) {
            span.className = 'rev';
            span.title = `${tooltip}: ${part.was === '' ? '∅' : part.was}`;
          }
          const time = times[Math.min(k, times.length - 1)];
          replacement.push({ span, time, raw: ch, shown: ch, revised: true, sup: null });
          k++;
        }
      }
      for (let i = first; i <= last; i++) {
        row.chars[i].span.remove();
        if (row.chars[i].sup) row.chars[i].sup.remove();
      }
      const after = row.chars[last + 1] ? row.chars[last + 1].span : null;
      for (const c of replacement) row.body.insertBefore(c.span, after);
      row.chars.splice(first, last - first + 1, ...replacement);
      row.text = row.chars.map((c) => c.shown).join('');
      this.refreshNoise(row);
      this.placeZoneMarks(row);
      this.applyHighlights();
      // a revised character later than the "settled up to" time stays dimmed: the revision does not settle it (T48.5)
      if (this.settledLimit(rev.channel) !== undefined) this.restyle(rev.channel, row);
      return true;
    }
    return false;
  }

  /**
   * The stream time up to which the text of `channel` is settled (T48.5): the time of its last `settled` event, minus infinity
   * while "revise as it goes" is in force and the channel has none yet (all its text may still change), `undefined` when the
   * option is not in force (the text has its ordinary look).
   */
  settledLimit(channel) {
    const at = this.settled.get(channel);
    if (at !== undefined) return at;
    return this.rollingActive ? -Infinity : undefined;
  }

  /**
   * Gives the characters of one row the look of the settled time of its channel: the class `unsettled` from the first character later
   * than the time on, pulled back to the start of the word when the time falls inside a word (a cut forced in the middle of a word:
   * a half-dimmed word reads as two words). Only the look. Returns whether the row has dimmed text.
   */
  styleRow(row, limit) {
    const cs = row.chars;
    let first = cs.length;
    if (limit !== undefined) {
      while (first > 0 && cs[first - 1].time > limit) first--;
      // a pause is a break between transmissions, not a place inside a word
      while (first > 0 && first < cs.length && cs[first - 1].shown !== ' ' && cs[first].shown !== ' ' && cs[first].time - cs[first - 1].time <= WORD_GAP_MAX_S) first--;
    }
    for (let i = 0; i < cs.length; i++) cs[i].span.classList.toggle('unsettled', i >= first);
    row.unsettledFrom = first;
    return first < cs.length;
  }

  /**
   * The look of the settled time for the newest rows of `channel` (the older ones, whose text is all earlier than a settled row's, are
   * not touched), and the thin line before the first dimmed word of the channel (class `unsettled-start`, a second sign beside the
   * colour; a style, never text, so it is in no copy, file, TNC or spot text). `known` is a row that was just changed.
   */
  restyle(channel, known = null) {
    const limit = this.settledLimit(channel);
    let oldest = null; // the oldest row of the channel that has dimmed text
    for (let r = this.rows.length - 1; r >= 0; r--) {
      const row = this.rows[r];
      if (row.session !== this.session || row.channel !== channel || row.chars.length === 0) continue;
      const before = row.unsettledFrom !== undefined && row.unsettledFrom < row.chars.length;
      const dimmed = this.styleRow(row, limit);
      if (dimmed) oldest = row;
      else if (!before && row !== known) break; // all older text is settled already
    }
    this.markBoundary(channel, limit === undefined ? null : oldest);
  }

  /** Puts the boundary sign on the first non-space dimmed character of `row` (and takes it off where it was); `null` removes it. */
  markBoundary(channel, row) {
    let el = null;
    if (row) {
      const c = row.chars.slice(row.unsettledFrom).find((x) => x.shown !== ' ');
      el = c ? c.span : null;
    }
    const was = this.boundary.get(channel);
    if (was === el) return;
    if (was) was.classList.remove('unsettled-start');
    if (el) {
      el.classList.add('unsettled-start');
      this.boundary.set(channel, el);
    } else {
      this.boundary.delete(channel);
    }
  }

  /**
   * "The text of `channel` up to stream time `t` is settled" (the `settled` event, T48.5): the characters later than `t` are dimmed
   * (class `unsettled`), the ones up to `t` take their ordinary look back. Only the look changes. A channel without such an event
   * (another profile, the option off) is never dimmed. The time never goes back.
   */
  settle(channel, t) {
    const before = this.settled.get(channel);
    this.settled.set(channel, before === undefined ? t : Math.max(before, t));
    this.restyle(channel);
  }

  /** The option is off, or the profile has none: forgets every "settled up to" time and gives the text its ordinary look. */
  clearSettled() {
    this.settled.clear();
    this.boundary.clear();
    for (const el of this.container.querySelectorAll('.unsettled, .unsettled-start')) el.classList.remove('unsettled', 'unsettled-start');
    for (const row of this.rows) row.unsettledFrom = undefined;
  }

  /**
   * "Revise as it goes" is in force in the running session or not (T48.5). In force: a channel that has no `settled` yet is dimmed whole
   * until its first one; the text that is here already (the option was switched on in the middle of a session) keeps its look. Not in
   * force (the option off, another area or receiver, an IQ file, no session): every time is forgotten, so an interrupted or ended session
   * never leaves text dimmed for good.
   */
  setRollingActive(on) {
    const was = this.rollingActive;
    this.rollingActive = on;
    if (!on) {
      // also a time that came after the end (the flush of a stopped session) is forgotten here
      if (was || this.settled.size > 0) this.clearSettled();
      return;
    }
    if (was) return;
    for (const row of this.rows) {
      if (row.session !== this.session || row.chars.length === 0) continue;
      const last = row.chars[row.chars.length - 1].time;
      this.settled.set(row.channel, Math.max(this.settled.get(row.channel) ?? -Infinity, last));
    }
  }

  /**
   * The zone check found a zone that does not fit its sender (the `zone` event): a red warning sign after the last character of the
   * transmission, as in the program (L6-P1). `tip` is the text of the warning for the title. The sign follows the characters when
   * a revision replaces them.
   */
  addZoneMark(e, tip) {
    for (let r = this.rows.length - 1; r >= 0; r--) {
      const row = this.rows[r];
      if (row.session !== this.session || row.channel !== e.channel || row.time > e.t_end + 1e-6) continue;
      const span = document.createElement('span');
      span.className = 'zone-mark';
      span.textContent = ' ⚠';
      span.title = tip;
      (row.zoneMarks ??= []).push({ span, t: e.t_end });
      this.placeZoneMarks(row);
      return true;
    }
    return false;
  }

  /** Puts the zone signs of a row after the last character that is not later than their transmission's end. */
  placeZoneMarks(row) {
    for (const m of row.zoneMarks ?? []) {
      let at = -1;
      row.chars.forEach((c, i) => {
        if (c.time <= m.t + 1e-6) at = i;
      });
      if (at < 0) {
        row.body.prepend(m.span);
        continue;
      }
      const c = row.chars[at];
      (c.sup ?? c.span).after(m.span);
    }
  }

  /**
   * The runner-up reading of one character (T18.5): a solid purple underline with the tooltip
   * "B 58% · 6 37%" in `hover` and `inline` mode; in `inline` mode also a small raised character
   * after it, but only in callsigns, numbers, reports and words still being sent (in plain text the
   * sentence is context enough). A character the context changed has none.
   */
  decorate(c) {
    c.span.classList.remove('alt-mark');
    if (c.span.dataset.altTitle) {
      c.span.title = '';
      delete c.span.dataset.altTitle;
    }
    if (c.sup) {
      c.sup.remove();
      c.sup = null;
    }
    if (this.altMode === 'off' || c.revised || !c.alt || c.raw === ' ') return;
    if (!(c.altProb >= this.altMinProb && c.conf < this.altMaxConf)) return;
    c.span.classList.add('alt-mark');
    c.span.title = `${c.raw} ${Math.round(c.conf * 100)}% · ${c.alt} ${Math.round(c.altProb * 100)}%`;
    c.span.dataset.altTitle = '1';
    const raised = c.kind === undefined || ['call', 'number', 'report'].includes(c.kind);
    if (this.altMode === 'inline' && raised) {
      const sup = document.createElement('span');
      sup.className = 'alt-sup';
      sup.textContent = c.alt;
      c.span.after(sup);
      c.sup = sup;
    }
  }

  /**
   * Keeps about the last `chars` characters of text (whole rows; the newest row of a channel
   * always stays); 0 keeps everything. Applies at once and after every new character.
   */
  setHistory(chars) {
    this.historyChars = Math.max(0, Math.round(Number(chars) || 0));
    this.trim();
  }

  /**
   * The history of each channel (as on the desktop, where it is the characters of a channel): when the
   * text of a channel is longer than the history length by more than `slack` characters, its oldest rows
   * go until it fits; the newest row of a channel always stays.
   */
  trim(slack = 0) {
    if (this.historyChars === 0) return;
    const totals = new Map();
    for (const row of this.rows) totals.set(row.channel, (totals.get(row.channel) || 0) + row.text.length);
    const newest = new Set(this.last.values());
    const over = new Set([...totals].filter(([, n]) => n > this.historyChars + slack).map(([channel]) => channel));
    const gone = new Set();
    for (const row of this.rows) {
      if (!over.has(row.channel) || newest.has(row)) continue;
      const total = totals.get(row.channel);
      if (total <= this.historyChars) continue;
      totals.set(row.channel, total - row.text.length);
      row.el.remove();
      gone.add(row);
    }
    if (gone.size > 0) {
      this.rows = this.rows.filter((row) => !gone.has(row));
      this.detachedUpTo = 0;
    }
  }

  /**
   * Sets the thresholds of the marks (the same two as on the desktop: grey below `uncertain`,
   * `?` below `unreadable`, 0 = never) and of the runner-up readings; the text already shown follows.
   */
  setThresholds({ uncertain = this.uncertainBelow, unreadable = this.unreadableBelow, altMin = this.altMinProb, altMax = this.altMaxConf } = {}) {
    this.uncertainBelow = uncertain;
    this.unreadableBelow = Math.min(unreadable, uncertain);
    this.altMinProb = altMin;
    this.altMaxConf = altMax;
    for (const row of this.rows) {
      for (const c of row.chars) {
        if (c.conf === undefined || c.revised) continue;
        const unreadableNow = c.raw !== ' ' && c.conf < this.unreadableBelow;
        c.shown = unreadableNow ? '?' : c.raw;
        c.span.textContent = c.shown;
        c.span.classList.toggle('q', unreadableNow);
        c.span.classList.toggle('u', !unreadableNow && c.conf < this.uncertainBelow);
        this.decorate(c);
      }
      row.text = row.chars.map((c) => c.shown).join('');
      this.refreshNoise(row);
    }
  }

  /** Switches the runner-up readings (`off`, `hover`, `inline`) for all text. */
  setAltMode(mode) {
    this.altMode = ['off', 'hover', 'inline'].includes(mode) ? mode : 'inline';
    for (const row of this.rows) for (const c of row.chars) this.decorate(c);
  }

  /**
   * Finished words with their kind (the `words` event): the characters of each word get the class
   * `k-<kind>`, a callsign also `data-call` (a click copies it). Confidence has priority: the
   * styles of grey and `?` characters win over the colours of the kind.
   */
  applyWords(words, callTip = '') {
    const eps = 1e-6;
    for (const w of words) {
      for (let r = this.rows.length - 1; r >= 0; r--) {
        const row = this.rows[r];
        if (row.session !== this.session || row.channel !== w.channel) continue;
        const hit = row.chars.filter((c) => c.raw !== ' ' && c.time >= w.t_start - eps && c.time <= w.t_end + eps);
        if (hit.length === 0) continue;
        for (const c of hit) {
          c.span.className = c.span.className.replace(/\bk-\w+/g, '').trim();
          c.span.classList.add(`k-${w.kind}`);
          c.kind = w.kind;
          this.decorate(c);
          if (w.kind === 'call') {
            c.span.dataset.call = w.text;
            if (!c.span.title) c.span.title = callTip;
          } else {
            delete c.span.dataset.call;
          }
        }
        break;
      }
    }
  }

  /**
   * Marks the characters of an alarm: an exact one gets the background of the own callsign, the
   * others an underline. The highlight is remembered, so it also marks the characters a later
   * context revision puts in their place.
   */
  addHighlight(h) {
    this.highlights.push({ ...h, session: this.session });
    if (this.highlights.length > 200) this.highlights.shift();
    this.applyHighlights();
  }

  applyHighlights() {
    const eps = 1e-6;
    for (const row of this.rows) {
      let alarm = false;
      for (const c of row.chars) {
        let kind = null;
        // a space is never part of a callsign: the space the decoder adds after a long pause
        // carries the time of the character that follows it and would be highlighted with it
        for (const h of c.raw === ' ' ? [] : this.highlights) {
          if (h.session !== row.session || h.channel !== row.channel || c.time < h.t_start - eps || c.time > h.t_end + eps) continue;
          if (kind !== 'exact') kind = h.kind === 'exact' ? 'exact' : (kind ?? h.kind);
        }
        c.span.classList.toggle('mc-exact', kind === 'exact');
        c.span.classList.toggle('mc-soft', kind !== null && kind !== 'exact');
        if (kind !== null) alarm = true;
      }
      // a transmission with an alarm is never dimmed (B2)
      if (row.alarm !== alarm) {
        row.alarm = alarm;
        this.refreshDim(row);
      }
    }
  }

  /** Scrolls the row that holds stream time `t` of `channel` into view; false when none does. */
  scrollToTime(channel, t) {
    for (let r = this.rows.length - 1; r >= 0; r--) {
      const row = this.rows[r];
      if (row.channel !== channel || row.chars.length === 0) continue;
      if (row.chars[0].time - 1 <= t && t <= row.chars[row.chars.length - 1].time + 1) {
        const c = this.container;
        c.scrollTop = Math.max(0, row.el.offsetTop - c.offsetTop - (c.clientHeight - row.el.offsetHeight) / 2);
        return true;
      }
    }
    return false;
  }

  beginSession() {
    this.session++;
    // the rows of the session that ended were told when it ended (`closeAll`): no announcement of a new session
    for (const row of this.last.values()) this.closeRow(row, false);
    this.last.clear();
    this.cut.clear(); // the channels of the new session are other ones
    this.freq.clear();
    this.clearSettled(); // the text of the ended session is final, and the channels of the new session are other ones
    this.filterChannel(null);
  }

  filterChannel(channel) {
    this.focus = channel;
    for (const row of this.rows) {
      row.el.hidden = channel !== null && (row.session !== this.session || row.channel !== channel);
    }
  }

  /** A channel was closed: the next text on it starts a new row. */
  closeChannel(channel) {
    const row = this.last.get(channel);
    if (row) this.closeRow(row);
    this.last.delete(channel);
    this.cut.delete(channel);
  }

  atBottom() {
    const c = this.container;
    return c.scrollHeight - c.scrollTop - c.clientHeight < 40;
  }

  scrollToEnd() {
    this.container.scrollTop = this.container.scrollHeight;
  }

  /** Marks closer than this (stream seconds, one session) are one line with a count (T59.5). */
  static MARK_MERGE_S = 2;

  /**
   * The operator marked the present moment as decoded wrongly (Ctrl+B): a line in the text and in the copy. A plain mark (`mergeable`: no
   * text typed in the window) within `MARK_MERGE_S` of a plain one before it (same session) is not a new line: that line gets a count
   * ("x3"); a mark with typed text is always a line of its own. The session journal still has every mark (T59.5). The mark carries its session, which orders it after the rows of earlier sessions (T59.1).
   */
  addMark(mark) {
    mark.session = this.session;
    // a divider between two receivers stays where it was put: after the row that was the newest then
    if (mark.divider) mark.after = this.rows[this.rows.length - 1] || null;
    else {
      const prev = [...this.marks].reverse().find((m) => !m.divider);
      if (mark.mergeable && prev?.mergeable && prev.session === mark.session && prev.el?.isConnected && Math.abs(mark.t - prev.t) <= Transcript.MARK_MERGE_S) {
        prev.count = (prev.count || 1) + 1;
        prev.el.textContent = `${prev.text} \u00d7${prev.count}`;
        return;
      }
    }
    mark.count = 1;
    this.marks.push(mark);
    const stick = this.atBottom();
    const el = document.createElement('div');
    el.className = mark.divider ? 'divider-line' : 'mark-line';
    el.textContent = mark.text;
    this.container.append(el);
    mark.el = el;
    if (stick) this.scrollToEnd();
    if (this.onContent) this.onContent();
  }

  /** The line of a mark as the copy has it ("... x3" when repeated marks were merged). */
  markLine(m) {
    return m.count > 1 ? `${m.text} \u00d7${m.count}` : m.text;
  }

  /** The whole text with times, one row per line (what "Copy all" and the download give). */
  plainText({ clock = true } = {}) {
    const items = this.rows.map((r) => {
      const hz = r.label.textContent;
      const where = hz ? ` ${hz}` : '';
      // a row that has no clock (nothing to continue from) starts with its text, not with a space
      const head = `${r.clock}${where}`.trim();
      const text = r.text.trim();
      return { s: r.session, t: r.time, row: r, line: clock && head ? `${head}  ${text}` : text };
    });
    // a mark goes after the last paragraph that started before it; the order is (session, stream time), because the stream time of
    // every session starts at 0 (T59.1: the earlier sessions come first, as on the screen)
    const before = (a, m) => a.s > m.session || (a.s === m.session && a.t > m.t);
    for (const m of this.marks.filter((x) => !x.divider)) {
      let at = items.length;
      while (at > 0 && before(items[at - 1], m)) at--;
      items.splice(at, 0, { s: m.session, t: m.t, line: this.markLine(m) });
    }
    // a divider goes after the row that was the newest when it was made (the start when that row is gone)
    for (const m of this.marks.filter((x) => x.divider)) {
      const index = m.after ? this.rows.indexOf(m.after) : -1;
      const row = index >= 0 ? items.findIndex((i) => i.row === this.rows[index]) : -1;
      items.splice(row + 1, 0, { s: m.session, t: m.t, line: m.text });
    }
    // no line ends with spaces (the CR and LF of RTTY are spaces in the row): the copy and the .txt are clean
    return items.map((i) => i.line.replace(/[ \t]+$/u, '')).join('\n');
  }

  /** The start time of the newest row (0 when there is none): a divider goes after it in the copy. */
  lastTime() {
    return this.rows.length ? this.rows[this.rows.length - 1].time : 0;
  }

  isEmpty() {
    return this.rows.length === 0;
  }

  /** Empties the text; returns what was taken away, for `restore` ("Undo" after Clear). */
  clear() {
    const taken = { nodes: [...this.container.childNodes], rows: this.rows, highlights: this.highlights, marks: this.marks };
    this.container.replaceChildren();
    // the row that was open is closed with the text (no letter will come to it), so it is judged when it comes back with `restore`
    this.cut.clear();
    for (const [channel, row] of this.last) {
      row.closed = true;
      this.refreshDim(row);
      // the rest of this transmission, when it comes after the Clear, goes to a row that has its time and sender (T59.3)
      this.cut.set(channel, { time: row.time, clock: row.clock, senderText: row.sender.textContent, senderTitle: row.sender.title, mine: row.sender.classList.contains('mine') });
    }
    this.rows = [];
    this.detachedUpTo = 0;
    this.last.clear();
    this.highlights = [];
    this.marks = [];
    if (this.onContent) this.onContent();
    return taken;
  }

  /** Takes back a `clear`: the old text comes back above what was decoded since. */
  restore(taken) {
    this.container.prepend(...taken.nodes);
    this.rows = [...taken.rows, ...this.rows];
    this.detachedUpTo = 0;
    this.highlights = [...taken.highlights, ...this.highlights];
    this.marks = [...taken.marks, ...this.marks];
    if (this.onContent) this.onContent();
  }

  /** Whether there is anything to copy or download: a row or a mark (what `plainText` would give is not empty). */
  hasText() {
    return this.rows.length > 0 || this.marks.length > 0;
  }
}

/**
 * Character-level difference of `raw` and `ctx` (longest common subsequence). Returns the text of
 * `ctx` as parts: unchanged parts have `was === null`, changed parts carry what the raw text had
 * there (`''` for an insertion). Deleted raw characters are reported on the next kept part.
 */
export function diffText(raw, ctx) {
  const a = [...raw];
  const b = [...ctx];
  const n = a.length;
  const m = b.length;
  const lcs = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1));
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      lcs[i][j] = a[i] === b[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
    }
  }
  const parts = [];
  let same = '';
  let ins = '';
  let del = '';
  const flush = () => {
    if (same) parts.push({ text: same, was: null });
    if (ins || del) parts.push({ text: ins, was: del });
    same = '';
    ins = '';
    del = '';
  };
  let i = 0;
  let j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && a[i] === b[j]) {
      if (ins || del) flush();
      same += b[j];
      i++;
      j++;
    } else if (i < n && (j === m || lcs[i + 1][j] >= lcs[i][j + 1])) {
      if (same) flush();
      del += a[i];
      i++;
    } else {
      if (same) flush();
      ins += b[j];
      j++;
    }
  }
  flush();
  return parts;
}
