// The side cards: callsign chips and the card of the work area (notes of the QSO, exchange of
// the contest, the DX station). The decoder computes everything (cw-web, `cards` message); this
// file only draws it. Texts come from `strings.js`, colours from the CSS variables.

import { qsoSteps, fieldState, fieldMark, exchangeComplete, endingChannel, channelOfStation, listedSpans, onceSpan } from './exchcard.js';
import { forecastText } from './radar.js';
import { rawLine, secondTip } from './transcript.js';
import { ChipSlots, FreezeHold, FREEZE_HOLD_MS, FREEZE_REST_MS } from './chipslots.js';

const FADE_START_S = 60; // chips fade from this age (s) to FADE_MIN at FADE_END_S (as callpanel.rs)
export const FADE_END_S = 300; // the default; the page can set another (setting "A callsign fades out after")
const FADE_MIN = 0.45;
const NOTE_IDS = ['their_call', 'name', 'qth', 'rst_for_me', 'rig', 'pwr', 'ant', 'wx', 'age'];

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

/** Opacity of a chip heard `age` seconds ago. */
export function chipAlpha(age, fadeEnd = FADE_END_S) {
  if (!Number.isFinite(age) || age <= FADE_START_S) return 1;
  if (age >= fadeEnd || fadeEnd <= FADE_START_S) return FADE_MIN;
  return 1 - ((age - FADE_START_S) / (fadeEnd - FADE_START_S)) * (1 - FADE_MIN);
}

/**
 * Whether a candidate is worth a chip or a card (T23.6, T39.49; the program's `display_worthy`): at most two of its characters
 * are unknown (`?`), and three times their count is at most its length.
 */
export function displayWorthy(masked) {
  const len = [...masked].length;
  const unknown = [...masked].filter((c) => c === '?').length;
  return unknown <= 2 && 3 * unknown <= len;
}

/** A node of the exchange as one line with the bar between the two stations in an element of its own: on a phone each station has its row there (T67.50). */
function barApart(node) {
  const bar = typeof node === 'string' ? node : node.nodeType === 3 ? node.data : '';
  const at = bar.indexOf(' | ');
  return at < 0 ? [node] : [bar.slice(0, at), el('span', 'line-bar', ' | '), bar.slice(at + 3)];
}

/** The chips worth showing in the order of `mode` (`newest` or `surest`), the input is not changed. */
export function sortChips(chips, mode) {
  const v = chips.filter((c) => displayWorthy(c.call));
  if (mode === 'surest') v.sort((a, b) => b.count - a.count || b.min_conf - a.min_conf || b.t_last - a.t_last);
  else v.sort((a, b) => b.t_last - a.t_last);
  return v;
}

/**
 * The callsign Ctrl+Shift+C copies (T39.45, as `newest_callable` of the program): the station of the exchange card in a contest
 * when it is complete, else the newest chip whose text is complete (no `?`). `null` when there is none.
 */
export function newestCallable(chips, contestCall, ownCall = '') {
  // our own callsign is never copied (S-2, as the program's `newest_callable`): the station that calls us is wanted
  const own = (s) => !!ownCall && s.toUpperCase() === ownCall.toUpperCase();
  const complete = (s) => !!s && !s.includes('?') && !own(s);
  if (complete(contestCall)) return contestCall;
  const c = sortChips(chips, 'newest').find((x) => complete(x.call));
  return c ? c.call : null;
}

/** The text of a chip: `DL1ABC ✓ ×3 · DL`. */
export function chipLabel(c) {
  let s = c.call;
  if (c.exact) s += ' ✓';
  else if (c.partial) s += ' ≈';
  if (c.count >= 2) s += ` ×${c.count}`;
  if (c.prefix) s += ` · ${c.prefix}`;
  return s;
}

/** The side panel is there only while one of its cards (notes, exchange, DX, the alarm history, a note) is shown. */
export function updateSideVisibility() {
  const side = document.getElementById('side');
  side.hidden = [...side.children].every((child) => child.hidden);
}

const HAS = (v) => v !== null && v !== undefined && v !== '';

/**
 * `DL1ABC: 5NN 14`: the sender, a colon, the report and the field (decision 2026-11-30: a callsign in front of a report
 * reads as "to"; the colon says "from"); `5NN 14` without a sender, `DL1ABC:` before the report is known, `''` for nothing.
 */
export function exchangeWords(who, report, field, warn = false) {
  // a zone that does not fit its sender is marked in the one-line forms too (L7-B1)
  const what = [report, field ? (warn ? `${field} ⚠` : field) : ''].filter(Boolean).join(' ');
  if (who) return what ? `${who}: ${what}` : `${who}:`;
  return what;
}

/**
 * The two parts of the displayed field (`display_field`): `A5 (15)` is the digits `15` as the value and `A5` as what was sent;
 * any other text is its own value (the program's `field_parts`, RU6-4). Returns `[value, sent]`, the value `–` for nothing.
 */
export function fieldParts(display) {
  const m = /^(\S+) \((\d+)\)$/.exec(display || '');
  return m ? [m[2], m[1]] : [display || '–', null];
}

/**
 * One area of the card in a one-line form (the program's `cards::area_words`): `DL1ABC: 5NN 14`, `?: 5NN 15 · to S52AB` while the sender
 * is not known, only the callsign before it sent anything, `''` for an empty area; with `seen` the count of the field follows.
 */
export function areaWords(a, t, seen = false) {
  const what = [a.report, a.field_display ? (a.zone_ok === false ? `${a.field_display} ⚠` : a.field_display) : '', a.field2 || ''].filter(Boolean).join(' ');
  let s = a.call ? (what ? `${a.call}: ${what}` : a.call) : what;
  if (!s) return '';
  if (a.to) s += ` · ${t('card_to', a.to)}`;
  if (seen && a.times > 1) s += ` · ${t('card_seen', a.times)}`;
  return s;
}

/** Both areas in one line, the run station first (`DL1ABC: 5NN 15 | S52AB: 5NN 14 · heard 2×`), a dash for an empty one (RU-10). */
export function areasLine(shown, t) {
  const run = areaWords(shown.run, t, true);
  const caller = areaWords(shown.caller, t, true);
  return run || caller ? `${run || '–'} | ${caller || '–'}` : '';
}

/**
 * The tip of a value that the first reading did not have (T67.16), as that of a word of the text: whose reading it is, then what was read there first.
 * `mark` is that of the decoder (`first` of an area): the words of the first reading (`''` for nothing) and whether the second opinion or the context
 * changed them.
 */
export function firstTip(mark, t) {
  const texts = { second: t('rev_second'), nothing: t('rev_nothing'), raw: (text) => t('rev_raw', text) };
  return mark.second ? secondTip(texts, mark.text) : rawLine(texts, mark.text);
}

/** So many characters of what was read first in the place of a value have to fit: one letter of many would read as the whole (the program's `FIRST_LEAST`). */
const FIRST_LEAST = 4;

/**
 * The room that a line of the card has left for `texts`, what was read first in the places of its values: each with the number of its characters that have to
 * fit, else it is not drawn. The first one has the room it needs before the next ones (style.css).
 */
function firstRoom(cls, ...texts) {
  const room = el('span', cls);
  for (const [text, least] of texts) {
    text.style.setProperty('--least', Math.min(least, [...text.textContent].length));
    room.append(text);
  }
  return room;
}

/** The names of the values of an area in `unjudged`, those that only the first reading has so far (T67.16), in the order of the columns. */
const VALUE_NAMES = ['call', 'report', 'field', 'field2'];

/** From this age on a listening place is dimmed (the program's `LISTEN_STALE_S`). */
export const LISTEN_STALE_S = 120;

/** An offset from the DX station's frequency: `+1.4 kHz` with the decimal mark of the language, `simplex` up to 100 Hz (the program's `offset_text`). */
export function offsetText(hz, decimal) {
  if (Math.abs(hz) <= 100) return 'simplex';
  return `${hz < 0 ? '\u2212' : '+'}${decimal(Math.abs(hz) / 1000)}\u00a0kHz`; // the unit stays with its number
}

/** The callers are read and nothing came yet. */
const NOTHING_MEASURED = { offset_hz: null, t: null, places: [], moved: false, known: 0, recent: 0, trend: null };

/** The line under the measured place (the program's `measured_line`): `found: 3 of 4 · moving up`, `''` when there is nothing to say. */
export function measuredLine(at, t) {
  if (!at.recent || (at.offset_hz === null && at.known > 0)) return '';
  return t('card_dx_count', at.known, at.recent) + (at.trend ? ` · ${t(`card_dx_${at.trend}`)}` : '');
}

/** The callsign in the DX field of the page, as the card compares it with its suggestion. */
function dxFieldValue() {
  return (document.getElementById('dx-call-input')?.value || '').trim().toUpperCase();
}

/** The words of the button of the steps and the previous exchanges (review T66.12; the program's `cards::more_text`). */
export function moreText(open, previous, t) {
  return `${open ? '\u25be' : '\u25b8'} ${t('qso_steps_label')} · ${t('card_previous')}${previous > 0 ? ` (${previous})` : ''}`;
}

/** The mark ⓘ beside a caption; the screen reader reads the tip, not the glyph (the program's `info_mark`). */
function infoMark(tip) {
  const info = Object.assign(document.createElement('span'), { className: 'dx-info', textContent: '\u24d8', title: tip });
  info.setAttribute('role', 'img');
  info.setAttribute('aria-label', tip);
  return info;
}

export class SideCards {
  /**
   * @param root element with the children #calls-list, #calls-sort, #card-notes, #card-exchange, #card-dx
   * @param hooks {t(key, ...args), copy(text), send(message), now() -> stream seconds, age(t) -> seconds by the clock and away() -> whether the receiver is (both optional), myCall() -> string, chipsMax() -> number, fadeEnd() -> seconds (both optional)}
   */
  constructor(root, hooks) {
    this.root = root;
    this.h = hooks;
    this.data = null;
    this.drawn = {}; // area -> the data that its cards were drawn from last (relabel)
    this.ws = 'ragchew';
    this.showNotes = false;
    this.sort = 'newest';
    this.chips = new ChipSlots(); // the chips in their places (T38.17); the order changes only when the user picks one
    this.freeze = new FreezeHold(FREEZE_HOLD_MS); // the list is frozen under the pointer or a finger and a moment after
    this.mouseFocus = false; // the focus on the card came from the mouse, not from the keyboard
    this.rebuilding = false; // the list gives the focus back to its chip
    this.forceCalls = false; // a click on the sort button redraws the list even while it is frozen
    this.only = null; // the channel that the text is narrowed to (the list over the text): its exchange is the one of the line (T67.50c)
    this.channel = null; // the channel whose card is shown while the cards are per channel (null = the one that spoke last)
    this.build();
  }

  t(key, ...a) {
    return this.h.t(key, ...a);
  }

  build() {
    const q = (s) => this.root.querySelector(s);
    this.callsList = q('#calls-list');
    this.sortBtn = q('#calls-sort');
    this.waitMark = q('#calls-wait');
    this.sortBtn.addEventListener('click', () => {
      this.sort = this.sort === 'newest' ? 'surest' : 'newest';
      this.chips.reorder(this.sort);
      this.forceCalls = true;
      this.render();
      this.callsList.scrollLeft = 0; // on a phone the list is one row that scrolls sideways: the first of the new order is seen
    });
    // there a callsign reached by the keyboard is shown whole (not one under a pointer: it must not move before the click)
    q('#calls-list').addEventListener('focusin', (e) => {
      if (!this.rebuilding && e.target.matches(':focus-visible')) e.target.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    });
    // the freeze (T38.17): a pointer or a finger on the card keeps the chips where they are; a finger's up counts as leaving.
    // The keyboard freezes the list too (UX38-4): a focus on a chip holds the list until the focus leaves the card.
    const card = q('#calls-card');
    card.addEventListener('pointerenter', () => this.setPointerOver(true));
    card.addEventListener('pointerleave', () => this.setPointerOver(false));
    // a mouse holds it while it moves or a button is down, and FREEZE_REST_MS after; a finger as long as it is on the card
    card.addEventListener('pointermove', (e) => this.pointerActive(e));
    card.addEventListener('pointerdown', (e) => this.pointerActive(e));
    card.addEventListener('pointerup', (e) => this.pointerActive(e));
    card.addEventListener('pointerenter', (e) => this.pointerActive(e));
    card.addEventListener('wheel', (e) => this.pointerActive(e), { passive: true });
    // the end of a press is not told when a menu or another window takes it
    card.addEventListener('contextmenu', (e) => e.pointerType === 'mouse' && this.holdForMouse(false));
    window.addEventListener('blur', () => this.holdForMouse(false));
    // only a chip (or its alternative) freezes the list; the sort button and the rest of the card do not (CR38-2)
    card.addEventListener('focusin', (e) => {
      // the list built again gives the focus back: it stays whose it was
      if (!this.rebuilding) this.mouseFocus = !e.target.matches(':focus-visible');
      if (this.chipFocused(e.target)) this.freezeChanged(true);
    });
    card.addEventListener('focusout', (e) => {
      // the element that gets the focus is `relatedTarget`; whether it is the focus of the keyboard is known at its `focusin`, right after this
      if (this.chipFocused(e.target)) this.freezeChanged(false);
    });
    // notes card: the inputs are made once, so typing is never interrupted by an update
    this.notes = { root: q('#card-notes'), inputs: new Map(), labels: new Map() };
    const grid = q('#notes-grid');
    for (const [i, id] of NOTE_IDS.entries()) {
      const label = el('button', 'note-label');
      label.type = 'button';
      label.addEventListener('click', () => {
        const v = this.notes.inputs.get(id).value;
        if (v) this.h.copy(v);
      });
      const input = el('input', 'note-input');
      input.type = 'text';
      input.spellcheck = false;
      input.dataset.note = id;
      input.addEventListener('input', () => {
        // the card keeps what was typed: after Stop there is no session to take it, and the next drawing (another area, another language) would bring the old text back
        const field = this.data?.notes?.fields.find((f) => f.id === id);
        if (field) Object.assign(field, { value: input.value, edited: true });
        this.h.send({ type: 'note', field: id, text: input.value });
      });
      grid.append(label, input);
      this.notes.labels.set(id, label);
      this.notes.inputs.set(id, input);
      label.dataset.i = String(i);
    }
    q('#notes-copy').addEventListener('click', () => this.data && this.data.notes && this.h.copy(this.data.notes.line));
    q('#notes-new').addEventListener('click', () => this.h.send({ type: 'newqso' }));
    this.exch = { root: q('#card-exchange') };
    // the roles of this exchange trade places (T38.19); the card drawn is the picked one (or the one that spoke last)
    // the steps and the previous exchanges behind one button while the Radar has stations
    this.moreOpen = false;
    q('#exchange-more').addEventListener('click', () => {
      this.moreOpen = !this.moreOpen;
      this.syncMore();
    });
    q('#exchange-swap').addEventListener('click', () => this.h.running() && this.h.send({ type: 'swaproles', channel: this.channel }));
    document.getElementById('exchange-line-swap').addEventListener('click', () => this.swapClicked());
    // the list of channel cards: one Tab stop, the arrows move the choice (RU-8)
    q('#channels-follow').addEventListener('click', () => {
      this.only = null;
      this.channel = null;
      this.render();
    });
    q('#exchange-channels ul').addEventListener('keydown', (e) => {
      const keys = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 };
      const lines = [...q('#exchange-channels ul').querySelectorAll('button.chan')];
      const at = lines.indexOf(document.activeElement);
      if (at < 0) return;
      let to = at;
      if (e.key in keys) to = Math.min(lines.length - 1, Math.max(0, at + keys[e.key]));
      else if (e.key === 'Home') to = 0;
      else if (e.key === 'End') to = lines.length - 1;
      else return;
      e.preventDefault();
      this.pick(Number(lines[to].dataset.ch));
    });
    this.dx = { root: q('#card-dx') };
    // the age of the listening value counts on its own while the stream is quiet (T23.7: once a second, as the program)
    this.dxTick = setInterval(() => {
      if (this.ws === 'dx' && this.data && this.data.dx) this.renderDxListen(this.data.dx);
      // while the receiver is away no list comes, and the ages go on
      if (this.h.away?.()) {
        this.renderCalls();
        this.renderDxLine();
      }
    }, 1000);
    q('#dx-suggest-btn').addEventListener('click', () => {
      const s = this.data && this.data.dx && this.data.dx.suggest;
      if (s) this.h.setDxCall(s);
    });
    q('#dx-line-btn').addEventListener('click', () => {
      const s = this.data && this.data.dx && this.data.dx.suggest;
      if (s) this.h.setDxCall(s);
    });
  }

  /** What the cards show, of every area, for {@link showStopped}. */
  taken() {
    return { data: this.data, channel: this.channel, drawn: { ...this.drawn } };
  }

  /** The cards of a session that is over: those of {@link taken}, or the empty ones of every area (`empty`: area -> data) with nothing chosen. */
  showStopped({ data, channel, drawn }) {
    this.data = data;
    this.channel = channel;
    this.drawn = drawn;
    for (const d of Object.values(drawn)) this.renderBody(d);
    this.render();
  }

  /** The cards of the area that `d` is of, whichever area is seen. */
  renderBody(d) {
    if (d.notes) this.renderNotes(d.notes);
    if (d.exchange) this.renderExchange(d.exchange);
    if (d.dx) this.renderDx(d.dx);
  }

  /** Redraws the texts after a change of language. */
  relabel() {
    this.root.querySelector('#calls-title').textContent = this.t('calls_header');
    this.notes.labels.forEach((button, id) => {
      const label = this.t(`note_${NOTE_IDS.indexOf(id)}`);
      button.textContent = label;
      button.title = this.t('card_copy_tip');
      // T61.4: the copy button and the field beside it must not have the same name for a screen reader
      button.setAttribute('aria-label', `${label} (${this.t('card_copy_tip')})`);
      this.notes.inputs.get(id).setAttribute('aria-label', label);
    });
    // the card of another area keeps what was drawn last (after Stop nothing new comes for it): it gets the language now, not when it is seen again
    for (const d of Object.values(this.drawn)) if (d !== this.data || d.workspace !== this.ws) this.renderBody(d);
    this.render();
    this.syncMore(); // its button is there before the first exchange, which draws it otherwise
  }

  /** Shows or hides the notes card of the Ragchew area. */
  setShowNotes(on) {
    this.showNotes = on;
    this.render();
  }

  /** Shows the card of a work area (`ragchew`, `contest`, `dx`); its content comes with the next update. */
  setWorkspace(ws) {
    this.ws = ws;
    this.render();
  }

  update(data) {
    this.data = data;
    this.render();
  }

  /**
   * The cards start fresh: a file is opened over a capture (or over a file that came over one) and the text of the earlier
   * session stays, its cards do not.
   */
  reset() {
    this.data = null;
    // a pick of the earlier session names nothing in the next (the channel numbers start again, RC5-5)
    this.channel = null;
    this.render();
  }

  /**
   * The hint beside the exchange card while the own callsign is empty ("Enter your callsign"): the card is then the
   * CQ station's, and the operator who answers calls needs the callsign to get the card behind the callers. It is hidden as soon
   * as a callsign is set (the program does the same, `cards::exchange_hint`).
   */
  renderCallHint() {
    const hint = this.exch.root.querySelector('#exchange-call-hint');
    hint.textContent = this.t('card_exchange_call_hint');
    hint.hidden = Boolean(this.h.myCall()) || (this.h.listenOnly ? this.h.listenOnly() : false);
  }

  render() {
    this.swapCan = false; // set again by renderExchange when the card has a current exchange (CR38-7)
    this.syncSwap();
    this.renderCalls();
    this.renderCallHint();
    const d = this.data;
    const ws = this.ws;
    // the notes card is off by default, as in the program (the data is collected all the same)
    this.notes.root.hidden = ws !== 'ragchew' || !this.showNotes;
    this.exch.root.hidden = ws !== 'contest';
    // the Radar card (M50) is on the side of the exchange in the Contest area only
    const radar = document.getElementById('card-radar');
    if (radar) radar.hidden = ws !== 'contest';
    // the buttons of its queue are the first thing of the panel
    const queue = document.getElementById('card-queue');
    if (queue) queue.hidden = ws !== 'contest';
    this.dx.root.hidden = ws !== 'dx';
    const line = document.getElementById('exchange-line');
    line.hidden = true;
    // the line is hidden before the early return: its touch swap goes with it, also when the workspace is not the Contest (CR38b-3)
    this.syncSwap();
    updateSideVisibility();
    if (!d || d.workspace !== ws) return;
    this.drawn[ws] = d;
    if (d.notes) this.renderNotes(d.notes);
    if (d.exchange) {
      this.renderExchange(d.exchange);
      // both areas as one line (as `cards::bar_line` of the program): the run station, a bar, the caller (RU-10)
      const x = d.exchange;
      const shown = this.chosenAreas(x);
      // the cards per channel: the line says which channel it is (RU5-7), the frequency in front
      const chosenCard = x.channels && x.channels.length ? this.chosenCard(x) : null;
      // the run area that is the operator himself with nothing sent says nothing in the line (RU5-14)
      const mine = (this.h.myCall ? this.h.myCall() : '').trim().toUpperCase();
      const lineShown = mine && shown.run.call === mine && !shown.run.report && !shown.run.field ? { ...shown, run: { ...shown.run, call: null, to: null } } : shown;
      // the channel of the text has no card (it closed, nothing was read on it, or the cards per channel are switched off and the exchange is
      // of all stations together): no exchange of another station in its place
      const other = this.only !== null && !(chosenCard && (chosenCard.channel === this.only || (chosenCard.was || []).includes(this.only)));
      const text0 = other ? '' : areasLine(lineShown, (k, ...a) => this.t(k, ...a));
      const text1 = chosenCard && text0 ? `${this.h.freq(chosenCard.hz)}: ${text0}` : text0;
      // the one-line form says the roles are swapped by hand while X can take it back, as the program's line does (D-2, UX38-6, CR38-4)
      const text = text1 && shown.swapped && shown.swappable && this.h.running() ? `${text1} · ${this.swapNote(true)}` : text1;
      // the mark has the colour of the warning, and its title says what the check found
      const warned = [shown.run, shown.caller].find((a) => a.zone_ok === false);
      const listed = [...listedSpans(text, lineShown.run, lineShown.caller), ...onceSpan(text, lineShown.caller)];
      line.replaceChildren(
        ...text.split('⚠').flatMap((part, i, all) => {
          const at = all.slice(0, i).reduce((n, p) => n + p.length + 1, 0);
          const nodes = this.listedNodes(part, at, listed, true).flatMap(barApart);
          if (i < all.length - 1) {
            const mark = el('span', 'zone-sign', '⚠');
            const zn = warned && warned.zone_note;
            mark.title = zn ? this.t('zone_mismatch', zn.zone, zn.call, zn.allowed.join(', ')) : this.t('card_zone_warn');
            nodes.push(mark);
          }
          return nodes;
        }),
      );
      line.hidden = text === '';
      this.syncSwap();
    }
    if (d.dx) this.renderDx(d.dx);
    this.renderDxLine();
    updateSideVisibility();
  }

  /** The DX card as one line for a window too narrow for the side panel (the same line as the program's `dx_line`). */
  renderDxLine() {
    const line = document.getElementById('dx-line');
    const x = this.data && this.data.dx;
    line.hidden = this.ws !== 'dx' || !x || this.data.workspace !== 'dx';
    if (line.hidden) return;
    const parts = [];
    if (x.dx_call) parts.push(x.dx_call);
    if (x.listening) parts.push(`${x.listening.text} (${this.ago(this.age(x.listening.t))})`);
    if (this.h.callersRead()) {
      const at = x.listens_at || NOTHING_MEASURED;
      parts.push(`${this.t('card_dx_measured')}: ${at.offset_hz === null ? this.t('card_dx_unknown') : `${offsetText(at.offset_hz, this.h.decimal)} (${this.ago(this.age(at.t))})`}`);
    }
    parts.push(`${x.rate_per_hour === null ? '—' : x.rate_per_hour}/h`);
    line.querySelector('#dx-line-text').textContent = parts.join(' · ');
    const ask = this.dxCallWanted(x);
    line.querySelector('#dx-line-free').classList.toggle('on', Boolean(x.free));
    this.renderSuggest(line.querySelector('#dx-line-btn'), x);
    // the button with a callsign says all that the request does, and with both the line of a phone would have two rows (T67.50)
    line.querySelector('#dx-line-enter').hidden = !ask || !line.querySelector('#dx-line-btn').hidden;
    // the place of "call now" is kept, but not beside the hint: that takes it
    line.querySelector('#dx-line-free').hidden = ask || (!x.free && !line.querySelector('#dx-line-btn').hidden);
  }

  /** The hint of a callsign for the DX field, `ZL7DX: Ustaw`, one button (the program's `cards::suggest_button`); its tip asks the whole question. */
  renderSuggest(b, x) {
    // a suggestion already in the field is gone at once, not when the engine sends the next view (review T66.12: a stopped file sends none)
    b.hidden = !x.suggest || x.suggest === dxFieldValue();
    if (!x.suggest) return;
    const words = `${x.suggest}: ${this.t('card_dx_suggest_btn')}`;
    if (b.textContent !== words) b.textContent = words; // a text that is replaced while the button is held takes the click with it
    b.title = this.t('card_dx_suggest', x.suggest);
  }

  /** The pointer or a finger entered (`over`) or left the calls card: the list freezes, and thaws a moment after the leave (T38.17). */
  setPointerOver(over) {
    this.pointerIn = over;
    this.pointerRests = false;
    clearTimeout(this.restTimer);
    this.freezeChanged();
  }

  /** The mouse moved, a button changed or the wheel turned on the calls card: the list is held ({@link holdForMouse}). */
  pointerActive(e) {
    if (e.type !== 'wheel' && e.pointerType !== 'mouse') return;
    // the browser repeats a move without a movement when the page under the mouse changes
    const at = `${e.screenX},${e.screenY}`;
    if (e.type === 'pointermove' && at === this.pointerAt) return;
    this.pointerAt = at;
    this.holdForMouse(e.buttons !== 0);
  }

  /** The list is held, and goes on when the mouse rests for FREEZE_REST_MS (the hold after a leave is part of it); a button that is `down` keeps it. */
  holdForMouse(down) {
    if (!this.pointerIn) return;
    clearTimeout(this.restTimer);
    if (this.pointerRests || !this.freeze.over) {
      this.pointerRests = false;
      this.freezeChanged();
    }
    if (down) return;
    this.restTimer = setTimeout(() => {
      this.pointerRests = true;
      this.freezeChanged();
    }, FREEZE_REST_MS - FREEZE_HOLD_MS);
  }

  /**
   * Whether `el` is a chip of the list or its alternative with the keyboard focus: that freezes the list (UX38-4, CR38-2). The focus that a click
   * of the mouse leaves on a chip does not: it would hold the list until the next click elsewhere.
   */
  chipFocused(el = document.activeElement) {
    return Boolean(el && this.callsList && this.callsList.contains(el) && el.matches('.chip, .chip-alt') && !this.mouseFocus);
  }

  /**
   * The freeze follows the pointer and the focus on a chip together (`focused`, read from the focus at the moment, CR38-3); when
   * both are gone, what waited is shown after the hold (T38.17). A pending thaw is replaced, never stacked.
   */
  freezeChanged(focused = this.chipFocused()) {
    const over = Boolean((this.pointerIn && !this.pointerRests) || focused);
    this.freeze.setOver(over, performance.now());
    clearTimeout(this.thawTimer);
    if (!over) {
      // what waited while the list was frozen is shown once the hold is over, even if no new data comes
      this.thawTimer = setTimeout(() => this.renderCalls(), FREEZE_HOLD_MS + 50);
    }
  }

  renderCalls() {
    const d = this.data;
    const now = this.h.now();
    // frozen (T38.17): the chips on the screen stay, and what arrives waits for the thaw; no node is replaced under the
    // pointer, so a click on a chip still lands (a click on the sort button redraws at once)
    // an empty list has nothing to hold: the first callsign comes at once, also under the pointer
    const held = Boolean(d && d.calls.length > 0 && this.callsList.querySelector('button.chip'));
    const frozen = held && this.freeze.isFrozen(performance.now());
    // the first reading has a callsign that the second opinion has not judged yet (T67.16): a pale ellipsis after the heading while there are chips, also
    // while they are held (it moves nothing), and the words of an empty list
    const waits = Boolean(d?.calls_wait);
    const waitTip = this.t('calls_wait');
    this.waitMark.title = waitTip;
    this.waitMark.setAttribute('aria-label', waitTip);
    this.waitMark.hidden = !(waits && held);
    if (frozen && !this.forceCalls) return;
    this.forceCalls = false;
    // the session keeps up to 40 (newest first); the setting says how many are shown
    const fadeEnd = this.h.fadeEnd ? this.h.fadeEnd() : FADE_END_S;
    if (!frozen) this.chips.update(d ? d.calls : [], now, Math.max(fadeEnd, FADE_START_S), this.h.chipsMax ? this.h.chipsMax() : 12, (x) => this.age(x));
    this.sortBtn.textContent = this.t(this.sort === 'newest' ? 'sort_newest' : 'sort_surest');
    this.sortBtn.dataset.sort = this.sort;
    this.sortBtn.title = this.t('sort_tip');
    const list = this.callsList;
    // read before the rebuild: replaceChildren takes the focus away with the chip that has it
    // the chip with the keyboard focus keeps it through the rebuild: the same chip by its key, else the one that takes its place (UX38-4)
    const focused = document.activeElement && list.contains(document.activeElement) ? document.activeElement : null;
    const focusKey = focused ? focused.dataset.key : null;
    const focusAt = focused ? [...list.querySelectorAll('button.chip')].indexOf(focused) : -1;
    list.replaceChildren();
    const chips = d ? this.chips.list().filter((c) => displayWorthy(c.call)) : [];
    list.dataset.empty = waits ? waitTip : this.t('none');
    this.waitMark.hidden = !(waits && chips.length > 0);
    const mine = this.h.myCall();
    for (const c of chips) {
      const wrap = el('div', 'chip-wrap');
      const b = el('button', 'chip');
      b.type = 'button';
      b.dataset.key = String(c.id ?? c.call);
      if (mine && c.call === mine) b.classList.add('own');
      b.style.opacity = String(chipAlpha(this.age(c.t_last), fadeEnd));
      const call = el('span', 'chip-call');
      call.textContent = c.call;
      const rest = el('span', 'chip-rest', chipLabel(c).slice(c.call.length));
      b.append(call, rest);
      b.title = c.country ? `${c.country}` : this.t('card_copy_tip');
      if (c.alts.length) b.title += `\n${c.alts.join(', ')}`; // under a short callsign not all of them may have room
      b.addEventListener('click', () => this.h.copy(c.call));
      wrap.append(b);
      // every chip keeps the room of a second spelling under it, as wide as the chip: when one comes, or goes, nothing moves (T67.46b)
      const alts = el('div', 'chip-alts');
      const shownOnly = matchMedia('(max-width: 600px)').matches; // on a phone it is only shown (style.css), for the keyboard too
      for (const a of c.alts) {
        const x = el('button', 'chip-alt', a);
        x.type = 'button';
        x.addEventListener('click', () => this.h.copy(a));
        if (shownOnly) x.tabIndex = -1;
        alts.append(x);
      }
      wrap.append(alts);
      list.append(wrap);
    }
    this.h.callsDrawn?.();
    if (focused) {
      const again = list.querySelector(`button.chip[data-key="${CSS.escape(focusKey)}"]`);
      const chipsNow = list.querySelectorAll('button.chip');
      const next = again || chipsNow[Math.min(Math.max(focusAt, 0), chipsNow.length - 1)];
      this.rebuilding = true;
      next?.focus({ preventScroll: true }); // the list scrolls in a low window: it stays where the operator put it
      this.rebuilding = false;
      // no chip is left to hold the focus (an empty list): the freeze it caused ends now, not at the next pointer event (CR38-3)
      if (!next) this.freezeChanged(false);
    }
  }

  renderNotes(n) {
    for (const f of n.fields) {
      const input = this.notes.inputs.get(f.id);
      if (document.activeElement !== input) input.value = f.value;
      input.classList.toggle('sure', f.seen >= 2 || f.edited);
      input.title = f.edited ? this.t('notes_edited_tip') : '';
    }
    const hist = this.notes.root.querySelector('#notes-history');
    hist.hidden = n.history.length === 0;
    hist.querySelector('summary').textContent = this.t('notes_history');
    const ul = hist.querySelector('ul');
    ul.replaceChildren(
      ...n.history.map((line) => {
        const li = el('li', '', line);
        li.title = this.t('card_copy_tip');
        li.addEventListener('click', () => this.h.copy(line));
        return li;
      }),
    );
  }

  /**
   * The cards per channel (multi mode, the switch on): a list of the channels in the order of frequency, one button each (Tab moves,
   * Enter or Space selects, `aria-selected` marks the chosen one), and the card of the selected channel below. Without the list
   * (`x.channels` empty or missing) the card is the one of all channels, as ever. Returns the two areas to draw.
   */
  /** The card of the channel shown: the pick (also under an older id the channel took over), else the one that spoke last (`follow`). */
  chosenCard(x) {
    const list = x.channels || [];
    return (
      list.find((c) => this.channel !== null && (c.channel === this.channel || (c.was || []).includes(this.channel))) ||
      list.find((c) => c.channel === x.follow) ||
      list[0]
    );
  }

  /** The areas to draw: the card of the selected channel while the cards are per channel, else the one card. */
  chosenAreas(x) {
    if (!x.channels || x.channels.length === 0) return { run: x.run, caller: x.caller, previous: x.previous, swapped: x.swapped, swappable: x.swappable };
    const c = this.chosenCard(x);
    return { run: c.run, caller: c.caller, previous: c.previous, swapped: c.swapped, swappable: c.swappable };
  }

  /** `text`, which begins at `at` of a line, with dots under its callsigns of the list (`listed` of `listedSpans`) and their tips (T67.20). */
  listedNodes(text, at, listed, read = false) {
    const nodes = [];
    let done = 0;
    for (const s of listed.filter((x) => x.from >= at && x.to <= at + text.length)) {
      const call = el('span', s.byEar ? 'by-ear' : 'listed', text.slice(s.from - at, s.to - at));
      call.title = s.byEar ? this.t('card_by_ear') : this.t('card_from_list', s.read);
      nodes.push(document.createTextNode(text.slice(done, s.from - at)), call);
      // in one line there is no room under it: what the card has read stands after it (T67.46d)
      if (read && !s.byEar) nodes.push(el('small', 'read-after', ` ${s.read}`));
      done = s.to - at;
    }
    nodes.push(document.createTextNode(text.slice(done)));
    return nodes;
  }

  /** One line of the list: the frequency right-aligned, the run station and the caller with what they sent, a sign for a zone that does not fit (RU-18). */
  channelLine(c) {
    const li = el('li');
    li.setAttribute('role', 'presentation');
    const b = el('button', 'chan');
    b.type = 'button';
    b.setAttribute('role', 'option');
    b.dataset.ch = String(c.channel);
    // the run station with its sign and the separator with the caller and its sign are two groups that do not break inside (RU6-7)
    const runPart = el('span', 'chan-part');
    runPart.append(el('span', 'chan-run'), el('span', 'chan-runwarn'));
    const callerPart = el('span', 'chan-part');
    callerPart.append(el('span', 'chan-sep', ' | '), el('span', 'chan-caller'), el('span', 'chan-warn'));
    b.append(el('span', 'chan-hz'), runPart, callerPart, el('span', 'chan-age'));
    b.addEventListener('click', () => this.pick(c.channel));
    li.append(b);
    return li;
  }

  /** The text shows one channel only, or all again (`null`): the cards are of that channel, and the line has never the exchange of another one. */
  narrow(channel) {
    if (channel === this.only) return;
    this.only = channel;
    this.channel = channel;
    this.render();
  }

  /** The card of a channel was picked (a click, an arrow): it stays until another is picked or the toggle asks to follow. */
  pick(channel, focus = true) {
    this.only = null;
    this.channel = channel;
    this.render();
    if (focus) this.exch.root.querySelector(`#exchange-channels button.chan[data-ch="${channel}"]`)?.focus();
  }

  /**
   * The cards per channel (multi mode, the switch on): a list of the channels in the order of frequency, one line each (one Tab stop,
   * the arrows move and select, `aria-selected` marks the chosen one), and the card of the selected channel below. The list is updated in
   * place, so the keyboard stays where it was (RU-8); a channel that closed is dimmed with its age (RU-5); the toggle beside the heading
   * makes the card follow the last speaker again (RU-6). Without the list (`x.channels` empty or missing) the card is the one of all
   * channels, as ever. Returns the areas to draw.
   */
  renderChannels(x) {
    const box = this.exch.root.querySelector('#exchange-channels');
    const list = x.channels || [];
    box.hidden = list.length === 0;
    if (list.length === 0) return { run: x.run, caller: x.caller, previous: x.previous, swapped: x.swapped, swappable: x.swappable };
    // the picked channel has no card any more (closed for 60 s): back to following the last speaker, the toggle says so (RC5-5, RU5-8)
    let lostFocus = false;
    // the channel of the text has a card (again)
    if (this.only !== null && list.some((c) => c.channel === this.only || (c.was || []).includes(this.only))) this.channel = this.only;
    if (this.channel !== null && !list.some((c) => c.channel === this.channel || (c.was || []).includes(this.channel))) {
      this.channel = null;
      lostFocus = true;
    }
    const chosen = this.chosenCard(x);
    box.querySelector('h3').textContent = this.t('card_channels');
    const follow = box.querySelector('#channels-follow');
    follow.textContent = this.t('card_follow');
    follow.title = this.t('card_follow_tip');
    follow.setAttribute('aria-pressed', this.channel === null ? 'true' : 'false');
    follow.classList.toggle('on', this.channel === null);
    const ul = box.querySelector('ul');
    const have = new Map([...ul.children].map((li) => [li.firstChild.dataset.ch, li]));
    const keep = new Set();
    const hadFocus = ul.contains(document.activeElement) ? document.activeElement.dataset.ch : null;
    const lis = list.map((c) => {
      const key = String(c.channel);
      keep.add(key);
      const li = have.get(key) || this.channelLine(c);
      const b = li.firstChild;
      const q = (cls) => b.querySelector(`.${cls}`);
      q('chan-hz').textContent = this.h.freq(c.hz);
      const [run, caller] = [` ${c.row.run}`, c.row.caller];
      q('chan-run').replaceChildren(...this.listedNodes(run, 0, listedSpans(run, c.run, null)));
      q('chan-caller').replaceChildren(...this.listedNodes(caller, 0, [...listedSpans(caller, c.caller, null), ...onceSpan(caller, c.caller)]));
      const tips = [c.run, c.caller].filter((a) => a && a.read && a.call).map((a) => `, ${a.call}: ${this.t('card_from_list', a.read)}`).join('') + (c.caller?.by_ear ? `, ${this.t('card_by_ear')}` : '');
      // the sign stands after the field it belongs to (RU5-9)
      for (const [cls, on] of [['chan-runwarn', c.row.run_warn ?? false], ['chan-warn', c.row.caller_warn ?? c.row.warn]]) {
        const w = q(cls);
        w.textContent = on ? ' ⚠' : '';
        w.className = on ? `${cls} zone-sign` : cls;
        w.title = on ? this.t('card_zone_warn') : '';
      }
      const age = c.closed_for === null || c.closed_for === undefined ? '' : this.ago(c.closed_for);
      q('chan-age').textContent = age ? ` · ${age}` : '';
      b.classList.toggle('closed', Boolean(age));
      b.setAttribute('aria-label', `${this.h.freq(c.hz, true)}, ${c.row.run}, ${c.row.caller}${c.row.warn ? ' ⚠' : ''}${age ? `, ${age}` : ''}${tips}`);
      b.classList.toggle('selected', c === chosen);
      b.setAttribute('aria-selected', c === chosen ? 'true' : 'false');
      b.tabIndex = c === chosen ? 0 : -1;
      return li;
    });
    const focusedGone = hadFocus !== null && !keep.has(hadFocus);
    for (const [k, li] of have) if (!keep.has(k)) li.remove();
    // the lines are moved only when their order changed: a moved element loses the keyboard
    if (lis.some((li, i) => ul.children[i] !== li)) {
      ul.replaceChildren(...lis);
      if (hadFocus !== null) ul.querySelector(`button.chan[data-ch="${hadFocus}"]`)?.focus();
    }
    // the focused line left the list: the keyboard goes to the selected line, not to the page body (RU5-8)
    if (focusedGone || (lostFocus && hadFocus !== null)) ul.querySelector('button.chan[aria-selected="true"]')?.focus();
    return { run: chosen.run, caller: chosen.caller, previous: chosen.previous, swapped: chosen.swapped, swappable: chosen.swappable };
  }

  /** The swap button: on when the card has a current exchange and the decoder runs (UX38-7, UX38-10; a stopped session has no cards to swap, T38.19). */
  /**
   * The note that the swap is on and a key or a button takes it back (UX38-6, UX38c-2). `inLine`: the one-line form, which on a finger
   * screen has the touch button "⇄" beside it (the same rule as `#exchange-line-swap`), so the note says "⇄"; the full card has no
   * such button there, so on a finger screen it gets no note at all (the pressed button tells, '').
   * @param {boolean} inLine the note is for the one-line form
   * @returns {string} the text, or '' for no note
   */
  swapNote(inLine = false) {
    const touch = window.matchMedia('(pointer: coarse)').matches;
    if (inLine) return this.t(touch ? 'card_swapped_touch' : 'card_swapped');
    return touch ? '' : this.t('card_swapped');
  }

  /** The swap from the one-line form on a finger screen (D-6): the same message as the button of the card. */
  swapClicked() {
    if (this.h.running()) this.h.send({ type: 'swaproles', channel: this.channel });
  }

  /**
   * Brings the swap controls to the state of the session and the card: the button of the card (disabled while `swapOn()` is false),
   * and the touch button of the one-line form (shown only with the line on a finger screen).
   */
  syncSwap() {
    const btn = this.exch && this.exch.root.querySelector('#exchange-swap');
    if (btn) btn.disabled = !this.swapOn();
    // D-6: the one-line form on a finger screen has the same swap (the same words and the same rule), beside the line
    const lineBtn = document.getElementById('exchange-line-swap');
    if (lineBtn) {
      const line = document.getElementById('exchange-line');
      lineBtn.hidden = !line || line.hidden || !window.matchMedia('(pointer: coarse)').matches;
      lineBtn.disabled = !this.swapOn();
      lineBtn.title = this.t('card_swap_tip');
      lineBtn.setAttribute('aria-label', this.t('card_swap'));
      lineBtn.setAttribute('aria-pressed', String(Boolean(this.swapOn() && this.lastSwapped)));
    }
  }

  /** Whether the swap of the card drawn does something now: the key X and the button (UX38-7, UX38-10). */
  swapOn() {
    return Boolean(this.swapCan) && this.h.running();
  }

  renderExchange(x) {
    const root = this.exch.root;
    const fields = root.querySelector('#exchange-fields');
    fields.replaceChildren();
    // the role column of the one-line areas of a low window (T66.9) is as wide as the longer of the two roles in this language, the same in both
    // areas so the columns line up (T66.10; the program's `cards::role_col_w`)
    const ctx = (SideCards.measure ??= document.createElement('canvas').getContext('2d'));
    ctx.font = `700 10px ${getComputedStyle(root).fontFamily}`;
    const roleW = Math.max(...['role_cq', 'role_caller'].map((k) => ctx.measureText(this.t(k)).width));
    fields.style.setProperty('--xrole-w', `${Math.ceil(roleW) + 2}px`);
    const shown = this.renderChannels(x);
    // the roles on the waterfall labels follow the areas shown (T66.6; a swap changes both places)
    const names = (s) => [s?.run, s?.caller].map((a) => `${a?.call} ${a?.read}`).join('|');
    const was = names(this.lastShown);
    this.lastShown = shown;
    if (was !== names(shown)) this.h.shownChanged?.();
    // M66 (T66.6): the steps of the QSO (facts of the areas) and, in a line of its own, the supposed end
    fields.append(this.stepsBlock(shown));
    const captions = { zone: 'card_zone', serial: 'card_serial', power: 'card_power', field: 'card_field' };
    // a value that the second opinion has not judged yet (T67.16)
    root.querySelector('#exchange-first').hidden = ![shown.run, shown.caller].some((a) => a?.unjudged?.length);
    // the two fixed areas: the run station and the caller (the station worked); a role that is not
    // known is "?", and the callsign that was heard stands small as the addressee (`do S52AB`), so a report sent to S52AB does not
    // read as S52AB's exchange (the program draws the same, `cards::show_exchange`)
    for (const [key, capKey] of [['run', 'area_run'], ['caller', 'area_caller']]) {
      const a = shown[key];
      const area = el('section', `xarea ${key}`);
      area.setAttribute('aria-label', this.t(capKey));
      // the role in front of the one-line area of a low window (T66.9; style.css draws it there only)
      area.dataset.role = this.t(key === 'run' ? 'role_cq' : 'role_caller');
      const capRow = el('div', 'area-caprow');
      capRow.append(el('h3', 'area-cap', this.t(capKey)));
      // the station chip: a station of the queue is chosen in the Radar by a click (M66)
      const radar = this.h.radar ? this.h.radar() : null;
      const chip = channelOfStation(radar?.rows, a);
      if (chip !== null && this.h.selectable?.(chip)) {
        const b = el('button', 'station-chip', a.call);
        b.type = 'button';
        b.title = this.t('radar_title');
        b.addEventListener('click', () => this.h.select(chip));
        capRow.append(b);
      }
      area.append(capRow);
      const row = el('div', 'xrow');
      const zn = a.zone_note;
      const warnZone = a.zone_ok === false;
      // a cut number (`A5 (15)`): the digits are the value, the form that was sent stands small after them (RU6-4, as the program)
      const [fieldValue, fieldSent] = fieldParts(a.field_display);
      const cols = [
        // a callsign still too unknown to show is a dash, as the program's card (T23.6, T39.49); `?` stays `?`
        [this.t('card_call'), a.call ? (a.call === '?' || displayWorthy(a.call) ? a.call : '–') : '–', a.call && a.call !== '?' && displayWorthy(a.call) ? a.call : '', false, a.first?.call],
        [this.t('card_rst'), a.report || '–', a.report, false, a.first?.report],
        [this.t(captions[x.caption] || 'card_field'), fieldValue, a.field, warnZone, a.first?.field],
      ];
      // an exchange with two fields after the report (CQ WW RTTY: the state or province, T52.9) has a fourth column, as the program's card
      if (x.two_fields) cols.push([this.t('card_state'), a.field2 || '–', a.field2 || '', false, a.first?.field2]);
      if (x.two_fields) area.classList.add('two-fields');
      // what was shown first in the places of the values that the second opinion put there (T67.16): in a low window at the end of the line of the area
      const firsts = [];
      cols.forEach(([cap, value, copy, warn, mark], i) => {
        const col = el('div', 'xf');
        const capEl = el('div', 'cap', cap);
        // the state of the field with a shape besides the colour: sure, unsure (another reading beside it) or missing
        // (a callsign of the list is not what the card has read: nobody calls it sure, T67.46d)
        const st = i === 0 && a.read ? 'unsure' : fieldState(value, i === 2 ? (a.alts || []).length : i === 3 ? (a.alts2 || []).length : 0);
        const [glyph, wordKey] = fieldMark(st);
        // drawn by CSS (`::after`), so the caption text stays the caption: the tests and a reader read "RST", the shape stands beside it
        capEl.dataset.mark = glyph;
        capEl.classList.add('fstate', st);
        // the number of the caller that was read in one transmission only (T67.45): a colour of its own, `1×` under it and the tip
        const byEar = i === 2 && a.by_ear === true;
        capEl.title = this.t(byEar && st === 'sure' ? 'card_by_ear' : wordKey);
        col.append(capEl);
        // the card writes the state as a word under the value of a tile (`✓ sure`), drawn by CSS from here; the callsign's state frames the area
        // only where the field is not sure: "✓ sure" under every tile is noise (UX review of M66, 2026-12-21); a space keeps the line's height
        col.dataset.note = st === 'sure' ? (byEar ? '1×' : '\u00a0') : `${glyph} ${this.t(wordKey)}`;
        col.classList.add(`st-${st}`);
        if (byEar) col.classList.add('by-ear');
        if (i === 0) area.classList.add(`call-${st}`);
        const big = el('div', 'bigrow');
        const v = el('button', `big${warn ? ' warn' : ''}`, value);
        v.type = 'button';
        // only the first reading has the value: the second opinion has not judged it yet (T67.16)
        const unjudged = Boolean(copy) && (a.unjudged || []).includes(VALUE_NAMES[i]);
        v.title = this.t('card_copy_tip');
        v.setAttribute('aria-label', `${cap}: ${value}`); // the column as well as the value ("RST: 5NN", T61.4)
        v.addEventListener('click', () => copy && this.h.copy(copy, unjudged, i === 0 ? a.read : null));
        if (i === 0) v.style.setProperty('--letters', String(value.length)); // a long callsign gets smaller letters in a low window (style.css)
        big.append(v);
        if (i === 2 && fieldSent) big.append(el('span', 'sent', fieldSent));
        if (warn) {
          const w = el('span', 'warn-mark', '⚠');
          w.title = zn ? this.t('zone_mismatch', zn.zone, zn.call, zn.allowed.join(', ')) : this.t('card_zone_warn');
          big.append(w);
        }
        if (i === 0 && a.read) {
          // nobody knows the callsign that the card has read, so it shows that of the list (T67.20): dots under it; a line and a first reading beside it
          // belong to the second opinion
          const tip = this.t('card_from_list', a.read);
          v.classList.add('listed');
          v.title = `${tip}\n${this.t('card_copy_tip')}`;
          v.setAttribute('aria-label', `${cap}: ${value}, ${tip}`);
          // what it has read stands under it as long as it does, small as the other spellings on the list (T67.46d); the row stays as high as it was
          const read = el('div', 'read-as', a.read);
          read.title = tip;
          read.setAttribute('aria-hidden', 'true');
          big.classList.add('has-read');
          big.append(read);
        } else if (mark && copy) {
          // underlined as a word of a revision in the text (a value that has a line of its own keeps that: a wrong zone, and an unsure value in a low window,
          // style.css); the first reading stands beside it, in the room that is left; the tip says it first, then how to copy the value, as the program's
          const tip = firstTip(mark, (...k) => this.t(...k));
          if (!warn) v.classList.add('rev');
          v.title = `${tip}\n${this.t('card_copy_tip')}`;
          v.setAttribute('aria-label', `${cap}: ${value}, ${tip.replace('\n', ', ')}`);
          if (mark.text) {
            big.append(firstRoom('first-room', [this.firstReading(mark.text, tip), FIRST_LEAST]));
            firsts[i] = this.firstReading(mark.text, tip);
          }
        } else if (unjudged) {
          v.title = `${this.t('card_first_tip')}\n${this.t('card_copy_tip')}`;
          v.setAttribute('aria-label', `${cap}: ${value}, ${this.t('first_reading')}`);
        }
        if (byEar) {
          v.title = `${this.t('card_by_ear')}\n${v.title}`;
          v.setAttribute('aria-label', `${v.getAttribute('aria-label')}, ${this.t('card_by_ear')}`);
        }
        // a callsign that its column cuts (a low window) stands whole at the head of its tip, as in the program
        if (i === 0) {
          v.addEventListener('pointerenter', () => {
            if (v.scrollWidth > v.clientWidth && !v.title.startsWith(`${value}\n`)) v.title = `${value}\n${v.title}`;
          });
        }
        col.append(big);
        // the line under the callsign is always there, empty or not: the areas do not move when a note comes (RU-15)
        if (i === 0) col.append(a.to ? el('div', 'addressee', this.t('card_to', a.to)) : el('div', 'note-slot', '\u00a0'));
        const alts = i === 2 ? a.alts : i === 3 ? a.alts2 || [] : [];
        if (alts.length) {
          const sub = el('div', 'subrow');
          for (const alt of alts) sub.append(el('span', 'altval', this.t('card_alt', alt)));
          col.append(sub);
        }
        row.append(col);
      });
      if (firsts.length > 0) {
        // the field first, which nobody can guess or look up, then the report, and the callsign only where it is whole
        const [callFirst, reportFirst, ...rest] = firsts;
        const line = [...rest, reportFirst].filter(Boolean).map((s) => [s, FIRST_LEAST]);
        if (callFirst) line.push([callFirst, Infinity]);
        row.append(firstRoom('first-line', ...line));
      }
      area.append(row);
      // what the check found (the zone, the callsign it was checked against, the zones of its country), the quiet note of a zone that
      // does not fit but whose sender is not sure, and the count of the field stand in one line under the whole row, not in the
      // column of the zone: a long line there would push the column into a second row (as in the program); the line is there,
      // empty or not, so that the next area does not move (RU-15)
      const info = el('div', 'xinfo');
      if (zn) {
        const passive = !warnZone;
        info.append(el('span', `zone-note${passive ? ' passive' : ''}`, passive ? this.t('zone_hint', zn.call, zn.allowed.join(', ')) : this.t('zone_inline', zn.zone, zn.call, zn.allowed.join(', '))));
      }
      if (a.times > 1) info.append(el('span', 'exchange-seen', this.t('card_seen', a.times)));
      area.append(info);
      fields.append(area);
    }
    root.querySelector('#exchange-none').textContent = shown.run.call || shown.caller.call ? '' : this.t('card_exchange_none');
    const swap = root.querySelector('#exchange-swap');
    swap.textContent = this.t('card_swap');
    swap.title = this.t('card_swap_tip');
    // the swap of this exchange: pressed while the roles are swapped by hand, with a note that X takes it back (UX38-6)
    this.swapCan = Boolean(shown.swappable);
    this.lastSwapped = Boolean(shown.swapped);
    swap.setAttribute('aria-pressed', String(Boolean(shown.swapped)));
    const swapped = root.querySelector('#exchange-swapped');
    // the note only while X can take the swap back: a running session (CR38-4, as the program)
    const note = Boolean(shown.swapped && shown.swappable && this.h.running());
    const noteText = note ? this.swapNote(false) : '';
    swapped.hidden = !noteText;
    swapped.firstElementChild.textContent = noteText;
    this.syncSwap();
    const prev = root.querySelector('#exchange-previous');
    const previous = shown.previous || x.previous;
    prev.hidden = previous.length === 0;
    prev.querySelector('h3').textContent = this.t('card_previous');
    prev.querySelector('ul').replaceChildren(
      ...previous.map((p) => {
        const li = el('li', '', `${p.clock}  ${exchangeWords(p.call, p.report, p.field, p.warn === true) || '–'}`);
        const done = exchangeComplete(p);
        const bar = el('span', `prev-state ${done ? 'complete' : 'partial'}`, done ? '●' : '◐');
        bar.title = this.t(done ? 'prev_complete' : 'prev_partial');
        li.prepend(bar, ' ');
        return li;
      }),
    );
    this.prevCount = previous.length;
    this.syncMore();
  }

  /** What was read first in the place of a value, struck through; a reader hears it in the name of the value. */
  firstReading(text, tip) {
    const s = el('s', 'first', text);
    s.title = tip;
    s.setAttribute('aria-hidden', 'true');
    return s;
  }

  /**
   * The button of the steps and the previous exchanges: shown
   * while the Radar has stations, folded by default; folded, the steps row and the previous exchanges are hidden (style.css `.xfold`), the line
   * of the supposed end stays.
   */
  syncMore() {
    const root = this.exch?.root;
    const b = root?.querySelector('#exchange-more');
    if (!b) return;
    const fold = (this.h.radar?.()?.rows?.length ?? 0) > 0;
    b.hidden = !fold;
    root.classList.toggle('xfold', fold && !this.moreOpen);
    b.setAttribute('aria-expanded', String(Boolean(this.moreOpen)));
    b.textContent = moreText(Boolean(this.moreOpen), this.prevCount || 0, (...a) => this.t(...a));
  }

  /** The steps row (`● CQ  ● call  ○ exchange`) and the line of the supposed end; the line has its place, filled or not, so nothing moves. */
  stepsBlock(shown) {
    const box = el('div', 'xsteps');
    const steps = qsoSteps(shown.run, shown.caller);
    const row = el('div', 'xsteps-row');
    row.setAttribute('aria-label', this.t('qso_steps_label'));
    const list = [[steps.cq, 'radar_phase_cq'], [steps.call, 'qso_step_call'], [steps.exchange, 'radar_phase_exchange']];
    const cur = list.map((x) => x[0]).lastIndexOf(true); // the step the QSO is at: the last one reached (the mock-up fills it)
    list.forEach(([on, key], i) => {
      row.append(el('span', `xstep${on ? ' on' : ''}${i === cur ? ' cur' : ''}`, `${on ? '●' : '○'} ${this.t(key)}`));
    });
    box.append(row);
    const radar = this.h.radar ? this.h.radar() : null;
    const ch = endingChannel(radar?.rows, shown.run);
    const end = el('div', 'xend', '\u00a0');
    if (ch !== null) {
      const fc = this.h.forecastOn?.() ? radar.forecasts?.find((f) => f.channel === ch) : null;
      end.textContent = fc ? `${this.t('radar_phase_closing')} · ${forecastText(fc, (...a) => this.t(...a))}` : this.t('radar_phase_closing');
      end.classList.add('supposition');
    }
    box.append(end);
    return box;
  }

  /** How old the second `t` of the stream is by the clock (`h.age`: an outage of the receiver counts). */
  age(t) {
    return this.h.age ? this.h.age(t) : this.h.now() - t;
  }

  ago(age) {
    const a = Math.max(0, age);
    if (a < 0.5) return this.t('radar_ongoing'); // "now", not "0 s ago" (review T66.12)
    return a < 60 ? this.t('ago_s', Math.round(a)) : this.t('ago_min', Math.round(a / 60));
  }

  /**
   * The listening value of the DX station: the caption, the frequency at 36 px and the age beside it, dimmed from 120 s on
   * (the program's `listen_color`). `QRX` says the station does not listen: no caption (RU5-13). Called with each update and
   * once a second, so the age counts.
   */
  renderDxListen(x) {
    const root = this.dx.root;
    root.querySelector('#dx-first').hidden = !x.unjudged;
    const l = x.listening;
    const qrx = !!l && l.text.startsWith('QRX');
    const cap = root.querySelector('#dx-listen-cap');
    cap.hidden = qrx;
    // the caption with ⓘ: what the card can and cannot know is in its tooltip
    cap.replaceChildren(this.t('card_dx_listen_caption'), ' ', infoMark(this.t('card_dx_tip')));
    this.renderMeasured(qrx ? null : x.listens_at || NOTHING_MEASURED);
    const box = root.querySelector('#dx-listens');
    if (!l) {
      box.replaceChildren(Object.assign(document.createElement('span'), { className: 'dx-none', textContent: this.t('card_dx_listens_none') }));
      // beside "call now" it would send the operator to the frequency of the DX station; the word that says where comes a moment later
      box.style.visibility = x.free ? 'hidden' : '';
      return;
    }
    box.style.visibility = '';
    const age = this.age(l.t);
    const val = Object.assign(document.createElement('span'), { className: age >= 120 ? 'dx-val stale' : 'dx-val', textContent: l.text, title: this.t('card_dx_listens', l.text, this.ago(age)) });
    const ageEl = Object.assign(document.createElement('small'), { className: 'dx-age', textContent: this.ago(age) });
    box.replaceChildren(val, ' ', ageEl);
  }

  /** What was measured is forgotten: the callers are not read any more (the program's `AppState::set_dx_listen`). */
  forgetMeasured() {
    const x = this.data && this.data.dx;
    if (!x) return;
    delete x.listens_at;
    for (const w of x.worked) delete w.offset_hz;
  }

  /** The measured listening place under the announced one (FUNC3.4, the program's `show_measured`); hidden while the callers are not read. */
  renderMeasured(at) {
    const root = this.dx.root;
    const shown = Boolean(at) && this.h.callersRead();
    root.querySelector('#dx-measured').hidden = !shown;
    if (!shown) return;
    const tip = this.t('card_dx_measured_tip');
    const cap = root.querySelector('#dx-measured-cap');
    cap.replaceChildren(this.t('card_dx_measured'), ' ', infoMark(tip));
    const box = root.querySelector('#dx-measured-val');
    box.title = tip;
    if (at.offset_hz === null) {
      box.replaceChildren(Object.assign(document.createElement('span'), { className: 'dx-none', textContent: this.t('card_dx_unknown') }));
    } else {
      const age = this.age(at.t);
      box.replaceChildren(
        Object.assign(document.createElement('span'), { className: age >= LISTEN_STALE_S || at.moved ? 'dx-val stale' : 'dx-val', textContent: offsetText(at.offset_hz, this.h.decimal) }),
        ' ',
        Object.assign(document.createElement('small'), { className: 'dx-age', textContent: this.ago(age) }),
      );
    }
    const line = root.querySelector('#dx-measured-line');
    line.textContent = measuredLine(at, this.t.bind(this));
    line.title = tip;
  }

  /**
   * The field of the DX callsign is empty in CW: in the place of "call now" stands the request for it. Among several signals nobody knows which is the DX
   * station, and with one "call now" stays dark after `CQ ZL7DX ZL7DX UP` and `TU ZL7DX UP` (T67.50: the card says why).
   */
  dxCallWanted(x) {
    return !(x && x.free) && this.h.readsCw() && !dxFieldValue();
  }

  /**
   * "Call now" of the DX card (its line keeps its room, T67.46a). While no callsign is typed, its place asks for the callsign
   * (T67.46d). The page calls this too when the field or the mode changes, before any sound.
   */
  renderDxSign(x = this.data && this.data.dx) {
    const root = this.dx.root;
    const free = Boolean(x && x.free);
    const ask = this.dxCallWanted(x);
    root.querySelector('#dx-now').classList.toggle('free', free);
    root.querySelector('#dx-free').hidden = ask;
    root.querySelector('#dx-enter').hidden = !ask;
    this.renderDxLine(); // the same words stand there
  }

  renderDx(x) {
    const root = this.dx.root;
    this.renderDxSign(x);
    this.renderDxListen(x);
    // the caption row under the title: the DX station's report, once it was heard (T39.54, as the program)
    const rst = root.querySelector('#dx-rst');
    rst.hidden = !x.rst;
    rst.textContent = x.rst ? `${this.t('card_rst')} ${x.rst}` : '';
    root.querySelector('#dx-rate').textContent = this.t('card_dx_rate', x.rate_per_hour === null ? '—' : String(x.rate_per_hour));
    this.renderSuggest(root.querySelector('#dx-suggest-btn'), x);
    root.querySelector('#dx-worked-title').textContent = this.t('card_dx_worked');
    root.querySelector('#dx-worked').dataset.empty = this.t('none');
    root.querySelector('#dx-worked').replaceChildren(
      ...x.worked.filter((w) => displayWorthy(w.call)).map((w) => {
        // where the station called stands before the country, which may be cut
        const place = w.offset_hz === undefined || !this.h.callersRead() ? '' : `${offsetText(w.offset_hz, this.h.decimal)}  `;
        const line = `${w.clock}  ${w.call}  ${place}${w.country || ''}`;
        const li = el('li', `${w.mine ? 'mine' : ''}${w.partial ? ' partial' : ''}`, line);
        // a long country name is cut with an ellipsis; the tooltip has all of it
        li.title = `${line}\n${this.t('card_copy_tip')}`;
        li.addEventListener('click', () => this.h.copy(w.call));
        return li;
      }),
    );
  }
}
