// T51.1: a second Clear of an empty text keeps the snapshot of the first one: text A -> Clear twice -> text B -> Undo gives A before B,
// without duplicates. usage: node tools/web/test-clear-undo.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('clear-undo');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700 });
  const say = (channel, t0, word) =>
    page.evaluate(
      ({ channel, t0, word }) => {
        const ch = (time, text) => ({ type: 'char', channel, time_s: time, text, conf: 0.99, alt: null, alt_prob: 0 });
        window.__cwTest.inject([{ type: 'paragraph', channel, t_start: t0, clock: '12:00:00' }, ...[...word].map((c, i) => ch(t0 + i * 0.1, c))]);
      },
      { channel, t0, word },
    );
  const text = () => page.evaluate(() => window.__cwTest.text());
  await say(3, 100, 'AAA');
  await page.click('#clear-btn');
  await page.click('#clear-btn');
  check('the text is empty after the clears', (await text()) === '', JSON.stringify(await text()));
  check('Undo is still offered after the second Clear', await page.isVisible('#undo-clear-btn'));
  await say(3, 200, 'BBB');
  await page.click('#undo-clear-btn');
  const got = await text();
  check('Undo gives A before B, no duplicates', got.replace(/\s+/g, '') === 'AAABBB', JSON.stringify(got));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
