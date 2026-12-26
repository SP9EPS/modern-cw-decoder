// Review of the appearance 2026-12-12, part 3 (the minor remarks), the page side: U15 (the exchange card has no tall empty lines),
// U16 (a scrolling body fades at its foot while there is more below), U18 (a phone: no separator at the end of a bar row, the axis
// labels the thousands), U19 (the two buttons at the end of the bar of an IQ file wrap together).
// usage: node tools/web/test-appearance-minor.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { pickAxisLabels } from '../../web/waterfall.js';

/** A 96 kHz float IQ WAV of `seconds` (a steady tone and a little noise). */
function iqWav(seconds) {
  const rate = 96000;
  const frames = rate * seconds;
  const wav = Buffer.alloc(44 + frames * 8);
  wav.write('RIFF', 0);
  wav.writeUInt32LE(36 + frames * 8, 4);
  wav.write('WAVEfmt ', 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(3, 20);
  wav.writeUInt16LE(2, 22);
  wav.writeUInt32LE(rate, 24);
  wav.writeUInt32LE(rate * 8, 28);
  wav.writeUInt16LE(8, 32);
  wav.writeUInt16LE(32, 34);
  wav.write('data', 36);
  wav.writeUInt32LE(frames * 8, 40);
  let seed = 4321;
  for (let i = 0; i < frames; i++) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    const n = (seed / 4294967296 - 0.5) * 0.02;
    const p = (2 * Math.PI * 10000 * i) / rate;
    wav.writeFloatLE(0.2 * Math.cos(p) + n, 44 + i * 8);
    wav.writeFloatLE(0.2 * Math.sin(p) + n, 48 + i * 8);
  }
  return wav;
}

const area = (call, report, field, extra = {}) => ({ call, to: null, report, field, field_display: field, times: 1, alts: [], zone_ok: null, zone_note: null, ...extra });
const data = (run, caller) => ({
  workspace: 'contest',
  calls: [],
  exchange: { caption: 'zone', call: caller.call, report: caller.report, field: caller.field, field_display: caller.field, times: 1, alts: [], zone_ok: null, zone_note: null, sender: true, run, caller, previous: [] },
  dx: null, notes: null,
});

const t = await start('appearance-minor', { fakeAudio: true });
const { check } = t;
try {
  // U18: the rule of the labels of a crowded axis: the ends, then the thousands, then the halves, only what fits
  {
    const box = (hz, c, w) => ({ hz, left: c - w / 2, right: c + w / 2 });
    // ticks 50 px apart, labels 60 px wide: every neighbour collides, so only the ends and the thousands can be drawn
    const items = [[200, 0], [500, 50], [1000, 100], [1500, 150], [2000, 200]].map(([hz, c]) => box(hz, c, 60));
    check('U18: the ends and the thousands are chosen, the halves that collide are not', pickAxisLabels(items, 5).join() === 'true,false,true,false,true', pickAxisLabels(items, 5).join());
    // labels 30 px wide: the halves fit, and are drawn
    const narrow = items.map((o) => box(o.hz, (o.left + o.right) / 2, 30));
    check('U18: a half label is drawn when it fits', pickAxisLabels(narrow, 5).every(Boolean));
    // FUNC6.3: the axis of the horizontal view, 90 px high with ten labels 11 px high, those at the ends moved inside (the same numbers as in the
    // program's test `the_labels_of_the_frequency_axis_stand_whole_and_apart`)
    const tall = Array.from({ length: 10 }, (_, k) => {
      const at = Math.min(90 - 5.5, Math.max(5.5, 10 * k));
      return { hz: 300 + 100 * k, left: at - 5.5, right: at + 5.5 };
    });
    const chosen = pickAxisLabels(tall, 0).flatMap((on, k) => (on ? [k] : []));
    check('FUNC6.3: the labels of the horizontal axis stand apart, 1000 Hz before its neighbours', chosen.join() === '0,2,4,7,9', chosen.join());
  }

  // U15 / RU-15: the card of the exchange: a zone note and a count do not change the height of an area. T66.15: the U15 geometry (the reserved
  // line of 14 px, the areas 6 px apart, the baseline of the note and the count) was the previous look's, which is gone; the card has the notes
  // at the right of the callsign line
  await t.each([1400, 1100, 900], async (w, check) => {
    const page = await t.open({ width: w, height: 800, lang: 'en', storage: { ws: 'contest' } });
    await page.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
    const put = (d) => page.evaluate((x) => window.__cw.sideCards.update(x), d);
    const measure = () => page.evaluate(() => {
      const h = (q) => document.querySelector(q).getBoundingClientRect().height;
      return { fields: h('#exchange-fields'), info: h('.xarea.run .xinfo'), run: h('.xarea.run'), gap: parseFloat(getComputedStyle(document.querySelector('.xarea.run')).marginBottom) };
    });
    await put(data(area('DL1ABC', '5NN', '15'), area('S52AB', '5NN', '14')));
    const quiet = await measure();
    await put(data(area('DL1ABC', '5NN', '15', { zone_ok: false, zone_note: { zone: 15, call: 'DL1ABC', allowed: [14] }, times: 3 }), area('S52AB', '5NN', '14')));
    const noted = await measure();
    // T66.15 (review): the height budget of the two areas, measured 67.2 px at 1400, 1100 and 900 px (an 800 px high window: each area is
    // one line, the callsign with the report and the field beside it); one more line of an area (a field stacked under the callsign) is ~30 px
    check(`M66 ${w}: the two areas are at most 80 px high (${quiet.fields.toFixed(1)} px)`, quiet.fields <= 80, JSON.stringify(quiet));
    check(`M66 ${w}: a zone note and a count do not change the height of the area (RU-15)`, Math.abs(noted.run - quiet.run) < 0.6 && Math.abs(noted.fields - quiet.fields) < 0.6, JSON.stringify({ quiet, noted }));
    await page.context().close();
  });

  // U16: the foot of a scrolling body fades while there is more below, and not at the end of the content
  {
    const page = await t.open({ width: 1024, height: 500, lang: 'en' });
    await page.click('#settings-btn');
    await page.click('#tab-btn-text');
    await page.waitForTimeout(200);
    const cls = () => page.evaluate(() => { const e = document.querySelector('#settings-dialog .dialog-body'); return { fade: e.classList.contains('fade-below'), more: e.scrollHeight - e.scrollTop - e.clientHeight > 1 }; });
    const top = await cls();
    check('U16: the body of the settings fades at its foot while there is more below', top.more && top.fade, JSON.stringify(top));
    const mask = await page.evaluate(() => getComputedStyle(document.querySelector('#settings-dialog .dialog-body')).maskImage || getComputedStyle(document.querySelector('#settings-dialog .dialog-body')).webkitMaskImage);
    check('U16: the fade is a mask on the body', /linear-gradient/.test(mask), mask);
    await page.evaluate(() => { const e = document.querySelector('#settings-dialog .dialog-body'); e.scrollTop = e.scrollHeight; });
    await page.waitForTimeout(150);
    const end = await cls();
    check('U16: at the end of the content the fade is gone and the last row is whole', !end.more && !end.fade, JSON.stringify(end));
    await page.click('#settings-close');
    await page.click('#wf-panel-btn');
    await page.waitForTimeout(250);
    const wf = await page.evaluate(() => { const e = document.getElementById('wf-settings-body'); return { fade: e.classList.contains('fade-below'), more: e.scrollHeight - e.scrollTop - e.clientHeight > 1 }; });
    check('U16: the body of the waterfall panel fades the same way', wf.more === wf.fade && wf.more, JSON.stringify(wf));
    await page.context().close();
  }

  // U18: a phone: no separator at the end of a bar row
  {
    const page = await t.open({ width: 390, height: 844, lang: 'en' });
    const seps = await page.evaluate(() => [...document.querySelectorAll('.topbar .sep')].map((e) => getComputedStyle(e).display));
    check('U18: no separator is drawn in the bar of a phone', seps.length > 0 && seps.every((d) => d === 'none'), JSON.stringify(seps));
    await page.context().close();
    const wide = await t.open({ width: 1280, height: 800, lang: 'en' });
    const seps2 = await wide.evaluate(() => [...document.querySelectorAll('.topbar .sep')].map((e) => getComputedStyle(e).display));
    check('U18: the separators stay in the bar of a wide window', seps2.some((d) => d !== 'none'), JSON.stringify(seps2));
    await wide.context().close();
  }

  // U18: the real axis at 390 px: 3000 is there, nothing overlaps, the last label ('3500 Hz') is centred on its tick and not clipped
  {
    const page = await t.open({ width: 390, height: 844, lang: 'en' });
    await page.waitForFunction(() => window.__cw.wf && window.__cw.wf.axisDrawn && window.__cw.wf.axisDrawn.length > 0, null, { timeout: 30000 });
    const ax = await page.evaluate(() => ({ labels: window.__cw.wf.axisDrawn, w: window.__cw.wf.canvas.clientWidth }));
    const names = ax.labels.map((l) => l.label);
    check('U18 390 px: 3000 and the thousands are labelled', ['1000', '2000', '3000'].every((n) => names.includes(n)), JSON.stringify(names));
    const sorted = [...ax.labels].sort((a, b) => a.left - b.left);
    check('U18 390 px: no two labels overlap', sorted.every((l, i) => i === 0 || sorted[i - 1].right <= l.left), JSON.stringify(sorted));
    check('U18 390 px: every label is inside the canvas', sorted.every((l) => l.left >= -0.5 && l.right <= ax.w + 0.5), JSON.stringify({ w: ax.w, sorted }));
    await page.context().close();
  }

  // U16: Tab leaves a focused control fully above the fade (scroll-padding), not in the 14 px strip
  {
    const page = await t.open({ width: 1024, height: 500, lang: 'en' });
    await page.click('#settings-btn');
    await page.click('#tab-btn-text');
    await page.waitForTimeout(200);
    const bad = [];
    let seen = 0;
    for (let i = 0; i < 40; i++) {
      await page.keyboard.press('Tab');
      await page.waitForTimeout(30);
      const r = await page.evaluate(() => {
        const b = document.querySelector('#settings-dialog .dialog-body');
        const a = document.activeElement;
        if (!b.contains(a)) return null;
        const br = b.getBoundingClientRect(), ar = a.getBoundingClientRect();
        return { id: a.id || a.tagName, room: br.bottom - ar.bottom, fade: b.classList.contains('fade-below') };
      });
      if (r) { seen++; if (r.fade && r.room < 14) bad.push(r); }
    }
    check('U16: a control reached with Tab ends fully above the fade', seen > 5 && bad.length === 0, JSON.stringify({ seen, bad }));
    await page.context().close();
  }

  // U16: in a short window the strip of callsigns holds one whole row of chips (it cut it in half)
  await t.each(['en', 'de'], async (lang, check) => {
    const page = await t.open({ width: 1024, height: 500, lang });
    await page.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
    await page.waitForSelector('#calls-list button.chip', { timeout: 10000 });
    const g = await page.evaluate(() => { const c = document.getElementById('calls-card').getBoundingClientRect(); const k = document.querySelector('#calls-list .chip-wrap, #calls-list button.chip').getBoundingClientRect(); return { card: c.bottom, chip: k.bottom, chipTop: k.top }; });
    check(`U16 ${lang} 1024x500: the first row of chips is whole inside the strip of callsigns`, g.chip <= g.card + 0.5, JSON.stringify(g));
    await page.context().close();
  });

  // U19: the two buttons at the end of the bar of an IQ file wrap together
  const recording = iqWav(20);
  await t.each([[1280, 800], [1024, 640], [900, 700], [760, 700]], async ([w, h], check) => {
    const page = await t.open({ width: w, height: h, lang: 'de', permissions: ['microphone'] });
    await page.setInputFiles('#open-wav-input', { name: '20261128T120000Z_14025000_linear.wav', mimeType: 'audio/wav', buffer: recording });
    await page.waitForFunction(() => window.__cw.wide && window.__cw.wide.state === 'ready' && window.__cw.wide.grid, null, { timeout: 60000 });
    await page.waitForTimeout(300);
    const g = await page.evaluate(() => { const r = (id) => { const b = document.getElementById(id).getBoundingClientRect(); return { top: Math.round(b.top), left: Math.round(b.left) }; }; return { a: r('wide-wfpanel-btn'), b: r('wide-info-btn'), end: document.getElementById('wide-wfpanel-btn').parentElement.className }; });
    await page.click('#wide-info-btn');
    await page.waitForTimeout(250);
    const ip = await page.evaluate(() => { const e = document.getElementById('iq-panel'); return { shown: !e.hidden, under: e.classList.contains('under-wide'), more: e.scrollHeight - e.scrollTop - e.clientHeight > 1, fade: e.classList.contains('fade-below'), pad: getComputedStyle(e).scrollPaddingBottom }; });
    check(`U16 ${w}x${h}: the data panel of the file fades at its foot exactly while it has more below`, ip.more === ip.fade && ip.pad === '16px' && ip.shown && (h !== 640 || ip.more), JSON.stringify(ip));
    check(`U19 ${w}x${h}: the two buttons stand in one row, in one group`, g.a.top === g.b.top && g.end === 'wide-bar-end', JSON.stringify(g));
    await page.context().close();
  });
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
