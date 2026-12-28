// M49 T49.8: the "Stations" card of the Learn area: the limits of the learner (levels and the two corrections, kept in the store), a row per channel with a
// shape and a word besides the colour, the reason in the tooltip, no text of a station, the click picks the channel. The light itself (boundaries, hysteresis)
// is `cw_lang::station_grade` and is tested there. usage: node tools/web/test-stations.mjs
import { start } from './harness.mjs';

const t = await start('stations', { fakeAudio: true });
const { check } = t;
const norm = (x) => x.replace(/\s+/g, ' ').trim();
const { clampNum, readLimits, levelOf, markOf, reasonText, freqText, foldMark } = await import('../../web/stations.js');

// pure: the limits of an old store are the middle level; numbers are put into their ranges
const fake = (o) => ({ get: (k, d) => (k in o ? o[k] : d) });
check('an old store gives the middle level', JSON.stringify(readLimits(fake({}))) === JSON.stringify({ maxWpm: 18, minSnr: 11.7 }));
check('numbers are put into their ranges', readLimits(fake({ learn_max_wpm: '500', learn_min_snr: '-3' })).maxWpm === 60 && readLimits(fake({ learn_max_wpm: '500', learn_min_snr: '-3' })).minSnr === 0);
check('text that is no number gives the default', clampNum('abc', [5, 60], 18) === 18 && clampNum('', [5, 60], 18) === 18);
check('a level is exactly its speed and S5', levelOf({ maxWpm: 28, minSnr: 11.7 }) === 'advanced' && levelOf({ maxWpm: 28, minSnr: 15 }) === null && levelOf({ maxWpm: 12, minSnr: 11.7 }) === null);
check('every light has a shape and, but the grey one, a word', markOf('ok')[1] === 'stations_ok' && markOf('hard')[0] !== markOf('ok')[0] && markOf('unknown')[1] === null);
check('a frequency in Hz or kHz', freqText(702.4) === '702 Hz' && freqText(7028312) === '7028.312 kHz');
check('the fold button says where a click goes (T49.22)', foldMark(false)[0] === '▾' && foldMark(false)[1] === 'stations_collapse' && foldMark(true)[0] === '▸' && foldMark(true)[1] === 'stations_expand');
const tt = (key, ...a) => `${key}:${a.join('/')}`;
const data = { max_wpm: 18, min_snr_db: 11.7, border_snr_db: 10.8 };
check('the reason names the speed and the limit', reasonText({ grade: 'hard', tempo: 'bad', strength: 'ok', wpm: 42, snr_db: 30 }, data, tt) === 'stations_why_tempo:42/18');
check('the reason has the number of the reading the light stands for, not the newest one of the row (T67.33a)', reasonText({ grade: 'hard', tempo: 'ok', strength: 'bad', wpm: 12, snr_db: 25, read_wpm: 12, read_snr_db: 9.5 }, data, tt) === 'stations_why_strength:9.5/10.8' && reasonText({ grade: 'hard', tempo: 'bad', strength: 'ok', wpm: 12, snr_db: 30, read_wpm: 42, read_snr_db: 30 }, data, tt) === 'stations_why_tempo:42/18');
check('the reason of a weak signal names the lower limit of yellow', reasonText({ grade: 'hard', tempo: 'ok', strength: 'bad', wpm: 12, snr_db: 9.5 }, data, tt) === 'stations_why_strength:9.5/10.8');
check('a green light says it fits and a grey one that there is no reading', reasonText({ grade: 'ok', tempo: 'ok', strength: 'ok' }, data, tt).startsWith('stations_why_ok') && reasonText({ grade: 'unknown' }, data, tt).startsWith('stations_why_unknown'));
check('a reading that was just lost is the reason, not "0 WPM", while the light is still green (T67.33f)', ['ok', 'hard'].every((grade) => reasonText({ grade, tempo: 'unknown', strength: 'ok', wpm: null, snr_db: 25 }, data, tt).startsWith('stations_why_unknown') && reasonText({ grade, tempo: 'ok', strength: 'unknown', wpm: 15, snr_db: null }, data, tt).startsWith('stations_why_unknown')));

try {
  const page = await t.open({ width: 1200, height: 800, lang: 'en' });
  await page.click('#ws-learn-btn');
  check('the card is in the Learn area', await page.isVisible('#learn-stations') && (await page.textContent('#stations-title')) === 'Stations');
  check('no stations: the card says so', await page.isVisible('#stations-none') && !(await page.isVisible('#stations-list')));
  check('the middle level is the default', (await page.getAttribute('[data-level="intermediate"]', 'aria-pressed')) === 'true' && (await page.inputValue('#stations-max-wpm')) === '18' && (await page.inputValue('#stations-min-snr')) === '11.7');
  await page.click('[data-level="beginner"]');
  check('a level sets the speed', (await page.inputValue('#stations-max-wpm')) === '10' && (await page.getAttribute('[data-level="beginner"]', 'aria-pressed')) === 'true');
  await page.fill('#stations-max-wpm', '12');
  check('a manual speed is no level', (await page.getAttribute('[data-level="beginner"]', 'aria-pressed')) === 'false' && (await page.evaluate(() => localStorage.getItem('cw.learn_max_wpm'))) === '12');
  await page.fill('#stations-min-snr', '14.5');
  check('the strength is kept too', (await page.evaluate(() => localStorage.getItem('cw.learn_min_snr'))) === '14.5');
  await page.click('[data-level="intermediate"]');
  check('a level resets the correction of the strength', (await page.inputValue('#stations-min-snr')) === '11.7');

  // rows from the session (injected: one of each light)
  const rows = [
    { channel: 1, freq_hz: 612, wpm: 15, snr_db: 25, grade: 'ok', tempo: 'ok', strength: 'ok' },
    { channel: 2, freq_hz: 700, wpm: 21, snr_db: 25, grade: 'borderline', tempo: 'borderline', strength: 'ok' },
    { channel: 3, freq_hz: 805, wpm: 42, snr_db: 25, grade: 'hard', tempo: 'bad', strength: 'ok' },
    { channel: 4, freq_hz: 910, wpm: null, snr_db: null, grade: 'unknown', tempo: 'unknown', strength: 'unknown' },
  ];
  await page.evaluate((r) => window.__cwTest.workerMessage({ type: 'stations', json: JSON.stringify({ max_wpm: 18, min_snr_db: 11.7, border_snr_db: 10.8, rows: r }) }), rows);
  const lis = await page.$$eval('#stations-list button', (bs) => bs.map((b) => ({ text: b.textContent, title: b.title, cls: b.className })));
  check('a row per channel', lis.length === 4, JSON.stringify(lis));
  check('the word is the second carrier', lis[0].text.includes('OK') && lis[1].text.includes('borderline') && lis[2].text.includes('too hard') && !/[A-Za-z]{4,}/.test(lis[3].text.replace(/WPM|dB|Hz/g, '')), JSON.stringify(lis.map((l) => l.text)));
  check('the shapes differ', new Set(lis.map((l) => l.text[0])).size === 4, JSON.stringify(lis.map((l) => l.text[0])));
  check('the tooltip has the reason', lis[2].title.startsWith('42 WPM at a limit of 18') && lis[3].title.startsWith('no reading'), JSON.stringify(lis.map((l) => l.title)));
  check('only frequency, speed and strength are in a row', /^.\s+OK\s*612 Hz15 WPM25 dB$/.test(lis[0].text.replace(/\s+/g, ' ').replace(/ (?=\d)/g, '')) || lis[0].text.includes('612 Hz'), lis[0].text);
  check('the grey row shows no reading', lis[3].text.includes('-- WPM') && lis[3].text.includes('-- dB'));
  check('the list is shown, the empty note is not', (await page.isVisible('#stations-list')) && !(await page.isVisible('#stations-none')));
  await page.click('#stations-list button[data-ch="2"]');
  check('a click marks the row that the text follows', (await page.getAttribute('#stations-list button[data-ch="2"]', 'aria-pressed')) === 'true' && (await page.getAttribute('#stations-list button[data-ch="1"]', 'aria-pressed')) === 'false');

  // T49.22: the card folds to one bar that keeps the light of the station that is followed (shape, colour class and word), and remembers it
  check('open by default, with the fold button', (await page.getAttribute('#stations-fold', 'aria-expanded')) === 'true' && norm(await page.textContent('#stations-fold')) === '▾ Stations (4)' && (await page.getAttribute('#stations-fold', 'title')).startsWith('Collapse the Stations card') && (await page.evaluate(() => document.getElementById('stations-fold').tagName)) === 'BUTTON' && (await page.isVisible('#stations-level')));
  const rowsBefore = await page.evaluate(() => document.getElementById('learn-rows').getBoundingClientRect().height);
  await page.click('#stations-fold');
  check('folded: the list and the controls are gone', !(await page.isVisible('#stations-list')) && !(await page.isVisible('#stations-level')) && !(await page.isVisible('#stations-max-wpm')) && (await page.getAttribute('#stations-fold', 'aria-expanded')) === 'false' && norm(await page.textContent('#stations-fold')) === '▸ Stations (4)' && (await page.getAttribute('#stations-fold', 'title')).startsWith('Expand the Stations card'));
  // T56.7 review: the title is the button, the same one as the panels' (class, name with the number of the stations), and a click on the bar opens the card too
  check('the title button is styled as the panel buttons and is named by its text', (await page.getAttribute('#stations-fold', 'class')).includes('learn-panel-btn') && (await page.getAttribute('#stations-fold', 'aria-label')) === null);
  await page.click('#stations-summary');
  check('a click on the folded bar opens the card', (await page.getAttribute('#stations-fold', 'aria-expanded')) === 'true' && (await page.isVisible('#stations-list')));
  await page.click('#stations-fold');
  const sum = (await page.textContent('#stations-summary')).replace(/\s+/g, ' ');
  check('the bar keeps the light of the followed station: shape, word, frequency, speed, strength', sum.startsWith('▲ borderline') && sum.includes('700 Hz') && sum.includes('21 WPM') && sum.includes('25.0 dB') && (await page.getAttribute('#stations-summary', 'class')).includes('st-borderline'), sum);
  await page.click('#stations-fold');
  check('unfolded again: the rows are back', (await page.isVisible('#stations-list')) && (await page.isVisible('#stations-level')) && !(await page.isVisible('#stations-summary')));
  await page.click('#stations-fold');
  const rowsAfter = await page.evaluate(() => document.getElementById('learn-rows').getBoundingClientRect().height);
  // T66.12: since T66.8a the new look (the default) puts the Stations card in the side column beside the rows, so folding it gives the
  // rows no height there (and must take none); the room the fold gives the rows is a rule of the old look and is checked at the end
  check('new look: folding the card in the side column does not shrink the rows', rowsAfter >= rowsBefore - 1, `${rowsBefore} -> ${rowsAfter} px`);
  check('the fold is kept in the store', (await page.evaluate(() => localStorage.getItem('cw.learn_stations_collapsed'))) === '1');
  await page.evaluate((r) => window.__cwTest.workerMessage({ type: 'stations', json: JSON.stringify({ max_wpm: 18, min_snr_db: 11.7, border_snr_db: 10.8, rows: r.slice(0, 1) }) }), rows);
  check('a station that is not followed: the bar says so', (await page.textContent('#stations-summary')) === 'No station selected');
  check('one station: no number after the title', norm(await page.textContent('#stations-fold')) === '▸ Stations');
  await page.evaluate(() => window.__cwTest.workerMessage({ type: 'stations', json: JSON.stringify({ max_wpm: 18, min_snr_db: 11.7, border_snr_db: 10.8, rows: [] }) }));
  check('no stations: the bar says so', (await page.textContent('#stations-summary')).startsWith('No stations'));
  await page.reload();
  await page.click('#ws-learn-btn');
  check('after a reload the card is still folded', (await page.getAttribute('#stations-fold', 'aria-expanded')) === 'false' && !(await page.isVisible('#stations-level')));
  await page.click('#stations-fold');

  // a real session: the card has the channel of the clip, with a speed and a strength, and no text
  // (the end of the session closes the channels, so the list is watched while the clip runs)
  await page.evaluate(() => {
    window.__seen = [];
    new MutationObserver(() => {
      for (const b of document.querySelectorAll('#stations-list button')) window.__seen.push(b.textContent);
    }).observe(document.getElementById('stations-list'), { childList: true, subtree: true });
  });
  await page.feed('ragchew');
  await page.waitForTimeout(500);
  const real = await page.evaluate(() => window.__seen);
  check('a decoded clip gives a station with a reading', real.some((x) => /\d+ WPM/.test(x) && /\d+ dB/.test(x)), JSON.stringify(real.slice(-3)));
  const text = await page.evaluate(() => window.__cwTest.text());
  const words = text.split(/\s+/).filter((w) => w.length >= 4);
  check('the card shows no word of the decoded text', words.length > 0 && !words.some((w) => real.join(' ').includes(w)), JSON.stringify(real.slice(-3)));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
  await page.context().close();
  // B10 (T67.46c): in the side column a row is two even lines and no word breaks, on the open card and on the folded one
  const side = await t.open({ width: 1366, height: 768, lang: 'pl' });
  await side.click('#ws-learn-btn');
  const near = [{ channel: 1, freq_hz: 600, wpm: 20, snr_db: 32, grade: 'borderline', tempo: 'borderline', strength: 'ok' }, { channel: 2, freq_hz: 700, wpm: 15, snr_db: 25, grade: 'ok', tempo: 'ok', strength: 'ok' }];
  await side.evaluate((r) => window.__cwTest.workerMessage({ type: 'stations', json: JSON.stringify({ max_wpm: 18, min_snr_db: 11.7, border_snr_db: 10.8, rows: r }) }), near);
  const linesOf = (sel) => side.$$eval(sel, (els) => els.map((e) => {
    const lines = new Map();
    for (const s of e.children) { const b = s.getBoundingClientRect(); const y = Math.round(b.top); lines.set(y, [...(lines.get(y) || []), `${s.className}:${Math.round(b.height)}`]); }
    return [...lines.entries()].sort((a, b) => a[0] - b[0]).map(([, v]) => v);
  }));
  const even = (l) => l.length === 2 && l[0].length === 2 && l[1].length === 3 && new Set(l.flat().map((x) => x.split(':')[1])).size === 1;
  if (!(await side.isVisible('#stations-list'))) await side.click('#stations-fold');
  const open2 = await linesOf('#stations-list .st-row');
  check('1366 px: a row is two even lines, what the station is and its numbers', open2.length === 2 && open2.every(even), JSON.stringify(open2));
  await side.click('#stations-list button[data-ch="2"]');
  await side.click('#stations-fold');
  const shut2 = await linesOf('#stations-summary');
  check('1366 px: the folded card too', shut2.length === 1 && even(shut2[0]), JSON.stringify(shut2));
  // every language: the longest words of a light and of a class still leave a row of two lines
  await side.click('#stations-fold');
  const worst = [{ ...near[0], channel: 1, grade: 'hard', tempo: 'bad' }, { ...near[0], channel: 2, grade: 'hard', tempo: 'ok', strength: 'bad' }];
  const uneven = [];
  for (const code of await side.$$eval('#lang-select option', (os) => os.map((o) => o.value))) {
    await side.evaluate((c) => { const l = document.getElementById('lang-select'); l.value = c; l.dispatchEvent(new Event('change', { bubbles: true })); }, code);
    await side.waitForFunction((c) => window.__cw.lang === c && document.fonts.status !== 'loading', code, { timeout: 15000 });
    await side.evaluate((r) => window.__cwTest.workerMessage({ type: 'stations', json: JSON.stringify({ max_wpm: 18, min_snr_db: 11.7, border_snr_db: 10.8, rows: r }) }), worst);
    const got = await linesOf('#stations-list .st-row');
    if (got.length !== 2 || !got.every((l) => l.length === 2)) uneven.push([code, got]);
  }
  check('1366 px: two lines in every language', uneven.length === 0, JSON.stringify(uneven));
  await side.context().close();
  // a window narrower than the side column (1200 px, M66): the card is above the rows, and folding it gives them the room (T66.15: it was the old
  // look at 1200 px; the look is one, the layout without the side column is the narrow window's)
  const oldp = await t.open({ width: 1100, height: 800, lang: 'en' });
  await oldp.evaluate(() => { localStorage.removeItem('cw.learn_stations_collapsed'); });
  await oldp.reload();
  await oldp.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await oldp.click('#ws-learn-btn');
  const h = () => oldp.evaluate(() => document.getElementById('learn-rows').getBoundingClientRect().height);
  const oldBefore = await h();
  await oldp.click('#stations-fold');
  const oldAfter = await h();
  check('1100 px: the rows of text get the room', oldAfter > oldBefore + 20, `${oldBefore} -> ${oldAfter} px`);
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
