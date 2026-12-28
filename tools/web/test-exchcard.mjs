// M66 (T66.6): the pure rules of the exchange card (`web/exchcard.js`, the twin of `cw_lang::exch_card`): the steps are facts of the
// areas, a field is sure / unsure / missing, a role needs a sure callsign of an area, the end is supposed only for the run station.
// usage: node tools/web/test-exchcard.mjs
import { qsoSteps, fieldState, fieldMark, exchangeComplete, roleOf, endingChannel, channelOfStation, listedStation, listedSpans, onceSpan } from '../../web/exchcard.js';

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
check('chip: the channel of a sure callsign', channelOfStation(rows, { call: 'DL1ABC' }) === 3 && channelOfStation(rows, { call: 'K1A' }) === null && channelOfStation(rows, { call: '?' }) === null && channelOfStation(rows, {}) === null);
// T67.20: the card shows a callsign of the list; the Radar and the labels keep the one that was read, and it is the same station
const listed = { call: 'DL1AXC', read: 'DL1ABC' };
check('a callsign of the list: the station is found by the one that was read too', roleOf(listed, {}, 'DL1ABC') === 'cq' && roleOf({}, listed, 'DL1ABC') === 'caller' && roleOf(listed, {}, 'DL1AXC') === 'cq' && endingChannel(rows, listed) === 3 && channelOfStation(rows, listed) === 3);
check('... an unsure one and an area with `?` by none', roleOf(listed, {}, 'DL1ABC', true) === null && roleOf({ call: '?', read: 'DL1ABC' }, {}, 'DL1ABC') === null && channelOfStation(rows, { call: 'S52AB', read: 'K1A' }) === null);
const shown = { call: 'DL1ABC', read: 'DL1A?D' };
const row = (text, channel = 3) => ({ channel, call: { text } });
const said = (x, r) => JSON.stringify(listedStation(x, r));
check('the queue: a station whose callsign the card has from the list', said({ run: shown, caller: {} }, row('DL1ABD')) === '{"shown":"DL1ABC","read":"DL1A?D"}' && said({ run: {}, caller: shown }, row('DL1A?D')) !== 'null');
check('... none for the callsign the card shows, another station, a card without the list, a row without a callsign', [row('DL1ABC'), row('DL1ABDX'), row('OK1ABD'), { channel: 3 }].every((r) => said({ run: shown, caller: {} }, r) === 'null') && said({ run: { call: 'DL1ABC' }, caller: {} }, row('DL1ABD')) === 'null' && said(null, row('DL1ABD')) === 'null');
const many = { run: shown, caller: {}, channels: [{ channel: 3, was: [1], run: shown, caller: {} }, { channel: 4, run: { call: 'K1A' }, caller: {} }] };
check('... with a card for every channel a station has its own', said(many, row('DL1ABD', 3)) !== 'null' && said(many, row('DL1ABD', 1)) !== 'null' && said(many, row('DL1ABD', 4)) === 'null' && said(many, row('DL1ABD', 9)) === 'null');
const spans = (line, a, b) => listedSpans(line, a, b).map((s) => line.slice(0, s.from) + '[' + line.slice(s.from, s.to) + ']').join();
check('a line of both areas: each callsign of the list in its own part', spans('1100: DL1ABC: 5NN | SP8ABC', shown, { call: 'SP8ABC', read: 'SP8ABD' }) === '1100: [DL1ABC],1100: DL1ABC: 5NN | [SP8ABC]' && spans('DL1ABC | DL1ABC', {}, shown) === 'DL1ABC | [DL1ABC]' && spans('– | DL1ABC', shown, {}) === '' && spans('DL1ABC', { call: 'DL1ABC' }, null) === '');
// T67.45: the caller's number that was read in one transmission only, in a one-line form (the program's `once_in_line`)
const once = { call: 'SP8ABC', report: '5NN', field: '14', field_display: '14', by_ear: true };
check('T67.45: ... also in the row of a channel, which has no report', JSON.stringify(onceSpan('F5XYZ 14', once)) === '[{"from":6,"to":8,"byEar":true}]' && onceSpan('F5XYZ', once).length === 0);
check('T67.45: the number to check by ear is the one of the caller', JSON.stringify(onceSpan('DL1ABC: 5NN 14 | SP8ABC: 5NN 14 · x', once)) === '[{"from":29,"to":31,"byEar":true}]' && onceSpan('| SP8ABC: 5NN 14', { ...once, by_ear: undefined }).length === 0 && onceSpan('', null).length === 0 && onceSpan('DL1ABC', once).length === 0);
console.log(failed ? `${failed} FAILED (exchcard)` : 'ALL PASS (exchcard)');
process.exit(failed ? 1 : 0);
