// The "Radar" card of the Contest area (M50, T50.1 and T50.2): the stations of the received slice, CW and RTTY on equal terms, with the pitch, the
// callsign (with its uncertainty), the speed or the baud rate and shift, the level, the age of the last reading and the phase of the newest
// transmission with what it is read from. The rows come from the session (`WebSession.take_radar`, `cw_lang::radar`: the same code the program runs);
// this file draws them and words them. It shows observations: nothing here says who answered whom, and a phase that is a supposition says so.

import { oneDecimal } from './stations.js';
import { mapRange, pinX, pinLevels, stripHeight, tickStep, detailStation, PIN_STEP_PX, PIN_WIDTH_PX } from './radar-map.js';
import { GROUP_GLYPH } from './cardkit.js';

/** How long a held button may keep a new list waiting, ms: a release the page never hears of must not stop the Radar. */
export const PRESS_HOLD_MS = 2000;

/**
 * Keeps a card still while one of its buttons is held down with the mouse, a finger or the space bar. A new list puts new buttons in the place of the
 * old ones, and the browser sends a click only when the press and the release meet the same element: with several lists a second most clicks of a mouse
 * were lost. `run(draw)` draws at once, or after the release and its click; of the drawings that wait only the newest one is done.
 */
export class PressGate {
  constructor(roots, now = () => performance.now()) {
    this.now = now;
    this.since = null; // when the button went down, null while none is held
    this.waiting = null;
    this.timer = null;
    const down = () => {
      clearTimeout(this.timer);
      this.since = this.now();
    };
    const up = (ms) => {
      if (this.since === null) return;
      clearTimeout(this.timer);
      this.timer = setTimeout(() => this.release(), ms);
    };
    const all = [roots].flat();
    for (const root of all) {
      root.addEventListener('pointerdown', (e) => { if (e.isPrimary && e.button === 0 && e.target.closest('button')) down(); });
      root.addEventListener('keydown', (e) => { if (e.key === ' ' && !e.repeat && e.target.closest('button')) down(); });
    }
    const win = all[0].ownerDocument.defaultView;
    // the click comes after these: at once for the mouse and the space bar, a moment later for a finger
    win.addEventListener('pointerup', () => up(60), true);
    win.addEventListener('click', () => up(0), true);
    win.addEventListener('keyup', (e) => { if (e.key === ' ') up(0); }, true);
    win.addEventListener('pointercancel', () => up(0), true);
    win.addEventListener('blur', () => up(0)); // of the window alone: the one of an element does not bubble, and a press moves the focus
  }

  /** Draws now, or after the release while a button is held down. */
  run(draw) {
    if (this.since !== null && this.now() - this.since < PRESS_HOLD_MS) {
      this.waiting = draw;
      return;
    }
    this.since = null;
    this.waiting = null;
    draw();
  }

  /** The button is up: the drawing that waits is done. */
  release() {
    const draw = this.waiting;
    this.since = null;
    this.waiting = null;
    draw?.();
  }
}

/**
 * Rebuilds `root` with `rebuild()` and gives the keyboard focus back (T66.11): the Radar and its queue are drawn anew at every list, so the element
 * that had the focus is found again by its `data-fk` key (`pin:3`, `line:3`, `qb:next`). When its station is gone, the line that stands in the place of
 * the old one takes the focus (the first line may be out of the scrolled list), or the pin that is the tab stop of the map, as in the program; of the
 * buttons the first one that is on. The focus never falls to the page.
 */
export function keepFocus(root, rebuild) {
  const active = typeof document !== 'undefined' ? document.activeElement : null;
  const held = active && root.contains(active) ? active.closest('[data-fk]') : null;
  const key = held?.dataset.fk ?? null;
  const kind = key?.split(':')[0];
  const doc = root.ownerDocument;
  const alike = () => [...doc.querySelectorAll('[data-fk]')].filter((e) => !e.disabled && e.dataset.fk.startsWith(`${kind}:`));
  const place = kind === 'line' ? alike().indexOf(held) : 0;
  rebuild();
  if (!key) return;
  if (doc.activeElement && doc.activeElement !== doc.body && doc.activeElement !== active && root.contains(doc.activeElement)) return;
  const all = alike();
  const heir = kind === 'pin' ? all.find((e) => e.tabIndex === 0) : all[Math.min(place, all.length - 1)];
  const next = doc.querySelector(`[data-fk="${key}"]:not(:disabled)`) ?? heir;
  if (next && next !== doc.activeElement) next.focus({ preventScroll: true });
}

/**
 * The pin the arrow key moves to on the map (T66.11): the pins in the order of their pitch, `from` the channel that has the focus; `ArrowLeft` /
 * `ArrowUp` the lower one, `ArrowRight` / `ArrowDown` the higher one, `Home` / `End` the ends. Null for another key.
 */
export function pinStep(pins, from, key) {
  const order = [...pins].sort((a, b) => a.freq_hz - b.freq_hz || a.channel - b.channel).map((p) => p.channel);
  if (order.length === 0) return null;
  const at = order.indexOf(from);
  // a start that is not on the map: the lowest pin (End: the highest), as `radar_map_ui::pin_step` of the program (review T66.12)
  if (at < 0) return key === 'End' ? order[order.length - 1] : ['ArrowLeft', 'ArrowUp', 'ArrowRight', 'ArrowDown', 'Home'].includes(key) ? order[0] : null;
  switch (key) {
    case 'ArrowLeft':
    case 'ArrowUp':
      return order[Math.max(0, at - 1)];
    case 'ArrowRight':
    case 'ArrowDown':
      return order[Math.min(order.length - 1, at + 1)];
    case 'Home':
      return order[0];
    case 'End':
      return order[order.length - 1];
    default:
      return null;
  }
}

/** The mark of a freshness: a shape besides the colour, and the key of its word. */
export function freshnessMark(f, closed) {
  if (closed) return ['×', 'radar_closed'];
  return { live: ['●', 'radar_live'], recent: ['◐', 'radar_recent'], old: ['○', 'radar_old'], stopped: ['■', 'radar_stopped'] }[f] || ['?', null];
}

/** The words of a forecast of the end of a QSO (T50.5): `probable end in 4–7 s` (one number when the two ends are the same). */
export function forecastText(f, t) {
  return t('fc_label', f.from_s >= f.to_s ? String(f.to_s) : `${f.from_s}\u2013${f.to_s}`);
}

/** Whether the forecast of the end of a QSO is switched on (a setting, off by default). */
export function readForecastOn(store) {
  return store.get('radar_forecast', '0') === '1';
}

/** The mark of the fold button and the key of its tooltip: `▾` while the card is open (a click folds it), `▸` while it is folded. */
export function radarFoldMark(folded) {
  return folded ? ['▸', 'radar_expand'] : ['▾', 'radar_collapse'];
}

/** The age of a reading ("12 s ago", "2 min ago"; `t` translates a key of strings.js), `''` before the first reading. */
export function ageText(age, t) {
  if (age === null || age === undefined) return '';
  if (age < 0.5) return t('radar_ongoing'); // a station heard this second is "now", not "0 s ago" (review T66.12; the program's `ago_text`)
  return age < 60 ? t('ago_s', Math.round(age)) : t('ago_min', Math.round(age / 60));
}

/** The age of a reading in the units alone (`2 s`, `3 min`), for the narrow column of the list; `''` before the first reading. */
export function shortAge(age) {
  if (age === null || age === undefined) return '';
  return age < 60 ? `${Math.round(age)} s` : `${Math.round(age / 60)} min`;
}

/** The key of the word of a phase kind. */
export function phaseKey(kind) {
  return { cq: 'radar_phase_cq', exchange: 'radar_phase_exchange', repeat: 'radar_phase_repeat', closing: 'radar_phase_closing' }[kind] || 'radar_phase_none';
}

/** The key of the words of what a phase is read from. */
export function sourceKey(source) {
  return { words: 'radar_src_words', automaton: 'radar_src_automaton', words_and_station: 'radar_src_station' }[source] || null;
}

/** The word of an event pill (M66, T66.5): the word of the phase, with `?` after a supposition (a probable end is not what the words say), and `×n`
 *  when it stands for `n` transmissions in a row. */
export function pillText(e, t) {
  const w = t(phaseKey(e.kind));
  const word = isSupposition(e.kind) ? `${w}?` : w;
  return e.count > 1 ? `${word} \u00d7${e.count}` : word;
}

/** The score as the details card words it: without the reason "probably ends the contact" while the line of the phase says the probable end already
 *  (UX review of M66, 2026-12-21; the program's `detail_score`). */
export function detailScore(score, phase) {
  if (!score || phase?.kind !== 'closing') return score;
  const keep = (rs) => (rs || []).filter((x) => x.kind !== 'ending');
  return { ...score, reasons: keep(score.reasons), caveats: keep(score.caveats) };
}

/** The most pills of events a details card shows. */
export const PILLS_MAX = 3;

/** The pills of the events of a row (UX review of M66, 2026-12-21): the newest first, at most `PILLS_MAX`, equal phases in a row folded into one with a
 *  count, without the newest event while it is the phase the row shows. The twin of `cw_lang::radar::event_pills`. */
export function eventPills(events, phase) {
  const newest = [...(events || [])].reverse();
  if (phase && newest.length && newest[0].kind === phase.kind) newest.shift();
  const out = [];
  for (const e of newest) {
    const last = out[out.length - 1];
    if (last && last.kind === e.kind) last.count++;
    else if (out.length === PILLS_MAX) break;
    else out.push({ kind: e.kind, count: 1, quote: e.quote });
  }
  return out;
}

/** Whether a phase is a conclusion (it is worded as "probably") rather than what the words say. */
export function isSupposition(kind) {
  return kind === 'closing';
}

/** The callsign of a row: `DL1ABC`, `DL1ABC?` when it is not sure, `—` when the tracker has none. */
export function callText(call) {
  if (!call) return '—';
  return call.uncertain ? `${call.text}?` : call.text;
}

/** The speed of a CW row (`24 WPM`), the baud rate and the shift of an RTTY row (`45,45 Bd / 170 Hz`), a dash for a reading that is not there. */
export function rateText(r, comma = false) {
  if (r.mode === 'rtty') {
    const baud = r.baud === null || r.baud === undefined ? '—' : String(Math.round(r.baud * 100) / 100).replace('.', comma ? ',' : '.');
    const shift = r.shift_hz === null || r.shift_hz === undefined ? '—' : String(Math.round(r.shift_hz));
    return `${baud} Bd / ${shift} Hz`;
  }
  return r.wpm === null || r.wpm === undefined ? '— WPM' : `${Math.round(r.wpm)} WPM`;
}

/** The level of a row (`15,5 dB`), a dash when there is no reading (an RTTY row has none). */
export function levelText(r, comma = false) {
  return r.snr_db === null || r.snr_db === undefined ? '— dB' : `${oneDecimal(r.snr_db, comma)} dB`;
}

// Smart S&P (M50, T50.3): the score of a row comes from `cw_lang::sap` (the same code the program runs); this file words it.

/** The levels of the own speed, WPM (as the Learn area: 10, 18, 28), the range and the default. */
export const SAP_LEVELS = { beginner: 10, intermediate: 18, advanced: 28 };
export const SAP_WPM_RANGE = [5, 60];
export const SAP_STRATEGIES = ['easy', 'fast', 'quiet'];

/** The preferences kept in `store`: the own speed (put into its range, 18 when it is not a number) and the strategy (`easy` when it is not known). */
export function readSapProfile(store) {
  const w = Number(store.get('sap_own_wpm', '18'));
  const own = Number.isFinite(w) ? Math.min(SAP_WPM_RANGE[1], Math.max(SAP_WPM_RANGE[0], w)) : 18;
  const st = store.get('sap_strategy', 'easy');
  return { own_wpm: own, strategy: SAP_STRATEGIES.includes(st) ? st : 'easy' };
}

/** The mark of a station in the queue (`P` or the place 1 to 3), `null` for one that is not in it. */
export function queueTag(queue, channel) {
  if (!queue) return null;
  if (queue.pinned === channel) return 'P';
  const i = (queue.slots || []).indexOf(channel);
  return i >= 0 ? String(i + 1) : null;
}

/** The place of a station in the lists of the card: the pinned one, the queue 1 to 3, then all the others (`QueueView::rank` of the program). */
export function queueRank(queue, channel) {
  const tag = queueTag(queue, channel);
  return tag === null ? Infinity : tag === 'P' ? 0 : Number(tag);
}

/** The time left of the window to call (`6 s left`), the whole seconds the session counts (T50.10, P1); `null` outside the window group. */
export function leftText(score, t) {
  return score && score.window_left_s !== null && score.window_left_s !== undefined ? t('sap_window_left', score.window_left_s) : null;
}

/**
 * Whether the own speed is asked for (T50.10, P4): the speed counts for CW rows only, so with the RTTY receiver on and no CW row in the list
 * the card does not ask for it (the program's `cw_lang::sap::own_tempo_applies`; "Band" mode has CW rows and keeps it).
 */
export function ownTempoApplies(rows, rttyReceiver) {
  return !rttyReceiver || (rows || []).some((r) => r.mode !== 'rtty');
}

/** The station the compact bar names as the next one: the choice, else the pinned station, else the first proposal (the program's `QueueView::next_station`). */
export function nextStation(q) {
  if (!q) return null;
  const pick = [q.selected, q.pinned, (q.slots || [])[0]].find((x) => x !== null && x !== undefined);
  return pick === undefined ? null : pick;
}

/** The keys of the words that say whether a station can be called (`Free` of `cw_lang::chase`; the program's `next_ui::free_text`). */
const FREE_KEYS = { waiting: 'next_free_waiting', calling_cq: 'next_free_cq', repeats_cq: 'next_free_repeats', ending: 'next_free_ending', in_contact: 'next_free_busy' };
/** Whether the station can be called now or in a moment. */
export const isFree = (free) => ['waiting', 'calling_cq', 'repeats_cq', 'ending'].includes(free);
/** Whether the station can be called, in words. */
export function freeText(free, t) {
  return t(FREE_KEYS[free] || 'next_free_unknown');
}

/** The level of a station in words, empty without one. */
export function heardText(r, t) {
  return r.snr_db === null || r.snr_db === undefined ? '' : t('next_heard', String(Math.round(r.snr_db)));
}

/** The callsign on the card of the next stations: `?` after one that is not sure, and for a station without one. */
function nextCall(r) {
  return r?.call ? `${r.call.text}${r.call.uncertain ? '?' : ''}` : '?';
}

/** The places of the card: the pinned station and the queue, `n` of them, the next station always among them (the program's `next_ui::places`). */
export function nextPlaces(q, n) {
  if (!q) return [];
  const all = [...(q.pinned !== null && q.pinned !== undefined ? [q.pinned] : []), ...(q.slots || [])];
  const from = Math.max(0, Math.max(0, all.indexOf(nextStation(q))) + 1 - n);
  return all.slice(from, from + n);
}

/** What a station is called where its frequency does not stand beside it (the program's `next_ui::name_text`). */
const nameText = (r) => (r && !r.call ? `${Math.round(r.freq_hz)}\u00a0Hz` : nextCall(r));

/** A station that was left out, in words (the program's `next_ui::away_text`). */
export function awayText(a, rows, t) {
  const name = nameText((rows || []).find((r) => r.channel === a.channel));
  return `${name} \u00b7 ${a.left_s === null || a.left_s === undefined ? t('next_away_cq') : `${a.left_s} s`}`;
}

/** Whether the next station can be called now, as a fact: only then is the line of the compact bar green (the program's `next_ui::next_is_free`). */
export function nextIsFree(data) {
  const ch = nextStation(data?.sap?.queue);
  return (data?.sap?.scores || []).find((x) => x.channel === ch)?.free === 'waiting';
}

/** The lines of the compact bar with the next station, the longest first (the program's `next_ui::bar_lines`); none while there is no next station. */
export function nextLines(data, t) {
  const q = data?.sap?.queue;
  const ch = nextStation(q);
  const r = ch === null ? undefined : (data.rows || []).find((x) => x.channel === ch);
  if (!r) return [];
  const sc = (data.sap.scores || []).find((x) => x.channel === ch);
  const free = { in_contact: () => t('bar_busy'), waiting: () => t('bar_free'), ending: () => `${t('bar_free')}?`, calling_cq: () => freeText('calling_cq', t), repeats_cq: () => freeText('repeats_cq', t) }[sc?.free]?.() ?? '';
  const head = `${nextCall(r)}  ${Math.round(r.freq_hz)}\u00a0Hz`;
  const line = (...parts) => t('bar_next', parts.filter(Boolean).join('  '));
  const left = leftText(sc, t);
  return [...new Set([line(head, heardText(r, t), free, left), line(head, free, left), line(head), `\u25b6 ${head}`])];
}

/** The key of the word of a group. */
export function groupKey(g) {
  return { window: 'sap_group_window', prepare: 'sap_group_prepare', watch: 'sap_group_watch' }[g] || 'sap_group_watch';
}

/** The words of a reason (`r.value` fills the `{}`: whole numbers for the speed and the counts, one decimal for dB). */
export function reasonText(r, t, comma = false) {
  const whole = r.value === null || r.value === undefined ? '—' : String(Math.round(r.value));
  const db = r.value === null || r.value === undefined ? '—' : oneDecimal(r.value, comma);
  switch (r.kind) {
    case 'tempo_ok': case 'tempo_fast': case 'tempo_slow': case 'cq_repeat': case 'doubt':
      return t(`sap_r_${r.kind}`, whole);
    case 'strong': case 'weak':
      return t(`sap_r_${r.kind}`, db);
    default:
      return t(`sap_r_${r.kind}`);
  }
}

/**
 * The words of the score of a row (`null` for a row outside the scoring): `{head, group, left, reasons: [[text, fact]], caveats}`. The head is the group
 * word: the points and their components order the queue and are not shown.
 */
export function sapTexts(score, t, comma = false) {
  if (!score || score.outside) return null;
  return {
    head: t(groupKey(score.group)),
    group: score.group,
    left: leftText(score, t),
    reasons: score.reasons.map((r) => [reasonText(r, t, comma), r.fact]),
    caveats: score.caveats.map((r) => reasonText(r, t, comma)),
  };
}

/**
 * The list of the card in `root` (a `ul`); `t` translates, `comma()` says whether the language writes the decimal comma. `summary` (a `span`) gets the number
 * of the rows, which the folded card shows in place of them. A row is not interactive: the list is read, not operated.
 */
export class RadarView {
  /** The place of a row in the queue (`P`, `1` to `3`) or null. */
  tagOf(channel) {
    return queueTag(this.data?.sap?.queue, channel);
  }

  constructor(root, t, comma = () => false, summary = null, listening = () => true, opts = {}) {
    this.windowHz = opts.windowHz || (() => null); // the window of the waterfall, [from, to] in Hz
    this.pills = opts.pills || (() => false); // the pills of the events stand in the details card while the labels of the waterfall are on (M66, T66.5)
    this.opening = opts.opening || (() => false); // a receiver is being opened: an empty card says that
    this.act = opts.act || (() => {}); // (kind, channel, epoch) of the queue, as the buttons of the queue
    this.onShown = opts.onShown || (() => {}); // the card shows another station after a click outside the queue: its label on the waterfall follows
    this.shown = null; // the channel of the station the card shows (its pin and its label on the waterfall are filled)
    this.mapLabel = opts.mapLabel || (() => ''); // the name of the map for a screen reader
    this.rowsScroll = opts.rowsScroll || (() => false); // a low window: the rows scroll on their own and are a tab stop (T57.4)
    this.pinFocus = null; // the channel of the pin that is the tab stop of the map (the arrows move it)
    this.focus = null; // a pin outside the queue that was clicked: { channel, selected } (dropped when the choice of the queue changes)
    this.lines = null; // the list of the lines (`linesList`)
    this.reveal = false; // the next list brings the line of the station shown into view (`revealChosen`)
    this.width = 0;
    if (typeof ResizeObserver !== 'undefined') {
      new ResizeObserver(() => {
        const w = this.stripWidth();
        if (Math.abs(w - this.width) > 8 && this.data) this.render();
      }).observe(root.parentElement || root);
    }
    this.listening = listening; // false while nothing is received: an empty card says so, not "waiting for a signal" (T57.1, D7)
    this.root = root;
    this.t = t;
    this.comma = comma;
    this.summary = summary;
    this.data = null;
  }

  /** The newest list (`take_radar`) or null to forget it. */
  setData(data) {
    this.data = data;
    this.render();
    this.revealWaiting();
  }

  /** Brings the line the queue has chosen into view; a folded card has no list, and the request waits until it is open again. */
  revealWaiting() {
    if (!this.reveal || this.lines?.getClientRects().length === 0) return;
    this.showLine(this.shown);
    this.reveal = false;
  }

  render() {
    keepFocus(this.root, () => this.draw());
  }

  /**
   * The next list shows the choice of the queue, its line in view: after "Next", "Pin", "Skip" and "Back", which may choose a line above or under what is
   * seen. A new list alone moves nothing.
   */
  revealChosen() {
    this.focus = null; // the action was one of the queue: a station outside it that was clicked before is not shown any more
    this.reveal = true;
  }

  /** The card shows the choice of the queue again, its line in view: a click on its label on the waterfall while a station outside the queue is shown. */
  showChoice() {
    this.focus = null;
    this.render();
    this.onShown();
    this.reveal = true;
    this.revealWaiting();
  }

  /** Brings the line of a station into view, in the list that scrolls on its own and nowhere else: the panel around the cards stands. */
  showLine(channel) {
    const { lines } = this;
    const line = lines?.querySelector(`[data-ch="${channel}"]`)?.getBoundingClientRect();
    if (!line) return;
    // what is seen of the list: the panel may cut it at its lower or upper edge
    const [box, pane] = [lines, lines.closest('#side') ?? lines].map((e) => e.getBoundingClientRect());
    const [from, to] = [Math.max(box.top, pane.top), Math.min(box.bottom, pane.bottom)];
    if (line.top < from) lines.scrollTop -= from - line.top;
    else if (line.bottom > to) lines.scrollTop += Math.min(line.bottom - to, line.top - from);
  }

  /**
   * The wheel over the list that scrolls on its own: while the panel cuts the list at the edge the wheel goes to, the panel moves first, up to that edge,
   * and only then the lines. The lines moved behind a gap of one or two
   * of them, and [1] was gone from view.
   */
  wheel(e) {
    const { lines } = this;
    const pane = lines?.closest('#side');
    if (!pane || !e.cancelable || e.ctrlKey || e.shiftKey || !e.deltaY || lines.scrollHeight <= lines.clientHeight) return;
    const [box, seen] = [lines, pane].map((x) => x.getBoundingClientRect());
    const cut = e.deltaY > 0 ? box.bottom - seen.bottom : seen.top - box.top;
    if (cut < 1) return;
    const step = Math.abs(e.deltaY) * [1, 16, seen.height][e.deltaMode]; // pixels, lines or pages
    const from = pane.scrollTop;
    pane.scrollTop += Math.sign(e.deltaY) * Math.min(step, Math.ceil(cut));
    if (pane.scrollTop !== from) e.preventDefault();
  }

  /**
   * The list of the lines, in its frame, the last item of the card. The card is drawn anew at every list, up to 11 times a second; this list is made once
   * and only its lines change: it keeps its scroll position, also under a finger that scrolls it and while its scroll bar is dragged.
   */
  linesList() {
    if (!this.lines) {
      this.lines = document.createElement('ul');
      this.lines.className = 'rd-rows-list';
      this.lines.dataset.fk = 'rows';
      this.lines.addEventListener('wheel', (e) => this.wheel(e), { passive: false });
      const frame = document.createElement('li');
      frame.className = 'rd-rows';
      frame.setAttribute('role', 'none');
      frame.append(this.lines);
    }
    return this.lines;
  }

  draw() {
    const t = this.t;
    const rows = this.data ? this.data.rows : [];
    this.root.hidden = rows.length === 0;
    this.root.classList.add('rd-newlook');
    // the list is a frame of the map, the details and the list of lines (review T66.12)
    this.root.setAttribute('role', 'none');
    // measured while the card is whole: without its map and details the panel around it is shorter, and a layout then takes its scroll position away
    if (rows.length) this.width = this.stripWidth() || 360;
    else this.lines = this.shown = null;
    const frame = this.lines?.parentElement;
    for (const e of [...this.root.children]) if (e !== frame) e.remove();
    if (rows.length) this.renderMap(rows);
    if (this.summary) this.summary.textContent = rows.length === 0 ? t(this.opening() ? 'sdr_link_connecting' : this.listening() ? 'stations_none' : 'radar_idle') : t('radar_summary', rows.length);
  }

  /** The width of the map strip, px: the list is laid out in its parent (`display: contents`), so the parent is measured. */
  stripWidth() {
    const box = getComputedStyle(this.root).display === 'contents' ? this.root.parentElement : this.root;
    return Math.round(box ? box.clientWidth : 0);
  }

  /** The group of a station (`window`, `prepare`, `watch`) or `outside` when it is not scored. */
  groupOf(channel) {
    const sc = this.scoreOf(channel);
    return !sc || sc.outside ? 'outside' : sc.group;
  }

  /** The name of a pin and of a line of the list: the callsign, the pitch and the group. */
  stationName(r) {
    const g = this.groupOf(r.channel);
    return `${callText(r.call)}  ${Math.round(r.freq_hz)}\u00a0Hz  ${g === 'outside' ? '' : this.t(groupKey(g))}`.trim();
  }

  /**
   * What a click on a pin or a line of the list does: a station of the queue is the queue's choice; any other one is only shown in the details card.
   * A pin carries no callsign, so the line of its station comes into view; a click on a line moves nothing.
   */
  pick(channel, pin = false) {
    const q = this.data?.sap?.queue;
    if (queueTag(q, channel)) {
      this.focus = null;
      this.act('select', channel, q.epoch);
    } else {
      this.focus = { channel, selected: q?.selected ?? null };
    }
    this.render();
    this.onShown();
    if (pin) this.showLine(channel);
  }

  /** The card (M66, T66.3): the map strip with the pins, the details card of one station and the list of one line each. */
  renderMap(rows) {
    const t = this.t;
    const q = this.data?.sap?.queue;
    if (this.focus && this.focus.selected !== (q?.selected ?? null)) this.focus = null;
    const shown = detailStation(rows, q, this.focus?.channel ?? null);
    this.shown = shown;
    const scoreOf = (r) => this.scoreOf(r.channel);
    // the queue first in the order of its numbers ([P], [1], [2], [3]), then by points, then by channel; the first ones sit lowest on the map
    const order = [...rows].sort((a, b) => {
      const [qa, qb] = [queueRank(q, a.channel), queueRank(q, b.channel)];
      if (qa !== qb) return qa - qb;
      return (scoreOf(b)?.points ?? 0) - (scoreOf(a)?.points ?? 0) || a.channel - b.channel;
    });
    const range = mapRange(order.map((r) => r.freq_hz), this.windowHz());
    const xs = order.map((r) => pinX(r.freq_hz, range));
    const levels = pinLevels(xs, this.width);
    const axisH = 20;
    const li = document.createElement('li');
    li.className = 'rd-maprow';
    const map = document.createElement('div');
    map.className = 'rd-map';
    map.style.height = `${stripHeight(levels) + axisH + 6 + 9}px`; // 9: the mark of the next station over its pin
    const win = this.windowHz();
    if (win && win[1] > range[0] && win[0] < range[1]) {
      const frame = document.createElement('div');
      frame.className = 'rd-window';
      frame.style.left = `${pinX(Math.max(win[0], range[0]), range) * 100}%`;
      frame.style.right = `${(1 - pinX(Math.min(win[1], range[1]), range)) * 100}%`;
      map.append(frame);
    }
    const axis = document.createElement('div');
    axis.className = 'rd-axis';
    axis.style.bottom = `${axisH - 2}px`;
    map.append(axis);
    const step = tickStep(range, this.width);
    for (let hz = Math.ceil(range[0] / step) * step; hz <= range[1] + 1e-6; hz += step) {
      const x = pinX(hz, range);
      const tick = document.createElement('span');
      tick.className = `rd-tick${x < 0.04 ? ' first' : x > 0.96 ? ' last' : ''}`;
      tick.style.left = `${x * 100}%`;
      tick.textContent = String(Math.round(hz));
      tick.setAttribute('aria-hidden', 'true');
      map.append(tick);
    }
    const stems = [];
    const pins = [];
    order.forEach((r, i) => {
      const g = this.groupOf(r.channel);
      const tag = queueTag(q, r.channel);
      const b = document.createElement('button');
      b.type = 'button';
      b.className = `rd-pin rd-p-${g}`;
      b.dataset.ch = String(r.channel);
      b.setAttribute('aria-pressed', String(shown === r.channel));
      // the pin carries its place in the queue or the shape of its group; the callsign and the pitch are its name (the mock-up "A · Pas widma")
      b.textContent = tag || GROUP_GLYPH[g];
      // the shape of the group larger than a digit of the queue: at 12 px ○ and ◐ told little apart at night (review T66.12)
      if (!tag) b.classList.add('rd-p-glyph');
      const name = this.stationName(r);
      b.title = name;
      b.setAttribute('aria-label', name);
      const pinW = PIN_WIDTH_PX - 4;
      const cx = xs[i] * this.width;
      const left = Math.min(Math.max(cx - pinW / 2, 0), Math.max(0, this.width - pinW));
      b.style.left = `${left}px`;
      const bottom = axisH + 4 + levels[i] * PIN_STEP_PX;
      b.style.bottom = `${bottom}px`;
      b.addEventListener('click', () => this.pick(r.channel, true));
      b.dataset.fk = `pin:${r.channel}`;
      // the map is one tab stop (T66.11): one pin takes Tab, the arrows go from pin to pin by pitch (the UX review of M66 asked for no tab stop
      // per pin, the list under the map has them all)
      b.tabIndex = -1;
      b.addEventListener('focus', () => {
        this.pinFocus = r.channel;
        // the focused pin is the tab stop of the map, also when the focus came back to it after a rebuild (review T66.12)
        for (const x of pins) x.tabIndex = x === b ? 0 : -1;
      });
      // the stem from the pin down to its pitch on the axis; all the stems go before all the pins, so that the stem of a pin on a higher floor
      // crosses no pin of the floors under it
      const stem = document.createElement('span');
      stem.className = `rd-stem rd-p-${g}`;
      stem.setAttribute('aria-hidden', 'true');
      stem.style.left = `${Math.round(cx)}px`;
      stem.style.bottom = `${axisH - 2}px`;
      stem.style.height = `${bottom - axisH + 2}px`;
      if (nextStation(q) === r.channel) {
        const mark = document.createElement('span');
        mark.className = 'rd-target'; // the program's triangle over the pin
        mark.setAttribute('aria-hidden', 'true');
        mark.style.left = `${left + pinW / 2}px`;
        mark.style.bottom = `${bottom + PIN_STEP_PX - 2}px`;
        stems.push(mark);
      }
      stems.push(stem);
      pins.push(b);
    });
    map.append(...stems, ...pins);
    const stop = [this.pinFocus, shown].find((c) => c !== null && c !== undefined && order.some((r) => r.channel === c)) ?? pinStep(order, null, 'Home');
    for (const b of pins) b.tabIndex = Number(b.dataset.ch) === stop ? 0 : -1;
    map.setAttribute('role', 'group');
    map.setAttribute('aria-label', this.mapLabel());
    map.addEventListener('keydown', (e) => {
      const from = Number(e.target.closest('.rd-pin')?.dataset.ch);
      const to = pinStep(order, Number.isFinite(from) ? from : stop, e.key);
      if (to === null) return;
      e.preventDefault();
      e.stopPropagation(); // the arrows of the map are not the keys of the page
      this.pinFocus = to;
      for (const b of pins) b.tabIndex = Number(b.dataset.ch) === to ? 0 : -1;
      pins.find((b) => Number(b.dataset.ch) === to)?.focus();
    });
    li.append(map);
    // the lines are a list of their own (review T66.12): the outer list is only a frame (`role=none`), and in a low window this list scrolls
    // and is a tab stop (T57.4)
    const lines = this.linesList();
    const frame = lines.parentElement;
    if (frame.parentElement !== this.root) this.root.append(frame);
    frame.before(li);
    const row = rows.find((r) => r.channel === shown);
    if (row) {
      const d = this.detailsItem(row);
      frame.before(d);
      factsLine(d.querySelector('.rd-dmeta'));
    }
    lines.setAttribute('aria-label', t('radar_title'));
    if (this.rowsScroll()) lines.tabIndex = 0;
    else lines.removeAttribute('tabindex');
    lines.replaceChildren(...order.map((r) => this.listItem(r, shown === r.channel)));
  }

  /**
   * The details card of one station (the mock-up "A · Pas widma"): the callsign large with the word of its group, the measures in one line, the bar of
   * the window left with the seconds, the phase in the frame of a fact or a supposition, the reasons as chips, the pills of the events.
   */
  detailsItem(r) {
    const t = this.t;
    const comma = this.comma();
    const g = this.groupOf(r.channel);
    const sc = this.scoreOf(r.channel);
    const sx = sapTexts(detailScore(sc, r.phase), t, comma);
    const closed = r.closed_for_s !== null && r.closed_for_s !== undefined;
    const [shape, key] = freshnessMark(r.freshness, closed);
    const base = this.rowItem(r);
    const li = document.createElement('li');
    li.className = 'rd-details';
    li.dataset.ch = String(r.channel);
    li.dataset.group = g;
    const el = (tag, cls, text) => {
      const e = document.createElement(tag);
      e.className = cls;
      if (text !== undefined) e.textContent = text;
      return e;
    };
    const head = el('div', 'rd-dhead');
    const call = el('span', 'rd-dcall', callText(r.call));
    if (r.call && r.call.uncertain) call.title = t('radar_call_unsure');
    if (r.call && r.call.in_book) call.classList.add('in-book');
    const word = g === 'outside' ? t(key || 'radar_old') : t(groupKey(g));
    // the group word with the seconds left beside it: no line of its own for them (UX review of M66, 2026-12-21); no points (T66.12b)
    const grp = el('span', `rd-dgroup rd-g-${g}`, [`${GROUP_GLYPH[g]} ${word}`, sx?.left].filter(Boolean).join(' · '));
    head.append(call, grp);
    li.append(head);
    // the facts: each one whole, a line breaks only between them
    const age = `${closed ? `${t('radar_closed')} · ` : ''}${ageText(closed ? r.closed_for_s : r.age_s, t)}`;
    const meta = el('div', 'rd-dmeta');
    // no level without a reading: "— dB" said nothing and took room (review T66.12, as the program)
    const level = r.snr_db === null || r.snr_db === undefined ? '' : levelText(r, comma);
    [`${Math.round(r.freq_hz)}\u00a0Hz`, rateText(r, comma), level, `${shape} ${age}`].filter((f) => f.trim()).forEach((f, i) => {
      // the separator goes with the fact after it; `factsLine` leaves it out at the start of a line (review T66.12)
      const span = el('span', 'rd-fact');
      if (i > 0) span.append(el('span', 'rd-sep', '  ·  '));
      span.append(f);
      if (i > 0) meta.append(document.createElement('wbr')); // the facts are whole (nowrap): the line may break only here
      meta.append(span);
    });
    meta.title = t('radar_level_tip');
    li.append(meta);
    if (sx && sc.window_left_s !== null && sc.window_left_s !== undefined) {
      const row = el('div', 'rd-dscore');
      const bar = el('div', 'rd-bar');
      bar.setAttribute('role', 'presentation');
      const fill = document.createElement('span');
      fill.style.width = `${Math.min(100, Math.max(0, (sc.window_left_s / 8) * 100))}%`;
      bar.append(fill);
      row.append(bar);
      li.append(row);
    }
    const line2 = base.querySelector('.rd-line2');
    if (line2) {
      if (r.phase) line2.classList.add(isSupposition(r.phase.kind) ? 'ck-suppose' : 'ck-fact');
      li.append(line2);
    }
    const fc = base.querySelector('.rd-forecast');
    if (fc) li.append(fc);
    if (sx && (sx.reasons.length || sx.caveats.length)) {
      const chips = el('div', 'rd-reasons');
      for (const [text, fact] of sx.reasons) {
        const c = el('span', `rd-chip${fact ? '' : ' guess'}`, text);
        if (!fact) c.title = t('radar_guess');
        chips.append(c);
      }
      for (const c of sx.caveats) chips.append(el('span', 'rd-chip caveat', c));
      chips.setAttribute('aria-label', `${t('sap_why')}`);
      li.append(chips);
    }
    // the pills of the events of the line (M66, T66.5; `eventPills`: newest first, folded, without the phase the card shows): a fact has a solid
    // frame, a supposition a dashed one and italics
    const pills = this.pills() ? eventPills(r.events, r.phase) : [];
    if (pills.length > 0) {
      const box = el('div', 'rd-pills');
      for (const e of pills) {
        const pill = el('span', `rd-pill ${isSupposition(e.kind) ? 'ck-suppose' : 'ck-fact'}`, pillText(e, this.t));
        pill.title = this.t('quoted', e.quote);
        box.append(pill);
      }
      li.append(box);
    }
    li.setAttribute('aria-label', base.getAttribute('aria-label'));
    // a low window shows the card in two lines (style.css, T57.4: the queue and the list stay in view); the phase and the reasons are in its tooltip
    li.title = [line2?.textContent, ...(sx ? [...sx.reasons.map(([x]) => x), ...sx.caveats] : [])].filter(Boolean).join('\n');
    return li;
  }

  /** One line of the list: the group bar with its shape and word, the mark of the queue, the pitch, the callsign, the age; a button that picks the station. */
  listItem(r, chosen) {
    const t = this.t;
    const g = this.groupOf(r.channel);
    const sc = this.scoreOf(r.channel);
    const li = document.createElement('li');
    li.className = 'rd-listitem';
    li.dataset.ch = String(r.channel);
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'ck-row rd-listline';
    b.dataset.group = g;
    b.setAttribute('aria-pressed', String(chosen));
    const closed = r.closed_for_s !== null && r.closed_for_s !== undefined;
    const word = g === 'outside' ? t(freshnessMark(r.freshness, closed)[1] || 'radar_old') : t(groupKey(g));
    // the shape and the colour bar show the group; its word is in the name of the line (the mock-up's line has no room for it, the details card says it)
    const mk = document.createElement('span');
    mk.className = 'ck-mark';
    mk.textContent = GROUP_GLYPH[g];
    const hid = document.createElement('span');
    hid.className = 'visually-hidden';
    hid.textContent = ` ${word}`;
    mk.append(hid);
    const tag = queueTag(this.data?.sap?.queue, r.channel);
    const age = closed ? '×' : shortAge(r.age_s);
    const parts = [
      ['rd-qtag', tag ? `[${tag}]` : ''],
      ['rd-freq', `${Math.round(r.freq_hz)}\u00a0Hz`],
      ['rd-call', callText(r.call)],
      ['rd-age', age.replace(' ', '\u00a0')],
    ];
    b.append(mk);
    for (const [cls, text] of parts) {
      const s = document.createElement('span');
      s.className = cls;
      s.textContent = text;
      b.append(s);
    }
    b.setAttribute('aria-label', `${callText(r.call)}, ${Math.round(r.freq_hz)} Hz, ${word}`);
    b.addEventListener('click', () => this.pick(r.channel));
    b.dataset.fk = `line:${r.channel}`;
    li.append(b);
    return li;
  }

  /** The score of the row of `channel` in the newest list, `undefined` without one. */
  scoreOf(channel) {
    return this.data?.sap?.scores?.find((x) => x.channel === channel);
  }

  /** The third line of a row (T50.3): the group, the reasons (a supposition in italics and named so), the notes. */
  sapLine(sx) {
    const t = this.t;
    const line = document.createElement('div');
    line.className = 'rd-line3';
    const head = document.createElement('span');
    head.className = `rd-group rd-g-${sx.group}`;
    head.textContent = sx.head;
    line.append(head, ' ');
    // the time left of the window (T50.10, P1): beside the head, apart from it so that the line may break before the time
    if (sx.left) {
      const left = document.createElement('span');
      left.className = `rd-left rd-g-${sx.group}`;
      left.textContent = sx.left;
      line.append(left, ' ');
    }
    const add = (cls, text, title) => {
      const e = document.createElement('span');
      e.className = cls;
      e.textContent = text;
      if (title) e.title = title;
      line.append(e, ' '); // a space between the pieces: the line may break there, not inside a word
    };
    if (sx.reasons.length) add('rd-label', `${t('sap_why')}:`);
    for (const [text, fact] of sx.reasons) add(fact ? 'rd-reason' : 'rd-reason guess', text, fact ? '' : t('radar_guess'));
    if (sx.caveats.length) add('rd-label', `${t('sap_care')}:`);
    for (const c of sx.caveats) add('rd-caveat', c);
    return line;
  }

  /** One row: the first line is the measures, the second the phase with its evidence (or the end of the text when no phase is sure). */
  rowItem(r) {
    const t = this.t;
    const comma = this.comma();
    const closed = r.closed_for_s !== null && r.closed_for_s !== undefined;
    const [shape, key] = freshnessMark(r.freshness, closed);
    const li = document.createElement('li');
    li.className = `radar-row rd-${closed ? 'closed' : r.freshness}`;
    li.dataset.ch = String(r.channel);
    const first = document.createElement('div');
    first.className = 'rd-line1';
    const mark = document.createElement('span');
    mark.className = 'rd-mark';
    mark.setAttribute('aria-hidden', 'true');
    mark.textContent = shape;
    const word = document.createElement('span');
    word.className = 'visually-hidden';
    word.textContent = key ? t(key) : '';
    const tag = this.tagOf(r.channel);
    if (tag) {
      const q = document.createElement('span');
      q.className = 'rd-qtag';
      q.textContent = `[${tag}]`;
      first.append(q);
    }
    first.append(mark, word);
    const parts = [
      ['rd-freq', `${Math.round(r.freq_hz)} Hz`],
      ['rd-call', callText(r.call)],
      ['rd-rate', rateText(r, comma)],
      ['rd-level', levelText(r, comma)],
      ['rd-age', `${closed ? `${t('radar_closed')} · ` : ''}${ageText(closed ? r.closed_for_s : r.age_s, t)}`],
    ];
    for (const [cls, text] of parts) {
      const s = document.createElement('span');
      s.className = cls;
      s.textContent = text;
      first.append(s);
    }
    if (r.call && r.call.in_book) first.querySelector('.rd-call').classList.add('in-book');
    if (r.call && r.call.uncertain) first.querySelector('.rd-call').title = t('radar_call_unsure');
    first.querySelector('.rd-level').title = t('radar_level_tip');
    li.append(first);

    const second = document.createElement('div');
    second.className = 'rd-line2';
    if (r.phase) {
      const p = r.phase;
      const sup = isSupposition(p.kind);
      const head = document.createElement('span');
      head.className = `rd-phase${sup ? ' guess' : ''}`;
      head.textContent = p.ongoing ? `${t(phaseKey(p.kind))} · ${t('radar_ongoing')}` : t(phaseKey(p.kind));
      const how = document.createElement('span');
      how.className = 'rd-how';
      how.textContent = `${sup ? t('radar_guess') : t('radar_fact')}${sourceKey(p.source) ? `: ${t(sourceKey(p.source))}` : ''}`;
      const quote = document.createElement('span');
      quote.className = 'rd-quote';
      quote.textContent = t('quoted', p.quote);
      second.append(head, how, quote);
    } else {
      const none = document.createElement('span');
      none.className = 'rd-phase none';
      none.textContent = t('radar_phase_none');
      second.append(none);
      if (r.tail) {
        const quote = document.createElement('span');
        quote.className = 'rd-quote';
        quote.textContent = t('quoted', r.tail);
        second.append(quote);
      }
    }
    if (r.doubt && r.doubt.unsure > 0) {
      const d = document.createElement('span');
      d.className = 'rd-doubt';
      d.textContent = t('radar_doubt', r.doubt.unsure, r.doubt.of);
      second.append(d);
    }
    li.append(second);
    // the forecast of the end of a QSO (T50.5): a supposition, named so, from the earlier cycles of this station
    const fc = this.data?.forecasts?.find((x) => x.channel === r.channel);
    if (fc) {
      const f = document.createElement('div');
      f.className = 'rd-forecast';
      f.textContent = forecastText(fc, t);
      f.title = t('fc_tip', fc.cycles);
      li.append(f);
    }
    const sx = sapTexts(this.scoreOf(r.channel), t, comma);
    if (sx) li.append(this.sapLine(sx));
    li.setAttribute(
      'aria-label',
      `${key ? t(key) : ''}, ${Math.round(r.freq_hz)} Hz, ${callText(r.call)}, ${rateText(r, comma)}, ${levelText(r, comma)}, ${second.textContent}${sx ? `, ${li.querySelector('.rd-line3').textContent}` : ''}`,
    );
    return li;
  }
}

/** Whether the card of the next stations has more to show than that there is no station yet (T67.33a; the program's `next_ui::has_stations`). */
export function hasStations(q) {
  const some = (x) => x !== null && x !== undefined;
  return Boolean(q) && (some(q.pinned) || (q.slots || []).length > 0 || (q.away || []).length > 0 || some(q.lost) || Boolean(q.can_back));
}

/**
 * The buttons of the queue "Next Best Station" (M50, T50.4; M66: the places of the queue are the pins and the lines of the Radar card) in `root`,
 * which act on the choice, and the note of a lost station. `act(kind, channel)` is called with the key of the list drawn (`epoch` is in `this.queue`):
 * `channel` is null for the current choice. Nothing here reaches a radio or the log.
 */
export class QueueView {
  constructor(root, t, act, note = null, opts = {}) {
    this.root = root;
    this.note = note; // the element of the note of a lost station, in the Radar card: here it pushed the cards down for the 10 s it stands
    this.t = t;
    this.act = act;
    this.low = opts.low || (() => false); // a low window: two stations (the program's `LOW_CARD_H`)
    this.comma = opts.comma || (() => false);
    this.card = opts.card || (() => null); // the callsign of the list that the exchange card shows for a station (T67.20)
    this.data = null;
    this.open = false; // a station has stood in the card in this session: its places and buttons stay (the program's `CwApp::next_open`)
    // the row of a lone button changes with the width of the panel
    if (typeof ResizeObserver !== 'undefined') new ResizeObserver(() => markAlone(root.querySelector('.sq-buttons'))).observe(root);
    root.addEventListener('click', (e) => {
      const b = e.target.closest('button[data-act]');
      if (!b || b.disabled) return;
      const ch = b.dataset.ch === undefined ? null : Number(b.dataset.ch);
      this.act(b.dataset.act, ch, this.epoch());
    });
  }

  /** One station of the card, two lines; a click chooses it (the program's `next_ui::station_row`). */
  station(r, q) {
    const t = this.t;
    const sc = (this.data.sap.scores || []).find((x) => x.channel === r.channel);
    const b = document.createElement('button');
    b.type = 'button';
    const next = nextStation(q) === r.channel;
    b.className = `nx-row${next ? ' next' : ''}`;
    b.dataset.act = 'select';
    b.dataset.ch = String(r.channel);
    b.dataset.fk = `qr:${r.channel}`;
    b.setAttribute('aria-pressed', String(next));
    const part = (cls, text) => {
      const s = document.createElement('span');
      s.className = cls;
      s.textContent = text;
      return s;
    };
    const free = sc?.free;
    // in the place of the level, which the tip has: the callsign to send and to log is that of the card (the program's `next_ui::under_call`)
    const card = this.card(r);
    const under = card ? t('next_card', card.shown) : heardText(r, t);
    b.append(
      part('nx-n', queueTag(q, r.channel) || ''), part('nx-call', nextCall(r)), part('nx-freq', `${Math.round(r.freq_hz)}\u00a0Hz`),
      part(card ? 'nx-heard nx-listed' : 'nx-heard', under), part(`nx-free${isFree(free) ? ' ok' : ''}${free === 'ending' ? ' maybe' : ''}`, freeText(free, t)),
    );
    const x = sapTexts(sc, t, this.comma());
    const why = x ? [...x.reasons.map((w) => w[0]), ...x.caveats, ...(x.left ? [x.left] : [])] : [];
    b.title = [nextCall(r), `${heardText(r, t)}  ${freeText(free, t)}`.trim(), ...(card ? [`\u2022 ${under}: ${t('card_from_list', card.read)}`] : []), ...why.map((w) => `\u2022 ${w}`)].join('\n');
    return b;
  }

  /** What was left out, the newest first; a click brings a station back (the program's `next_ui::away_line`). */
  away(q, rows) {
    const t = this.t;
    const line = document.createElement('div');
    line.className = 'nx-away';
    const list = [...(q?.away || [])].reverse();
    if (!list.length) return line;
    const lead = document.createElement('span');
    lead.textContent = t('next_away');
    line.append(lead);
    for (const a of list) {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'nx-back';
      b.dataset.act = 'restore';
      b.dataset.ch = String(a.channel);
      b.dataset.fk = `qa:${a.channel}`;
      b.textContent = awayText(a, rows, t);
      b.title = t('next_away_tip');
      b.setAttribute('aria-label', `${t('next_away_tip')}: ${b.textContent}`);
      line.append(b);
    }
    return line;
  }

  /** The epoch of the list that is drawn (the key of a press). */
  epoch() {
    return this.data?.sap?.queue?.epoch ?? -1;
  }

  /** The newest list, or null when the session ended or the area was left: the card is one line again until the next station. */
  setData(data) {
    this.data = data;
    this.open = data !== null && (this.open || hasStations(data.sap?.queue));
    this.render();
  }

  /** The callsigns that the exchange card shows for the stations, as one text. */
  cardCalls() {
    return (this.data?.rows || []).map((r) => this.card(r)?.shown || '').join();
  }

  /** Whether the exchange card shows other callsigns for the stations than when this was drawn (T67.20): the two come in messages of their own. */
  stale() {
    return this.cardCalls() !== this.drawnCalls;
  }

  render() {
    this.drawnCalls = this.cardCalls();
    keepFocus(this.root, () => this.draw());
  }

  draw() {
    const t = this.t;
    const q = this.data?.sap?.queue;
    this.root.replaceChildren();
    const low = this.low();
    const places = nextPlaces(q, 4);
    const rows = this.data?.rows || [];
    const title = document.createElement('h2');
    title.className = 'nx-title';
    title.textContent = t('next_title');
    if (!this.open) {
      // one line, so that an empty card does not push the exchange card down (T67.33a; the program's `next_ui::show_empty_card`)
      const none = document.createElement('span');
      none.className = 'nx-empty';
      none.textContent = t('next_empty');
      title.classList.add('nx-one');
      title.title = t('next_none');
      title.append(none);
      this.root.append(title);
      if (this.note) this.note.hidden = true;
      return;
    }
    const list = document.createElement('div');
    list.className = 'nx-list';
    const shown = nextPlaces(q, low ? 2 : 3).map((ch) => rows.find((r) => r.channel === ch)).filter(Boolean);
    list.append(...shown.map((r) => this.station(r, q)));
    if (!shown.length) {
      const none = document.createElement('p');
      none.className = 'nx-none';
      none.textContent = t('next_none');
      list.append(none);
    }
    // in a low window what was left out takes the place of the title (the program's `show_next_card`)
    const away = this.away(q, rows);
    this.root.append(low && q?.away?.length ? away : title, list);
    const bar = document.createElement('div');
    bar.className = 'sq-buttons';
    const pinnedNow = q && q.selected !== null && q.selected !== undefined && q.selected === q.pinned;
    const has = !!q && q.selected !== null && q.selected !== undefined;
    for (const [act, text, key, on] of [
      ['next', t('sap_q_next'), 'N', places.length > 0],
      ['pin', pinnedNow ? t('sap_q_unpin') : t('sap_q_pin'), 'F', has],
      ['skip', t('sap_q_skip'), 'K', has],
      ['listen', t('sap_q_listen'), 'H', has],
      ['back', t('sap_q_back'), 'B', !!q && q.can_back],
    ]) {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'small';
      b.dataset.act = act;
      b.textContent = text;
      b.title = `${key}  \u00b7  ${text}  \u00b7  ${t('sap_q_tip')}`; // the word too: a narrow button may cut it
      b.dataset.key = key; // the key under the word (CSS)
      // as wide as the wider of its two words (CSS): a pin or an unpin changed the number of rows in German
      if (act === 'pin') b.dataset.alt = pinnedNow ? t('sap_q_pin') : t('sap_q_unpin');
      b.dataset.fk = `qb:${act}`;
      b.disabled = !on;
      bar.append(b);
    }
    this.root.append(bar);
    if (!low) this.root.append(away);
    if (this.note) {
      this.note.hidden = q?.lost === null || q?.lost === undefined;
      this.note.textContent = this.note.hidden ? '' : t('sap_q_lost');
    }
    markAlone(bar);
    markMore(away);
  }
}

/**
 * The facts of the details card wrap between facts and no line ends on a dot (review T66.12; the program's `show_details`): a fact that starts a
 * new line loses its separator and gets a line break before it, so it stays there.
 */
export function factsLine(meta) {
  if (!meta || !meta.isConnected) return;
  const facts = [...meta.querySelectorAll('.rd-fact')];
  for (let i = 1; i < facts.length; i++) {
    const a = facts[i - 1].getBoundingClientRect();
    const b = facts[i].getBoundingClientRect();
    if (b.top - a.top > 1) {
      facts[i].querySelector('.rd-sep')?.remove();
      facts[i].before(document.createElement('br'));
    }
  }
}

/** How many of the stations that were left out have no room in their line: `+2` at its end (the program's `next_ui::away_line`). */
export function markMore(line) {
  const bs = [...line.querySelectorAll('.nx-back')];
  line.querySelector('.nx-more')?.remove();
  const hidden = () => bs.filter((b) => b.offsetTop > bs[0].offsetTop || b.hidden).length;
  if (!bs.length || !hidden()) return;
  const more = document.createElement('span');
  more.className = 'nx-more';
  for (const b of bs) b.hidden = b.offsetTop > bs[0].offsetTop;
  line.append(more);
  more.textContent = `+${hidden()}`;
  // the mark itself needs room
  while (more.offsetTop > bs[0].offsetTop && hidden() < bs.length - 1) {
    bs[bs.length - hidden() - 1].hidden = true;
    more.textContent = `+${hidden()}`;
  }
  more.title = bs.filter((b) => b.hidden).map((b) => b.textContent).join('\n');
  more.setAttribute('aria-label', more.title);
}

/**
 * Marks a button alone in the last row of the wrapped buttons of the queue (`.sq-alone`, style.css: it keeps its own width): stretched over the row it
 * looked like the main button, and it is the rarely used "Back" (review T66.12; the program's `radar_ui::flow_rows`).
 */
export function markAlone(bar) {
  if (!bar) return;
  const bs = [...bar.children];
  for (const b of bs) b.classList.remove('sq-alone');
  if (bs.length < 2) return;
  const top = (b) => b.getBoundingClientRect().top;
  const last = bs[bs.length - 1];
  if (top(last) - top(bs[bs.length - 2]) > 1) last.classList.add('sq-alone');
}
