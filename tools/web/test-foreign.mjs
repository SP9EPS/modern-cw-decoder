// T74.5: the language of a conversation on the page (docs/SPEC.md §35, "Język rozmowy"). The language model of the conversations that are not in English
// (`models/lm-ragchew-foreign-v2.json`) is fetched when a station speaks such a language for the first time: never in an English conversation, never in the other
// areas, once for a page. Without it (no network, no such file, a damaged one, one that comes late) the text is the one of a page that knows of no other language.
// usage: node tools/web/test-foreign.mjs (after tools/web/build.sh)
import fs from 'node:fs';
import path from 'node:path';
import { root, start } from './harness.mjs';

const FILE = '/dist/models/lm-ragchew-foreign-v2.json';
const PACE = 10;
// A reading of the other worker is left out when it comes more than some seconds of the sound late (T67.33e): there the sound must not run away from it.
const PACE_ELSEWHERE = 3;
const POLISH = 'DZIEN DOBRY = DZIEKUJE ZA ZAWOLANIE = POGODA U MNIE BARDZO LADNA ALE WIECZOREM MA PADAC DESZCZ';
const MORE = 'MIESZKAM W MALEJ WSI = MOJ NADAJNIK TO STARY SPRZET ALE ANTENA NOWA = JUTRO RANO JADE DO CORKI NA URODZINY';
const ENGLISH = 'THANKS FOR THE CALL = THE WEATHER HERE IS VERY NICE BUT IT WILL RAIN IN THE EVENING';
const files = {};
const t = await start('foreign', { files });
const { check } = t;

/** A page in an area, with the requests for the model counted; `answer` = what the server does with such a request (undefined = the file). */
async function open(answer, ws = 'ragchew', search = '') {
  const storage = { ws, second_opinion: '1', context: '1', context_rolling: '1' };
  const page = await t.open({ width: 1200, height: 700, lang: 'en', defaults: true, storage, search: `?nosw=1${search}` });
  page.asked = 0;
  page.on('request', (r) => { if (new URL(r.url()).pathname === FILE) page.asked += 1; });
  // (the request is one of a worker: the route of the context sees it, that of the page does not)
  if (answer) await page.context().route(`**${FILE}`, answer);
  return page;
}

/** Decodes texts keyed by an unsteady hand, one after another, 3 s of noise around each; every run makes the same sound. */
const read = (page, texts, options = {}) => page.evaluate(async ([list, opts]) => {
  const CODE = { A: '.-', B: '-...', C: '-.-.', D: '-..', E: '.', F: '..-.', G: '--.', H: '....', I: '..', J: '.---', K: '-.-', L: '.-..', M: '--', N: '-.', O: '---', P: '.--.', Q: '--.-', R: '.-.', S: '...', T: '-', U: '..-', V: '...-', W: '.--', X: '-..-', Y: '-.--', Z: '--..', '=': '-...-' };
  let seed = 7;
  const random = () => { seed = (seed * 48271) % 2147483647; return seed / 2147483647; };
  const [rate, dot] = [48000, 0.06];
  const spans = []; // [key down, seconds]
  const add = (down, dots) => spans.push([down, dots * dot * (1 + 1.2 * (random() - 0.5))]);
  for (const text of list) {
    spans.push([false, 3]);
    for (const word of text.split(' ')) {
      for (const letter of word) {
        for (const x of CODE[letter]) { add(true, x === '.' ? 1 : 3); add(false, 1); }
        add(false, 2);
      }
      add(false, 4);
    }
    spans.push([false, 3]);
  }
  const samples = new Float32Array(Math.round(spans.reduce((s, x) => s + x[1], 0) * rate));
  let [at, level] = [0, 0];
  for (const [down, seconds] of spans) {
    const end = Math.min(samples.length, at + Math.round(seconds * rate));
    for (; at < end; at++) {
      level += ((down ? 0.2 : 0) - level) / 200;
      samples[at] = level * Math.sin((2 * Math.PI * 600 * at) / rate) + 0.5 * (random() + random() - 1);
    }
  }
  window.__cw.transcript.clear();
  await window.__cwTest.feedPcm(samples, rate, { context: true, ...opts });
  return window.__cwTest.text();
}, [texts, options]);

try {
  const live = { pace: PACE };
  const away = { pace: PACE_ELSEWHERE, elsewhere: true };
  const quiet = async () => {
    const english = await open();
    const first = await read(english, [ENGLISH], live);
    check('an English conversation: the model is not fetched', english.asked === 0 && first.includes('EVENING'), `${english.asked} ${first}`);
    check('... and no error', english.errors.length === 0, english.errors.join(' | '));
    await english.context().close();
    const contest = await open(undefined, 'contest');
    const other = await read(contest, [POLISH], live);
    check('the contest area: the model is not fetched for a Polish text', contest.asked === 0 && other.length > 50, `${contest.asked} ${other}`);
    await contest.context().close();
  };

  // no model: whatever the reason, the same text
  const texts = {};
  const without = async (name, answer) => {
    const page = await open(answer);
    texts[name] = await read(page, [POLISH, MORE], live);
    check(`${name}: asked for once in a minute, the page goes on`, page.asked === 1 && (await page.isHidden('#error-banner')) && (await page.evaluate(() => window.__cw.state)) === 'idle', `${page.asked}`);
    check(`${name}: the text is there`, texts[name].length > 150, texts[name]);
    await page.context().close();
  };
  await Promise.all([
    quiet(),
    without('missing', (route) => route.fulfill({ status: 404, body: 'no' })),
    without('no network', (route) => route.abort()),
    without('damaged', (route) => route.fulfill({ status: 200, contentType: 'application/json', body: '{"version": 2' })),
  ]);
  check('without the model the text is the same, whatever the reason', new Set(Object.values(texts)).size === 1, JSON.stringify(texts));

  // the model: with the other worker and without it, one after the other: that worker needs the processor to be in time
  for (const elsewhere of [false, true]) {
    const page = await open();
    const text = await read(page, [POLISH, MORE], elsewhere ? away : live);
    const where = elsewhere ? 'with the other worker' : 'in place';
    check(`${where}: a Polish conversation fetches the model once`, page.asked === 1, `${page.asked}`);
    const place = await page.evaluate(() => [window.__cw.secondPlace, window.__cw.stats.elsewhere]);
    check(`${where}: the readings are made there`, place[0].on === elsewhere && (place[1] > 0) === elsewhere, JSON.stringify(place));
    check(`${where}: the second transmission is read with it`, text.includes('JUTRO RANO') && !texts.missing.includes('JUTRO RANO'), text);
    // the next session of the page has it
    await read(page, [POLISH], elsewhere ? away : live);
    check(`${where}: the next session does not fetch it again`, page.asked === 1, `${page.asked}`);
    check(`${where}: no error`, page.errors.length === 0, page.errors.join(' | '));
    await page.context().close();
  }

  // a slow line: no second request while the first one is out
  const slow = async () => {
    const page = await open(async (route) => { await new Promise((r) => setTimeout(r, 5000)); await route.continue().catch(() => {}); });
    await read(page, [POLISH, MORE], { ...live, foreignAgainMs: 300 });
    check('a slow line: one request at a time', page.asked === 1, `${page.asked}`);
    await page.context().close();
  };
  // the other worker is ready only after the model has come: it gets the model then, and makes the foreign readings
  const late = async (fails) => {
    const source = fs.readFileSync(path.join(root, 'web/second-worker.js'), 'utf8');
    const begin = 'async function load({ dir }) {';
    if (!source.includes(begin)) throw new Error('web/second-worker.js has no function load() any more');
    files['/second-worker.js'] = source.replace(begin, `${begin} await new Promise((r) => setTimeout(r, ${60000 / PACE_ELSEWHERE})); ${fails ? "throw new Error('broken');" : ''}`);
    const page = await open();
    const order = page.waitForResponse((r) => new URL(r.url()).pathname === FILE).then(() => page.evaluate(() => window.__cw.secondPlace));
    const text = await read(page, [POLISH, MORE, MORE], { ...away, early: true });
    const place = await page.evaluate(() => [window.__cw.secondPlace, window.__cw.stats.elsewhere]);
    const name = `the other worker ${fails ? 'fails' : 'is ready'} after the model came`;
    check(`${name}: in this order`, (await order) === null, JSON.stringify(await order));
    check(`${name}: the readings are made in the right place`, place[0].on === !fails && (place[1] > 0) === !fails, JSON.stringify(place));
    check(`${name}: the next transmission is read with the model`, page.asked === 1 && text.includes('JUTRO RANO'), `${page.asked} ${text}`);
    await page.context().close();
    delete files['/second-worker.js'];
  };
  await slow();
  await late(false);
  await late(true);
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
