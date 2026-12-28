// What the exchange card of M66 (T66.6) derives from the two fixed areas: the twin of `crates/cw-lang/src/exch_card.rs`.
// Pure functions, no DOM. An unknown role (`?`) or an unsure callsign has no role; the steps are facts of the areas.

const hasCall = (a) => !!a && !!a.call && a.call !== '?';

/** The steps of a QSO from the two areas: `{cq, call, exchange}` (a `?` callsign is no step). */
export function qsoSteps(run, caller) {
  const any = (a) => !!a && (!!a.report || !!a.field);
  return { cq: hasCall(run), call: hasCall(caller), exchange: any(run) || any(caller) };
}

/** The state of a field from its shown value and the number of other readings: `sure`, `unsure` or `missing`. */
export function fieldState(value, alts = 0) {
  const v = String(value ?? '').trim();
  if (v === '' || v === '-' || v === '\u2013') return 'missing';
  if (alts > 0 || v.includes('?')) return 'unsure';
  return 'sure';
}

/** The shape that goes with a state (never the colour alone) and the key of its word. */
export function fieldMark(state) {
  return { sure: ['\u2713', 'field_sure'], unsure: ['?', 'field_unsure'], missing: ['\u2013', 'field_missing'] }[state];
}

/** Whether a previous exchange is complete: a report and a field. */
export function exchangeComplete(p) {
  return !!p && !!p.report && !!p.field;
}

/** Whether the station of an area is the one with this callsign in the Radar or in a label. They have what was read; the card shows that too, or a callsign of
 *  the list, and then `read` is what it has read itself (T67.20). */
const isStation = (a, call) => hasCall(a) && (a.call === call || a.read === call);

/** The callsign of the list that the card shows for a station that the Radar calls `call` (the Radar keeps what was read), as `{shown, read}`, or null (the
 *  program's `listed_instead`, T67.20). `?` is any character. */
function listedInstead(run, caller, call) {
  const any = (c, i) => c === call[i] || c === '?' || call[i] === '?';
  const a = [run, caller].find((x) => x && x.call && x.read && x.call !== call && x.read.length === call.length && [...x.read].every(any));
  return a ? { shown: a.call, read: a.read } : null;
}

/** The same for a row of the Radar: `x` is the exchange of the cards. With a card for every channel a station has its own. */
export function listedStation(x, row) {
  if (!x || !row || !row.call) return null;
  const one = !x.channels || x.channels.length === 0;
  const c = one ? x : x.channels.find((k) => k.channel === row.channel || (k.was || []).includes(row.channel));
  return c ? listedInstead(c.run, c.caller, row.call.text) : null;
}

/** Where the callsigns of the list stand in a line of both areas (`DL1ABC: 5NN 14 | SP8ABC`): `{from, to, read}` of each, that of the run area in front of
 *  the separator, that of the caller behind it (the program's `listed::spans`). An area that the line leaves out has none. */
export function listedSpans(line, run, caller) {
  const bar = line.indexOf(' | ');
  const sep = bar < 0 ? line.length : bar;
  const out = [];
  for (const [a, from, to] of [[run, 0, sep], [caller, sep, line.length]]) {
    if (!a || !a.call || !a.read) continue;
    const at = line.slice(from, to).indexOf(a.call);
    if (at >= 0) out.push({ from: from + at, to: from + at + a.call.length, read: a.read });
  }
  return out;
}

/**
 * Where the caller's number stands in a one-line form of the card when it was read in one transmission only (T67.45; the program's `once_in_line` and
 * `with_once`): `[{from, to, byEar: true}]` or `[]`.
 */
export function onceSpan(line, caller) {
  if (!caller?.by_ear || !caller.field_display) return [];
  const from = Math.max(0, line.indexOf(' | '));
  // the row of a channel has the number without its report
  for (const words of [`${caller.report || ''} ${caller.field_display}`, ` ${caller.field_display}`]) {
    const at = line.indexOf(words, from);
    if (at >= 0) return [{ from: at + words.length - caller.field_display.length, to: at + words.length, byEar: true }];
  }
  return [];
}

/** The role of the station with this callsign: `'cq'`, `'caller'` or null; only a sure callsign of one of the areas, or what the card has read there, has a role. */
export function roleOf(run, caller, call, unsure = false) {
  if (unsure || !call || call === '?') return null;
  if (isStation(run, call)) return 'cq';
  if (isStation(caller, call)) return 'caller';
  return null;
}

/** The channel of the station of the run area whose newest phase is the closing (a supposition), or null. */
export function endingChannel(rows, run) {
  if (!rows) return null;
  const r = rows.find((x) => x.call && !x.call.uncertain && isStation(run, x.call.text) && x.phase && x.phase.kind === 'closing');
  return r ? r.channel : null;
}

/** The channel of the Radar row with the station of this area, whose callsign is sure there, or null. */
export function channelOfStation(rows, area) {
  if (!rows) return null;
  const r = rows.find((x) => x.call && !x.call.uncertain && isStation(area, x.call.text));
  return r ? r.channel : null;
}
