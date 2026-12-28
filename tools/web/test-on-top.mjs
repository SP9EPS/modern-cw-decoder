// Nothing lies on a control: every button, list, field and summary that is seen is what a finger or the mouse meets on its middle. On a phone in the Contest area with "Many" and the cards
// folded, "Clear" lay under the switch of the cards, and a tap there opened them (UX look at v0.0.6). Sizes: two phones, a tablet, a wide window; the four areas; "One", "Many", RTTY;
// the cards folded and open; with and without the line of the exchange or of the DX station; callsigns in the list; on the phones four languages. The frequency of a row, the switch of the DX card and "a card for every
// channel" have a place for the finger at least 24 px high (T67.50). A tap on "Clear" clears the text and one
// on the switch turns the cards over. The sound is a synthetic scene. One page for an area and a kind of pointer, changed in place.
// usage: node tools/web/test-on-top.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('on-top');
const { check } = t;
const PHONES = [[390, 844], [360, 640]];
const AREAS = ['ragchew', 'contest', 'dx', 'learn'];
const LINE = { contest: 'exchange', dx: 'dx' }; // what of the cards the line over the text shows

/** Puts the page in a state through its own buttons and its own path for the cards, and names the controls that something else covers. */
const look = async ({ mode, folded, line, part }) => {
  const id = (i) => document.getElementById(i);
  const drawn = () => new Promise((f) => requestAnimationFrame(() => requestAnimationFrame(f)));
  document.querySelector(`[data-channel-mode="${mode}"]`).click();
  if ((id('side').dataset.collapsed === '1') !== folded) id('side-toggle').click();
  const cards = structuredClone(window.sceneCards);
  if (part && !line) cards[part] = null;
  window.__cwTest.cardsJson(JSON.stringify(cards));
  window.scrollTo(0, 0);
  await drawn();
  const name = (e) => (e ? `${e.tagName.toLowerCase()}${e.id ? `#${e.id}` : `.${e.className}`}` : 'nothing');
  const covered = [];
  let seen = 0;
  for (const e of document.querySelectorAll('button, select, input, summary')) {
    // (a second spelling in a chip on a phone is only shown and takes no pointer; anything else that takes none is a fault)
    if (!e.checkVisibility({ visibilityProperty: true, opacityProperty: true }) || (e.matches('.chip-alt') && getComputedStyle(e).pointerEvents === 'none')) continue;
    let r = e.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) continue;
    seen++;
    const meets = () => {
      r = e.getBoundingClientRect();
      const top = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2);
      return top && (e.contains(top) || [...(e.labels ?? [])].some((l) => l.contains(top))) ? null : name(top);
    };
    let on = meets();
    if (on !== null) {
      e.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
      on = meets();
    }
    if (on !== null) covered.push(`${name(e)} under ${on}`);
  }
  // the height of the place that a finger meets, up and down from the middle: not that of the frame, which something may cover
  const low = [];
  const measured = [];
  if (matchMedia('(pointer: coarse)').matches) {
    for (const sel of ['.transcript.with-freq .row .chan', '#card-dx .dx-read', '#per-channel-field']) {
      const e = [...document.querySelectorAll(sel)].filter((x) => x.checkVisibility()).at(-1);
      if (!e) continue;
      e.scrollIntoView({ block: 'center', behavior: 'instant' });
      const b = e.getBoundingClientRect();
      const x = (b.left + b.right) / 2;
      const y = (b.top + b.bottom) / 2;
      const reach = (step) => {
        let n = 0;
        while (n < 40 && e.contains(document.elementFromPoint(x, y + step * (n + 1)))) n++;
        return n;
      };
      const high = reach(-1) + reach(1) + 1;
      measured.push(sel);
      if (high < 24) low.push(`${sel}: ${high} px`);
    }
  }
  window.scrollTo(0, 0);
  const shown = part ? !id(part === 'dx' ? 'dx-line' : 'exchange-line').hidden : false;
  return { covered, low, measured, seen, shown, chips: document.querySelectorAll('#calls-list .chip').length, folded: id('side').dataset.collapsed === '1' };
};

/** The middle of a control after it is scrolled into view when needed, or null when it is not seen. */
const middle = (sel) => {
  const e = document.querySelector(sel);
  if (!e.checkVisibility()) return null;
  e.scrollIntoView({ block: 'nearest', behavior: 'instant' });
  const r = e.getBoundingClientRect();
  return [(r.left + r.right) / 2, (r.top + r.bottom) / 2];
};

try {
  const items = AREAS.flatMap((ws) => [[ws, true], [ws, false]]);
  await t.each(items, async ([ws, touch], check) => {
    const sizes = touch ? [...PHONES, [768, 1024]] : [[1400, 850]];
    const page = await t.open({ width: sizes[0][0], height: sizes[0][1], lang: 'pl', touch, storage: { ws, mycall: 'SP9ABC' } });
    const clip = ws === 'learn' ? 'ragchew' : ws;
    await page.feed(clip, { config: { mode: 'fixed', freq_hz: 600, workspace: ws } });
    const calls = await page.evaluate(() => {
      window.sceneCards = structuredClone(window.__cw.lastCards);
      return window.sceneCards.calls.length;
    });
    check(`${ws}: the scene has callsigns and text`, calls > 0 && (await page.evaluate(() => window.__cwTest.text().length)) > 0);
    const press = async (sel) => {
      const at = await page.evaluate(middle, sel);
      if (at) await (touch ? page.touchscreen : page.mouse)[touch ? 'tap' : 'click'](...at);
      return at !== null;
    };
    const part = LINE[ws] ?? null;
    const fingers = new Set(); // which of the small controls were there to be measured
    for (const lang of touch ? ['pl', 'en', 'de', 'ja'] : ['pl']) {
      if (lang !== 'pl') await page.setLang(lang);
      for (const [width, height] of lang === 'pl' ? sizes : PHONES) {
        await page.setViewportSize({ width, height });
        const bad = [];
        const taps = [];
        const low = [];
        let states = 0;
        for (const mode of ['one', 'many', 'rtty']) {
          for (const folded of [true, false]) {
            for (const line of part ? [true, false] : [false]) {
              const state = `${mode}, cards ${folded ? 'folded' : 'open'}${part ? `, ${line ? 'a' : 'no'} line` : ''}`;
              const r = await page.evaluate(look, { mode, folded, line, part });
              states++;
              if (r.covered.length > 0) bad.push(`${state}: ${r.covered.join(', ')}`);
              low.push(...r.low.map((l) => `${state}: ${l}`));
              r.measured.forEach((m) => fingers.add(m));
              if (r.seen < 10 || r.shown !== line || r.chips === 0 || r.folded !== folded) bad.push(`${state}: not the state asked for ${JSON.stringify(r)}`);
              if (lang !== 'pl') continue;
              // (the text of the scene comes back with the button that undoes)
              if (!(await press('#clear-btn'))) taps.push(`${state}: no Clear to tap`);
              else {
                const left = await page.evaluate(() => {
                  const n = window.__cwTest.text().length;
                  if (n === 0) document.getElementById('undo-clear-btn').click();
                  return n;
                });
                if (left !== 0) taps.push(`${state}: Clear left ${left} letters`);
              }
              const there = await press('#side-toggle');
              if (there !== width <= 760) taps.push(`${state}: the switch of the cards is ${there ? '' : 'not '}there`); // (a phone has it, a wider page does not)
              if (there) {
                const now = await page.evaluate(() => document.getElementById('side').dataset.collapsed === '1');
                if (now === folded) taps.push(`${state}: the switch of the cards did nothing`);
              }
            }
          }
        }
        check(`${width}x${height}, ${ws}, ${lang}: nothing lies on a control in ${states} states`, bad.length === 0, bad.join(' | '));
        if (touch) check(`${width}x${height}, ${ws}, ${lang}: the small controls have a place for the finger`, low.length === 0, low.join(' | '));
        if (lang === 'pl') check(`${width}x${height}, ${ws}: a tap on Clear clears the text, one on the switch turns the cards over`, taps.length === 0, taps.join(' | '));
      }
    }
    const wanted = touch ? { contest: 2, dx: 3 }[ws] ?? 0 : 0; // (the frequency and the card for every channel; the switch of the DX card)
    check(`${ws}${touch ? ', touch' : ''}: the small controls were measured`, fingers.size >= wanted, [...fingers].join(' | '));
    check(`${ws}${touch ? ', touch' : ''}: no error on the page`, page.errors.length === 0, page.errors.join(' | '));
    await page.close();
  });
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
