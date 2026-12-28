// T67.38a (finding 2): a clear signal at another tone than the one the decoder listens at gets one line in the empty text area, after ten seconds;
// noise alone and a carrier say nothing; not in "Several" and not in RTTY; the line goes when the signal is clicked, and with the first text.
// The sound is made here and goes to the decoder as the capture would send it, faster than it would play.
// usage: node tools/web/test-elsewhere.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { setMode } from './ui.mjs';

const t = await start('elsewhere', { fakeAudio: true });
const { check } = t;
// the port of the capture node is kept for the test, and the node itself sends nothing
const KEEP_PORT = `(() => {
  const Node = window.AudioWorkletNode;
  if (!Node) return;
  window.AudioWorkletNode = class extends Node {
    constructor(context, name, options) {
      super(context, name, options);
      if (name === 'capture-processor') Object.defineProperty(this, 'port', { value: { postMessage: (m) => { if (m.port) { window.__feed = { port: m.port, seq: 0 }; m.port.onmessage = null; } } } });
    }
  };
})();`;

/** Sends `seconds` of noise with a tone at `hz` (0: none), keyed as "CQ DE TEST" at 20 WPM or steady. */
const sound = (page, seconds, hz, keyed) => page.evaluate(async ([s, f, k]) => {
  const { feed, size } = { feed: window.__feed, size: 2048 };
  const morse = '-.-. --.- / -.. . / - . ... - /'; // CQ DE TEST
  const units = [];
  for (const c of morse) {
    if (c === '.') units.push(1, 0);
    else if (c === '-') units.push(1, 1, 1, 0);
    else if (c === ' ') units.push(0, 0);
    else units.push(0, 0);
  }
  const before = window.__cw.stats.streamTime;
  let level = 0;
  const blocks = Math.floor((s * 48000) / size);
  for (let b = 0; b < blocks; b++) {
    const block = new Float32Array(2 + size); // the head: the blocks lost so far and the number of the block
    block[1] = feed.seq;
    for (let i = 0; i < size; i++) {
      const at = (feed.seq * size + i) / 48000;
      const down = f > 0 && (!k || units[Math.floor(at / 0.06) % units.length] === 1);
      level += ((down ? 0.2 : 0) - level) * 0.005;
      block[2 + i] = level * Math.sin(2 * Math.PI * f * at) + (Math.random() - 0.5) * 0.02;
    }
    feed.seq++;
    feed.port.postMessage(block.buffer, [block.buffer]);
    // the last three seconds at the speed of a sound card: the page asks and the worker answers about once a second, while sound comes
    if (b > blocks - 70) await new Promise((r) => setTimeout(r, 42));
    else if (b % 40 === 0) await new Promise((r) => setTimeout(r, 30));
  }
  // "no line" says something only when the decoder has heard all of it
  const end = performance.now() + 90000;
  while (window.__cw.stats.streamTime < before + s - 1) {
    if (performance.now() > end) throw new Error(`the decoder has heard ${window.__cw.stats.streamTime - before} of ${s} s`);
    await new Promise((r) => setTimeout(r, 50));
  }
  await new Promise((r) => setTimeout(r, 300));
}, [seconds, hz, keyed]);
const line = (page) => page.evaluate(() => { const e = document.getElementById('tone-elsewhere'); return e.hidden ? '' : e.textContent; });
const open = async (more = {}) => {
  const page = await t.open({ width: 1100, height: 700, lang: 'en', theme: 'light', init: { content: KEEP_PORT }, permissions: ['microphone'], ...more });
  await page.click('#ws-ragchew-btn');
  return page;
};
const run = async (page) => {
  await page.evaluate(() => window.__cwTest.start());
  await page.waitForFunction(() => window.__cw.state === 'running' && window.__feed, null, { timeout: 60000 });
};

try {
  const page = await open();
  await run(page);
  await sound(page, 6, 1100, true);
  check('six seconds of a station elsewhere: nothing yet', (await line(page)) === '');
  await sound(page, 8, 1100, true);
  check('after ten seconds the line names the tone', (await line(page)) === 'There is a signal at 1100 Hz. Click it on the waterfall.', await line(page));
  check('it stands in the place of "Decoded text will appear here"', await page.evaluate(() => getComputedStyle(document.getElementById('decoded-text'), '::before').content === 'none'));
  await page.shot('elsewhere.png');
  const span = (name) => page.evaluate((v) => { const s = document.getElementById('wf-span'); s.value = v; s.dispatchEvent(new Event('change')); }, name);
  await span('cw'); // 300 to 1200 Hz
  await sound(page, 3, 1100, true);
  check('the narrow picture shows the tone: it is named', (await line(page)).includes('1100'), await line(page));
  await span('full');
  await page.evaluate(() => { const f = document.getElementById('freq-input'); f.value = '1100'; f.dispatchEvent(new Event('change')); });
  await sound(page, 3, 1100, true);
  check('tuned to the signal: the line is gone', (await line(page)) === '', await line(page));
  await sound(page, 14, 1100, true);
  check('the text came and the line did not come back', (await line(page)) === '' && /CQ|TEST/.test(await page.textContent('#decoded-text')), await page.textContent('#decoded-text'));
  check('no page error', page.errors.length === 0, page.errors.join('|'));
  await page.close();

  const narrow = await open();
  await run(narrow);
  await narrow.evaluate(() => { const s = document.getElementById('wf-span'); s.value = 'wide'; s.dispatchEvent(new Event('change')); }); // to 2000 Hz
  await sound(narrow, 16, 2300, true);
  check('a tone that the picture does not show is not named', (await line(narrow)) === '', await line(narrow));
  await narrow.evaluate(() => { const s = document.getElementById('wf-span'); s.value = 'full'; s.dispatchEvent(new Event('change')); });
  await sound(narrow, 3, 2300, true);
  check('the whole band shows it: it is named', (await line(narrow)).includes('2300'), await line(narrow));
  await narrow.close();

  const quiet = await open();
  await run(quiet);
  // the answers of the worker are counted: silence of the worker is no "no line"
  await quiet.evaluate(() => { window.__answers = 0; window.__cw.worker.addEventListener('message', (e) => { if (e.data.type === 'othertone') window.__answers++; }); });
  const answers = () => quiet.evaluate(() => { const n = window.__answers; window.__answers = 0; return n; });
  await sound(quiet, 30, 0, false);
  const forNoise = await answers();
  check('noise alone: asked, and no line', (await line(quiet)) === '' && forNoise > 0, `${forNoise} answers, ${await line(quiet)}`);
  await sound(quiet, 30, 1100, false);
  const forCarrier = await answers();
  check('a carrier: asked, and no line', (await line(quiet)) === '' && forCarrier > 0, `${forCarrier} answers, ${await line(quiet)}`);
  await quiet.close();

  // T67.46b: a sound file that plays says it too, after the same ten seconds
  const file = await open();
  await file.evaluate(() => {
    const rate = 8000;
    const units = [];
    for (const c of '-.-. --.- / -.. . / - . ... - /') units.push(...(c === '.' ? [1, 0] : c === '-' ? [1, 1, 1, 0] : [0, 0]));
    const n = 40 * rate;
    const view = new DataView(new ArrayBuffer(44 + 2 * n));
    const put = (at, text) => [...text].forEach((c, i) => view.setUint8(at + i, c.charCodeAt(0)));
    put(0, 'RIFF'), put(8, 'WAVEfmt '), put(36, 'data');
    for (const [at, v] of [[4, 36 + 2 * n], [16, 16], [24, rate], [28, 2 * rate], [40, 2 * n]]) view.setUint32(at, v, true);
    for (const [at, v] of [[20, 1], [22, 1], [32, 2], [34, 16]]) view.setUint16(at, v, true);
    let level = 0;
    for (let i = 0; i < n; i++) {
      level += (units[Math.floor(i / rate / 0.06) % units.length] * 0.2 - level) * 0.03;
      view.setInt16(44 + 2 * i, 32767 * (level * Math.sin((2 * Math.PI * 1100 * i) / rate) + (Math.random() - 0.5) * 0.02), true);
    }
    void window.__cwTest.openFile(new File([view.buffer], 'other.wav', { type: 'audio/wav' }));
  });
  await file.waitForFunction(() => window.__cw.state === 'running' && window.__cw.stats.streamTime > 5, null, { timeout: 60000 });
  const early = await line(file);
  await file.waitForFunction(() => window.__cw.stats.streamTime > 15, null, { timeout: 60000 });
  check('an opened file: after ten seconds the line names the tone', early === '' && (await line(file)).includes('1100'), JSON.stringify([early, await line(file)]));
  await file.close();

  for (const [name, choose] of [['Several', (p) => setMode(p, 'multi')], ['RTTY', (p) => p.click('#mode-rtty-btn')]]) {
    const other = await open();
    await choose(other);
    await run(other);
    await sound(other, 14, 1100, true);
    check(`${name}: no line`, (await line(other)) === '', await line(other));
    await other.close();
  }
} catch (e) {
  check('no exception', false, String(e.stack || e));
}
await t.finish();
