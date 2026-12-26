// Spots for the logger on the page (M41, T41.7d): the decoder (cw-web, `take_spots`) makes the spots, this module hands them to the local bridge
// (`cw-cli bridge --spots-port`, docs/web.md), which serves them to a logger over telnet; the page never opens a socket of its own.
// The rules are the program's (SPEC "Spoty dla loggera"): a spot needs a fresh radio frequency, a live capture and the operator's callsign.

import { radioJson, STALE_AFTER_S } from './rig.js';

export const POLL_MS = 2000;
export const RETRY_MS = 4000;
/** The least time between two posts. */
export const FLUSH_MS = 1000;
/** The bridge takes 1-8 spots in one post. */
export const MAX_BATCH = 8;
/** Spots waiting for the bridge: the oldest are dropped past this (a bridge that does not answer must not make the page grow). */
export const MAX_QUEUE = 64;
/** A key of the bridge lives 10 minutes; it is asked for again after this many ms. */
export const KEY_TTL_MS = 8 * 60 * 1000;
/** A spot older than this is dropped instead of being posted late: the bridge stamps a line with the time of the post, so it would look fresh. */
export const MAX_AGE_MS = 45 * 1000;

/**
 * The radio as the decoder's `set_spots_radio` takes it (a JSON text), or `'null'` while the characters must give no spot: no live capture
 * (a file runs faster than the clock), no fresh reading, the radio being tuned, RTTY. `reading` is `{state, ageS}` or null, `conv`
 * `{display, pitchHz}`.
 */
export function spotsRadio({ live, reading, conv, tuning = false }) {
  if (!live || tuning || !reading || reading.ageS > STALE_AFTER_S) return 'null';
  return radioJson(reading.state, conv);
}

/** The callsign the spots are made for, or null: the decoder's own check (`clean_call`) is the same, this one only keeps the page from sending nonsense. */
export function spotsNode(myCall) {
  const c = String(myCall ?? '').trim().toUpperCase();
  return /^[A-Z0-9/]{3,15}$/.test(c) && /[0-9]/.test(c) && /[A-Z]/.test(c) ? c : null;
}

/** Reads `/api/spots/state` of the bridge at `base` ("" = the page's own server) and posts the spots the decoder makes (at most one post a second). */
export class SpotsLink {
  constructor(base = '', { fetchFn = (...a) => fetch(...a), now = () => performance.now() } = {}) {
    this.base = base.replace(/\/$/, '');
    this.fetchFn = fetchFn;
    this.now = now;
    this.state = null; // {enabled, port, clients, sent, dropped} of the bridge
    this.error = null;
    this.queue = [];
    this.key = null;
    this.keyAt = 0;
    this.busy = false;
    this.timer = null;
    this.flushTimer = null;
    this.postedAt = -Infinity;
    this.stopped = true;
    this.onChange = null;
  }

  /** Whether the bridge answers and serves spots (started with `--spots-port`). */
  ready() {
    return !!(this.state && this.state.enabled === true);
  }

  start() {
    this.stopped = false;
    const poll = async () => {
      if (this.stopped) return;
      let wait = POLL_MS;
      try {
        const r = await this.json('/api/spots/state');
        if (typeof r.enabled !== 'boolean') throw new Error('bad answer');
        this.state = { enabled: r.enabled, port: Number(r.port) || 0, clients: Number(r.clients) || 0, sent: Number(r.sent) || 0, dropped: Number(r.dropped) || 0 };
        this.error = null;
      } catch (e) {
        this.state = null;
        this.error = String(e.message ?? e);
        wait = RETRY_MS;
      }
      this.onChange?.();
      this.schedule(); // what waited for a lost bridge
      if (!this.stopped) this.timer = setTimeout(poll, wait);
    };
    poll();
  }

  stop() {
    this.stopped = true;
    clearTimeout(this.timer);
    clearTimeout(this.flushTimer);
    this.flushTimer = null;
    this.queue = [];
    this.key = null;
  }

  /** Spots from the decoder (the array of `take_spots`): kept for the next post, only while the bridge serves spots (a spot is of its moment). */
  push(spots) {
    if (this.stopped || !this.ready() || !Array.isArray(spots)) return;
    const at = this.now();
    this.queue.push(...spots.map((spot) => ({ spot, at })));
    if (this.queue.length > MAX_QUEUE) this.queue.splice(0, this.queue.length - MAX_QUEUE);
    this.schedule();
  }

  /**
   * The next post, at least [FLUSH_MS] after the last one. A single timer set when a spot comes or a post ends, never an interval: with the tab hidden
   * a browser runs an interval (and a chain of timers) once a minute, and the spots grew older than [MAX_AGE_MS] (FUNC7.12).
   */
  schedule() {
    if (this.stopped || this.flushTimer !== null || this.busy || this.queue.length === 0 || !this.ready()) return;
    this.flushTimer = setTimeout(() => {
      this.flushTimer = null;
      this.flush();
    }, Math.max(0, this.postedAt + FLUSH_MS - this.now()));
  }

  async json(path, opts = {}) {
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), RETRY_MS);
    try {
      const r = await this.fetchFn(`${this.base}${path}`, { cache: 'no-store', ...opts, signal: ctl.signal });
      if (!r.ok) {
        const err = new Error(`HTTP ${r.status}`);
        err.status = r.status;
        throw err;
      }
      return await r.json();
    } finally {
      clearTimeout(timer);
    }
  }

  async ensureKey() {
    if (this.key && this.now() - this.keyAt < KEY_TTL_MS) return this.key;
    this.key = (await this.json('/api/spots/key')).key;
    this.keyAt = this.now();
    return this.key;
  }

  /** Posts up to [MAX_BATCH] waiting spots. A batch the bridge refuses for its content (400) is dropped; a lost bridge, a limit (429) or an old key keep it for the next try. */
  async flush() {
    if (this.stopped || this.busy || this.queue.length === 0 || !this.ready()) return;
    this.busy = true;
    // what waited too long (the bridge was away) is not sent as if it were new
    const old = this.now() - MAX_AGE_MS;
    this.queue = this.queue.filter((q) => q.at >= old);
    const batch = this.queue.slice(0, MAX_BATCH);
    // taken out by identity: `push` may have cut the front of the queue while the post was on its way
    const done = () => (this.queue = this.queue.filter((q) => !batch.includes(q)));
    try {
      if (batch.length === 0) return;
      const key = await this.ensureKey();
      await this.json('/api/spots', { method: 'POST', headers: { 'X-CW-Spots': key, 'Content-Type': 'application/json' }, body: JSON.stringify({ spots: batch.map((q) => q.spot) }) });
      done();
    } catch (e) {
      if (e.status === 400) done();
      else if (e.status === 401 || e.status === 403) this.key = null;
    } finally {
      this.busy = false;
      this.postedAt = this.now();
      this.schedule();
    }
  }
}
