// M66 (T66.6): the pure rules of the exchange card (`web/exchcard.js`, the twin of `cw_lang::exch_card`): the steps are facts of the
// areas, a field is sure / unsure / missing, a role needs a sure callsign of an area, the end is supposed only for the run station.
// usage: node tools/web/test-exchcard.mjs
import { qsoSteps, fieldState, fieldMark, exchangeComplete, roleOf, endingChannel, channelOfCall } from '../../web/exchcard.js';

let failed = 0;
const check = (name, ok, info = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${ok ? '' : info}`);
  if (!ok) failed += 1;
};
const run = { call: 'DL1ABC', report: '5NN', field: null };
const caller = { call: '?', report: '5NN', field: null };
check('steps: a `?` callsign is no step, an exchange of either area is', JSON.stringify(qsoSteps(run, caller)) === '{"cq":true,"call":false,"exchange":true}');
check('steps: nothing read, no step', JSON.stringify(qsoSteps({}, {})) === '{"cq":false,"call":false,"exchange":false}');
check('field: sure, unsure (alternative or ?), missing', fieldState('5NN', 0) === 'sure' && fieldState('5NN', 1) === 'unsure' && fieldState('D?1', 0) === 'unsure' && fieldState('–', 0) === 'missing' && fieldState('', 2) === 'missing');
check('field: the three states have three different shapes', new Set(['sure', 'unsure', 'missing'].map((x) => fieldMark(x)[0])).size === 3);
check('previous: complete needs a report and a field', exchangeComplete({ report: '5NN', field: '15' }) && !exchangeComplete({ report: '5NN' }));
check('role: a sure callsign of an area has one', roleOf(run, { call: 'OK1ABC' }, 'DL1ABC') === 'cq' && roleOf(run, { call: 'OK1ABC' }, 'OK1ABC') === 'caller');
check('role: an unsure callsign, `?` and a stranger have none', roleOf(run, caller, 'DL1ABC', true) === null && roleOf(run, caller, '?') === null && roleOf(run, caller, 'K1A') === null);
const rows = [{ channel: 3, call: { text: 'DL1ABC', uncertain: false }, phase: { kind: 'closing' } }, { channel: 4, call: { text: 'K1A', uncertain: true }, phase: { kind: 'closing' } }];
check('end: the run station in the closing phase gives its channel; an unsure callsign does not', endingChannel(rows, run) === 3 && endingChannel(rows, { call: 'K1A' }) === null);
check('chip: the channel of a sure callsign', channelOfCall(rows, 'DL1ABC') === 3 && channelOfCall(rows, 'K1A') === null && channelOfCall(rows, '?') === null);
console.log(failed ? `${failed} FAILED (exchcard)` : 'ALL PASS (exchcard)');
process.exit(failed ? 1 : 0);
