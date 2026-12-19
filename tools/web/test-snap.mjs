// T39.67: the click that snaps to a confirmed track (web/waterfall-levels.js `resolveClick`) gives the same answers as the
// program's `cw_engine::waterfall::resolve_click` (the cases below are those of its test
// `a_click_near_a_track_snaps_and_a_far_station_is_reported`; P3 of the decision of 2026-12-09).
// usage: node tools/web/test-snap.mjs
import { resolveClick, SNAP_HZ, FAR_CAPTURES } from '../../web/waterfall-levels.js';

let failed = 0;
function eq(name, got, want) {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
  if (!ok) failed++;
}

eq('constants as in the program', [SNAP_HZ, FAR_CAPTURES], [30, 3]);
const tracks = [700, 1000];
eq('within 30 Hz: the track', resolveClick(722, tracks, 100), { kind: 'snapped', hz: 700 });
eq('snapped to a multiple of 5 Hz', resolveClick(1013, [1012], 100), { kind: 'snapped', hz: 1010 });
eq('31..100 Hz from the track: the click stays', resolveClick(760, tracks, 100), { kind: 'plain', hz: 760 });
eq('beyond the capture range, within three: the station', resolveClick(850, [700], 100), { kind: 'far', hz: 850, station: 700 });
eq('the 30 Hz limit is decided with the exact frequency', [resolveClick(729.9, [700.3], 100).kind, resolveClick(730.5, [700.3], 100).kind], ['snapped', 'plain']);
eq('farther than three captures', resolveClick(1100, [700], 100), { kind: 'plain', hz: 1100 });
eq('no track', resolveClick(1100, [], 100), { kind: 'plain', hz: 1100 });
eq('the snap stays in the tuning range', resolveClick(210, [190], 100), { kind: 'snapped', hz: 200 });
eq('many signals (no capture range): never out of reach', resolveClick(850, [700], Infinity), { kind: 'plain', hz: 850 });
eq('a non-number track is ignored', resolveClick(700, [NaN, 705], 100), { kind: 'snapped', hz: 705 });

console.log(failed === 0 ? 'ALL PASS (snap)' : `${failed} FAILED (snap)`);
process.exit(failed === 0 ? 0 : 1);
