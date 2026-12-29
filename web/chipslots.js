// The callsign chips keep their places (T38.17; the same rules as `crates/cw-app/src/chipslots.rs`).
// A chip takes a place when it first appears and keeps it: new chips come at the end, and a change of its
// count, confidence or text changes only how it looks. While the pointer is over the list (or a finger on it,
// and FREEZE_HOLD_MS after it leaves) the list does not change at all: what arrives waits for the thaw.
// A chip goes when it has been silent for `removeAfter` seconds of stream time; a full list makes room for a
// newer chip by letting go of the least recently heard one. Nothing is removed while the list is frozen.

/** How long (ms) the list stays frozen after the pointer or the finger leaves it. */
export const FREEZE_HOLD_MS = 1500;
/** A mouse that rests on the list holds it this long after its last movement. */
export const FREEZE_REST_MS = 3000;

/** A freeze that follows the pointer: frozen while it is over the list and for `holdMs` after it leaves. */
export class FreezeHold {
  /** @param holdMs how long the list stays frozen after the pointer leaves */
  constructor(holdMs = FREEZE_HOLD_MS) {
    this.holdMs = holdMs;
    this.over = false;
    this.untilMs = -Infinity;
  }

  /** The pointer (or the finger) entered (`over` true) or left (`over` false) the list at `nowMs`. */
  setOver(over, nowMs) {
    this.over = over;
    if (!over) this.untilMs = nowMs + this.holdMs;
  }

  /** Whether the list is frozen at `nowMs`. */
  isFrozen(nowMs) {
    return this.over || nowMs < this.untilMs;
  }
}

/** Whether a slot and a newer candidate are the same station: the same `id`, or the same complete text. */
export function sameChip(slot, c) {
  return slot.id === c.id || (!c.call.includes('?') && slot.call === c.call);
}

/**
 * The order of the chips for a sort `mode` (`newest`: the last heard first; `surest`: heard most often, then the
 * highest lowest confidence). Used once, when the user picks the order; the places stay the same afterwards.
 */
export function compareChips(mode) {
  if (mode === 'surest') return (a, b) => b.count - a.count || b.min_conf - a.min_conf || b.t_last - a.t_last;
  return (a, b) => b.t_last - a.t_last;
}

/** The chips in their places: `slots` in order, changed only by `update` (and `reorder` when the user picks an order). */
export class ChipSlots {
  constructor() {
    this.slots = [];
  }

  /**
   * Brings the places up to date with `incoming` (the session's candidates, newest first) at stream time `now`.
   * A candidate that matches a slot takes its data and keeps the place; a new one goes to the end; a slot silent for
   * `removeAfter` seconds goes; a full list (`capacity` slots) gives its least recently heard slot up for a newer
   * candidate. `age(t)` tells how old a moment of the stream is by the clock. Empty `incoming` (the text was cleared) empties the list at once.
   */
  update(incoming, now, removeAfter, capacity, age = (t) => now - t) {
    if (incoming.length === 0) {
      this.slots = [];
      return;
    }
    const idle = (c) => age(c.t_last) >= removeAfter;
    this.slots = this.slots.filter((s) => !idle(s));
    const cap = Math.max(1, capacity);
    for (const c of incoming) {
      if (idle(c)) continue; // a silent candidate is not brought back (it would come and go)
      const i = this.slots.findIndex((s) => sameChip(s, c));
      if (i >= 0) {
        this.slots[i] = c;
        continue;
      }
      if (this.slots.length >= cap) {
        let k = 0;
        for (let j = 1; j < this.slots.length; j++) if (this.slots[j].t_last < this.slots[k].t_last) k = j;
        if (this.slots[k].t_last >= c.t_last) continue; // the new one is older than everything shown
        this.slots.splice(k, 1);
      }
      this.slots.push(c);
    }
    // a smaller capacity than the chips shown (the setting went down): the least recently heard ones give way (T38.17)
    while (this.slots.length > cap) {
      let k = 0;
      for (let j = 1; j < this.slots.length; j++) if (this.slots[j].t_last < this.slots[k].t_last) k = j;
      this.slots.splice(k, 1);
    }
  }

  /** The user picked an order (a click on the sort button): the places are set once in that order. */
  reorder(mode) {
    this.slots.sort(compareChips(mode));
  }

  /** The chips in their places. */
  list() {
    return this.slots;
  }
}
