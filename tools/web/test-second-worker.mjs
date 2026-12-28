// T67.27: the second opinion made by a worker of its own (second-worker.js) while the decoder worker goes on (docs/SPEC.md §35, "Osobny wątek roboczy strony").
// P2: the text of the page is the same, letter by letter and mark by mark, with that worker and without it; the reader follows the settings of a running session.
// P5: when the worker does not start, stops with an error or does not answer, the decoder worker makes the readings and the text is the same.
// T67.33e: a worker that is too slow: its readings are left out, the first reading stays, and the decoder worker does not make them in its place.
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
  }, stats.elsewhere).then((r) => ({ ...r, late: stats.leftOut }));
}
const same = (a, b) => a.text === b.text && a.marks === b.marks && a.text.trim().length > 0;
const told = (r) => `${r.elsewhere} readings elsewhere, ${JSON.stringify(r.place)}, ${r.seconds} letters of the second opinion, ${JSON.stringify(r.text.slice(0, 60))}`;

try {
  const page = await open();
  const here = {};
  const there = {};
  for (const clip of ['ragchew', 'weak', 'dx']) {
    here[clip] = await read(page, clip, {});
    there[clip] = await read(page, clip, { elsewhere: true, pace: PACE });
    check(`${clip}: by itself the test interface makes the readings in place`, here[clip].elsewhere === 0 && here[clip].place.on === false, told(here[clip]));
    check(`${clip}: with the other worker the text and its marks are the same`, same(there[clip], here[clip]), told(there[clip]));
    check(`${clip}: ... and that worker made readings`, there[clip].elsewhere > 0 && there[clip].place.on === true, told(there[clip]));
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

  const source = fs.readFileSync(path.join(root, 'web/second-worker.js'), 'utf8');

  // T67.43: on a slow computer that worker loads for many seconds of sound; the readings ordered meanwhile wait for it, none is made by the decoder worker
  const loading = source.replace("    if (m.type === 'load') await load(m);\n", "    if (m.type === 'load') { await new Promise((r) => setTimeout(r, 1500)); await load(m); }\n");
  if (loading === source) throw new Error('web/second-worker.js does not load as it did');
  files['/second-worker.js'] = loading;
  const early = await open();
  const waited = await read(early, 'weak', { elsewhere: true, pace: PACE, early: true });
  check('a worker that loads slowly gets every reading, also those ordered before it was ready', waited.place.on === true && waited.elsewhere > 0 && waited.elsewhere + waited.late === there.weak.elsewhere + there.weak.late, `${waited.late} left out, ${told(waited)}`);
  delete files['/second-worker.js'];
  await early.context().close();

  // P5: the three ways to fail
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

  // T67.33e: every answer comes when its text is too late (4 s are 24 s of sound here), or none comes while the clip runs
  const slow = {};
  for (const [name, what] of [['late', 'for (const until = performance.now() + 4000; performance.now() < until;);'], ['never', 'return;']]) {
    files['/second-worker.js'] = source.replace('function read({ order }) {\n', `function read({ order }) {\n  ${what}\n`);
    const p = await open();
    slow[name] = await read(p, 'weak', { elsewhere: true, pace: PACE, answerMs: 60000 });
    check(`a worker that answers ${name}: it stays, and none of its readings counts`, slow[name].place.on === true && slow[name].elsewhere === 0, told(slow[name]));
    check('... the first reading stays for most of the text, and the text is not empty', slow[name].seconds < here.weak.seconds && slow[name].text.trim().length > 0, `${told(slow[name])}; in place ${here.weak.seconds}`);
    await p.context().close();
    delete files['/second-worker.js'];
  }
  // "Clear" while a reading is out: its answer comes for a text that is not there any more, and the next ones find theirs
  files['/second-worker.js'] = source.replace('function read({ order }) {\n', 'function read({ order }) {\n  for (const until = performance.now() + 500; performance.now() < until;);\n');
  const p = await open();
  const cleared = await p.evaluate(async (pace) => {
    const samples = new Float32Array(await (await fetch('/clip/weak.f32')).arrayBuffer());
    const until = async (f) => { while (!f()) await new Promise((r) => setTimeout(r, 5)); };
    window.__cw.stats.elsewhere = 0;
    const done = window.__cwTest.feedPcm(samples, 48000, { context: true, elsewhere: true, pace });
    await until(() => window.__cw.stats.elsewhere > 0); // the first answer: the next order is out or comes soon
    await new Promise((r) => setTimeout(r, 300));
    const before = window.__cwTest.text();
    document.getElementById('clear-btn').click();
    const r = await done;
    return { before, after: window.__cwTest.text(), elsewhere: r.stats.elsewhere };
  }, PACE);
  const letters = (text) => text.replace(/\s/g, '');
  const [whole, had, rest] = [here.weak.text, cleared.before, cleared.after].map(letters);
  check('"Clear" while a reading is out: what was cleared does not come back, and nothing after it is lost or stands twice', had.length > 0 && rest.length > 0 && whole.endsWith(rest) && Math.abs(had.length + rest.length - whole.length) <= 1 && cleared.elsewhere > 1, JSON.stringify({ ...cleared, whole: here.weak.text }));
  await p.context().close();
  delete files['/second-worker.js'];
  check('late answers change nothing: no letter is lost or stands twice', same(slow.late, slow.never), `${told(slow.late)} | ${told(slow.never)}`);
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
