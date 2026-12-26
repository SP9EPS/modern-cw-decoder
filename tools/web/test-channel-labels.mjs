// T39.59: the tone labels of the horizontal waterfall in the multi mode come from the cards' `channel_calls` in every work area
// (DX and Ragchew too, as the program: `CQ <call>`, else the caller), a call with `?` in it is not known, and the label of the single mode is the
// call heard on its channel (T39.36), never the last one of the exchange card. The labels are read from the page's own map
// (`__cwTest.channelLabels`).
// usage: node tools/web/test-channel-labels.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('channel-labels', { fakeAudio: true });
const { check } = t;
const cards = (workspace, extra = {}) => JSON.stringify({ workspace, calls: [], exchange: null, dx: null, notes: null, channel_calls: [], ...extra });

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
  // the single mode (T39.36): one track, labelled with the call heard on it
  await page.evaluate(() => {
    const sel = document.getElementById('mode-select');
    sel.value = 'single';
    sel.dispatchEvent(new Event('change'));
  });
  const tracks = (list) => page.evaluate((j) => window.__cwTest.channelsJson(j), JSON.stringify(list.map(([channel, freq_hz]) => ({ channel, freq_hz, wpm: null, closed: false }))));
  const labels = () => page.evaluate(() => window.__cwTest.channelLabels());
  // after a click on one of many stations the cards of the moment before are still here: their calls belong to the tracks that closed
  await tracks([[5, 455]]);
  const clicked = await labels();
  check('single: a track that has just opened takes no call of another one', clicked['5'] === undefined, JSON.stringify(clicked));
  await page.evaluate((j) => window.__cwTest.cardsJson(j), cards('dx', { channel_calls: [{ channel: 5, call: 'CQ W1AW' }] }));
  const single = await labels();
  check('single: the track is labelled with the call heard on it', single['5'] === 'CQ W1AW' && Object.keys(single).length === 1, JSON.stringify(single));
  // what the page asks the decoder for: the models of the channels in both CW modes (the label of the one signal reads them), none in RTTY
  const asked = [];
  for (const [mode, rtty] of [['multi', false], ['single', false], ['fixed', false], ['single', true]]) {
    asked.push(await page.evaluate(([m, r]) => {
      document.getElementById('mode-select').value = m;
      window.__cw.rtty = r;
      const { collect_channels, per_channel } = window.__cw.viewConfig();
      return `${collect_channels} ${per_channel}`;
    }, [mode, rtty]));
  }
  check('the models of the channels are fed with CW in every mode, their cards are drawn in the multi mode', asked.join(', ') === 'true true, true false, true false, false false', asked.join(', '));
  // a click on a station in the multi mode tells the decoder the mode, then the view: the cards per channel go with the mode, as in the program
  const at = await page.evaluate(() => {
    const app = window.__cw;
    const mode = document.getElementById('mode-select');
    mode.value = 'multi';
    window.__posted = [];
    Object.assign(app, { rtty: false, state: 'running', rate: 48000, tracks: [800], sessionDecoder: document.getElementById('decoder-select').value, worker: { postMessage: (m) => window.__posted.push(m) } });
    const [r, b] = [app.wf.canvas.getBoundingClientRect(), app.wf.picBox];
    const frac = app.wf.viewFracOfHz(800);
    return app.wf.horizontal ? { x: r.left + b.l + 30, y: r.top + b.t + frac * (b.b - b.t) } : { x: r.left + b.l + frac * (b.r - b.l), y: r.top + b.t + 30 };
  });
  await page.mouse.click(at.x, at.y);
  const told = await page.evaluate(() => window.__posted.filter((m) => m.type === 'mode' || m.type === 'view').map((m) => (m.type === 'mode' ? `mode ${m.config.mode} ${m.config.collect_channels}` : `view ${m.view.per_channel} ${m.view.collect_channels}`)));
  check('a click in the multi mode: the one signal, without the cards per channel', told.join(', ') === 'mode single true, view false true', told.join(', '));
  // the decoder is told how much of a tuning came from steps of the keys and of the wheel: after fine tuning the station keeps its label (T39.36)
  const tuned = (act) => page.evaluate(() => { window.__posted.length = 0; }).then(act).then(() => page.evaluate(() => {
    const posted = window.__posted;
    // the arithmetic of the wheel is the decoder's: this stands in for its answer
    for (const m of posted.filter((x) => x.type === 'tune')) window.__cw.tuneWaiters.get(m.id)(m.freq + m.delta * m.step);
    return new Promise((done) => { setTimeout(() => done(posted.filter((m) => m.type === 'mode').map((m) => `${m.config.freq_hz} ${m.config.stepped_hz}`).join(', ')), 0); });
  }));
  const steps = [
    ['a key', () => page.keyboard.press('ArrowRight'), '810 10'],
    ['a key with Shift', () => page.keyboard.press('Shift+ArrowLeft'), '760 -50'],
    ['the wheel', () => page.mouse.wheel(0, -100), '770 10'],
    ['a click', () => page.mouse.click(at.x, at.y), '800 0'],
    ['an arrow in the frequency field', () => page.press('#freq-input', 'ArrowUp'), '810 10'],
    ['a typed value', () => page.fill('#freq-input', '900').then(() => page.press('#freq-input', 'Enter')), '900 0'],
    ['an arrow after a value that was typed only', () => page.fill('#freq-input', '700').then(() => page.press('#freq-input', 'ArrowDown')), '690 -10'],
  ];
  for (const [name, act, want] of steps) {
    const got = await tuned(act);
    check(`the decoder knows a step of the tuning from a choice: ${name}`, got === want, got);
  }
  // the DX station (T66.7) carries `DX`; a callsign heard at the tone before the operator tuned away has a `?` and is no DX station (T39.36)
  await tracks([[7, 800]]);
  const marked = [];
  for (const call of ['ZL7DX', 'CQ ZL7DX', 'ZL7DX?', 'CQ SP5QTH?', '?']) {
    marked.push(await page.evaluate(([j]) => {
      document.getElementById('dx-call-input').value = 'zl7dx';
      window.__cwTest.cardsJson(j);
      const m = window.__cw.wf.markers.find((x) => x.channel === 7);
      return `${m?.label} ${m?.dx}`;
    }, [cards('dx', { channel_calls: [{ channel: 7, call }] })]));
  }
  check('the DX station is marked, a callsign in doubt is shown without the mark', marked.join(', ') === 'DX ZL7DX true, DX CQ ZL7DX true, ZL7DX? false, CQ SP5QTH? false, 800 Hz false', marked.join(', '));
  // the Radar's row begins anew with a step of the tuning: its `?` does not come back to a callsign that the card is sure of (T39.36)
  const doubted = [];
  for (const call of ['SP5QTH?', 'SP5QTH', 'DL1ABC']) {
    doubted.push(await page.evaluate(([j]) => {
      window.__cw.lastRadar = { rows: [{ channel: 7, call: { text: 'SP5QTH', uncertain: true } }] };
      window.__cwTest.cardsJson(j);
      return window.__cw.wf.markers.find((x) => x.channel === 7)?.label;
    }, [cards('ragchew', { channel_calls: [{ channel: 7, call }] })]));
  }
  check('a callsign the card is sure of is not doubted for a new row of the Radar', doubted.join(', ') === 'SP5QTH?, SP5QTH, SP5QTH?', doubted.join(', '));
  // the real decoder: an arrow opens another channel, and the page gets the list of channels with the cards that name it. When the list came with the
  // next regular one, up to half a second later, the label at the tone was the frequency until then
  const real = await t.open({ width: 1280, height: 720, lang: 'en' });
  await real.feed('cq', { config: { mode: 'single', freq_hz: 600 } });
  await real.evaluate(() => {
    window.__late = [];
    window.__named = new Set();
    let open = [];
    window.__cw.worker.addEventListener('message', ({ data }) => {
      if (data.type === 'channels') open = JSON.parse(data.json).map((c) => c.channel);
      if (data.type !== 'cards') return;
      for (const { channel, call } of JSON.parse(data.json).channel_calls) {
        if (window.__named.size === 0) document.getElementById('freq-input').dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }));
        window.__named.add(channel);
        if (!open.includes(channel)) window.__late.push(`${channel} ${call}`);
      }
    });
  });
  await real.feed('cq', { config: { mode: 'single', freq_hz: 600 } });
  const { late, named } = await real.evaluate(() => ({ late: window.__late, named: [...window.__named] }));
  check('a step of the tuning: the new channel is on the list before the cards name it', named.length > 1 && late.length === 0, `${named.length} channels, late: ${late.join(', ')}`);
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
