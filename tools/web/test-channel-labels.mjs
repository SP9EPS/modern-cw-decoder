// T39.59: the tone labels of the horizontal waterfall in the multi mode come from the cards' `channel_calls` in every work area
// (DX and Ragchew too, as the program: `CQ <call>`, else the caller), a call with `?` is not known, and the single mode keeps its
// `main_call` label (T39.36). The labels are read from the page's own map (`__cwTest.channelLabels`).
// usage: node tools/web/test-channel-labels.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('channel-labels', { fakeAudio: true });
const { check } = t;
const cards = (workspace, extra = {}) => JSON.stringify({ workspace, calls: [], exchange: null, dx: null, notes: null, main_call: null, channel_calls: [], ...extra });

try {
  const page = await t.open({ width: 1280, height: 720, lang: 'en', init: () => { localStorage.setItem('cw.ws', 'dx'); } });
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  // the multi mode: the page asks for the cards per channel (the tracks of the list)
  await page.evaluate(() => {
    const sel = document.getElementById('mode-select');
    sel.value = 'multi';
    sel.dispatchEvent(new Event('change'));
  });
  await page.evaluate(() => window.__cwTest.inject([
    { type: 'opened', channel: 0, freq_hz: 450, time_s: 0 },
    { type: 'opened', channel: 1, freq_hz: 1100, time_s: 0 },
    { type: 'opened', channel: 2, freq_hz: 800, time_s: 0 },
  ]));
  await page.evaluate((j) => window.__cwTest.cardsJson(j), cards('dx', {
    channel_calls: [{ channel: 0, call: 'CQ ZL1ABC' }, { channel: 1, call: 'UA3ABC' }, { channel: 2, call: 'K3?ABC' }],
  }));
  const multi = await page.evaluate(() => window.__cwTest.channelLabels());
  check('multi, DX: each track is labelled with its call from the cards', multi['0'] === 'CQ ZL1ABC' && multi['1'] === 'UA3ABC', JSON.stringify(multi));
  check('multi, DX: a call with ? is not labelled', multi['2'] === undefined, JSON.stringify(multi));
  await page.evaluate((j) => window.__cwTest.cardsJson(j), cards('ragchew', {
    channel_calls: [{ channel: 1, call: 'G3XYZ' }],
  }));
  const rag = await page.evaluate(() => window.__cwTest.channelLabels());
  check('multi, Ragchew: the same labels from the cards of that work area', rag['1'] === 'G3XYZ' && rag['0'] === undefined, JSON.stringify(rag));
  // the single mode: one label, at the tone of every open track (T39.36 is not changed)
  await page.evaluate(() => {
    const sel = document.getElementById('mode-select');
    sel.value = 'single';
    sel.dispatchEvent(new Event('change'));
  });
  // the list of the tracks (the `channels` event) is what the single mode places its label on
  await page.evaluate((j) => window.__cwTest.channelsJson(j), JSON.stringify([0, 1, 2].map((c) => ({ channel: c, freq_hz: [450, 1100, 800][c], wpm: null, closed: false }))));
  await page.evaluate((j) => window.__cwTest.cardsJson(j), cards('dx', { main_call: 'CQ W1AW' }));
  const single = await page.evaluate(() => window.__cwTest.channelLabels());
  check('single: the main track label is the one main_call gives, at every open track', Object.values(single).every((v) => v === 'CQ W1AW') && Object.keys(single).length === 3, JSON.stringify(single));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
