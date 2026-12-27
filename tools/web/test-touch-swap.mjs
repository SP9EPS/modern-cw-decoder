// CR/UX38b-1, UX38b-8, D-6: on a finger screen (`(pointer: coarse)`) the swap button is at least 32 px high, and the one-line form
// of the exchange card has the small swap button too (the "⇄" of D-6). Without touch the button keeps its compact size.
// T67.30: a tap on an underlined letter of the transcript, or beside it, shows the first reading; a mouse has the tip of the browser.
// usage: node tools/web/test-touch-swap.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('touch-swap');
const { check } = t;
try {
  const size = async (page) =>
    page.evaluate(() => {
      const b = document.getElementById('exchange-swap');
      const r = b.getBoundingClientRect();
      return { h: Math.round(r.height), coarse: matchMedia('(pointer: coarse)').matches, shown: r.width > 0 };
    });

  const touch = await t.open({ width: 1024, height: 600, lang: 'en', touch: true, storage: { ws: 'contest' } });
  await touch.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  const wide = await touch.evaluate(() => {
    const b = document.getElementById('exchange-line-swap');
    const line = document.getElementById('exchange-line');
    return { btnVisible: b.getBoundingClientRect().height > 0 && b.offsetParent !== null, lineVisible: line.offsetParent !== null };
  });
  check('CR38b-2: at 1024 px on touch the one-line form and its swap button are not shown', !wide.btnVisible && !wide.lineVisible, JSON.stringify(wide));
  const s = await size(touch);
  check('UX38b-1: on touch the swap button is at least 32 px high (the coarse rule overrides the base rule)', s.coarse && s.shown && s.h >= 32, JSON.stringify(s));
  // UX38c-2: on a finger screen the note names the touch button (⇄), not the key X
  // CR38c-2: the full card on a finger screen has no note with a key (the pressed button tells); the one-line form says ⇄
  const noteFull = await touch.evaluate(() => window.__cw.sideCards.swapNote(false));
  const noteLine = await touch.evaluate(() => window.__cw.sideCards.swapNote(true));
  check('CR38c-2: at 1024 px on touch the full card has no note with a key', noteFull === '', JSON.stringify(noteFull));
  check('CR38c-2: on touch the one-line form says the ⇄ takes it back', noteLine === 'swapped by hand (⇄ undoes it)', noteLine);
  check('no page errors (touch)', touch.errors.length === 0, touch.errors.join(' | '));
  await touch.context().close();

  // D-6: a narrow touch window shows the exchange as its one-line form, with a finger-sized swap beside it; the full card does not
  const narrow = await t.open({ width: 800, height: 560, lang: 'en', touch: true, storage: { ws: 'contest' } });
  await narrow.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  const one = await narrow.evaluate(() => {
    const b = document.getElementById('exchange-line-swap');
    const line = document.getElementById('exchange-line');
    const r = b.getBoundingClientRect();
    const lr = line.getBoundingClientRect();
    const sameRow = r.top < lr.bottom && r.bottom > lr.top;
    return { lineShown: !line.hidden && line.offsetParent !== null, btnShown: !b.hidden && r.height > 0, h: Math.round(r.height), sameRow, label: b.getAttribute('aria-label'), title: b.title, disabled: b.disabled };
  });
  check('D-6: a touch window shows the one-line form with a swap button of 32 px or more', one.lineShown && one.btnShown && one.h >= 32, JSON.stringify(one));
  check('CR38b-2: the swap button stands in the row of the one-line form', one.sameRow === true, JSON.stringify(one));
  const noteNarrow = await narrow.evaluate(() => window.__cw.sideCards.swapNote(true));
  check('CR38c-2: at 800 px on touch the visible one-line form has the ⇄ note', noteNarrow === 'swapped by hand (⇄ undoes it)' && one.lineShown, noteNarrow);
  check('D-6: the one-line swap takes the words of the card button (no new text)', one.label === 'Swap' && one.title.includes('(key X)'), JSON.stringify(one));
  check('D-6: off after the feed (the session has stopped)', one.disabled === true, JSON.stringify(one));
  check('no page errors (narrow touch)', narrow.errors.length === 0, narrow.errors.join(' | '));
  await narrow.context().close();

  const mouse = await t.open({ width: 1024, height: 600, lang: 'en', storage: { ws: 'contest' } });
  await mouse.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  // T66.12: since M66 the card gives the swap button of its head the touch height by design (D3, `--touch`); T66.15 removed the old look and
  // with it the compact size without touch
  const m = await size(mouse);
  const touchPx = await mouse.evaluate(() => parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--touch')) || 44);
  check('new look: without touch the button has the height of the card head (--touch)', !m.coarse && Math.abs(m.h - touchPx) <= 1, JSON.stringify({ ...m, touchPx }));
  const noteMouse = await mouse.evaluate(() => window.__cw.sideCards.swapNote(false));
  check('UX38c-2: without touch the note names the key X', noteMouse === 'swapped by hand (X undoes it)', noteMouse);
  const noteMouseLine = await mouse.evaluate(() => window.__cw.sideCards.swapNote(true));
  check('CR38c-2: without touch the one-line form also names the key X', noteMouseLine === 'swapped by hand (X undoes it)', noteMouseLine);

  // the tips of the transcript
  const text = (page) => page.evaluate(() => {
    const letters = [...'CQ DE SP9ABD K'].map((x, i) => ({ type: 'char', channel: 12, time_s: 1 + i * 0.5, text: x, conf: 0.9, alt: null, alt_prob: 0 }));
    const rev = (from, raw, ctx) => ({ type: 'revision', channel: 12, t_start: from, t_end: from, raw, ctx, alternatives: [], second: true });
    window.__cwTest.inject([{ type: 'paragraph', channel: 12, t_start: 1, clock: '12:12:00' }, ...letters, rev(6.5, 'D', 'C'), rev(1, 'C', 'T')]);
    window.__cw.transcript.markCalls?.();
    const spans = [...document.querySelectorAll('#decoded-text .txt .rev')];
    return spans.map((s) => { const r = s.getBoundingClientRect(); return { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2, text: s.textContent, tip: s.title }; });
  });
  const shownTip = (page) => page.evaluate(() => { const e = document.querySelector('.touch-tip'); const r = e?.getBoundingClientRect(); return e && { text: e.textContent, inside: r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight }; });
  const phone = await t.open({ width: 390, height: 844, lang: 'en', touch: true, storage: { ws: 'ragchew' } });
  const at = await text(phone);
  check('two underlined letters with tips', at.length === 2 && at.every((a) => a.tip.startsWith('second opinion')), JSON.stringify(at));
  await phone.touchscreen.tap(at[0].x, at[0].y);
  let tip = await shownTip(phone);
  check('a tap on an underlined letter shows its tip, inside the window', tip && tip.text === at[0].tip && tip.inside, JSON.stringify(tip));
  await phone.touchscreen.tap(at[1].x + 14, at[1].y);
  tip = await shownTip(phone);
  check('... and one beside it; the line about the mouse is left out', tip && at[1].tip.startsWith(tip.text) && !tip.text.includes('click') && tip.inside, JSON.stringify([tip, at[1]]));
  await phone.touchscreen.tap(at[0].x, at[0].y + 200);
  check('a touch elsewhere takes it away', (await shownTip(phone)) === null);
  check('no page errors (phone)', phone.errors.length === 0, phone.errors.join(' | '));
  await phone.context().close();
  const [m1] = await text(mouse);
  await mouse.mouse.click(m1.x, m1.y);
  check('a click of a mouse shows none', (await shownTip(mouse)) === null);
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
