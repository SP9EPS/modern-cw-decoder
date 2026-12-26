// The labels of the stations on the waterfall (M66, T66.4): the levels of the setting, the text of a label and the floors that keep close labels apart. The twin of
// `cw_lang::wf_label` (crates/cw-lang/src/wf_label.rs): the same rules and vectors (tools/web/test-radar.mjs).

export const LABEL_LEVELS = ['off', 'call', 'full'];
export const MAX_FLOORS = 3;

/** The level in force: the stored one (the old `points`, "call + points" before T66.12b, is the callsign), else the old yes/no setting (yes is the
 *  callsign, no is off). */
export function resolveLevel(stored, legacyOn) {
  if (stored === 'points') return 'call';
  if (LABEL_LEVELS.includes(stored)) return stored;
  return legacyOn ? 'call' : 'off';
}

/** The text of a label: the mark of the queue, the callsign or the pitch, then at the full level the seconds left of the window (no points: T66.12b). */
export function labelText(level, tag, who, leftS) {
  let s = tag ? `[${tag}] ${who}` : who;
  if (level === 'full' && leftS !== null && leftS !== undefined) s += ` ${leftS}s`;
  return s;
}

/** The callsign of a label: that of the Radar's row (with a `?` while it is not confirmed), and without one (null) that of the card. A step of the
 *  tuning opens another channel, whose row of the Radar begins anew: a callsign the card is sure of is not doubted again for that. */
export function labelCall(radar, card) {
  return radar === `${card}?` ? card : radar ?? card;
}

/**
 * Places the labels in the given order: the full text on the lowest floor where it stays `gap` clear of the labels there, else the short text on such a
 * floor, else none. `items` are `{full: [l, r], short: [l, r] | null}`; the result is `{short, floor}` or null per item, floor 0 at the axis. `taken` are
 * the spans `[l, r]` of floor 0 that belong to something else (the triangles of the listening places at the axis, FUNC6.4).
 */
export function placeFloors(items, taken, gap, floors = MAX_FLOORS) {
  const placed = Array.from({ length: Math.max(1, floors) }, () => []);
  placed[0].push(...taken);
  const clear = (a, f) => f.every((p) => a[0] >= p[1] + gap || p[0] >= a[1] + gap);
  return items.map(({ full, short }) => {
    for (const [isShort, span] of [[false, full], [true, short]]) {
      if (!span) continue;
      const f = placed.findIndex((fl) => clear(span, fl));
      if (f >= 0) {
        placed[f].push(span);
        return { short: isShort, floor: f };
      }
    }
    return null;
  });
}
