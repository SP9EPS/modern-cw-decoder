// T51.1: a second Clear of an empty text keeps the snapshot of the first one: text A -> Clear twice -> text B -> Undo gives A before B,
// without duplicates. usage: node tools/web/test-clear-undo.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('clear-undo', { fakeAudio: true });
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
  await page.close();

  // T67.38a: Clear after Stop empties the cards of every area as the program does, and Undo brings all of it back. The station is put into the cards
  // in the shape of the empty ones that the decoder gave at the end of its session
  const p = await t.open({ width: 1300, height: 900, lang: 'en', permissions: ['microphone'] });
  await p.evaluate(() => window.__cwTest.start());
  await p.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 60000 });
  await p.evaluate(() => window.__cwTest.stop());
  await p.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
  await p.evaluate(() => { const box = document.getElementById('qso-notes-check'); if (box && !box.checked) box.click(); });
  const areas = ['ragchew', 'contest', 'dx'];
  const shown = async () => {
    const out = {};
    for (const ws of areas) {
      await p.click(`#ws-${ws}-btn`);
      out[ws] = await p.evaluate((w) => {
        const card = document.getElementById({ ragchew: 'card-notes', contest: 'card-exchange', dx: 'card-dx' }[w]);
        return { chips: document.getElementById('calls-card').textContent.includes('SP9ABC'), card: card.textContent.includes('SP9ABC') || [...card.querySelectorAll('input')].some((i) => i.value === 'SP9ABC') };
      }, ws);
    }
    return out;
  };
  for (const ws of areas) {
    await p.click(`#ws-${ws}-btn`);
    await p.evaluate((w) => {
      const c = structuredClone(window.__cw.emptyCards[w]);
      c.calls = [{ id: 1, call: 'SP9ABC', count: 2, exact: true, partial: false, country: 'Poland', prefix: 'SP', alts: [], min_conf: 0.9, t_last: 1 }];
      if (c.exchange) Object.assign(c.exchange.run, { call: 'SP9ABC', report: '5NN', field: '15', field_display: '15' });
      if (c.notes) c.notes.fields.find((f) => f.id === 'their_call').value = 'SP9ABC';
      if (c.dx) c.dx.worked = [{ clock: '12:00', country: 'Poland', mine: false, partial: false, offset_hz: null, call: 'SP9ABC' }];
      window.__cwTest.cardsJson(JSON.stringify(c));
    }, ws);
  }
  await p.evaluate(() => {
    const ch = (time, text) => ({ type: 'char', channel: 0, time_s: time, text, conf: 0.99, alt: null, alt_prob: 0 });
    window.__cwTest.inject([{ type: 'opened', channel: 0, freq_hz: 600, time_s: 0 }, { type: 'paragraph', channel: 0, t_start: 1, clock: '12:00:00' }, ch(1, 'A')]);
  });
  await p.waitForTimeout(100);
  const before = await p.evaluate(() => window.__cw.sideCards.taken().data.calls.length);
  const [full, all, none] = [await shown(), { chips: true, card: true }, { chips: false, card: false }];
  const same = (got, want) => areas.every((a) => got[a].card === want.card) && got.dx.chips === want.chips;
  check('T67.38a: stopped, a station in the cards of every area', before === 1 && same(full, all), JSON.stringify(full));
  await p.click('#clear-btn');
  const cleared = await shown();
  check('T67.38a: Clear after Stop empties the chips and the cards', same(cleared, none), JSON.stringify(cleared));
  await p.click('#undo-clear-btn');
  const back = await shown();
  check('T67.38a: Undo brings them back', same(back, all), JSON.stringify(back));
  page.errors.push(...p.errors);
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
