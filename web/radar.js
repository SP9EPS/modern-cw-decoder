// The "Radar" card of the Contest area (M50, T50.1 and T50.2): the stations of the received slice, CW and RTTY on equal terms, with the pitch, the
// callsign (with its uncertainty), the speed or the baud rate and shift, the level, the age of the last reading and the phase of the newest
// transmission with what it is read from. The rows come from the session (`WebSession.take_radar`, `cw_lang::radar`: the same code the program runs);
// this file draws them and words them. It shows observations: nothing here says who answered whom, and a phase that is a supposition says so.

import { oneDecimal } from './stations.js';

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
  return age < 60 ? t('ago_s', Math.round(age)) : t('ago_min', Math.round(age / 60));
}

/** The key of the word of a phase kind. */
export function phaseKey(kind) {
  return { cq: 'radar_phase_cq', exchange: 'radar_phase_exchange', repeat: 'radar_phase_repeat', closing: 'radar_phase_closing' }[kind] || 'radar_phase_none';
}

/** The key of the words of what a phase is read from. */
export function sourceKey(source) {
  return { words: 'radar_src_words', automaton: 'radar_src_automaton', words_and_station: 'radar_src_station' }[source] || null;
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

/**
 * The text of one place of the queue (T50.10; the program's `radar_ui::queue_entry_text`): the mark, the pitch, the callsign, the points and, in the
 * window group, the time left; `▶` in front of the chosen one.
 */
export function queueEntryText(q, r, score, t, chosen) {
  const pts = score && score.points !== null && score.points !== undefined ? t('sap_points', score.points) : '';
  const left = leftText(score, t) || '';
  return `${chosen ? '\u25b6' : ''}[${queueTag(q, r.channel)}] ${Math.round(r.freq_hz)}\u00a0Hz  ${callText(r.call)}  ${pts}  ${left}`.trim();
}

/** The station the compact bar names as the next one: the choice, else the pinned station, else the first proposal (the program's `QueueView::next_station`). */
export function nextStation(q) {
  if (!q) return null;
  const pick = [q.selected, q.pinned, (q.slots || [])[0]].find((x) => x !== null && x !== undefined);
  return pick === undefined ? null : pick;
}

/** The line of the compact bar with the next station of the queue (the program's `radar_ui::next_line`); `null` while the queue is empty. */
export function nextLine(data, t) {
  const q = data?.sap?.queue;
  const ch = nextStation(q);
  if (ch === null) return null;
  const r = (data.rows || []).find((x) => x.channel === ch);
  if (!r) return null;
  const sc = (data.sap.scores || []).find((x) => x.channel === ch);
  return t('bar_next', queueEntryText(q, r, sc, t, false));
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

/** The words of the score of a row (`null` for a row outside the scoring): `{head, group, reasons: [[text, fact]], caveats, parts}`. */
export function sapTexts(score, t, comma = false) {
  if (!score || score.outside) return null;
  const points = score.points === null || score.points === undefined ? t('sap_no_points') : t('sap_points', score.points);
  const comp = { phase: 'sap_c_phase', tempo: 'sap_c_tempo', quality: 'sap_c_quality', cq_repeat: 'sap_c_cq', call: 'sap_c_call' };
  const parts = [t('sap_parts'), ...score.parts.map((p) => `${t(comp[p.component])}: ${Math.round(p.weight)} × ${p.value === null || p.value === undefined ? '—' : oneDecimal(p.value, comma)}`), t('sap_note')].join('\n');
  return {
    head: `${t(groupKey(score.group))} · ${points}`,
    group: score.group,
    left: leftText(score, t),
    reasons: score.reasons.map((r) => [reasonText(r, t, comma), r.fact]),
    caveats: score.caveats.map((r) => reasonText(r, t, comma)),
    parts,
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

  constructor(root, t, comma = () => false, summary = null, listening = () => true) {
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
  }

  render() {
    const t = this.t;
    const rows = this.data ? this.data.rows : [];
    this.root.replaceChildren();
    this.root.hidden = rows.length === 0;
    for (const r of rows) this.root.append(this.rowItem(r));
    if (this.summary) this.summary.textContent = rows.length === 0 ? t(this.listening() ? 'stations_none' : 'radar_idle') : t('radar_summary', rows.length);
  }

  /** The score of the row of `channel` in the newest list, `undefined` without one. */
  scoreOf(channel) {
    return this.data?.sap?.scores?.find((x) => x.channel === channel);
  }

  /** The third line of a row (T50.3): the group with the points (the tooltip has the components), the reasons (a supposition in italics and named so), the notes. */
  sapLine(sx) {
    const t = this.t;
    const line = document.createElement('div');
    line.className = 'rd-line3';
    const head = document.createElement('span');
    head.className = `rd-group rd-g-${sx.group}`;
    head.textContent = sx.head;
    head.title = sx.parts;
    line.append(head, ' ');
    // the time left of the window (T50.10, P1): beside the head, apart from it so that the head keeps its points and the line may break before the time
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
      quote.textContent = `„${p.quote}”`;
      second.append(head, how, quote);
    } else {
      const none = document.createElement('span');
      none.className = 'rd-phase none';
      none.textContent = t('radar_phase_none');
      second.append(none);
      if (r.tail) {
        const quote = document.createElement('span');
        quote.className = 'rd-quote';
        quote.textContent = `„${r.tail}”`;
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

/**
 * The queue "Next Best Station" (M50, T50.4) in `root`: up to three proposals and the pinned station, one button each, and the buttons
 * that act on the choice. `act(kind, channel)` is called with the key of the list drawn (`epoch` is in `this.queue`): `channel` is null for the current
 * choice. Nothing here reaches a radio or the log.
 */
export class QueueView {
  constructor(root, t, act, comma = () => false) {
    this.root = root;
    this.t = t;
    this.act = act;
    this.comma = comma;
    this.data = null;
    root.addEventListener('click', (e) => {
      const b = e.target.closest('button[data-act]');
      if (!b || b.disabled) return;
      const ch = b.dataset.ch === undefined ? null : Number(b.dataset.ch);
      this.act(b.dataset.act, ch, this.epoch());
    });
  }

  /** The epoch of the list that is drawn (the key of a press). */
  epoch() {
    return this.data?.sap?.queue?.epoch ?? -1;
  }

  /** The newest list or null. */
  setData(data) {
    this.data = data;
    this.render();
  }

  render() {
    const t = this.t;
    const q = this.data?.sap?.queue;
    const rows = this.data?.rows || [];
    this.root.replaceChildren();
    const title = document.createElement('div');
    title.className = 'sq-title';
    title.textContent = t('sap_q_title');
    title.title = t('sap_q_tip');
    this.root.append(title);
    const places = q ? [...(q.pinned !== null && q.pinned !== undefined ? [q.pinned] : []), ...q.slots] : [];
    if (places.length === 0 && !(q && q.lost !== null && q.lost !== undefined)) {
      const none = document.createElement('div');
      none.className = 'sq-none';
      none.textContent = t('sap_q_empty');
      this.root.append(none);
    }
    for (const ch of places) {
      const r = rows.find((x) => x.channel === ch);
      if (!r) continue;
      const sc = this.data.sap.scores.find((x) => x.channel === ch);
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'sq-entry';
      b.dataset.act = 'select';
      b.dataset.ch = String(ch);
      const on = q.selected === ch;
      b.setAttribute('aria-pressed', String(on));
      b.textContent = queueEntryText(q, r, sc, t, on);
      if (q.pinned === ch) b.title = t('sap_q_pinned');
      this.root.append(b);
    }
    if (q && q.lost !== null && q.lost !== undefined) {
      const lost = document.createElement('div');
      lost.className = 'sq-lost';
      lost.textContent = t('sap_q_lost');
      this.root.append(lost);
    }
    const trimmed = Boolean(this.root.closest('.card-radar.trimmed'));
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
      // the keys of the queue work in the Contest area only: the trimmed card of the DX area does not promise them (T50.11)
      b.title = trimmed ? t('sap_q_tip') : `${key}  \u00b7  ${t('sap_q_tip')}`;
      b.disabled = !on;
      bar.append(b);
    }
    this.root.append(bar);
  }
}
