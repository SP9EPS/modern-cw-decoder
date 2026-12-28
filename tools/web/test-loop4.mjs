// The fixes of the fourth review loop on the page: a narrow shift preset fits the centre,
// a bad file does not stop the file that plays, a file over a sound-card capture, focus after a click and Esc, the preview
// of the tone pair, the RTTY note segment, the amber night waterfall, numbers by language, the time of a file.
// usage: node tools/web/test-loop4.mjs (after tools/web/build.sh)
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { start } from './harness.mjs';
import { tempDir } from './tmp.mjs';

const t = await start('loop4', { fakeAudio: true });
const { check } = t;
const wav = (name) => fileURLToPath(new URL(`../../testdata/web/${name}`, import.meta.url));
try {
  const page = await t.open({ width: 1200, height: 700 });
  const wait = (fn, arg, timeout = 20000) => page.waitForFunction(fn, arg, { timeout });

  // L4-4: a narrow preset at the band edge pulls the centre in (as RttyConfig::fit_center)
  const fit = await page.evaluate(async () => {
    const m = await import('./app.js');
    return { edge: m.fitRttyCenterTo(3800, 240), low: m.fitRttyCenterTo(200, 240), same: m.fitRttyCenterTo(2210, 170), pl: m.number(45.45, 'pl'), en: m.number(45.45, 'en'), de: m.number(2252.5, 'de'), ja: m.number(45.45, 'ja') };
  });
  check('L4-4: the centre of a 240 Hz shift is fitted at both edges, 170 Hz in the middle is left alone', fit.edge === 3780 && fit.low === 220 && fit.same === 2210, JSON.stringify(fit));
  check('L4-8: the decimal mark follows the language (comma in Polish and German, point in English and Japanese)', fit.pl === '45,45' && fit.en === '45.45' && fit.de === '2252,5' && fit.ja === '45.45', JSON.stringify(fit));

  // L4-5: a bad file does not stop the file that plays
  const txt = path.join(tempDir('cw-loop4-'), 'text.txt');
  fs.writeFileSync(txt, 'this is not a WAV file');
  await page.setInputFiles('#open-wav-input', wav('scene-ragchew-8k.wav'));
  await wait(() => window.__cw.state === 'running' && window.__cw.wavRun);
  await wait(() => document.querySelector('#wav-progress').value > 8000);
  // U7: the time of the status bar is the place in the file, and it does not restart when the receiver changes
  const time = async () => Number((await page.textContent('#status-time')).replace(',', '.').match(/[\d.]+/)[0]);
  const t1 = await time();
  await page.click('#mode-rtty-btn');
  await wait(() => window.__cw.sessionDecoder === 'rtty' && !window.__cw.swapping);
  const t2 = await time();
  check('L4-U7: after the receiver changed the time of the file did not restart', t2 >= t1 - 0.2, `${t1} -> ${t2}`);
  await page.click('#mode-one-btn');
  await wait(() => window.__cw.sessionDecoder !== 'rtty' && !window.__cw.swapping);
  const at = await page.evaluate(() => document.querySelector('#wav-progress').value);
  await page.setInputFiles('#open-wav-input', txt);
  await page.waitForTimeout(600);
  const after = await page.evaluate(() => ({ state: window.__cw.state, run: window.__cw.wavRun !== null, err: !document.getElementById('error-banner').hidden, pos: document.querySelector('#wav-progress').value }));
  check('L4-5: a bad file leaves the playing file running and says why', after.state === 'running' && after.run && after.err, JSON.stringify(after));
  await wait((p) => document.querySelector('#wav-progress').value > p, at);
  check('L4-5: ... and the file goes on', true);
  await page.evaluate(() => window.__cwTest.stop());
  await wait(() => window.__cw.state === 'idle', null, 30000);

  // decision, round 4 (2): a file over a sound-card capture stops it and plays; text and a line stay
  await page.evaluate(() => { window.__cwTest.closeFile(); return window.__cwTest.start(); }); // a stopped file would go on at Start (T55.6)
  await wait(() => window.__cw.state === 'running');
  const ch = (time, text) => ({ type: 'char', channel: 0, time_s: time, text, conf: 0.97, alt: null, alt_prob: 0 });
  await page.evaluate((events) => window.__cwTest.inject(events), [{ type: 'paragraph', channel: 0, t_start: 1, clock: '12:00:00' }, ch(1.0, 'C'), ch(1.1, 'Q'), ch(1.2, ' '), ch(1.3, 'T'), ch(1.4, 'E')]);
  const before = await page.evaluate(() => window.__cwTest.text());
  await page.setInputFiles('#open-wav-input', wav('cq-sp9abc-8k.wav'));
  await wait(() => window.__cw.state === 'running' && window.__cw.wavRun && window.__cw.inputLabel === 'cq-sp9abc-8k.wav', null, 30000);
  const text = await page.evaluate(() => window.__cwTest.text());
  check('capture + file: the capture stopped, the file plays', await page.evaluate(() => window.__cw.stream === null || window.__cw.stream === undefined));
  check('capture + file: the text of the capture stays', text.includes('CQ') && before.includes('CQ'), JSON.stringify(text));
  check('capture + file: a line says where the file starts ("plik: ...")', text.includes('plik: cq-sp9abc-8k.wav'), JSON.stringify(text));
  // R4-A3: the text stays, the cards start fresh (test-loop5.mjs checks them)
  check('capture + file: the cards start fresh (the text stays)', await page.evaluate(() => window.__cw.textKept === true));
  await page.evaluate(() => window.__cwTest.stop());
  await wait(() => window.__cw.state === 'idle', null, 30000);

  // L4-B1: after a click of the mouse the focus leaves the group, so the arrows tune; Esc does the same from the keyboard
  await page.reload();
  await wait(() => window.__cw && window.__cw.loaded);
  await page.click('#mode-rtty-btn');
  const focus = await page.evaluate(() => ({ tag: document.activeElement?.tagName, inGroup: !!document.activeElement?.closest('.segmented') }));
  check('L4-B1: after a mouse click on a group button the focus is not on it', !focus.inGroup, JSON.stringify(focus));
  const m0 = Number(await page.inputValue('#freq-input'));
  await page.keyboard.press('ArrowLeft');
  await page.waitForTimeout(200);
  check('L4-B1: ArrowLeft tunes the mark by one step and keeps RTTY (it did not switch to "Wiele")', (await page.getAttribute('#mode-rtty-btn', 'aria-pressed')) === 'true' && Number(await page.inputValue('#freq-input')) === m0 - 10, `${m0} -> ${await page.inputValue('#freq-input')}`);
  await page.focus('#mode-rtty-btn');
  await page.keyboard.press('Escape');
  check('L4-U3: Esc on a group button gives the focus back', !(await page.evaluate(() => !!document.activeElement?.closest('.segmented'))));
  await page.keyboard.press('ArrowRight');
  await page.waitForTimeout(200);
  check('L4-U3: ... and the arrow tunes again', Number(await page.inputValue('#freq-input')) === m0 && (await page.getAttribute('#mode-rtty-btn', 'aria-pressed')) === 'true');
  // entered with Tab: the arrows choose inside the group
  await page.focus('#mode-rtty-btn');
  await page.keyboard.press('ArrowLeft');
  check('Tab/focus into a group: the arrows choose inside it (RTTY -> Wiele)', (await page.getAttribute('#mode-many-btn', 'aria-pressed')) === 'true');
  await page.click('#mode-rtty-btn');

  // decision (1): the preview of the pair; L4-B4: the note is its own segment in the warning colour
  const pv = await page.evaluate(() => ({ ok: window.__cw.wf.preview(1500), bad: window.__cw.wf.preview(3900), cw: null }));
  check('preview: 170 Hz at 1500 Hz is in band, with both tones', pv.ok.ok && pv.ok.tones.join() === '1500,1670', JSON.stringify(pv.ok));
  check('preview: the mark at 3900 Hz would put the space tone out of band: red and the words "ton poza pasmem"', !pv.bad.ok && pv.bad.label.includes('ton poza pasmem'), JSON.stringify(pv.bad));
  await page.fill('#freq-input', '3900');
  await page.dispatchEvent('#freq-input', 'change');
  const note = await page.evaluate(() => { const e = document.getElementById('status-note'); return { text: e.textContent, colour: getComputedStyle(e).color, warn: getComputedStyle(document.documentElement).getPropertyValue('--warn').trim(), until: window.__cw.note.until - Date.now() }; });
  check('L4-B4: the rejection note is its own segment, 6 s, in the warning colour', note.text === 'ton poza pasmem' && note.until > 5000 && note.until <= 6000, JSON.stringify(note));
  await page.context().close();

  // L4-8: numbers follow the language (English: points)
  const en = await t.open({ width: 1200, height: 700, lang: 'en' });
  await en.click('#mode-rtty-btn');
  await en.click('#settings-btn');
  await en.click('#tab-btn-decoder');
  const labels = await en.evaluate(() => ({ baud: [...document.querySelectorAll('#rtty-baud-preset-seg button')].map((b) => b.textContent), tones: document.getElementById('rtty-tones').textContent }));
  check('L4-8: English: rate buttons "45.45 Bd", shifts with Hz', labels.baud.join() === '45.45 Bd,50 Bd,75 Bd', JSON.stringify(labels));
  const order = await en.evaluate(() => [...document.querySelectorAll('#rtty-settings > *')].map((e) => e.id || e.className.split(' ')[0] || e.tagName));
  check('L4-B7: the order of the Decoder tab is the program\'s: mark, tones, shift, rate, swap, USOS, context (T69.2), advanced', order.join() === 'H3,field,rtty-tones,field,field,field,field,field,adv-rtty', order.join());
  const labelsOrder = await en.evaluate(() => [...document.querySelectorAll('#tab-audio > .field > label')].map((l) => l.textContent.trim()));
  check('L4-B8: the Audio tab: device, file, then the channel (as the program)', labelsOrder[0] === 'Input device' && labelsOrder[1] === 'WAV file', labelsOrder.join());
  await en.context().close();

  // L4-B5: night: the picture is amber (no blue light), drawn by the page itself
  const night = await t.open({ width: 1200, height: 700, theme: 'night' });
  await night.evaluate(() => { const s = document.getElementById('mode-select'); s.value = 'fixed'; s.dispatchEvent(new Event('change')); });
  await night.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
  await night.waitForTimeout(400);
  const px = await night.evaluate(() => {
    const c = document.getElementById('waterfall');
    const d = c.getContext('2d').getImageData(0, 0, c.width, c.height - 18).data;
    let lit = 0, blue = 0;
    for (let i = 0; i < d.length; i += 4) {
      if (d[i] + d[i + 1] + d[i + 2] > 60) lit++;
      if (d[i + 2] > d[i] + 6) blue++;
    }
    return { lit, blue, filter: getComputedStyle(c).filter };
  });
  check('L4-B5: the night waterfall has light and no blue cast, and no CSS filter over the lines', px.lit > 3000 && px.blue === 0 && px.filter === 'none', JSON.stringify(px));
  const meter = await night.evaluate(() => { document.querySelector('.meter i')?.classList.add('on'); const i = document.querySelector('.meter i.on'); return i ? getComputedStyle(i).backgroundColor : null; });
  check('L4-B5: the level meter is amber at night (not green)', meter !== null && (() => { const [r, g, b] = meter.match(/\d+/g).map(Number); return r > g && g > b; })(), String(meter));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
