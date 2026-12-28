// M66 (T66.8a): the word of the class of a station (`reachKey`, the twin of `cw_lang::station_grade::reach`): within reach, too fast, too weak, both, none for a grey light.
// usage: node tools/web/test-reach.mjs
import { reachKey } from '../../web/stations.js';
import { axisTicks } from '../../web/trace.js';

let failed = 0;
const check = (name, ok) => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}`);
  if (!ok) failed += 1;
};
check('both parts ok: in reach', reachKey({ grade: 'ok', tempo: 'ok', strength: 'ok' }) === 'stations_reach_ok');
check('a speed beyond the limit, even slightly: too fast', reachKey({ grade: 'borderline', tempo: 'borderline', strength: 'ok' }) === 'stations_reach_fast' && reachKey({ grade: 'hard', tempo: 'bad', strength: 'ok' }) === 'stations_reach_fast');
check('a weak strength: too weak', reachKey({ grade: 'hard', tempo: 'ok', strength: 'bad' }) === 'stations_reach_weak');
check('both: too fast and weak', reachKey({ grade: 'hard', tempo: 'bad', strength: 'borderline' }) === 'stations_reach_both');
check('a grey light and no row have no word', reachKey({ grade: 'unknown', tempo: 'unknown', strength: 'ok' }) === null && reachKey(null) === null);
check('a light that is still green or red beside a reading that was just lost: no word, not "too fast" (T67.33f)', ['ok', 'borderline', 'hard'].every((grade) => reachKey({ grade, tempo: 'unknown', strength: 'ok', wpm: null }) === null && reachKey({ grade, tempo: 'ok', strength: 'unknown', snr_db: null }) === null));
// M66 (T66.8b): the ticks of the time axis of the trace, the same vectors as `cw_lang::trace::axis_ticks`
check('axis: no ticks for a span under 5 s or a bad one', axisTicks(2).length === 0 && axisTicks(NaN).length === 0);
check('axis: round steps, the same as the program', JSON.stringify(axisTicks(30)) === '[5,10,15,20,25]' && JSON.stringify(axisTicks(120)) === '[20,40,60,80,100]');
check('axis: never more than six ticks', [8, 45, 120, 330].every((x) => axisTicks(x).length <= 6));
console.log(failed ? `${failed} FAILED (reach)` : 'ALL PASS (reach)');
process.exit(failed ? 1 : 0);
