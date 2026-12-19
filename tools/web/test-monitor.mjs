// T49.4: the monitor of the Learn area (web/monitor.js): the ring buffer (limits and wrap), the decimation, the transport (a replay mutes the live
// sound and ends in it, a pause keeps its place while the lag grows, "Live" jumps to the head) and the worklet that wraps it.
// Pure logic, no browser. usage: node tools/web/test-monitor.mjs
import { MonitorCore, ReplayBuffer, RATE, LIVE, REPLAY, PAUSED } from '../../web/monitor.js';

let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};
const SCALE = 1e5; // a sample is its number / SCALE, so the output tells which sample plays

// ---- the buffer ----
const b = new ReplayBuffer(16);
for (let i = 0; i < 10; i++) b.push(i);
check('the oldest sample is 0 until the buffer is full', b.oldest === 0 && b.head === 10);
const out4 = new Float32Array(4);
check('a read inside the buffer', b.read(3, out4) === 4 && out4[0] === 3 && out4[3] === 6);
check('a read at the head gives what is there, past it nothing', b.read(8, out4) === 2 && b.read(10, out4) === 0);
for (let i = 10; i < 40; i++) b.push(i);
check('the buffer keeps the newest 16 and the numbers do not wrap', b.oldest === 24 && b.head === 40 && b.read(24, out4) === 4 && out4[0] === 24);
check('a read across the end of the storage', b.read(30, out4) === 4 && out4[0] === 30 && out4[3] === 33);
check('a lost sample is not there', b.read(23, out4) === 0 && b.at(23) === 0);
check('the default buffer is five minutes of 8 kHz (2.4 M samples)', new ReplayBuffer().data.length === 300 * 8000);

// ---- the core ----
const make = (o = {}) => new MonitorCore(8000, { seconds: 60, volume: 1, on: true, ...o });
const feed = (core, from, n) => {
  const a = new Float32Array(n);
  for (let i = 0; i < n; i++) a[i] = (from + i) / SCALE;
  core.write(a);
};
/** Runs `blocks` blocks of 128 samples: input arrives and the output is made, as the worklet does. Returns the last output block. */
const run = (core, state, blocks, input = true) => {
  const out = new Float32Array(128);
  for (let k = 0; k < blocks; k++) {
    if (input) {
      feed(core, state.n, 128);
      state.n += 128;
    }
    core.render(out, 128);
  }
  return out;
};
const indexOf = (v) => Math.round(v * SCALE);

{
  const core = make();
  const st = { n: 0 };
  const out = run(core, st, 200); // 3.2 s
  check('live: the sound follows the head at a small, steady distance (under 60 ms)', core.mode === LIVE && core.lagSamples() < 0.06 * RATE && core.lagSamples() >= 4, `lag ${core.lagSamples()}`);
  check('live: the output is the input a little later, at full volume', indexOf(out[127]) > core.buf.head - 0.06 * RATE && indexOf(out[127]) < core.buf.head, `${indexOf(out[127])} vs ${core.buf.head}`);
  check('live: no heard time is reported', core.view().heardS === null && core.view().lagS === 0);

  // a replay of the last 2 s: the past plays, the live sound does not
  core.command({ cmd: 'replay', seconds: 2 });
  check('a replay starts 2 s back', core.mode === REPLAY && Math.abs(core.lagSamples() - 2 * RATE) <= 1);
  const rep = run(core, st, 20);
  const behind = core.buf.head - indexOf(rep[127]);
  check('the replay plays the past, not the live sound (the newest sound is muted meanwhile)', behind > 2 * RATE - 3000, `plays ${indexOf(rep[127])}, head ${core.buf.head}`);
  check('the lag stays while new sound arrives', Math.abs(core.view().lagS - 2) < 0.05, String(core.view().lagS));
  check('the heard time is the place of the replay', Math.abs(core.view().heardS - core.pos / RATE) < 1e-9);
}

{
  // a replay with no more input reaches the head and is live again
  const core = make();
  const st = { n: 0 };
  run(core, st, 100);
  core.command({ cmd: 'replay', seconds: 1 });
  run(core, st, 70, false); // 1.12 s of output, no input
  check('a replay that reaches the live sound is live again', core.mode === LIVE && core.view().heardS === null, core.mode);
}

{
  // the monitor off: the live sound is silent, a replay still plays
  const core = make({ on: false });
  const st = { n: 0 };
  run(core, st, 100);
  const quiet = run(core, st, 40);
  check('the live monitor off gives silence', quiet.every((v) => Math.abs(v) < 1e-6));
  core.command({ cmd: 'replay', seconds: 1 });
  const rep = run(core, st, 40);
  check('a replay plays with the live monitor off', Math.abs(indexOf(rep[127])) > 0 && rep[127] !== 0);
  core.command({ cmd: 'on', on: true });
  core.command({ cmd: 'live' });
  const loud = run(core, st, 60);
  check('switching it on and going live gives sound', loud[127] > 0);
}

{
  // a pause keeps its place and the lag grows; resuming goes on from the same place; "Live" jumps
  const core = make();
  const st = { n: 0 };
  run(core, st, 100);
  core.command({ cmd: 'pause' });
  const at = core.pos;
  const silent = run(core, st, 200); // 3.2 s during which the sound arrives
  check('a pause stops the output', core.mode === PAUSED && silent.every((v) => Math.abs(v) < 1e-3));
  check('a pause keeps the place', core.pos === at);
  check('the lag grows while paused', Math.abs(core.view().lagS - (core.buf.head - at) / RATE) < 1e-9 && core.view().lagS > 3);
  core.command({ cmd: 'pause' });
  check('pause again resumes', core.mode === REPLAY);
  const go = run(core, st, 30);
  check('it goes on from the same place at one speed', core.pos > at && core.pos - at < 30 * 128 + 2 && indexOf(go[127]) >= at - 300, `${at} -> ${core.pos}`);
  check('the lag stays after the resume (no catch-up before the time stretch)', core.view().lagS > 3);
  core.command({ cmd: 'live' });
  check('Live jumps to the head', core.mode === LIVE && core.lagSamples() <= core.margin + 1);
}

{
  // the limits: a replay of more than the buffer holds starts at its oldest sample; from a time that is gone also
  const core = make({ seconds: 1 });
  const st = { n: 0 };
  run(core, st, 200); // 3.2 s into a 1 s buffer
  check('the buffer holds one second', core.buf.head - core.buf.oldest === RATE);
  core.command({ cmd: 'replay', seconds: 5 });
  check('a replay of more than the buffer holds starts at the oldest sample', core.pos === core.buf.oldest);
  core.command({ cmd: 'replayfrom', t: 0.5 });
  check('from a time that is gone also', core.pos === core.buf.oldest && core.mode === REPLAY);
  core.command({ cmd: 'replayfrom', t: core.buf.head / RATE + 5 });
  check('from a time at the head is the live sound', core.mode === LIVE);
}

{
  // a replay from the time of a word starts a little before it
  const core = make();
  const st = { n: 0 };
  run(core, st, 300);
  core.command({ cmd: 'replayfrom', t: 3 });
  check('from the time of a word starts 0.4 s before it', Math.abs(core.pos - 2.6 * RATE) < 1 && core.mode === REPLAY, String(core.pos));
  // a seek (T49.15, a click on the trace) starts exactly at the time: F4, the position within 0.1 s of it
  for (const tm of [0.5, 1.5, 2.9]) {
    core.command({ cmd: 'seek', t: tm });
    check(`a seek to ${tm} s starts there, not before it`, Math.abs(core.pos - tm * RATE) <= 0.1 * RATE && core.mode === REPLAY, String(core.pos));
  }
}

{
  // the decimation: any rate gives 8 kHz
  for (const rate of [48000, 44100, 96000, 16000]) {
    const core = new MonitorCore(rate, { seconds: 10 });
    const block = new Float32Array(1000).fill(0.5);
    for (let done = 0; done < rate; done += 1000) core.write(block, Math.min(1000, rate - done));
    check(`${rate} Hz input gives 8000 samples a second`, Math.abs(core.buf.head - 8000) <= 1, String(core.buf.head));
    check(`${rate} Hz: the level is kept`, Math.abs(core.buf.at(100) - 0.5) < 1e-6);
  }
}

// ---- the worklet that wraps it ----
{
  const posted = [];
  globalThis.sampleRate = 8000;
  globalThis.AudioWorkletProcessor = class {
    constructor() {
      this.port = { onmessage: null, postMessage: (m) => posted.push(m) };
    }
  };
  let Processor = null;
  globalThis.registerProcessor = (name, cls) => {
    check('registers "monitor-processor"', name === 'monitor-processor');
    Processor = cls;
  };
  await import('../../web/monitor-processor.js');
  const p = new Processor({ processorOptions: { volume: 1, on: true } });
  const input = new Float32Array(128).fill(0.25);
  const outBlock = [new Float32Array(128), new Float32Array(128)];
  let ok = true;
  for (let k = 0; k < 40; k++) ok = p.process([[input]], [outBlock]) && ok;
  check('process() keeps the node alive and fills every output channel', ok && outBlock[1][127] === outBlock[0][127] && outBlock[0][127] > 0);
  check('it reports the state about ten times a second (128 samples at 8 kHz are 16 ms: every sixth block)', posted.length >= 5 && posted.length <= 8 && posted[0].view.mode === 'live', String(posted.length));
  p.port.onmessage({ data: { cmd: 'pause' } });
  p.process([[input]], [outBlock]);
  check('a command over the port reaches the core', p.core.mode === PAUSED);
  p.port.onmessage({ data: { stop: true } });
  check('stop ends the node', p.process([[input]], [outBlock]) === false);
}

console.log(failures === 0 ? 'ALL PASS (monitor)' : `${failures} FAILED (monitor)`);
process.exit(failures === 0 ? 0 : 1);
