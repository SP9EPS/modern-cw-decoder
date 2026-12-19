// M50 T50.1 and T50.2: the "Radar" card of the Contest area: a row per station of the received slice (CW and RTTY on equal terms) with the pitch, the callsign,
// the speed or the baud rate, the level, the age and the phase of the newest transmission with what it is read from. The card is in the Contest only, it folds
// (and keeps that), a supposition says so, nothing in it says who answered whom. The rules themselves (freshness, phases) are `cw_lang::radar` and are tested there.
// usage: node tools/web/test-radar.mjs
import { start } from './harness.mjs';

const t = await start('radar', { fakeAudio: true });
const { check } = t;
const { freshnessMark, radarFoldMark, ageText, phaseKey, sourceKey, isSupposition, callText, rateText, levelText, sapTexts, reasonText, groupKey, readSapProfile, queueTag, forecastText, readForecastOn, leftText, ownTempoApplies, queueEntryText, nextStation, nextLine } = await import('../../web/radar.js');

// pure
check('every freshness has a shape and a word', freshnessMark('live', false)[0] !== freshnessMark('recent', false)[0] && freshnessMark('old', false)[1] === 'radar_old' && freshnessMark('stopped', false)[1] === 'radar_stopped' && freshnessMark('live', true)[1] === 'radar_closed');
check('the fold button says where a click goes', radarFoldMark(false)[0] === '▾' && radarFoldMark(false)[1] === 'radar_collapse' && radarFoldMark(true)[0] === '▸' && radarFoldMark(true)[1] === 'radar_expand');
const tt = (key, ...a) => `${key}:${a.join('/')}`;
check('the age is in seconds, then minutes', ageText(12, tt) === 'ago_s:12' && ageText(125, tt) === 'ago_min:2' && ageText(null, tt) === '');
check('phases and sources have a word each', phaseKey('cq') === 'radar_phase_cq' && phaseKey('closing') === 'radar_phase_closing' && phaseKey('x') === 'radar_phase_none' && sourceKey('words_and_station') === 'radar_src_station' && sourceKey('y') === null);
check('only the closing is a supposition', isSupposition('closing') && !isSupposition('cq') && !isSupposition('exchange') && !isSupposition('repeat'));
check('a callsign that is not sure ends in ?, none is a dash', callText({ text: 'DL1ABC', uncertain: true }) === 'DL1ABC?' && callText({ text: 'DL1ABC', uncertain: false }) === 'DL1ABC' && callText(null) === '—');
check('CW has WPM, RTTY has baud and shift, never WPM', rateText({ mode: 'cw', wpm: 24.4 }) === '24 WPM' && rateText({ mode: 'rtty', baud: 45.45, shift_hz: 170 }) === '45.45 Bd / 170 Hz' && rateText({ mode: 'rtty', baud: 45.45, shift_hz: 170 }, true) === '45,45 Bd / 170 Hz' && !rateText({ mode: 'rtty', baud: 50, shift_hz: 170, wpm: 20 }).includes('WPM'));
check('a level has one decimal, a dash when there is no reading', levelText({ snr_db: 15.55 }) === '15.6 dB' && levelText({ snr_db: null }) === '— dB' && levelText({ snr_db: 15.55 }, true) === '15,6 dB');

// Smart S&P (T50.3): the words of a score
const score = { channel: 1, outside: null, group: 'window', points: 84, coverage: 1, parts: [{ component: 'phase', weight: 30, value: 1 }, { component: 'tempo', weight: 20, value: null }], reasons: [{ kind: 'cq_ended', value: null, fact: true }, { kind: 'tempo_ok', value: 22.4, fact: true }], caveats: [{ kind: 'call_unsure', value: null, fact: true }] };
const sx = sapTexts(score, tt);
check('a score is a group with points, reasons and notes', sx.head === 'sap_group_window:/ · sap_points:84' || sx.head.includes('sap_group_window') && sx.head.includes('sap_points:84'), sx.head);
check('a reason carries its number as a whole number, a missing one as a dash', reasonText({ kind: 'tempo_ok', value: 22.4 }, tt) === 'sap_r_tempo_ok:22' && reasonText({ kind: 'tempo_ok', value: null }, tt) === 'sap_r_tempo_ok:—' && reasonText({ kind: 'strong', value: 14.25 }, tt, true) === 'sap_r_strong:14,3', JSON.stringify([reasonText({ kind: 'strong', value: 14.25 }, tt, true)]));
check('the components show their weights and a dash for what is not measured', sx.parts.includes('30 × 1.0') && sx.parts.includes('20 × —') && sx.parts.includes('sap_note'), sx.parts);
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
const nl = nextLine({ rows: [{ channel: 1, freq_hz: 612.3, call: { text: 'DL1ABC' } }], sap: { scores: [{ channel: 1, points: 84, window_left_s: 5 }], queue: { selected: null, pinned: null, slots: [1] } } }, tt);
check('P5: the line has the mark, pitch, call, points and time left, and no choice mark', nl === 'bar_next:[1] 612\u00a0Hz  DL1ABC  sap_points:84  sap_window_left:5' && nextLine({ rows: [], sap: { scores: [], queue: { slots: [] } } }, tt) === null && nextLine(null, tt) === null, nl);
check('P1: a queue entry has the time left after the points', queueEntryText({ pinned: null, slots: [1] }, { channel: 1, freq_hz: 600, call: null }, { points: 70, window_left_s: 3 }, tt, true) === '\u25b6[1] 600\u00a0Hz  —  sap_points:70  sap_window_left:3');

// the forecast of the end of a QSO (T50.5): an interval of whole seconds, a setting that is off by default
check('a forecast is an interval of whole seconds, one number when the ends meet', forecastText({ from_s: 4, to_s: 7 }, tt) === 'fc_label:4\u20137' && forecastText({ from_s: 5, to_s: 5 }, tt) === 'fc_label:5');
check('the forecast is off by default and on only for 1', !readForecastOn(mem({})) && !readForecastOn(mem({ radar_forecast: '0' })) && readForecastOn(mem({ radar_forecast: '1' })));

try {
  const page = await t.open({ width: 1100, height: 700, lang: 'en' });
  check('Ragchew has no Radar card', await page.isHidden('#card-radar'));
  await page.click('#ws-contest-btn');
  check('the Contest has the card, with the empty note', (await page.isVisible('#card-radar')) && (await page.textContent('#radar-title')) === 'Radar' && (await page.isVisible('#radar-none')) && !(await page.isVisible('#radar-list')));
  // T57.1 D7: Stop (and before the first Start) the card says it does not listen, in one line at 1366 px; while a receiver runs it waits for a signal
  const idle = await t.open({ width: 1366, height: 768, lang: 'en' });
  await idle.click('#ws-contest-btn');
  const oneLine = (sel) => idle.evaluate((x) => { const e = document.querySelector(x); const cs = getComputedStyle(e); return e.getBoundingClientRect().height <= parseFloat(cs.lineHeight === 'normal' ? parseFloat(cs.fontSize) * 1.4 : cs.lineHeight) * 1.5; }, sel);
  const idleNone = await idle.textContent('#radar-none');
  check('D7: not running, the empty card says "Not listening", not "Waiting for a signal"', /Not listening/.test(idleNone) && !/Waiting/.test(idleNone) && /Not listening/.test(await idle.textContent('#radar-summary')), `${idleNone} | ${await idle.textContent('#radar-summary')}`);
  check('D7: the line and the summary are one line at 1366 px', (await oneLine('#radar-none')) && (await oneLine('#radar-summary')));
  await idle.click('#run-btn');
  await idle.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 30000 });
  const runNone = await idle.textContent('#radar-none');
  check('D7: running, it waits for a signal (one line at 1366 px)', /Waiting for signal/.test(runNone) && /Waiting/.test(await idle.textContent('#radar-summary')) && (await oneLine('#radar-none')) && (await oneLine('#radar-summary')), `${runNone} | ${await idle.textContent('#radar-summary')}`);
  await idle.evaluate(() => window.__cwTest.stop());
  await idle.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 30000 });
  check('D7: after Stop it says so again', /Not listening/.test(await idle.textContent('#radar-none')) && /Not listening/.test(await idle.textContent('#radar-summary')));
  await idle.close();
  // T50.10 P6: the DX area has the card too, with the queue; in this 700 px high window it is above the DX card (T57.4), in a higher one under it
  await page.click('#ws-dx-btn');
  const dxOrder = () => page.evaluate(() => {
    const r = document.getElementById('card-radar');
    const d = document.getElementById('card-dx');
    return { radarFirst: (r.compareDocumentPosition(d) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0, drawnFirst: r.getBoundingClientRect().top < d.getBoundingClientRect().top };
  });
  const dxLow = await dxOrder();
  check('P6, T57.4: DX at 1100x700 has the Radar card with its queue, above the DX card', (await page.isVisible('#card-radar')) && (await page.isVisible('#sap-queue')) && dxLow.radarFirst && dxLow.drawnFirst, JSON.stringify(dxLow));
  await page.setViewportSize({ width: 1100, height: 900 });
  await page.waitForTimeout(100);
  const dxHigh = await dxOrder();
  check('P6: DX at 1100x900 has the Radar card under the DX card', !dxHigh.radarFirst && !dxHigh.drawnFirst, JSON.stringify(dxHigh));
  await page.setViewportSize({ width: 1100, height: 700 });
  // T50.11: the card of the DX area is the trimmed one: the queue and its buttons, no rows, no scoring settings, no keys in the tooltips
  check('T50.11: DX card: queue and buttons visible, no settings, no list, no empty note, no station count', (await page.isVisible('#sap-queue .sq-buttons')) && !(await page.isVisible('#sap-settings')) && !(await page.isVisible('#radar-list')) && !(await page.isVisible('#radar-none')) && !(await page.isVisible('#radar-summary')));
  check('T50.11: DX button tooltips promise no key', (await page.$$eval('#sap-queue .sq-buttons button', (b) => b.map((x) => x.title))).every((x) => x !== '' && !/^[NFKHB]\s/.test(x)));
  await page.click('#ws-ragchew-btn');
  check('Ragchew has none', await page.isHidden('#card-radar'));
  await page.click('#ws-contest-btn');
  check('T50.11: back in Contest the buttons name their keys and the settings line is back', (await page.$$eval('#sap-queue .sq-buttons button', (b) => b.map((x) => x.title[0]))).join('') === 'NFKHB' && (await page.isVisible('#sap-settings')) && (await page.isVisible('#radar-summary')));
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
  const lis = await page.$$eval('#radar-list li', (ls) => ls.map((l) => ({ text: l.textContent.replace(/\s+/g, ' '), cls: l.className, label: l.getAttribute('aria-label') })));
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
  check('a row per station', lis.length === 4, JSON.stringify(lis.map((l) => l.text)));
  check('CW row: pitch, call, speed, level, age and the CQ with its source', /612 Hz/.test(lis[0].text) && lis[0].text.includes('DL1ABC') && lis[0].text.includes('28 WPM') && lis[0].text.includes('21.5 dB') && lis[0].text.includes('2 s ago') && lis[0].text.includes('CQ') && lis[0].text.includes('fact: from the words'), lis[0].text);
  check('a phase that is going on says so, a doubt is counted', lis[0].text.includes('now') && lis[0].text.includes('3 of 40'), lis[0].text);
  check('a closing is a supposition, the call is marked as not sure', lis[1].text.includes('probable end') && lis[1].text.includes('supposition: from the words and a known callsign') && lis[1].text.includes('K1A?C?'), lis[1].text);
  check('RTTY row: baud and shift, no WPM, no level, no call', lis[2].text.includes('45.45 Bd / 170 Hz') && !lis[2].text.includes('WPM') && lis[2].text.includes('—') && lis[2].text.includes('no phase recognised'), lis[2].text);
  check('a closed row says so and shows how long ago', lis[3].cls.includes('rd-closed') && lis[3].text.includes('gone') && lis[3].text.includes('1 min ago'), lis[3].text);
  check('the freshness is a shape besides the colour', new Set(lis.map((l) => l.text[0])).size >= 3, JSON.stringify(lis.map((l) => l.text[0])));
  check('a row has an accessible name', lis.every((l) => l.label && l.label.length > 10));
  check('the card says nothing about who answered whom', !lis.some((l) => /answer|odpowied|reply/i.test(l.text)));
  check('Smart S&P: the window row has its group, points, reasons and note', lis[0].text.includes('window to call · 84 pts') && lis[0].text.includes('CQ has just ended') && lis[0].text.includes('strong signal (21.5 dB)') && lis[0].text.includes('3 doubtful signs'), lis[0].text);
  check('a supposition is in italics and named', lis[2].text.includes('get ready · 61 pts') && lis[2].text.includes('probably ends the contact') && (await page.$$eval('#radar-list li:nth-child(3) .rd-reason.guess', (e) => e.length)) === 1 && lis[2].text.includes('no callsign yet'), lis[2].text);
  check('rows outside the scoring have no score line', !lis[1].text.includes('pts') && !lis[3].text.includes('pts') && !lis[1].text.includes('window to call'));
  check('the points tooltip lists the components and says they are a preference', (await page.getAttribute('#radar-list li:nth-child(1) .rd-group', 'title')).includes('phase: 30 × 1.0') && (await page.getAttribute('#radar-list li:nth-child(1) .rd-group', 'title')).includes('not the chance of a contact'));
  check('the summary counts the stations', (await page.textContent('#radar-summary')) === 'Stations: 4');
  // T50.10 P1: the window row says how long the window lasts, the other rows do not
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap: { ...sap, scores: sap.scores.map((x) => (x.group === 'window' ? { ...x, window_left_s: 6 } : { ...x, window_left_s: null })) } }) }), { r: rows, sap });
  const left = await page.$$eval('#radar-list .rd-left', (e) => e.map((x) => [x.textContent, x.parentElement.parentElement.dataset.ch]));
  check('P1: only the window row says "6 s left", beside its group', JSON.stringify(left) === JSON.stringify([['6 s left', '1']]), JSON.stringify(left));
  check('P1: the queue entry of the window row ends with the time left', (await page.$$eval('#sap-queue .sq-entry', (b) => b.map((x) => x.textContent)))[0].endsWith('84 pts  6 s left'));
  // T50.10 P4: the own speed leaves the settings with the RTTY receiver and no CW row, and stays with the CW rows of Band mode
  check('P4: with the CW receiver the speed is asked for', await page.isVisible('#sap-tempo-group'));
  await page.click('#mode-rtty-btn');
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r.filter((x) => x.mode === 'rtty'), sap }) }), { r: rows, sap });
  check('P7: RTTY without a chosen contest: the card says where the contest is chosen', (await page.isVisible('#exchange-contest-hint')) && (await page.textContent('#exchange-contest-hint')) === 'Choose a contest in Settings (Context tab)');
  check('P4: RTTY, no CW row: the speed is not asked for, the strategy still is', !(await page.isVisible('#sap-tempo-group')) && (await page.isVisible('#sap-strategy')));
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows, sap });
  check('P4: RTTY with a CW row in the list (Band mode): the speed stays', await page.isVisible('#sap-tempo-group'));
  await page.click('#mode-one-btn');
  check('P7: CW: no hint', await page.isHidden('#exchange-contest-hint'));
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows, sap });
  // T50.10 P5: the compact bar names the next station of the queue (the choice, [1] 612 Hz DL1ABC 84 pts), in the Contest and DX areas
  await page.click('#compact-btn');
  await page.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows, sap });
  const nextTxt = await page.evaluate(() => { const c = window.__cwTest.compact(); return { hidden: c.nextHidden, text: c.nextText }; });
  check('P5: the bar has the next station line', !nextTxt.hidden && nextTxt.text === 'Next: [1] 612\u00a0Hz  DL1ABC  84 pts', JSON.stringify(nextTxt));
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
  const entries = await page.$$eval('#sap-queue .sq-entry', (b) => b.map((x) => x.textContent));
  check('the queue lists the proposals with their places, the choice marked', entries.length === 2 && entries[0].startsWith('\u25b6[1]') && entries[0].includes('612') && entries[1].startsWith('[2]'), JSON.stringify(entries));
  check('a row in the queue carries its place', (await page.$$eval('#radar-list li .rd-qtag', (e) => e.map((x) => x.textContent))).join(',') === '[1],[2]');
  const bar = await page.$$eval('#sap-queue .sq-buttons button', (b) => b.map((x) => [x.dataset.act, x.disabled]));
  check('the buttons: back is off when there is nothing to go back to, the others are on', JSON.stringify(bar) === JSON.stringify([['next', false], ['pin', false], ['skip', false], ['listen', false], ['back', true]]), JSON.stringify(bar));
  check('the queue says what it is and that nothing goes to the radio', (await page.getAttribute('#sap-queue .sq-title', 'title')).includes('radio'));
  check('places are P for the pinned station, 1 to 3 for the proposals', queueTag({ pinned: 7, slots: [3, 4] }, 7) === 'P' && queueTag({ pinned: 7, slots: [3, 4] }, 4) === '2' && queueTag({ pinned: null, slots: [] }, 4) === null && queueTag(null, 1) === null);
  // a press carries the epoch of the list that was drawn, the channel of the entry clicked or none for the current choice
  const sent = await page.evaluate(async () => {
    const { QueueView } = await import('./radar.js');
    const root = document.createElement('div');
    const got = [];
    const v = new QueueView(root, (k) => k, (...a) => got.push(a));
    const row = (channel) => ({ channel, freq_hz: 600 + channel, call: null });
    v.setData({ rows: [row(1), row(2)], sap: { scores: [], queue: { epoch: 5, pinned: 2, lost: null, slots: [1], selected: 2, can_back: true } } });
    root.querySelector('button[data-act="listen"]').click();
    root.querySelector('button[data-ch="1"]').click();
    v.setData({ rows: [], sap: { scores: [], queue: { epoch: 6, pinned: null, lost: 2, slots: [], selected: null, can_back: false } } });
    const lost = root.textContent.includes('sap_q_lost');
    root.querySelector('button[data-act="pin"]').click(); // disabled: nothing to pin
    return { got, lost, unpin: !!root.querySelector('button[data-act="pin"]') };
  });
  check('a press gives the kind, the channel (none for the choice) and the epoch of the drawn list', JSON.stringify(sent.got) === JSON.stringify([['listen', null, 5], ['select', 1, 5]]), JSON.stringify(sent.got));
  // T50.11: the keys belong to the Contest area, and their lines in the list of shortcuts say so
  const sc = await page.evaluate(async () => { const m = await import('./strings.js'); return ['sc_sap_next', 'sc_sap_pin', 'sc_sap_skip', 'sc_sap_listen', 'sc_sap_back'].map((k) => m.text('en', k)); });
  check('T50.11: the five key lines name the Contest only', sc.length === 5 && sc.every((x) => x.endsWith('(Contest)')), JSON.stringify(sc));
  check('a pinned station that is gone is said, and a disabled button does nothing', sent.lost && sent.got.length === 2, JSON.stringify(sent));

  // folding
  check('open by default', (await page.getAttribute('#radar-fold', 'aria-expanded')) === 'true' && (await page.textContent('#radar-fold')) === '▾');
  await page.click('#radar-fold');
  check('folded: the list is gone, the bar keeps the count', !(await page.isVisible('#radar-list')) && (await page.getAttribute('#radar-fold', 'aria-expanded')) === 'false' && (await page.textContent('#radar-fold')) === '▸' && (await page.isVisible('#radar-summary')));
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
  await page.evaluate((r) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r }) }), rows);
  await page.evaluate(() => { const s = document.getElementById('lang-select'); if (s) { s.value = 'pl'; s.dispatchEvent(new Event('change', { bubbles: true })); } });
  await page.waitForTimeout(200);
  check('the language changes the words of the rows', (await page.textContent('#radar-list')).includes('przypuszczenie') || (await page.textContent('#radar-list')).includes('prawdopodobny koniec'), (await page.textContent('#radar-list')).slice(0, 200));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));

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
  // T57.4: in a low window (800 px high or less, with the side panel) the Radar card and its queue are the first card of the panel, whole queue in view without scrolling
  const lowRows = [
    { channel: 1, mode: 'cw', freq_hz: 612.3, call: { text: 'DL1ABC', uncertain: false, in_book: true }, last_read_s: 10, age_s: 2, freshness: 'live', closed_for_s: null, wpm: 28, baud: null, shift_hz: null, snr_db: 21.5, doubt: null, tail: 'CQ TEST DL1ABC', phase: { kind: 'cq', source: 'words', ongoing: false, t_end: 10, quote: 'CQ TEST DL1ABC' } },
    { channel: 2, mode: 'cw', freq_hz: 800, call: { text: 'OK1ABC', uncertain: false, in_book: false }, last_read_s: 9, age_s: 3, freshness: 'live', closed_for_s: null, wpm: 22, baud: null, shift_hz: null, snr_db: 15, doubt: null, tail: 'OK1ABC', phase: null },
    { channel: 3, mode: 'cw', freq_hz: 1100, call: { text: 'EA3XYZ', uncertain: false, in_book: false }, last_read_s: 9, age_s: 3, freshness: 'live', closed_for_s: null, wpm: 22, baud: null, shift_hz: null, snr_db: 15, doubt: null, tail: 'EA3XYZ', phase: null },
  ];
  const lowScores = lowRows.map((r, i) => ({ channel: r.channel, outside: null, group: i ? 'prepare' : 'window', points: 80 - i * 10, coverage: 1, parts: [], reasons: [], caveats: [] }));
  const lowSap = { version: 'sap-1', profile: { own_wpm: 18, strategy: 'easy' }, scores: lowScores, queue: { epoch: 1, pinned: null, lost: null, slots: [1, 2, 3], selected: 1, can_back: false } };
  for (const [w, h] of [[1366, 768], [1280, 720], [1024, 600], [1100, 850], [1920, 1080]]) {
    const p = await t.open({ width: w, height: h, lang: 'en' });
    await p.click('#ws-contest-btn');
    await p.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: lowRows, sap: lowSap });
    const m = await p.evaluate(() => {
      const top = (id) => document.getElementById(id).getBoundingClientRect();
      const side = document.getElementById('side').getBoundingClientRect();
      const buttons = document.querySelector('#sap-queue .sq-buttons').getBoundingClientRect();
      const domFirst = Boolean(document.getElementById('card-radar').compareDocumentPosition(document.getElementById('card-exchange')) & Node.DOCUMENT_POSITION_FOLLOWING);
      return { radarTop: top('card-radar').top, exchTop: top('card-exchange').top, sideTop: side.top, sideBottom: side.bottom, buttonsBottom: buttons.bottom, domFirst };
    });
    const low = h <= 800;
    check(`T57.4 ${w}x${h}: ${low ? 'Radar is the first card, the queue with its buttons shows without scrolling' : 'Radar stays under the exchange card'}`,
      low ? m.radarTop < m.exchTop && Math.abs(m.radarTop - m.sideTop) < 4 && m.buttonsBottom <= m.sideBottom : m.exchTop < m.radarTop, JSON.stringify(m));
    check(`T57.4 ${w}x${h}: the Tab order follows the visual order (Radar ${low ? 'before' : 'after'} the exchange card in the document)`, m.domFirst === low, JSON.stringify(m));
    await p.close();
  }
  // T57.4 (pile-up): ten rows in a low window: the rows list takes at most 40% of the window height and scrolls on its own, the queue stays in view,
  // the exchange card is a short scroll away (before: a 1100 px Radar put it 1129 px down); a high window keeps the list whole
  {
    const names = ['DL1ABC', 'OK1ABC', 'EA3XYZ', 'G4AAA', 'F5BBB', 'I2CCC', 'OH2DD', 'SM5EE', 'HA8FF', 'YU1GG'];
    const rows10 = names.map((c, i) => ({ channel: i + 1, mode: 'cw', freq_hz: 450 + i * 90, call: { text: c, uncertain: false, in_book: true }, last_read_s: 9, age_s: 2, freshness: 'live', closed_for_s: null, wpm: 24 + i, baud: null, shift_hz: null, snr_db: 20 - i, doubt: null, tail: 'CQ TEST', phase: { kind: 'cq', source: 'words', ongoing: false, t_end: 10, quote: 'CQ TEST' } }));
    const scores10 = rows10.map((r, i) => ({ channel: r.channel, outside: null, group: i < 3 ? 'window' : 'prepare', points: 90 - i * 5, coverage: 1, parts: [], reasons: [], caveats: [] }));
    const sap10 = { version: 'sap-1', profile: { own_wpm: 18, strategy: 'easy' }, scores: scores10, queue: { epoch: 1, pinned: null, lost: null, slots: [1, 2, 3], selected: 1, can_back: false } };
    for (const [w, h] of [[1366, 768], [1280, 720], [1024, 600], [1100, 850]]) {
      const p = await t.open({ width: w, height: h, lang: 'en' });
      await p.click('#ws-contest-btn');
      await p.evaluate(({ r, sap }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap }) }), { r: rows10, sap: sap10 });
      const m = await p.evaluate(() => {
        const list = document.getElementById('radar-list');
        const side = document.getElementById('side').getBoundingClientRect();
        return { listH: Math.round(list.getBoundingClientRect().height), listScrollH: list.scrollHeight, listClientH: list.clientHeight, overflowY: getComputedStyle(list).overflowY, tabindex: list.getAttribute('tabindex'),
          buttonsBottom: document.querySelector('#sap-queue .sq-buttons').getBoundingClientRect().bottom, sideBottom: side.bottom, exchTop: document.getElementById('card-exchange').getBoundingClientRect().top, sideTop: side.top };
      });
      const low = h <= 800;
      check(`T57.4 pile-up ${w}x${h}: ${low ? 'the rows list is at most 40% of the window high, scrolls on its own, is a tab stop' : 'the rows list is whole (no limit)'}`,
        low ? m.listH <= h * 0.4 + 1 && m.listScrollH > m.listClientH && m.overflowY === 'auto' && m.tabindex === '0' : m.listH > h * 0.4 + 1 && m.tabindex === null, JSON.stringify(m));
      if (low) {
        check(`T57.4 pile-up ${w}x${h}: the queue buttons are in view and the exchange card is less than 200 px below the panel edge`, m.buttonsBottom <= m.sideBottom && m.exchTop - m.sideBottom < 200, JSON.stringify(m));
        // arrow keys scroll the list when it has the focus
        await p.focus('#radar-list');
        await p.keyboard.press('ArrowDown');
        await p.waitForTimeout(150);
        check(`T57.4 pile-up ${w}x${h}: ArrowDown in the focused list scrolls it`, (await p.evaluate(() => document.getElementById('radar-list').scrollTop)) > 0);
      }
      await p.close();
    }
  }
  // T57.4 review: the card moves back under the exchange card when the window grows past 800 px, and to the top again when it shrinks
  {
    const p = await t.open({ width: 1280, height: 720, lang: 'en' });
    await p.click('#ws-contest-btn');
    const before = () => p.evaluate(() => Boolean(document.getElementById('card-radar').compareDocumentPosition(document.getElementById('card-exchange')) & Node.DOCUMENT_POSITION_FOLLOWING));
    const low1 = await before();
    await p.setViewportSize({ width: 1280, height: 1000 });
    await p.waitForTimeout(100);
    const high = await before();
    await p.setViewportSize({ width: 1280, height: 720 });
    await p.waitForTimeout(100);
    const low2 = await before();
    check('T57.4: the Radar card follows the window height (top at 720, under the exchange at 1000, top again at 720)', low1 && !high && low2, JSON.stringify({ low1, high, low2 }));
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
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
