// The decoded text: rows (one per transmission and channel), characters coloured by confidence.
import { lineStarts, reportSpaces } from './lines.js';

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
/**
 * The text of all channels together is at most about so many characters (T67.35): the history length is that of one channel, and a contest of two days
 * opens thousands of them. Beyond it the channels that closed first are forgotten (the program forgets a closed channel after an hour). A full band writes
 * some 100,000 an hour.
 */
export const ALL_CHARS_MAX = 300000;
/** A closed channel without any text is remembered this long (stream seconds; `KEEP_CLOSED_S` of the program). */
export const KEEP_CLOSED_S = 3600;
const TRIM_STEP = 1000; // characters a channel may go over the history length before it is cut (as the desktop)
/**
 * B2, dimming of a closed transmission of a low mean confidence: the rule of `cw_engine::paragraph` (`DIM_BELOW`, `mean_confidence`,
 * `is_dimmed`, `is_closed`), checked against the same vectors (testdata/ui/dim-vectors.json, tools/web/test-dim.mjs). The mean is
 * in f32 as in the program: every sum and the division are rounded with `Math.fround`, and the threshold is the f32 of 0.7.
 */
export const DIM_BELOW = Math.fround(0.7);
/** A pause of exactly this many stream seconds still belongs to the paragraph (`cw_lang::over::PARAGRAPH_GAP_S`). */
export const PARAGRAPH_GAP_S = 3.0;

/** A reader who comes back to less than this many pixels from the end goes on with the newest text. */
const BACK_PX = 40;

/** What a screen reader is told of a row that is still open (T67.38p): a word is over for this many seconds (the first corrections have come) ... */
export const TELL_AFTER_S = 3.0;
/** ... and it ends an over or an exchange, or the oldest text that was not told waits for longer than this. */
export const TELL_WAIT_S = 15.0;
const OVER_ENDS = new Set(['TU', 'TEST', 'QRZ', 'QRZ?', 'K', 'KN', 'BK', 'AR', 'SK', '<AR>', '<KN>', '<BK>', '<SK>']);

/**
 * The characters of a row that a screen reader was not told, whole words apart: a word that was told and then got a corrected letter is not told again,
 * a word put in between two told ones is.
 */
export function untold(chars) {
  const rest = [];
  let apart = false; // told text lies between
  for (let i = 0; i < chars.length; ) {
    let end = i;
    while (end < chars.length && chars[end].raw !== ' ') end++;
    const word = chars.slice(i, end);
    const told = word.filter((c) => c.told).length;
    for (const c of word) {
      if (c.told || (c.revised && 2 * told >= word.length)) {
        apart = true;
        continue;
      }
      if (apart && rest.length > 0 && rest[rest.length - 1].raw !== ' ') rest.push({ raw: ' ', shown: ' ', time: c.time });
      apart = false;
      rest.push(c);
    }
    if (end < chars.length && !chars[end].told) rest.push(chars[end]);
    i = end + 1;
  }
  return rest;
}

/**
 * How many of the characters `chars` (`{ raw, shown, time }`, the ones not told yet) are finished at the stream time `now`: up to the last word that
 * ends an over ("TEST" of "CQ TEST" does not), or up to the last whole word when the first one has waited too long. 0 when there is nothing to tell.
 */
export function finishedPart(chars, now) {
  let [word, before, end, whole, over] = ['', '', 0, 0, 0];
  for (let i = 0; i < chars.length; i++) {
    if (chars[i].raw !== ' ') {
      word += chars[i].shown;
      end = chars[i].time;
      continue;
    }
    if (word === '') continue;
    if (now - end < TELL_AFTER_S) break;
    whole = i + 1;
    if (OVER_ENDS.has(word) && !(word === 'TEST' && before === 'CQ')) over = i + 1;
    [before, word] = [word, ''];
  }
  const first = chars.find((c) => c.raw !== ' ');
  return first && now - first.time > TELL_WAIT_S ? whole : over;
}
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

/** The characters of a text as the decoder sends them: a prosign (`<SK>`) is one. */
export function signsOf(text) {
  return text.match(/<[A-Z]+>|[^]/gu) ?? [];
}

/**
 * The sign inside a line where a second opinion took a whole text away (T67.7). (`∅` stood there first: an operator writes a zero like that.) A
 * paragraph of which nothing else is left has a word instead (`drawSign`).
 */
export const GONE_SIGN = '…';
/** The longest line of the tip of a second opinion, characters, and at most this many raw texts in the tip of the sign of a gone text (as the program). */
export const TIP_LINE_CHARS = 72;
export const GONE_LINES = 6;

/** The tip of a character that a revision of the context put in, with `words` before it: what stood there before. */
function revisedTip(texts, was, words = texts.revised) {
  return `${words}: ${was === '' ? texts.nothing : was}`;
}

/** The line of a tip that tells what the network read, `raw(text)` of the language of the page around it. */
export function rawLine(texts, was) {
  const all = [...(was === '' ? texts.nothing : was)];
  return texts.raw(all.length > TIP_LINE_CHARS ? `${all.slice(0, TIP_LINE_CHARS).join('')}…` : all.join(''));
}

/** The tip of a character that a second opinion underlined: its name, then the raw words that stood there (as the program's `SecondMark::Word`). */
export function secondTip(texts, was) {
  return `${texts.second}\n${rawLine(texts, was)}`;
}

/**
 * The tip that a revision gives the character `c`, `null` when none: that of a callsign which a second opinion changed is on all its letters
 * (`callWas`) and says that a click copies it, as in the program.
 */
function charTip(texts, c) {
  if (c.callWas !== undefined) return `${secondTip(texts, c.callWas)}\n${texts.call}`;
  if (c.was === undefined) return null;
  return c.second ? secondTip(texts, c.was) : revisedTip(texts, c.was);
}

/**
 * The sign of the text `raw` that a second opinion took away, at the time `t` of its first letter, `end` that of its last one (`drawSign` writes it).
 * It is no character: not in the text of the row, the copy, the file or a selection.
 */
function goneSign(t, end, raw) {
  const el = document.createElement('span');
  el.className = 'gone';
  el.setAttribute('role', 'img');
  return { el, t, end, raws: [raw], told: [] };
}

/** The tip of the sign of the gone texts `raws` (as the program's `SecondMark::Gone`): the newest ones, a line each. */
function goneTip(texts, raws) {
  const lines = raws.slice(-GONE_LINES).map((raw) => rawLine(texts, raw));
  return [texts.nobody, ...(raws.length > GONE_LINES ? ['…'] : []), ...lines].join('\n');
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
    this.closed = new Map(); // closed channel of this session -> when (stream time), the oldest first
    this.onForget = null; // called with the channels that are forgotten (the page has them in its choice)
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
    this.texts = { call: '', me: 'moje', revised: 'revised', second: 'second opinion', nobody: 'nobody was sending', noise: 'noise', nothing: 'nothing', raw: (text) => `raw: ${text}`, zone: () => '', mark: (clock) => clock }; // the texts of the page in the rows, see setTexts
    this.now = 0; // the stream time of the last status message (a pause makes the newest transmission closed)
    this.settled = new Map(); // channel -> "settled up to" stream time (T48.5): the text after it may still change (class `unsettled`)
    this.rollingActive = false; // "revise as it goes" is in force in the running session: a channel without a time yet is dimmed whole
    this.boundary = new Map(); // channel -> the span that carries the thin line before the first dimmed word (class `unsettled-start`)
    // the view that stood at the newest text stays there when the field gets another size or the text over the end another height (T67.38p)
    this.ownTop = 0; // where the field stood at the end
    this.seenTop = 0; // where it was seen last
    this.wasHidden = false;
    this.follow(true);
    container.addEventListener('scroll', () => this.noteScroll(), { passive: true });
    if (typeof ResizeObserver !== 'undefined') new ResizeObserver(() => this.keepEnd()).observe(container);
    // the size of the letters (on the root), the times, the senders and the frequencies of the rows (classes)
    if (typeof MutationObserver !== 'undefined') {
      const look = new MutationObserver(() => this.keepEnd());
      look.observe(container, { attributes: true, attributeFilter: ['class'] });
      look.observe(container.ownerDocument.documentElement, { attributes: true, attributeFilter: ['style'] });
    }
  }

  /** Whether the view goes with the newest text. While it does the browser does not hold an older row in its place, so every move but ours is the reader's. */
  follow(on) {
    this.following = on;
    this.container.style.overflowAnchor = on ? 'none' : '';
  }

  /**
   * Looks where the field stands now. From the end any move up of more than 1 px is the reader's; the view follows again when it comes back to less than
   * `BACK_PX` from the end. A hidden field (another area, the small bar) has no place: it keeps what it was, and goes to the end when it is shown again.
   */
  noteScroll() {
    const c = this.container;
    if (c.clientHeight === 0) {
      this.wasHidden = true;
      return;
    }
    const top = c.scrollTop;
    if (this.wasHidden) {
      this.wasHidden = false;
      if (this.following) this.scrollToEnd();
      else this.seenTop = top;
      return;
    }
    const left = c.scrollHeight - top - c.clientHeight;
    if (this.following) {
      const moved = top - this.ownTop;
      if (Math.abs(moved) <= 1) return; // (at that place more text may have come since)
      if (left <= 1 || (moved > 0 && left < BACK_PX)) this.ownTop = top; // the text got shorter, or the field higher
      else this.follow(false);
    } else if (left <= 1 || (left < BACK_PX && top > this.seenTop)) {
      this.follow(true);
      this.ownTop = top;
    }
    this.seenTop = top;
  }

  /** The text may have another height: a view that stood at its end goes there again. Not when the reader has just moved it (the event comes later). */
  keepEnd() {
    if (this.atBottom()) this.scrollToEnd();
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
   * correction of the decoder, only what is finished (`tellFinished` does the same for the finished overs of an open row).
   */
  closeRow(row, tell = true) {
    row.closed = true;
    this.placeLines(row);
    this.refreshDim(row);
    if (tell) this.tell(row, (rest) => rest.length);
  }

  /** The finished overs of a row that is still open are told: on a busy frequency a row can stay open for minutes (T67.38p). */
  tellFinished(row) {
    this.tell(row, (rest) => finishedPart(rest, this.now));
  }

  /** Tells the first `count(rest)` of the characters that were not told yet, and marks them (the mark goes on to what a correction makes of them). */
  tell(row, count) {
    if (!this.onRowDone || row.el.hidden) return;
    const rest = untold(row.chars);
    const part = rest.slice(0, count(rest));
    for (const c of part) c.told = true;
    const text = part.map((c) => c.shown).join('').trim();
    if (text !== '') this.onRowDone(text, row);
  }

  /** The stream time now: the newest transmission of a channel is closed once more than the gap of silence has passed. */
  setNow(t) {
    this.now = t;
    for (const row of this.last.values()) {
      if (row.closed) continue;
      if (isClosed(false, false, row.lastLetter, t)) this.closeRow(row);
      else this.tellFinished(row);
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
    // (a paragraph of which nothing to read is left is no doubtful transmission: nobody was sending)
    const dim = this.dimOn && this.dimApplicable && row.dimScope && !row.emptied && isDimmed(row.rawConfs, row.closed, row.alarm);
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
        row.hz = hz;
        row.label.textContent = this.freqText(hz);
        this.markListened(row);
      }
    }
  }

  /** The text of the frequency of a row: set by the page (over an IQ file it is kHz with three decimals, as the program); `Hz` of an audio tone by default. */
  freqText(hz) {
    return `${Math.round(hz)} Hz`;
  }

  /**
   * The texts that the rows take from the page, in its language: `call` the tip of a callsign, `me` the label of the own transmissions, `revised` the
   * words before what a revision changed, `second` the first line of the tip of what a second opinion changed, `nobody` that of the sign of a text it took away, `noise` the word that stands for a paragraph
   * whose whole text went, `raw(text)` the line of these tips with what the network read, `nothing` when it was nothing, `zone(warning)` the tip of the sign of a zone warning, `mark(clock)` the line of a mark of the operator.
   * What is on the page gets them too, as in the program, which draws every row in the language of now (a divider keeps its text, there too).
   */
  setTexts(texts) {
    const old = this.texts;
    this.texts = texts;
    this.relabel(this.rows, this.marks, old);
    this.keepEnd();
  }

  /** Gives `rows` and `marks`, which have the texts `old`, the texts of now; the frequencies over an IQ file get the decimal mark of the language. */
  relabel(rows, marks, old) {
    const { texts } = this;
    for (const row of rows) {
      if (row.hz !== undefined) row.label.textContent = this.freqText(row.hz);
      if (row.sender.classList.contains('mine')) row.sender.textContent = texts.me;
      for (const m of row.zoneMarks ?? []) m.span.title = texts.zone(m.warning);
      for (const c of row.chars) {
        const tip = charTip(texts, c);
        if (tip !== null) c.span.title = tip;
        else if (old.call !== '' && c.span.title === old.call) c.span.title = texts.call;
      }
      for (const s of row.signs ?? []) this.drawSign(row, s);
    }
    for (const m of marks) {
      if (m.ownText) continue;
      m.text = texts.mark(m.clock);
      m.el.textContent = this.markLine(m);
    }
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
    const row = { session: this.session, channel, el, body, label, hz, sender, time, clock, lastTime: time, text: '', chars: [], time_el: t, rawConfs: [], lastLetter: time, closed: false, alarm: false, dimSlot, dimMark, dimScope: this.dimApplicable };
    el.hidden = this.focus !== null && channel !== this.focus;
    this.closed.delete(channel); // it writes, so it is open (`forgetClosed` may have taken it for a closed one after Clear and Undo)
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
    // the rows before `this.detachedUpTo` are out of the document already. Of the others some may be too (the count starts again at 0 when rows are
    // forgotten or come back), so each is asked: counted as shown, 200 rows that can be seen would go at every new one (T67.35)
    if (!stick || this.rows.length - this.detachedUpTo <= DOM_ROWS_MAX) return;
    // (an emptied paragraph that another row stands for takes no room: it counts for nothing)
    if (this.rows.slice(this.detachedUpTo).filter((row) => !row.lead && row.el.isConnected).length <= DOM_ROWS_MAX) return;
    let left = DOM_ROWS_TRIM;
    let lost = false;
    while (this.detachedUpTo < this.rows.length && left > 0) {
      const row = this.rows[this.detachedUpTo++];
      if (row.el.isConnected) {
        row.el.remove();
        lost ||= row.emptied === true;
        if (!row.lead) left--;
      }
    }
    if (lost) this.joinEmptied(); // the row that stood for the ones after it may be out
  }

  /**
   * RTTY: a paragraph with nothing but "?" in it (the receiver's noise between two overs) is not drawn; the text of the file, the journal
   * and the copy are not changed (PC-4). Off for CW, where a "?" is what the decoder could not read of a real signal.
   */
  setHideNoise(on) {
    this.hideNoise = Boolean(on);
    for (const row of this.rows) this.refreshNoise(row);
    this.keepEnd();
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
  setSender(e, meText = this.texts.me) {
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
    row.sender.textContent = cut.mine ? this.texts.me : cut.senderText;
    row.sender.title = cut.senderTitle;
    row.sender.classList.toggle('mine', cut.mine);
    return row;
  }

  /** The decoder says a transmission starts (the `paragraph` event). */
  startParagraph(e) {
    this.newRow(e.channel, e.t_start, e.clock);
  }

  /** Gives a character the look of its confidence: `?` (`q`) for one that could not be read, grey (`u`) for one the decoder is not sure of. */
  showConfidence(c) {
    const unreadable = c.raw !== ' ' && c.conf < this.unreadableBelow;
    c.shown = unreadable ? '?' : c.raw;
    c.span.textContent = c.shown;
    c.span.classList.toggle('q', unreadable);
    c.span.classList.toggle('u', !unreadable && c.conf < this.uncertainBelow);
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
    // `rcs`: the places in `row.rawConfs` of the raw letters this character stands for (a revision keeps them, so that a later second opinion can count them)
    const entry = { span: document.createElement('span'), time: e.time_s, raw: e.text, conf: e.conf, alt: e.alt, altProb: e.alt_prob, kind: undefined, sup: null, rcs: e.text === ' ' ? [] : [row.rawConfs.length - 1] };
    this.showConfidence(entry);
    row.body.append(entry.span);
    row.text += entry.shown;
    row.chars.push(entry);
    if (row.gaps) this.placeBorders(row);
    this.giveRoom(row);
    this.showEmptied(row);
    this.placeLines(row);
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

  /** Whether the channel of a revision has a character before it on the page. */
  hasTextBefore(rev) {
    return this.rows.some((r) => r.session === this.session && r.channel === rev.channel && r.chars.some((c) => c.time < rev.t_start - 1e-6));
  }

  /**
   * A transmission was revised with context: the characters of the revised stretch are replaced
   * by the context text. Changed characters are underlined and show the raw text under the
   * mouse; they are certain, the others keep their confidence (as the program's `display_chars_timed`
   * and the letters of the waterfall). Nothing changes when the characters on the page are not exactly
   * the raw text of the revision (the page never guesses). Returns whether the revision was applied.
   * A revision of the second opinion (`rev.second`, T67.7): every character of it is certain, also one that it left as it was (two decoders
   * agree on it); what is underlined and what the tip tells is the rule of [secondMarks]. An empty text takes the characters away and
   * leaves a sign in their place, which is in no copy: a row left with nothing but the sign has no line in the copy and the file.
   */
  applyRevision(rev, tooltip = this.texts.revised) {
    const second = rev.second === true;
    const marks = second ? secondMarks(rev.raw, rev.ctx) : null;
    const eps = 1e-6;
    this.revisedAt = null; // where the words of this revision go (`applyRevisedWords`); none when it is refused
    for (let r = this.rows.length - 1; r >= 0; r--) {
      const row = this.rows[r];
      if (row.session !== this.session || row.channel !== rev.channel) continue;
      const idx = [];
      row.chars.forEach((c, i) => {
        if (c.time >= rev.t_start - eps && c.time <= rev.t_end + eps) idx.push(i);
      });
      // a raw text without a letter: its characters were all dropped, as the end of a run of T (T67.33e). The new text comes where they were, as long as
      // something before it is there (it was not cleared; as `AppliedRevision::place` of the program)
      const none = rev.raw === '';
      if (none ? row.time > rev.t_start + eps || !this.hasTextBefore(rev) : idx.length === 0) continue;
      const first = none ? row.chars.filter((c) => c.time < rev.t_start - eps).length : idx[0];
      const last = none ? first - 1 : idx[idx.length - 1];
      // the row has no space before its first letter (`addChar`), the revision may have one: it counts, with the time of that letter
      const dropped = first === 0 && rev.raw.startsWith(' ') && row.chars[0].raw !== ' ';
      const old = row.chars.slice(first, last + 1);
      if (dropped) old.unshift({ raw: ' ', time: old[0].time, conf: 1, rcs: [] });
      if (old.map((c) => c.raw).join('') !== rev.raw) return false;
      row.touched = true; // the copy has single spaces in it, see plainText
      // only spaces are added (T67.23): nothing is said about the letters, which stay as they are (`only_spaces` of the program)
      const added = second ? null : addedSpaces(rev.raw, rev.ctx);
      if (added) {
        for (const at of added.reverse()) {
          // no row begins with a space
          if (at === 0 && first === 0) continue;
          const space = { span: document.createElement('span'), time: old[Math.max(at - 1, 0)]?.time ?? rev.t_start, raw: ' ', conf: 1, sup: null, rcs: [] };
          this.showConfidence(space);
          const i = first + at - (dropped ? 1 : 0);
          row.body.insertBefore(space.span, row.chars[i]?.span ?? null);
          row.chars.splice(i, 0, space);
        }
        row.text = row.chars.map((c) => c.shown).join('');
        if (row.gaps) this.placeBorders(row);
        this.placeSigns(row);
        this.placeZoneMarks(row);
        this.applyHighlights();
        if (this.settledLimit(rev.channel) !== undefined) this.restyle(rev.channel, row);
        this.placeLines(row);
        this.revisedAt = { row, first, dropped: dropped || (first === 0 && rev.ctx.startsWith(' ')) ? 1 : 0 };
        return true;
      }
      const replacement = [];
      let sign = 0; // of the new text
      let from = 0; // of the old characters
      for (const part of diffText(rev.raw, rev.ctx)) {
        const gone = part.was === null ? 0 : signsOf(part.was).length;
        const own = part.was === null ? null : old.slice(from, from + gone).flatMap((c) => c.rcs ?? []);
        let n = 0; // of this part
        for (const raw of signsOf(part.text)) {
          // the time of the raw character it stands for: its own, the one it replaces (the last of them when there are more), or the one before it
          const at = part.was === null ? from : gone > 0 ? from + Math.min(n, gone - 1) : Math.max(from - 1, 0);
          const kept = part.was === null ? old[from].conf : 1;
          const was = second ? marks[sign] : part.was; // what stood there, null for a character that is drawn as it is
          const entry = { span: document.createElement('span'), time: old[at]?.time ?? rev.t_start, raw, conf: second ? 1 : kept, revised: true, was: was ?? undefined, second: second && was !== null, sup: null, rcs: part.was === null ? old[from].rcs ?? [] : n === 0 ? own : [], told: (part.was === null || n < gone) && old[at]?.told === true };
          if (part.was === null) from++;
          n++;
          sign++;
          this.showConfidence(entry);
          if (was !== null) {
            // a space has no line under it (as the program)
            if (raw !== ' ') entry.span.classList.add('rev');
            entry.span.title = second ? secondTip(this.texts, was) : revisedTip(this.texts, was, tooltip);
          }
          // no row begins with a space
          if (!(first === 0 && replacement.length === 0 && raw === ' ')) replacement.push(entry);
        }
        if (part.was !== null) from += gone;
      }
      // the second opinion read these letters from the sound: the raw letters it replaced count as sure for the dimming of the transmission (B2)
      if (second) for (const c of old) for (const i of c.rcs ?? []) row.rawConfs[i] = 1;
      for (let i = first; i <= last; i++) {
        row.chars[i].span.remove();
        if (row.chars[i].sup) row.chars[i].sup.remove();
      }
      const after = row.chars[last + 1] ? row.chars[last + 1].span : null;
      for (const c of replacement) row.body.insertBefore(c.span, after);
      row.chars.splice(first, last - first + 1, ...replacement);
      row.text = row.chars.map((c) => c.shown).join('');
      if (rev.raw.trim() !== '' && rev.ctx.trim() === '') {
        row.gaps = [...(row.gaps ?? []), rev.t_start];
        // the sign stands where the first letter stood, after the space before it
        const letter = old.find((c) => c.raw !== ' ')?.time ?? rev.t_start;
        if (second) row.signs = [...(row.signs ?? []), goneSign(letter, rev.t_end, rev.raw.trim())];
      }
      if (row.gaps) this.placeBorders(row);
      this.placeSigns(row);
      this.showEmptied(row);
      this.refreshNoise(row);
      this.placeZoneMarks(row);
      this.applyHighlights();
      if (second) this.refreshDim(row);
      // a revised character later than the "settled up to" time stays dimmed: the revision does not settle it (T48.5)
      if (this.settledLimit(rev.channel) !== undefined) this.restyle(rev.channel, row);
      this.placeLines(row);
      this.revisedAt = { row, first, dropped: dropped ? 1 : 0 };
      return true;
    }
    return false;
  }

  /**
   * A transmission of the channel is over and its text judged up to `t` (the `wordend` event, T67.41): what comes after it is another word, also when the
   * decoder read no space there (the program's `AppliedRevision::word_end`; the list, the cards and the spots have that space from the final text).
   */
  wordEnd(channel, t) {
    const row = this.rows.findLast((r) => r.session === this.session && r.channel === channel && r.chars.length > 0 && r.chars[0].time <= t);
    if (!row) return;
    row.gaps = [...(row.gaps ?? []), t];
    this.placeBorders(row);
    this.placeLines(row);
  }

  /** Another station begins to send with the letter stamped at `t` (the `turn` event, T67.45). */
  turnAt(channel, t) {
    const row = this.rows.findLast((r) => r.session === this.session && r.channel === channel && r.chars.length > 0 && r.chars[0].time <= t + 1e-6);
    if (!row) return;
    row.turns = [...(row.turns ?? []), t];
    this.placeLines(row);
  }

  /**
   * Where the picture of a contest text begins a new line ([lineStarts], T67.45): the space before that word gets the class `nl`, which breaks the line
   * in the Contest area alone (style.css). The text of the row is not touched, so the copy, the file and what is sent have nothing of it.
   */
  placeLines(row) {
    const chars = row.chars.map((c) => [c.time, c.raw]);
    const before = new Set(lineStarts(chars, row.turns ?? [], !row.closed).map((i) => i - 1));
    row.chars.forEach((c, i) => {
      if (before.has(i) !== c.span.classList.contains('nl')) c.span.classList.toggle('nl', before.has(i));
    });
    this.placePairs(row);
  }

  /** The space between a report and its number gets the class `pair`, at which a phone breaks no line ([reportSpaces], style.css); the text is not touched. */
  placePairs(row) {
    const pairs = new Set(reportSpaces(row.chars.map((c) => [c.raw, c.kind])));
    row.chars.forEach((c, i) => {
      if (pairs.has(i) !== c.span.classList.contains('pair')) c.span.classList.toggle('pair', pairs.has(i));
    });
  }

  /**
   * Where a revision took a whole text away between two letters or a transmission ended (`row.gaps`, their times), a word ends: a space stands there, so that what was sent before
   * and after it is not one word for a click, the copy and the colours (as the program's `display_chars_timed` and the words of `cw-web`).
   */
  placeBorders(row) {
    for (const c of row.chars) if (c.border) c.span.remove();
    row.chars = row.chars.filter((c) => !c.border);
    for (const time of row.gaps.sort((a, b) => b - a)) {
      const at = row.chars.findIndex((c) => c.time > time);
      if (at < 1 || row.chars[at].raw === ' ' || row.chars[at - 1].raw === ' ') continue;
      const entry = { span: document.createElement('span'), time, raw: ' ', conf: 1, revised: true, border: true, sup: null, rcs: [] };
      this.showConfidence(entry);
      row.chars[at].span.before(entry.span);
      row.chars.splice(at, 0, entry);
    }
    row.text = row.chars.map((c) => c.shown).join('');
  }

  /**
   * Puts the signs of the gone texts (T67.7, [goneSign]) of a row where the texts were: after the last character before each. Signs with nothing but
   * spaces between them are one (as `join_signs` of the program).
   */
  placeSigns(row) {
    if (!row.signs) return;
    const signs = row.signs.sort((a, b) => a.t - b.t);
    row.signs = [];
    for (const s of signs) {
      const before = row.signs[row.signs.length - 1];
      if (before && !row.chars.some((c) => c.raw !== ' ' && c.time >= before.t && c.time < s.t)) {
        before.raws.push(...s.raws);
        before.end = Math.max(before.end, s.end);
        s.el.remove();
        continue;
      }
      row.signs.push(s);
      // (the space before a text may have the time of its first letter)
      const at = row.chars[row.chars.findLastIndex((c) => c.time < s.t || (c.time === s.t && c.raw === ' ' && !c.border))];
      if (at) (at.sup ?? at.span).after(s.el);
      else row.body.prepend(s.el);
    }
    for (const s of row.signs) this.drawSign(row, s);
    this.giveRoom(row);
    if (row.emptied) this.joinEmptied();
  }

  /**
   * A sign inside a line has the room of one space on each side: a space of the text, of which only the nearest one is drawn,
   * or a margin where the text has none (as the program).
   */
  giveRoom(row) {
    for (const { el } of row.signs ?? []) {
      for (const [room, next] of [['room-before', 'previousElementSibling'], ['room-after', 'nextElementSibling']]) {
        let [beside, n] = [el[next], 0];
        for (; beside?.textContent === ' '; beside = beside[next]) beside.classList.toggle('spare', n++ > 0);
        el.classList.toggle(room, n === 0 && beside !== null);
      }
    }
  }

  /**
   * Writes a sign and its tip, for its own texts and those of the rows it stands for (`told`): inside a line `GONE_SIGN`, in a row of which nothing
   * else is left the word "noise", with how many texts it stands for when there are more (as the program's `SecondMark::sign`).
   */
  drawSign(row, s) {
    const raws = [...s.raws, ...s.told];
    const tip = goneTip(this.texts, raws);
    const { noise } = this.texts;
    const text = !row.emptied ? GONE_SIGN : raws.length > 1 ? `${noise} \u00d7${raws.length}` : noise;
    if (s.el.title === tip && s.el.textContent === text) return;
    s.el.textContent = text;
    s.el.title = tip;
    s.el.setAttribute('aria-label', tip.replaceAll('\n', ', '));
  }

  /**
   * A paragraph that a revision left without a letter (the second opinion: nobody sent what the network wrote) shows its time and the word that stands
   * for the gone text, as small as the time (class `quiet`); `plainText` leaves it out. The letters that are added to it later make it a paragraph as any other.
   */
  showEmptied(row) {
    const emptied = row.chars.every((c) => c.raw === ' ');
    if (emptied === (row.emptied === true)) return;
    row.emptied = emptied;
    row.el.classList.toggle('quiet', emptied);
    this.joinEmptied();
    this.refreshDim(row);
    if (this.onContent) this.onContent();
  }

  /**
   * Several emptied paragraphs of a channel one after another on the screen are one row: the first one, whose sign tells the texts of all (as
   * `paragraph_rows` of the program). The others are not drawn and have it as their `lead`. A row that is out of the document stands for none.
   */
  joinEmptied() {
    let lead = null;
    const inDocument = this.rows.slice(this.detachedUpTo).filter((row) => row.el.isConnected);
    for (const row of inDocument) {
      row.lead = null;
      for (const s of row.signs ?? []) s.told = [];
      if (row.el.hidden) continue; // (another channel is chosen: the rows around it are one after another)
      const sign = row.emptied ? row.signs?.[0] : undefined;
      if (sign !== undefined && lead !== null && lead.session === row.session && lead.channel === row.channel) {
        row.lead = lead;
        lead.signs[0].told.push(...sign.raws);
      } else {
        lead = sign === undefined ? null : row;
      }
      row.el.classList.toggle('emptied', row.emptied === true && (row.lead !== null || sign === undefined));
    }
    for (const row of inDocument) for (const s of row.signs ?? []) this.drawSign(row, s);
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
   * transmission, as in the program (L6-P1). `warning` is what the check found (`{zone, call, allowed}`), its text is the title. The sign
   * follows the characters when a revision replaces them.
   */
  addZoneMark(e, warning) {
    for (let r = this.rows.length - 1; r >= 0; r--) {
      const row = this.rows[r];
      if (row.session !== this.session || row.channel !== e.channel || row.time > e.t_end + 1e-6) continue;
      const span = document.createElement('span');
      span.className = 'zone-mark';
      span.textContent = ' ⚠';
      span.title = this.texts.zone(warning);
      (row.zoneMarks ??= []).push({ span, t: e.t_end, warning });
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
    this.giveRoom(row);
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
   * go until it fits; the newest row of a channel always stays. A text that a second opinion took away counts with what the network had read.
   */
  trim(slack = 0) {
    if (this.historyChars === 0) return;
    const length = (row) => (row.signs ?? []).flatMap((s) => s.raws).reduce((n, raw) => n + raw.length, row.text.length);
    const totals = new Map();
    for (const row of this.rows) totals.set(row.channel, (totals.get(row.channel) || 0) + length(row));
    const newest = new Set(this.last.values());
    const over = new Set([...totals].filter(([, n]) => n > this.historyChars + slack).map(([channel]) => channel));
    const gone = new Set();
    for (const row of this.rows) {
      if (!over.has(row.channel) || newest.has(row)) continue;
      const total = totals.get(row.channel);
      if (total <= this.historyChars) continue;
      totals.set(row.channel, total - length(row));
      row.el.remove();
      gone.add(row);
    }
    if (gone.size > 0) {
      this.rows = this.rows.filter((row) => !gone.has(row));
      this.detachedUpTo = 0;
      if ([...gone].some((row) => row.emptied)) this.joinEmptied();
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
        if (c.conf === undefined) continue;
        this.showConfidence(c);
        this.decorate(c);
      }
      row.text = row.chars.map((c) => c.shown).join('');
      this.refreshNoise(row);
    }
    this.keepEnd();
  }

  /** Switches the runner-up readings (`off`, `hover`, `inline`) for all text. */
  setAltMode(mode) {
    this.altMode = ['off', 'hover', 'inline'].includes(mode) ? mode : 'inline';
    for (const row of this.rows) for (const c of row.chars) this.decorate(c);
    this.keepEnd();
  }

  /**
   * Finished words with their kind (the `words` event): the characters of each word get the class
   * `k-<kind>`, a callsign also `data-call` (a click copies it). Confidence has priority: the
   * styles of grey and `?` characters win over the colours of the kind.
   */
  applyWords(words, callTip = this.texts.call) {
    const eps = 1e-6;
    for (const w of words) {
      for (let r = this.rows.length - 1; r >= 0; r--) {
        const row = this.rows[r];
        if (row.session !== this.session || row.channel !== w.channel) continue;
        let hit;
        if (w.n === undefined) {
          hit = row.chars.filter((c) => c.raw !== ' ' && c.time >= w.t_start - eps && c.time <= w.t_end + eps);
        } else {
          // `n` signs up to the time the word ended (the signs a revision put in share the time of a raw one, so the times alone do not tell the word)
          let end = -1;
          row.chars.forEach((c, i) => {
            if (c.raw !== ' ' && c.time <= w.t_end + eps) end = i;
          });
          hit = end < 0 ? [] : row.chars.slice(Math.max(0, end + 1 - w.n), end + 1);
          if (hit.map((c) => c.raw).join('') !== w.text) hit = []; // not the word that is shown (a revision the page refused): the look stays
        }
        if (hit.length === 0) continue;
        this.markWord(hit, w, callTip);
        if (w.kind === 'report' || w.kind === 'number') this.placePairs(row);
        break;
      }
    }
  }

  /** Gives the characters of a word the look of its kind (`k-<kind>`), a callsign also `data-call`. */
  markWord(hit, w, callTip = this.texts.call) {
    const changed = w.kind === 'call' ? hit.find((c) => c.second) : undefined;
    for (const c of hit) {
      c.span.className = c.span.className.replace(/\bk-\w+/g, '').trim();
      c.span.classList.add(`k-${w.kind}`);
      c.kind = w.kind;
      this.decorate(c);
      const was = c.callWas;
      // (a letter that the context changed keeps the tip of that)
      c.callWas = changed && (c.second || c.was === undefined) ? changed.was : undefined;
      if (c.callWas !== was) c.span.title = charTip(this.texts, c) ?? '';
      if (w.kind === 'call') {
        c.span.dataset.call = w.text;
        if (!c.span.title) c.span.title = callTip;
      } else {
        delete c.span.dataset.call;
        if (c.span.title === callTip) c.span.title = ''; // (it was told as a callsign before the turn of the dial was known)
      }
    }
  }

  /**
   * The words of the revision applied last (the `words` event with `revised`): each by the place of its first sign counted from the first
   * revised one (`at`, negative for the part before it) and its number of signs. They are used only when the page applied that revision
   * (after a Clear in the middle of a transmission it refuses it), and only for letters that are the told word.
   */
  applyRevisedWords(words, callTip = this.texts.call) {
    const at = this.revisedAt;
    this.revisedAt = null;
    if (!at) return;
    const { row, first, dropped } = at;
    for (const w of words) {
      const from = first - dropped + w.at;
      if (from < 0) continue;
      const hit = row.chars.slice(from, from + w.n);
      if (hit.length !== w.n || hit.map((c) => c.raw).join('') !== w.text) continue;
      this.markWord(hit, w, callTip);
    }
    this.placePairs(row);
  }

  /**
   * The word as the eye sees it around the character `span`: the letters of its row between the spaces, as the decoder wrote them (a click on a
   * callsign copies this, never a text told earlier). Null when the character is no part of the transcript.
   */
  shownWord(span) {
    for (const row of this.rows) {
      const i = row.chars.findIndex((c) => c.span === span);
      if (i < 0 || row.chars[i].raw === ' ') continue;
      let a = i;
      let b = i;
      while (a > 0 && row.chars[a - 1].raw !== ' ') a--;
      while (b + 1 < row.chars.length && row.chars[b + 1].raw !== ' ') b++;
      return row.chars.slice(a, b + 1).map((c) => c.raw).join('');
    }
    return null;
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

  /** Scrolls the row that holds stream time `t` of `channel` into view, also in a text that a second opinion took away; false when none does. */
  scrollToTime(channel, t) {
    for (let r = this.rows.length - 1; r >= 0; r--) {
      const row = this.rows[r];
      if (row.channel !== channel) continue;
      const times = [...row.chars.map((c) => c.time), ...(row.signs ?? []).flatMap((s) => [s.t, s.end])];
      if (times.length === 0) continue;
      if (Math.min(...times) - 1 <= t && t <= Math.max(...times) + 1) {
        const c = this.container;
        const { el } = row.lead ?? row; // (the row that stands for an emptied paragraph)
        c.scrollTop = Math.max(0, el.offsetTop - c.offsetTop - (c.clientHeight - el.offsetHeight) / 2);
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
    this.closed.clear();
    this.clearSettled(); // the text of the ended session is final, and the channels of the new session are other ones
    this.filterChannel(null);
  }

  filterChannel(channel) {
    this.focus = channel;
    if (this.onFilter) this.onFilter(channel);
    this.container.classList.toggle('one-channel', channel !== null);
    for (const row of this.rows) {
      row.el.hidden = channel !== null && (row.session !== this.session || row.channel !== channel);
    }
    this.joinEmptied();
  }

  /** A channel was closed: the next text on it starts a new row. */
  closeChannel(channel) {
    const row = this.last.get(channel);
    if (row) this.closeRow(row);
    this.last.delete(channel);
    this.cut.delete(channel);
    this.closed.delete(channel);
    this.closed.set(channel, this.now);
    this.forgetClosed();
  }

  /**
   * While all of the text is longer than `max` characters, forgets the oldest rows of earlier sessions, then the channels that closed first, with their
   * rows; and the channels that closed `KEEP_CLOSED_S` ago and have no text. A channel that is open or chosen (`focus`) stays.
   * Somebody who has scrolled up to read keeps the text: it waits for a later closing with the view at the bottom, but not beyond twice the limit.
   */
  forgetClosed(max = ALL_CHARS_MAX) {
    const letters = new Map();
    let total = 0;
    for (const row of this.rows) {
      total += row.text.length;
      if (row.session === this.session) letters.set(row.channel, (letters.get(row.channel) ?? 0) + row.text.length);
    }
    if (total > max && !this.atBottom()) max *= 2;
    // a channel that was forgotten while its text was cleared, and the text came back ("Undo"): it closed before all the others
    const back = [...letters.keys()].filter((channel) => !this.closed.has(channel) && !this.last.has(channel) && !this.cut.has(channel));
    if (back.length > 0) this.closed = new Map([...back.map((channel) => [channel, -Infinity]), ...this.closed]);
    const old = new Set();
    for (const row of this.rows) {
      if (total <= max) break;
      if (row.session === this.session) continue;
      total -= row.text.length;
      old.add(row);
    }
    const gone = new Set();
    for (const [channel, at] of this.closed) {
      if (channel === this.focus || !(letters.has(channel) ? total > max : this.now - at > KEEP_CLOSED_S)) continue;
      total -= letters.get(channel) ?? 0;
      gone.add(channel);
    }
    if (gone.size === 0 && old.size === 0) return;
    const goes = (row) => old.has(row) || (row.session === this.session && gone.has(row.channel));
    for (const row of this.rows) if (goes(row)) row.el.remove();
    this.rows = this.rows.filter((row) => !goes(row));
    this.detachedUpTo = 0;
    for (const channel of gone) for (const map of [this.closed, this.freq, this.settled, this.boundary]) map.delete(channel);
    this.joinEmptied();
    if (this.onForget && gone.size > 0) this.onForget([...gone]);
  }

  /** Whether the view goes with the newest text now (a hidden one: when it is shown again). */
  atBottom() {
    this.noteScroll();
    return this.following;
  }

  /** To the newest text, and on with it. */
  scrollToEnd() {
    this.follow(true);
    if (this.container.clientHeight === 0) {
      this.wasHidden = true;
      return;
    }
    this.container.scrollTop = this.container.scrollHeight;
    this.ownTop = this.container.scrollTop;
  }

  /** Marks closer than this (stream seconds, one session) are one line with a count (T59.5). */
  static MARK_MERGE_S = 2;

  /**
   * The operator marked the present moment as decoded wrongly (Ctrl+B): a line in the text and in the copy. A plain mark (`mergeable`: no
   * text typed in the window) within `MARK_MERGE_S` of a plain one before it (same session) is not a new line: that line gets a count
   * ("x3"); a mark with typed text is always a line of its own. The session journal still has every mark (T59.5). The mark carries its session, which orders it after the rows of earlier sessions (T59.1).
   * A mark without `text` has the line of `setTexts` in the language of the page; a divider brings its own text.
   */
  addMark(mark) {
    mark.session = this.session;
    mark.ownText = mark.text !== undefined;
    mark.text ??= this.texts.mark(mark.clock);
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

  /** Takes a divider away again when no row came after it. */
  dropIdleDivider(mark) {
    const i = this.marks.indexOf(mark);
    if (i < 0 || mark.after !== (this.rows[this.rows.length - 1] || null)) return;
    this.marks.splice(i, 1);
    mark.el.remove();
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
      // a text that a revision took away left the space before it and the one after it: one of them in the copy (B19; a text as it was sent keeps its spaces)
      const text = (r.touched ? r.text.replace(/ {2,}/g, ' ') : r.text).trim();
      return { s: r.session, t: r.time, row: r, skip: r.emptied === true, line: clock && head ? `${head}  ${text}` : text };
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
    return items.filter((i) => !i.skip).map((i) => i.line.replace(/[ \t]+$/u, '')).join('\n');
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
    const taken = { nodes: [...this.container.childNodes], rows: this.rows, highlights: this.highlights, marks: this.marks, texts: this.texts };
    this.container.replaceChildren();
    this.noteScroll(); // an empty field stands at its end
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

  /** Takes back a `clear`: the old text comes back above what was decoded since, in the language of now. */
  restore(taken) {
    if (taken.texts !== this.texts) {
      this.relabel(taken.rows, taken.marks, taken.texts);
      for (const row of taken.rows) {
        if (this.labelTip) row.label.title = this.labelTip;
        this.refreshDim(row);
      }
    }
    // a frequency that changed in the meantime (a centre of an IQ file that was typed) is that of the old rows too
    for (const row of taken.rows) {
      const hz = this.freq.get(row.channel);
      if (row.session !== this.session || row.hz === undefined || hz === undefined || row.hz === hz) continue;
      row.hz = hz;
      row.label.textContent = this.freqText(hz);
      this.markListened(row);
    }
    this.container.prepend(...taken.nodes);
    this.rows = [...taken.rows, ...this.rows];
    this.detachedUpTo = 0;
    this.highlights = [...taken.highlights, ...this.highlights];
    this.marks = [...taken.marks, ...this.marks];
    this.joinEmptied();
    this.keepEnd();
    if (this.onContent) this.onContent();
  }

  /** Whether there is anything to copy or download: a row or a mark (what `plainText` would give is not empty). */
  hasText() {
    return this.rows.some((r) => r.emptied !== true) || this.marks.length > 0;
  }
}

/**
 * How each sign of the text `ctx` of a second opinion is drawn (T67.7): `null` as it is, else it is underlined and this is what its tip tells, the whole raw words
 * that stood where its word stands (`''` when nothing did). Underlined are the letters that were changed or added; where letters are gone and
 * none came in their place, the nearest letter on each side. A space never is, so a word that was only divided or joined has no mark. The
 * program has the same rule (`second_marks` of `crates/cw-app/src/revision.rs`), checked against the same vectors (`testdata/ui/second-marks.json`).
 */
export function secondMarks(raw, ctx) {
  const a = signsOf(raw);
  const b = signsOf(ctx);
  // the raw sign that each sign of `ctx` is, null for one that was changed or added
  const map = [];
  let at = 0;
  for (const part of diffText(raw, ctx)) {
    for (let n = signsOf(part.text).length; n > 0; n--) map.push(part.was === null ? at++ : null);
    if (part.was !== null) at += signsOf(part.was).length;
  }
  const letter = (s) => s !== undefined && s !== ' ';
  const isKept = (i) => i !== null;
  // the raw signs between the kept ones on both sides of the word that has the sign `j` of `ctx`
  const word = (j) => {
    let from = j;
    let to = j;
    while (letter(b[from - 1])) from--;
    while (letter(b[to])) to++;
    const before = map.slice(0, from).findLast(isKept);
    const after = map.slice(to).find(isKept);
    return [before === undefined ? 0 : before + 1, after === undefined ? a.length : after];
  };
  const out = b.map(() => null);
  const mark = (j, [from, to]) => {
    const old = out[j];
    if (!old || old[0] === old[1]) out[j] = [from, to];
    else if (from < to) out[j] = [Math.min(old[0], from), Math.max(old[1], to)];
  };
  // the stretches between two signs that were kept
  let goneFrom = 0;
  let newFrom = 0;
  [...map, a.length].forEach((i, j) => {
    if (i === null) return;
    const added = b.slice(newFrom, j).some(letter);
    if (added) {
      for (let k = newFrom; k < j; k++) if (letter(b[k])) mark(k, word(k));
    } else if (a.slice(goneFrom, i).some(letter)) {
      const before = b.slice(0, newFrom).findLastIndex(letter);
      const after = b.findIndex((s, k) => k >= j && letter(s));
      for (const k of [before, after]) {
        if (k < 0) continue;
        mark(k, word(k));
        mark(k, [goneFrom, i]);
      }
    }
    goneFrom = i + 1;
    newFrom = j + 1;
  });
  const whole = ([start, end]) => {
    let from = start;
    let to = end;
    while (from < to && !letter(a[from])) from++;
    while (from < to && !letter(a[to - 1])) to--;
    // nothing stood there, unless it is a place inside a raw word that was divided
    const divided = start === end && letter(a[from - 1]) && letter(a[from]);
    if (from === to && !divided) return '';
    while (letter(a[from - 1])) from--;
    while (letter(a[to])) to++;
    return a.slice(from, to).join('');
  };
  return out.map((range) => (range === null ? null : whole(range)));
}

/**
 * The spaces that a revision adds to `raw`, when it does nothing else (`kept_letters` of `cw_lang::revised`): for each one the number of the
 * characters of `raw` before it; `null` for any other revision, and for one that changes nothing.
 */
export function addedSpaces(raw, ctx) {
  const letters = signsOf(raw);
  const added = [];
  let next = 0;
  for (const c of signsOf(ctx)) {
    if (next < letters.length && c === letters[next]) next++;
    else if (c === ' ') added.push(next);
    else return null;
  }
  return next === letters.length && next > 0 && added.length > 0 ? added : null;
}

/**
 * Character-level difference of `raw` and `ctx` (longest common subsequence; a prosign is one
 * character). Returns the text of `ctx` as parts: unchanged parts have `was === null`, changed parts
 * carry what the raw text had there (`''` for an insertion; a deletion has an empty `text`).
 */
export function diffText(raw, ctx) {
  const a = signsOf(raw);
  const b = signsOf(ctx);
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
