// Receiver regression: use the real file picker, decode ITA2 and round-trip a live recording.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import { readWav, wavBuffer } from './lib.mjs';
import { start } from './harness.mjs';
import { setMode, withSettings, openSettings, closeSettings } from './ui.mjs';

const t = await start('receiver', { fakeAudio: true });

// `noise`: the seed of a noise 9 dB above the signal, so that some letters are read wrong (the same ones in every run)
function rttyFixture({ message = 'CQ TEST DE W1AW W1AW K', noise = 0 } = {}) {
  const rate = 8000;
  // ITA2 (SPEC 17.2): letters, and the digits of the figures shift
  const letters = { ' ': 4, A: 3, B: 25, C: 14, D: 9, E: 1, F: 13, G: 26, H: 20, I: 6, J: 11, K: 15, L: 18, M: 28, N: 12, O: 24, P: 22, Q: 23, R: 10, S: 5, T: 16, U: 7, V: 30, W: 19, X: 29, Y: 21, Z: 17 };
  const digits = { 1: 23, 2: 19, 3: 1, 4: 10, 5: 16, 6: 21, 7: 7, 8: 6, 9: 24, 0: 22 };
  const states = [];
  let phase = 0;
  let next = 0;
  const tone = (mark, bits) => {
    next += bits * rate / 45.45;
    const step = 2 * Math.PI * (mark ? 2125 : 2295) / rate;
    while (states.length < Math.round(next)) {
      states.push(0.65 * Math.sin(phase));
      phase += step;
    }
  };
  const character = (code) => {
    tone(false, 1);
    for (let bit = 0; bit < 5; bit++) tone((code & (1 << bit)) !== 0, 1);
    tone(true, 1.5);
  };
  tone(true, 20);
  character(31);
  let figures = false;
  for (const ch of message) {
    const isDigit = ch in digits;
    if (isDigit && !figures) character(27);
    if (!isDigit && figures && ch !== ' ') character(31);
    if (ch === ' ') figures = false; // the receiver unshifts on space (USOS)
    else figures = isDigit;
    character(isDigit ? digits[ch] : letters[ch]);
  }
  tone(true, 20);
  if (noise > 0) {
    let seed = noise;
    const uniform = () => (seed = (seed * 48271) % 2147483647) / 2147483647;
    const sigma = 0.65 * Math.SQRT1_2 * Math.sqrt(10 ** 0.9 * (rate / 2) / 2500);
    for (let i = 0; i < states.length; i++) {
      const normal = Math.sqrt(-2 * Math.log(uniform())) * Math.cos(2 * Math.PI * uniform());
      states[i] = 0.12 * (states[i] + sigma * normal);
    }
  }
  return { message, buffer: wavBuffer(states, rate) };
}

try {
  // U3: RTTY keeps the side panel and the callsign card (they hold the data of the RTTY text, W4);
  // a change of receiver puts a line between the texts instead of mixing them
  {
    const wide = await t.open({ width: 1200, height: 700 });
    await wide.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
    const first = await wide.evaluate(() => window.__cw.transcript.rows.length);
    await wide.click('[data-ws="contest"]');
    await wide.click('#mode-rtty-btn');
    t.check('U3: in RTTY the side panel and the callsign card stay', (await wide.isVisible('#side')) && (await wide.isVisible('#calls-card')));
    t.check('U3: and the notes of the CW page are gone (the cards take the RTTY text now)', (await wide.$('#side-rtty-note')) === null && (await wide.$('#calls-rtty-note')) === null);
    await wide.feed('cq', {});
    const info = await wide.evaluate(() => ({ lines: [...document.querySelectorAll('#decoded-text .divider-line')].map((e) => e.textContent), text: window.__cw.transcript.plainText(), rows: window.__cw.transcript.rows.length }));
    t.check('U3: a line between the CW and the RTTY text names the receiver and the time', info.lines.length === 1 && /^— odbiornik: RTTY · \d\d:\d\d:\d\d —$/.test(info.lines[0]) && first > 0, JSON.stringify(info.lines));
    t.check('U3: the line is in the copy, after the CW text, and nothing was cleared', info.text.split('\n').findIndex((l) => l.includes('odbiornik: RTTY')) === first && info.rows >= first, `${first} ${info.text}`);
    await wide.click('#mode-one-btn');
    await wide.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
    t.check('U3: and back to CW another one', (await wide.$$('#decoded-text .divider-line')).length === 2);
    t.check('U3: no page errors', wide.errors.length === 0, wide.errors.join('|'));
    await wide.context().close();
  }
  const page = await t.open({ width: 375, height: 800, lang: 'en', search: '?nosw=1&nosimd=1' });
  const neuralModelRequests = [];
  page.context().on('request', (request) => {
    if (/model(-stream)?\.onnx$/.test(request.url())) neuralModelRequests.push(request.url());
  });

  await setMode(page, 'multi');
  await page.evaluate(() => window.__cwTest.inject([
    { type: 'opened', channel: 0, freq_hz: 600 },
    { type: 'paragraph', channel: 0, t_start: 0, clock: '12:00:00' },
    { type: 'opened', channel: 1, freq_hz: 700 },
    { type: 'paragraph', channel: 1, t_start: 0, clock: '12:00:00' },
  ]));
  await page.selectOption('#channel-select', '1');
  assert.equal(await page.locator('#decoded-text .row:visible').count(), 1);
  assert.match(await page.locator('#decoded-text .row:visible').textContent(), /700 Hz/);
  await withSettings(page, 'text', async () => {
    await page.uncheck('#text-time');
    await page.fill('#text-size', '28');
  });
  assert.equal(await page.locator('#decoded-text .time:visible').count(), 0);
  assert.equal(await page.locator('#decoded-text').evaluate((el) => getComputedStyle(el).fontSize), '28px');
  await page.selectOption('#channel-select', '');
  assert.equal(await page.locator('#decoded-text .row:visible').count(), 2);
  await page.click('#clear-btn');
  t.check('multi-channel focus and text display preferences', true);

  await page.click('#mode-rtty-btn');
  assert.equal(await page.getAttribute('#mode-rtty-btn', 'aria-pressed'), 'true');
  await withSettings(page, 'decoder', async () => {
    assert.equal(await page.textContent('#rtty-tones'), 'Mark 2125 Hz · Space 2295 Hz');
    await page.check('#rtty-reverse');
    assert.equal(await page.textContent('#rtty-tones'), 'Mark 2295 Hz · Space 2125 Hz');
    assert.equal(await page.textContent('#status-model'), '45.45 Bd · 170 Hz · REV · Mark 2295 Hz'); // I13 (English: decimal point)
    await page.uncheck('#rtty-reverse');
    assert.equal(await page.textContent('#status-model'), '45.45 Bd · 170 Hz · NOR · Mark 2125 Hz');
  });
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 375);
  t.check('RTTY tuning polarity and mobile width', true);

  await page.locator('#open-wav-input').setInputFiles({ name: 'bad.wav', mimeType: 'audio/wav', buffer: Buffer.from('invalid') });
  await page.locator('#error-banner').waitFor({ state: 'visible' });
  assert.match(await page.textContent('#error-banner'), /Cannot open bad\.wav/);

  const { message, buffer } = rttyFixture();
  const rttyFile = { name: 'rtty.wav', mimeType: 'audio/wav', buffer };
  await page.locator('#open-wav-input').setInputFiles(rttyFile); // a file plays at once (P1)
  await page.waitForFunction(() => window.__cw.state === 'running');
  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'idle');
  assert.ok(await page.evaluate(() => Number(document.querySelector('#wav-progress').value) < Number(document.querySelector('#wav-progress').max)));
  await page.click('#clear-btn');
  await page.locator('#open-wav-input').setInputFiles(rttyFile);
  await page.waitForFunction(() => window.__cw.state === 'running');
  await page.waitForFunction(() => window.__cw.state === 'idle');
  assert.ok((await page.textContent('#decoded-text')).includes(message));
  // W4: the chips and the cards read the RTTY text as the CW text
  await page.waitForFunction(() => [...document.querySelectorAll('#calls-list .chip-call')].some((c) => c.textContent === 'W1AW'));
  t.check('W4: the callsign of the RTTY text is a chip', true);
  assert.ok(await page.evaluate(() => (() => { const p = document.querySelector('#wav-progress'); return p.max - p.value < Number(p.step); })()));
  assert.deepEqual(neuralModelRequests, []);
  t.check('RTTY WAV validity, playback, cancellation and restart without neural assets', true);

  // T69.2: off by default; switched on, the text of a transmission is corrected after its end, in the row where it was read
  {
    const play = async (fixture) => {
      await page.click('#clear-btn');
      await page.locator('#open-wav-input').setInputFiles({ name: 'rtty.wav', mimeType: 'audio/wav', buffer: fixture.buffer });
      await page.waitForFunction(() => window.__cw.state === 'running');
      await page.waitForFunction(() => window.__cw.state === 'idle');
      return page.evaluate(() => ({
        text: window.__cw.transcript.rows.map((r) => r.text).join('|'),
        revised: [...document.querySelectorAll('#decoded-text .rev')].map((e) => ({ text: e.textContent, tip: e.title })),
      }));
    };
    const spoiled = rttyFixture({ noise: 1010 });
    const live = await play(spoiled);
    t.check('T69.2: the context of RTTY is off by default: the text stays as it was read', live.text !== '' && !live.text.includes('CQ TEST DE W1AW') && live.revised.length === 0, JSON.stringify(live));
    await withSettings(page, 'decoder', async () => {
      assert.equal(await page.isChecked('#rtty-context'), false);
      await page.check('#rtty-context');
    });
    const corrected = await play(spoiled);
    t.check('T69.2: switched on, the wrong letters are corrected and marked, with the first reading in the tooltip', corrected.text.startsWith('CQ TEST DE W1AW') && corrected.revised.length > 0 && corrected.revised.every((r) => /^revised fragment: \S/.test(r.tip)), JSON.stringify(corrected));
    const right = await play({ buffer });
    t.check('T69.2: a text that was read right is not touched', right.text === message && right.revised.length === 0, JSON.stringify(right));
    const profiles = await page.evaluate(() => {
      const cw = window.__cw;
      const was = [cw.ws, cw.contest];
      const of = (ws, contest) => {
        cw.ws = ws;
        cw.contest = contest;
        return window.__cwTest.config().context.profile;
      };
      const out = [of('contest', ''), of('contest', 'spdx'), of('contest', 'arrl-rtty-ru'), of('dx', 'arrl-rtty-ru')];
      [cw.ws, cw.contest] = was;
      return out;
    });
    t.check('T69.2: the exchange counts only in the Contest area with an RTTY contest chosen', profiles[0] === 'General' && profiles[1] === 'General' && Boolean(profiles[2].Contest) && profiles[3] === 'General', JSON.stringify(profiles));
    t.check('T69.2: the choice is remembered', (await page.evaluate(() => localStorage.getItem('cw.rtty-context'))) === '1');
    // the language model cannot be read: the session starts, the chips keep the marks of the book, the choice stays stored
    const other = await t.open({ width: 1000, height: 800, lang: 'en', search: '?nosw=1&nosimd=1' });
    await other.context().route(/lm-v1\.json/, (route) => route.abort());
    await other.click('#mode-rtty-btn');
    await withSettings(other, 'decoder', async () => other.check('#rtty-context'));
    await other.locator('#open-wav-input').setInputFiles({ name: 'rtty.wav', mimeType: 'audio/wav', buffer });
    await other.waitForFunction(() => window.__cw.state === 'running');
    await other.waitForFunction(() => window.__cw.state === 'idle');
    await other.waitForFunction(() => document.querySelector('#calls-list .chip-call'));
    const failed = await other.evaluate(() => ({ text: window.__cw.transcript.rows.map((r) => r.text).join('|'), chips: document.querySelector('#calls-list').textContent, on: document.querySelector('#rtty-context').checked, stored: localStorage.getItem('cw.rtty-context'), error: document.querySelector('#error-banner').textContent }));
    t.check('T69.2: without the language model the text is read as before, the chips keep their marks and the banner says why', failed.text === message && failed.chips.includes('✓') && !failed.on && failed.stored === '1' && failed.error.includes('The RTTY text will not be corrected'), JSON.stringify(failed));
    await other.context().close();
    await withSettings(page, 'decoder', async () => page.uncheck('#rtty-context'));
    assert.deepEqual(neuralModelRequests, []);
  }

  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'running');
  await page.click('#record-btn');
  await page.waitForFunction(() => window.__cw.recording?.bytes > 4096);
  const [download] = await Promise.all([page.waitForEvent('download'), page.click('#run-btn')]);
  assert.match(download.suggestedFilename(), /\.wav$/);
  const captured = readWav(await fs.readFile(await download.path()));
  assert.equal(captured.rate, 48000);
  assert.ok(captured.samples.length > 2048);
  await page.waitForFunction(() => window.__cw.state === 'idle');
  assert.deepEqual(page.errors, []);
  t.check('stopping capture saves a mono PCM WAV download', true);
} catch (err) {
  t.check('test ran to the end', false, String(err.stack || err));
}
await t.finish();
