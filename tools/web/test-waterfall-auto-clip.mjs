// T39.65: real wideband clips (the synthetic contest, DX and ragchew scenes) keep their Auto colours: in every row of the history the
// floor of the active part of the band is within 1.5 dB of the plain floor of the whole band (under 0.06 of a 24 dB scale at its narrowest).
// usage: node tools/web/test-waterfall-auto-clip.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('wf-auto-clip');
const { check } = t;
try {
  for (const clip of ['contest', 'dx', 'ragchew']) {
    const page = await t.open({ width: 1200, height: 700, lang: 'en' });
    await page.feed(clip, { config: { mode: 'multi' } });
    await page.waitForTimeout(200);
    const r = await page.evaluate(() => {
      const h = window.__cw.wf.history;
      let max = 0;
      let rows = 0;
      for (let i = 0; i < h.rows; i++) {
        max = Math.max(max, Math.abs(h.levels[i * 3] - h.levels[i * 3 + 2]));
        rows++;
      }
      return { max, rows, sample: [h.levels[0], h.levels[1], h.levels[2], h.levels[300], h.levels[301], h.levels[302]] };
    });
    check(`${clip}: the active floor stays within 1.5 dB of the plain floor over ${r.rows} rows (max ${r.max.toFixed(2)} dB)`, r.rows > 100 && r.max <= 1.5, JSON.stringify(r));
    await page.close();
  }
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
