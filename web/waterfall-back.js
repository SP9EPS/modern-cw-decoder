// The ordinary waterfall stopped and moved back in time while the decoder goes on (FUNC8.5, SPEC §36). There are two pictures: the live one takes rows as
// always, the stopped one is a copy that stands. Here are the columns that are remembered and the picture made of them; the program has the same in
// crates/cw-app/src/waterfall.rs and wf_back.rs.
import { LevelHistory, ColumnTimes, COLUMN_S, ROWS } from './waterfall-levels.js';
import { audioToRf, radioToneOfRf } from './rig.js';

/** The blocks of the kept sound (`cw_engine::zoom::SOUND_BLOCKS`): the columns that are remembered are as many. */
export const LOG = 8192;
/** The blocks of the window of one row (`ROW_BLOCKS` of zoom.rs): a column of `rows` rows needs the sound from `no - rows - 2`. */
export const ROW_BLOCKS = 4;
/** The most rows of one column that the worker makes (`PLAIN_ROWS_MAX`). */
export const PLAIN_ROWS_MAX = 64;
/** The part of a picture that one press of "Earlier" or "Later" moves. */
export const STEP_PART = 0.5;
/** A picture narrower than this, CSS pixels, has only the pause sign and the age in its mark. */
export const NARROW_MARK = 420;
/** A held button of the stopped picture repeats: first after this long, ms, then every `REPEAT_MS`. */
export const REPEAT_AFTER_MS = 400;
export const REPEAT_MS = 150;

/** The most entries of the log of the radio. */
export const DIAL_MAX = 4096;

const sameDial = (a, b) =>
  a === b || (!!a && !!b && a.state.freq_hz === b.state.freq_hz && a.state.mode === b.state.mode && a.conv.display === b.conv.display && a.conv.pitchHz === b.conv.pitchHz);

/** Whether the radio was elsewhere at `then` than it is at `now`: another mode, or 1 Hz or more away. */
export const dialElsewhere = (then, now) => then.state.mode !== now.state.mode || Math.abs(then.state.freq_hz - now.state.freq_hz) >= 1;

/**
 * Where the radio (or the SDR) was when each row of the waterfall was heard (the program's `wf_dial.rs`): a reading is `{state: {freq_hz, mode}, conv}`,
 * or null without one. Only changes are written.
 */
export class DialLog {
  constructor() {
    this.entries = []; // [row, reading]
  }

  clear() {
    this.entries.length = 0;
  }

  note(row, at) {
    const e = this.entries;
    let last = e.at(-1);
    if (last && row < last[0]) this.clear(); // a new stream
    else if (last && sameDial(last[1], at)) return;
    else if (last && row === last[0]) e.pop();
    e.push([row, at]);
    // entries that end before the kept sound go, except the newest of them
    while (e.length > DIAL_MAX || (e.length > 1 && e[1][0] + LOG <= row)) e.shift();
  }

  /** The reading at the sound row `row`: of the newest entry whose row is not later; before the first entry, the first one. */
  at(row) {
    let lo = 0;
    let hi = this.entries.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (this.entries[mid][0] <= row) lo = mid + 1;
      else hi = mid;
    }
    return this.entries[Math.max(0, lo - 1)]?.[1] ?? null;
  }
}

/**
 * The tone at which the signal seen at the tone `hz`, when the radio stood at `then`, is heard at `now`: `hz` itself when one of them is missing or they
 * are the same; null when the radio of now has no axis for the frequency of then.
 */
export function toneNow(then, now, hz) {
  if (!then || !now || sameDial(then, now)) return hz;
  const rf = audioToRf(then.state, hz, then.conv);
  return rf === null ? null : radioToneOfRf(now.state, rf, now.conv);
}

/** Whether the sound of `rows` rows that end with the row `no` is still kept, when the newest row is `newest` (`Zoomer::has_rows`). */
export function soundKept(newest, no, rows) {
  const oldest = no - (rows + ROW_BLOCKS - 2);
  return rows > 0 && rows <= PLAIN_ROWS_MAX && oldest > 0 && no <= newest && newest - oldest < LOG;
}

/** The age of a stopped picture as text, `m:ss` (the program's `clock`). */
export function ageClock(ageS) {
  const s = Math.round(Math.max(0, ageS)); // (rounded, as the program)
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

/** What is remembered of each column once it has left the picture, a ring by the number of the column (from 1): enough to make it anew. */
export class ColumnLog {
  constructor() {
    this.seq = 0; // the number of the newest column
    // the newest sound row of a column, how many rows it has, when it began (stream seconds, NaN: no stream time), and its smoothed floor, peak and active floor
    this.data = new Float64Array(LOG * 6);
    // kept for `oldestEnd`, which must not walk the log at every move of a pointer: the newest column that can never be made again, the oldest one whose
    // sound was still there at the last call (sound only gets older) and the newest row of that call
    this.lost = 0;
    this.low = 1;
    this.newest = 0;
  }

  push(no, rows, startS, levels) {
    this.seq += 1;
    this.data.set([no, rows, startS, levels[0], levels[1], levels[2]], (this.seq % LOG) * 6);
    if (!(rows > 0 && rows <= PLAIN_ROWS_MAX && no > rows + ROW_BLOCKS - 2)) this.lost = this.seq;
  }

  /** The column number `seq`, or null when it is forgotten. */
  get(seq) {
    if (!(seq > 0 && seq <= this.seq && this.seq - seq < LOG)) return null;
    const at = (seq % LOG) * 6;
    const d = this.data;
    return { no: d[at], rows: d[at + 1], startS: d[at + 2], levels: d.subarray(at + 3, at + 6) };
  }

  /** The sound of the columns that are there is gone (a new worker), and so is their stream time. */
  forget() {
    this.lost = this.seq;
    this.newest = 0;
    for (let at = 0; at < this.data.length; at += 6) {
      this.data[at] = 0;
      this.data[at + 2] = NaN;
    }
  }

  /**
   * The oldest column that a stopped picture can end with: the one that leaves the picture full of columns that can still be made (`newest`: the number
   * of the newest sound row). Null when less than a picture can be made: the picture stays where it is.
   */
  oldestEnd(newest, across = ROWS) {
    if (newest < this.newest) this.low = 1;
    this.newest = newest;
    let oldest = Math.max(this.low, this.lost + 1, this.seq - LOG + 1, 1);
    for (let c; oldest <= this.seq; oldest++) {
      c = this.get(oldest);
      if (soundKept(newest, c.no, c.rows)) break;
    }
    if (oldest > this.seq) return null;
    this.low = oldest;
    const end = oldest + Math.min(ROWS, Math.max(1, across)) - 1;
    return end <= this.seq ? end : null;
  }
}

/** `h` as a new one: nothing written. */
function emptied(h) {
  h.db.fill(0);
  h.levels.fill(0);
  h.noise.fill(0);
  h.now.fill(0);
  h.blank.fill(0);
  h.active = h.head = h.rows = h.floor = h.peak = 0;
  h.primed = h.hasNow = false;
  return h;
}

/**
 * The stopped picture whose newest column is `end`: the columns that are in the `live` history or in the stopped picture `before` are copied, the others
 * are left blank and listed in `missing` (newest first), for the worker. `spare` is a history that no picture uses any more: its arrays are taken again, so
 * that a drag does not make half a megabyte of garbage at every move of the pointer.
 */
export function stoppedPicture(log, end, live, before, spare) {
  const { cols } = live;
  const last = Math.min(end, log.seq);
  let first = Math.max(1, last - ROWS + 1);
  while (first <= last && !log.get(first)) first++;
  const h = spare?.cols === cols ? emptied(spare) : new LevelHistory(cols);
  h.blank ??= new Uint8Array(ROWS);
  const columns = [];
  let sum = 0;
  let n = 0;
  for (let seq = first; seq <= last; seq++, n++) {
    const c = log.get(seq);
    h.levels.set(c.levels, n * 3);
    columns.push({ seq, no: c.no, rows: c.rows, startS: c.startS });
    sum += c.rows;
    let from = null;
    const age = live.seq - seq;
    if (age >= 0 && age < live.history.rows) from = [live.history, (live.history.head - 1 - age + ROWS) % ROWS];
    else if (before && seq >= before.first && seq <= before.end) {
      const slot = seq - before.first;
      if (!before.history.blank[slot]) from = [before.history, slot];
    }
    if (from) h.db.set(from[0].db.subarray(from[1] * cols, (from[1] + 1) * cols), n * cols);
    else h.blank[n] = 1;
  }
  h.head = n % ROWS;
  h.rows = n;
  h.primed = n > 0;
  if (n > 0) [h.floor, h.peak, h.active] = h.levels.subarray((n - 1) * 3, n * 3);
  // columns before a new beginning of the time belong to none: only the newest run has its times
  let known = 0;
  columns.forEach((c, i) => {
    if (!Number.isFinite(c.startS)) known = i + 1;
  });
  const times = new ColumnTimes(ROWS);
  for (const c of columns.slice(known)) times.push(c.startS);
  const newest = columns[n - 1];
  const endsS = newest ? newest.startS + newest.rows * COLUMN_S : NaN;
  const missing = [];
  for (let i = n - 1; i >= 0; i--) if (h.blank[i]) missing.push(columns[i]);
  return {
    history: h,
    times,
    columns,
    missing,
    first,
    end: last,
    row: newest ? newest.no : 0,
    endsS: Number.isFinite(endsS) ? endsS : Number.MAX_VALUE,
    fromS: times.starts.length > 0 ? times.starts[0] : 0,
    newestS: (newest ? newest.rows : 1) * COLUMN_S,
    meanS: n > 0 ? (sum / n) * COLUMN_S : COLUMN_S,
  };
}

/**
 * Puts the columns that the worker made (`columns`: `no, rows` of each; `db`: `cols` levels of each) into the stopped picture `p`; the numbers of the
 * columns that came.
 */
export function placeColumns(p, columns, db) {
  const all = new Float32Array(db);
  const { cols } = p.history;
  const got = [];
  for (let i = 0; i * cols < all.length; i++) {
    const c = p.columns.find((x) => x.no === columns[2 * i] && x.rows === columns[2 * i + 1]);
    if (!c) continue;
    const slot = c.seq - p.first;
    p.history.db.set(all.subarray(i * cols, (i + 1) * cols), slot * cols);
    p.history.blank[slot] = 0;
    got.push(c.seq);
  }
  return got;
}
