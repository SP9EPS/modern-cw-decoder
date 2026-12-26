// T39.67: the click that snaps to a confirmed track (web/waterfall-levels.js `resolveClick`) gives the same answers as the
// program's `cw_engine::waterfall::resolve_click` (the cases below are those of its test
// `a_click_near_a_track_snaps_and_a_far_station_is_reported`; P3 of the decision of 2026-12-09).
// usage: node tools/web/test-snap.mjs
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { start } from './harness.mjs';
import { setMode } from './ui.mjs';
import { resolveClick, SNAP_HZ, FAR_CAPTURES } from '../../web/waterfall-levels.js';

let failed = 0;
function eq(name, got, want) {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
  if (!ok) failed++;
}

eq('constants as in the program', [SNAP_HZ, FAR_CAPTURES], [30, 3]);
const tracks = [700, 1000];
eq('within 30 Hz: the track', resolveClick(722, tracks, 100), { kind: 'snapped', hz: 700 });
eq('snapped to a multiple of 5 Hz', resolveClick(1013, [1012], 100), { kind: 'snapped', hz: 1010 });
eq('31..100 Hz from the track: the click stays', resolveClick(760, tracks, 100), { kind: 'plain', hz: 760 });
eq('beyond the capture range, within three: the station', resolveClick(850, [700], 100), { kind: 'far', hz: 850, station: 700 });
eq('the 30 Hz limit is decided with the exact frequency', [resolveClick(729.9, [700.3], 100).kind, resolveClick(730.5, [700.3], 100).kind], ['snapped', 'plain']);
eq('farther than three captures', resolveClick(1100, [700], 100), { kind: 'plain', hz: 1100 });
eq('no track', resolveClick(1100, [], 100), { kind: 'plain', hz: 1100 });
eq('the snap stays in the tuning range', resolveClick(210, [190], 100), { kind: 'snapped', hz: 200 });
eq('many signals (no capture range): never out of reach', resolveClick(850, [700], Infinity), { kind: 'plain', hz: 850 });
eq('a non-number track is ignored', resolveClick(700, [NaN, 705], 100), { kind: 'snapped', hz: 705 });

// the whole way on the page: the worker sends the tracks it sees in the sound (a tone of 1300 Hz in the fake microphone), and a click beside one goes to it
const rate = 48000;
const wav = Buffer.alloc(44 + rate * 12 * 2);
wav.write('RIFF', 0); wav.writeUInt32LE(wav.length - 8, 4); wav.write('WAVEfmt ', 8);
wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22); wav.writeUInt32LE(rate, 24); wav.writeUInt32LE(rate * 2, 28); wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34);
wav.write('data', 36); wav.writeUInt32LE(rate * 12 * 2, 40);
let seed = 7;
const noise = () => ((seed = (seed * 48271) % 2147483647) / 2147483647 - 0.5) * 600;
for (let i = 0; i < rate * 12; i++) wav.writeInt16LE(Math.round(noise() + ((i / rate) % 0.24 < 0.18 ? 4000 * Math.sin((2 * Math.PI * 1300 * i) / rate) : 0)), 44 + 2 * i);
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'snap-'));
fs.writeFileSync(path.join(dir, 'tone.wav'), wav);
const t = await start('snap-page', { fakeAudio: true, audioFile: path.join(dir, 'tone.wav') });
try {
  const page = await t.open({ width: 1200, height: 700 });
  await setMode(page, 'fixed');
  await page.click('#run-btn');
  const got = await page.waitForFunction(() => window.__cw.tracks.some((hz) => Math.abs(hz - 1300) < 10), null, { timeout: 15000 }).then(() => true, () => false);
  t.check('the page gets the tracks of the worker', got, JSON.stringify(await page.evaluate(() => window.__cw.tracks)));
  const box = await page.locator('#waterfall').boundingBox();
  const clickAt = async (x) => {
    const before = await page.inputValue('#freq-input');
    await page.click('#waterfall', { position: { x, y: 20 } });
    await page.waitForFunction((b) => document.getElementById('freq-input').value !== b, before, { timeout: 5000 }).catch(() => {});
    return Number(await page.inputValue('#freq-input'));
  };
  // two clicks far from the station say where the frequencies are
  const [xa, xb] = [box.width * 0.6, box.width * 0.8];
  const [fa, fb] = [await clickAt(xa), await clickAt(xb)];
  const xOf = (hz) => xa + ((hz - fa) * (xb - xa)) / (fb - fa);
  // the pointer says before the click where it goes
  const says = await page.evaluate(() => window.__cw.wf.hoverLabel(1320));
  t.check('the pointer 20 Hz beside the station names its tone', says === '1320 → 1300 Hz', says);
  const beside = await clickAt(xOf(1320));
  t.check('a click 20 Hz beside the station tunes to it', beside === 1300, `${fa} ${fb} ${beside}`);
  const plain = await clickAt(xOf(1360));
  t.check('a click 60 Hz beside it stays where it is', Math.abs(plain - 1360) <= 10, `${plain}`);
  t.check('no page errors', page.errors.length === 0, page.errors.join('|'));
} catch (e) {
  t.check('no exception', false, String(e));
}
fs.rmSync(dir, { recursive: true, force: true });
if (failed) t.check('the rule of the click', false, `${failed} cases`);
await t.finish();
