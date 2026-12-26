// FUNC6.4: whole words beside the traces of the vertical waterfall, and the labels of the stations at its axis (web/wf-letters.js, web/waterfall.js; the
// program: crates/cw-app/src/wf_letters_ui.rs, waterfall_ui.rs).
// First the vectors that the program's test reads too, testdata/ui/wf-vertical.json, without a browser: `numbers` (the sizes in CSS pixels: a line of words,
// the least distance of its middle from the top, a floor of labels and how many there are, the text at the cursor and how far below a pointer at the top it
// stands, the flash), `asks` (a picture and the settings: the height of a row that the decoder is asked for, null for no words), `floors` (labels as spans
// [full, short], and the spans at the axis that the triangles take), `notes` (the line of the cursor, the trace of the station it is on, whether the
// text is to stand on the left, its width and the edges of the picture: `want` is where the text begins) and `scenes` (lines of the decoder, the picture and the boxes that no word may touch:
// `places`, [number of the line, middle of its height], and `spots`, the words in whole pixels). In a scene the newest row ends at `now_s`, the rows have
// slid by `slid` of one, and a time before `known_from_s` has no place.
// Then the page.
// usage: node tools/web/test-wf-lines.mjs                (checks; after tools/web/build.sh)
//        node tools/web/test-wf-lines.mjs --write        (writes the places of the vectors from this implementation, no page)
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { start } from './harness.mjs';
import { withSettings } from './ui.mjs';
import * as L from '../../web/wf-letters.js';
import { placeFloors, MAX_FLOORS } from '../../web/wflabel.js';
import { CURSOR_TEXT_BELOW, CURSOR_TEXT_H, LABEL_FLOOR_H, noteFrom } from '../../web/waterfall.js';
import { FLASH_V_TOP } from '../../web/waterfall-levels.js';

const file = fileURLToPath(new URL('../../testdata/ui/wf-vertical.json', import.meta.url));
const vectors = JSON.parse(fs.readFileSync(file, 'utf8'));
const near = (a, b) => Math.abs(a - b) < 1e-9;
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const six = (v) => Number(v.toFixed(6));

const noteOf = ({ at, trace, left, w, edges }) => six(noteFrom(at, trace, left, w, edges));
const floorsOf = ({ items, taken, gap, floors }) => placeFloors(items.map(([full, short]) => ({ full, short })), taken, gap, floors);

/** The lines of a scene in their places, and their words; the numbers with six digits. */
function placed(s) {
  const depth = (tS) => (tS < s.known_from_s ? null : ((s.now_s - tS) * s.rows_per_s + s.slid) * s.row_h);
  const places = L.linePlaces(s.lines, { letterW: s.letter_w, rowH: s.row_h, height: s.height }, s.taken, depth);
  const spots = L.lineSpots(s.lines, places, { box: { x: s.x, y: s.y }, letterW: s.letter_w, dpr: s.scale });
  return {
    places: places.map(([i, y]) => [i, six(y)]),
    spots: spots.map(({ kind, hz, x, y, w, hit, letters }) => ({ kind, hz, x, y, w: six(w), hit: hit.map(six), letters: letters.map(({ dx, text, dim, slanted }) => ({ dx, text, dim, slanted })) })),
  };
}

if (process.argv.includes('--write')) {
  for (const f of vectors.floors) f.want = floorsOf(f);
  for (const n of vectors.notes) n.want = noteOf(n);
  for (const s of vectors.scenes) s.want = placed(s);
  const list = (rows) => rows.map((r) => `    ${JSON.stringify(r)}`).join(',\n');
  const { about, numbers, asks, floors, notes, scenes } = vectors;
  fs.writeFileSync(file, `{\n  "about": ${JSON.stringify(about)},\n  "numbers": ${JSON.stringify(numbers)},\n  "asks": [\n${list(asks)}\n  ],\n  "floors": [\n${list(floors)}\n  ],\n  "notes": [\n${list(notes)}\n  ],\n  "scenes": [\n${list(scenes)}\n  ]\n}\n`);
  process.exit(0);
}

const t = await start('wf-lines');
const { check } = t;
try {
  check('the sizes are those of the program', same({ line: L.LINE_H, line_top: L.LINE_TOP, floor: LABEL_FLOOR_H, floors: MAX_FLOORS, cursor: CURSOR_TEXT_H, cursor_below: CURSOR_TEXT_BELOW, flash_top: FLASH_V_TOP }, vectors.numbers), JSON.stringify(vectors.numbers));
  for (const { name, w, h, tones, rows, char_w, choices, row_h } of vectors.asks) {
    const ask = L.lineAsk({ w, h, loHz: tones[0], hiHz: tones[1], rows, charW: char_w, choices });
    const { row_h: rowH, ...rest } = ask ?? {};
    check(`what is asked for: ${name}`, row_h === null ? ask === null : near(rowH, row_h) && same(rest, { letter_w: char_w, width: w, lo_hz: tones[0], hi_hz: tones[1], ...choices }), JSON.stringify(ask));
  }
  for (const f of vectors.floors) check(`the floors: ${f.name}`, same(floorsOf(f), f.want), JSON.stringify(floorsOf(f)));
  for (const n of vectors.notes) check(`the text at the cursor: ${n.name}`, near(noteOf(n), n.want), String(noteOf(n)));
  for (const s of vectors.scenes) check(`the places: ${s.name}`, same(placed(s), s.want), JSON.stringify(placed(s)));
  // a word of a line is under the pointer to the next one, and to half of the line above and below it
  const words = [{ kind: 'plain', hz: 700, x: 10, y: 100, w: 20, hit: [30, 28] }, { kind: 'own', hz: 700.5, x: 40, y: 100, w: 20, hit: [20, 28] }];
  const on = [[9, 100], [10, 100], [39, 113], [41, 87], [60, 100], [61, 100], [50, 85]].map(([x, y]) => L.spotAt(words, x, y, 2)?.hz ?? null);
  check('the pointer is on a word anywhere in its line', same(on, [null, 700, 700, 700.5, 700.5, null, null]), JSON.stringify(on));

  // ---------- the page ----------
  const page = await t.open({ width: 1200, height: 800, storage: { wforient: 'vertical', wfspan: 'cw', ws: 'dx' } });
  /** The lines on the picture from the top, after the next frames have been drawn and the decoder has answered; `asked` is what it was told. */
  const lines = async (p = page) => {
    await p.waitForTimeout(250);
    return p.evaluate(() => {
      const { wf } = window.__cw;
      const text = (w) => w.letters.map((l) => l.text).join('');
      const rows = new Map();
      for (const s of wf.wordSpots) rows.set(s.y, [...(rows.get(s.y) ?? []), s]);
      const shown = [...rows].sort((a, b) => a[0] - b[0]).map(([y, words]) => ({ y, x: words[0].x, text: words.map(text).join(' '), hz: words[0].hz }));
      const all = wf.words.filter((l) => l.words).sort((a, b) => a.at_s - b.at_s);
      return { asked: JSON.parse(wf.lettersAsked), shown, text: all.map((l) => l.words.map(text).join(' ')).join(' '), kinds: [...new Set(all.flatMap((l) => l.words.map((w) => w.kind)))].sort().join() };
    });
  };
  const area = (id) => page.click(`#ws-${id}-btn`);
  const view = (v) =>
    page.evaluate((o) => {
      const sel = document.getElementById('wf-orient');
      sel.value = o;
      sel.dispatchEvent(new Event('change'));
    }, v);
  /** The texts that the next frame writes, with their places and colours; a second frame in that time writes the same ones. */
  const drawnTexts = () =>
    page.evaluate(async () => {
      const proto = CanvasRenderingContext2D.prototype;
      const real = proto.fillText;
      const texts = [];
      proto.fillText = function (text, x, y) {
        texts.push({ text: String(text), x, y, w: this.measureText(text).width, align: this.textAlign, font: this.font });
        return real.call(this, text, x, y);
      };
      window.__cw.wf.dirty = true;
      await new Promise((done) => setTimeout(done, 150));
      proto.fillText = real;
      return [...new Map(texts.map((q) => [JSON.stringify(q), q])).values()];
    });
  const picture = () => page.evaluate(() => ({ ...window.__cw.wf.picBox }));

  await page.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
  const first = await lines();
  const text = (await page.evaluate(() => window.__cwTest.text())).trim().replace(/\s+/g, ' ');
  check('the words are on from the start and say what the text says', first.text.length > 10 && text.endsWith(first.text), `${JSON.stringify(first.text)} / ${JSON.stringify(text)}`);
  check('a callsign has its colour', first.kinds === 'call,plain', first.kinds);
  const pic = await picture();
  const { lines: asked, ...rest } = first.asked;
  check('the decoder is asked for the vertical picture at 16 rows a second', same(rest, { columns_per_s: 16, picture: null }) && near(asked.width, 1200) && near(asked.row_h, pic.b / 256) && Math.abs(asked.lo_hz - 300) < 0.01 && Math.abs(asked.hi_hz - 1200) < 0.01 && asked.revised === true, JSON.stringify(first.asked));
  // 17 Hz beside the middle of the trace, at the height of the middle of the signal
  const trace = ((600 - 300) / 900) * 1200;
  const beside = first.shown.map((l) => l.x - trace - (17 / 900) * 1200);
  check('the lines stand beside the trace of their station', first.shown.length > 2 && beside.every((d) => Math.abs(d) <= 7), JSON.stringify(first.shown));
  const depths = await page.evaluate(() => {
    const { wf } = window.__cw;
    const rowH = wf.picBox.deep / 256;
    const at = new Map(wf.words.map((l) => [l.words[0].letters.map((x) => x.text).join('') + l.at_s, (256 - wf.placeOf(l.at_s) - l.ahead) * rowH]));
    return { want: [...at.values()].filter((d) => d < wf.picBox.b - 24).sort((a, b) => a - b), have: [...new Set(wf.wordSpots.map((s) => s.y))].filter((d) => d < wf.picBox.b - 24).sort((a, b) => a - b) };
  });
  check('... each at the height of its signal', depths.want.length > 1 && depths.want.length === depths.have.length && depths.want.every((d, i) => Math.abs(Math.max(L.LINE_TOP, d) - depths.have[i]) <= 0.51), JSON.stringify(depths));

  // the pointer on a word means the trace of its station, anywhere in its line; the text at the pointer stands at the top of the picture
  const target = await page.evaluate(() => {
    const r = document.getElementById('waterfall').getBoundingClientRect();
    const spots = window.__cw.wf.wordSpots;
    const i = spots.findIndex((s, k) => spots[k + 1]?.y === s.y && s.y > 20 && s.y < window.__cw.wf.picBox.b - 24);
    const [a, b] = [spots[i], spots[i + 1]];
    return { a: a.x + a.w / 2, gap: (a.x + a.w + b.x) / 2, end: b.x + b.w - 1, beyond: b.x + b.w + 30, y: a.y, left: r.left, top: r.top };
  });
  /** The tone in the field after a click at `x`, `y` of the canvas, from 700 Hz; `at` is the text at the pointer before it. */
  const clicked = async (x, y) => {
    await page.fill('#freq-input', '700');
    await page.dispatchEvent('#freq-input', 'change');
    await page.mouse.move(target.left + x, target.top + y);
    const at = (await drawnTexts()).filter((q) => /^\d+ Hz/.test(q.text) && q.font.startsWith('12px') && q.y < (pic.b * 2) / 3);
    await page.mouse.click(target.left + x, target.top + y);
    await page.waitForTimeout(150);
    return { hz: Number(await page.inputValue('#freq-input')), at };
  };
  for (const [name, x, y] of [['on a word', target.a, target.y], ['between two words', target.gap, target.y + 5], ['at the end of the line', target.end, target.y - 6]]) {
    const got = await clicked(x, y);
    check(`a click ${name} tunes to its station, and the text at the pointer says so`, got.hz === 600 && got.at.length === 1 && got.at[0].text === '600 Hz' && Math.abs(got.at[0].x + got.at[0].w + 5 - trace) <= 1, JSON.stringify(got));
  }
  const past = await clicked(target.beyond, target.y);
  const under = 300 + (target.beyond / 1200) * 900;
  check('past the end of the line the pointer means the tone under it', past.at.length === 1 && Math.abs(parseInt(past.at[0].text, 10) - under) <= 2 && Math.abs(past.hz - under) <= 5, JSON.stringify({ past, under }));
  check('the text at the pointer stands at the top of the picture, right of a pointer that is on no station', near(past.at[0].y, CURSOR_TEXT_H / 2) && Math.abs(past.at[0].x - target.beyond - 5) <= 1, JSON.stringify(past.at));
  const high = await clicked(900, 10);
  check('... and below a pointer that is there', high.at.length === 1 && near(high.at[0].y, 10 + CURSOR_TEXT_BELOW + CURSOR_TEXT_H / 2), JSON.stringify(high.at));
  await page.mouse.move(5, 5);
  await page.fill('#freq-input', '600');
  await page.dispatchEvent('#freq-input', 'change');

  // the labels stand at the axis; where a line of words would touch one it is not drawn
  const stand = async (markers) => {
    await page.evaluate((m) => window.__cw.wf.setMarkers(m, null), markers);
    const texts = await drawnTexts();
    return { labels: texts.filter((q) => /^SP9|^\+\d/.test(q.text) && q.font.startsWith('12px')), ...(await page.evaluate(() => ({ hits: window.__cw.wf.labelHits, spots: window.__cw.wf.wordSpots.map(({ x, y, w }) => [x, y - 7, x + w, y + 7]) }))) };
  };
  const at = (hz, channel, label) => ({ hz, channel, label, call: label });
  const alone = await stand([at(900, 1, 'SP9ABC')]);
  check('a label stands at the axis', alone.labels.length === 1 && near(alone.labels[0].y, pic.b - LABEL_FLOOR_H + 2) && same([alone.hits[0].y0, alone.hits[0].y1], [pic.b - LABEL_FLOOR_H, pic.b]), JSON.stringify([alone.labels, alone.hits, pic]));
  const close = await stand([1, 2, 3, 4, 5].map((k) => at(900 + k, k, `SP9AB${k}`)));
  const floors = close.hits.map((b) => (pic.b - b.y1) / LABEL_FLOOR_H);
  check('close labels go up floor by floor, as many as leave the newest rows free, and the others are counted at the axis', same(floors, [0, 1, 2].slice(0, floors.length)) && close.hits.at(-1).y0 >= FLASH_V_TOP + 6 && close.labels.some((q) => q.text === `+${5 - floors.length}` && near(q.y, pic.b - LABEL_FLOOR_H + 2)), JSON.stringify([floors, close.labels]));
  // on lower pictures there are fewer floors: the flash of a tone, on the newest rows, never stands on a label (UX38b-2)
  const low = await page.evaluate(async (flash) => {
    const { wf } = window.__cw;
    const out = [];
    for (const h of [80, 73, 56]) {
      wf.canvas.style.height = `${h}px`;
      wf.dirty = true;
      await new Promise((done) => setTimeout(done, 100));
      const tops = wf.labelHits.map((b) => b.y0);
      out.push([h, tops.length, tops.length === 1 || Math.min(...tops) >= flash]);
    }
    wf.canvas.style.height = '';
    return out;
  }, FLASH_V_TOP + 6);
  check('... also on a low picture', same(low, [[80, 3, true], [73, 2, true], [56, 1, true]]), JSON.stringify(low));
  const bare = await stand([]);
  const over = await stand([1, 2, 3].map((k) => at(600 + k, k, `SP9AB${k}`)));
  const touches = (b, h) => b[0] < h.x1 && b[2] > h.x0 && b[1] < h.y1 && b[3] > h.y0;
  const open = bare.spots.filter((b) => !over.hits.some((h) => touches(b, h)));
  check('no word stands under a label', over.hits.length === 3 && open.length > 0 && open.length < bare.spots.length && same(over.spots, open), JSON.stringify({ hits: over.hits, spots: over.spots, bare: bare.spots }));
  await page.evaluate(() => window.__cw.wf.setMarkers([{ hz: 600, channel: 0, label: '600 Hz' }], 600));

  // a banner over the top moves the picture down under itself: words, traces, the selection of a part; the labels stay
  const before = await lines();
  const label = await page.evaluate(() => ({ ...window.__cw.wf.labelHits[0] }));
  await page.evaluate(() => {
    const el = document.getElementById('alert-banner');
    el.hidden = false;
    document.getElementById('alert-banner-title').textContent = 'SP9XYZ';
  });
  const under_ = await lines();
  const banner = await page.evaluate(() => document.getElementById('alert-banner').offsetHeight);
  const moved = await picture();
  const still = await page.evaluate(() => ({ ...window.__cw.wf.labelHits[0] }));
  const [a, b] = [before.shown[0], under_.shown[0]];
  check('the picture begins under the banner of an alarm, with its words', banner > 20 && near(moved.t, banner) && near(moved.b, pic.b) && a.text === b.text && b.y - a.y === banner && b.x === a.x, JSON.stringify({ banner, moved, a, b }));
  check('... and the labels stay where they were', same(still, label), JSON.stringify([label, still]));
  const select = await page.evaluate((y) => {
    const { wf } = window.__cw;
    const { headS: clock } = wf;
    wf.headS = () => 100;
    const r = wf.canvas.getBoundingClientRect();
    const t = (yy) => wf.tfAt(r.left + 100, r.top + yy)?.t ?? null;
    const { t: top } = wf.picBox;
    const covered = [t(top + y), t(top - 5), wf.posOf(t(top + y), 600).y - top];
    wf.setCovered(0);
    wf.draw();
    const plain = t(y);
    wf.headS = clock;
    return { covered, plain, y };
  }, 20);
  check('... and a point of it means the time of its row; one under the banner means none', select.plain > 95 && select.plain < 100 && near(select.covered[0], select.plain) && select.covered[1] === null && Math.abs(select.covered[2] - select.y) < 1e-6, JSON.stringify(select));
  // on the low picture of Ragchew it leaves room for a line of words or a label, not for both: the words stay, and without them the label does
  const lowUnder = (letters) =>
    page.evaluate(async (on) => {
      const { wf } = window.__cw;
      const wanted = wf.lettersWanted;
      if (!on) wf.lettersWanted = () => null;
      wf.canvas.style.height = '84px';
      const out = [];
      for (const hidden of [true, false]) {
        document.getElementById('alert-banner').hidden = hidden;
        await new Promise((done) => setTimeout(done, 300));
        out.push({ seen: wf.picBox.b - wf.picBox.t, labels: wf.labelHits.length, words: wf.wordSpots.length });
      }
      wf.canvas.style.height = '';
      wf.lettersWanted = wanted;
      return out;
    }, letters);
  const [lowPlain, lowBanner] = await lowUnder(true);
  check('on a low picture under a banner the words stay and the labels wait', lowBanner.seen < 30 && lowBanner.words > 0 && lowBanner.labels === 0 && lowPlain.labels === 1 && lowPlain.words > 0, JSON.stringify([lowBanner, lowPlain]));
  const [barePlain, bareBanner] = await lowUnder(false);
  check('... and without the words the labels stay', bareBanner.words === 0 && bareBanner.labels === 1 && barePlain.labels === 1, JSON.stringify([bareBanner, barePlain]));
  await page.evaluate(() => { document.getElementById('alert-banner').hidden = true; });
  const back = await lines();
  check('without the banner it is back at the top', near((await picture()).t, 0) && same(back.shown, before.shown), JSON.stringify(back.shown));

  // the areas, the views, the looks and the setting
  const setLetters = (value) => withSettings(page, 'text', () => page.setChecked('#wf-letters', value));
  for (const id of ['contest', 'ragchew', 'dx']) {
    await area(id);
    const got = await lines();
    check(`the words stand in the area ${id}`, got.text === first.text && got.shown.length > 1, JSON.stringify(got.shown));
  }
  const none = (got) => got.asked.picture === null && got.asked.lines === null && got.shown.length === 0 && got.text === '';
  await area('learn');
  check('the Learn area has none: they would give the answer away', none(await lines()));
  await area('dx');
  await page.click('#mode-rtty-btn');
  const rtty = await lines();
  const pairs = (await drawnTexts()).filter((q) => /^(M \d+ Hz|S)$/.test(q.text));
  const { b: axis } = await picture();
  check('RTTY has none, and its labels stand at the axis', none(rtty) && pairs.length === 2 && pairs.every((q) => near(q.y, axis - LABEL_FLOOR_H + 2)), JSON.stringify([rtty.asked, pairs, axis]));
  await page.click('#mode-one-btn');
  await withSettings(page, 'text', () => page.selectOption('#wf-look', 'ridges'));
  check('the ridge look has none: its lines go over the whole picture', none(await lines()));
  await withSettings(page, 'text', () => page.selectOption('#wf-look', 'classic'));
  await setLetters(false);
  check('the setting turns them off', none(await lines()));
  await page.evaluate(() => window.__cwTest.workerMessage({ type: 'letters', json: '[{"channel":0,"x":20,"at_s":5,"ahead":0,"words":[{"kind":"plain","hz":600,"letters":[{"text":"E","uncertain":false}]}]}]' }));
  check('an answer that comes after they were turned off is dropped', (await lines()).text === '');
  await setLetters(true);
  check('... and on again', (await lines()).text === first.text);
  await view('horizontal');
  const lying = await page.evaluate(async () => {
    const { wf } = window.__cw;
    window.__cwTest.workerMessage({ type: 'letters', json: '[{"channel":0,"x":20,"at_s":5,"ahead":0,"words":[{"kind":"plain","hz":600,"letters":[{"text":"E","uncertain":false}]}]}]' });
    await new Promise((done) => setTimeout(done, 300));
    return { lines: wf.words.filter((w) => w.words).length, words: wf.words.length, asked: JSON.parse(wf.lettersAsked) };
  });
  check('the horizontal view has its letters on the traces, and drops an answer with lines', lying.lines === 0 && lying.words > 2 && lying.asked.lines === null && lying.asked.columns_per_s === 8, JSON.stringify(lying));
  await view('vertical');
  const again = await lines();
  check('... and the vertical one has its lines again', again.text === first.text && again.asked.columns_per_s === 16, JSON.stringify(again));
  check('no errors on the page', page.errors.length === 0, page.errors.join(' | '));

  // three stations at once, 150 Hz apart (the clip and its two images): the words of each stay in the gap to the next trace, no two lines touch, and the text
  // of the page has every word
  const several = await t.open({ width: 1280, height: 800, storage: { wforient: 'vertical', wfspan: 'cw', ws: 'contest' } });
  await several.evaluate(async () => {
    const samples = new Float32Array(await (await fetch('/clip/cq.f32')).arrayBuffer());
    const three = samples.map((v, i) => (v * (1 + 2 * Math.cos((2 * Math.PI * 150 * i) / 48000))) / 3);
    await window.__cwTest.feedPcm(three, 48000, { config: { mode: 'multi' } });
  });
  await several.waitForTimeout(300);
  const many = await several.evaluate(() => {
    const { wf, transcript } = window.__cw;
    const read = new Set(transcript.rows.flatMap((row) => row.chars.map((c) => c.shown).join('').split(' ')));
    const boxes = [...new Set(wf.wordSpots.map((s) => s.y))].flatMap((y) => {
      const of = new Map();
      for (const s of wf.wordSpots.filter((s) => s.y === y)) {
        const b = of.get(Math.round(s.hz / 20)) ?? [Infinity, y - 7, -Infinity, y + 7];
        of.set(Math.round(s.hz / 20), [Math.min(b[0], s.x), b[1], Math.max(b[2], s.x + s.w), b[3]]);
      }
      return [...of.values()];
    });
    const words = wf.wordSpots.map((s) => s.letters.map((l) => l.text).join(''));
    return { boxes, words, stations: new Set(wf.wordSpots.map((s) => Math.round(s.hz / 20))).size, odd: words.filter((w) => !read.has(w)) };
  });
  const cross = many.boxes.filter((p, i) => many.boxes.some((q, k) => k !== i && p[0] < q[2] - 1 && q[0] < p[2] - 1 && p[1] < q[3] - 1 && q[1] < p[3] - 1));
  check('several stations write at once and no two lines touch', many.stations === 3 && many.words.length >= 9 && cross.length === 0, JSON.stringify(many));
  check('every word on the picture is a word of the text', many.odd.length === 0, JSON.stringify(many.odd));
} catch (e) {
  check('the test ran to its end', false, e.stack);
}
await t.finish();
