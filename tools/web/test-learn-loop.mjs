// T49.11: the loop of the Learn area (web/monitor.js): the fragment wraps at its end and never reaches the live sound, the ends fade (no click),
// a pause keeps the loop, a change of the speed stays in it, "Live", a new replay and `loopend` end it, a fragment under half a second is refused,
// and a slow loop (the stretcher is sent the fragment end to end) heards only places of the fragment. Pure logic, no browser.
// usage: node tools/web/test-learn-loop.mjs
import { MonitorCore, RATE, LIVE, REPLAY, PAUSED, LOOP_FADE } from '../../web/monitor.js';

let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};
const SCALE = 1e5;
const make = (o = {}) => new MonitorCore(8000, { seconds: 60, volume: 1, on: true, ...o });
const feed = (core, from, n) => {
  const a = new Float32Array(n);
  for (let i = 0; i < n; i++) a[i] = 1; // a constant: the output shows the fade alone
  core.write(a);
  return from + n;
};
const idx = (core) => core.heardS() * RATE;

{
  const core = make();
  let n = 0;
  for (let k = 0; k < 1500; k++) n = feed(core, n, 128); // 24 s
  check('a fragment under half a second is refused and nothing changes', core.loopLast(0.3) === false && core.mode === LIVE && !core.view().looping);
  check('a loop of 2 s starts', core.command({ cmd: 'loop', seconds: 2 }) === undefined && core.view().looping && core.mode === REPLAY);
  const start = core.loop.start;
  const end = core.loop.end;
  check('the fragment is the last 2 s', end - start === 2 * RATE && end === core.buf.head, `${start}..${end}`);
  // 7 s of output (3.5 passes), with input arriving: the place stays in the fragment, the loop never catches up with live
  const out = new Float32Array(128);
  const all = [];
  let inside = true;
  for (let k = 0; k < 7 * 62.5; k++) {
    n = feed(core, n, 128);
    core.render(out, 128);
    all.push(...out);
    const p = core.pos;
    if (p < start || p >= end + 1) inside = false;
  }
  check('the play position stays in the fragment through the wraps', inside && core.mode === REPLAY && core.view().looping);
  check('the heard time is inside the fragment', core.view().heardS * RATE >= start && core.view().heardS * RATE <= end, String(core.view().heardS));
  // the joins at the multiples of 16000 output samples are quiet, the middle is whole
  const peak = (a, b) => Math.max(...all.slice(a, b).map(Math.abs));
  let joinsQuiet = true;
  for (const j of [16000, 32000, 48000]) if (peak(j - 4, j + 4) > 0.1) joinsQuiet = false;
  check('the joins are faded (no click)', joinsQuiet, String(peak(15996, 16004)));
  check('the middle of the fragment is whole', peak(7000, 7100) > 0.95 && peak(23000, 23100) > 0.95);
  check('the fade is short (a tenth of a second from the join is whole)', peak(16000 + 3 * LOOP_FADE, 16000 + 3 * LOOP_FADE + 50) > 0.95);
  // a pause keeps the loop, resume plays it
  core.command({ cmd: 'pause' });
  check('a pause keeps the loop', core.mode === PAUSED && core.view().looping);
  core.command({ cmd: 'pause' });
  check('resume goes on as a loop', core.mode === REPLAY && core.view().looping);
  // a change of the speed without a stretcher stays in the loop
  core.command({ cmd: 'speed', speed: 0.5 });
  check('a change of the speed keeps the loop', core.view().looping && core.mode === REPLAY);
  core.command({ cmd: 'speed', speed: 1 });
  // a new replay is not a loop; Live and loopend end it
  core.command({ cmd: 'replay', seconds: 3 });
  check('a new replay is not a loop', !core.view().looping && core.mode === REPLAY);
  core.command({ cmd: 'loop', seconds: 2 });
  const h3 = core.buf.head - 3 * RATE;
  check('a loop during a replay ends at the sound that is heard, as in the program', core.loop.end === h3 && core.loop.start === h3 - 2 * RATE, `${core.loop.start}..${core.loop.end}`);
  core.command({ cmd: 'live' });
  check('"Live" ends the loop in the live sound', !core.view().looping && core.mode === LIVE);
  core.command({ cmd: 'loop', seconds: 2 });
  core.command({ cmd: 'loopend' });
  check('loopend ends the loop in the live sound', !core.view().looping && core.mode === LIVE && core.view().lagS === 0);
  core.command({ cmd: 'loopfrom', t: (core.buf.head - 3 * RATE) / RATE });
  check('a loop from a word starts 0.4 s before it', core.view().looping && Math.abs(core.loop.end - core.loop.start - 3.4 * RATE) < 2, `${core.loop.end - core.loop.start}`);
}

{
  // a slow loop: the stretcher is a stand-in that returns what it gets, at the speed it was asked for (here 1:1), the fragment arrives end to end
  const core = make();
  const asked = [];
  let src = 0;
  core.stretch = {
    request(m) {
      if (m.start >= 0) src = m.start;
      asked.push({ start: m.start, n: m.samples.length });
      const s0 = src;
      src += m.samples.length;
      queueMicrotask(() => core.onStretched({ gen: m.gen, out: m.samples, src0: s0, r: 1 }));
    },
  };
  let n = 0;
  for (let k = 0; k < 800; k++) n = feed(core, n, 128); // 12.8 s
  core.command({ cmd: 'speed', speed: 0.5 });
  core.command({ cmd: 'loop', seconds: 2 });
  const { start, end } = core.loop;
  const out = new Float32Array(128);
  let inside = true;
  let asks = 0;
  for (let k = 0; k < 600; k++) {
    n = feed(core, n, 128);
    core.render(out, 128);
    await Promise.resolve();
    const h = core.view().heardS * RATE;
    if (h < start - 1 || h > end + 1) inside = false;
    asks = asked.length;
  }
  check('a slow loop stays in its fragment and in the replay', inside && core.view().looping && core.mode === REPLAY);
  check('the stretcher is asked for the fragment end to end, started once', asked.filter((a) => a.start >= 0).length === 1 && asks > 4, `${asks}`);
  core.command({ cmd: 'loopend' });
  check('ending a slow loop is the live sound', !core.view().looping && core.mode === LIVE);
}

console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
