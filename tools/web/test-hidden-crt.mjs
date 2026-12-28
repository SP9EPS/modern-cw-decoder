// T67.51: an IQ file opened over a horizontal waterfall with a CRT look: the hidden picture had no width left, its vignette was an error, and that error ended the
// drawing of the waterfall and of the level meter for good. usage: node tools/web/test-hidden-crt.mjs (after build.sh)
import { start } from './harness.mjs';
import { crtOverlay } from '../../web/waterfall.js';

const t = await start('hidden-crt', { fakeAudio: true });
const { check } = t;
let drawn = 0;
const ctx = new Proxy({}, { get: (_, k) => (k === 'createRadialGradient' ? (x0, y0, r0, x1, y1, r1) => { if (r0 < 0 || r1 < 0) throw new Error('r1 is less than 0'); return { addColorStop() {} }; } : () => (drawn += 1)), set: () => true });
crtOverlay(ctx, { x: 0, y: 0, w: -8, h: 150 }, 1);
check('a picture without room gets no vignette', drawn === 0);
crtOverlay(ctx, { x: 0, y: 0, w: 300, h: 150 }, 1);
check('a picture with room gets it', drawn > 0);

/** Two channels of silence at 96 kHz: an IQ recording. */
const iq = Buffer.alloc(44 + 96000 * 4);
iq.write('RIFF', 0);
iq.writeUInt32LE(iq.length - 8, 4);
iq.write('WAVEfmt ', 8);
[[16, 16], [24, 96000], [28, 384000]].forEach(([at, v]) => iq.writeUInt32LE(v, at));
[[20, 1], [22, 2], [32, 4], [34, 16]].forEach(([at, v]) => iq.writeUInt16LE(v, at));
iq.write('data', 36);
iq.writeUInt32LE(iq.length - 44, 40);

const page = await t.open({ permissions: ['microphone'], storage: { wforient: 'horizontal' } });
const looks = await page.evaluate(() => [...document.getElementById('wf-look').options].map((o) => o.value));
let crt = 0;
for (const look of looks) {
  await page.evaluate((v) => {
    const e = document.getElementById('wf-look');
    e.value = v;
    e.dispatchEvent(new Event('change', { bubbles: true }));
  }, look);
  if (!(await page.evaluate(() => window.__cw.wf.style.crt))) continue;
  crt++;
  await page.setInputFiles('#open-wav-input', { name: 'iq.wav', mimeType: 'audio/wav', buffer: iq });
  await page.waitForFunction(() => window.__cw.iq, null, { timeout: 15000 });
  await page.waitForTimeout(300);
  await page.evaluate(() => window.__cwTest.closeIq());
}
check('there are CRT looks', crt > 0, looks.join());
await page.click('#run-btn');
const moves = await page.waitForFunction(() => window.__cw.state === 'running' && document.getElementById('level-db').textContent !== '-- dBFS', null, { timeout: 15000 }).then(() => true, () => false);
check('after an IQ file the level meter still moves', moves, await page.textContent('#level-db'));

// whatever goes wrong in one frame, the next one is drawn
await page.evaluate(() => {
  const { wf } = window.__cw;
  const draw = wf.draw.bind(wf);
  window.__frames = 0;
  wf.draw = () => {
    window.__frames += 1;
    if (window.__frames === 1) throw new Error('made by the test');
    draw();
  };
});
check('an error in one frame does not end the drawing', await page.waitForFunction(() => window.__frames > 5, null, { timeout: 5000 }).then(() => true, () => false));
const errors = page.errors.filter((e) => e !== 'made by the test');
check('no other page errors', errors.length === 0, errors.slice(0, 3).join(' | '));
await t.finish();
