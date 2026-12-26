// FUNC5.3: the drawing of the film of a contact (web/film.js). The thresholds were written before the code (docs/QUESTIONS.md, "2026-12-23 —
// FUNC5.3"). The film is made up here; the module runs inline in a page without a server, as in the HTML file of the program.
// usage: node tools/web/test-film.mjs   (needs no build of the page)
import { createHash } from 'node:crypto';
import { createRequire } from 'node:module';
import { filmPage, filmTexts } from './render-film.mjs';
import * as F from '../../web/film.js';

let failed = 0;
const check = (name, ok, more = '') => { console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ` ${more}`}`); if (!ok) failed++; };
const near = (a, b, eps = 1e-9) => Math.abs(a - b) <= eps;

const RATE = 8000;
const END = 14;
const MORSE = { E: 1, T: 3, 5: 9, N: 5 };
/** A film in which the DX gives `me`; `callers` stations call before, `fast` puts the letters closer than they fit. */
function made(me, { callers = 0, fast = 1, unread = -1, text = '5NN', dx = 'VK0QRV' } = {}) {
  const letters = [];
  let word = 0;
  const send = (chars, t, hz, voice, call) => {
    word++;
    for (const c of chars) { const d = (0.05 * (MORSE[c] ?? 11)) / fast; letters.push({ voice, text: c, word, call, hz, t0: t, t1: t + d, confidence: 0.9 }); t += d + 0.15 / fast; }
    return t;
  };
  for (let k = 0; k < callers; k++) send(`K${k % 10}QRZ`, 1 + 0.3 * k, 700 + 60 * k, 'other', true);
  const from = letters.length;
  const t1 = send(me, 6, 600, 'dx', true);
  const last = letters[letters.length - 1].t1;
  send(text, t1 + 0.2, 600, 'dx', false);
  let at = from;
  const slots = [...me].map((c, i) => ({ text: c, letter: i === unread ? (at++, null) : at++ }));
  const scenes = [['calling', 0, 6], ['own_call', 6, last], ['exchange', last, END], ['end_card', END, END + 3]].map(([kind, a, b]) => ({ kind, t0: a, t1: b }));
  return { v: 1, me, dx, band: '20 m', wpm: 26, when: '2026-12-23 17:42 UTC', cuts: [11], script: { pieces: [[0, 11], [20, 23]], film_s: END + 3, scenes, letters, slots, own_tx: [[12, 13]], dx_hz: 600, callers: callers || null, answer_s: 6 } };
}
const sound = Array.from({ length: END * RATE }, (_, i) => Math.round(3000 * Math.sin((2 * Math.PI * 600 * i) / RATE) * (i % 1600 < 800) + 200 * Math.sin(i * i)));

// without a page
check('letters in the way of each other share the way', F.spread([1, 1.1, 5], 0.5).every((x, i) => near(x, [0.8, 1.3, 5][i])));
check('letters with room stay in their places', F.spread([1, 2, 3], 0.5).every((x, i) => near(x, i + 1)));
for (let n = 3; n <= 10; n++) {
  const b = F.slotBoxes(n);
  const right = b.x + (n - 1) * b.step + b.w;
  check(`a callsign of ${n} letters fits`, b.x >= 59.9 && right <= F.FILM_W - 59.9 && b.size * 0.62 <= b.w && b.size >= 80, JSON.stringify(b));
}
for (const [name, film] of [['the DX alone', made('SP9QSO')], ['a pile-up', made('SP9QSO', { callers: 12 })], ['very fast keying', made('SP9QSO', { callers: 12, fast: 3 })]]) {
  const [lo, hi] = F.filmBand(film.script);
  const put = F.placeLetters(film.script, (hz) => ((hz - lo) / (hi - lo)) * F.FILM_W);
  const clash = put.flatMap((a, i) => put.slice(i + 1).filter((b) => Math.abs(a.x - b.x) < 0.31 * (a.size + b.size) - 1e-6 && Math.abs(a.at - b.at) * 120 < 0.39 * (a.size + b.size) - 1e-6).map((b) => a.text + b.text));
  check(`no letter lies on another: ${name}`, clash.length === 0 && put.filter((l) => l.voice === 'dx').length === 9, clash.join(' '));
  check(`the letters are inside the picture: ${name}`, put.every((l) => l.x - 0.31 * l.size >= 0 && l.x + 0.31 * l.size <= F.FILM_W));
}
{
  const s = F.filmSound(Int16Array.from(sound), RATE, [11]);
  const c = 11 * RATE;
  check('the sound is silent at the ends and at a cut, and not too loud', near(s[0], 0) && near(s[c - 1], 0) && near(s[c], 0) && near(s[s.length - 1], 0) && s.every((x) => Math.abs(x) <= 0.8501));
  check('silence stays silence', F.filmSound(new Int16Array(100), RATE, []).every((x) => x === 0));
}

const { chromium } = createRequire(import.meta.url)('playwright');
const browser = await chromium.launch();
try {
  const page = await filmPage(browser);
  const asked = [];
  page.on('request', (r) => { if (!r.url().startsWith('data:')) asked.push(r.url()); });
  const load = (data, texts, tab = page) => tab.evaluate((a) => load(...a), [data, sound, RATE, texts]);
  const frames = async (times) => { const out = {}; for (const t of times) out[t] = createHash('sha256').update(await page.evaluate((x) => shot(x), t)).digest('hex'); return out; };
  const pl = await filmTexts('pl');
  const times = [0, 3, 6.4, 9.2, 11.5, 12.6, 14.3, 16.9];
  await load(made('SP9QSO', { callers: 5 }), pl);
  const a = await frames(times);
  const b = await frames([...times].reverse());
  await load(made('SP9QSO', { callers: 5 }), pl);
  const c = await frames(times);
  check('the same time gives the same frame, in any order and in another film of the same data', times.every((t) => a[t] === b[t] && a[t] === c[t]));
  check('different times give different frames', new Set(Object.values(a)).size === times.length);
  await load(made('SP9QSO', { callers: 5, unread: 3 }), pl);
  check('a letter that was not read looks different', (await frames([9.2]))[9.2] !== a[9.2]);

  // every text of the film, in every language, inside the frame: the left and the right end of what is drawn
  const watch = (on) => on.evaluate(() => {
    const p = CanvasRenderingContext2D.prototype;
    const real = p.fillText;
    window.wide = []; window.drawn = new Set();
    p.fillText = function fillText(text, x, y) {
      const m = this.measureText(text); const q = this.getTransform();
      const ends = [x - m.actualBoundingBoxLeft, x + m.actualBoundingBoxRight].map((v) => q.a * v + q.c * y + q.e);
      window.drawn.add(text);
      if (ends[0] < 0 || ends[1] > 1080) window.wide.push([text, ...ends.map(Math.round)]);
      real.call(this, text, x, y);
    };
  });
  const langs = ['pl', 'en', 'de', 'es', 'fr', 'it', 'pt-BR', 'pt', 'ru', 'uk', 'cs', 'nl', 'sv', 'ja', 'zh', 'ko'];
  await watch(page);
  const verdicts = {};
  const work = langs.slice();
  const one = async (tab) => { for (let lang = work.shift(); lang; lang = work.shift()) verdicts[lang] = await language(tab, lang); };
  const language = async (tab, lang) => {
    const texts = await filmTexts(lang);
    const missing = F.FILM_TEXTS.filter((k) => !texts[k]);
    await tab.evaluate(() => { window.wide = []; window.drawn = new Set(); });
    // the longest callsigns, in both versions of the film
    for (const callers of [0, 12]) { await load(made('SP9QSO/QRP', { callers, dx: 'VP2/SP9QRV' }), texts, tab); await tab.evaluate(() => { for (const t of [2, 7, 12.8, 13.9, 16]) shot(t); }); }
    const [wide, drawn] = await tab.evaluate(() => [window.wide, [...window.drawn]]);
    const shown = F.FILM_TEXTS.filter((k) => drawn.some((d) => d.includes(texts[k]?.split('{}').sort((x, y) => y.length - x.length)[0])));
    return [missing.length === 0 && wide.length === 0 && shown.length === F.FILM_TEXTS.length, JSON.stringify([missing, wide, F.FILM_TEXTS.filter((k) => !shown.includes(k))])];
  };
  const tabs = [page];
  while (tabs.length < Number(process.env.WEB_TEST_PAGES || 4)) { const tab = await filmPage(browser); await watch(tab); tabs.push(tab); }
  await Promise.all(tabs.map(one));
  for (const lang of langs) check(`${lang}: all texts are there, are drawn and fit`, ...verdicts[lang]);

  // a long text after the callsign, and text that would like to be code
  await page.evaluate(() => { window.wide = []; });
  await load(made('SP9QSO', { text: 'EEEEEEEEEEEEEEEEEEEEEEEEEEEEEE', dx: '<img src=x onerror=pwned=1>' }), pl);
  await page.evaluate(() => { for (const t of [2, 7, 13, 16]) shot(t); });
  check('a long over fits', (await page.evaluate(() => window.wide)).length === 0);
  check('text stays text', await page.evaluate(() => window.pwned === undefined && document.querySelectorAll('img').length === 0 && window.drawn.has('<img src=x onerror=pwned=1>')));
  check('nothing is asked from the network', asked.length === 0, asked.join(' '));
} finally {
  await browser.close();
}
if (failed || process.exitCode) { console.log('failed'); process.exit(1); }
