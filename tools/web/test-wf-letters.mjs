// FUNC6.3: the decoded letters on the traces of the horizontal waterfall (web/wf-letters.js, web/waterfall.js; the program:
// crates/cw-app/src/wf_letters_ui.rs).
// First the vectors that the program's test reads too, testdata/ui/wf-letter-looks.json, without a browser: `numbers` (the sizes; `seconds` and
// `seconds_from` are the strip under the picture and the lowest view that has one), `inks` (the colours of a theme on the dark looks and on the light one), `asks` (a picture and the settings: the width of a letter in columns that the decoder is
// asked for, null for no letters) and `spots` (words of the decoder and the picture: where they stand, in whole pixels). In a scene of `spots` the time
// `left_s` is at the left edge, `columns_per_s` columns make a second, and a time before `known_from_s` has no place. An unreadable letter comes from the
// decoder as an uncertain `?`; a `?` that is not uncertain was sent.
// Then the page: which areas and views have letters, the setting, what the decoder is asked for, that the letters say what the text says, and that a
// click on a word tunes to its station.
// usage: node tools/web/test-wf-letters.mjs                (checks; after tools/web/build.sh)
//        node tools/web/test-wf-letters.mjs --write        (writes the places of the vectors from this implementation, no page)
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { start } from './harness.mjs';
import { choose, withSettings } from './ui.mjs';
import * as L from '../../web/wf-letters.js';
import { pictureHeight, plateLook, SECONDS_FROM, SECONDS_H } from '../../web/waterfall.js';

const file = fileURLToPath(new URL('../../testdata/ui/wf-letter-looks.json', import.meta.url));
const vectors = JSON.parse(fs.readFileSync(file, 'utf8'));
const near = (a, b) => Math.abs(a - b) < 1e-9;
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/** The words of a scene in their places; the widths with six digits. */
function placed(s) {
  const place = (tS) => (tS < s.known_from_s ? null : (tS - s.left_s) * s.columns_per_s);
  const spots = L.letterSpots(s.words, { box: { x: s.x, y: s.y, w: s.w, h: 200 }, across: s.across, place, charW: s.char_w, dpr: s.scale });
  return spots.map(({ kind, hz, x, y, w, letters }) => ({ kind, hz, x, y, w: Number(w.toFixed(6)), letters: letters.map(({ dx, text, dim, slanted }) => ({ dx, text, dim, slanted })) }));
}

if (process.argv.includes('--write')) {
  for (const s of vectors.spots) s.want = placed(s);
  const list = (rows) => rows.map((r) => `    ${JSON.stringify(r)}`).join(',\n');
  const { about, numbers, inks, asks, spots } = vectors;
  fs.writeFileSync(file, `{\n  "about": ${JSON.stringify(about)},\n  "numbers": ${JSON.stringify(numbers)},\n  "inks": [\n${list(inks)}\n  ],\n  "asks": [\n${list(asks)}\n  ],\n  "spots": [\n${list(spots)}\n  ]\n}\n`);
  process.exit(0);
}

const t = await start('wf-letters');
const { check } = t;
try {
  const { size, height, hit, row, edge, min_w, min_h, seconds, seconds_from } = vectors.numbers;
  check('the sizes are those of the program', same([L.LETTER_PX, L.LETTER_H, L.LETTER_HIT, L.LETTER_ROW, L.LETTER_EDGE, L.LETTER_MIN_W, L.LETTER_MIN_H, SECONDS_H, SECONDS_FROM], [size, height, hit, row, edge, min_w, min_h, seconds, seconds_from]));
  check('the seconds take their strip from the picture, not from a very low one', same([400, 124, 60, 59.9, 0].map(pictureHeight), [387, 111, 47, 59.9, 0]));
  const otherInks = vectors.inks.filter(({ theme, light_look, ...want }) => {
    const { ownBack, ...ink } = L.letterInks(theme, light_look);
    return Object.keys(want).some((k) => ({ ...ink, own_back: ownBack })[k] !== want[k]);
  });
  check('the colours are those of the program', vectors.inks.length === 10 && otherInks.length === 0, JSON.stringify(otherInks));
  for (const { name, w, h, tones, across, char_w, choices, letter_cols } of vectors.asks) {
    const ask = L.letterAsk({ w, h, loHz: tones[0], hiHz: tones[1], across, charW: char_w, choices });
    const want = letter_cols && { height: h, lo_hz: tones[0], hi_hz: tones[1], letter_h: height, row_h: row, ...choices };
    const { letter_cols: cols, ...rest } = ask ?? {};
    check(`what is asked for: ${name}`, letter_cols === null ? ask === null : near(cols, letter_cols) && same(rest, want), JSON.stringify(ask));
  }
  for (const s of vectors.spots) check(`the places: ${s.name}`, same(placed(s), s.want), JSON.stringify(placed(s)));
  // a word at 50 and the own callsign at 60.5: the letters are the word, the box of the own callsign is it to its edge, and where both meet the nearer one
  const pair = [{ kind: 'plain', hz: 700, x: 0, y: 100, w: 80 }, { kind: 'own', hz: 900, x: 0, y: 121, w: 80 }];
  const on = [45, 46, 54, 55, 67, 68].map((y) => L.spotAt(pair, 40, 2 * y, 2)?.hz ?? null);
  check('the pointer is on a word where its letters are, and on the own callsign in its box', same(on, [null, 700, 700, 900, 900, null]), JSON.stringify(on));

  // ---------- the page ----------
  const page = await t.open({ width: 1200, height: 800, storage: { wforient: 'horizontal', wfspan: 'cw', ws: 'ragchew' } });
  /** The words on the picture as text, after the next frames have been drawn and the decoder has answered. */
  const letters = async () => {
    await page.waitForTimeout(250);
    return page.evaluate(() => {
      const { wf } = window.__cw;
      const { columns_per_s: perS, picture: ask } = JSON.parse(wf.lettersAsked);
      const words = wf.words.filter((w) => w.letters); // not the lines of the vertical view (test-wf-lines.mjs)
      return { text: words.map((w) => w.letters.map((l) => l.text).join('')).join(' '), kinds: [...new Set(words.map((w) => w.kind))].sort().join(), ask, perS };
    });
  };
  const area = (id) => page.click(`#ws-${id}-btn`);
  const view = (v, p = page) =>
    p.evaluate((o) => {
      const sel = document.getElementById('wf-orient');
      sel.value = o;
      sel.dispatchEvent(new Event('change'));
    }, v);

  await page.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
  const first = await letters();
  const text = (await page.evaluate(() => window.__cwTest.text())).trim();
  check('the letters are on from the start and say what the text says', first.text.length > 10 && text.replace(/\s+/g, ' ').endsWith(first.text), `${JSON.stringify(first.text)} / ${JSON.stringify(text)}`);
  check('a callsign has its colour', first.kinds === 'call,plain', first.kinds);
  check('the decoder is asked for the picture on the screen at 8 columns a second', first.perS === 8 && near(first.ask.height, pictureHeight(await page.evaluate(() => window.__cw.wf.canvas.clientHeight))) && Math.abs(first.ask.lo_hz - 300) < 0.01 && Math.abs(first.ask.hi_hz - 1200) < 0.01 && first.ask.revised === true, JSON.stringify(first.ask));

  // the letters are drawn where the decoder says, and nowhere else
  const pixels = () =>
    page.evaluate(() => {
      const c = document.getElementById('waterfall');
      return [...new Uint32Array(c.getContext('2d').getImageData(0, 0, c.width, c.height).data.buffer)];
    });
  const setLetters = (on, p = page) => withSettings(p, 'text', () => p.setChecked('#wf-letters', on));
  const withLetters = await pixels();
  await setLetters(false);
  const off = await letters();
  const without = await pixels();
  const box = await page.evaluate((h) => {
    const { wf } = window.__cw;
    return { w: wf.canvas.width, y: wf.words, h };
  }, height);
  const rows = new Set();
  withLetters.forEach((v, i) => { if (v !== without[i]) rows.add(Math.floor(i / box.w)); });
  const drawn = [Math.min(...rows), Math.max(...rows)];
  const y = (600 - first.ask.lo_hz) / (first.ask.hi_hz - first.ask.lo_hz) * first.ask.height; // the trace of the station
  const middle = (drawn[0] + drawn[1] + 1) / 2;
  check('the letters lie on the trace of their station', rows.size > 8 && drawn[1] - drawn[0] <= height + edge && Math.abs(middle - y) <= 1.5, `rows ${drawn}, the trace at ${y.toFixed(1)}`);
  check('the setting turns them off at once', off.ask === null && off.text === '' && (await page.evaluate(() => localStorage.getItem('cw.wfletters'))) === '0', JSON.stringify(off));
  await page.evaluate(() => window.__cwTest.workerMessage({ type: 'letters', json: '[{"channel":0,"kind":"plain","y":20,"at_s":5,"letters":[{"ahead":0,"text":"E","uncertain":false}]}]' }));
  check('an answer that comes after they were turned off is dropped', (await letters()).text === '');
  await setLetters(true);
  check('... and on again', (await letters()).text === first.text);

  // the pointer on a word means the trace of its station: 4 pixels off it are 27 Hz on this picture
  const target = await page.evaluate(() => {
    const { wf } = window.__cw;
    const r = wf.canvas.getBoundingClientRect();
    const [a, b] = wf.wordSpots;
    return { x: r.left + a.x + a.w / 2, y: r.top + a.y - 4, above: r.top + a.y - 6, between: r.left + (a.x + a.w + b.x) / 2, under: r.top + wf.picBox.b + 5, hz: a.hz };
  });
  /** The tone in the field after a click there, from 700 Hz; `at` is the text at the pointer before it. */
  const clicked = async (x, y) => {
    await page.fill('#freq-input', '700');
    await page.dispatchEvent('#freq-input', 'change');
    await page.mouse.move(x, y);
    const { texts } = await drawnTexts();
    await page.mouse.click(x, y);
    await page.waitForTimeout(150);
    // the text at the pointer stands at the left edge of the picture, 4 pixels from the axis
    return { hz: Number(await page.inputValue('#freq-input')), at: texts.filter((q) => q.x === 56 && / Hz/.test(q.text)).map((q) => q.text) };
  };
  /** The texts that the next frame writes on the picture, with their places and colours; a second frame in that time writes the same ones. */
  const drawnTexts = () =>
    page.evaluate(async () => {
      const proto = CanvasRenderingContext2D.prototype;
      const real = proto.fillText;
      const texts = [];
      proto.fillText = function (text, x, y) {
        texts.push({ text: String(text), x, y, font: this.font, ink: this.fillStyle });
        return real.call(this, text, x, y);
      };
      window.__cw.wf.dirty = true;
      await new Promise((done) => setTimeout(done, 150));
      proto.fillText = real;
      const once = new Map(texts.map((q) => [JSON.stringify(q), q]));
      return { texts: [...once.values()], bottom: window.__cw.wf.picBox.b, h: window.__cw.wf.canvas.clientHeight };
    });
  const word = await clicked(target.x, target.y);
  check('a click on a word tunes to its station, and the text at the pointer says so', Math.round(target.hz) === 600 && word.hz === 600 && same(word.at, ['600 Hz']), JSON.stringify({ target, word }));
  const beside = await clicked(target.between, target.y);
  check('beside the words the pointer means the tone under it', beside.hz >= 565 && beside.hz <= 580 && beside.at.length === 1 && Math.abs(parseInt(beside.at[0], 10) - beside.hz) <= 3, JSON.stringify(beside));
  const above = await clicked(target.x, target.above);
  check('... and so it does above the letters, where the trace of another station can be', above.hz >= 550 && above.hz <= 570, JSON.stringify(above));
  const under = await clicked(target.x, target.under);
  check('under the picture, on the seconds, it means nothing', under.hz === 700 && under.at.length === 0, JSON.stringify(under));
  await page.mouse.click(target.x, target.y, { button: 'right' });
  check('the menu on a word is for its station', Math.round(Number(await page.getAttribute('#wf-menu', 'data-hz'))) === 600);
  await page.keyboard.press('Escape');
  await page.mouse.move(5, 5);
  const { texts: scale, bottom, h: canvasH } = await drawnTexts();
  const secondsAt = scale.filter((q) => /^-\d+ s$/.test(q.text));
  check('the seconds stand under the picture', secondsAt.length >= 3 && secondsAt.every((q) => q.y > bottom + 3 && q.y < canvasH - 3) && near(bottom, canvasH - seconds), JSON.stringify({ secondsAt, bottom, canvasH }));
  await page.fill('#freq-input', '600');
  await page.dispatchEvent('#freq-input', 'change');

  // the areas and the views
  for (const id of ['contest', 'dx', 'ragchew']) {
    await area(id);
    check(`the letters stand in the area ${id}`, (await letters()).text === first.text);
  }
  // two stations 129 Hz apart both have their labels beside the picture of the Contest area, though the seconds took a strip of it (as the program)
  await area('contest');
  await page.evaluate(() => window.__cw.wf.setMarkers([1000, 1129].map((hz, channel) => ({ hz, channel, call: null })), null));
  const tones = (await drawnTexts()).texts.filter((q) => q.text === '1000 Hz' || q.text === '1129 Hz');
  check('two close stations keep their labels beside the lower picture', tones.length === 2 && Math.abs(tones[1].y - tones[0].y) >= 15, JSON.stringify(tones));
  await area('learn');
  const learn = await letters();
  check('the Learn area has none: they would give the answer away', learn.ask === null && learn.text === '', JSON.stringify(learn));
  await area('ragchew');
  check('they are back in Ragchew', (await letters()).text === first.text);
  await view('vertical');
  const upright = await letters();
  check('the vertical view has none on the traces, and the decoder knows its speed', upright.ask === null && upright.text === '' && upright.perS === 16, JSON.stringify(upright));
  await view('horizontal');
  check('... and the horizontal one has them again', (await letters()).text === first.text);
  await page.click('#mode-rtty-btn');
  check('RTTY has none', (await letters()).ask === null);
  await page.click('#mode-one-btn');
  check('... and CW has them again', (await letters()).text === first.text);

  // what the letters follow
  await page.setViewportSize({ width: 900, height: 800 });
  const narrow = await letters();
  check('a picture of another width is another question', narrow.ask.letter_cols > first.ask.letter_cols * 1.2, `${first.ask.letter_cols} ${narrow.ask.letter_cols}`);
  await page.setViewportSize({ width: 1200, height: 800 });
  /** The oldest second written on the time scale of the picture. */
  const oldestSecond = async () => Math.max(0, ...(await drawnTexts()).texts.map((q) => Number(/^-(\d+) s$/.exec(q.text)?.[1] ?? 0)));
  const whole = await oldestSecond();
  await withSettings(page, 'text', () => page.selectOption('#wf-look', 'ridges'));
  const short = await oldestSecond();
  check('the seconds follow the columns that the look shows: 32 s, and 5.25 s of the ridge look', whole >= 20 && whole <= 32 && short >= 3 && short <= 5, `${whole} ${short}`);
  const ridges = await letters();
  check('the ridge look shows 42 columns, so a letter is as wide as fewer of them', near(ridges.ask.letter_cols, (first.ask.letter_cols * 42) / 256), `${ridges.ask.letter_cols}`);
  await withSettings(page, 'text', () => page.selectOption('#wf-look', 'classic'));
  await withSettings(page, 'text', () => choose(page, '#marking-select', 'soft'));
  const soft = await letters();
  const marking = await page.evaluate(() => [window.__cw.transcript.uncertainBelow, window.__cw.transcript.unreadableBelow]);
  check('the marks of the uncertain letters are those of the text', !same(soft.ask, first.ask) && same([soft.ask.uncertain_below, soft.ask.unreadable_below ?? 0], marking), `${JSON.stringify(soft.ask)} ${marking}`);
  const front = await page.evaluate(() => {
    const { wf } = window.__cw;
    const { markers } = wf;
    wf.markers = [{ hz: 500, channel: 1 }, { hz: 600, channel: 5, dx: true }, { hz: 700, channel: 2, chosen: true }, { hz: 800, chosen: true }];
    const wanted = wf.lettersWanted();
    wf.markers = markers;
    return wanted.front;
  });
  check('the words of the chosen station and of the DX station go first', same(front, [5, 2]), JSON.stringify(front));
  /** The label of a station at the right edge. */
  const label = async () => {
    await page.evaluate(() => window.__cw.wf.setMarkers([{ hz: 900, label: 'SP9XYZ', call: 'SP9XYZ', channel: 9 }], null));
    return (await drawnTexts()).texts.find((q) => q.text === 'SP9XYZ');
  };
  const dark = await label();
  check('the labels at the right edge, drawn after the letters, keep their own font', dark.font === '12px ui-monospace, Consolas, monospace', dark.font);
  await withSettings(page, 'text', () => page.selectOption('#wf-look', 'paper'));
  const light = await label();
  await withSettings(page, 'text', () => page.selectOption('#wf-look', 'classic'));
  check('the light look has dark labels on a light ground, amber at night (as `label_colours` of the program)', dark.ink === '#ffffff' && light.ink === '#12234a' && same([plateLook('#cc9560', true, false), plateLook('#cc9560', true, true), plateLook('#cc9560', false, true)], [['rgba(255,255,255,0.88)', '#12234a'], ['rgba(208,140,80,0.88)', '#1c1006'], ['rgba(0,0,0,0.6)', '#cc9560']]), `${dark.ink} ${light.ink}`);

  await page.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
  const both = await letters();
  check('the letters of the recording before stay with its part of the picture', both.text === `${first.text} ${first.text}`, both.text);

  // the checkbox stands right under the direction of the picture, in the settings and in the panel of the waterfall
  const order = await page.evaluate(() => ['', 'wfp-'].map((copy) => document.getElementById(`${copy}wf-orient`).closest('.field').nextElementSibling.querySelector('input')?.id));
  check('the setting stands under the direction of the picture', same(order, ['wf-letters', 'wfp-wf-letters']), JSON.stringify(order));
  await page.click('#wf-panel-btn');
  await page.uncheck('#wfp-wf-letters');
  check('the panel of the waterfall has the same setting', (await letters()).ask === null && !(await page.isChecked('#wf-letters')));
  await page.check('#wfp-wf-letters');
  check('... which turns them on again', (await letters()).text === both.text);

  // a new decoder worker counts its time from 0
  const clock = await page.evaluate(() => {
    const { wf } = window.__cw;
    const { rowsAdded: rows, onLettersAsk: tell } = wf;
    const told = [];
    wf.onLettersAsk = (ask) => told.push(ask.columns_per_s);
    wf.newClock();
    wf.onLettersAsk = tell;
    return { words: wf.words.length, place: wf.placeOf(5), told, rows: wf.rowsAdded === rows };
  });
  check('a new worker: the picture stays without the letters of the old one, and the worker is told its speed', same(clock, { words: 0, place: null, told: [8], rows: true }), JSON.stringify(clock));
  check('no errors on the page', page.errors.length === 0, page.errors.join(' | '));

  // the letters read while the page showed none stand over their signal too: the columns keep the length they were made with
  /** How many seconds of the picture the last letter of SP9ABC stands after the first; `then` is done after it was read. */
  const spread = async (storage, then = async () => {}) => {
    const p = await t.open({ width: 1200, height: 800, storage: { wforient: 'horizontal', wfspan: 'cw', ws: 'contest', ...storage } });
    await p.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
    await then(p);
    await p.waitForTimeout(300);
    const seconds = await p.evaluate(() => {
      const { wf } = window.__cw;
      const word = wf.words.find((w) => w.letters.length === 6);
      return word ? word.letters.at(-1).ahead / (wf.placeOf(word.at_s + 1) - wf.placeOf(word.at_s)) : 0;
    });
    await p.context().close();
    return seconds;
  };
  const usual = await spread({});
  for (const [name, storage, then] of [
    ['in the vertical view (16 columns a second)', { wforient: 'vertical' }, (p) => view('horizontal', p)],
    ['with the letters off, at 4 columns a second', { wfletters: '0', wfspeed: '4' }, (p) => setLetters(true, p)],
    ['with the letters off, at 20 columns a second', { wfletters: '0', wfspeed: '20' }, (p) => setLetters(true, p)],
    ['in the Learn area, at 4 columns a second', { ws: 'learn', wfspeed: '4' }, (p) => p.click('#ws-ragchew-btn')],
  ]) {
    const seconds = await spread(storage, then);
    check(`the letters read ${name} stand over their signal`, usual > 3 && Math.abs(seconds - usual) < 0.4, `${usual.toFixed(2)} s, ${seconds.toFixed(2)} s`);
  }

  // a station gives the operator a report: the own callsign, which the alarm marked, is one word of the kind `own`, as in the text
  const called = await t.open({ width: 1200, height: 800, storage: { wforient: 'horizontal', wfspan: 'cw', ws: 'dx', mycall: 'SP9XYZ' } });
  await called.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  await called.waitForTimeout(250);
  const own = await called.evaluate(() => window.__cw.wf.words.filter((w) => w.kind === 'own').map((w) => w.letters.map((l) => l.text).join('')));
  check('the own callsign stands out', same(own, ['SP9XYZ']), JSON.stringify(own));
  const dxFirst = await called.evaluate(async () => {
    const app = window.__cw;
    const call = document.getElementById('dx-call-input');
    call.value = 'ZL7DX';
    call.dispatchEvent(new Event('change', { bubbles: true }));
    app.state = 'running';
    app.chList = [{ channel: 1, freq_hz: 580, wpm: 25 }, { channel: 3, freq_hz: 600, wpm: 25 }];
    app.channelCalls = new Map([[1, 'SP9ABC'], [3, 'CQ ZL7DX']]);
    const level = document.getElementById('wf-labels');
    const out = [];
    for (const v of ['call', 'off']) {
      level.value = v;
      level.dispatchEvent(new Event('change', { bubbles: true }));
      await new Promise((done) => setTimeout(done, 100));
      out.push(app.wf.lettersWanted().front);
    }
    return out;
  });
  check('the DX station goes first with the labels and without them', same(dxFirst, [[3], [3]]), JSON.stringify(dxFirst));

  // the context corrects the text of weak stations: every word of the waterfall is a word of the text, with the same marks. A second opinion is certain of
  // every letter, so its text has no uncertain ones: the marks are looked for without it
  for (const [name, limits, second] of [
    ['the limits of the page', null, '0'],
    ['higher limits', { uncertain: 0.75, unreadable: 0.6 }, '0'],
    ['with the second opinion', null, '1'],
  ]) {
    const weak = await t.open({ width: 1600, height: 900, storage: { wforient: 'horizontal', wfspan: 'cw', ws: 'contest', context: '1', second_opinion: second } });
    if (limits) await weak.evaluate((x) => window.__cw.transcript.setThresholds(x), limits);
    await weak.feed('weak', { config: { mode: 'multi' } });
    await weak.waitForTimeout(400);
    const seen = await weak.evaluate(() => {
      const { wf, transcript } = window.__cw;
      const read = new Set();
      let revised = 0;
      let dim = 0;
      for (const row of transcript.rows) {
        for (const word of row.chars.reduce((all, c) => (c.raw === ' ' ? all.push([]) : all.at(-1).push(c), all), [[]])) {
          if (word.length === 0) continue;
          read.add(word.map((c) => c.shown + (c.span.classList.contains('u') || c.span.classList.contains('q') ? '~' : '')).join('') + (word[0].span.classList.contains('k-call') ? ' call' : ''));
          if (word.some((c) => c.was !== undefined)) revised++;
        }
      }
      const drawn = wf.words.map((w) => w.letters.map((l) => l.text + (l.uncertain ? '~' : '')).join('') + (w.kind === 'call' ? ' call' : ''));
      for (const w of drawn) if (w.includes('~')) dim++;
      return { words: drawn.length, revised, dim, odd: drawn.filter((w) => !read.has(w)), read: [...read] };
    });
    check(`the letters have the marks of the text: ${name}`, seen.words > 5 && seen.revised > 0 && (second === '1' || seen.dim > 0) && seen.odd.length === 0, JSON.stringify(seen));
    await weak.context().close();
  }
} catch (e) {
  check('the test ran to its end', false, e.stack);
}
await t.finish();
