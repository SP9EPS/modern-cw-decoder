// The "Stations" card of the Learn area (M49, T49.8): the open channels with frequency, speed, strength and a light that says whether the station suits
// the level of the learner. The light, its hysteresis and the reason come from the session (`WebSession.take_stations`, `cw_lang::station_grade`: the same
// code the program runs); this file keeps the limits of the learner, draws the rows and words the reason. A row never has the text of a station.

/** The strength that is green by default, dB (`cw_lang::station_grade::S5_DB`; the level buttons mean this strength with their speed). */
export const S5_DB = 11.7;
/** The maximum speed of each level, WPM (`cw_lang::station_grade::Level`). */
export const LEVELS = { beginner: 10, intermediate: 18, advanced: 28 };
/** The ranges of the two corrections (`MAX_WPM_RANGE`, `MIN_SNR_RANGE`). */
export const MAX_WPM_RANGE = [5, 60];
export const MIN_SNR_RANGE = [0, 40];

/** `v` as a number in `range`, or `dflt` when it is not a finite number. */
export function clampNum(v, [lo, hi], dflt) {
  const x = typeof v === 'number' ? v : v === null || v === '' ? NaN : Number(v);
  return Number.isFinite(x) ? Math.min(hi, Math.max(lo, x)) : dflt;
}

/** The limits kept in `store` (`learn_max_wpm`, `learn_min_snr`); an old store without them gives the middle level. */
export function readLimits(store) {
  return {
    maxWpm: clampNum(store.get('learn_max_wpm', String(LEVELS.intermediate)), MAX_WPM_RANGE, LEVELS.intermediate),
    minSnr: clampNum(store.get('learn_min_snr', String(S5_DB)), MIN_SNR_RANGE, S5_DB),
  };
}

/** The level the limits are exactly, or null (a manual correction is no level). */
export function levelOf({ maxWpm, minSnr }) {
  for (const [name, wpm] of Object.entries(LEVELS)) if (Math.abs(maxWpm - wpm) < 1e-3 && Math.abs(minSnr - S5_DB) < 1e-3) return name;
  return null;
}

/** The mark of a light: a shape besides the colour, and the key of its word (none for the grey light). */
export function markOf(grade) {
  return { ok: ['●', 'stations_ok'], borderline: ['▲', 'stations_borderline'], hard: ['■', 'stations_hard'] }[grade] || ['?', null];
}

/** The speed or the strength has no reading now, whatever light is still shown (`Verdict.grade` of `cw_lang::station_grade`). */
function noReading(row) {
  return row.grade === 'unknown' || row.tempo === 'unknown' || row.strength === 'unknown';
}

/**
 * The key of the word of the class of a station (M66, T66.8a; `cw_lang::station_grade::reach`): within reach, too fast, too weak or both; null while the
 * light is grey. A part that is not `ok` (even slightly beyond the limit) counts. A part without a reading is never "too fast" or "too weak"
 * (T67.33f); the session sends the parts of the reading that the light stands for, so the word goes together with the light (T67.33a).
 */
export function reachKey(row) {
  if (!row || noReading(row)) return null;
  const fast = row.tempo !== 'ok';
  const weak = row.strength !== 'ok';
  return fast && weak ? 'stations_reach_both' : fast ? 'stations_reach_fast' : weak ? 'stations_reach_weak' : 'stations_reach_ok';
}

/** The frequency of a row: kHz with three decimals for a radio frequency, else Hz (as the program's table). */
export function freqText(hz) {
  return hz >= 100000 ? `${(hz / 1000).toFixed(3)} kHz` : `${Math.round(hz)} Hz`;
}

/**
 * `x` with one decimal (`Math.round(x * 10) / 10`, as the program's `learn_ui::one_decimal`), with the decimal comma when `comma` (T49.19: the strength of
 * a row and its threshold are written alike, in the mark of the language).
 */
export function oneDecimal(x, comma = false) {
  const s = (Math.round(x * 10) / 10).toFixed(1);
  return comma ? s.replace('.', ',') : s;
}

/**
 * The reason of the light, e.g. "42 WPM at a limit of 18" (`data` is the object of `take_stations`; `t` translates a key of strings.js; `comma`: the decimal
 * comma). Its numbers are those of the reading the light stands for (`read_wpm`, `read_snr_db`); the ones of the row can already be newer (T67.33a).
 */
export function reasonText(row, data, t, comma = false) {
  if (noReading(row)) return t('stations_why_unknown');
  const why = [];
  if (row.tempo !== 'ok') why.push(t('stations_why_tempo', String(Math.round(row.read_wpm ?? row.wpm ?? 0)), String(Math.round(data.max_wpm))));
  if (row.strength !== 'ok') {
    const limit = row.strength === 'bad' ? data.border_snr_db : data.min_snr_db;
    why.push(t('stations_why_strength', oneDecimal(row.read_snr_db ?? row.snr_db ?? 0, comma), oneDecimal(limit, comma)));
  }
  return why.length ? why.join('; ') : t('stations_why_ok');
}

/** The mark of the button that folds the card and the key of its tooltip (T49.22): `▾` while it is open (a click folds), `▸` while it is folded. */
export function foldMark(folded) {
  return folded ? ['▸', 'stations_expand'] : ['▾', 'stations_collapse'];
}

/**
 * The list of the card in `root` (a `ul`); `t` translates, `onPick(channel)` is called by a click or Enter on a row. `summary` (T49.22, a `span`) gets the
 * one line of the station that is followed (the light as its row has it), which the folded card shows in place of the rows. `count` (a span in the title
 * button) gets ` (n)` when the list has more than one station.
 */
export class StationsView {
  constructor(root, t, onPick, comma = () => false, summary = null, count = null) {
    this.summary = summary;
    this.count = count;
    this.root = root;
    this.t = t;
    this.onPick = onPick;
    this.comma = comma; // whether the language writes the decimal comma (asked at each drawing: the language can change)
    this.data = null;
    this.selected = null;
  }

  /** The newest list (`take_stations`) or null to forget it. */
  setData(data) {
    this.data = data;
    this.render();
  }

  /** The channel the learning view follows (highlighted). */
  setSelected(ch) {
    if (this.selected === ch) return;
    this.selected = ch;
    this.render();
  }

  render() {
    const root = this.root;
    const t = this.t;
    const had = document.activeElement && root.contains(document.activeElement) ? document.activeElement.dataset.ch : null;
    root.replaceChildren();
    const rows = this.data ? this.data.rows : [];
    root.hidden = rows.length === 0;
    for (const r of rows) {
      const li = document.createElement('li');
      const b = document.createElement('button');
      b.type = 'button';
      b.className = `chan st-row st-${r.grade}`;
      b.dataset.ch = String(r.channel);
      if (r.channel === this.selected) b.classList.add('selected');
      b.setAttribute('aria-pressed', String(r.channel === this.selected));
      const { parts, key, wpm, snr } = this.rowParts(r);
      b.append(...parts);
      const reason = reasonText(r, this.data, t, this.comma());
      b.title = `${reason}\n${t('stations_tip')}`;
      b.setAttribute('aria-label', `${key ? t(key) : t('stations_why_unknown')}, ${freqText(r.freq_hz)}, ${wpm} WPM, ${snr} dB. ${reason}`);
      b.addEventListener('click', () => this.onPick(r.channel));
      li.append(b);
      root.append(li);
    }
    if (had !== null) root.querySelector(`button[data-ch="${had}"]`)?.focus();
    this.renderSummary();
  }

  /** The spans of a row: the light (shape, colour class by the row, word), the frequency, the speed and the strength with one decimal (T49.19). */
  rowParts(r) {
    const [shape, key] = markOf(r.grade);
    const mark = document.createElement('span');
    mark.className = 'st-mark';
    const sh = document.createElement('span');
    sh.setAttribute('aria-hidden', 'true');
    sh.textContent = shape;
    mark.append(sh, document.createTextNode(key ? ` ${this.t(key)}` : ''));
    const wpm = r.wpm === null || r.wpm === undefined ? '--' : String(Math.round(r.wpm));
    // one decimal, as the threshold (T49.19): a whole number could read 12 dB under a threshold of 11.7
    const snr = r.snr_db === null || r.snr_db === undefined ? '--' : oneDecimal(r.snr_db, this.comma());
    const parts = [mark];
    const rk = reachKey(r);
    for (const [cls, text] of [['st-freq', freqText(r.freq_hz)], ['st-wpm', `${wpm} WPM`], ['st-snr', `${snr} dB`], ...(rk ? [['st-reach', this.t(rk)]] : [])]) {
      const s = document.createElement('span');
      s.className = cls;
      s.textContent = text;
      parts.push(s);
    }
    return { parts, key, wpm, snr };
  }

  /** The line of the folded card (T49.22): the station that is followed with its light (the program's `show_stations_folded`), or why there is none. */
  renderSummary() {
    const el = this.summary;
    if (!el) return;
    const rows = this.data ? this.data.rows : [];
    if (this.count) this.count.textContent = rows.length > 1 ? ` (${rows.length})` : ''; // "Stations (2)": there is a list to choose from (T56.7 review)
    el.replaceChildren();
    el.className = 'stations-summary';
    el.title = '';
    if (rows.length === 0) {
      el.textContent = this.t('stations_none');
      return;
    }
    const r = rows.find((x) => x.channel === this.selected);
    if (!r) {
      el.textContent = this.t('stations_no_pick');
      return;
    }
    el.classList.add('st-sum', `st-${r.grade}`);
    el.append(...this.rowParts(r).parts);
    el.title = `${reasonText(r, this.data, this.t, this.comma())}\n${this.t('stations_tip')}`;
  }
}
