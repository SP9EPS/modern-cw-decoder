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

/** The role of the station with this callsign: `'cq'`, `'caller'` or null; only a sure callsign of one of the areas has a role. */
export function roleOf(run, caller, call, unsure = false) {
  if (unsure || !call || call === '?') return null;
  if (run?.call === call) return 'cq';
  if (caller?.call === call) return 'caller';
  return null;
}

/** The channel of the station of the run area whose newest phase is the closing (a supposition), or null. */
export function endingChannel(rows, run) {
  if (!hasCall(run) || !rows) return null;
  const r = rows.find((x) => x.call && !x.call.uncertain && x.call.text === run.call && x.phase && x.phase.kind === 'closing');
  return r ? r.channel : null;
}

/** The channel of the Radar row with this sure callsign, or null. */
export function channelOfCall(rows, call) {
  if (!call || call === '?' || !rows) return null;
  const r = rows.find((x) => x.call && !x.call.uncertain && x.call.text === call);
  return r ? r.channel : null;
}
