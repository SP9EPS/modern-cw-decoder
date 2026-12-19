// The automatic pace of the Learn area (M49, T49.16): the port of `cw_lang::autopace` (the program uses the Rust code; the shared vectors are
// `testdata/learn/autopace-vectors.json`, checked by `tools/web/test-autopace.mjs`). One switch "Auto": the sound is slowed to the speed the
// learner reads (`maxWpm / station speed`, steps of 5 %) and the delay this makes is caught up on by cutting out the silence between elements.

export const MIN_SPEED = 0.35;
export const SPEED_STEP = 0.05;
export const SLOW_LEAD_S = 0.1;
export const GAP_MIN_S = 1.5;
export const GAP_KEEP_S = 0.35;
export const KNOWN_EDGE_S = 1.2;
export const OPEN_MIN_GAIN_S = 0.3;
export const LIVE_LAG_S = 0.5;
export const LAG_LIMIT_S = 30;
export const LAG_RESUME_S = 24;
export const MEDIAN_READINGS = 15;
export const FIRST_READINGS = 3;
export const DEVIATION = 0.3;
export const CONFIRM_READINGS = 10;
export const SPEED_HYSTERESIS = 0.1;

// the sound speeds are f32 in the program: the same rounding keeps the plans equal
const f32 = Math.fround;

/** The speed of the sound for a station at `wpm` and a learner who reads up to `maxWpm`: 1 for a station that is not faster, else the ratio rounded down to a step, not below the slowest. */
export function speedFor(wpm, maxWpm) {
  if (!Number.isFinite(wpm) || !Number.isFinite(maxWpm) || wpm <= 0 || maxWpm <= 0 || wpm <= maxWpm) return 1;
  const r = Math.floor(f32(f32(f32(maxWpm / wpm) / SPEED_STEP) + 1e-4)) * SPEED_STEP;
  return Math.min(1, Math.max(MIN_SPEED, f32(r)));
}

function median(v) {
  const s = [...v].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)];
}

/** The skip over a silence, or null: see `cw_lang::autopace::catch_up`. `gap` is `{from, to}` (`to` null while open). */
export function catchUp(heard, head, gap) {
  if (heard < gap.from + GAP_KEEP_S) return null;
  if (gap.to !== null && gap.to !== undefined) {
    const target = gap.to - GAP_KEEP_S;
    return gap.to - gap.from >= GAP_MIN_S && heard < target ? target : null;
  }
  const known = head - KNOWN_EDGE_S;
  const target = known - GAP_KEEP_S;
  return known - gap.from >= GAP_MIN_S && target - heard >= OPEN_MIN_GAIN_S ? target : null;
}

/** The state of the automatic pace of one learner. */
export class Pacer {
  constructor() {
    this.clear();
  }

  clear() {
    this.readings = [];
    this.used = null;
    this.deviating = 0;
    this.limited = false;
    this.asked = 1;
    this.chosen = false;
  }

  /** A reading of the speed of the followed station (every 0.5 s of stream time); a missing or invalid one is skipped. */
  onReading(wpm) {
    if (!Number.isFinite(wpm) || wpm <= 0) return;
    this.readings.push(f32(wpm));
    while (this.readings.length > MEDIAN_READINGS) this.readings.shift();
    const m = median(this.readings);
    if (this.used === null) {
      if (this.readings.length >= FIRST_READINGS) this.used = m;
    } else if (Math.abs(m - this.used) > f32(DEVIATION * this.used)) {
      this.deviating += 1;
      if (this.deviating >= CONFIRM_READINGS) {
        this.used = m;
        this.deviating = 0;
      }
    } else {
      this.deviating = 0;
    }
  }

  /** The speed the pace asks for at a delay of `lag` seconds; a change smaller than the hysteresis is not taken. */
  wantedSpeed(maxWpm, lag) {
    const was = this.limited;
    if (lag >= LAG_LIMIT_S) this.limited = true;
    else if (lag < LAG_RESUME_S) this.limited = false;
    const raw = this.used !== null && !this.limited ? speedFor(this.used, maxWpm) : 1;
    const first = this.used !== null && !this.chosen;
    if (first) this.chosen = true;
    if (first || this.limited !== was || raw >= 1 || Math.abs(raw - this.asked) >= SPEED_HYSTERESIS - 1e-4) this.asked = raw;
    return this.asked;
  }

  /**
   * The plan for this moment: `{speed, seek, live}` (null = nothing). `inp` is `{mode: 'live'|'replay'|'paused'|'looping', heard, head, speed, maxWpm, gap}`.
   */
  plan(inp) {
    const plan = { speed: null, seek: null, live: false };
    const lag = inp.mode === 'live' || inp.heard === null || inp.heard === undefined ? 0 : Math.max(0, inp.head - inp.heard);
    const r = this.wantedSpeed(inp.maxWpm, lag);
    if (inp.mode === 'live') {
      if (r < 1) {
        plan.speed = r;
        plan.seek = inp.head - SLOW_LEAD_S;
      }
    } else if (inp.mode === 'replay') {
      if (Math.abs(inp.speed - r) > 1e-3) plan.speed = r;
      if (r >= 1 && lag <= LIVE_LAG_S) {
        plan.live = true;
        return plan;
      }
      if (inp.heard !== null && inp.heard !== undefined && inp.gap) plan.seek = catchUp(inp.heard, inp.head, inp.gap);
    }
    return plan;
  }
}
