// T49.10: the own tone of the Learn area. The page's shifter (web/tone-shift.js) is a port of `cw_stretch::ToneShifter` (the audio worklet cannot load wasm);
// this test compares it with the wasm build of the Rust one (`WebToneShifter`) and checks the monitor core (web/monitor.js) with the tone: live, a replay at
// full speed and a stretched one all play a station at the chosen tone. Pure Node, no browser.
// usage: node tools/web/test-tone-shift.mjs [web/dist/pkg | web/dist/pkg-simd]
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { MonitorCore, RATE, REPLAY } from '../../web/monitor.js';
import { ToneShifter, TAPS } from '../../web/tone-shift.js';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const pkg = path.resolve(process.argv[2] ?? path.join(root, 'web/dist/pkg'));
const glue = await import(pathToFileURL(path.join(pkg, 'cw_web.js')).href);
glue.initSync({ module: fs.readFileSync(path.join(pkg, 'cw_web_bg.wasm')) });

let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};
const tone = (f, n, from = 0) => Float32Array.from({ length: n }, (_, i) => 0.5 * Math.sin((2 * Math.PI * f * (from + i)) / RATE));
const rms = (x) => Math.sqrt(x.reduce((s, v) => s + v * v, 0) / Math.max(1, x.length));
/** The amplitude at `f` Hz (one DFT bin at any frequency); the peak near `around` on a grid of 0.1 Hz. */
const ampAt = (x, f) => {
  let re = 0;
  let im = 0;
  for (let i = 0; i < x.length; i++) {
    const p = (2 * Math.PI * f * i) / RATE;
    re += x[i] * Math.cos(p);
    im += x[i] * Math.sin(p);
  }
  return (2 * Math.hypot(re, im)) / x.length;
};
const peakNear = (x, around) => {
  let best = [around, -1];
  for (let f = around - 10; f <= around + 10; f += 0.1) {
    const a = ampAt(x, f);
    if (a > best[1]) best = [f, a];
  }
  return best[0];
};
// a keyed tone with some noise, the same for both implementations
const noisy = (f, n) => Float32Array.from(tone(f, n), (v, i) => (Math.floor(i / 2000) % 2 === 0 ? v : 0) + 0.05 * (((i * 7919) % 101) / 101 - 0.5));

// ---- the port against the Rust code (through wasm) ----
{
  const x = noisy(1000, RATE * 3);
  const js = new ToneShifter();
  js.setStation(1000);
  js.setTarget(600);
  const rust = new glue.WebToneShifter();
  rust.set_station(1000);
  rust.set_target(600);
  const a = Float32Array.from(x);
  for (let i = 0; i < a.length; i += 800) js.process(a.subarray(i, i + 800));
  const b = [];
  for (let i = 0; i < x.length; i += 800) b.push(...rust.process(x.subarray(i, i + 800)));
  let worst = 0;
  for (let i = 0; i < a.length; i++) worst = Math.max(worst, Math.abs(a[i] - b[i]));
  check('the port gives what the Rust code gives (within 1e-4)', a.length === b.length && worst < 1e-4, `largest difference ${worst.toExponential(2)}`);
  // a change of the station tone in the stream is followed in the same way
  const y = tone(1000, 4000);
  const js2 = new ToneShifter();
  js2.setStation(1000);
  js2.setTarget(600);
  const r2 = new glue.WebToneShifter();
  r2.set_station(1000);
  r2.set_target(600);
  const p1 = Float32Array.from(y);
  js2.process(p1);
  r2.process(y);
  js2.setStation(1300);
  r2.set_station(1300);
  const z = tone(1300, 4000);
  const p2 = Float32Array.from(z);
  js2.process(p2);
  const q2 = r2.process(z);
  let w2 = 0;
  for (let i = 0; i < p2.length; i++) w2 = Math.max(w2, Math.abs(p2[i] - q2[i]));
  check('... also across a move of the station tone', w2 < 1e-4, `${w2.toExponential(2)}`);
  js.setStation(Number.NaN);
  check('a station that is not a tone leaves the sound alone', !js.active());
  js.reset();
}

// ---- the cross-fade of a switch (T49.21): the port gives the Rust bits across it, and it does not click ----
{
  const maxStep = (a, b, y) => {
    let m = 0;
    for (let i = a; i < b - 1; i++) m = Math.max(m, Math.abs(y[i + 1] - y[i]));
    return m;
  };
  for (const [what, off, on] of [
    ['the chosen tone taken away', (j, r) => (j.setTarget(null), r.set_target(Number.NaN)), (j, r) => (j.setTarget(600), r.set_target(600))],
    ['the station gone', (j, r) => (j.setStation(null), r.set_station(Number.NaN)), (j, r) => (j.setStation(900), r.set_station(900))],
  ]) {
    const x = noisy(900, RATE * 2);
    const js = new ToneShifter();
    js.setStation(900);
    js.setTarget(600);
    const rust = new glue.WebToneShifter();
    rust.set_station(900);
    rust.set_target(600);
    const a = Float32Array.from(x);
    const b = [];
    const cut = 5000;
    const step = (from, to, block) => {
      for (let i = from; i < to; i += block) {
        const e = Math.min(to, i + block);
        js.process(a.subarray(i, e));
        b.push(...rust.process(x.subarray(i, e)));
      }
    };
    step(0, cut, 800);
    off(js, rust);
    step(cut, 9000, 333);
    on(js, rust);
    step(9000, a.length, 800);
    let worst = 0;
    for (let i = 0; i < a.length; i++) worst = Math.max(worst, Math.abs(a[i] - b[i]));
    check(`${what}, then back: the port gives what the Rust code gives (within 1e-4)`, a.length === b.length && worst < 1e-4, `${worst.toExponential(2)}`);
    // the fade is over after 80 samples: the plain sound, bit for bit (from the filtered noise-free tone)
    check(`${what}: after 10 ms the sound is the plain input`, a.subarray(cut + 80, 9000).every((v, i) => v === x[cut + 80 + i]));
  }
  // a steady tone: the step at the switch is not larger than twice the steady one
  for (const f of [400, 700, 1200]) {
    const y = tone(f, RATE * 2);
    const s = new ToneShifter();
    s.setStation(f);
    s.setTarget(600);
    s.process(y.subarray(0, 8000));
    s.setTarget(null);
    s.process(y.subarray(8000));
    const steady = Math.max(maxStep(6000, 7800, y), maxStep(9000, 11000, y));
    const at = maxStep(7999, 8160, y);
    check(`no click when the own tone is switched off (${f} Hz)`, at <= 2 * steady, `${(at / steady).toFixed(2)} x`);
  }
}

// ---- the shifter itself: pitch, level, blocks ----
{
  const x = tone(1200, RATE * 3);
  const run = (block) => {
    const s = new ToneShifter();
    s.setStation(1200);
    s.setTarget(600);
    const y = Float32Array.from(x);
    for (let i = 0; i < y.length; i += block) s.process(y.subarray(i, i + block));
    return y;
  };
  const y = run(800);
  const mid = y.subarray(RATE, RATE * 2);
  check('a station at 1200 Hz is played at 600 Hz (within 2 Hz)', Math.abs(peakNear(mid, 600) - 600) < 2, `${peakNear(mid, 600).toFixed(2)} Hz`);
  check('at the same level (within 0.3 dB)', Math.abs(20 * Math.log10(rms(mid) / rms(x.subarray(RATE, RATE * 2)))) < 0.3);
  const same = (u, v) => u.length === v.length && u.every((e, i) => e === v[i]);
  check('the blocks 64, 800 and 4096 give the same bits', same(run(64), y) && same(run(4096), y));
  check('the filter is as long as the Rust one', TAPS === 191);
}

// ---- the monitor core with the tone ----
const make = (o = {}) => new MonitorCore(8000, { seconds: 60, volume: 1, on: true, ...o });
function drive(core, blocks, state, f = 1000, deliver = () => {}) {
  const out = new Float32Array(128);
  const all = [];
  for (let k = 0; k < blocks; k++) {
    core.write(tone(f, 128, state.n));
    state.n += 128;
    core.render(out, 128);
    deliver();
    all.push(...out);
  }
  return Float32Array.from(all);
}
{
  const core = make();
  const st = { n: 0 };
  core.command({ cmd: 'tone', station: 1000, target: 600 });
  const live = drive(core, 400, st); // 6.4 s
  const mid = live.subarray(RATE * 3, RATE * 4);
  check('the live sound of a station at 1000 Hz plays at 600 Hz', Math.abs(peakNear(mid, 600) - 600) < 2 && ampAt(mid, 1000) < 0.01, `${peakNear(mid, 600).toFixed(2)} Hz`);
  check('at the level of the station', Math.abs(rms(mid) - rms(tone(1000, RATE))) < 0.03, `${rms(mid).toFixed(3)}`);
  // a replay at full speed is shifted too
  core.command({ cmd: 'replay', seconds: 5 });
  const replay = drive(core, 300, st);
  const rm = replay.subarray(RATE, RATE * 2);
  check('a replay at full speed plays at 600 Hz', core.mode === REPLAY && Math.abs(peakNear(rm, 600) - 600) < 2 && ampAt(rm, 1000) < 0.01, `${peakNear(rm, 600).toFixed(2)} Hz`);
  // the station moves (AFC): the sound follows and comes back to 600 Hz
  core.command({ cmd: 'live' });
  core.command({ cmd: 'tone', station: 1100, target: 600 });
  const moved = drive(core, 400, st, 1100);
  const mm = moved.subarray(RATE * 4, RATE * 5);
  check('a station that moved is followed to 600 Hz', Math.abs(peakNear(mm, 600) - 600) < 2, `${peakNear(mm, 600).toFixed(2)} Hz`);
  // the chosen tone off: the sound as it is
  core.command({ cmd: 'tone', station: 1100, target: null });
  const off = drive(core, 200, st, 1100);
  check('the own tone off plays the station at its own tone', Math.abs(peakNear(off.subarray(RATE, RATE * 2), 1100) - 1100) < 2);
}
{
  // a short loop (under the length of the buffer of shifted samples): a new tone is heard on the next pass, not the sound of the first pass
  const core = make();
  const st = { n: 0 };
  core.command({ cmd: 'tone', station: 1000, target: 600 });
  drive(core, 200, st);
  core.command({ cmd: 'loop', seconds: 1 });
  drive(core, 100, st); // 1.6 s: more than one pass
  core.command({ cmd: 'tone', station: 1000, target: 800 });
  const after = drive(core, 200, st); // 3.2 s
  const am = after.subarray(RATE * 2, RATE * 3);
  check('a short loop plays a new tone on its next pass', core.view().looping && Math.abs(peakNear(am, 800) - 800) < 2 && ampAt(am, 600) < 0.05, `${peakNear(am, 800).toFixed(2)} Hz, 600 Hz at ${ampAt(am, 600).toFixed(3)}`);
}
{
  // a stretched replay: shifted pieces go to the stretcher, the pitch is the chosen one and the speed the slow one
  const core = make();
  let stretcher = null;
  let gen = -1;
  const queue = [];
  core.stretch = {
    request: (m) => {
      if (m.start >= 0 || m.gen !== gen || !stretcher) {
        stretcher?.free();
        stretcher = new glue.WebStretcher(m.r, m.start >= 0 ? m.start : 0);
        gen = m.gen;
      }
      const src0 = stretcher.source_pos();
      queue.push({ gen: m.gen, out: stretcher.push(m.samples), src0, r: m.r });
    },
  };
  const deliver = () => {
    while (queue.length) core.onStretched(queue.shift());
  };
  const st = { n: 0 };
  core.command({ cmd: 'tone', station: 1500, target: 600 });
  drive(core, 800, st, 1500);
  core.command({ cmd: 'speed', speed: 0.5 });
  core.command({ cmd: 'replay', seconds: 8 });
  const start = core.view().heardS;
  const played = drive(core, 250, st, 1500, deliver);
  const mid = played.subarray(RATE, RATE * 3);
  check('a slow replay of a station at 1500 Hz plays at 600 Hz', core.mode === REPLAY && core.sact && Math.abs(peakNear(mid, 600) - 600) < 3 && ampAt(mid, 1500) < 0.01, `${peakNear(mid, 600).toFixed(2)} Hz`);
  check('at half speed', Math.abs(core.view().heardS - start - 2) < 0.2, `${(core.view().heardS - start).toFixed(2)} s heard in 4 s`);
  stretcher?.free();
}

console.log(failures === 0 ? 'all passed' : `${failures} failed`);
process.exit(failures === 0 ? 0 : 1);
