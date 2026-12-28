// T67.51: what the operator chooses while a session is starting is what the session works with. Between the order to start and the answer of the decoder the page kept
// the click to itself: "All", an area or a frequency was on the screen, and the decoder went on with the earlier choice until the next change.
// usage: node tools/web/test-early-choice.mjs (after build.sh)
import { start } from './harness.mjs';
import { differs, instrument } from './monkey.mjs';

const t = await start('early-choice', { fakeAudio: true });
const { check } = t;
const choices = [
  ['the button All', '#mode-many-btn', null, {}],
  ['the area Contest', '#ws-contest-btn', null, { ws: 'ragchew' }],
  ['a typed frequency', '#freq-input', '900', { mode: 'fixed' }],
];
try {
  for (const [name, sel, value, storage] of choices) {
    const page = await t.open({ lang: 'en', permissions: ['microphone'], storage, init: instrument });
    const state = await page.evaluate(async ([s, v]) => {
      // right after the page gave the order to start, before the decoder has answered
      const m = window.__monkey;
      let told = null;
      const chosen = new Promise((resolve) => Object.defineProperty(m, 'told', { get: () => told, set: (x) => {
        const first = told === null;
        told = x;
        if (first) queueMicrotask(() => {
          const e = document.querySelector(s);
          resolve(window.__cw.state);
          if (v === null) e.click();
          else {
            e.value = v;
            e.dispatchEvent(new Event('change', { bubbles: true }));
          }
        });
      } }));
      void window.__cwTest.start();
      return chosen;
    }, [sel, value]);
    await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 20000 });
    await page.waitForFunction((f) => new Function(`return (${f})()`)() === '', differs.toString(), { timeout: 5000 }).catch(() => {});
    const other = await page.evaluate(differs);
    check(`${name}, chosen while the session starts, counts for it`, state === 'starting' && other === '', JSON.stringify([state, other]));
    await page.context().close();
  }
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
