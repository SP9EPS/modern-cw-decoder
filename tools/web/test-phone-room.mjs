// T67.50 b1, a phone with the cards folded and one signal: the newest line of the text is on the screen without scrolling the page and the text has at least 45% of the
// screen, with 1 to 12 callsigns, in the Contest and the Ragchew area (in the DX area, whose line has a row of its own, up to 40 px less); the callsigns are one row that scrolls sideways, and nothing over the text grows.
// The sound is a synthetic scene, the callsigns are made up. The table of the numbers: docs/results/t6750b/phone_room.mjs.
// usage: node tools/web/test-phone-room.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('phone-room');
const { check } = t;
const LANGS = ['pl', 'en', 'cs', 'de', 'es', 'fr', 'it', 'ja', 'ko', 'nl', 'pt', 'pt-BR', 'ru', 'sv', 'uk', 'zh'];
const CALLS = ['SP9ABC', 'DL1ABC', 'OK1ABC', 'S52ABC', 'F5ABC', 'G4ABC', 'I2ABC', 'EA3ABC', 'OH2ABC', 'LZ1ABC', 'YO5ABC', 'HB9ABC'];
const SCREENS = [[390, 844], [360, 740], [360, 640]];

/** Shows the callsigns through the page's own path, puts more rows in the text than it has room for, and says where everything is. */
const look = async ([calls, alts]) => {
  const c = structuredClone(window.__cw.lastCards);
  const show = (list) => window.__cwTest.cardsJson(JSON.stringify({ ...c, calls: list }));
  window.sceneCall ??= c.calls[0];
  show([]); // the chips keep their places: the list begins anew
  show(calls.map((call, i) => ({ ...window.sceneCall, call, id: 900 + i, count: 2, alts })));
  await new Promise((f) => requestAnimationFrame(() => requestAnimationFrame(f)));
  const box = (e) => e.getBoundingClientRect();
  const text = document.getElementById('decoded-text');
  while (text.scrollHeight <= text.clientHeight + 40) text.append(text.querySelector('.row').cloneNode(true));
  text.scrollTop = text.scrollHeight;
  const list = document.getElementById('calls-list');
  const chips = [...list.querySelectorAll('.chip')];
  list.scrollLeft = 1e4;
  const end = box(list).right;
  const alt = list.querySelector('.chip-alt');
  const r = { chips: chips.length, rows: new Set(chips.map((e) => Math.round(box(e).top))).size, reached: box(chips.at(-1)).right <= end + 1, chip: box(chips[0]).height, card: box(document.getElementById('calls-card')).height,
    alt: alt && box(alt).height > 10 && box(alt).bottom <= box(document.getElementById('calls-card')).bottom, text: box(text).height, newest: box(text.lastElementChild).bottom, y: scrollY, wide: document.documentElement.scrollWidth };
  list.scrollLeft = 0;
  // a tap near the lower and the upper edge, at the left end and in the middle, is a tap on the callsign
  const c0 = box(chips[0]);
  r.tap = [[8, 3], [8, 40], [c0.width / 2, 40], [c0.width / 2, 22]].every(([x, y]) => document.elementFromPoint(c0.left + x, c0.top + y)?.closest('button') === chips[0]);
  r.bar = list.offsetHeight - list.clientHeight;
  return r;
};

try {
  await t.each(SCREENS.flatMap((s) => ['contest', 'ragchew', 'dx'].map((ws) => [...s, ws])), async ([width, height, ws], check) => {
    const page = await t.open({ width, height, lang: 'pl', touch: true, storage: { ws } });
    await page.feed(ws, { config: { mode: 'fixed', freq_hz: 600, workspace: ws } });
    const bad = [];
    const less = ws === 'dx' && height < 804 ? 40 : 0;
    for (const [n, alts] of [[1, []], [4, []], [8, []], [12, []], [12, ['DL1ABX']]]) {
      const r = await page.evaluate(look, [CALLS.slice(0, n), alts]);
      const ok = r.chips === n && r.rows === 1 && r.reached && r.chip >= 43.5 && r.tap && r.bar === 0 && r.card <= 45 && (alts.length === 0 || r.alt) && r.y === 0 && r.wide <= width && r.newest <= height && r.text >= 0.45 * height - (less + 1);
      if (!ok) bad.push(`${n}: ${JSON.stringify(r)}`);
    }
    check(`${width} x ${height}, ${ws}, 1 to 12 callsigns: the newest line is on the screen, the text has 45% of it${less ? ` less ${less} px` : ''}`, bad.length === 0, bad.join(' | '));
    if (width === 360 && height === 640 && ws === 'contest') {
      // the switch of the cards beside the line of the exchange, and the line, in every language; what went under the text can be reached
      const cut = [];
      for (const lang of LANGS) {
        if (lang !== LANGS[0]) await page.setLang(lang);
        const r = await page.evaluate(() => {
          const box = (id) => document.getElementById(id).getBoundingClientRect();
          const [b, l] = [document.getElementById('side-toggle'), document.getElementById('exchange-line')];
          return { cut: b.scrollWidth > b.clientWidth + 1, beside: box('side-toggle').right <= box('exchange-line').left && Math.abs(box('side-toggle').top - l.parentElement.getBoundingClientRect().top) < 2, line: l.parentElement.getBoundingClientRect().height };
        });
        if (r.cut || !r.beside || r.line > 45) cut.push(`${lang}: ${JSON.stringify(r)}`);
      }
      check('the switch of the cards is whole beside the line of the exchange in 16 languages, in a row of 44 px', cut.length === 0, cut.join(' | '));
      const pairs = await page.evaluate(() => {
        const [c, line] = [structuredClone(window.__cw.lastCards), document.getElementById('exchange-line')];
        const out = [];
        for (const read of [null, 'S52AE']) {
          c.exchange.caller.read = read;
          window.__cwTest.cardsJson(JSON.stringify(c));
          const rows = [];
          const walk = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
          while (walk.nextNode()) {
            if (walk.currentNode.parentElement.className === 'line-bar') continue;
            for (const m of walk.currentNode.data.matchAll(/\S+/g)) {
              const r = document.createRange();
              r.setStart(walk.currentNode, m.index);
              r.setEnd(walk.currentNode, m.index + m[0].length);
              const top = Math.round((r.getBoundingClientRect().top + r.getBoundingClientRect().bottom) / 2 / 10);
              if (Math.abs((rows.at(-1)?.top ?? -9) - top) > 1) rows.push({ top, text: '' });
              rows.at(-1).text += ` ${m[0]}`;
            }
          }
          out.push({ text: line.textContent, rows: rows.map((r) => r.text.trim()), high: line.parentElement.getBoundingClientRect().height });
        }
        return out;
      });
      check('the exchange in one line has a row for each station, with its report and number', pairs.every((p) => p.text.includes(' | ') && p.rows.length === 2 && p.rows.every((r) => /^\S+:?.*5NN \d+/.test(r)) && p.high <= 45), JSON.stringify(pairs));
      await page.evaluate(look, [CALLS, ['DL1ABX']]);
      const spelt = await page.evaluate(() => [...document.querySelectorAll('#calls-list .chip-alt')].map((e) => e.tabIndex));
      check('a second spelling is only shown: the keyboard does not stop at it', spelt.length === 12 && spelt.every((i) => i === -1), JSON.stringify(spelt));
      await page.evaluate(() => { document.getElementById('calls-list').scrollLeft = 300; });
      await page.click('#calls-sort');
      check('another order is seen from its first callsign', (await page.evaluate(() => document.getElementById('calls-list').scrollLeft)) === 0);
      await page.click('#clear-btn');
      check('Clear stands under the text and works', await page.evaluate(() => document.getElementById('clear-btn').getBoundingClientRect().top >= document.getElementById('decoded-text').getBoundingClientRect().bottom && !document.getElementById('clear-notice').hidden));
      const sign = () => page.evaluate(() => {
        const s = getComputedStyle(document.getElementById('calls-sort'), '::before');
        return { image: s.maskImage, drawn: s.content === '""' && s.width === '18px' && s.height === '18px' && s.maskImage.startsWith('url("data:image/svg') && s.backgroundColor !== 'rgba(0, 0, 0, 0)' };
      });
      const first = await sign();
      await page.click('#calls-sort');
      const second = await sign();
      check('the sign of the order says which one it is, and is drawn, not a letter of a font', first.drawn && second.drawn && first.image !== second.image, JSON.stringify([first, second]));
      await page.click('#side-toggle');
      check('with the cards open the row of Clear is over the text again', await page.evaluate(() => document.getElementById('clear-btn').getBoundingClientRect().bottom <= document.getElementById('decoded-text').getBoundingClientRect().top));
      check('the cards open over the text', await page.evaluate(() => { const s = document.getElementById('side').getBoundingClientRect(); return s.height > 100 && s.top >= document.getElementById('side-toggle').getBoundingClientRect().bottom; }));
      await page.click('#calls-card > summary');
      check('the folded list of callsigns has its words', await page.evaluate(() => document.getElementById('calls-title').getBoundingClientRect().width > 20));
    }
    check(`${width} x ${height}, ${ws}: no error on the page`, page.errors.length === 0, page.errors.join(' | '));
    await page.close();
  });
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
