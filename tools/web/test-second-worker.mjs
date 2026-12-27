// T67.27: the second opinion made by a worker of its own (second-worker.js) while the decoder worker goes on (docs/SPEC.md §35, "Osobny wątek roboczy strony").
// P2: the text of the page is the same, letter by letter and mark by mark, with that worker and without it; the reader follows the settings of a running session.
// P5: when the worker does not start, stops with an error or does not answer, the decoder worker makes the readings and the text is the same.
// The blocks come `PACE` times faster than on the air: at full speed a reading would come too late for the stream (feedPcm, `pace`).
// usage: node tools/web/test-second-worker.mjs (after tools/web/build.sh)
import fs from 'node:fs';
import path from 'node:path';
import { root, start } from './harness.mjs';

const PACE = 6;
const files = {}; // what the server gives in place of the files of the page
const t = await start('second-worker', { files });
const { check } = t;
const storage = { ws: 'ragchew', second_opinion: '1', context: '1', context_rolling: '1' };
const open = (search = '') => t.open({ width: 1200, height: 700, lang: 'en', defaults: true, storage, search: `?nosw=1${search}` });

/** Decodes a clip: the text with the mark of every letter, how many readings the other worker made, and whether it was there at the start and at the end. */
async function read(page, clip, options) {
  await page.evaluate(() => window.__cw.transcript.clear());
  const { stats } = await page.feed(clip, { context: true, ...options });
  return page.evaluate((elsewhere) => {
    const spans = [...document.querySelectorAll('#decoded-text .row .txt span')];
    return { text: window.__cwTest.text(), marks: spans.map((s) => `${s.className}|${s.title}|${s.textContent}`).join('\n'), seconds: spans.filter((s) => s.title.startsWith('second opinion')).length, elsewhere, place: window.__cw.secondPlace };
  }, stats.elsewhere);
}
const same = (a, b) => a.text === b.text && a.marks === b.marks && a.text.trim().length > 0;
const told = (r) => `${r.elsewhere} readings elsewhere, ${JSON.stringify(r.place)}, ${r.seconds} letters of the second opinion, ${JSON.stringify(r.text.slice(0, 60))}`;

try {
  const page = await open();
  const here = {};
  for (const clip of ['ragchew', 'weak', 'dx']) {
    here[clip] = await read(page, clip, {});
    const there = await read(page, clip, { elsewhere: true, pace: PACE });
    check(`${clip}: by itself the test interface makes the readings in place`, here[clip].elsewhere === 0 && here[clip].place.on === false, told(here[clip]));
    check(`${clip}: with the other worker the text and its marks are the same`, same(there, here[clip]), told(there));
    check(`${clip}: ... and that worker made readings`, there.elsewhere > 0 && there.place.on === true, told(there));
  }
  check('the clips have letters of the second opinion', here.weak.seconds > 0, told(here.weak));

  // the settings change while a session runs: the area has another profile and no "Revise as it goes", so another reader; its orders are not refused
  const changed = await page.evaluate(async (pace) => {
    const samples = new Float32Array(await (await fetch('/clip/weak.f32')).arrayBuffer());
    const long = new Float32Array(samples.length * 2);
    long.set(samples);
    long.set(samples, samples.length);
    const until = async (f) => { while (!f()) await new Promise((r) => setTimeout(r, 20)); };
    window.__cw.stats.elsewhere = 0; // (that of the session before)
    const done = window.__cwTest.feedPcm(long, 48000, { context: true, elsewhere: true, pace });
    await until(() => window.__cw.stats.elsewhere > 0);
    const before = window.__cw.stats.elsewhere;
    window.__cw.secondPlace = null;
    document.getElementById('ws-contest-btn').click();
    await until(() => window.__cw.secondPlace);
    const place = window.__cw.secondPlace;
    const r = await done;
    return { before, after: r.stats.elsewhere, place };
  }, PACE);
  check('the reader of the other worker follows the settings of the running session', changed.place.on && changed.after > changed.before + 1, JSON.stringify(changed));
  check('no error on the page', page.errors.length === 0 && (await page.isHidden('#error-banner')), page.errors.join(' | '));
  await page.context().close();

  const off = await open('&noplace=1');
  const noplace = await read(off, 'weak', { elsewhere: true, pace: PACE });
  check('`noplace`: no other worker, the same text', noplace.elsewhere === 0 && noplace.place.on === false && same(noplace, here.weak), told(noplace));
  await off.context().close();

  // P5: the three ways to fail
  const source = fs.readFileSync(path.join(root, 'web/second-worker.js'), 'utf8');
  const broken = (what) => {
    const text = source.replace('function read({ order }) {\n', `let n = 0;\nfunction read({ order }) {\n  n += 1;\n  if (n > 1) { ${what} }\n`);
    if (text === source) throw new Error('web/second-worker.js has no function read() any more');
    return text;
  };
  const cases = [
    ['does not start (no such file)', false, 0, /./],
    ['stops with an error at its second reading', broken("setTimeout(() => { throw new Error('it stopped'); }); return;"), 1, /it stopped/],
    ['reports an error at its second reading', broken("throw new Error('it failed');"), 1, /it failed/],
    ['does not answer the second order', broken('return;'), 1, /^no answer$/],
  ];
  for (const [name, file, readings, why] of cases) {
    files['/second-worker.js'] = file;
    const p = await open();
    const r = await read(p, 'weak', { elsewhere: true, pace: PACE, answerMs: 1000 });
    check(`the worker ${name}: the page knows and goes on without it`, r.place.on === false && why.test(r.place.why) && r.elsewhere === readings, told(r));
    check('... the text and its marks are the same', same(r, here.weak), told(r));
    check('... no error is shown', (await p.isHidden('#error-banner')) && (await p.evaluate(() => window.__cw.state)) === 'idle');
    delete files['/second-worker.js'];
    if (name === cases.at(-1)[0]) {
      const again = await read(p, 'weak', { elsewhere: true, pace: PACE });
      check('... the next session tries again and has the worker', again.place.on === true && again.elsewhere > 1 && same(again, here.weak), told(again));
    }
    await p.context().close();
  }
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
