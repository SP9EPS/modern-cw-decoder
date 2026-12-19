// M49 T49.16: the automatic pace on the page: the port of `cw_lang::autopace` gives the plans of the shared vectors (testdata/learn/autopace-vectors.json,
// which the Rust test `autopace_vectors` checks too), and the gap query of the key runs is that of `cw_lang::keybar`. usage: node tools/web/test-autopace.mjs
import { readFileSync } from 'node:fs';
import { start } from './harness.mjs';

const t = await start('autopace', { fakeAudio: true });
const { check } = t;
const { Pacer, speedFor } = await import('../../web/autopace.js');
const { KeyRuns } = await import('../../web/keybar.js');

const v = JSON.parse(readFileSync(new URL('../../testdata/learn/autopace-vectors.json', import.meta.url), 'utf8'));
const same = (a, b) => (a === null || a === undefined ? b === null || b === undefined : b !== null && b !== undefined && Math.abs(a - b) < 1e-6);
for (const c of v.cases) {
  const p = new Pacer();
  let ok = true;
  let why = '';
  c.steps.forEach((st, i) => {
    if ('reading' in st) return p.onReading(st.reading);
    const x = st.plan;
    const got = p.plan({ mode: x.mode, heard: x.heard, head: x.head, speed: x.speed, maxWpm: x.max_wpm ?? 10, gap: x.gap });
    const e = st.expect;
    if (!same(got.speed, e.speed) || !same(got.seek, e.seek) || got.live !== e.live) {
      ok = false;
      why += ` step ${i}: ${JSON.stringify(got)} vs ${JSON.stringify(e)}`;
    }
  });
  check(`vector: ${c.name}`, ok, why);
}
check('the speeds are the ratio rounded down', Math.abs(speedFor(25, 10) - 0.4) < 1e-6 && Math.abs(speedFor(26, 18) - 0.65) < 1e-6 && speedFor(8, 10) === 1 && Math.abs(speedFor(60, 10) - 0.35) < 1e-6);

// the gap query of the runs (the same cases as the Rust test)
const k = new KeyRuns();
k.add([[3, 10.0, 10.06], [3, 10.12, 10.3], [3, 10.36, 10.42]]);
const g1 = k.gapAt(3, 10.09);
check('between two stretches', g1 && Math.abs(g1.from - 10.06) < 1e-9 && Math.abs(g1.to - 10.12) < 1e-9);
check('inside a stretch there is no gap', k.gapAt(3, 10.2) === null);
const g2 = k.gapAt(3, 11.0);
check('after the last one the gap is open', g2 && Math.abs(g2.from - 10.42) < 1e-9 && g2.to === null);
check('before the first stretch and on another channel there is none', k.gapAt(3, 9.0) === null && k.gapAt(4, 10.5) === null);
await t.finish();
