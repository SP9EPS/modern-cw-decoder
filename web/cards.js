// The side cards: callsign chips and the card of the work area (notes of the QSO, exchange of
// the contest, the DX station). The decoder computes everything (cw-web, `cards` message); this
// file only draws it. Texts come from `strings.js`, colours from the CSS variables.

import { ChipSlots, FreezeHold, FREEZE_HOLD_MS } from './chipslots.js';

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

export class SideCards {
  /**
   * @param root element with the children #calls-list, #calls-sort, #card-notes, #card-exchange, #card-dx
   * @param hooks {t(key, ...args), copy(text), send(message), now() -> stream seconds, myCall() -> string, chipsMax() -> number, fadeEnd() -> seconds (both optional)}
   */
  constructor(root, hooks) {
    this.root = root;
    this.h = hooks;
    this.data = null;
    this.ws = 'ragchew';
    this.showNotes = false;
    this.sort = 'newest';
    this.chips = new ChipSlots(); // the chips in their places (T38.17); the order changes only when the user picks one
    this.freeze = new FreezeHold(FREEZE_HOLD_MS); // the list is frozen under the pointer or a finger and a moment after
    this.forceCalls = false; // a click on the sort button redraws the list even while it is frozen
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
    this.sortBtn.addEventListener('click', () => {
      this.sort = this.sort === 'newest' ? 'surest' : 'newest';
      this.chips.reorder(this.sort);
      this.forceCalls = true;
      this.render();
    });
    // the freeze (T38.17): a pointer or a finger on the card keeps the chips where they are; a finger's up counts as leaving.
    // The keyboard freezes the list too (UX38-4): a focus on a chip holds the list until the focus leaves the card.
    const card = q('#calls-card');
    card.addEventListener('pointerenter', () => this.setPointerOver(true));
    card.addEventListener('pointerleave', () => this.setPointerOver(false));
    // only a chip (or its alternative) freezes the list; the sort button and the rest of the card do not (CR38-2)
    card.addEventListener('focusin', (e) => {
      if (this.chipFocused(e.target)) this.freezeChanged(true);
    });
    card.addEventListener('focusout', (e) => {
      // the element that gets the focus is `relatedTarget` (the focus is already gone from the leaving one)
      if (this.chipFocused(e.target)) this.freezeChanged(this.chipFocused(e.relatedTarget));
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
      input.addEventListener('input', () => this.h.send({ type: 'note', field: id, text: input.value }));
      grid.append(label, input);
      this.notes.labels.set(id, label);
      this.notes.inputs.set(id, input);
      label.dataset.i = String(i);
    }
    q('#notes-copy').addEventListener('click', () => this.data && this.data.notes && this.h.copy(this.data.notes.line));
    q('#notes-new').addEventListener('click', () => this.h.send({ type: 'newqso' }));
    this.exch = { root: q('#card-exchange') };
    // the roles of this exchange trade places (T38.19); the card drawn is the picked one (or the one that spoke last)
    q('#exchange-swap').addEventListener('click', () => this.h.running() && this.h.send({ type: 'swaproles', channel: this.channel }));
    document.getElementById('exchange-line-swap').addEventListener('click', () => this.swapClicked());
    // the list of channel cards: one Tab stop, the arrows move the choice (RU-8)
    q('#channels-follow').addEventListener('click', () => {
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
    this.render();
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
    // the Radar card (M50) is on the side of the exchange in the Contest area, under the DX card in the DX area (T50.10, P6)
    const radar = document.getElementById('card-radar');
    if (radar) radar.hidden = ws !== 'contest' && ws !== 'dx';
    this.dx.root.hidden = ws !== 'dx';
    const line = document.getElementById('exchange-line');
    line.hidden = true;
    // the line is hidden before the early return: its touch swap goes with it, also when the workspace is not the Contest (CR38b-3)
    this.syncSwap();
    updateSideVisibility();
    if (!d || d.workspace !== ws) return;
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
      const text0 = areasLine(lineShown, (k, ...a) => this.t(k, ...a));
      const text1 = chosenCard && text0 ? `${Math.round(chosenCard.hz)}: ${text0}` : text0;
      // the one-line form says the roles are swapped by hand while X can take it back, as the program's line does (D-2, UX38-6, CR38-4)
      const text = text1 && shown.swapped && shown.swappable && this.h.running() ? `${text1} · ${this.swapNote(true)}` : text1;
      // the mark has the colour of the warning, and its title says what the check found
      const warned = [shown.run, shown.caller].find((a) => a.zone_ok === false);
      line.replaceChildren(
        ...text.split('⚠').flatMap((part, i, all) => {
          const nodes = [document.createTextNode(part)];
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
    const now = this.h.now();
    const parts = [];
    if (x.dx_call) parts.push(x.dx_call);
    if (x.listening) parts.push(`${x.listening.text} (${this.ago(now - x.listening.t)})`);
    parts.push(`${x.rate_per_hour === null ? '—' : x.rate_per_hour}/h`);
    line.querySelector('#dx-line-text').textContent = parts.join(' · ');
    const sug = line.querySelector('#dx-line-suggest');
    sug.hidden = !x.suggest;
    if (x.suggest) {
      sug.querySelector('span').textContent = this.t('card_dx_suggest', x.suggest);
      sug.querySelector('button').textContent = this.t('card_dx_suggest_btn');
    }
  }

  /** The pointer or a finger entered (`over`) or left the calls card: the list freezes, and thaws a moment after the leave (T38.17). */
  setPointerOver(over) {
    this.pointerIn = over;
    this.freezeChanged();
  }

  /** Whether `el` is a chip of the list or its alternative: the keyboard focus on it freezes the list (UX38-4, CR38-2). */
  chipFocused(el = document.activeElement) {
    return Boolean(el && this.callsList && this.callsList.contains(el) && el.matches('.chip, .chip-alt'));
  }

  /**
   * The freeze follows the pointer and the focus on a chip together (`focused`, read from the focus at the moment, CR38-3); when
   * both are gone, what waited is shown after the hold (T38.17). A pending thaw is replaced, never stacked.
   */
  freezeChanged(focused = this.chipFocused()) {
    const over = Boolean(this.pointerIn || focused);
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
    const frozen = this.freeze.isFrozen(performance.now());
    if (frozen && !this.forceCalls) return;
    this.forceCalls = false;
    // the session keeps up to 40 (newest first); the setting says how many are shown
    const fadeEnd = this.h.fadeEnd ? this.h.fadeEnd() : FADE_END_S;
    if (!frozen) this.chips.update(d ? d.calls : [], now, Math.max(fadeEnd, FADE_START_S), this.h.chipsMax ? this.h.chipsMax() : 12);
    this.sortBtn.textContent = this.t(this.sort === 'newest' ? 'sort_newest' : 'sort_surest');
    this.sortBtn.title = this.t('sort_tip');
    const list = this.callsList;
    // read before the rebuild: replaceChildren takes the focus away with the chip that has it
    // the chip with the keyboard focus keeps it through the rebuild: the same chip by its key, else the one that takes its place (UX38-4)
    const focused = document.activeElement && list.contains(document.activeElement) ? document.activeElement : null;
    const focusKey = focused ? focused.dataset.key : null;
    const focusAt = focused ? [...list.querySelectorAll('button.chip')].indexOf(focused) : -1;
    list.replaceChildren();
    const chips = d ? this.chips.list().filter((c) => displayWorthy(c.call)) : [];
    list.dataset.empty = this.t('none');
    const mine = this.h.myCall();
    for (const c of chips) {
      const wrap = el('div', 'chip-wrap');
      const b = el('button', 'chip');
      b.type = 'button';
      b.dataset.key = String(c.id ?? c.call);
      if (mine && c.call === mine) b.classList.add('own');
      b.style.opacity = String(chipAlpha(now - c.t_last, fadeEnd));
      const call = el('span', 'chip-call');
      call.textContent = c.call;
      const rest = el('span', 'chip-rest', chipLabel(c).slice(c.call.length));
      b.append(call, rest);
      b.title = c.country ? `${c.country}` : this.t('card_copy_tip');
      b.addEventListener('click', () => this.h.copy(c.call));
      wrap.append(b);
      if (c.alts.length) {
        const alts = el('div', 'chip-alts');
        for (const a of c.alts) {
          const x = el('button', 'chip-alt', a);
          x.type = 'button';
          x.addEventListener('click', () => this.h.copy(a));
          alts.append(x);
        }
        wrap.append(alts);
      }
      list.append(wrap);
    }
    if (focused) {
      const again = list.querySelector(`button.chip[data-key="${CSS.escape(focusKey)}"]`);
      const chipsNow = list.querySelectorAll('button.chip');
      const next = again || chipsNow[Math.min(Math.max(focusAt, 0), chipsNow.length - 1)];
      next?.focus();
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

  /** The card of a channel was picked (a click, an arrow): it stays until another is picked or the toggle asks to follow. */
  pick(channel, focus = true) {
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
      q('chan-hz').textContent = String(Math.round(c.hz));
      q('chan-run').textContent = ` ${c.row.run}`;
      q('chan-caller').textContent = c.row.caller;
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
      b.setAttribute('aria-label', `${Math.round(c.hz)} Hz, ${c.row.run}, ${c.row.caller}${c.row.warn ? ' ⚠' : ''}${age ? `, ${age}` : ''}`);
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
    const shown = this.renderChannels(x);
    const captions = { zone: 'card_zone', serial: 'card_serial', power: 'card_power', field: 'card_field' };
    // the two fixed areas: the run station and the caller (the station worked); a role that is not
    // known is "?", and the callsign that was heard stands small as the addressee (`do S52AB`), so a report sent to S52AB does not
    // read as S52AB's exchange (the program draws the same, `cards::show_exchange`)
    for (const [key, capKey] of [['run', 'area_run'], ['caller', 'area_caller']]) {
      const a = shown[key];
      const area = el('section', `xarea ${key}`);
      area.setAttribute('aria-label', this.t(capKey));
      area.append(el('h3', 'area-cap', this.t(capKey)));
      const row = el('div', 'xrow');
      const zn = a.zone_note;
      const warnZone = a.zone_ok === false;
      // a cut number (`A5 (15)`): the digits are the value, the form that was sent stands small after them (RU6-4, as the program)
      const [fieldValue, fieldSent] = fieldParts(a.field_display);
      const cols = [
        // a callsign still too unknown to show is a dash, as the program's card (T23.6, T39.49); `?` stays `?`
        [this.t('card_call'), a.call ? (a.call === '?' || displayWorthy(a.call) ? a.call : '–') : '–', a.call && a.call !== '?' && displayWorthy(a.call) ? a.call : '', false],
        [this.t('card_rst'), a.report || '–', a.report, false],
        [this.t(captions[x.caption] || 'card_field'), fieldValue, a.field, warnZone],
      ];
      // an exchange with two fields after the report (CQ WW RTTY: the state or province, T52.9) has a fourth column, as the program's card
      if (x.two_fields) cols.push([this.t('card_state'), a.field2 || '–', a.field2 || '', false]);
      cols.forEach(([cap, value, copy, warn], i) => {
        const col = el('div', 'xf');
        col.append(el('div', 'cap', cap));
        const big = el('div', 'bigrow');
        const v = el('button', `big${warn ? ' warn' : ''}`, value);
        v.type = 'button';
        v.title = this.t('card_copy_tip');
        v.setAttribute('aria-label', `${cap}: ${value}`); // the column as well as the value ("RST: 5NN", T61.4)
        v.addEventListener('click', () => copy && this.h.copy(copy));
        big.append(v);
        if (i === 2 && fieldSent) big.append(el('span', 'sent', fieldSent));
        if (warn) {
          const w = el('span', 'warn-mark', '⚠');
          w.title = zn ? this.t('zone_mismatch', zn.zone, zn.call, zn.allowed.join(', ')) : this.t('card_zone_warn');
          big.append(w);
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
    swapped.textContent = noteText;
    this.syncSwap();
    const prev = root.querySelector('#exchange-previous');
    const previous = shown.previous || x.previous;
    prev.hidden = previous.length === 0;
    prev.querySelector('h3').textContent = this.t('card_previous');
    prev.querySelector('ul').replaceChildren(
      ...previous.map((p) => el('li', '', `${p.clock}  ${exchangeWords(p.call, p.report, p.field, p.warn === true) || '–'}`)),
    );
  }

  ago(age) {
    const a = Math.max(0, age);
    return a < 60 ? this.t('ago_s', Math.round(a)) : this.t('ago_min', Math.round(a / 60));
  }

  /**
   * The listening value of the DX station: the caption, the frequency at 36 px and the age beside it, dimmed from 120 s on
   * (the program's `listen_color`). `QRX` says the station does not listen: no caption (RU5-13). Called with each update and
   * once a second, so the age counts.
   */
  renderDxListen(x) {
    const root = this.dx.root;
    const now = this.h.now();
    const l = x.listening;
    const qrx = !!l && l.text.startsWith('QRX');
    const cap = root.querySelector('#dx-listen-cap');
    cap.hidden = qrx;
    cap.textContent = this.t('card_dx_listen_caption');
    const box = root.querySelector('#dx-listens');
    if (!l) {
      box.replaceChildren(Object.assign(document.createElement('span'), { className: 'dx-none', textContent: this.t('card_dx_listens_none') }));
      return;
    }
    const age = now - l.t;
    const val = Object.assign(document.createElement('span'), { className: age >= 120 ? 'dx-val stale' : 'dx-val', textContent: l.text, title: this.t('card_dx_listens', l.text, this.ago(age)) });
    const ageEl = Object.assign(document.createElement('small'), { className: 'dx-age', textContent: `(${this.ago(age)})` });
    box.replaceChildren(val, ' ', ageEl);
  }

  renderDx(x) {
    const root = this.dx.root;
    root.querySelector('#dx-free').hidden = !x.free;
    root.querySelector('#dx-free span').textContent = this.t('card_dx_free');
    this.renderDxListen(x);
    // the caption row under the title: the DX station's report, once it was heard (T39.54, as the program)
    const rst = root.querySelector('#dx-rst');
    rst.hidden = !x.rst;
    rst.textContent = x.rst ? `${this.t('card_rst')} ${x.rst}` : '';
    root.querySelector('#dx-rate').textContent = this.t('card_dx_rate', x.rate_per_hour === null ? '—' : String(x.rate_per_hour));
    const sug = root.querySelector('#dx-suggest');
    sug.hidden = !x.suggest;
    if (x.suggest) {
      sug.querySelector('span').textContent = this.t('card_dx_suggest', x.suggest);
      sug.querySelector('button').textContent = this.t('card_dx_suggest_btn');
    }
    root.querySelector('#dx-worked-title').textContent = this.t('card_dx_worked');
    root.querySelector('#dx-worked').dataset.empty = this.t('none');
    root.querySelector('#dx-worked').replaceChildren(
      ...x.worked.filter((w) => displayWorthy(w.call)).map((w) => {
        const li = el('li', `${w.mine ? 'mine' : ''}${w.partial ? ' partial' : ''}`, `${w.clock}  ${w.call}  ${w.country || ''}`);
        // a long country name is cut with an ellipsis; the tooltip has all of it
        li.title = `${w.clock}  ${w.call}  ${w.country || ''}\n${this.t('card_copy_tip')}`;
        li.addEventListener('click', () => this.h.copy(w.call));
        return li;
      }),
    );
  }
}
