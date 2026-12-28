// M50 T50.1 and T50.2: the "Radar" card of the Contest area: a row per station of the received slice (CW and RTTY on equal terms) with the pitch, the callsign,
// the speed or the baud rate, the level, the age and the phase of the newest transmission with what it is read from. The card is in the Contest only, it folds
// (and keeps that), a supposition says so, nothing in it says who answered whom. The rules themselves (freshness, phases) are `cw_lang::radar` and are tested there.
// usage: node tools/web/test-radar.mjs
import { start } from './harness.mjs';

const t = await start('radar', { fakeAudio: true });
const { check } = t;
const { resolveLevel, labelText, labelCall, placeFloors } = await import('../../web/wflabel.js');
const { mapRange, pinX, pinLevels, stripHeight, tickStep, detailStation, PIN_WIDTH_PX, PIN_STEP_PX } = await import('../../web/radar-map.js');
const { freshnessMark, radarFoldMark, ageText, phaseKey, sourceKey, isSupposition, callText, rateText, levelText, sapTexts, reasonText, groupKey, readSapProfile, queueTag, forecastText, readForecastOn, leftText, ownTempoApplies, nextStation, nextLines, nextIsFree, nextPlaces, freeText, awayText, eventPills, pillText, detailScore, pinStep } = await import('../../web/radar.js');

// pure
{
  // the arrows of the map (T66.11): the same vectors as `radar_map_ui::pin_step` of the program (review T66.12)
  const pins = [[1200, 1], [700, 4], [900, 2], [1500, 3]].map(([freq_hz, channel]) => ({ freq_hz, channel }));
  const got = [pinStep(pins, null, 'Home'), pinStep(pins, null, 'ArrowRight'), pinStep(pins, null, 'End'), pinStep(pins, 4, 'ArrowRight'), pinStep(pins, 2, 'ArrowRight'), pinStep(pins, 1, 'ArrowLeft'),
    pinStep(pins, 3, 'ArrowRight'), pinStep(pins, 4, 'ArrowLeft'), pinStep(pins, 99, 'ArrowRight'), pinStep([], null, 'Home'), pinStep([{ freq_hz: 700, channel: 5 }, { freq_hz: 700, channel: 2 }], null, 'Home'), pinStep(pins, 4, 'a')];
  check('T66.12: pinStep goes as the program\'s pin_step', JSON.stringify(got) === JSON.stringify([4, 4, 3, 2, 1, 2, 3, 4, 4, null, 2, null]), JSON.stringify(got));
}
check('every freshness has a shape and a word', freshnessMark('live', false)[0] !== freshnessMark('recent', false)[0] && freshnessMark('old', false)[1] === 'radar_old' && freshnessMark('stopped', false)[1] === 'radar_stopped' && freshnessMark('live', true)[1] === 'radar_closed');
check('the fold button says where a click goes', radarFoldMark(false)[0] === '▾' && radarFoldMark(false)[1] === 'radar_collapse' && radarFoldMark(true)[0] === '▸' && radarFoldMark(true)[1] === 'radar_expand');
const tt = (key, ...a) => `${key}:${a.join('/')}`;
check('the age is in seconds, then minutes', ageText(12, tt) === 'ago_s:12' && ageText(125, tt) === 'ago_min:2' && ageText(null, tt) === '');
check('T66.12: a station heard this second is "now", not "0 s ago"', ageText(0.2, tt) === 'radar_ongoing:' && ageText(0.6, tt) === 'ago_s:1');
check('phases and sources have a word each', phaseKey('cq') === 'radar_phase_cq' && phaseKey('closing') === 'radar_phase_closing' && phaseKey('x') === 'radar_phase_none' && sourceKey('words_and_station') === 'radar_src_station' && sourceKey('y') === null);
check('only the closing is a supposition', isSupposition('closing') && !isSupposition('cq') && !isSupposition('exchange') && !isSupposition('repeat'));
check('a callsign that is not sure ends in ?, none is a dash', callText({ text: 'DL1ABC', uncertain: true }) === 'DL1ABC?' && callText({ text: 'DL1ABC', uncertain: false }) === 'DL1ABC' && callText(null) === '—');
check('CW has WPM, RTTY has baud and shift, never WPM', rateText({ mode: 'cw', wpm: 24.4 }) === '24 WPM' && rateText({ mode: 'rtty', baud: 45.45, shift_hz: 170 }) === '45.45 Bd / 170 Hz' && rateText({ mode: 'rtty', baud: 45.45, shift_hz: 170 }, true) === '45,45 Bd / 170 Hz' && !rateText({ mode: 'rtty', baud: 50, shift_hz: 170, wpm: 20 }).includes('WPM'));
check('a level has one decimal, a dash when there is no reading', levelText({ snr_db: 15.55 }) === '15.6 dB' && levelText({ snr_db: null }) === '— dB' && levelText({ snr_db: 15.55 }, true) === '15,6 dB');

// Smart S&P (T50.3): the words of a score
const score = { channel: 1, outside: null, group: 'window', points: 84, coverage: 1, parts: [{ component: 'phase', weight: 30, value: 1 }, { component: 'tempo', weight: 20, value: null }], reasons: [{ kind: 'cq_ended', value: null, fact: true }, { kind: 'tempo_ok', value: 22.4, fact: true }], caveats: [{ kind: 'call_unsure', value: null, fact: true }] };
const sx = sapTexts(score, tt);
// T66.12b: the points order the queue and are not shown: the head is the group word, no tooltip of the components
check('a score is a group word with reasons and notes, no points', sx.head === 'sap_group_window:' && !('parts' in sx) && !JSON.stringify(sx).includes('84'), JSON.stringify(sx));
check('a reason carries its number as a whole number, a missing one as a dash', reasonText({ kind: 'tempo_ok', value: 22.4 }, tt) === 'sap_r_tempo_ok:22' && reasonText({ kind: 'tempo_ok', value: null }, tt) === 'sap_r_tempo_ok:—' && reasonText({ kind: 'strong', value: 14.25 }, tt, true) === 'sap_r_strong:14,3', JSON.stringify([reasonText({ kind: 'strong', value: 14.25 }, tt, true)]));
check('a row outside the scoring has no score line', sapTexts({ ...score, outside: 'closed' }, tt) === null && sapTexts(undefined, tt) === null);
check('a group has a word', groupKey('window') === 'sap_group_window' && groupKey('prepare') === 'sap_group_prepare' && groupKey('watch') === 'sap_group_watch' && groupKey('x') === 'sap_group_watch');
const mem = (o) => ({ get: (k, d) => (k in o ? o[k] : d) });
check('the profile has defaults, a range and a fallback for an unknown strategy', readSapProfile(mem({})).own_wpm === 18 && readSapProfile(mem({ sap_own_wpm: '500' })).own_wpm === 60 && readSapProfile(mem({ sap_own_wpm: 'x' })).own_wpm === 18 && readSapProfile(mem({ sap_strategy: 'loud' })).strategy === 'easy' && readSapProfile(mem({ sap_strategy: 'quiet' })).strategy === 'quiet');

// T50.10 P1: the time left of the window; only the window group has one, and the head keeps its points
check('P1: the window says the whole seconds left, other groups and missing numbers say nothing', leftText({ window_left_s: 6 }, tt) === 'sap_window_left:6' && leftText({ window_left_s: null }, tt) === null && leftText({}, tt) === null && leftText(undefined, tt) === null);
const sxw = sapTexts({ ...score, window_left_s: 6 }, tt);
check('P1: the left time is apart from the head', sxw.left === 'sap_window_left:6' && !sxw.head.includes('sap_window_left') && sapTexts({ ...score, group: 'prepare' }, tt).left === null);
// T50.10 P4: the own speed is asked for unless the receiver is RTTY and no row is CW (the vectors of `own_tempo_applies` of the program)
check('P4: a CW receiver always asks, Band mode keeps it, RTTY only does not, RTTY with nothing heard does not', ownTempoApplies([], false) && ownTempoApplies([{ mode: 'cw' }], true) && ownTempoApplies([{ mode: 'rtty' }, { mode: 'cw' }], true) && !ownTempoApplies([{ mode: 'rtty' }], true) && !ownTempoApplies([], true) && !ownTempoApplies(undefined, true));
// T50.10 P5: the next station of the queue
check('P5: the choice, then the pinned station, then the first proposal', nextStation({ selected: 7, pinned: 9, slots: [4] }) === 7 && nextStation({ selected: null, pinned: 9, slots: [4] }) === 9 && nextStation({ selected: null, pinned: null, slots: [4, 5] }) === 4 && nextStation({ selected: null, pinned: null, slots: [] }) === null && nextStation(null) === null);
const nextOf = (score, row = {}, queue = {}) => nextLines({ rows: [{ channel: 1, freq_hz: 612.3, snr_db: 18.2, call: { text: 'DL1ABC' }, ...row }], sap: { scores: [{ channel: 1, points: 84, ...score }], queue: { selected: null, pinned: null, slots: [1], ...queue } } }, tt);
const nl = nextOf({ window_left_s: 5, free: 'waiting' });
// T66.12b: no points in the line; FUNC2.9: the bar takes the first line it has room for
check('P5: the lines have the call, pitch, level, whether it is free and the time left; each is shorter, the last is the call and the pitch', JSON.stringify(nl) === JSON.stringify(['bar_next:DL1ABC  612\u00a0Hz  next_heard:18  bar_free:  sap_window_left:5', 'bar_next:DL1ABC  612\u00a0Hz  bar_free:  sap_window_left:5', 'bar_next:DL1ABC  612\u00a0Hz', '\u25b6 DL1ABC  612\u00a0Hz']) && nextLines({ rows: [], sap: { scores: [], queue: { slots: [] } } }, tt).length === 0 && nextLines(null, tt).length === 0, JSON.stringify(nl));
check('FUNC2.9: a station in a contact is busy, one that is not known says nothing', nextOf({ free: 'in_contact' })[1] === 'bar_next:DL1ABC  612\u00a0Hz  bar_busy:' && !nextOf({ free: 'unknown' }).some((l) => l.includes('bar_')&& (l.includes('bar_free:') || l.includes('bar_busy:'))));
check('FUNC2.9: the bar says "free" only for a CQ that has ended, a supposition has its mark, a CQ that goes on is a CQ', nextOf({ free: 'ending' })[1].endsWith('  bar_free:?') && nextOf({ free: 'calling_cq' })[1].endsWith('  next_free_cq:') && nextOf({ free: 'repeats_cq' })[1].endsWith('  next_free_repeats:') && ['waiting', 'calling_cq', 'repeats_cq', 'ending', 'in_contact', 'unknown'].filter((free) => nextIsFree({ sap: { scores: [{ channel: 1, free }], queue: { slots: [1] } } })).join() === 'waiting' && !nextIsFree(null));
check('FUNC2.9: whether it can be called, in words', ['waiting', 'calling_cq', 'repeats_cq', 'ending', 'in_contact', 'unknown', undefined].map((f) => freeText(f, tt)).join() === 'next_free_waiting:,next_free_cq:,next_free_repeats:,next_free_ending:,next_free_busy:,next_free_unknown:,next_free_unknown:');
check('FUNC2.9: the places keep the next station among them', nextPlaces({ pinned: 9, slots: [1, 2, 3], selected: null }, 3).join() === '9,1,2' && nextPlaces({ pinned: 9, slots: [1, 2, 3], selected: 3 }, 2).join() === '2,3' && nextPlaces({ pinned: null, slots: [], selected: null }, 3).length === 0 && nextPlaces(null, 3).length === 0);
check('FUNC2.9: what was left out says its time or the next CQ', awayText({ channel: 1, left_s: 74 }, [{ channel: 1, call: { text: 'OH0X' } }], tt) === 'OH0X \u00b7 74 s' && awayText({ channel: 2, left_s: null }, [], tt) === '? \u00b7 next_away_cq:' && awayText({ channel: 3, left_s: null }, [{ channel: 3, freq_hz: 1450.2, call: null }], tt) === '1450\u00a0Hz \u00b7 next_away_cq:');

// the forecast of the end of a QSO (T50.5): an interval of whole seconds, a setting that is off by default
check('a forecast is an interval of whole seconds, one number when the ends meet', forecastText({ from_s: 4, to_s: 7 }, tt) === 'fc_label:4\u20137' && forecastText({ from_s: 5, to_s: 5 }, tt) === 'fc_label:5');
check('the forecast is off by default and on only for 1', !readForecastOn(mem({})) && !readForecastOn(mem({ radar_forecast: '0' })) && readForecastOn(mem({ radar_forecast: '1' })));

// M66 T66.3: the geometry of the map has the vectors of `cw_lang::radar_map` (nine stations in a cluster, one of them RTTY)
{
  const f = [702, 710, 718, 731, 745, 760, 802, 815, 2210];
  const range = mapRange(f, null);
  check('M66: the range is fitted to the stations and rounded out to 100 Hz', range[0] === 700 && range[1] === 2300, JSON.stringify(range));
  const one = mapRange([650], null);
  check('M66: one station gets the least width (600 Hz) and is inside', one[1] - one[0] === 600 && one[0] <= 650 && 650 <= one[1], JSON.stringify(one));
  check('M66: with no station the range follows the window of the waterfall, else the default', JSON.stringify(mapRange([], [300, 1100])) === '[300,1100]' && JSON.stringify(mapRange([], null)) === '[400,1600]' && JSON.stringify(mapRange([], [5, 5])) === '[400,1600]');
  const xs = f.map((x) => pinX(x, range));
  const lv = pinLevels(xs, 600);
  let clash = false;
  for (let i = 0; i < f.length; i++) for (let j = i + 1; j < f.length; j++) if (lv[i] === lv[j] && Math.abs(xs[i] - xs[j]) * 600 < PIN_WIDTH_PX) clash = true;
  check('M66: nine stations in a cluster: no two pins of a level touch, the first and the far RTTY pin are on level 0', !clash && lv[0] === 0 && lv[8] === 0 && Math.max(...lv) >= 2 && Math.max(...lv) < 9 && stripHeight(lv) === (Math.max(...lv) + 1) * PIN_STEP_PX, JSON.stringify(lv));
  check('M66: the lowest free level is used again', JSON.stringify(pinLevels([0, 0.01, 0.9], 600)) === '[0,1,0]');
  check('M66: a position is clamped, a ruler of no width is the middle', pinX(500, [400, 600]) === 0.5 && pinX(100, [400, 600]) === 0 && pinX(900, [400, 600]) === 1 && pinX(1, [5, 5]) === 0.5);
  check('M66: the ticks keep their distance (the program has the same vectors)', tickStep([400, 1600], 1200) === 100 && tickStep([400, 1600], 600) === 200 && tickStep([0, 4000], 400) === 1000 && tickStep([700, 2300], 300) === 500);
  check('M66: the details card follows the focus while it is a row, else the choice of the queue', detailStation([{ channel: 1 }, { channel: 2 }], { selected: 1 }, 2) === 2 && detailStation([{ channel: 1 }], { selected: 1 }, 2) === 1 && detailStation([{ channel: 1 }], { selected: 5 }, null) === null && detailStation([], { selected: 1 }, null) === null);
}

// the pills of the events (UX review of M66): newest first, folded, at most three, without the phase the card shows (the vectors of `cw_lang::radar::event_pills`)
{
  const ev = (kind, t) => ({ kind, t, supposition: kind === 'closing', quote: `w${t}` });
  const p1 = eventPills([ev('cq', 1), ev('exchange', 2), ev('exchange', 3), ev('closing', 4)], { kind: 'closing' });
  check('M66: the pills are newest first, folded, without the phase of the row', JSON.stringify(p1.map((p) => [p.kind, p.count, p.quote])) === JSON.stringify([['exchange', 2, 'w3'], ['cq', 1, 'w1']]), JSON.stringify(p1));
  const p2 = eventPills([ev('repeat', 1), ev('cq', 2), ev('exchange', 3), ev('closing', 4)], null);
  check('M66: at most three pills, the newest stays without a phase', JSON.stringify(p2.map((p) => p.kind)) === JSON.stringify(['closing', 'exchange', 'cq']) && eventPills([], null).length === 0 && eventPills(undefined, null).length === 0);
  const sc = { points: 41, reasons: [{ kind: 'ending', fact: false }, { kind: 'tempo_ok', fact: true }], caveats: [{ kind: 'ending', fact: false }] };
  const d = detailScore(sc, { kind: 'closing' });
  check('M66: the details card does not repeat the probable end of the phase line', d.reasons.length === 1 && d.reasons[0].kind === 'tempo_ok' && d.caveats.length === 0 && detailScore(sc, { kind: 'cq' }) === sc && detailScore(sc, null) === sc && detailScore(null, { kind: 'closing' }) === null);
  check('M66: a folded pill has a count', pillText({ kind: 'exchange', count: 2 }, (k) => k) === 'radar_phase_exchange \u00d72' && pillText({ kind: 'closing', count: 1 }, (k) => k) === 'radar_phase_closing?');
}

// M66 T66.4: the levels of the labels, their text and the floors (the vectors of `cw_lang::wf_label`)
{
  // T66.12b: "call + points" is gone with the points on the screen: the old yes is the callsign in every area, a stored `points` is the callsign
  check('M66: the old yes/no setting migrates (call, off stays off), the old word points is the callsign', resolveLevel('', true) === 'call' && resolveLevel('', false) === 'off' && resolveLevel('full', false) === 'full' && resolveLevel('junk', true) === 'call' && resolveLevel('points', false) === 'call');
  // the vectors of `cw_lang::wf_label`
  const calls = [['DL1ABC', 'CQ DL1ABC', 'DL1ABC'], ['DL1ABC?', null, 'DL1ABC?'], ['DL1ABC?', 'DL1ABC?', 'DL1ABC?'], ['DL1ABC?', 'DL1ABC', 'DL1ABC'], ['DL1ABC?', 'S52AB', 'DL1ABC?'], [null, 'CQ DL1ABC', 'CQ DL1ABC'], [null, null, null]];
  check('T39.36: the callsign of a label is the Radar\'s, but a sure one of the card is not doubted', calls.every(([radar, card, want]) => labelCall(radar, card) === want), JSON.stringify(calls.map(([radar, card]) => labelCall(radar, card))));
  check('M66: a label says more with each level', labelText('call', '1', 'DL1ABC', 6) === '[1] DL1ABC' && labelText('full', '1', 'DL1ABC', 6) === '[1] DL1ABC 6s' && labelText('full', null, '612 Hz', null) === '612 Hz');
  const full = [100, 160];
  const fl = placeFloors(Array.from({ length: 4 }, () => ({ full, short: [100, 130] })), [], 4, 3);
  check('M66: close labels go to the next floor, the fourth is left out', JSON.stringify(fl) === JSON.stringify([{ short: false, floor: 0 }, { short: false, floor: 1 }, { short: false, floor: 2 }, null]), JSON.stringify(fl));
  const sh = placeFloors([{ full: [0, 100], short: null }, { full: [0, 100], short: null }, { full: [0, 100], short: null }, { full: [90, 190], short: [120, 150] }], [], 4, 3);
  check('M66: the short form is used when only it fits', JSON.stringify(sh[3]) === JSON.stringify({ short: true, floor: 0 }), JSON.stringify(sh));
  // what stands at the axis (a triangle of a listening place, 96 to 108) lifts the labels it would touch; a picture with one floor has no other place for them
  const same = [90, 90, 90].map(() => ({ full: [90, 150], short: null }));
  const lifted = [[{ full: [100, 160], short: null }], [{ full: [111, 160], short: null }], [{ full: [112, 160], short: null }], same].map((items) => placeFloors(items, [[96, 108]], 4, 3).map((p) => p?.floor ?? null));
  check('FUNC6.4: what stands at the axis lifts the labels it would touch', JSON.stringify([...lifted, placeFloors(same, [[96, 108]], 4, 1)]) === JSON.stringify([[1], [1], [0], [1, 2, null], [null, null, null]]), JSON.stringify(lifted));
}

try {
  // T66.15: one look (the map, the details card of one station, the list of lines): the checks of the rows of M50 read the details card of each station
  const page = await t.open({ width: 1100, height: 700, lang: 'en' });
  check('Ragchew has no Radar card', await page.isHidden('#card-radar'));
  await page.click('#ws-contest-btn');
  check('the Contest has the card, with the empty note', (await page.isVisible('#card-radar')) && (await page.textContent('#radar-title')) === 'Radar' && (await page.isVisible('#radar-none')) && !(await page.isVisible('#radar-list')));
  // T57.1 D7: Stop (and before the first Start) the card says it does not listen, in one line at 1366 px; while a receiver runs it waits for a signal
  // (all signals and a silent microphone: with one signal the tuned channel is a row of the Radar from the first 30 ms of sound on, silent or not,
  // and the beep of Chromium's own microphone is a station)
  const silence = () => { navigator.mediaDevices.getUserMedia = async () => new AudioContext().createMediaStreamDestination().stream; };
  const idle = await t.open({ width: 1366, height: 768, lang: 'en', init: silence });
  await idle.click('#ws-contest-btn');
  await idle.click('#mode-many-btn');
  const oneLine = (sel) => idle.evaluate((x) => { const e = document.querySelector(x); const cs = getComputedStyle(e); return e.getBoundingClientRect().height <= parseFloat(cs.lineHeight === 'normal' ? parseFloat(cs.fontSize) * 1.4 : cs.lineHeight) * 1.5; }, sel);
  const idleNone = await idle.textContent('#radar-none');
  check('D7: not running, the empty card says "Not listening", not "Waiting for a signal"', /Not listening/.test(idleNone) && !/Waiting/.test(idleNone) && /Not listening/.test(await idle.textContent('#radar-summary')), `${idleNone} | ${await idle.textContent('#radar-summary')}`);
  check('D7: the line and the summary are one line at 1366 px', (await oneLine('#radar-none')) && (await oneLine('#radar-summary')));
  await idle.click('#run-btn');
  await idle.waitForFunction(() => window.__cw.state === 'running' && window.__cw.stats.streamTime > 0.5, null, { timeout: 30000 }); // (it stays so)
  const runNone = await idle.textContent('#radar-none');
  check('D7: running, it waits for a signal (one line at 1366 px)', /Waiting for signal/.test(runNone) && /Waiting/.test(await idle.textContent('#radar-summary')) && (await oneLine('#radar-none')) && (await oneLine('#radar-summary')), `${runNone} | ${await idle.textContent('#radar-summary')}`);
  await idle.evaluate(() => window.__cwTest.stop());
  await idle.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 30000 });
  check('D7: after Stop it says so again', /Not listening/.test(await idle.textContent('#radar-none')) && /Not listening/.test(await idle.textContent('#radar-summary')));
  await idle.close();
  // the DX area has no Radar card
  await page.click('#ws-dx-btn');
  check('DX has no Radar card and no queue', (await page.isHidden('#card-radar')) && !(await page.isVisible('#sap-queue')));
  // D9: with no stored level the labels of DX are the callsign (no scoring there), of Contest the callsign and points
  const dxLevel = await page.$eval('#wf-labels', (e) => e.value);
  await page.click('#ws-ragchew-btn');
  check('Ragchew has none', await page.isHidden('#card-radar'));
  await page.click('#ws-contest-btn');
  // T66.12b: the Contest default was "points"; with no points on the screen it is the callsign too
  check('D9: the default labels are "call" in DX and in Contest', dxLevel === 'call' && (await page.$eval('#wf-labels', (e) => e.value)) === 'call', `${dxLevel} | ${await page.$eval('#wf-labels', (e) => e.value)}`);
  {
    // T66.9: a phone has the callsign alone on the waterfall by default, in Contest too
    const phone = await t.open({ width: 390, height: 844, lang: 'en' });
    await phone.evaluate(() => document.getElementById('ws-contest-btn').click());
    check('T66.9: on a phone the default labels are "call" in Contest', (await phone.$eval('#wf-labels', (e) => e.value)) === 'call', await phone.$eval('#wf-labels', (e) => e.value));
    await phone.close();
  }
  check('back in Contest the card of the next stations is one line, without its buttons (T67.33a)', (await page.$$('#sap-queue button')).length === 0 && (await page.textContent('#sap-queue .nx-empty')) === 'none yet' && (await page.$eval('#card-queue', (c) => c.getBoundingClientRect().height)) <= 40);
  await page.evaluate(() => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: [], sap: { version: 'sap-1', profile: { own_wpm: 18, strategy: 'easy' }, scores: [], queue: { epoch: 1, pinned: null, lost: null, slots: [], selected: null, can_back: true } } }) }));
  check('back in Contest the buttons name their keys and the settings line is back', (await page.$$eval('#sap-queue .sq-buttons button', (b) => b.map((x) => x.title[0]))).join('') === 'NFKHB' && (await page.isVisible('#sap-settings')) && (await page.isVisible('#radar-summary')));
  // T50.10 P2: the scoring settings are folded under one line, the state is kept
  check('P2: the settings are folded by default, with the heading visible', !(await page.$eval('#sap-settings', (d) => d.open)) && (await page.isVisible('#sap-settings > summary')) && !(await page.isVisible('#sap-strategy')) && (await page.textContent('#sap-settings > summary')) === 'Scoring settings');
  await page.click('#sap-settings > summary');
  // the `toggle` event of <details> comes after the click (a task of its own): wait for the stored state, not for a time
  await page.waitForFunction(() => localStorage.getItem('cw.radar_settings_open') === '1', null, { timeout: 5000 }).catch(() => {});
  check('P2: a click on the heading opens them (speed, strategy, forecast) and the state is stored', (await page.isVisible('#sap-strategy')) && (await page.isVisible('#fc-on')) && (await page.evaluate(() => localStorage.getItem('cw.radar_settings_open'))) === '1');

  const rows = [
    { channel: 1, mode: 'cw', freq_hz: 612.3, call: { text: 'DL1ABC', uncertain: false, in_book: true }, last_read_s: 10, age_s: 2, freshness: 'live', closed_for_s: null, wpm: 28, baud: null, shift_hz: null, snr_db: 21.5, doubt: { unsure: 3, of: 40 }, tail: 'CQ TEST DL1ABC', phase: { kind: 'cq', source: 'words', t_end: 10, ongoing: true, quote: 'CQ TEST DL1ABC' } },
    { channel: 2, mode: 'cw', freq_hz: 700, call: { text: 'K1A?C', uncertain: true, in_book: false }, last_read_s: 5, age_s: 40, freshness: 'old', closed_for_s: null, wpm: null, baud: null, shift_hz: null, snr_db: null, doubt: null, tail: 'K1A?C 5NN', phase: { kind: 'closing', source: 'words_and_station', t_end: 5, ongoing: false, quote: 'TU 73' } },
    { channel: 3, mode: 'rtty', freq_hz: 1500, call: null, last_read_s: 8, age_s: 5, freshness: 'recent', closed_for_s: null, wpm: null, baud: 45.45, shift_hz: 170, snr_db: null, doubt: null, tail: 'RYRYRY', phase: null },
    { channel: 4, mode: 'cw', freq_hz: 805, call: null, last_read_s: 1, age_s: null, freshness: 'old', closed_for_s: 70, wpm: 18, baud: null, shift_hz: null, snr_db: 12, doubt: null, tail: '', phase: null },
  ];
  const scores = [
    { channel: 1, outside: null, group: 'window', points: 84, coverage: 1, parts: [{ component: 'phase', weight: 30, value: 1 }, { component: 'tempo', weight: 20, value: 0.5 }], reasons: [{ kind: 'cq_ended', value: null, fact: true }, { kind: 'strong', value: 21.5, fact: true }], caveats: [{ kind: 'doubt', value: 3, fact: true }] },
    { channel: 2, outside: 'old', group: 'prepare', points: null, coverage: 0, parts: [], reasons: [], caveats: [] },
    { channel: 3, outside: null, group: 'prepare', points: 61, coverage: 0.6, parts: [{ component: 'phase', weight: 30, value: 0.8 }], reasons: [{ kind: 'ending', value: null, fact: false }], caveats: [{ kind: 'call_none', value: null, fact: true }] },
    { channel: 4, outside: 'closed', group: 'watch', points: null, coverage: 0, parts: [], reasons: [], caveats: [] },
  ];
  const sap = { version: 'sap-1', profile: { own_wpm: 18, strategy: 'easy' }, scores, queue: { epoch: 1, pinned: null, lost: null, slots: [1, 3], selected: 1, can_back: false } };
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows, sap });
  // the details card of a station: the list drawn with that station chosen (`detailStation`), as a click on its pin or line shows it
  const detailsOf = async (p, r, s, ch, extra = {}) => {
    await p.evaluate(({ r, sap, extra }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap, ...extra }) }), { r, sap: { ...s, queue: { ...s.queue, selected: ch } }, extra });
    return p.$eval('#radar-list .rd-details', (e) => ({ ch: e.dataset.ch, text: e.textContent.replace(/\s+/g, ' '), label: e.getAttribute('aria-label'),
      shape: [...e.querySelectorAll('.rd-dmeta .rd-fact')].pop()?.textContent.replace(/^[\s·]+/, '')[0], groupTitle: e.querySelector('.rd-dgroup')?.getAttribute('title') ?? null,
      group: e.querySelector('.rd-dgroup')?.textContent ?? '', guesses: e.querySelectorAll('.rd-chip.guess').length }));
  };
  const lis = [];
  for (const ch of [1, 2, 3, 4]) lis.push(await detailsOf(page, rows, sap, ch));
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows, sap });
  // the forecast (T50.5): the checkbox is off, the row of the station that has one carries an italic line with the interval and the worker is told on a change
  check('the forecast switch is off by default and a list without forecasts has no forecast line', !(await page.isChecked('#fc-on')) && (await page.$$('#radar-list .rd-forecast')).length === 0);
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap, forecasts: [{ channel: 1, from_s: 4, to_s: 7, cycles: 3 }] }) }), { r: rows, sap });
  const fcLine = await page.$$eval('#radar-list .rd-forecast', (ls) => ls.map((l) => ({ text: l.textContent, title: l.title, tag: l.parentElement.dataset.ch })));
  check('a forecast is a line on the row of its station, worded as a supposition with the interval', fcLine.length === 1 && fcLine[0].tag === '1' && fcLine[0].text === 'closing expected to end in 4\u20137 s' && fcLine[0].title.includes('3 earlier cycles'), JSON.stringify(fcLine));
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows, sap });
  await page.check('#fc-on');
  check('the switch is kept as a setting', (await page.evaluate(() => localStorage.getItem('cw.radar_forecast'))) === '1');
  await page.uncheck('#fc-on');
  check('and kept off', (await page.evaluate(() => localStorage.getItem('cw.radar_forecast'))) === '0');
  check('a line per station, the details card follows the chosen one', (await page.$$('#radar-list .rd-listline')).length === 4 && lis.map((l) => l.ch).join('') === '1234', JSON.stringify(lis.map((l) => l.ch)));
  check('CW row: pitch, call, speed, level, age and the CQ with its source', /612 Hz/.test(lis[0].text) && lis[0].text.includes('DL1ABC') && lis[0].text.includes('28 WPM') && lis[0].text.includes('21.5 dB') && lis[0].text.includes('2 s ago') && lis[0].text.includes('CQ') && lis[0].text.includes('fact: from the words'), lis[0].text);
  check('a phase that is going on says so, a doubt is counted', lis[0].text.includes('now') && lis[0].text.includes('3 of 40'), lis[0].text);
  check('a closing is a supposition, the call is marked as not sure', lis[1].text.includes('probable end') && lis[1].text.includes('supposition: from the words and a known callsign') && lis[1].text.includes('K1A?C?'), lis[1].text);
  // (the details card leaves a missing level out, review T66.12; the old row said "— dB")
  check('RTTY row: baud and shift, no WPM, no level, no call', lis[2].text.includes('45.45 Bd / 170 Hz') && !lis[2].text.includes('WPM') && !lis[2].text.includes(' dB') && lis[2].text.includes('—') && lis[2].text.includes('no phase recognised'), lis[2].text);
  check('a closed row says so and shows how long ago', lis[3].text.includes('gone') && lis[3].text.includes('1 min ago'), lis[3].text);
  check('the freshness is a shape besides the colour', new Set(lis.map((l) => l.shape)).size >= 3, JSON.stringify(lis.map((l) => l.shape)));
  check('a row has an accessible name', lis.every((l) => l.label && l.label.length > 10));
  check('the card says nothing about who answered whom', !lis.some((l) => /answer|odpowied|reply/i.test(l.text)));
  // T66.12b: the group word without the points
  check('Smart S&P: the window row has its group, reasons and note, no points', lis[0].text.includes('window to call') && !lis[0].text.includes('84') && !lis[0].text.includes('pts') && lis[0].text.includes('CQ has just ended') && lis[0].text.includes('strong signal (21.5 dB)') && lis[0].text.includes('3 doubtful characters'), lis[0].text);
  check('a supposition is in italics and named', lis[2].text.includes('get ready') && !lis[2].text.includes('61 pts') && lis[2].text.includes('probably ends the contact') && lis[2].guesses === 1 && lis[2].text.includes('no callsign yet'), lis[2].text);
  check('rows outside the scoring have no score line', !lis[1].text.includes('pts') && !lis[3].text.includes('pts') && !lis[1].text.includes('window to call'));
  // T66.12b: the tooltip of the components of the points went with the points
  check('the group has no tooltip of the components of the points', lis[0].groupTitle === null);
  check('the summary counts the stations', (await page.textContent('#radar-summary')) === 'Stations: 4');
  // T50.10 P1: the window row says how long the window lasts, the other rows do not
  const sapLeft = { ...sap, scores: sap.scores.map((x) => (x.group === 'window' ? { ...x, window_left_s: 6 } : { ...x, window_left_s: null })) };
  const left = [(await detailsOf(page, rows, sapLeft, 1)).group, (await detailsOf(page, rows, sapLeft, 3)).group];
  check('P1: only the window row says "6 s left", beside its group', left[0].endsWith('· 6 s left') && !left[1].includes('left'), JSON.stringify(left));
  // (the queue has no entries since T66.15: its places are the pins and the lines; the time left is in the details card and in the line of the bar, P5)
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows, sap });
  // T50.10 P4: the own speed leaves the settings with the RTTY receiver and no CW row, and stays with the CW rows of Band mode
  check('P4: with the CW receiver the speed is asked for', await page.isVisible('#sap-tempo-group'));
  await page.click('#mode-rtty-btn');
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r.filter((x) => x.mode === 'rtty'), sap }) }), { r: rows, sap });
  check('P7: RTTY without a chosen contest: the card says where the contest is chosen', (await page.isVisible('#exchange-contest-hint')) && (await page.textContent('#exchange-contest-hint')) === 'Choose a contest in Settings (Context tab)');
  // T67.38a (finding 18): "Next stations" names an RTTY station by its mark, as the Mark field, in both polarities; the row has the middle of the tones
  const named = async (reverse) => {
    await page.evaluate(({ r, sap: s, rev }) => {
      const box = document.getElementById('rtty-reverse');
      if (box.checked !== rev) { box.checked = rev; box.dispatchEvent(new Event('change')); }
      const centre = Number(document.getElementById('rtty-mark').value) + (rev ? -85 : 85);
      const row = { ...r.find((x) => x.mode === 'rtty'), channel: 3, freq_hz: centre, shift_hz: 170 };
      const slots = { ...s, scores: [], queue: { epoch: 1, pinned: null, lost: null, slots: [3], selected: 3, can_back: false } };
      window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: [row], sap: slots }) });
    }, { r: rows, sap, rev: reverse });
    return page.evaluate(() => [document.getElementById('radar-list').textContent.replace(/\s/g, ' '), document.querySelector('#sap-queue .nx-freq')?.textContent.replace(/\s/g, ' '), `${document.getElementById('rtty-mark').value} Hz`]);
  };
  for (const reverse of [true, false]) {
    const [radar, card, field] = await named(reverse);
    check(`T67.38a: an RTTY station has the frequency of the Mark field (${reverse ? 'reversed' : 'normal'})`, card === field && /^\d+ Hz$/.test(card) && radar.includes(field), `${card} and ${radar} vs ${field}`);
  }
  check('P4: RTTY, no CW row: the speed is not asked for, the strategy still is', !(await page.isVisible('#sap-tempo-group')) && (await page.isVisible('#sap-strategy')));
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows, sap });
  check('P4: RTTY with a CW row in the list (Band mode): the speed stays', await page.isVisible('#sap-tempo-group'));
  // the compact bar names it the same way (it is asked with the station of the check above, in RTTY)
  await page.evaluate(({ r, sap: s }) => {
    window.__rttyOnly = { epoch: 1, running: true, rows: [{ ...r.find((x) => x.mode === 'rtty'), channel: 3, freq_hz: Number(document.getElementById('rtty-mark').value) + 85, shift_hz: 170 }], sap: { ...s, scores: [], queue: { epoch: 1, pinned: null, lost: null, slots: [3], selected: 3, can_back: false } } };
  }, { r: rows, sap });
  await page.click('#compact-btn');
  await page.evaluate(() => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify(window.__rttyOnly) }));
  const barNext = await page.evaluate(() => [window.__cwTest.compact().nextText, `${document.getElementById('rtty-mark').value}\u00a0Hz`]);
  check('T67.38a: the compact bar has the frequency of the Mark field too', barNext[0].includes(barNext[1]), barNext.join(' vs '));
  await page.evaluate(() => window.__cwTest.exitCompact());
  await page.click('#mode-one-btn');
  check('P7: CW: no hint', await page.isHidden('#exchange-contest-hint'));
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows, sap });
  // T50.10 P5: the compact bar names the next station of the queue (the choice, [1] 612 Hz DL1ABC; no points since T66.12b), in the Contest area
  await page.click('#compact-btn');
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows, sap });
  const nextTxt = await page.evaluate(() => { const c = window.__cwTest.compact(); return { hidden: c.nextHidden, text: c.nextText }; });
  check('P5: the bar has the next station line', !nextTxt.hidden && nextTxt.text === 'Next: DL1ABC  612\u00a0Hz  heard 22 dB', JSON.stringify(nextTxt));
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap: { ...sap, queue: { ...sap.queue, slots: [], selected: null, pinned: null } } }) }), { r: rows, sap });
  check('P5: an empty queue leaves the bar without the line', await page.evaluate(() => window.__cwTest.compact().nextHidden));
  await page.evaluate(() => window.__cwTest.exitCompact());
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows, sap });

  // the preferences: three levels, a field, a strategy; stored and sent to the worker
  check('the controls show the middle level and the easy strategy', (await page.inputValue('#sap-wpm')) === '18' && (await page.getAttribute('#sap-level button[data-level="intermediate"]', 'aria-pressed')) === 'true' && (await page.inputValue('#sap-strategy')) === 'easy');
  await page.click('#sap-level button[data-level="advanced"]');
  check('a level sets the own speed (28) and is stored', (await page.inputValue('#sap-wpm')) === '28' && (await page.evaluate(() => localStorage.getItem('cw.sap_own_wpm'))) === '28' && (await page.getAttribute('#sap-level button[data-level="advanced"]', 'aria-pressed')) === 'true');
  await page.fill('#sap-wpm', '23');
  check('a value of its own is no level', (await page.evaluate(() => localStorage.getItem('cw.sap_own_wpm'))) === '23' && (await page.$$eval('#sap-level button[aria-pressed="true"]', (b) => b.length)) === 0);
  await page.selectOption('#sap-strategy', 'quiet');
  check('the strategy is stored', (await page.evaluate(() => localStorage.getItem('cw.sap_strategy'))) === 'quiet');
  await page.fill('#sap-wpm', '500');
  check('a value out of range is not taken', (await page.evaluate(() => localStorage.getItem('cw.sap_own_wpm'))) === '23');
  // the queue "Next Best Station" (T50.4)
  // T66.15: the places of the queue are the pins and the lines of the card (no list of entries in the queue)
  const qpins = await page.$$eval('#radar-list .rd-pin', (b) => b.map((x) => [x.dataset.ch, x.textContent, x.getAttribute('aria-pressed')]).sort());
  check('the pins carry the places of the proposals, the choice pressed', JSON.stringify(qpins.filter((p) => /^\d$/.test(p[1]))) === JSON.stringify([['1', '1', 'true'], ['3', '2', 'false']]), JSON.stringify(qpins));
  check('a line in the queue carries its place', (await page.$$eval('#radar-list .rd-listline .rd-qtag', (e) => e.map((x) => x.textContent).filter(Boolean))).join(',') === '[1],[2]');
  const bar = await page.$$eval('#sap-queue .sq-buttons button', (b) => b.map((x) => [x.dataset.act, x.disabled]));
  check('the buttons: back is off when there is nothing to go back to, the others are on', JSON.stringify(bar) === JSON.stringify([['next', false], ['pin', false], ['skip', false], ['listen', false], ['back', true]]), JSON.stringify(bar));
  check('the queue says what it is and that nothing goes to the radio', (await page.$$eval('#sap-queue .sq-buttons button', (b) => b.every((x) => x.title.includes('radio')))));
  check('places are P for the pinned station, 1 to 3 for the proposals', queueTag({ pinned: 7, slots: [3, 4] }, 7) === 'P' && queueTag({ pinned: 7, slots: [3, 4] }, 4) === '2' && queueTag({ pinned: null, slots: [] }, 4) === null && queueTag(null, 1) === null);
  // a press carries the epoch of the list that was drawn, the channel of the entry clicked or none for the current choice
  const sent = await page.evaluate(async () => {
    const { QueueView } = await import('./radar.js');
    const root = document.createElement('div');
    const got = [];
    const note = document.createElement('p');
    const v = new QueueView(root, (k) => k, (...a) => got.push(a), note);
    const row = (channel) => ({ channel, freq_hz: 600 + channel, call: null });
    v.setData({ rows: [row(1), row(2)], sap: { scores: [], queue: { epoch: 5, pinned: 2, lost: null, slots: [1], selected: 2, can_back: true } } });
    root.querySelector('button[data-act="listen"]').click();
    v.setData({ rows: [], sap: { scores: [], queue: { epoch: 6, pinned: null, lost: 2, slots: [], selected: null, can_back: false } } });
    const lost = !note.hidden && note.textContent === 'sap_q_lost' && !root.textContent.includes('sap_q_lost');
    root.querySelector('button[data-act="pin"]').click(); // disabled: nothing to pin
    v.setData({ rows: [row(1), row(2)], sap: { scores: [], queue: { epoch: 7, pinned: null, lost: null, slots: [1], selected: null, can_back: true, away: [{ channel: 2, left_s: 74 }] } } });
    root.querySelector('.nx-row').click();
    root.querySelector('.nx-back').click();
    return { got, lost, unpin: !!root.querySelector('button[data-act="pin"]') };
  });
  check('a press gives the kind, the channel (none for the choice) and the epoch of the drawn list', JSON.stringify(sent.got) === JSON.stringify([['listen', null, 5], ['select', 1, 7], ['restore', 2, 7]]), JSON.stringify(sent.got));
  // T66.15: the choice by a place of the queue (it was an entry of the queue's list): a click on the pin or the line of a station of the queue
  // sends the choice with its channel and the epoch of the drawn list; a station outside the queue is only shown
  const picked = await page.evaluate(async () => {
    const { RadarView } = await import('./radar.js');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const got = [];
    const v = new RadarView(root, (k) => k, () => false, null, () => true, { act: (...a) => got.push(a), pills: () => true, windowHz: () => null });
    const row = (channel) => ({ channel, freq_hz: 500 + 100 * channel, call: null, age_s: 1, closed: false });
    v.setData({ epoch: 1, running: true, rows: [row(1), row(2), row(3)], sap: { scores: [], queue: { epoch: 9, pinned: null, lost: null, slots: [1, 3], selected: 1, can_back: false } } });
    root.querySelector('.rd-pin[data-ch="3"]').click();
    root.querySelector('.rd-listitem[data-ch="2"] .rd-listline').click();
    const shown = root.querySelector('.rd-details')?.dataset.ch;
    root.remove();
    return { got, shown };
  });
  check('a click on a queue station sends the choice with its channel and epoch; another station is only shown', JSON.stringify(picked.got) === JSON.stringify([['select', 3, 9]]) && picked.shown === '2', JSON.stringify(picked));
  // T50.11: the keys belong to the Contest area, and their lines in the list of shortcuts say so
  const sc = await page.evaluate(async () => { const m = await import('./strings.js'); return ['sc_sap_next', 'sc_sap_pin', 'sc_sap_skip', 'sc_sap_listen', 'sc_sap_back'].map((k) => m.text('en', k)); });
  check('T50.11: the five key lines name the Contest only', sc.length === 5 && sc.every((x) => x.endsWith('(Contest)')), JSON.stringify(sc));
  check('a pinned station that is gone is said, and a disabled button does nothing', sent.lost && sent.got.length === 3 && !sent.got.some((g) => g[0] === 'pin'), JSON.stringify(sent));

  // folding
  check('open by default', (await page.getAttribute('#radar-fold', 'aria-expanded')) === 'true' && (await page.textContent('#radar-fold')) === '▾');
  await page.click('#radar-fold');
  check('folded: the map is gone, the bar keeps the count', !(await page.isVisible('#radar-body')) && !(await page.isVisible('#radar-list .rd-map')) && (await page.getAttribute('#radar-fold', 'aria-expanded')) === 'false' && (await page.textContent('#radar-fold')) === '▸' && (await page.isVisible('#radar-summary')));
  check('the fold is kept in the store', (await page.evaluate(() => localStorage.getItem('cw.radar_collapsed'))) === '1');
  await page.reload();
  await page.click('#ws-contest-btn');
  check('after a reload the card is still folded', (await page.getAttribute('#radar-fold', 'aria-expanded')) === 'false');
  await page.click('#radar-fold');
  check('unfolded again', await page.isVisible('#radar-none'));
  check('P2: the settings stay open after a reload', await page.$eval('#sap-settings', (d) => d.open));
  await page.click('#sap-settings > summary');
  await page.waitForFunction(() => localStorage.getItem('cw.radar_settings_open') === '0', null, { timeout: 5000 }).catch(() => {});
  check('P2: and fold again, stored', !(await page.$eval('#sap-settings', (d) => d.open)) && (await page.evaluate(() => localStorage.getItem('cw.radar_settings_open'))) === '0');
  await page.click('#sap-settings > summary');

  // another language words it too
  // the closing of station 2 in its details card (a supposition)
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap: { ...sap, queue: { ...sap.queue, selected: 2 } } }) }), { r: rows, sap });
  await page.evaluate(() => { const s = document.getElementById('lang-select'); if (s) { s.value = 'pl'; s.dispatchEvent(new Event('change', { bubbles: true })); } });
  await page.waitForTimeout(200);
  check('the language changes the words of the rows', (await page.textContent('#radar-list')).includes('przypuszczenie') || (await page.textContent('#radar-list')).includes('prawdopodobny koniec'), (await page.textContent('#radar-list')).slice(0, 200));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
  await page.context().close();

  // a real session in the Contest: rows from the clip, with a phase that is a word of the text, not a guess about who answered whom
  const live = await t.open({ width: 1100, height: 700, lang: 'en' });
  await live.click('#ws-contest-btn');
  await live.evaluate(() => {
    window.__seenRadar = [];
    new MutationObserver(() => {
      for (const l of document.querySelectorAll('#radar-list li')) window.__seenRadar.push(l.textContent.replace(/\s+/g, ' '));
    }).observe(document.getElementById('radar-list'), { childList: true, subtree: true });
  });
  await live.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  await live.waitForTimeout(500);
  const seen = await live.evaluate(() => window.__seenRadar);
  check('a decoded contest clip gives a row with a speed and a phase', seen.some((x) => /\d+ WPM/.test(x) && /fact:/.test(x)), JSON.stringify(seen.slice(-2)));
  // T57.5: in "Jeden" the row names the leading station of the card (the CQ station), never a caller heard last; the tail has spaces
  check('T57.5: the row of the contest clip names DL1ABC, never a caller (OK1ABC, S52AB) as the leading station', seen.some((x) => /Hz\s*DL1ABC/.test(x)) && !seen.some((x) => /Hz\s*(OK1ABC|S52AB)/.test(x)), JSON.stringify(seen.slice(-3)));
  check('T57.5: a tail with several words has one space between them', !seen.some((x) => /„[^”]*[A-Z0-9]{2}(?:CQTEST|TESTDL1ABC|5NN14)[^”]*”/.test(x)), JSON.stringify(seen.filter((x) => /„/.test(x)).slice(-3)));
  check('no page errors in the real session', live.errors.length === 0, live.errors.join(' | '));
  await live.context().close();
  // T57.4, changed 2026-12-21: the exchange card is first in every window, the Radar card under it,
  // in the document as well (the Tab order follows what is seen)
  const lowRows = [
    { channel: 1, mode: 'cw', freq_hz: 612.3, call: { text: 'DL1ABC', uncertain: false, in_book: true }, last_read_s: 10, age_s: 2, freshness: 'live', closed_for_s: null, wpm: 28, baud: null, shift_hz: null, snr_db: 21.5, doubt: null, tail: 'CQ TEST DL1ABC', phase: { kind: 'cq', source: 'words', ongoing: false, t_end: 10, quote: 'CQ TEST DL1ABC' } },
    { channel: 2, mode: 'cw', freq_hz: 800, call: { text: 'OK1ABC', uncertain: false, in_book: false }, last_read_s: 9, age_s: 3, freshness: 'live', closed_for_s: null, wpm: 22, baud: null, shift_hz: null, snr_db: 15, doubt: null, tail: 'OK1ABC', phase: null },
    { channel: 3, mode: 'cw', freq_hz: 1100, call: { text: 'EA3XYZ', uncertain: false, in_book: false }, last_read_s: 9, age_s: 3, freshness: 'live', closed_for_s: null, wpm: 22, baud: null, shift_hz: null, snr_db: 15, doubt: null, tail: 'EA3XYZ', phase: null },
  ];
  const lowScores = lowRows.map((r, i) => ({ channel: r.channel, outside: null, group: i ? 'prepare' : 'window', points: 80 - i * 10, coverage: 1, parts: [], reasons: [], caveats: [] }));
  const lowSap = { version: 'sap-1', profile: { own_wpm: 18, strategy: 'easy' }, scores: lowScores, queue: { epoch: 1, pinned: null, lost: null, slots: [1, 2, 3], selected: 1, can_back: false } };
  await t.each([[1366, 768], [1280, 720], [1024, 600], [1100, 850], [1920, 1080]], async ([w, h], check) => {
    const p = await t.open({ width: w, height: h, lang: 'en' });
    await p.click('#ws-contest-btn');
    await p.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: lowRows, sap: lowSap });
    const m = await p.evaluate(() => {
      const top = (id) => document.getElementById(id).getBoundingClientRect();
      const side = document.getElementById('side').getBoundingClientRect();
      const buttons = document.querySelector('#sap-queue .sq-buttons').getBoundingClientRect();
      const domFirst = Boolean(document.getElementById('card-radar').compareDocumentPosition(document.getElementById('card-exchange')) & Node.DOCUMENT_POSITION_FOLLOWING);
      const strip = top('card-queue');
      const queueFirst = Boolean(document.getElementById('card-queue').compareDocumentPosition(document.getElementById('card-exchange')) & Node.DOCUMENT_POSITION_FOLLOWING);
      return { radarTop: top('card-radar').top, exchTop: top('card-exchange').top, sideTop: side.top, sideBottom: side.bottom, buttonsTop: buttons.top, buttonsBottom: buttons.bottom, buttonsH: buttons.height, stripTop: strip.top, stripH: strip.height, stripBottom: strip.bottom, domFirst, queueFirst };
    });
    check(`T57.4 ${w}x${h}: the exchange card is over the Radar card`, m.exchTop < m.radarTop, JSON.stringify(m));
    // decision 2026-12-22: over both of them, so that no card that changes its height moves the buttons; the strip is low, the buttons are not
    check(`${w}x${h}: the buttons of the queue are the first thing of the panel, over the exchange card, also for Tab`, Math.abs(m.stripTop - m.sideTop) <= 1 && m.stripBottom <= m.exchTop && m.queueFirst, JSON.stringify(m));
    // decision 2026-12-23 (the mock-up of FUNC2.9): the card with the stations; a low window has two of them and buttons of one line
    check(`${w}x${h}: the card of the next stations is at most ${h < 700 ? 180 : 256} px high, its buttons ${h < 700 ? 28 : 44} px`, m.stripH <= (h < 700 ? 180 : 256) && Math.round(m.buttonsH) === (h < 700 ? 28 : 44), JSON.stringify(m));
    check(`T57.4 ${w}x${h}: the Tab order follows the visual order (Radar after the exchange card in the document)`, m.domFirst === false, JSON.stringify(m));
    await p.close();
  });
  // T57.4 (pile-up): ten rows in a low window: the rows list takes at most 40% of the window height and scrolls on its own, the queue stays in view,
  // a high window keeps the list whole
  {
    const names = ['DL1ABC', 'OK1ABC', 'EA3XYZ', 'G4AAA', 'F5BBB', 'I2CCC', 'OH2DD', 'SM5EE', 'HA8FF', 'YU1GG'];
    const rows10 = names.map((c, i) => ({ channel: i + 1, mode: 'cw', freq_hz: 450 + i * 90, call: { text: c, uncertain: false, in_book: true }, last_read_s: 9, age_s: 2, freshness: 'live', closed_for_s: null, wpm: 24 + i, baud: null, shift_hz: null, snr_db: 20 - i, doubt: null, tail: 'CQ TEST', phase: { kind: 'cq', source: 'words', ongoing: false, t_end: 10, quote: 'CQ TEST' } }));
    const scores10 = rows10.map((r, i) => ({ channel: r.channel, outside: null, group: i < 3 ? 'window' : 'prepare', points: 90 - i * 5, coverage: 1, parts: [], reasons: [], caveats: [] }));
    const sap10 = { version: 'sap-1', profile: { own_wpm: 18, strategy: 'easy' }, scores: scores10, queue: { epoch: 1, pinned: null, lost: null, slots: [1, 2, 3], selected: 1, can_back: false } };
    // the lines are a list of their own (`.rd-rows-list`, review T66.12), which carries the limit (T66.15: the old look is gone)
    const look = 'new';
    await t.each([[1366, 768], [1280, 720], [1024, 600], [1100, 850]], async ([w, h], check) => {
      const p = await t.open({ width: w, height: h, lang: 'en' });
      await p.click('#ws-contest-btn');
      await p.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows10, sap: sap10 });
      const sel = '#radar-list .rd-rows-list';
      const m = await p.evaluate((sel) => {
        const list = document.querySelector(sel);
        const side = document.getElementById('side').getBoundingClientRect();
        const li = [...list.querySelectorAll('.rd-listitem')].map((e) => e.getBoundingClientRect());
        const inside = [...list.querySelectorAll('.rd-listline')].map((e) => Math.round(e.getBoundingClientRect().height));
        const doc = document.scrollingElement;
        return { spare: doc.scrollHeight - doc.clientHeight, lineH: [...new Set(inside)].join(), pitch: [...new Set(li.slice(1).map((r, i) => Math.round(r.top - li[i].top)))].join(), listH: Math.round(list.getBoundingClientRect().height), listScrollH: list.scrollHeight, listClientH: list.clientHeight, overflowY: getComputedStyle(list).overflowY, tabindex: list.getAttribute('tabindex'),
          lines: list.querySelectorAll('.rd-listitem').length,
          buttonsBottom: document.querySelector('#sap-queue .sq-buttons').getBoundingClientRect().bottom, sideBottom: side.bottom, exchTop: document.getElementById('card-exchange').getBoundingClientRect().top, sideTop: side.top };
      }, sel);
      const low = h <= 800;
      check(`T57.4 pile-up ${look} ${w}x${h}: ${low ? 'the rows list is at most 40% of the window high, scrolls on its own, is a tab stop' : 'the rows list is whole (no limit)'}`,
        m.lines === 10 && (low ? m.listH <= h * 0.4 + 1 && m.listScrollH > m.listClientH && m.overflowY === 'auto' && m.tabindex === '0' : m.overflowY !== 'auto' && m.tabindex === null && m.listH > h * 0.4 + 1), JSON.stringify(m));
      // as in the program (`show_list_line`): from T66.12 to 2026-12-22 they were 44 px high every 20 px, over each other
      check(`T57.4 pile-up ${look} ${w}x${h}: a line is 44 px high and the next one starts 2 px under it`, m.lineH === '44' && m.pitch === '46', JSON.stringify(m));
      // the hidden words of the lines were placed against the page, which then scrolled into an empty area
      check(`T57.4 pile-up ${look} ${w}x${h}: the page itself does not scroll`, m.spare === 0, `${m.spare} px`);
      // new lists come all the time during a reception: what was scrolled stays (the list in a low window, else the panel around the cards)
      const kept = await p.evaluate(({ scrolled, sel, lists }) => {
        const [box, list] = [document.querySelector(scrolled), document.querySelector(sel)];
        box.style.overflowAnchor = 'none'; // the scroll anchoring of the browser hides a panel that is cut short while it is drawn
        const after = (top, ns) => {
          box.scrollTop = top;
          const at = [box.scrollTop];
          for (const n of ns) {
            window.__cwTest.workerMessage({ type: 'radar', json: lists[n] });
            at.push(box.scrollTop);
          }
          return at;
        };
        // lists of other lengths a little way down (the shortest one has 61 px to scroll at 768 px), then the end of the box with a list as long
        const got = { end: after(1e6, [10, 10]), at: after(40, [9, 10, 8]) };
        return { ...got, same: document.querySelector(sel) === list, lines: list.querySelectorAll('.rd-listitem').length };
      }, { scrolled: low ? sel : '#side', sel, lists: Object.fromEntries([8, 9, 10].map((n) => [n, JSON.stringify({ epoch: 1, running: true, rows: rows10.slice(0, n), sap: sap10 })])) });
      check(`T57.4 pile-up ${look} ${w}x${h}: a new list leaves the ${low ? 'list' : 'panel'} where it was scrolled to`,
        [kept.at, kept.end].every((at) => at[0] > 0 && at.every((x) => x === at[0])) && kept.end[0] > kept.at[0] && kept.same && kept.lines === 8, JSON.stringify(kept));
      // the lines go by the numbers of the queue whatever the points say, then the others by points; the chosen line has a frame of its group's colour
      const byNumber = await p.evaluate(({ rows, sap }) => {
        const scores = sap.scores.map((s) => ({ ...s, points: s.channel }));
        window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows, sap: { ...sap, scores, queue: { ...sap.queue, pinned: 5, slots: [3, 1, 2] } } }) });
        const lines = [...document.querySelectorAll('#radar-list .rd-listline')];
        return { order: lines.map((e) => e.parentElement.dataset.ch).join(), framed: lines.filter((e) => getComputedStyle(e).boxShadow.includes('inset')).map((e) => e.parentElement.dataset.ch).join() };
      }, { rows: rows10, sap: sap10 });
      check(`the lines ${w}x${h} go P, 1, 2, 3, then by points; the chosen one is framed`, byNumber.order === '5,3,1,2,10,9,8,7,6,4' && byNumber.framed === '1', JSON.stringify(byNumber));
      // the wheel over the list: the panel first while it cuts the list at the edge the wheel goes to, then the lines
      if (low) {
        await p.evaluate(({ json, sel }) => { window.__cwTest.workerMessage({ type: 'radar', json }); document.querySelector(sel).scrollTop = 0; document.getElementById('side').scrollTop = 0; }, { sel, json: JSON.stringify({ epoch: 1, running: true, rows: rows10, sap: sap10 }) });
        const place = () => p.evaluate((sel) => {
          const [list, side] = [document.querySelector(sel), document.getElementById('side')];
          const [a, b] = [list, side].map((e) => e.getBoundingClientRect());
          return { side: Math.round(side.scrollTop), list: Math.round(list.scrollTop), cut: Math.round(a.bottom - b.bottom), above: Math.round(b.top - a.top), x: a.left + 40, y: Math.min(a.top, b.bottom) + 8, top: a.top, end: b.bottom };
        }, sel);
        // the list may lie wholly under the edge of the panel: the panel is moved until 30 px of it are seen
        const first = await place();
        if (first.end - first.top < 30) await p.evaluate((d) => { document.getElementById('side').scrollTop += d; }, 30 - (first.end - first.top));
        const from = await place();
        await p.mouse.move(from.x, from.y);
        const turn = async (d) => { await p.mouse.wheel(0, d); await p.waitForTimeout(250); return place(); };
        const at = [from];
        for (let i = 0; i < 12 && at.at(-1).cut > 0; i++) at.push(await turn(60));
        const whole = at.at(-1);
        const lines = await turn(60);
        const back = await turn(-60);
        check(`the wheel over the list ${w}x${h}: the panel first, until the list is whole, then the lines, both ways`,
          from.cut > 0 && at.every((x) => x.list === 0) && whole.cut <= 0 && whole.side > from.side && lines.list > 0 && lines.side === whole.side && back.list < lines.list && back.side === whole.side, JSON.stringify([from, whole, lines, back]));
      }
      await p.evaluate(({ scrolled, json }) => { window.__cwTest.workerMessage({ type: 'radar', json }); document.querySelector(scrolled).scrollTop = 0; }, { scrolled: low ? sel : '#side', json: JSON.stringify({ epoch: 1, running: true, rows: rows10, sap: sap10 }) });
      if (low) {
        check(`T57.4 pile-up ${look} ${w}x${h}: the exchange card stands under the card of the next stations and in view`, m.exchTop >= m.buttonsBottom && m.exchTop < m.sideTop + 280 && m.exchTop + 120 < m.sideBottom, JSON.stringify(m));
        // arrow keys scroll the list when it has the focus
        await p.focus(sel);
        await p.keyboard.press('ArrowDown');
        await p.waitForTimeout(150);
        check(`T57.4 pile-up ${look} ${w}x${h}: ArrowDown in the focused list scrolls it`, (await p.evaluate((sel) => document.querySelector(sel).scrollTop, sel)) > 0);
      }
      await p.close();
    });
    // the hands of the operator on a card that is drawn anew all the time (code and UX review of 2026-12-22)
    {
      const p = await t.open({ width: 1366, height: 1300, lang: 'en' });
      await p.click('#ws-contest-btn');
      const list = (o = {}) => JSON.stringify({ epoch: 1, running: true, rows: rows10.filter((r) => r.channel !== o.without).map((r) => ({ ...r, age_s: o.age ?? 2 })), sap: { ...sap10, queue: { ...sap10.queue, selected: o.selected ?? 1, can_back: true } } });
      const send = (json) => p.evaluate((json) => window.__cwTest.workerMessage({ type: 'radar', json }), json);
      const centre = (sel) => p.evaluate((sel) => { const r = document.querySelector(sel).getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }, sel);
      const lineOf = (ch) => `#radar-list .rd-listitem[data-ch="${ch}"] .rd-listline`;
      await send(list());
      await p.evaluate((lists) => {
        window.__got = [];
        window.__cw.worker = { postMessage: (m) => { if (m.type === 'sapaction') window.__got.push(m); } };
        let k = 0;
        window.__lists = setInterval(() => window.__cwTest.workerMessage({ type: 'radar', json: lists[++k % 2] }), 90);
      }, [list({ age: 2 }), list({ age: 3 })]);
      const got = () => p.evaluate(() => window.__got.splice(0).map((m) => `${m.action.kind} ${m.action.channel}`).join());
      // up to 11 lists a second were measured: a press longer than the time between two of them ended on another button, and its click was lost
      for (const [what, sel, want] of [['a line', lineOf(2), 'select 2'], ['a pin', '#radar-list .rd-pin[data-ch="3"]', 'select 3'], ['a button of the queue', '#sap-queue button[data-act="next"]', 'next null']]) {
        for (let i = 0; i < 3; i++) {
          await p.mouse.move(...(await centre(sel)));
          await p.mouse.down();
          await p.waitForTimeout(120);
          await p.mouse.up();
          await p.waitForTimeout(100);
        }
        const acts = await got();
        check(`a press of 120 ms on ${what} arrives while a new list comes every 90 ms`, acts === [want, want, want].join(), acts);
      }
      await p.focus(lineOf(2));
      await p.keyboard.down(' ');
      await p.waitForTimeout(120);
      await p.keyboard.up(' ');
      await p.waitForTimeout(100);
      const space = await got();
      check('the space bar held for 120 ms on a line arrives too', space === 'select 2', space);
      // under a held button nothing changes; the newest list comes right after the release
      await p.evaluate(() => clearInterval(window.__lists));
      await send(list());
      const calls = () => p.$$eval('#radar-list .rd-listline .rd-call', (e) => e.map((x) => x.textContent).join());
      await p.mouse.move(...(await centre(lineOf(2))));
      await p.mouse.down();
      for (const without of [2, 9, 10]) await send(list({ without }));
      const held = await calls();
      await p.mouse.up();
      await p.waitForTimeout(150);
      const after = await calls();
      check('under a held button the card stands still, the newest list comes after the release', held === names.join() && after === names.slice(0, 9).join(), JSON.stringify({ held, after }));
      const gate = await p.evaluate(async () => {
        const { PressGate, PRESS_HOLD_MS } = await import('./radar.js');
        const root = document.body.appendChild(document.createElement('div'));
        const b = root.appendChild(document.createElement('button'));
        let now = 0;
        const got = [];
        const g = new PressGate(root, () => now);
        const press = (button) => b.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, isPrimary: true, button }));
        press(2); // the right button opens a menu, its release may never come
        g.run(() => got.push('right'));
        press(0);
        g.run(() => got.push('waits'));
        now = PRESS_HOLD_MS - 1;
        g.run(() => got.push('waits too'));
        now = PRESS_HOLD_MS; // no release came: the window lost it
        g.run(() => got.push('limit'));
        window.dispatchEvent(new PointerEvent('pointerup'));
        await new Promise((r) => setTimeout(r, 100));
        root.remove();
        return got.join();
      });
      check('a release that never comes does not stop the Radar, and the right button holds nothing', gate === 'right,limit', gate);

      // the keys of the queue in a window without the details card, the list scrolled to its end
      await p.setViewportSize({ width: 1280, height: 720 });
      await p.waitForTimeout(100);
      const seen = (ch) => p.evaluate((ch) => {
        const [box, side, line] = ['#radar-list .rd-rows-list', '#side', `#radar-list .rd-listitem[data-ch="${ch}"]`].map((s) => document.querySelector(s).getBoundingClientRect());
        return line.top >= Math.max(box.top, side.top) - 1 && line.bottom <= Math.min(box.bottom, side.bottom) + 1;
      }, ch);
      const top = (to) => p.evaluate((to) => { const l = document.querySelector('#radar-list .rd-rows-list'); if (to !== undefined) l.scrollTop = to; return l.scrollTop; }, to);
      const sideTop = () => p.$eval('#side', (e) => e.scrollTop);
      const answer = (outcome) => p.evaluate((outcome) => { const id = window.__got.splice(0).pop()?.id; window.__cwTest.workerMessage({ type: 'sapresult', id, result: { outcome } }); }, outcome);
      await send(list());
      // the list lies under the edge of the panel in this window (FUNC2.9: the card of the next stations): the operator has scrolled the panel to it
      const at = await p.evaluate(() => { const side = document.getElementById('side'); side.scrollTop = 1e6; return side.scrollTop; });
      const end = await top(1e6);
      await send(list({ selected: 2 }));
      check('a new list with another choice leaves the scrolled list alone', end > 0 && (await top()) === end && !(await seen(2)), `${end} px`);
      await p.keyboard.press('n');
      await answer('applied');
      await send(list({ selected: 3 }));
      const side3 = await sideTop();
      check('after "Next" the line of the chosen station is in view, and the panel has not moved', (await seen(3)) && (await top()) < end && side3 === at, JSON.stringify({ end, top: await top(), side3 }));
      await top(1e6);
      await send(list({ selected: 3 }));
      check('... once: the list can be scrolled away again', (await top()) === end);
      await p.keyboard.press('b');
      await answer('cancelled');
      await send(list({ selected: 3, age: 3 }));
      check('an action that is not done moves nothing', (await top()) === end);
      // a pin carries no callsign and this window has no details card: a click on it brings the line of its station into view, of the queue (2) or not (9);
      // a click on a line that the edge of the list cuts moves nothing, or a second click would meet another station
      for (const [ch, from] of [[2, 1e6], [9, 0]]) {
        await top(from);
        const before = await seen(ch);
        await p.click(`#radar-list .rd-pin[data-ch="${ch}"]`);
        check(`a click on the pin of station ${ch} brings its line into view`, !before && (await seen(ch)) && (await sideTop()) === at, JSON.stringify({ before, top: await top() }));
      }
      await top(20);
      await got();
      await p.mouse.click(...(await p.$eval('#radar-list .rd-rows-list', (e) => { const r = e.getBoundingClientRect(); return [r.left + r.width / 2, r.top + 8]; })));
      const cut = await got();
      check('a click on a line that the edge cuts moves nothing', cut === 'select 1' && (await top()) === 20, `${cut} ${await top()}`);
      // an action is one of the queue: the card goes to its choice from a station outside it that was clicked before (10), also when the choice is the same
      const pressed = () => p.$$eval('#radar-list .rd-listline[aria-pressed="true"]', (e) => e.map((x) => x.dataset.fk).join());
      const clickOutside = async () => {
        await p.click(lineOf(10));
        await p.waitForFunction(() => window.__cw.radarGate.since === null); // the card has seen the release: a list is drawn at once again
      };
      await send(list({ selected: 2 }));
      await top(1e6);
      await clickOutside();
      const outside = await pressed();
      await p.keyboard.press('f');
      await answer('applied');
      await send(list({ selected: 2, age: 3 }));
      check('"Pin" after a click on a station outside the queue shows the pinned one', outside === 'line:10' && (await pressed()) === 'line:2' && (await seen(2)), `${outside} -> ${await pressed()}`);
      // ... and a drawing of the old list between the answer and the new list does not use it up
      await top(1e6);
      await p.keyboard.press('n');
      await answer('applied');
      await clickOutside();
      await send(list({ selected: 3 }));
      check('the line of the new choice comes into view with the new list, not with a drawing of the old one', (await pressed()) === 'line:3' && (await seen(3)), await pressed());
      // the station of the focused line leaves: the line in its place takes the focus, not the first one, which is out of view
      await p.focus(lineOf(8));
      await send(list({ without: 8 }));
      const focus = await p.evaluate(() => document.activeElement.dataset.fk);
      check('the station of the focused line leaves: the focus stays in its place', focus === 'line:9' && (await seen(9)), focus);
      await p.focus('#radar-list .rd-pin[data-ch="9"]');
      await send(list({ without: 9, selected: 3 }));
      const pin = await p.evaluate(() => `${document.activeElement.dataset.fk} ${document.activeElement.tabIndex}`);
      check('the station of the focused pin leaves: the tab stop of the map takes the focus', pin === 'pin:3 0', pin);
      await p.context().close();
    }
    // the last station leaves and the exchange card unfolds: the panel keeps its place as far as the cards reach
    {
      const p = await t.open({ width: 1366, height: 900, lang: 'en' });
      await p.click('#ws-contest-btn');
      await p.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
      const m = await p.evaluate((lists) => {
        const side = document.getElementById('side');
        side.style.overflowAnchor = 'none'; // as in a browser without scroll anchoring, which would hide the fault
        const send = (json) => window.__cwTest.workerMessage({ type: 'radar', json });
        send(lists[0]);
        side.scrollTop = 1e6;
        const before = side.scrollTop;
        send(lists[1]);
        return { before, none: side.scrollTop, room: side.scrollHeight - side.clientHeight };
      }, [rows10, []].map((rows) => JSON.stringify({ epoch: 1, running: true, rows, sap: rows.length ? sap10 : { ...sap10, scores: [], queue: { ...sap10.queue, slots: [], selected: null } } })));
      check('the last station leaves: the panel keeps its place as far as the cards reach', m.room > 0 && m.before > m.room && Math.abs(m.none - m.room) <= 1, JSON.stringify(m));
      await p.context().close();
    }
  }
  // a finger on the list of a tablet (1024 x 768) while a new list comes every 100 ms: the list goes with the finger to the end of its move
  {
    const p = await t.open({ width: 1024, height: 768, lang: 'en', touch: true });
    await p.click('#ws-contest-btn');
    const many = Array.from({ length: 14 }, (_, i) => ({ ...lowRows[1], channel: i + 1, freq_hz: 400 + i * 60, call: { text: `DL${i}ABC`, uncertain: false, in_book: true } }));
    const at = await p.evaluate((lists) => {
      const send = (json) => window.__cwTest.workerMessage({ type: 'radar', json });
      send(lists[0]);
      document.getElementById('side').scrollTop = 1e6; // the list is under the card of the next stations and the exchange card
      let k = 0;
      window.__lists = setInterval(() => send(lists[++k % 2]), 100);
      const r = document.querySelector('#radar-list .rd-rows-list').getBoundingClientRect();
      return { x: r.left + 60, y: Math.min(r.bottom, innerHeight - 40) - 20 };
    }, [14, 13].map((n) => JSON.stringify({ epoch: 1, running: true, rows: many.slice(0, n), sap: { ...lowSap, scores: [] } })));
    const cdp = await p.context().newCDPSession(p);
    const touch = (type, dy) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: dy === null ? [] : [{ x: at.x, y: at.y - dy }] });
    await touch('touchStart', 0);
    for (let dy = 5; dy <= 150; dy += 5) {
      await touch('touchMove', dy);
      await p.waitForTimeout(20);
    }
    const top = await p.evaluate(() => { clearInterval(window.__lists); return document.querySelector('#radar-list .rd-rows-list').scrollTop; });
    await touch('touchEnd', null);
    check('T57.4 pile-up: a finger scrolls the list while new lists come', top > 100 && top <= 150, `${top} px for a move of 150 px`);
    await p.context().close();
  }
  // T57.4 review, changed 2026-12-21: the Radar card stays under the exchange card when the window grows and shrinks
  {
    const p = await t.open({ width: 1280, height: 720, lang: 'en' });
    await p.click('#ws-contest-btn');
    const before = () => p.evaluate(() => Boolean(document.getElementById('card-radar').compareDocumentPosition(document.getElementById('card-exchange')) & Node.DOCUMENT_POSITION_FOLLOWING));
    const low1 = await before();
    await p.setViewportSize({ width: 1280, height: 1000 });
    await p.waitForTimeout(100);
    const high = await before();
    check('T57.4: the Radar card is under the exchange card at 720 and at 1000', !low1 && !high, JSON.stringify({ low1, high }));
    await p.close();
  }
  // T66.9: the new look in a low window has a compact exchange card (one line per area, no steps, no previous
  // exchanges), up to 720 points no details card of the Radar; the buttons of its queue stand over the exchange card in every window and are in view at all three sizes
  await t.each([[1366, 768], [1280, 720], [1024, 600], [1100, 850]], async ([w, h], check) => {
    const p = await t.open({ width: w, height: h, lang: 'en', search: '?nosw=1' });
    await p.click('#ws-contest-btn');
    await p.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
    await p.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: lowRows, sap: lowSap });
    await p.waitForTimeout(200);
    const m = await p.evaluate(() => {
      const box = (el) => (el ? el.getBoundingClientRect() : null);
      const shown = (sel) => { const e = document.querySelector(sel); return Boolean(e) && getComputedStyle(e).display !== 'none' && box(e).height > 0; };
      const side = box(document.getElementById('side'));
      const exch = box(document.getElementById('card-exchange'));
      const map = box(document.querySelector('#radar-list .rd-maprow'));
      const buttons = box(document.querySelector('#sap-queue .sq-buttons'));
      const areas = [...document.querySelectorAll('#card-exchange .xarea')].map((a) => ({ role: a.dataset.role, h: Math.round(box(a).height) }));
      return { exchTop: Math.round(exch.top), exchH: Math.round(exch.height), buttonsTop: Math.round(buttons.top), buttonsBottom: Math.round(buttons.bottom), sideBottom: Math.round(side.bottom), mapTop: Math.round(map.top),
        steps: shown('#card-exchange .xsteps'), previous: shown('#exchange-previous'), details: shown('#radar-list .rd-details'), areas };
    });
    const low = h <= 800;
    if (low) {
      check(`T66.9 ${w}x${h}: the buttons of the queue are in view`, m.buttonsBottom <= m.sideBottom, JSON.stringify(m));
      check(`T66.9 ${w}x${h}: the exchange card is compact (no steps, no previous exchanges, one line per area named by its role)`,
        m.exchH <= 230 && !m.steps && !m.previous && m.areas.length === 2 && m.areas.every((a) => a.role && a.h <= 40), JSON.stringify(m));
      check(`T66.9 ${w}x${h}: ${h <= 720 ? 'no details card' : 'the details card stays'}, the queue over the exchange card`, m.details === h > 720 && m.buttonsBottom <= m.exchTop, JSON.stringify(m));
    } else {
      check(`T66.9 ${w}x${h}: a high window keeps the full card (steps) and the details, the queue over the exchange card`, m.steps && m.details && m.exchH > 230 && m.buttonsBottom <= m.exchTop, JSON.stringify(m));
    }
    await p.close();
  });
  // T67.33a: until the first station of a session the card of the next stations is one line; the first one opens it, and it stays open without stations
  await t.each([[1366, 768], [1000, 700], [390, 844]], async ([w, h], check) => {
    const p = await t.open({ width: w, height: h, lang: 'en', touch: w < 600 });
    // on a phone the cards are behind the button of the panel (between 761 and 899 px there is no panel)
    await p.evaluate(() => { document.getElementById('ws-contest-btn').click(); if (!document.getElementById('card-exchange').getClientRects().length) document.getElementById('side-toggle').click(); });
    const send = (rows, queue) => p.evaluate(({ rows, sap }) => {
      window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows, sap }) });
      const box = (id) => document.getElementById(id).getBoundingClientRect();
      return { h: box('card-queue').height, under: box('card-exchange').top - box('card-queue').bottom, buttons: document.querySelectorAll('#sap-queue .sq-buttons button').length, tip: document.querySelector('#sap-queue .nx-title')?.title };
    }, { rows, sap: { ...lowSap, scores: rows.length ? lowScores : [], queue: { ...lowSap.queue, ...queue } } });
    const none = { slots: [], selected: null };
    const [before, full, after] = [await send([], none), await send(lowRows, {}), await send([], none)];
    check(`T67.33a ${w}x${h}: one line before the first station, with the tooltip that says when one comes`, before.h <= 40 && before.buttons === 0 && before.tip === 'No target now. One comes when I read a station.', JSON.stringify(before));
    check(`T67.33a ${w}x${h}: the first station opens the card and it keeps its height when the stations are gone`, full.buttons === 5 && full.h > 100 && after.h === full.h && after.under === full.under, JSON.stringify([full, after]));
    // the first station while a button of the exchange card is held down: the card stands still under the pointer until the release
    await p.evaluate(() => { document.getElementById('ws-dx-btn').click(); document.getElementById('ws-contest-btn').click(); });
    await p.evaluate(() => document.getElementById('exchange-fold').scrollIntoView({ block: 'center' }));
    const folded = () => p.evaluate(() => document.getElementById('card-exchange').classList.contains('folded'));
    const [low, was] = [await send([], none), await folded()];
    const fold = await p.locator('#exchange-fold').boundingBox();
    await p.mouse.move(fold.x + fold.width / 2, fold.y + fold.height / 2);
    await p.mouse.down();
    const held = await send(lowRows, {});
    await p.mouse.up();
    await p.waitForTimeout(150);
    const open = await p.evaluate(() => document.getElementById('card-queue').getBoundingClientRect().height);
    check(`T67.33a ${w}x${h}: under a held button of the exchange card nothing moves, and the click counts`, low.h === held.h && open > 100 && (await folded()) === !was, JSON.stringify({ low: low.h, held: held.h, open, was, is: await folded() }));
    const left = await p.evaluate(() => { document.getElementById('ws-dx-btn').click(); document.getElementById('ws-contest-btn').click(); return document.getElementById('card-queue').getBoundingClientRect().height; });
    check(`T67.33a ${w}x${h}: one line again after the area was left`, left === before.h, String(left));
    await p.close();
  });
  // the pin button is as wide as the wider of its two words: in German a pin moved the last button to the first row and both cards by 48 px
  {
    const p = await t.open({ width: 1366, height: 768, lang: 'de' });
    await p.click('#ws-contest-btn');
    const places = (queue) => p.evaluate(({ r, sap }) => {
      window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) });
      return [document.getElementById('card-queue').getBoundingClientRect().height, ...[...document.querySelectorAll('#sap-queue button')].map((b) => b.getBoundingClientRect().left)].join();
    }, { r: lowRows, sap: { ...lowSap, queue: { ...lowSap.queue, ...queue } } });
    const [free, pinned] = [await places({}), await places({ pinned: 1, slots: [2, 3] })];
    check('de: a pin moves no button of the queue, which stand in one row', free === pinned && parseFloat(free) <= 256, `${free} | ${pinned}`);
    await p.close();
  }
  // T57.4: 800 px wide (no side panel): the queue keys do nothing, `H` does not retune
  const narrow = await t.open({ width: 800, height: 600, lang: 'en' });
  await narrow.click('#ws-contest-btn');
  await narrow.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: lowRows, sap: lowSap });
  const toneBefore = await narrow.inputValue('#freq-input').catch(() => null);
  await narrow.keyboard.press('h');
  check('T57.4: 800 px: H changes no tone where the queue is not on the screen', (await narrow.inputValue('#freq-input').catch(() => null)) === toneBefore);
  await narrow.close();

  // M66 T66.3: the new look: the map with a pin per station, the details card of one, the list of one line each (nine stations, one of them RTTY)
  {
    const mk = (channel, freq, over = {}) => ({ channel, mode: 'cw', freq_hz: freq, call: { text: `DL${channel}ABC`, uncertain: false, in_book: false }, last_read_s: 10, age_s: 2, freshness: 'live', closed_for_s: null, wpm: 24, baud: null, shift_hz: null, snr_db: 14, doubt: null, tail: 'CQ TEST', phase: { kind: 'cq', source: 'words', t_end: 10, ongoing: false, quote: 'CQ TEST' }, cq_count: 1, ...over });
    const f9 = [702, 710, 718, 731, 745, 760, 802, 815];
    const rows9 = [...f9.map((f, i) => mk(i + 1, f)), mk(9, 2210, { mode: 'rtty', call: null, wpm: null, baud: 45.45, shift_hz: 170, snr_db: null, phase: null })];
    const scores9 = rows9.map((r, i) => ({ channel: r.channel, outside: null, group: i < 2 ? 'window' : 'prepare', points: 90 - i * 5, window_left_s: i < 2 ? 6 - i : null, coverage: 1, parts: [], reasons: [{ kind: 'cq_ended', value: null, fact: true }], caveats: [] }));
    const sap9 = { version: 'sap-1', profile: { own_wpm: 18, strategy: 'easy' }, scores: scores9, queue: { epoch: 1, pinned: null, lost: null, slots: [1, 2, 3], selected: 1, can_back: false } };
    const nl = await t.open({ width: 1366, height: 768, lang: 'en' });
    await nl.click('#ws-contest-btn');
    await nl.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows9, sap: sap9 });
    const pins = await nl.$$eval('#radar-list .rd-pin', (b) => b.map((x) => ({ ch: x.dataset.ch, text: x.textContent, label: x.getAttribute('aria-label'), pressed: x.getAttribute('aria-pressed'), r: x.getBoundingClientRect().toJSON() })));
    // (the RTTY row has its middle at 2210 Hz and is named by its mark, T67.38a)
    check('M66: a pin per station, CW and RTTY on equal terms, as buttons with a name of the call and the pitch', pins.length === 9 && pins.every((p) => p.label && /\d+\s?Hz/.test(p.label)) && pins.some((p) => p.ch === '9' && p.label.includes('2125')), JSON.stringify(pins.map((p) => p.label)));
    check('M66: a pin of the queue carries its place, another one the shape of its group (the mock-up: the mark alone, the pitch is the name)', pins[0].text === '1' && pins[3].text === '◐' && pins[0].pressed === 'true' && pins[1].pressed === 'false', JSON.stringify(pins.map((p) => p.text)));
    let overlap = false;
    for (let i = 0; i < pins.length; i++) for (let j = i + 1; j < pins.length; j++) {
      const a = pins[i].r, b = pins[j].r;
      if (a.left < b.right - 0.5 && b.left < a.right - 0.5 && a.top < b.bottom - 0.5 && b.top < a.bottom - 0.5) overlap = true;
    }
    check('M66: no two pins overlap', !overlap);
    // no stem is drawn over a pin (all the stems come first in the strip); changed by T66.11 (2026-12-21): the map is one tab stop, one pin takes Tab
    // and the arrows go from pin to pin (the UX review asked for no tab stop per pin, so not every pin is one; test-m66-a11y.mjs checks the keys)
    const order = await nl.$$eval('#radar-list .rd-map > *', (els) => els.map((e) => e.className.split(' ')[0]));
    const lastStem = order.lastIndexOf('rd-stem');
    const firstPin = order.indexOf('rd-pin');
    check('M66: the stems lie under all the pins, the map is one tab stop (one pin)', lastStem >= 0 && firstPin > lastStem && (await nl.$$eval('#radar-list .rd-pin', (b) => b.filter((x) => x.tabIndex === 0).length === 1)), JSON.stringify(order));
    const geo = await nl.evaluate(() => { const m = document.querySelector('#radar-list .rd-map').getBoundingClientRect(); return { l: m.left, r: m.right, ok: [...document.querySelectorAll('#radar-list .rd-pin')].every((p) => { const b = p.getBoundingClientRect(); return b.left >= m.left - 1 && b.right <= m.right + 1; }) }; });
    check('M66: every pin is inside the strip', geo.ok);
    const details = await nl.$eval('#radar-list .rd-details', (e) => ({ text: e.textContent.replace(/\s+/g, ' '), ch: e.dataset.ch, group: e.dataset.group, bar: !!e.querySelector('.rd-bar span'), fact: !!e.querySelector('.ck-fact') }));
    // T66.12b: no points in the details card
    check('M66: the details card shows the chosen station: group with shape, the time left as a bar, the phase in a frame, no points', details.ch === '1' && details.group === 'window' && details.text.includes('● window to call') && !details.text.includes('pts') && !/\b90\b/.test(details.text) && details.bar && details.fact, JSON.stringify(details));
    const lines = await nl.$$eval('#radar-list .rd-listline', (b) => b.map((x) => ({ text: x.textContent.replace(/\s+/g, ' '), pressed: x.getAttribute('aria-pressed'), h: x.getBoundingClientRect().height, group: x.dataset.group })));
    check('M66: one line per station, each a button at least 44 px high, the chosen one pressed', lines.length === 9 && lines.every((l) => l.h >= 43.5) && lines[0].pressed === 'true' && lines.filter((l) => l.pressed === 'true').length === 1 && lines[0].text.includes('● window to call'), JSON.stringify(lines.slice(0, 2)));
    // a pin outside the queue only shows its details; a pin of the queue is the queue's choice
    await nl.click('#radar-list .rd-pin[data-ch="9"]');
    const afterFocus = await nl.$eval('#radar-list .rd-details', (e) => e.dataset.ch);
    check('M66: a pin outside the queue shows its details and changes no choice of the queue', afterFocus === '9' && (await nl.$eval('#radar-list .rd-pin[data-ch="9"]', (b) => b.getAttribute('aria-pressed'))) === 'true');
    await nl.focus('#radar-list .rd-listline[data-group="prepare"]');
    await nl.keyboard.press('Enter');
    check('M66: the keyboard picks a station from the list (Enter) and the details card follows', (await nl.$eval('#radar-list .rd-details', (e) => e.dataset.ch)) === (await nl.$eval('#radar-list .rd-listline[aria-pressed="true"]', (b) => b.parentElement.dataset.ch)));
    // the window of the waterfall is a frame on the map
    check('M66: the map frames the window of the waterfall inside its strip', await nl.$$eval('#radar-list .rd-map .rd-window', (w) => w.length === 1 && w[0].getBoundingClientRect().width > 0));
    // M66 T66.4: the labels on the waterfall: by level, the colour of the group, floors, a click on the label of a station of the queue
    await nl.evaluate(() => { window.__cw.state = 'running'; });
    await nl.evaluate((j) => window.__cwTest.channelsJson(j), JSON.stringify(rows9.map((r) => ({ channel: r.channel, freq_hz: r.freq_hz, wpm: 24, closed: false }))));
    await nl.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows9, sap: sap9 });
    const markersOf = () => nl.evaluate(() => window.__cw.wf.markers.map((m) => ({ ch: m.channel, label: m.label, group: m.group, tag: m.tag })));
    const m1 = await markersOf();
    // T66.12b: the callsign by default in Contest too (no points on the screen)
    check('M66: in Contest the labels are the callsign by default (migration), the group is on the marker', m1.length === 9 && m1[0].label === 'DL1ABC' && m1[0].group === 'window' && m1[3].group === 'prepare', JSON.stringify(m1.slice(0, 2)));
    await nl.evaluate(([id, v]) => { const e = document.querySelector(id); e.value = v; e.dispatchEvent(new Event('change', { bubbles: true })); }, ['#wf-labels', 'full']);
    check('M66: "full" adds the seconds left of the window', (await markersOf())[0].label === 'DL1ABC 6s', JSON.stringify((await markersOf())[0]));
    await nl.evaluate(([id, v]) => { const e = document.querySelector(id); e.value = v; e.dispatchEvent(new Event('change', { bubbles: true })); }, ['#wf-labels', 'call']);
    check('M66: "call" is the callsign alone', (await markersOf())[0].label === 'DL1ABC');
    await nl.evaluate(([id, v]) => { const e = document.querySelector(id); e.value = v; e.dispatchEvent(new Event('change', { bubbles: true })); }, ['#wf-labels', 'off']);
    check('M66: "off" has no labels, the lines stay', (await markersOf()).every((m) => m.label === null) && (await markersOf()).length === 9);
    await nl.evaluate(([id, v]) => { const e = document.querySelector(id); e.value = v; e.dispatchEvent(new Event('change', { bubbles: true })); }, ['#wf-labels', 'full']);
    await nl.waitForTimeout(300);
    const hits = await nl.evaluate(() => window.__cw.wf.labelHits.map((h) => ({ ch: h.channel, y: h.y0 })));
    check('M66: the labels of a cluster stand on more than one floor, none is drawn on top of another', hits.length >= 2 && new Set(hits.map((h) => h.y)).size >= 2, JSON.stringify(hits));
    check('M66: the setting is stored as a level and the panel copy follows it', (await nl.evaluate(() => localStorage.getItem('cw.wflabel_level'))) === 'full' && (await nl.inputValue('#wfp-wf-labels')) === 'full');
    // the label of the station the card shows is filled with the colour of its group, as its pin, in both views, also in a cluster with no room for all
    //; a click on a pin outside the queue moves it, the next choice of the queue brings it back
    const look = (orient) => nl.evaluate((o) => {
      const wf = window.__cw.wf;
      const was = wf.horizontal;
      wf.horizontal = o === 'horizontal';
      wf.dirty = true;
      const proto = CanvasRenderingContext2D.prototype;
      const { fillText, fillRect } = proto;
      const got = [];
      let ground = '';
      proto.fillRect = function (...a) { ground = this.fillStyle; return fillRect.apply(this, a); };
      proto.fillText = function (s, ...a) { got.push([s, ground, this.fillStyle]); return fillText.call(this, s, ...a); };
      try { wf.draw(); } finally { Object.assign(proto, { fillText, fillRect }); wf.horizontal = was; wf.dirty = true; }
      const css = (n) => { const e = document.createElement('canvas').getContext('2d'); e.fillStyle = getComputedStyle(document.documentElement).getPropertyValue(n).trim(); return e.fillStyle; };
      const name = { [css('--group-window')]: 'window', [css('--group-prepare')]: 'prepare', [css('--group-outside')]: 'outside' };
      return got.filter((x) => name[x[1]] && x[2] === css('--bg-window')).map((x) => `${x[0]} ${name[x[1]]}`).join();
    }, orient);
    // a click on a pin, until the card has seen the release: before that it keeps a new list back (`PressGate`), and a check would read the old one
    const clickPin = async (pin) => {
      await nl.click(`#radar-list ${pin}`);
      await nl.waitForFunction(() => window.__cw.radarGate.since === null);
    };
    for (const orient of ['vertical', 'horizontal']) {
      const seen = [await look(orient)];
      for (const ch of [6, 8]) {
        await clickPin(`.rd-pin[data-ch="${ch}"]`);
        seen.push(await look(orient));
      }
      await nl.waitForFunction(() => window.__cw.radarGate.since === null); // the card has seen the release: a list is drawn at once again
      await nl.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap: { ...sap, queue: { ...sap.queue, selected: 2 } } }) }), { r: rows9, sap: sap9 });
      seen.push(await look(orient));
      await nl.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows9, sap: sap9 });
      // (the horizontal view writes the pitch where the exchange card names no callsign)
      const want = orient === 'horizontal' ? [/^\[1\] 702 Hz window$/, /^760 Hz prepare$/, /^815 Hz prepare$/, /^\[2\] 710 Hz window$/] : [/^\[1\] DL1ABC\S* ?\S* window$/, /^DL6ABC prepare$/, /^DL8ABC prepare$/, /^\[2\] DL2ABC\S* ?\S* window$/];
      check(`the label of the station the card shows is filled with the colour of its group (${orient})`, want.every((w, i) => w.test(seen[i])), JSON.stringify(seen));
    }
    // the labels stay where they are when the choice goes to a station that has a place; a click on the label of the choice brings it back to the card
    // from a station outside the queue; the note of a lost pinned station does not move the buttons
    const at9 = (queue) => nl.evaluate(({ r, sap, queue }) => {
      window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap: { ...sap, queue: { ...sap.queue, ...queue } } }) });
      const wf = window.__cw.wf;
      wf.dirty = true;
      wf.draw();
      return { labels: JSON.stringify(wf.labelHits), n: wf.labelHits.length, buttons: document.querySelector('#sap-queue .sq-buttons').getBoundingClientRect().top, lost: document.querySelectorAll('#card-radar > .sq-lost:not([hidden])').length, exch: document.getElementById('card-exchange').getBoundingClientRect().top, side: document.getElementById('side').getBoundingClientRect().top };
    }, { r: rows9, sap: sap9, queue });
    const [one, two, lost] = [await at9({ selected: 1 }), await at9({ selected: 2 }), await at9({ selected: 1, lost: 7 })];
    check('the labels of the waterfall do not jump when the choice changes', one.n >= 2 && one.labels === two.labels, `${one.labels} ${two.labels}`);
    check('the note of a lost station stands in the Radar card: the buttons of the queue and the exchange card stay', lost.lost === 1 && one.lost === 0 && lost.buttons === one.buttons && lost.exch === one.exch, JSON.stringify([one, lost]));
    // folded, the Radar card has no list, but its buttons and their keys stay (as in the program): the labels of the waterfall show the choice
    const unfoldedTop = await nl.evaluate(() => { const side = document.getElementById('side'); side.scrollTop = 0; return document.querySelector('#sap-queue .sq-buttons').getBoundingClientRect().top - side.getBoundingClientRect().top; });
    await nl.click('#radar-fold');
    const folded = await nl.evaluate(() => {
      const side = document.getElementById('side');
      side.scrollTop = 0; // the click may have moved the panel to the fold button
      const b = document.querySelector('#sap-queue .sq-buttons').getBoundingClientRect();
      return { list: document.getElementById('radar-body').getClientRects().length, height: b.height, top: b.top - side.getBoundingClientRect().top };
    });
    check('the buttons of the queue stay where they are when the Radar card is folded', folded.list === 0 && folded.height === 44 && folded.top >= 0 && folded.top === unfoldedTop, JSON.stringify({ ...folded, unfoldedTop }));
    // what the queue chose while the card was folded comes into view when it is open again
    const third = { ...sap9, queue: { ...sap9.queue, slots: [1, 2, 8], selected: 8 } };
    const scrolled = await nl.evaluate(({ r, sap }) => {
      const list = document.querySelector('#radar-list .rd-rows-list');
      window.__cw.radarView.revealChosen();
      window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) });
      list.style.maxHeight = '60px'; // one line and a bit: the third one is out of it
      document.getElementById('side').scrollTop = 1e6;
      document.getElementById('radar-fold').click();
      const line = document.querySelector('#radar-list .rd-listitem[data-ch="8"]').getBoundingClientRect();
      const got = { top: list.scrollTop, line: line.top, box: list.getBoundingClientRect().bottom };
      list.style.maxHeight = '';
      return got;
    }, { r: rows9, sap: third });
    check('the line the queue chose under a folded card is in view when the card is open again', scrolled.top > 0 && scrolled.line < scrolled.box, JSON.stringify(scrolled));
    await at9({ selected: 1 });
    await nl.click('#radar-list .rd-pin[data-ch="8"]');
    const shownBefore = await nl.evaluate(() => window.__cw.radarView.shown);
    const shownAfter = await nl.evaluate(() => { window.__cw.wf.onLabel(1); return window.__cw.radarView.shown; });
    check('a click on the label of the choice brings it back to the card', shownBefore === 8 && shownAfter === 1, `${shownBefore} ${shownAfter}`);
    // T66.12b: the select has no "callsign + points" any more
    check('T66.12b: the levels are off, call and full', JSON.stringify(await nl.$$eval('#wf-labels option', (o) => o.map((x) => x.value))) === '["off","call","full"]');
    // T66.15: the switch of the look of the cards is gone (one look); neither the setting nor `?look=old` brings the old list back
    check('T66.15: no switch of the card look in the settings', (await nl.$$('#card-look')).length === 0);
    // M66 (T66.5): the pills of the events stand in the details card while the labels are on, a supposition is dashed with a `?`, none with the labels off
    const withEvents = rows9.map((r, i) => (i === 0 ? { ...r, events: [{ kind: 'cq', t: 1, supposition: false, quote: 'CQ TEST' }, { kind: 'closing', t: 5, supposition: true, quote: 'TU' }] } : r));
    await nl.evaluate(([id, v]) => { const e = document.querySelector(id); e.value = v; e.dispatchEvent(new Event('change', { bubbles: true })); }, ['#wf-labels', 'call']);
    await nl.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: withEvents, sap: sap9 });
    await clickPin('.rd-pin >> nth=0');
    const pills = await nl.evaluate(() => [...document.querySelectorAll('#radar-list .rd-details .rd-pill')].map((e) => `${e.textContent}|${e.classList.contains('ck-suppose')}`));
    check('M66: the pills of the events: the phase words newest first, a supposition with ? and a dashed frame', pills.length === 2 && pills[0].includes('?|true') && pills[1].endsWith('|false'), JSON.stringify(pills));
    await nl.evaluate(([id, v]) => { const e = document.querySelector(id); e.value = v; e.dispatchEvent(new Event('change', { bubbles: true })); }, ['#wf-labels', 'off']);
    await nl.waitForFunction(() => window.__cw.radarGate.since === null); // as above: the click on the line has been released
    await nl.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: withEvents, sap: sap9 });
    check('M66: with the labels off there are no pills', (await nl.$$('#radar-list .rd-pill')).length === 0);
    check('M66: no page errors with the new look', nl.errors.length === 0, nl.errors.join(' | '));
    await nl.close();
    // T66.15: `?look=old` is no longer read: the map stays
    const old = await t.open({ width: 1366, height: 768, lang: 'en', search: '?nosw=1&look=old' });
    await old.click('#ws-contest-btn');
    await old.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows9, sap: sap9 });
    check('T66.15: ?look=old keeps the map (a pin per station)', (await old.$$('#radar-list .rd-pin')).length === 9 && (await old.$$('#radar-list .radar-row')).length === 0);
    await old.close();
  }
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
