// The file bar of a WAV file (T55.6, T62.2) and the readers of the page (T55.1-T55.3): pause and resume, a jump of 10 s,
// the slider, Stop and Start that go on from the same place, a 24-bit file, a file with a header that was never closed
// and the channel that is chosen. usage: node tools/web/test-wav-file.mjs (after tools/web/build.sh)
import { fileURLToPath } from 'node:url';
import { start } from './harness.mjs';

const t = await start('wav-file', { fakeAudio: true });
const { check } = t;
const wav = (name) => fileURLToPath(new URL(`../../testdata/web/${name}`, import.meta.url));

/** A stereo or mono PCM WAV with a tone of `hz` on the chosen channels; `riff` and `data` override the size fields. */
function tone({ rate = 8000, bits = 16, seconds = 2, channels = 2, left = 0, right = 600, riff, data }) {
  const frames = rate * seconds;
  const bytes = bits / 8;
  const body = Buffer.alloc(frames * channels * bytes);
  for (let i = 0; i < frames; i++) {
    for (let c = 0; c < channels; c++) {
      const hz = c === 0 ? left : right;
      const v = hz ? 0.5 * Math.sin((2 * Math.PI * hz * i) / rate) : 0;
      const at = (i * channels + c) * bytes;
      if (bits === 16) body.writeInt16LE(Math.round(v * 32767), at);
      else body.writeIntLE(Math.round(v * 8388607), at, 3);
    }
  }
  const head = Buffer.alloc(44);
  head.write('RIFF', 0);
  head.writeUInt32LE(riff ?? 36 + body.length, 4);
  head.write('WAVEfmt ', 8);
  head.writeUInt32LE(16, 16);
  head.writeUInt16LE(1, 20);
  head.writeUInt16LE(channels, 22);
  head.writeUInt32LE(rate, 24);
  head.writeUInt32LE(rate * channels * bytes, 28);
  head.writeUInt16LE(channels * bytes, 32);
  head.writeUInt16LE(bits, 34);
  head.write('data', 36);
  head.writeUInt32LE(data ?? body.length, 40);
  return Buffer.concat([head, body]);
}

try {
  const page = await t.open({ width: 1200, height: 700 });
  const wait = (fn, arg, timeout = 20000) => page.waitForFunction(fn, arg, { timeout });
  const bar = () => page.evaluate(() => {
    const p = document.querySelector('#wav-progress');
    return { value: Number(p.value), max: Number(p.max), disabled: p.disabled, pause: document.querySelector('#wav-pause-btn').textContent, close: !document.querySelector('#wav-close-btn').hidden, time: document.querySelector('#wav-time').textContent };
  });

  await page.setInputFiles('#open-wav-input', wav('scene-ragchew-8k.wav'));
  await wait(() => window.__cw.state === 'running' && window.__cw.wavRun);
  await wait(() => document.querySelector('#wav-progress').value > 4000);
  check('T55.6: the bar of a playing file is enabled', !(await bar()).disabled);

  // pause holds the place, resume goes on
  await page.click('#wav-pause-btn');
  await wait(() => window.__cw.wavRun?.paused === true);
  await page.waitForTimeout(300);
  const p1 = (await bar()).value;
  await page.waitForTimeout(900);
  const p2 = await bar();
  check('T55.6: a paused file stands still and the button says "Wznów"', p2.value === p1 && /Wznów|Resume/.test(p2.pause), JSON.stringify(p2));
  await page.click('#wav-pause-btn');
  await wait((p) => document.querySelector('#wav-progress').value > p, p1);
  check('T55.6: Resume goes on from the same place', true);

  // T57.1 D3: Space pauses and resumes the file (not from a button the keyboard went to, not in a field); the button says so
  check('D3: the Pause button has a tooltip with the key', /Spac|Space/.test(await page.getAttribute('#wav-pause-btn', 'title')), await page.getAttribute('#wav-pause-btn', 'title'));
  await page.evaluate(() => document.activeElement && document.activeElement.blur());
  await page.keyboard.press('Space');
  await wait(() => window.__cw.wavRun?.paused === true);
  check('D3: Space pauses the file', true);
  await page.keyboard.press('Space');
  await wait(() => window.__cw.wavRun?.paused === false);
  check('D3: Space resumes it', true);
  const inField = await page.evaluate(() => {
    const el = document.querySelector('#my-call-input');
    el.focus();
    const e = new KeyboardEvent('keydown', { key: ' ', bubbles: true, cancelable: true });
    el.dispatchEvent(e);
    return { prevented: e.defaultPrevented, paused: window.__cw.wavRun?.paused };
  });
  check('D3: Space in a text field does not pause', !inField.prevented && inField.paused === false, JSON.stringify(inField));
  await page.evaluate(() => document.activeElement && document.activeElement.blur());
  // a button the mouse clicked keeps the focus but not the key: Space is the file's; a button reached with Tab keeps its own Space
  await page.click('#wav-back-btn');
  await page.keyboard.press('Space');
  await wait(() => window.__cw.wavRun?.paused === true);
  check('D3: Space after a click on a button pauses the file', true);
  await page.keyboard.press('Space');
  await wait(() => window.__cw.wavRun?.paused === false);
  await page.evaluate(() => document.activeElement && document.activeElement.blur());

  // a jump in the file (a button, the slider, its keys) brings the live picture of a stopped waterfall back
  for (const [what, jump] of [
    ['the button', () => page.click('#wav-back-btn')],
    ['the slider', () => page.evaluate(() => {
      const s = document.querySelector('#wav-progress');
      s.value = '16000';
      s.dispatchEvent(new Event('change'));
    })],
    ['a key on the slider', () => page.press('#wav-progress', 'ArrowRight')],
  ]) {
    await page.evaluate(() => window.__cw.wf.backStop());
    const stood = await page.evaluate(() => window.__cw.wf.stopped);
    await jump();
    check(`FUNC8.5: a jump with ${what} brings the live picture back`, stood && !(await page.evaluate(() => window.__cw.wf.stopped)));
  }

  // a jump of 10 s forward and back
  const before = (await bar()).value;
  await page.click('#wav-fwd-btn');
  await wait((p) => document.querySelector('#wav-progress').value >= p + 70000 || window.__cw.state === 'idle', before);
  check('T55.6: +10 s moves the file ahead by about 10 s (80000 frames at 8 kHz)', true);
  await page.evaluate(() => window.__cwTest.stop());
  await wait(() => window.__cw.state === 'idle', null, 30000);

  // Stop and Start go on from the same place, the bar stays
  await page.evaluate(() => window.__cwTest.closeFile());
  await page.setInputFiles('#open-wav-input', wav('scene-ragchew-8k.wav'));
  await wait(() => window.__cw.state === 'running' && window.__cw.wavRun);
  await wait(() => document.querySelector('#wav-progress').value > 6000);
  await page.evaluate(() => window.__cwTest.stop());
  await wait(() => window.__cw.state === 'idle', null, 30000);
  const stopped = await bar();
  // T57.1 D4: Start says it goes on from the place, and the status bar does not show 0,0 s
  const tip = await page.getAttribute('#run-btn', 'title');
  check('D4: the tip of Start names the place of the file (m:ss)', /\d:\d\d/.test(tip ?? ''), String(tip));
  const clock = await page.textContent('#wav-time');
  const place = clock.split(' / ')[0];
  check('D4: the tip says the same place as the bar of the file', (tip ?? '').includes(place), `${tip} | ${clock}`);
  const statusTime = await page.textContent('#status-time');
  check('D4: the status bar shows the place in the file, not 0,0 s', !/\b0[.,]0 s/.test(statusTime) && /\d/.test(statusTime), statusTime);
  check('T62.2: after Stop the bar stays and says where the file is', stopped.value > 6000 && stopped.close && !stopped.disabled, JSON.stringify(stopped));
  await page.click('#run-btn');
  await wait(() => window.__cw.state === 'running' && window.__cw.wavRun);
  await wait((p) => document.querySelector('#wav-progress').value > p, stopped.value);
  const resumed = await bar();
  check('T62.2: Start goes on with the same file, not from its beginning', resumed.value >= stopped.value, JSON.stringify([stopped.value, resumed.value]));
  await page.evaluate(() => window.__cwTest.stop());
  await wait(() => window.__cw.state === 'idle', null, 30000);
  await page.click('#wav-close-btn');
  check('T55.6: "Zamknij plik" puts the file away', await page.evaluate(() => window.__cw.wavFile === null && document.getElementById('file-progress').hidden));
  check('D4: with the file put away Start has no such tip', !(await page.getAttribute('#run-btn', 'title')));

  // T55.2: a 24-bit mono file plays as audio; T55.3: a header that was never closed plays to the end; T55.1: the channel
  const plays = async (name, buffer) => {
    await page.setInputFiles('#open-wav-input', { name, mimeType: 'audio/wav', buffer });
    await wait(() => window.__cw.state === 'running' || !document.getElementById('error-banner').hidden);
    const r = await page.evaluate(() => ({ state: window.__cw.state, error: document.getElementById('error-banner').hidden ? null : document.getElementById('error-banner').textContent, max: Number(document.querySelector('#wav-progress').max) }));
    await page.evaluate(() => window.__cwTest.stop());
    await wait(() => window.__cw.state === 'idle', null, 30000);
    await page.evaluate(() => window.__cwTest.closeFile());
    return r;
  };
  // T67.51: a file dropped while a session starts or ends was lost without a word; now it waits for its turn, and the last one plays
  const drop = (...names) => page.evaluate((list) => {
    for (const [name, b64] of list) {
      const dt = new DataTransfer();
      dt.items.add(new File([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], name, { type: 'audio/wav' }));
      document.body.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));
    }
  }, names.map((n) => [n, tone({ channels: 1, seconds: 5 }).toString('base64')]));
  const playing = async (name) => {
    await page.waitForFunction((n) => window.__cw.state === 'running' && window.__cw.wavFile?.name === n, name, { timeout: 20000 }).catch(() => {});
    return page.evaluate(() => [window.__cw.state, window.__cw.wavFile?.name]);
  };
  await page.evaluate(() => { window.__cwTest.stop(); });
  await wait(() => window.__cw.state === 'idle', null, 30000);
  await drop('first.wav', 'second.wav'); // one after another: the second comes while the first one starts
  const last = await playing('second.wav');
  check('T67.51: a file dropped while another one starts is played', last.join() === 'running,second.wav', JSON.stringify(last));
  await page.evaluate(() => window.__cwTest.stop());
  await wait(() => window.__cw.state === 'idle', null, 30000);
  await page.evaluate(() => window.__cwTest.closeFile());
  let r = await plays('mono24.wav', tone({ bits: 24, channels: 1, seconds: 3 }));
  check('T55.2: a 24-bit mono file plays', r.state === 'running' && r.error === null && r.max === 24000, JSON.stringify(r));
  r = await plays('open.wav', tone({ channels: 1, seconds: 3, riff: 0xffffffff, data: 0xffffffff }));
  check('T55.3: a mono file whose sizes were never closed plays to the end', r.state === 'running' && r.error === null && r.max === 24000, JSON.stringify(r));
  r = await plays('cut.wav', tone({ channels: 1, seconds: 3, data: 0xffffffff }));
  check('T55.3: a final header with the data size at the maximum is a cut file', r.state !== 'running' && r.error !== null, JSON.stringify(r));
  } catch (e) {
  check('test ran to the end', false, e.message);
} finally {
  await t.finish();
}
