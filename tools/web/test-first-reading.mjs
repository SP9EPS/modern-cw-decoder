// T67.16 (SPEC §35 "Karty: oznaczenie"): a value of the exchange card that the second opinion put there is underlined as a changed word of the text, and what the
// card showed there first stands after it, small and struck through. While the second opinion has not judged a value, the heading of the card says "1st reading",
// and the list of callsigns that something may come. Nothing on the card moves and the card does not grow (RU-15), in every look of the card.
// The marks here are made up; what the decoder gives is tested in crates/cw-web/tests/second_opinion.rs.
// T67.20 (SPEC §18 "Znak z listy"): a callsign that the card took from the list has dots under it, and its tip says what the card has read itself.
// usage: node tools/web/test-first-reading.mjs
import { start } from './harness.mjs';
import { firstTip } from '../../web/cards.js';

const t = await start('first-reading');
const { check } = t;

const area = (call, report, field, more = {}) => ({ call, to: null, report, field, field_display: field, times: 1, alts: [], zone_ok: null, zone_note: null, ...more });
const mark = (text, second = true) => ({ text, second });
const cards = (run, caller, more = {}) => ({
  workspace: 'contest', calls: [], channel_calls: [], dx: null, notes: null,
  exchange: { caption: 'zone', ...caller, sender: true, run, caller, swapped: false, swappable: true, previous: [{ clock: '12:00:00', call: 'S52AB', report: '5NN', field: '14' }], ...more },
});
/** The same cards as they are without a second opinion. */
const bare = (d) => JSON.parse(JSON.stringify(d, (k, v) => (['first', 'unjudged', 'calls_wait', 'read'].includes(k) ? undefined : v)));

const wrongZone = { field_display: 'A5 (15)', zone_ok: false, zone_note: { zone: 15, call: 'DL1ABC', allowed: [14] }, times: 3 };
const SCENES = {
  usual: cards(area('DL1ABC', '5NN', '14'), area('OK1ABC', '5NN', '15', { first: { call: mark('OK1ABE'), field: mark('14') } })),
  counted: cards(area('DL1ABC', '5NN', '14', { times: 2 }), area('OK1ABC', '5NN', '15', { times: 2, first: { call: mark('OK1ABE'), report: mark('5NE'), field: mark('14') } })),
  crowded: cards(
    area('DL1ABC', '5NN', 'A5', { ...wrongZone, first: { call: mark('DL1ABE'), field: mark('AE') } }),
    area('SP9ABC/P', '5NN', '15', { alts: ['14'], first: { call: mark('E SP9 ABE/P TEST TEST TEST TEST'), report: mark('5NNTEST TEST TEST'), field: mark('1S') } }),
  ),
  unknown: cards(area('?', '5NN', '14', { to: 'S52AB', first: { field: mark('1S') } }), area(null, null, null)),
  serial: cards(area('DL1ABC', '5NN', '14'), area('OK1ABC', '599', '15', { field2: 'NY', first: { call: mark(''), field: mark('1S'), field2: mark('NQ') } }), { two_fields: true }),
};
/** The callsign of the caller is one of the list; the second opinion read its field. */
const LISTED = cards(area('DL1ABC', '5NN', '14'), area('OK1ABC', '5NN', '15', { read: 'OK1AEE', first: { field: mark('1U') } }));
/** The second opinion has judged the callsign of the run station and has not judged its report, its field and the caller. */
const EARLY = cards(area('DL1ABC', '5NN', '14', { first: { call: mark('DL1ABE') }, unjudged: ['report', 'field'] }), area('OK1ABC', null, null, { unjudged: ['call'] }));

/** What the card looks like: the places of everything that was there before the marks, and the first readings with what they stand on. */
const look = () => {
  const box = (e) => { const r = e.getBoundingClientRect(); return [r.left, r.top, r.width, r.height].map((v) => Math.round(v * 10) / 10); };
  const card = document.getElementById('card-exchange');
  const parts = 'h2, .xsteps *, .xarea, .area-caprow *, .xf, .xf .cap, button.big, .sent, .warn-mark, .addressee, .subrow, .subrow *, .xinfo, .xinfo *, #exchange-previous, #exchange-previous li';
  const still = [...card.querySelectorAll(parts)].map((e) => `${e.tagName} ${e.classList[0] ?? e.id} ${box(e)}`);
  /** The y of the baseline of the letters of an element. */
  const baseline = (e) => {
    const p = document.createElement('span');
    p.style.cssText = 'display:inline-block;width:0;height:0';
    e.append(p);
    const y = p.getBoundingClientRect().bottom;
    p.remove();
    return y;
  };
  const meets = (a, b) => a.left < b.right - 0.5 && b.left < a.right - 0.5 && a.top < b.bottom - 0.5 && b.top < a.bottom - 0.5;
  const line = getComputedStyle(card.querySelector('.first-line') ?? card).display === 'flex';
  const firsts = [...card.querySelectorAll(line ? '.first-line .first' : '.first-room .first')].map((s) => {
    const room = s.closest('.first-line, .first-room');
    const [r, k, a] = [s.getBoundingClientRect(), room.getBoundingClientRect(), s.closest('.xarea')];
    const big = line ? a.querySelector('button.big') : room.parentElement.querySelector('button.big');
    const css = getComputedStyle(s);
    const seen = r.width > 0 && r.top < k.bottom - 1 && r.left < k.right - 1;
    const shown = { left: r.left, top: r.top, right: Math.min(r.right, k.right), bottom: Math.min(r.bottom, k.bottom) };
    const others = [...a.querySelectorAll('button.big, .sent, .warn-mark, .xinfo > *, .addressee, .subrow, .cap')].filter((e) => e.getBoundingClientRect().width > 1);
    const around = (line ? a : s.closest('.xf')).getBoundingClientRect();
    return {
      text: s.textContent,
      seen,
      cut: r.right > k.right + 0.5 || s.scrollWidth > s.clientWidth + 1,
      over: others.filter((e) => meets(shown, e.getBoundingClientRect())).map((e) => e.className),
      inside: shown.left >= around.left - 0.5 && shown.right <= around.right + 0.5 && shown.top >= around.top - 0.5 && shown.bottom <= around.bottom + 0.5,
      after: r.left >= big.getBoundingClientRect().right,
      level: Math.abs(baseline(s) - baseline(big)),
      struck: css.textDecorationLine === 'line-through',
      size: parseFloat(css.fontSize),
      dim: css.color,
      hidden: s.getAttribute('aria-hidden'),
      title: s.title,
    };
  });
  const under = (e) => { const c = getComputedStyle(e); return [c.textDecorationLine, c.textDecorationColor, c.textDecorationThickness, c.textUnderlineOffset].join(' '); };
  const dotted = (e) => { const c = getComputedStyle(e); return c.textDecorationLine === 'underline' && c.textDecorationStyle === 'dotted'; };
  const values = [...card.querySelectorAll('button.big')].map((b) => ({ text: b.textContent, rev: b.classList.contains('rev'), listed: dotted(b), under: under(b), title: b.title, name: b.getAttribute('aria-label'),
    dots: b.scrollWidth > b.clientWidth && getComputedStyle(b).textOverflow === 'ellipsis', out: b.getBoundingClientRect().right - b.closest('.xf').getBoundingClientRect().right }));
  // "1st reading" in the heading: there only where it is whole
  const [mark, chip] = [card.querySelector('#exchange-first'), card.querySelector('#exchange-first > span')];
  const [m, c] = [mark.getBoundingClientRect(), chip.getBoundingClientRect()];
  const beside = [...card.querySelectorAll('.card-head > *')].filter((e) => e !== mark && e.getBoundingClientRect().width > 0);
  const head = {
    shown: c.width > 0 && c.top < m.bottom - 1,
    whole: c.right <= m.right + 0.5 && c.bottom <= m.bottom + 0.5 && c.top >= m.top - 0.5,
    over: beside.filter((e) => meets(c, e.getBoundingClientRect())).map((e) => e.id || e.tagName),
    text: chip.textContent,
    title: chip.title,
    gap: c.left - card.querySelector('h2').getBoundingClientRect().right,
    rest: beside.filter((e) => e.id !== 'exchange-swapped').map((e) => `${e.id || e.tagName} ${box(e)}`),
  };
  return { height: card.getBoundingClientRect().height, still, firsts, values, line, head };
};

const draw = async (page, d) => {
  await page.evaluate((x) => window.__cw.sideCards.update(x), d);
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  return page.evaluate(look);
};

try {
  // the tip: whose reading it is, then the first one
  const words = { rev_second: 'druga opinia', rev_nothing: 'nic', rev_raw: (x) => `surowo: ${x}` };
  const say = (k, ...a) => (typeof words[k] === 'function' ? words[k](...a) : words[k]);
  check('the tip of a value of the second opinion has its name and the first reading', firstTip(mark('OK1ABE'), say) === 'druga opinia\nsurowo: OK1ABE');
  check('... and says so when the first reading had nothing', firstTip(mark(''), say) === 'druga opinia\nsurowo: nic');
  check('the tip of a value that the context changed has the first reading alone', firstTip(mark('OK1ABE', false), say) === 'surowo: OK1ABE');

  // every look of the card: tall, a step tighter, one line per area, the phone
  const sizes = [[1400, 900], [1000, 900], [1200, 700], [900, 600], [390, 844]];
  await t.each(sizes, async ([width, height], check) => {
    const page = await t.open({ width, height, storage: { ws: 'contest' } });
    if (width < 760) await page.click('#side-toggle');
    const at = `${width}x${height}`;
    for (const [name, d] of Object.entries(SCENES)) {
      const before = await draw(page, bare(d));
      const after = await draw(page, d);
      const moved = after.still.filter((x, i) => x !== before.still[i]);
      check(`${at} ${name}: nothing moves and the card is as high as before`, before.still.length > 15 && moved.length === 0 && after.still.length === before.still.length && after.height === before.height, JSON.stringify([before.height, after.height, moved.slice(0, 4), before.still.filter((x, i) => x !== after.still[i]).slice(0, 4)]));
      const seen = after.firsts.filter((f) => f.seen);
      const bad = seen.filter((f) => !(f.struck && f.size >= 10 && f.size <= 12 && f.inside && f.after && f.over.length === 0 && f.level < 1 && f.hidden === 'true'));
      check(`${at} ${name}: a first reading is small, struck through, after its value on the same baseline and over nothing`, after.firsts.length > 0 && bad.length === 0, JSON.stringify(bad));
      check(`${at} ${name}: without a mark nothing says anything of it`, before.firsts.length === 0 && before.values.every((v) => !v.rev && !v.name.includes('surowo') && !v.title.includes('surowo')));
    }
    const usual = await draw(page, SCENES.usual);
    // in the one line of a low window the field comes first, which nobody can guess
    const order = usual.line ? ['14', 'OK1ABE'] : ['OK1ABE', '14'];
    check(`${at}: the first readings of a usual exchange are there whole`, JSON.stringify(usual.firsts.map((f) => [f.text, f.seen, f.cut])) === JSON.stringify(order.map((x) => [x, true, false])), JSON.stringify(usual.firsts));
    const [run, caller] = [usual.values.slice(0, 3), usual.values.slice(3)];
    check(`${at}: only the values that the second opinion read are underlined`, run.every((v) => !v.rev) && JSON.stringify(caller.map((v) => v.rev)) === '[true,false,true]', JSON.stringify(usual.values));
    const plain = await draw(page, bare(SCENES.crowded));
    const crowded = await draw(page, SCENES.crowded);
    // a line of its own: a zone that does not fit the callsign, and in the one line of a low window the value that has another reading ("or: 14")
    const kept = crowded.values.map((v, i) => v.under === plain.values[i].under);
    check(`${at}: a marked value that has a line of its own keeps it`, JSON.stringify(kept) === JSON.stringify([false, true, true, false, false, crowded.line]) && crowded.values[2].under.startsWith('underline'), JSON.stringify([plain.values, crowded.values]));
    check(`${at}: each of them has the first reading in its tip`, ['DL1ABE', 'AE', 'E SP9 ABE/P TEST TEST TEST TEST', '5NNTEST TEST TEST', '1S'].every((x) => crowded.values.some((v) => v.title.startsWith(`druga opinia\nsurowo: ${x}\n`))), JSON.stringify(crowded.values));
    const long = crowded.firsts.find((f) => f.text.startsWith('E SP9'));
    check(`${at}: a long first reading is cut where its line ends, the callsign in the one line is whole or not there`, crowded.line ? !long.seen : long.cut && (!long.seen || long.inside), JSON.stringify(long));
    // the column of the callsign is seven characters wide in a low window: a longer one has smaller letters there, so eight are whole (T67.50, `/P`);
    // what is longer still does not look like a shorter one: it ends with "…" and stands whole at the head of its tip
    const portable = crowded.values[3];
    check(`${at}: a callsign of eight characters is whole`, portable.text === 'SP9ABC/P' && portable.out < 0.5 && !portable.dots, JSON.stringify(portable));
    const button = page.locator('.xarea.caller button.big').first();
    await button.hover();
    check(`${at}: ... so its tip does not begin with it`, (await button.getAttribute('title')).startsWith('druga opinia\nsurowo: E SP9 ABE/P'), await button.getAttribute('title'));
    const longCall = 'VP2E/SP9ABC/QRP';
    const scene = structuredClone(SCENES.crowded);
    scene.exchange.caller.call = longCall;
    const fifteen = (await draw(page, scene)).values[3];
    check(`${at}: one of fifteen is whole, or ends with "…" inside its column in a low window`, fifteen.text === longCall && fifteen.out < 0.5 && fifteen.dots === crowded.line, JSON.stringify(fifteen));
    await page.mouse.move(0, 0);
    await button.hover();
    const head = `${crowded.line ? `${longCall}\n` : ''}druga opinia\nsurowo: E SP9 ABE/P`;
    check(`${at}: its tip begins with the whole callsign only where the column cuts it`, (await button.getAttribute('title')).startsWith(head), await button.getAttribute('title'));
    // a callsign of the list
    const [own, listed] = [await draw(page, bare(LISTED)), await draw(page, LISTED)];
    // T67.46d: the callsign itself is smaller, with what the card has read under it
    const moved = listed.still.filter((x, i) => x !== own.still[i]);
    check(`${at}: a callsign of the list moves nothing, and has dots under it instead of the line of the second opinion`, listed.height === own.height && moved.length === 1 && moved[0].startsWith('BUTTON big') && JSON.stringify(listed.values.map((v) => [v.listed, v.rev])) === '[[false,false],[false,false],[false,false],[true,false],[false,false],[false,true]]' && own.values.every((v) => !v.listed), JSON.stringify([listed.height - own.height, moved]));
    check(`${at}: nothing stands beside it`, JSON.stringify(listed.firsts.map((f) => f.text)) === '["1U"]', JSON.stringify(listed.firsts));
    // T67.46d: what the card has read stands under the callsign, small and whole, and no frame or tip says that the callsign is sure
    const under = await page.evaluate(() => {
      const read = document.querySelector('.xarea.caller .read-as');
      const [r, c, a] = [read, read.parentElement.querySelector('button.big'), read.closest('.xarea')].map((e) => e.getBoundingClientRect());
      return { text: read.textContent, whole: read.scrollWidth <= read.clientWidth, small: parseFloat(getComputedStyle(read).fontSize), left: Math.abs(r.left - c.left), below: r.top >= c.bottom - 2, inside: r.bottom <= a.bottom && r.height > 0,
        n: document.querySelectorAll('.read-as').length, tap: read.parentElement.getBoundingClientRect().height, hit: document.elementFromPoint(r.left + 3, r.top + r.height / 2)?.classList.contains('big'), sure: read.closest('.xarea').classList.contains('call-sure'), tip: read.closest('.xf').querySelector('.cap').title, run: document.querySelector('.xarea.run').classList.contains('call-sure') };
    });
    check(`${at}: what the card has read stands under the callsign of the list, small and whole`, under.text === 'OK1AEE' && under.n === 1 && under.whole && under.small >= 10 && under.small <= 12 && under.left < 1 && under.below && under.inside && under.tap >= 20 && under.hit !== false, JSON.stringify(under));
    // T67.50 b3: rows of ink of the callsign, its dots and the small callsign on a picture; the dots and the small callsign are 3 px apart at least
    const row = page.locator('.xarea.caller .has-read');
    const place = await row.boundingBox();
    const shot = await page.screenshot({ clip: { x: place.x, y: place.y - 1, width: 40, height: 26 }, scale: 'device' });
    const ink = await page.evaluate(async ([b64, high]) => {
      const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
      const ctx = Object.assign(document.createElement('canvas'), { width: bmp.width, height: bmp.height }).getContext('2d');
      ctx.drawImage(bmp, 0, 0);
      const { data } = ctx.getImageData(0, 0, bmp.width, bmp.height);
      const at = (x, y) => data[4 * (y * bmp.width + x) + 1];
      const runs = [];
      for (let y = 0; y < bmp.height; y++) {
        let on = false;
        for (let x = 0; x < bmp.width; x++) on ||= Math.abs(at(x, y) - at(bmp.width - 1, 0)) > 40;
        const last = runs.at(-1);
        if (on && last && last[1] === y) last[1] = y + 1;
        else if (on) runs.push([y, y + 1]);
      }
      return runs.map((r) => r.map((y) => (y * high) / bmp.height));
    }, [shot.toString('base64'), 26]);
    check(`${at}: at least 3 px between the dots and what the card has read, whose letters are whole`, ink.length >= 2 && ink.at(-1)[0] - ink.at(-2)[1] >= 2.9 && ink.at(-1)[1] - ink.at(-1)[0] >= 6, JSON.stringify(ink));
    check(`${at}: nothing says that a callsign of the list is sure`, !under.sure && under.tip === 'niepewne' && under.run, JSON.stringify(under));
    // the first readings that the second opinion has not judged yet
    const without = await draw(page, bare(EARLY));
    const early = await draw(page, EARLY);
    check(`${at}: "1st reading" moves nothing`, early.height === without.height && JSON.stringify(early.still) === JSON.stringify(without.still), JSON.stringify(early.still.filter((x, i) => x !== without.still[i])));
    check(`${at}: it stands whole beside the title, over nothing`, early.head.shown && early.head.whole && early.head.over.length === 0 && early.head.text === '1. odczyt' && Math.abs(early.head.gap - 8) < 1 && !without.head.shown, JSON.stringify([without.head, early.head]));
    check(`${at}: no page errors`, page.errors.length === 0, page.errors.join(' | '));
    await page.shot(`t6716-first-${at}.png`);
    await page.context().close();
  });

  const page = await t.open({ width: 1400, height: 900, storage: { ws: 'contest' }, init: () => {
    window.__clip = [];
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async (x) => void window.__clip.push(x) } });
  } });
  const usual = await draw(page, SCENES.usual);
  const call = usual.values[3];
  const copy = usual.values[0].title;
  check('the tip of the value: the second opinion and the first reading, then how to copy it', copy !== '' && call.title === `druga opinia\nsurowo: OK1ABE\n${copy}`, JSON.stringify([copy, call.title]));
  check('a reader hears the same after the value', call.name.endsWith(': OK1ABC, druga opinia, surowo: OK1ABE'), call.name);
  check('the first reading has the tip too', usual.firsts[0].title === 'druga opinia\nsurowo: OK1ABE', JSON.stringify(usual.firsts[0].title));
  await page.click('.xarea.caller button.big >> nth=0');
  check('a click copies the value alone', (await page.evaluate(() => window.__clip.at(-1))) === 'OK1ABC');
  // the first reading had nothing there: underlined, and nothing beside it
  const nothing = await draw(page, SCENES.serial);
  check('a value where the first reading had nothing is underlined alone', nothing.values[4].rev && nothing.values[4].title === `druga opinia\nsurowo: nic\n${copy}` && !nothing.firsts.some((f) => f.text === ''), JSON.stringify(nothing.values[4]));
  check('the second field has its mark', nothing.values[7].rev && nothing.values[7].text === 'NY' && nothing.firsts.some((f) => f.text === 'NQ' && f.seen), JSON.stringify(nothing));
  // the context changed it, not the second decoder
  const context = await draw(page, cards(area('DL1ABC', '5NN', '14', { first: { call: mark('DL1ABE', false) } }), area(null, null, null)));
  check('a value that the context changed has no second opinion in its tip', context.values[0].rev && context.values[0].title === `surowo: DL1ABE\n${copy}`, JSON.stringify(context.values[0]));
  check('`?` and a dash have no mark', (await draw(page, cards(area('?', null, null, { first: { call: mark('E') } }), area(null, null, null, { first: { call: mark('E'), report: mark('E'), field: mark('E') } })))).values.every((v) => !v.rev));

  // a callsign of the list: its tip and its name say what the card has read itself, and a click copies the one that is shown
  const listed = (await draw(page, LISTED)).values[3];
  check('the tip of a callsign of the list says what the card has read, then how to copy it', listed.title === `słyszany tu wcześniej; tym razem karta odczytała OK1AEE\n${copy}`, listed.title);
  check('... a reader hears the same after the callsign', listed.name.endsWith(': OK1ABC, słyszany tu wcześniej; tym razem karta odczytała OK1AEE'), listed.name);
  await page.click('.xarea.caller button.big >> nth=0');
  check('... a click copies the callsign of the list', (await page.evaluate(() => window.__clip.at(-1))) === 'OK1ABC');
  const told = 'skopiowano OK1ABC (słyszany wcześniej; karta odczytała OK1AEE)';
  await page.waitForFunction((x) => window.__cw.flash?.text === x, told);
  await page.click('.xarea.run button.big >> nth=0');
  await page.waitForFunction(() => window.__cw.flash?.text.includes('DL1ABC'));
  check('... and the message says what the card has read, of that callsign only', (await page.evaluate(() => window.__cw.flash.text)) === 'skopiowano DL1ABC');
  await page.evaluate(() => document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'C', ctrlKey: true, shiftKey: true, bubbles: true })));
  await page.waitForFunction((x) => window.__cw.flash?.text === x, told);
  check('... the key of the newest callsign says it too', (await page.evaluate(() => window.__clip.at(-1))) === 'OK1ABC');
  const both = await draw(page, cards(area('DL1ABC', '5NN', '14'), area('OK1ABC', '5NN', '15', { read: 'OK1AEE', first: { call: mark('OK1AEE') }, unjudged: ['call'] })));
  check('... it is of neither of the two readings', both.values[3].title === listed.title && both.values[3].listed && !both.values[3].rev && both.firsts.length === 0, JSON.stringify(both.values[3]));

  // a value that the second opinion has not judged yet says so in its tip, in its name and in the message of the copy
  const early = await draw(page, EARLY);
  const tips = early.values.map((v) => v.title);
  const soon = `pierwszy odczyt; druga opinia za chwilę\n${copy}`;
  check('the tip of a value that is not judged yet says so', JSON.stringify(tips) === JSON.stringify([`druga opinia\nsurowo: DL1ABE\n${copy}`, soon, soon, soon, copy, copy]), JSON.stringify(tips));
  check('... and its name', early.values[1].name.endsWith(': 5NN, pierwszy odczyt') && early.values[0].name.endsWith('surowo: DL1ABE') && !early.values[4].name.includes('odczyt'), JSON.stringify(early.values.map((v) => v.name)));
  check('... and the tip of "1st reading"', early.head.title === 'pierwszy odczyt; druga opinia za chwilę', early.head.title);
  const flash = () => page.evaluate(() => window.__cw.flash?.text);
  const newest = () => page.evaluate(() => document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'C', ctrlKey: true, shiftKey: true, bubbles: true })));
  await page.click('.xarea.caller button.big >> nth=0');
  await page.waitForFunction(() => window.__cw.flash?.text.includes('OK1ABC'));
  check('a click copies the callsign alone and says that it is the first reading', (await page.evaluate(() => window.__clip.at(-1))) === 'OK1ABC' && (await flash()) === 'skopiowano OK1ABC (pierwszy odczyt)', await flash());
  await page.click('.xarea.run button.big >> nth=0');
  await page.waitForFunction(() => window.__cw.flash?.text.includes('DL1ABC'));
  check('... not of one that is judged', (await flash()) === 'skopiowano DL1ABC', await flash());
  await newest();
  await page.waitForFunction(() => window.__cw.flash?.text.includes('OK1ABC'));
  check('... the key of the newest callsign the same', (await flash()) === 'skopiowano OK1ABC (pierwszy odczyt)', await flash());
  await draw(page, SCENES.usual);
  await newest();
  await page.waitForFunction(() => !window.__cw.flash?.text.includes('('));
  check('... and when it is judged', (await flash()) === 'skopiowano OK1ABC', await flash());

  // "1st reading" in every language and at every width of the panel: whole or not there, over nothing; the rest of the heading stays where it is, and only the
  // note of a swap has less room
  await page.evaluate(() => { window.__cw.state = 'running'; }); // (the note of a swap is there only then)
  const langs = await page.$$eval('#lang-select option', (els) => els.map((e) => e.value));
  const swapped = (d) => ({ ...d, exchange: { ...d.exchange, swapped: true } });
  const bad = [];
  const missing = [];
  for (const lang of langs) {
    await page.setLang(lang);
    for (const width of [200, 248, 300, 380, 520]) {
      await page.evaluate((w) => { const c = document.getElementById('card-exchange'); c.style.boxSizing = 'border-box'; c.style.width = `${w}px`; }, width);
      for (const turn of [(d) => d, swapped]) {
        const [plain, now] = [await draw(page, turn(bare(EARLY))), await draw(page, turn(EARLY))];
        const still = JSON.stringify(plain.head.rest) === JSON.stringify(now.head.rest) && plain.height === now.height;
        if (!still || (now.head.shown && (!now.head.whole || now.head.over.length > 0))) bad.push([lang, width, plain.head, now.head]);
        if (!now.head.shown) missing.push(`${lang} ${width}`);
      }
    }
  }
  check('"1st reading" is whole or not there in every language and width, and moves nothing', langs.length === 16 && bad.length === 0, JSON.stringify(bad.slice(0, 3)));
  check('... it is there in every language in a panel of 380 pixels, in Polish and English also at 300', missing.every((x) => Number(x.split(' ')[1]) < 380 && !/^(pl|en) 3/.test(x)), missing.join(', '));
  await page.setLang('pl');
  await page.evaluate(() => { document.getElementById('card-exchange').style.width = ''; window.__cw.state = 'idle'; });
  await draw(page, EARLY);
  await page.click('#exchange-fold');
  check('a folded card shows no value and says nothing', !(await page.evaluate(look)).head.shown);
  await page.click('#exchange-fold');

  // the one line of a low window, at every width: the number first, then the callsign, which is whole or not there
  const low = await t.open({ width: 1200, height: 700, storage: { ws: 'contest' } });
  await draw(low, SCENES.usual);
  const seen = [];
  for (let width = 90; width <= 360; width += 3) {
    await low.evaluate((w) => { document.getElementById('exchange-fields').style.width = `${w}px`; }, width);
    const { firsts, line } = await low.evaluate(look);
    const there = firsts.filter((f) => f.seen).map((f) => `${f.text}${f.cut ? ' cut' : ''}`).join(' ') + (line ? '' : ' not one line');
    if (seen.at(-1) !== there) seen.push(there);
  }
  check('in the one line the number comes first, and a callsign is whole or not there', JSON.stringify(seen) === '["","14","14 OK1ABE"]', JSON.stringify(seen));
  await low.context().close();

  // the list of callsigns: it says that it waits, in its place when it is empty and with a pale ellipsis after the heading when it is not
  const chip = (call) => ({ id: 7, call, count: 2, exact: true, partial: false, country: 'Germany', prefix: 'DL', alts: [], min_conf: 0.9, t_last: 1 });
  const list = (calls, waits) => page.evaluate(async ([d, c, w]) => {
    window.__cw.sideCards.update({ ...d, calls: c, ...(w ? { calls_wait: true } : {}) });
    await new Promise((r) => requestAnimationFrame(r));
    const box = (e) => { const r = e.getBoundingClientRect(); return [r.left, r.top, r.width, r.height].map((v) => Math.round(v * 10) / 10); };
    const dots = document.getElementById('calls-wait');
    const body = document.getElementById('calls-list');
    const [title, at] = [document.getElementById('calls-title').getBoundingClientRect(), dots.getBoundingClientRect()];
    return { empty: body.childElementCount === 0 ? body.dataset.empty : '', dots: !dots.hidden, tip: dots.title, name: dots.getAttribute('aria-label'), after: at.left >= title.right && at.top < title.bottom && at.bottom > title.top,
      still: ['#calls-card', '#calls-title', '#calls-sort', '#calls-list button', '.transcript-wrap'].map((s) => document.querySelector(s)).filter(Boolean).map(box) };
  }, [SCENES.usual, calls, waits]);
  const [none, waiting] = [await list([], false), await list([], true)];
  check('an empty list says that it waits', none.empty === 'brak' && waiting.empty === 'czekam na drugą opinię…' && !none.dots && !waiting.dots && JSON.stringify(none.still) === JSON.stringify(waiting.still), JSON.stringify([none, waiting]));
  const [plain, more] = [await list([chip('DL1ABC')], false), await list([chip('DL1ABC')], true)];
  check('one with callsigns has an ellipsis after the heading, which moves nothing', !plain.dots && more.dots && more.after && more.tip === 'czekam na drugą opinię…' && more.name === more.tip && plain.still.length === 5 && JSON.stringify(plain.still) === JSON.stringify(more.still), JSON.stringify([plain, more]));
  const unknown = await list([chip('D???B')], true);
  check('... one whose callsigns are too unknown to show is an empty one', unknown.empty === 'czekam na drugą opinię…' && !unknown.dots, JSON.stringify(unknown));
  // the pointer on the list holds the chips, not the ellipsis
  await list([chip('DL1ABC')], false);
  await page.hover('#calls-list button.chip');
  const held = [await list([chip('DL1ABC'), { ...chip('OK1ABC'), id: 8 }], true), await list([chip('DL1ABC'), { ...chip('OK1ABC'), id: 8 }], false)];
  check('... it comes and goes also while the chips are held', held[0].dots && !held[1].dots && (await page.$$('#calls-list button.chip')).length === 1, JSON.stringify(held));
  await page.mouse.move(5, 5);

  // the underline is that of a changed word of the text, in every theme, and the first reading is as pale as the captions
  for (const theme of ['dark', 'light', 'contrast', 'night']) {
    await draw(page, SCENES.usual);
    const same = await page.evaluate((th) => {
      document.documentElement.dataset.theme = th;
      const probe = document.createElement('div');
      probe.innerHTML = '<span class="txt"><span class="rev">x</span></span><span style="color: var(--text-dim)">x</span>';
      document.body.append(probe);
      const line = (e) => { const c = getComputedStyle(e); return [c.textDecorationLine, c.textDecorationStyle, c.textDecorationColor, c.textDecorationThickness, c.textUnderlineOffset, c.textDecorationSkipInk].join(' '); };
      const values = document.querySelectorAll('.xarea.caller button.big');
      const out = { text: line(probe.querySelector('.rev')), card: line(values[0]), field: line(values[2]), plain: line(values[1]), dim: getComputedStyle(probe.lastChild).color, first: getComputedStyle(document.querySelector('.first')).color, own: getComputedStyle(values[0]).color === getComputedStyle(document.querySelector('.xarea.run button.big')).color };
      probe.remove();
      return out;
    }, theme);
    check(`${theme}: the line under the value is that of a changed word in the text`, same.text === same.card && same.text === same.field && same.text !== same.plain && same.text.startsWith('underline'), JSON.stringify(same));
    check(`${theme}: the value keeps its colour, the first reading has that of the captions`, same.own && same.first === same.dim, JSON.stringify(same));
    await draw(page, LISTED);
    const dots = await page.evaluate((th) => {
      const [run, caller] = ['run', 'caller'].map((a) => getComputedStyle(document.querySelector(`.xarea.${a} button.big`)));
      // where the pale colour is hard to see they have that of the text, as the mark of a dimmed transmission
      const probe = document.body.appendChild(document.createElement('i'));
      probe.style.color = `var(--text${th === 'contrast' || th === 'night' ? '' : '-dim'})`;
      const ink = getComputedStyle(probe).color;
      probe.remove();
      return { line: `${caller.textDecorationLine} ${caller.textDecorationStyle}`, ink: caller.textDecorationColor === ink, own: caller.color === run.color, plain: run.textDecorationLine };
    }, theme);
    check(`${theme}: the dots under a callsign of the list are as pale as the captions, or have the colour of the text, and it keeps its colour`, JSON.stringify(dots) === '{"line":"underline dotted","ink":true,"own":true,"plain":"none"}', JSON.stringify(dots));
  }
  await page.evaluate(() => (document.documentElement.dataset.theme = 'dark'));

  // the cards per channel: the marks are those of the channel that is shown; the list of channels, the previous exchanges and the one-line form have none
  const channel = (id, hz, run, caller) => ({ channel: id, hz, run, caller, row: { run: `${run.call} ${run.field ?? ''}`.trim(), caller: caller.call ?? '–', run_warn: false, caller_warn: false, warn: false }, previous: [], swapped: false, swappable: true, closed_for: null, was: [] });
  const two = SCENES.usual;
  two.exchange.follow = 0;
  two.exchange.channels = [
    channel(0, 600, two.exchange.run, two.exchange.caller),
    channel(1, 700, area('S52AB', null, null, { first: { call: mark('S52AE') } }), area(null, null, null)),
  ];
  const first = await draw(page, two);
  await page.click('button.chan[data-ch="1"]');
  const other = await draw(page, two);
  check('the card of a channel has the marks of that channel', JSON.stringify([first, other].map((x) => x.firsts.map((f) => f.text))) === '[["OK1ABE","14"],["S52AE"]]', JSON.stringify([first.firsts, other.firsts]));
  const elsewhere = await page.evaluate(() => ({
    outside: [...document.querySelectorAll('.first')].filter((s) => !s.closest('#card-exchange .xarea')).length,
    rest: ['exchange-channels', 'exchange-previous', 'exchange-line'].map((id) => document.getElementById(id)?.textContent ?? '').join(' '),
  }));
  check('... and no other place has one', elsewhere.outside === 0 && elsewhere.rest.includes('S52AB') && !/OK1ABE|S52AE/.test(elsewhere.rest), JSON.stringify(elsewhere));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));

  // the callsigns of the list in the lines of text: the list of the channels and the one-line form have the dots and the tip too, the queue names that of the card
  {
    const channel = (id, hz, run, caller) => ({ channel: id, was: [], hz, t_last: 1, closed_for: null, row: { run: `${run.call} 14`, caller: caller.call, warn: false, run_warn: true, caller_warn: false }, run, caller, previous: [], swapped: false, swappable: false });
    const from = area('OK1ABC', '5NN', '14', { read: 'OK1AEE' });
    const lines = { ...LISTED, exchange: { ...LISTED.exchange, follow: 1, channels: [channel(1, 600, from, area('SP8ABC', null, null, { read: 'SP8ABD' })), channel(2, 900, area('DL1ABC', '5NN', '14'), area('K1ABC', null, null))] } };
    const row = (id, text) => ({ channel: id, freq_hz: 300 + 300 * id, snr_db: 18, call: { text, uncertain: false } });
    const radar = { rows: [row(1, 'OK1AEE'), row(2, 'DL1ABC')], sap: { scores: [], queue: { epoch: 5, pinned: null, lost: null, slots: [1, 2], selected: null, can_back: false, away: [] } } };
    const marks = (root) => page.evaluate((r) => [...document.querySelectorAll(`${r} .listed`)].map((e) => [e.textContent, e.title, getComputedStyle(e).textDecorationStyle]), root);
    const dotted = (call, read) => [call, `słyszany tu wcześniej; tym razem karta odczytała ${read}`, 'dotted'];
    const expected = JSON.stringify([dotted('OK1ABC', 'OK1AEE'), dotted('SP8ABC', 'SP8ABD')]);
    await page.evaluate((r) => window.__cw.queueView.setData(r), radar);
    const queue = () => page.evaluate(() => [...document.querySelectorAll('#sap-queue .nx-row')].map((b) => [b.querySelector('.nx-call').textContent, b.querySelector('.nx-heard').textContent, b.title.includes('karta: OK1ABC: słyszany tu wcześniej; tym razem karta odczytała OK1AEE')]));
    await page.evaluate(() => { window.__cw.sideCards.update(null); window.__cw.queueView.render(); });
    const alone = await queue();
    const places = () => page.evaluate(() => [...document.querySelectorAll('#sap-queue .nx-row, #sap-queue .nx-row span')].map((e) => { const r = e.getBoundingClientRect(); return [r.top, r.height]; }));
    const still = JSON.stringify(await places());
    check('the queue without a card has the level', JSON.stringify(alone) === '[["OK1AEE","słyszę 18 dB",false],["DL1ABC","słyszę 18 dB",false]]', JSON.stringify(alone));
    await draw(page, lines);
    check('the queue is drawn anew only when the card has another callsign', await page.evaluate(() => { const q = window.__cw.queueView; const before = q.stale(); q.render(); return before && !q.stale(); }));
    const named = await queue();
    check('the queue keeps the callsign that was read and names that of the card', JSON.stringify(named) === '[["OK1AEE","karta: OK1ABC",true],["DL1ABC","słyszę 18 dB",false]]', JSON.stringify(named));
    check('... and nothing in it moves up or down', JSON.stringify(await places()) === still && still.length > 20, JSON.stringify([still, await places()]));
    check('the list of the channels has the dots and the tips', JSON.stringify(await marks('#exchange-channels')) === expected, JSON.stringify(await marks('#exchange-channels')));
    const said = await page.evaluate(() => { const b = document.querySelector('#exchange-channels button.chan'); return [b.textContent, b.getAttribute('aria-label')]; });
    check('... its text is as before, and its name says it', said[0] === '600 OK1ABC 14 ⚠ | SP8ABC' && said[1].endsWith(', OK1ABC: słyszany tu wcześniej; tym razem karta odczytała OK1AEE, SP8ABC: słyszany tu wcześniej; tym razem karta odczytała SP8ABD'), JSON.stringify(said));
    await page.setViewportSize({ width: 800, height: 600 });
    await draw(page, lines);
    // T67.46d: what the card has read stands after the callsign in small print; without that the text is as before
    const oneLine = await page.evaluate(() => {
      const line = document.querySelector('#exchange-line').cloneNode(true);
      const small = [...line.querySelectorAll('small.read-after')].map((s) => (s.remove(), s.textContent));
      const size = (q) => parseFloat(getComputedStyle(document.querySelector(q)).fontSize);
      return { text: line.textContent, small, ratio: size('#exchange-line .read-after') / size('#exchange-line') };
    });
    check('the one-line form has them too, its text as before', JSON.stringify(await marks('#exchange-line')) === expected && oneLine.text === '600: OK1ABC: 5NN 14 | SP8ABC', JSON.stringify([await marks('#exchange-line'), oneLine]));
    check('... and after each what the card has read, in small print', JSON.stringify(oneLine.small) === '[" OK1AEE"," SP8ABD"]' && oneLine.ratio < 0.8, JSON.stringify(oneLine));
    check('no page errors (the lines)', page.errors.length === 0, page.errors.join(' | '));
  }
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
