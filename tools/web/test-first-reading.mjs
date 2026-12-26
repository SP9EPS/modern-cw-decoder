// T67.16 (SPEC §35 "Karty: oznaczenie"): a value of the exchange card that the second opinion put there is underlined as a changed word of the text, and what the
// card showed there first stands after it, small and struck through. While the second opinion has not judged a value, the heading of the card says "1st reading",
// and the list of callsigns that something may come. Nothing on the card moves and the card does not grow (RU-15), in every look of the card.
// The marks here are made up; what the decoder gives is tested in crates/cw-web/tests/second_opinion.rs.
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
const bare = (d) => JSON.parse(JSON.stringify(d, (k, v) => (['first', 'unjudged', 'calls_wait'].includes(k) ? undefined : v)));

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
  const values = [...card.querySelectorAll('button.big')].map((b) => ({ text: b.textContent, rev: b.classList.contains('rev'), under: under(b), title: b.title, name: b.getAttribute('aria-label'),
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
    // the column of the callsign has seven characters in a low window: a longer one does not look like a shorter one there
    const portable = crowded.values[3];
    check(`${at}: a callsign of eight characters is whole, or ends with "…" inside its column in a low window`, portable.text === 'SP9ABC/P' && portable.out < 0.5 && portable.dots === crowded.line, JSON.stringify(portable));
    const cut = page.locator('.xarea.caller button.big').first();
    await cut.hover();
    const head = `${crowded.line ? 'SP9ABC/P\n' : ''}druga opinia\nsurowo: E SP9 ABE/P`;
    check(`${at}: its tip begins with the whole callsign only where the column cuts it`, (await cut.getAttribute('title')).startsWith(head), await cut.getAttribute('title'));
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
  for (let width = 150; width <= 360; width += 3) {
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
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
