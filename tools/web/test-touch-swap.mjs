// CR/UX38b-1, UX38b-8, D-6: on a finger screen (`(pointer: coarse)`) the swap button is at least 32 px high, and the one-line form
// of the exchange card has the small swap button too (the "⇄" of D-6). Without touch the button keeps its compact size.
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

  const touch = await t.open({ width: 1024, height: 600, lang: 'en', touch: true });
  await touch.evaluate(() => localStorage.setItem('cw.ws', 'contest'));
  await touch.reload();
  await touch.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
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

  // D-6: a narrow touch window shows the exchange as its one-line form, with a finger-sized swap beside it; the full card does not
  const narrow = await t.open({ width: 800, height: 560, lang: 'en', touch: true });
  await narrow.evaluate(() => localStorage.setItem('cw.ws', 'contest'));
  await narrow.reload();
  await narrow.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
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

  const mouse = await t.open({ width: 1024, height: 600, lang: 'en' });
  await mouse.evaluate(() => localStorage.setItem('cw.ws', 'contest'));
  await mouse.reload();
  await mouse.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await mouse.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  const m = await size(mouse);
  check('without touch the button keeps its compact size', !m.coarse && m.h < 32, JSON.stringify(m));
  const noteMouse = await mouse.evaluate(() => window.__cw.sideCards.swapNote(false));
  check('UX38c-2: without touch the note names the key X', noteMouse === 'swapped by hand (X undoes it)', noteMouse);
  const noteMouseLine = await mouse.evaluate(() => window.__cw.sideCards.swapNote(true));
  check('CR38c-2: without touch the one-line form also names the key X', noteMouseLine === 'swapped by hand (X undoes it)', noteMouseLine);
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
