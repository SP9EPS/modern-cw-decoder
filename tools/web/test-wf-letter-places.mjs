// FUNC6.2: a moment of the sound stands at the same place on the horizontal picture of the page (web/waterfall.js, `placeOf`) and of the program
// (crates/cw-app/src/waterfall.rs, `WfHistory::place_of`): decoder rows go in with their times, at a speed that may change on the way, also with
// the gap between two sessions. The program's test reads the same vectors, testdata/ui/wf-letter-places.json. No browser or wasm needed.
// A scene: `speed` columns per second (0: every decoder row is a column), then the steps `{rows}` (so many rows of 0.032 s, one after the other),
// `{speed}` (a change of the speed) and `{gap_s}` (the next session begins so much later); `places` are `[time, columns from the left edge or null]`.
// usage: node tools/web/test-wf-letter-places.mjs                (checks)
//        node tools/web/test-wf-letter-places.mjs --write        (writes the places of the vectors from this implementation)
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

const file = fileURLToPath(new URL('../../testdata/ui/wf-letter-places.json', import.meta.url));
let failed = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${ok ? '' : detail}`);
  if (!ok) failed++;
};

// a canvas that draws nothing: only the columns are looked at
const canvas = () => ({ getContext: () => new Proxy({}, { get: () => () => {}, set: () => true }), addEventListener() {} });
globalThis.document = { createElement: canvas };
const { Waterfall } = await import('../../web/waterfall.js');
const COLS = 486;

function picture(scene) {
  const wf = new Waterfall(canvas(), { cols: COLS }, () => ({}));
  wf.setSpeed(scene.speed);
  const row = new Uint8Array(new Float32Array(COLS).fill(-80).buffer);
  let t = 0;
  for (const step of scene.steps) {
    if (step.speed !== undefined) wf.setSpeed(step.speed);
    t += step.gap_s ?? 0;
    for (let k = 0; k < (step.rows ?? 0); k++, t += 0.032) wf.addDb(row, [t + 0.016]);
  }
  return wf;
}

const vectors = JSON.parse(fs.readFileSync(file, 'utf8'));
for (const scene of vectors.scenes) {
  const wf = picture(scene);
  if (process.argv.includes('--write')) {
    scene.places = scene.places.map(([t]) => {
      const x = wf.placeOf(t);
      return [t, x === null ? null : Number(x.toFixed(6))];
    });
    continue;
  }
  const wrong = scene.places.filter(([t, want]) => {
    const got = wf.placeOf(t);
    return want === null ? got !== null : got === null || Math.abs(got - want) > 1e-5;
  });
  check(`the places on the picture: ${scene.name}`, wrong.length === 0 && scene.places.length > 0, JSON.stringify(wrong.map(([t, want]) => [t, want, wf.placeOf(t)])));
}
if (process.argv.includes('--write')) {
  const scenes = vectors.scenes.map((s) => `    ${JSON.stringify(s)}`).join(',\n');
  fs.writeFileSync(file, `{\n  "about": ${JSON.stringify(vectors.about)},\n  "scenes": [\n${scenes}\n  ]\n}\n`);
}
process.exit(failed ? 1 : 0);
