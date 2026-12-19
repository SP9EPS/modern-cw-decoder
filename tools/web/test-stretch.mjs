// T49.5: the slow replay of the Learn area. The time stretch is `cw_stretch::Stretcher` (the code of the program) run through the wasm `WebStretcher`;
// the monitor core (web/monitor.js) sends it pieces of the buffer and plays what comes back. Pure Node, no browser.
// usage: node tools/web/test-stretch.mjs [web/dist/pkg | web/dist/pkg-simd]
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { MonitorCore, RATE, LIVE, REPLAY, PAUSED, SPEEDS } from '../../web/monitor.js';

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
/** The frequency of a tone from its upward zero crossings. */
const freq = (x) => {
  let first = -1;
  let last = -1;
  let n = 0;
  for (let i = 1; i < x.length; i++) {
    if (x[i - 1] < 0 && x[i] >= 0) {
      const t = i - 1 + -x[i - 1] / (x[i] - x[i - 1]);
      if (first < 0) first = t;
      last = t;
      n++;
    }
  }
  return ((n - 1) * RATE) / (last - first);
};

// ---- the stretcher itself, through the wasm ----
{
  check('the speeds of the page are 100, 75, 50 and 35 %', JSON.stringify(SPEEDS) === '[1,0.75,0.5,0.35]');
  const x = tone(600, RATE * 4);
  for (const r of [0.75, 0.5, 0.35]) {
    const s = new glue.WebStretcher(r, 0);
    const parts = [];
    for (let i = 0; i < x.length; i += 800) parts.push(s.push(x.subarray(i, i + 800)));
    const y = Float32Array.from(parts.flatMap((p) => Array.from(p)));
    const want = x.length / r;
    check(`r=${r}: the output is ${(1 / r).toFixed(2)} times as long`, Math.abs(y.length - want) < 0.02 * want, `${y.length} for ${want.toFixed(0)}`);
    const mid = y.subarray(RATE * 2, RATE * 3);
    check(`r=${r}: the pitch is kept (within 1 %)`, Math.abs(freq(mid) - 600) < 6, `${freq(mid).toFixed(2)} Hz`);
    check(`r=${r}: the level is kept (within 1.5 dB)`, Math.abs(20 * Math.log10(rms(mid) / rms(x.subarray(RATE * 2, RATE * 3)))) < 1.5);
    check(`r=${r}: the place follows the source`, Math.abs(s.source_pos() / y.length - r) < 0.03, `${s.source_pos()} for ${y.length} samples`);
    s.free();
  }
  // the blocks do not change a bit
  const run = (block) => {
    const s = new glue.WebStretcher(0.5, 0);
    const parts = [];
    for (let i = 0; i < x.length; i += block) parts.push(s.push(x.subarray(i, i + block)));
    s.free();
    return Float32Array.from(parts.flatMap((p) => Array.from(p)));
  };
  const a = run(64);
  const same = (u, v) => u.length === v.length && u.every((e, i) => e === v[i]);
  check('the blocks 64, 800 and 4096 give the same bits', same(a, run(800)) && same(a, run(4096)));
}

// ---- the monitor core with the stretcher ----
/** A client that answers like the worker does (`web/decoder-worker.js`, `onStretchPort`), one block after the request; `plan` is the flat plan of Farnsworth. */
function loopback(core, plan = []) {
  let st = null;
  let fw = null;
  let gen = -1;
  const queue = [];
  core.stretch = {
    request: (m) => {
      const fresh = m.start >= 0 || m.gen !== gen;
      if (fresh || (m.r < 0.999) !== !!st) {
        if (st) st.free();
        st = m.r < 0.999 ? new glue.WebStretcher(m.r, m.farns ? 0 : m.start >= 0 ? m.start : 0) : null;
      }
      if (fresh || !!m.farns !== !!fw) {
        if (fw) fw.free();
        fw = m.farns ? new glue.WebFarnsworth() : null;
        if (fw) fw.set_plan(Float64Array.from(plan));
      }
      gen = m.gen;
      if (!fw) {
        const src0 = st.source_pos();
        const out = st.push(m.samples);
        queue.push({ gen: m.gen, out, src0, r: m.r });
        return;
      }
      const mid = fw.push_at(m.src, m.samples);
      const r = st ? m.r : 1;
      const fo0 = st ? st.source_pos() : fw.out_len() - mid.length;
      const out = st ? st.push(mid) : mid;
      const fm = out.length > 0 ? fw.marks(fo0, fo0 + out.length * r) : [];
      const marks = new Float64Array(fm.length);
      for (let i = 0; i < fm.length; i += 3) {
        marks[i] = (fm[i] - fo0) / r;
        marks[i + 1] = fm[i + 1];
        marks[i + 2] = fm[i + 2] ? 0 : r;
      }
      queue.push({ gen: m.gen, out, marks, r });
    },
  };
  return () => {
    while (queue.length) core.onStretched(queue.shift());
  };
}
const make = (o = {}) => new MonitorCore(8000, { seconds: 60, volume: 1, on: true, ...o });
function drive(core, deliver, blocks, state, input = true) {
  const out = new Float32Array(128);
  const all = [];
  for (let k = 0; k < blocks; k++) {
    if (input) {
      core.write(tone(600, 128, state.n));
      state.n += 128;
    }
    core.render(out, 128);
    deliver();
    all.push(...out);
  }
  return Float32Array.from(all);
}

{
  const core = make();
  const deliver = loopback(core);
  const st = { n: 0 };
  drive(core, deliver, 800, st); // 12.8 s of input
  core.command({ cmd: 'speed', speed: 0.5 });
  check('the speed is taken', core.view().speed === 0.5);
  core.command({ cmd: 'replay', seconds: 8 });
  check('a replay at half speed starts 8 s back', core.mode === REPLAY && core.sact && Math.abs(core.view().lagS - 8) < 0.1, String(core.view().lagS));
  const start = core.view().heardS;
  const played = drive(core, deliver, 250, st); // 4 s of output
  const heard = core.view().heardS - start;
  check('half speed: the sound heard moved half as far as the time that played', Math.abs(heard - 2) < 0.15, `${heard.toFixed(3)} s in 4 s`);
  const mid = played.subarray(RATE, RATE * 3);
  check('the pitch and the level of the slow replay are those of the sound', Math.abs(freq(mid) - 600) < 6 && Math.abs(rms(mid) - rms(tone(600, 8000))) < 0.03, `${freq(mid).toFixed(1)} Hz, rms ${rms(mid).toFixed(3)}`);
  check('the live sound is muted meanwhile and the replay stays a replay', core.mode === REPLAY);

  // another speed during the replay goes on from the sound that is heard
  const before = core.view().heardS;
  core.command({ cmd: 'speed', speed: 0.35 });
  check('a new speed goes on from the place that is heard', core.mode === REPLAY && Math.abs(core.view().heardS - before) < 0.02, `${before} ${core.view().heardS}`);
  drive(core, deliver, 200, st);
  const h2 = core.view().heardS - before;
  check('and plays at the new speed', Math.abs(h2 - 3.2 * 0.35) < 0.15, `${h2.toFixed(3)} s in 3.2 s`);

  // a pause keeps the place, resuming goes on from it
  core.command({ cmd: 'pause' });
  const at = core.view().heardS;
  const silent = drive(core, deliver, 100, st);
  check('a pause stops the output', core.mode === PAUSED && silent.every((v) => Math.abs(v) < 1e-3));
  check('a pause keeps the place that was heard', Math.abs(core.view().heardS - at) < 1e-9);
  core.command({ cmd: 'pause' });
  const again = drive(core, deliver, 60, st);
  check('it goes on at the same speed from there', core.mode === REPLAY && core.view().heardS >= at && core.view().heardS < at + 1, `${at} -> ${core.view().heardS}`);
  check('and there is sound again', rms(again.subarray(again.length - 2000)) > 0.1);

  // full speed again: nothing is stretched
  core.command({ cmd: 'speed', speed: 1 });
  check('100 % is a plain replay', core.mode === REPLAY && !core.sact);
  core.command({ cmd: 'live' });
  check('Live ends it', core.mode === LIVE && !core.sact);
}

{
  // no stretcher (the worker is not there): every replay is at full speed and the page is told so
  const core = make();
  const st = { n: 0 };
  drive(core, () => {}, 300, st);
  core.command({ cmd: 'speed', speed: 0.5 });
  core.command({ cmd: 'replay', seconds: 2 });
  check('without a stretcher the replay is at full speed', core.mode === REPLAY && !core.sact && core.view().speed === 1);
}

{
  // a stretcher that fails: the replay goes on at full speed from the place that was heard
  const core = make();
  core.stretch = { request: (m) => core.onStretched({ gen: m.gen, failed: true }) };
  const st = { n: 0 };
  drive(core, () => {}, 300, st);
  core.command({ cmd: 'speed', speed: 0.5 });
  core.command({ cmd: 'replay', seconds: 2 });
  drive(core, () => {}, 10, st);
  check('a failed stretcher gives a full-speed replay', core.mode === REPLAY && !core.sact && core.stretch === null);
}

{
  // an answer of an old stretcher is dropped
  const core = make();
  const deliver = loopback(core);
  const st = { n: 0 };
  drive(core, deliver, 300, st);
  core.command({ cmd: 'speed', speed: 0.5 });
  core.command({ cmd: 'replay', seconds: 3 });
  drive(core, () => {}, 2, st); // a request is out, the answer is not delivered
  core.command({ cmd: 'replay', seconds: 1 });
  deliver();
  check('an answer to an old replay is dropped', core.sbuf.head === 0, String(core.sbuf.head));
}

// ---- Farnsworth (T49.20): the same code through the wasm, and the monitor core with it ----
{
  // the vector shared with the program (`crates/cw-stretch/tests/farnsworth.rs`, f6): the same signal and plan, the same bits
  const x = Float32Array.from({ length: 20000 }, (_, i) => Math.fround(Math.fround(Math.fround((i * 7919) % 211 / 211) - 0.5) * Math.fround(0.4)));
  const plan = [2000, 2900, 450, 9000, 10600, 1600, 15000, 15400, 800];
  const run = (block) => {
    const f = new glue.WebFarnsworth();
    f.set_plan(Float64Array.from(plan));
    const parts = [];
    for (let i = 0; i < x.length; i += block) parts.push(f.push_at(i, x.subarray(i, i + block)));
    f.free();
    return Float32Array.from(parts.flatMap((p) => Array.from(p)));
  };
  const hash = (y) => {
    let h = 0x811c9dc5;
    const bytes = new Uint8Array(y.buffer, y.byteOffset, y.byteLength);
    for (const b of bytes) h = Math.imul(h ^ b, 0x01000193) >>> 0;
    return h;
  };
  const y = run(400);
  check('Farnsworth: the output is as long as the input and the added gaps', y.length === 20000 + 450 + 1600 + 800, String(y.length));
  check('Farnsworth: the bits are those of the program (F6)', hash(y) === 0x6c55a222, `0x${hash(y).toString(16)}`);
  const same = (u, v) => u.length === v.length && u.every((e, i) => e === v[i]);
  check('Farnsworth: the blocks 1, 7 and 4096 give the same bits', same(y, run(1)) && same(y, run(7)) && same(y, run(4096)));
  check('Farnsworth: the sound before the first gap is as it was', same(y.subarray(0, 2000), x.subarray(0, 2000)) && same(y.subarray(2900 + 450), x.subarray(2900, 9000)) === false);
}

{
  // the monitor core: a replay with Farnsworth at full speed and at half speed, through the same client as the worker
  const gaps = [];
  for (let k = 0; k < 9; k++) gaps.push(8000 * k + 4400, 8000 * k + 7600, 3200);
  const state = { n: 0 };
  const keyed = (n, from) => Float32Array.from({ length: n }, (_, i) => ((from + i) % 8000 < 4000 ? 0.5 * Math.sin((2 * Math.PI * 600 * (from + i)) / RATE) : 0));
  for (const speed of [1, 0.5]) {
    const core = make();
    const deliver = loopback(core, gaps);
    const out = new Float32Array(128);
    for (let k = 0; k < 600; k++) {
      core.write(keyed(128, state.n));
      state.n += 128;
      core.render(out, 128);
      deliver();
    }
    state.n = 0;
    core.command({ cmd: 'speed', speed });
    core.command({ cmd: 'farns', farns: 2 });
    core.command({ cmd: 'replay', seconds: 8 });
    check(`Farnsworth at ${speed}: a replay goes through the client`, core.mode === REPLAY && core.sact);
    const start = core.view().heardS;
    let played = 0;
    let maxHeard = start;
    let minHeard = start;
    let standing = 0;
    let prev = start;
    for (let k = 0; k < 1500 && core.mode === REPLAY; k++) {
      core.render(out, 128);
      deliver();
      played += 128;
      const h = core.view().heardS;
      if (h === null) break;
      maxHeard = Math.max(maxHeard, h);
      minHeard = Math.min(minHeard, h);
      if (Math.abs(h - prev) < 1e-9) standing++;
      prev = h;
    }
    check(`Farnsworth at ${speed}: the heard place never goes back`, minHeard >= start - 1e-6, `${start} ${minHeard}`);
    check(`Farnsworth at ${speed}: the heard place stands still while the added sound plays`, standing > 120 / speed, `${standing} blocks`);
    check(`Farnsworth at ${speed}: a gap made longer takes more time than the sound it replaces`, played / RATE > (maxHeard - start) / speed, `${(played / RATE).toFixed(2)} s for ${(maxHeard - start).toFixed(2)} s`);
  }
  // off again: a plain replay
  const core = make();
  const deliver = loopback(core, gaps);
  const st2 = { n: 0 };
  drive(core, deliver, 300, st2);
  core.command({ cmd: 'farns', farns: 2 });
  core.command({ cmd: 'farns', farns: 1 });
  core.command({ cmd: 'replay', seconds: 2 });
  check('Farnsworth off: a plain replay', core.mode === REPLAY && !core.sact);
}

console.log(failures === 0 ? 'all passed' : `${failures} failed`);
process.exit(failures === 0 ? 0 : 1);
