// R5b: the UI of the card areas (RU-10 one-line form with both areas, RU-12 the sign beside the number, RU-15 areas that do not move,
// RU-16 wording of the quiet note) and, below, the channel list (RU-5..RU-8, RU-13, RU-17, RU-18) and the other page fixes of the round.
// The cards themselves come from `cw_lang` (Rust tests and scenario rows); this is the page.
// usage: node tools/web/test-r5b.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('r5b', { fakeAudio: true });
const { check } = t;
const area = (call, report, field, extra = {}) => ({ call, to: null, report, field, field_display: field, times: 1, alts: [], zone_ok: null, zone_note: null, ...extra });
const data = (run, caller, channels) => ({
  workspace: 'contest',
  calls: [],
  exchange: {
    caption: 'zone', call: caller.call, report: caller.report, field: caller.field, field_display: caller.field, times: 1, alts: [], zone_ok: null, zone_note: null, sender: true,
    run, caller, ...(channels ? { channels } : {}), previous: [],
  },
  dx: null, notes: null,
});
const box = (page, sel) => page.evaluate((s) => { const r = document.querySelector(s).getBoundingClientRect(); return { x: r.x, y: r.y, w: r.width, h: r.height }; }, sel);
try {
  const page = await t.open({ width: 1200, height: 800, lang: 'en', storage: { ws: 'contest' } });
  await page.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  const put = (d) => page.evaluate((x) => window.__cw.sideCards.update(x), d);

  // RU-15: the areas do not move when a note, a zone note or a count comes
  await put(data(area('DL1ABC', '5NN', '15'), area('S52AB', '5NN', '14')));
  const quiet = [await box(page, '.xarea.run'), await box(page, '.xarea.caller'), await box(page, '.xarea.caller .xf:nth-child(2)')];
  const zn = { zone: 15, call: 'S52AB', allowed: [14] };
  await put(data(area('DL1ABC', '5NN', '15', { times: 3 }), area('S52AB', '5NN', '14', { to: 'OK1ABC', times: 2, zone_note: zn })));
  const noted = [await box(page, '.xarea.run'), await box(page, '.xarea.caller'), await box(page, '.xarea.caller .xf:nth-child(2)')];
  check('RU-15: a note, a quiet zone note and a count do not move the areas or the columns', JSON.stringify(quiet.map((b) => [b.y, b.h])) === JSON.stringify(noted.map((b) => [b.y, b.h])) && quiet[2].x === noted[2].x, JSON.stringify({ quiet, noted }));
  await put(data(area('9A/DL1ABC', '5NN', '15'), area('S52AB', '5NN', '14')));
  const longCall = await box(page, '.xarea.run .xf:nth-child(2)');
  await put(data(area('K3LR', '5NN', '15'), area('S52AB', '5NN', '14')));
  const shortCall = await box(page, '.xarea.run .xf:nth-child(2)');
  check('RU-15: the report column stands at one place for a short callsign and a six-character one', Math.abs(shortCall.x - (await box(page, '.xarea.caller .xf:nth-child(2)')).x) < 1, JSON.stringify({ longCall, shortCall }));

  // RU-12: the sign of a wrong zone stands beside the number and does not cover the caption
  await put(data(area('DL1ABC', '5NN', '15', { zone_ok: false, zone_note: { zone: 15, call: 'DL1ABC', allowed: [14] } }), area('S52AB', '5NN', '14')));
  const sign = await page.evaluate(() => { const m = document.querySelector('.xarea.run .warn-mark').getBoundingClientRect(); const cap = document.querySelector('.xarea.run .xf:nth-child(3) .cap').getBoundingClientRect(); const big = document.querySelector('.xarea.run .xf:nth-child(3) button.big').getBoundingClientRect(); return { m: [m.x, m.y, m.width, m.height], cap: [cap.x, cap.y, cap.width, cap.height], big: [big.x, big.y, big.width, big.height] }; });
  const overlapsCaption = !(sign.m[1] >= sign.cap[1] + sign.cap[3] - 0.5 || sign.m[1] + sign.m[3] <= sign.cap[1] + 0.5);
  check('RU-12: the sign of a wrong zone is beside the number and does not cover the caption', !overlapsCaption && sign.m[0] >= sign.big[0] + sign.big[2] - 1, JSON.stringify(sign));
  // R5c RU5-2: at 900-1100 px the three fields of an area keep one row, with and without the sign and the report
  for (const w of [900, 960, 1000, 1024, 1100]) {
    await page.setViewportSize({ width: w, height: 800 });
    await put(data(area('DL1ABC', '5NN', '15'), area('S52AB', '–', '–')));
    const plain = [await box(page, '.xarea.run'), await box(page, '.xarea.caller')];
    await put(data(area('DL1ABC', '5NN', '15', { zone_ok: false, zone_note: { zone: 15, call: 'DL1ABC', allowed: [14] } }), area('S52AB', '5NN', '14')));
    const full = [await box(page, '.xarea.run'), await box(page, '.xarea.caller')];
    check(`RU5-2: at ${w} px the areas keep their height with the sign and the report`, plain.every((b, k) => Math.abs(b.h - full[k].h) < 1) && full[0].h < 140, JSON.stringify({ plain, full }));
    // RU6-4: a zone sent as a cut number (A5, T5) keeps the layout: the digits are the value, the form sent is small, the sign is inside the area
    for (const [sent, digits] of [['A5', '15'], ['T5', '05']]) {
      const wz = { zone: Number(digits), call: 'DL1ABC', allowed: [14] };
      await put(data(area('DL1ABC', '5NN', sent, { field_display: `${sent} (${digits})`, zone_ok: false, zone_note: wz }), area('S52AB', '5NN', '14')));
      const cut = await page.evaluate(() => {
        const run = document.querySelector('.xarea.run');
        const r = run.getBoundingClientRect();
        const rect = (s) => { const b = run.querySelector(s)?.getBoundingClientRect(); return b && { x: b.x, y: b.y, w: b.width, h: b.height }; };
        return { area: { x: r.x, w: r.width, h: r.height }, big: run.querySelector('.xf:nth-child(3) button.big')?.textContent, sent: run.querySelector('.xf:nth-child(3) .sent')?.textContent, sign: rect('.warn-mark'), bigBox: rect('.xf:nth-child(3) button.big'), sentBox: rect('.sent') };
      });
      const inside = cut.sign && cut.sign.x + cut.sign.w <= cut.area.x + cut.area.w + 0.5;
      const oneRow = cut.sign && cut.bigBox && cut.sentBox && Math.abs(cut.sign.y - cut.bigBox.y) < cut.bigBox.h && Math.abs(cut.sentBox.y + cut.sentBox.h - (cut.bigBox.y + cut.bigBox.h)) < cut.bigBox.h;
      check(`RU6-4: at ${w} px ${sent} is read as ${digits} with ${sent} small, the sign inside the area on one row, the height of the plain zone`, cut.big === digits && cut.sent === sent && inside && oneRow && Math.abs(cut.area.h - full[0].h) < 1, JSON.stringify({ cut, plain: full[0] }));
    }
    // RU6-7: the report and the zone stand at the same place in the run and in the caller area whatever the callsigns are
    await put(data(area('K3LR', '5NN', '15'), area('OK1ABC', '5NN', '14')));
    const cols = await page.evaluate(() => [...document.querySelectorAll('.xarea .xf:nth-child(2), .xarea .xf:nth-child(3)')].map((e) => Math.round(e.getBoundingClientRect().x)));
    check(`RU6-7: at ${w} px the columns of the two areas line up`, cols[0] === cols[2] && cols[1] === cols[3], JSON.stringify(cols));
  }
  await page.setViewportSize({ width: 1200, height: 800 });

  // RU-16: the quiet note says whose country has which CQ zone
  await put(data(area('DL1ABC', '5NN', '15'), area('S52AB', '5NN', '14', { zone_note: zn })));
  check('RU-16: the quiet note reads "S52AB: CQ zone 14?"', (await page.textContent('.xarea.caller .zone-note')) === 'S52AB: CQ zone 14?', await page.textContent('.xarea.caller .zone-note'));

  // RU-10: the one-line form has both areas, the run station first
  await page.setViewportSize({ width: 820, height: 700 });
  await put(data(area('DL1ABC', '5NN', '15'), area('S52AB', '5NN', '14', { times: 4 })));
  check('RU-10: the folded card says "run | caller"', (await page.textContent('#exchange-line')).trim() === 'DL1ABC: 5NN 15 | S52AB: 5NN 14 · heard 4×', await page.textContent('#exchange-line'));
  await put(data(area('DL1ABC', null, null), area(null, null, null)));
  check('RU-10: a run station that sent nothing and no caller: "DL1ABC | –"', (await page.textContent('#exchange-line')).trim() === 'DL1ABC | –', await page.textContent('#exchange-line'));
  await put(data(area(null, null, null), area('S52AB', '5NN', '14')));
  check('RU-10: no run station: "– | S52AB: 5NN 14"', (await page.textContent('#exchange-line')).trim() === '– | S52AB: 5NN 14', await page.textContent('#exchange-line'));
  await page.setViewportSize({ width: 1200, height: 800 });

  // ---- the list of channel cards ----
  const cardOf = (channel, hz, t_last, run, caller, extra = {}) => ({
    channel, was: [], hz, t_last, closed_for: null, previous: [{ clock: '12:00:00', call: caller.call, report: '5NN', field: caller.field, warn: false }],
    row: { run: `${run.call} ${run.field}`, caller: `${caller.call} ${caller.field}`, warn: run.zone_ok === false }, run, caller, ...extra,
  });
  const chData = (channels, follow) => ({ ...data(channels[0].run, channels[0].caller, channels), exchange: { ...data(channels[0].run, channels[0].caller, channels).exchange, follow } });
  const A = (follow, extra = {}, extra2 = {}) => [
    cardOf(0, 600, 14, area('DL1ABC', '5NN', '14'), area('OK1ABC', '5NN', '15'), extra),
    cardOf(1, 900, 20, area('K3LR', '5NN', '05', { zone_ok: false, zone_note: { zone: 5, call: 'K3LR', allowed: [5] } }), area('SP9ABC', '5NN', '15'), extra2),
  ];
  const lineTexts = () => page.$$eval('#exchange-channels button.chan', (els) => els.map((e) => e.textContent));
  await page.evaluate((d) => window.__cw.sideCards.update(d), chData(A(1), 1));
  // RU-18: the run station's exchange and the sign of a wrong zone are in the line, the frequency is right-aligned
  const lines = await lineTexts();
  check('RU-18: a line has the frequency, the run station with its field, the caller and the sign of a wrong zone', lines[0] === '600 DL1ABC 14 | OK1ABC 15' && lines[1] === '900 K3LR 05 | SP9ABC 15 ⚠', JSON.stringify(lines));
  const hz = await page.$$eval('.chan-hz', (els) => els.map((e) => { const r = e.getBoundingClientRect(); return [r.right, getComputedStyle(e).textAlign]; }));
  check('RU-18: the frequencies end at one place (right-aligned)', Math.abs(hz[0][0] - hz[1][0]) < 1 && hz[0][1] === 'right', JSON.stringify(hz));
  // an IQ recording: a radio frequency is in kHz with the hertz, in the list and in the one line, as in the rows of the text; the mark is that of the language
  const rf = chData(A(1).map((c, i) => ({ ...c, hz: 7_011_496.2 + 900 * i })), 1);
  const rfTexts = () => page.evaluate((d) => {
    window.__cw.sideCards.update(d);
    const chan = document.querySelector('#exchange-channels button.chan');
    return [chan.textContent, chan.getAttribute('aria-label').split(', ')[0], document.getElementById('exchange-line').textContent.split(': ')[0], window.__cw.transcript.freqText(d.exchange.channels[0].hz)];
  }, rf);
  const rfEn = await rfTexts();
  await page.setLang('pl');
  const rfPl = await rfTexts();
  await page.setLang('en');
  await page.evaluate((d) => window.__cw.sideCards.update(d), chData(A(1), 1));
  check('a radio frequency in the list and in the one line is in kHz, as in the rows of the text', JSON.stringify([rfEn, rfPl]) === JSON.stringify([
    ['7011.496 DL1ABC 14 | OK1ABC 15', '7011.496 kHz', '7012.396', '7011.496 kHz'], ['7011,496 DL1ABC 14 | OK1ABC 15', '7011,496 kHz', '7012,396', '7011,496 kHz']]), JSON.stringify([rfEn, rfPl]));
  // RU-13: the lines do not overlap
  const rects = await page.$$eval('#exchange-channels li', (els) => els.map((e) => { const r = e.getBoundingClientRect(); return [r.top, r.bottom]; }));
  check('RU-13: the lines of the list do not overlap', rects[0][1] <= rects[1][0] + 0.5, JSON.stringify(rects));
  // RU-6: follow is the default and says so; a click keeps the pick while another channel speaks; the toggle follows again
  check('RU-6: the card follows the last speaker by default (toggle pressed, channel 900 selected)', (await page.getAttribute('#channels-follow', 'aria-pressed')) === 'true' && (await page.getAttribute('#exchange-channels button.chan >> nth=1', 'aria-selected')) === 'true');
  await page.click('#exchange-channels button.chan >> nth=0');
  await page.evaluate((d) => window.__cw.sideCards.update(d), chData([cardOf(0, 600, 14, area('DL1ABC', '5NN', '14'), area('OK1ABC', '5NN', '15')), cardOf(1, 900, 40, area('K3LR', '5NN', '05'), area('SP9ABC', '5NN', '15'))], 1));
  check('RU-6: a pick stays when another channel speaks later (the toggle is released)', (await page.getAttribute('#exchange-channels button.chan >> nth=0', 'aria-selected')) === 'true' && (await page.getAttribute('#channels-follow', 'aria-pressed')) === 'false');
  await page.click('#channels-follow');
  check('RU-6: the toggle makes the card follow the last speaker again', (await page.getAttribute('#exchange-channels button.chan >> nth=1', 'aria-selected')) === 'true' && (await page.getAttribute('#channels-follow', 'aria-pressed')) === 'true');
  // RU-7: the list "Previous" and the one-line form are the selected channel's
  await page.click('#exchange-channels button.chan >> nth=0');
  check('RU-7: "Previous" is the selected channel\'s list', (await page.textContent('#exchange-previous li')).includes('OK1ABC'), await page.textContent('#exchange-previous li'));
  await page.setViewportSize({ width: 820, height: 700 });
  check('RU-7 / RU5-7: the one-line form is the selected channel\'s, with its frequency in front', (await page.textContent('#exchange-line')).startsWith('600: DL1ABC: 5NN 14 | OK1ABC: 5NN 15'), await page.textContent('#exchange-line'));
  await page.setViewportSize({ width: 1200, height: 800 });
  // R5c RU5-9: the sign stands after the field it belongs to; RU5-8 / RC5-5: a picked channel that is gone releases the toggle and the keyboard
  await page.setViewportSize({ width: 1200, height: 800 });
  const warnRun = A(1);
  warnRun[1].row = { ...warnRun[1].row, run_warn: true, caller_warn: false };
  await page.evaluate((d) => window.__cw.sideCards.update(d), chData(warnRun, 1));
  const order = await page.$eval('#exchange-channels button.chan >> nth=1', (e) => [...e.querySelectorAll('span')].filter((c) => (c.textContent.includes('⚠') && c.children.length === 0) || c.className === 'chan-sep').map((c) => c.className.split(' ')[0]));
  check('RU5-9: the sign of the run station stands before the bar', order.join() === 'chan-runwarn,chan-sep', order.join());
  await page.click('#exchange-channels button.chan >> nth=0');
  await page.focus('#exchange-channels button.chan >> nth=0');
  await page.evaluate((d) => window.__cw.sideCards.update(d), chData([A(1)[1]], 1));
  check('RU5-8: the picked channel is gone, the toggle is pressed again and the keyboard is on the selected line', (await page.getAttribute('#channels-follow', 'aria-pressed')) === 'true' && (await page.evaluate(() => document.activeElement?.getAttribute('aria-selected'))) === 'true');
  // RU-5: a channel that closed is dimmed with its age
  await page.evaluate((d) => window.__cw.sideCards.update(d), chData(A(1, { closed_for: 12 }), 1));
  const closed = await page.$eval('#exchange-channels button.chan >> nth=0', (e) => [e.classList.contains('closed'), e.textContent]);
  check('RU-5: a closed channel is dimmed and says how long ago', closed[0] && /· 12 s ago$/.test(closed[1]), JSON.stringify(closed));
  // RU-8: an update keeps the keyboard on the line, one Tab stop, arrows move
  await page.focus('#exchange-channels button.chan >> nth=1');
  await page.evaluate((d) => window.__cw.sideCards.update(d), chData(A(1), 1));
  check('RU-8: an update of the list keeps the keyboard on the line', await page.evaluate(() => document.activeElement && document.activeElement.classList.contains('chan') && document.activeElement.dataset.ch === '1'));
  const stops = await page.$$eval('#exchange-channels button.chan', (els) => els.filter((e) => e.tabIndex >= 0).length);
  check('RU-8: the list is one Tab stop', stops === 1, String(stops));
  await page.keyboard.press('ArrowUp');
  check('RU-8: ArrowUp moves to the line above and selects it', await page.evaluate(() => document.activeElement.dataset.ch === '0' && document.activeElement.getAttribute('aria-selected') === 'true'));

  // RU-17: the switch of the cards per channel stands with the multi controls; the meter's tooltip has the live value
  const { setMode } = await import('./ui.mjs');
  await setMode(page, 'fixed');
  check('RU-17: no switch next to the controls while the mode is not "many signals"', await page.isHidden('#per-channel-field'));
  await setMode(page, 'multi');
  check('RU-17: in the many-signals mode the switch is in the toolbar of the text', await page.isVisible('#per-channel-field'));
  // the cards per channel are on by default (T39.x): switch off first, so that both directions of the one switch are checked
  await page.uncheck('#per-channel-quick');
  check('RU-17: it is the one switch of the settings (stored off, the settings checkbox follows)', (await page.evaluate(() => localStorage.getItem('cw.per_channel_cards'))) === '0' && !(await page.isChecked('#per-channel-check')));
  await page.check('#per-channel-quick');
  check('RU-17: it is the one switch of the settings (stored on, the settings checkbox follows)', (await page.evaluate(() => localStorage.getItem('cw.per_channel_cards'))) === '1' && (await page.isChecked('#per-channel-check')));
  await page.uncheck('#per-channel-quick');
  await setMode(page, 'fixed');
  const tip = await page.getAttribute('#level-meter', 'title');
  check('RU-17: the tooltip of the meter has the live value', /\((-?\d+|--) dBFS\)$/.test(tip), tip);

  // RU-9: an overload stays visible when the bar has dropped the meter
  // The bar drops the meter at a width that depends on the system font (decision of 2026-12-03, way (c)): in the fonts of
  // Linux at 900 px without a callsign. The narrower Windows font keeps the meter there at every width from 760 px; with a callsign
  // the bar drops it at 920 px (testdata/ui/bar-vectors-windows.json, `en|SP9XYZ/QRP|cw|-|clip|920`).
  const windows = process.platform === 'win32';
  const { openSettings, closeSettings } = await import('./ui.mjs');
  const setCall = async (v) => {
    await openSettings(page, 'mycall');
    await page.fill('#my-call-input', v);
    await page.dispatchEvent('#my-call-input', 'change');
    await closeSettings(page);
  };
  if (windows) await setCall('SP9XYZ/QRP');
  await page.setViewportSize({ width: windows ? 920 : 900, height: 700 });
  await page.evaluate(() => { document.querySelector('.topbar').classList.add('fit-no-meter'); window.__cw.clipUntil = performance.now() + 5000; });
  await page.waitForTimeout(150);
  const ov = await page.evaluate(() => { const e = document.getElementById('clip-indicator'); const r = e.getBoundingClientRect(); const cs = getComputedStyle(e); const sp = document.getElementById('speed-readout').getBoundingClientRect(); return { hidden: e.hidden, w: r.width, h: r.height, left: r.left, speedRight: sp.right, speedW: sp.width, display: cs.display, meter: getComputedStyle(document.getElementById('level-meter')).display, text: e.textContent }; });
  check('RU-9: the overload word is shown without the meter, on a backing, and the meter and the number are gone', !ov.hidden && ov.w > 20 && ov.h > 10 && ov.meter === 'none', JSON.stringify(ov));
  // RU5-10, RU6-10: the word hangs under the right end of the speed read-out (the program's place), not at the left edge of the bar
  check('RU5-10: the overload word stands under the right end of the speed read-out', ov.speedW === 0 || Math.abs(ov.left - ov.speedRight) <= 2, JSON.stringify(ov));
  await page.evaluate(() => { document.querySelector('.topbar').classList.remove('fit-no-meter'); window.__cw.clipUntil = 0; });
  if (windows) await setCall('');

  // PC-4: in RTTY a paragraph of nothing but "?" is not drawn, one with a letter is
  const noise = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    tr.setHideNoise(true);
    tr.startParagraph({ channel: 7, t_start: 900, clock: '12:00:00' });
    for (const [i, ch] of ['?', '?', '?'].entries()) tr.addChar({ channel: 7, time_s: 900 + i * 0.2, text: ch, conf: 0.05 });
    const row = tr.rows[tr.rows.length - 1];
    const hiddenNoise = getComputedStyle(row.el).display === 'none';
    tr.addChar({ channel: 7, time_s: 901, text: 'G', conf: 0.9 });
    const shownLetter = getComputedStyle(row.el).display !== 'none';
    tr.setHideNoise(false);
    return { hiddenNoise, shownLetter, textKept: row.text };
  });
  check('PC-4: a paragraph of only "?" is not drawn in RTTY, a letter brings it back, the text is kept', noise.hiddenNoise && noise.shownLetter && noise.textKept === '???G', JSON.stringify(noise));
  // RU6-11: one or two characters of a low MEAN confidence are noise (`UV` with one sure character), two sure ones are a word
  const noise2 = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    tr.setHideNoise(true);
    const para = (ch, t0, chars) => {
      tr.startParagraph({ channel: ch, t_start: t0, clock: '12:01:00' });
      for (const [i, [text, conf]] of chars.entries()) tr.addChar({ channel: ch, time_s: t0 + i * 0.2, text, conf });
      return getComputedStyle(tr.rows[tr.rows.length - 1].el).display === 'none';
    };
    const out = { uv: para(8, 950, [['U', 0.9], ['V', 0.3]]), ok: para(9, 960, [['O', 0.9], ['K', 0.95]]), three: para(10, 970, [['U', 0.3], ['V', 0.3], ['F', 0.3]]) };
    tr.setHideNoise(false);
    return out;
  });
  check('RU6-11: "UV" with one sure character is hidden as noise, "OK" with two sure ones and three doubtful characters are shown', noise2.uv && !noise2.ok && !noise2.three, JSON.stringify(noise2));
  // PD-7: the list of the stations worked has as many rows as the program's (15)
  const worked = await page.evaluate(() => { const ul = document.getElementById('dx-worked'); const cs = getComputedStyle(ul); return [cs.maxHeight, getComputedStyle(document.documentElement).getPropertyValue('--row-h')]; });
  check('PD-7: the list of the stations worked shows up to 15 rows', parseFloat(worked[0]) >= 15 * 17.5, JSON.stringify(worked));
  // PL-2: nothing measured, no speed in the bar ("--", not the starting 20 WPM); a signal in the window gives the speed
  const off = await t.open({ width: 1200, height: 700, lang: 'en' });
  await off.feed('contest', { config: { mode: 'fixed', freq_hz: 1200 } });
  const offWpm = await off.textContent('#wpm-readout');
  check('PL-2: a signal outside the window leaves the speed empty ("--")', offWpm === '--', offWpm);
  await off.context().close();
  const on = await t.open({ width: 1200, height: 700, lang: 'en' });
  await on.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  await on.waitForFunction(() => /^\d+$/.test(document.getElementById('wpm-readout').textContent), null, { timeout: 5000 }).catch(() => {});
  const onWpm = await on.textContent('#wpm-readout');
  check('PL-2: a signal in the window gives a number after a few characters', /^\d+$/.test(onWpm), onWpm);
  // T67.33f: the station that is listened to has no speed yet: "--", not the speed of another station
  const bar = async (list) => {
    await on.evaluate((json) => window.__cwTest.channelsJson(json), JSON.stringify(list));
    await on.waitForTimeout(400);
    return on.textContent('#wpm-readout');
  };
  const beside = { channel: 91, freq_hz: 900, wpm: 31 };
  const without = await bar([{ channel: 90, freq_hz: 600, wpm: null }, beside]);
  const withOwn = await bar([{ channel: 90, freq_hz: 600, wpm: 22 }, beside]);
  check('T67.33f: a station without a speed does not show the one of another station', without === '--' && withOwn === '22', `${without} ${withOwn}`);
  await on.context().close();
  // PL-7: "I have no callsign (listening only)" quiets the prompt of the bar and the hint of the card
  await page.evaluate(() => { localStorage.setItem('cw.mycall', ''); });
  const before = await page.evaluate(() => ({ colour: getComputedStyle(document.getElementById('bar-call'), '::before').color, hint: !document.getElementById('exchange-call-hint').hidden }));
  await page.evaluate(() => { document.querySelector('[data-open-settings], #settings-btn')?.click(); });
  await page.evaluate(() => { const c = document.getElementById('listen-only-check'); c.checked = true; c.dispatchEvent(new Event('change')); });
  const after = await page.evaluate(() => ({ colour: getComputedStyle(document.getElementById('bar-call'), '::before').color, hint: !document.getElementById('exchange-call-hint').hidden, stored: localStorage.getItem('cw.listen_only') }));
  check('PL-7: a listener without a callsign has no warning-coloured prompt and no hint beside the card', before.hint && !after.hint && after.stored === '1' && before.colour !== after.colour, JSON.stringify({ before, after }));
  await page.evaluate(() => { const c = document.getElementById('listen-only-check'); c.checked = false; c.dispatchEvent(new Event('change')); });
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
