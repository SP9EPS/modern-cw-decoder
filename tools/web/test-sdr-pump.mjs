// FUNC7.11: web/sdr-pump.js against a stand-in of the bridge and of the decoder's port. usage: node tools/web/test-sdr-pump.mjs
import { SdrPump, MAX_QUEUE } from '../../web/sdr-pump.js';

let failed = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok || !detail ? '' : ' | ' + detail}`);
  if (!ok) failed += 1;
};
const tick = () => new Promise((r) => setTimeout(r, 0));

// a bridge whose sample number k has the value k mod 1000, `made` samples so far; one answer has at most 2 s
const bridge = { made: 0, dial: 7030000, down: false };
const fetchFn = async (url) => {
  if (bridge.down) throw new Error('down');
  const since = Number(/since=(\d+)/.exec(url)[1]);
  const from = since > bridge.made ? bridge.made : since;
  const n = Math.min(16000, bridge.made - from);
  const b = new ArrayBuffer(16 + 2 * n);
  const v = new DataView(b);
  v.setBigUint64(0, BigInt(from), true);
  v.setFloat64(8, bridge.dial, true);
  for (let i = 0; i < n; i += 1) v.setInt16(16 + 2 * i, (from + i) % 1000, true);
  return { ok: true, status: 200, headers: new Headers({ ...(bridge.clock && { 'X-CW-Clock': bridge.clock }), ...(bridge.holes && { 'X-CW-Holes': bridge.holes }) }), arrayBuffer: async () => b };
};
/** A decoder's port: it keeps the blocks and gives a buffer back when told to (`back()`), or at once (`fast`). */
const decoder = (fast) => ({
  got: [], clocks: [], holes: [], receiver: 0, due: 0, closed: false, onmessage: null,
  postMessage(buffer) {
    if (buffer.receiver) return void (this.receiver += 1);
    if (buffer.holes) return void this.holes.push([this.got.length, ...buffer.holes]);
    if (buffer.clock) return void this.clocks.push([this.got.length, ...buffer.clock]);
    this.got.push(new Float32Array(buffer));
    this.due += 1;
    if (fast) queueMicrotask(() => this.back());
  },
  back() { this.due -= 1; this.onmessage({}); },
  close() { this.closed = true; },
});
const samplesOf = (p) => p.got.flatMap((b) => [...b.subarray(2)].map((x) => Math.round(x * 32768)));
const inOrder = (list, from) => list.every((x, i) => x === (from + i) % 1000);

// the pace is the test's: a turn goes when `go()` is called
let go = null;
const waits = [];
const told = [];
const pump = new SdrPump('', 0, (m) => told.push(m), { fetchFn, sleep: (ms) => (waits.push(ms), new Promise((r) => (go = r))) });
const turn = async () => { go(); await tick(); await tick(); };

const a = decoder(true);
pump.setPort(a);
bridge.made = 8000;
pump.run();
await tick();
await tick();
check('one turn hands over every whole block, not one', a.got.length === 3 && inOrder(samplesOf(a), 0), String(a.got.length));
check('the page is told the dial and the count', told.length === 1 && told[0].dial === 7030000 && told[0].samples === 8000 && told[0].failures === 0 && !told[0].again, JSON.stringify(told));
check('after a second of sound and more the next request goes at once', waits[0] === 10, JSON.stringify(waits));
bridge.made = 8800;
await turn();
check('else at the pace of the poll', waits[1] === 100, JSON.stringify(waits));

// the session is replaced: nothing goes out, nothing is lost
const slow = decoder(false);
pump.setPort(null);
check('without a block on its way the port is let go at once', a.closed && told.at(-1).type === 'detached');
pump.setPort(slow);
bridge.made = 20000;
await turn();
check('one block at a time while the decoder is busy', slow.got.length === 1 && slow.due === 1, String(slow.got.length));
pump.setPort(null);
check('the last block is waited for', slow.got.length === 1 && !slow.closed && told.at(-1).type === 'turn');
slow.back();
check('then the port is let go and gets no more', slow.closed && slow.got.length === 1 && told.at(-1).type === 'detached');
bridge.made = 30000;
await turn();
const b = decoder(true);
pump.setPort(b);
await tick();
const all = [...samplesOf(a), ...samplesOf(slow), ...samplesOf(b)];
check('the new session goes on where the old one ended', all.length > 26000 && inOrder(all, 0) && b.got.at(-1)[0] === 0, String(all.length));

// failures, and the bridge started again on its own frequency
bridge.down = true;
await turn();
await turn();
check('failures are counted and asked more slowly', told.at(-1).failures === 2 && told.at(-1).dial === null && waits.at(-1) === 500, JSON.stringify(told.at(-1)));
Object.assign(bridge, { down: false, made: 100, dial: 7000000 });
await turn();
check('a new start of the bridge is told, with its dial', told.at(-1).again && told.at(-1).failures === 0, JSON.stringify(told.at(-1)));
bridge.made = 6000;
await turn();
check('and followed', !told.at(-1).again && told.at(-1).samples === 5900 && told.at(-1).dial === 7000000, JSON.stringify(told.at(-1)));

// T44.41: the hour of a sample goes to the decoder just before the block that holds it, once, with the place in that block; no answer comes to it
{
  const before = [...a.clocks, ...slow.clocks];
  check('no hour is told without an outage', before.length === 0, JSON.stringify(before));
  const started = b.clocks.length; // (the bridge that was started again: the page's own silence and hour)
  check('a new start of the bridge gives an hour', started === 1 && Math.abs(b.clocks[0][1].unix - Date.now() / 1000) < 10, JSON.stringify(b.clocks));
  const waiting = pump.queue.waiting;
  bridge.clock = `${bridge.made + 3000} 1700000040.5`;
  const blocks = b.got.length;
  bridge.made += 8000;
  await turn();
  await turn();
  const [at, point] = b.clocks.at(-1);
  check('the hour of the receiver that came back goes with its block, once', b.clocks.length === started + 1 && b.got.length > blocks && point.unix === 1700000040.5
    && (at - blocks) * 2048 + point.offset === waiting + 3000 && point.offset < 2048, JSON.stringify([waiting, blocks, b.clocks]));
  bridge.clock = null;
}

// T44.43: the place where sound is missing goes to the decoder just before the block that holds it, once
{
  check('each session is told that a receiver brings the sound', [a, slow, b].every((p) => p.receiver === 1));
  check('no hole is told without one', a.holes.length === 0 && slow.holes.length === 0);
  const started = b.holes.length; // (the bridge that was started again: the page's own silence)
  check('a new start of the bridge is a hole with its silence', started === 1 && b.holes[0][1].filled === 3, JSON.stringify(b.holes));
  const waiting = pump.queue.waiting;
  bridge.holes = `${bridge.made + 3000}:3.000 ${bridge.made + 3500}:0.000`;
  const blocks = b.got.length;
  bridge.made += 8000;
  await turn();
  bridge.holes = null;
  await turn();
  const told = b.holes.slice(started).flatMap(([at, ...all]) => all.map((h) => [(at - blocks) * 2048 + h.offset - waiting, h.filled]));
  check('a hole goes with its block, once', JSON.stringify(told) === '[[3000,3],[3500,0]]', JSON.stringify(told));
}

// a session replaced for 9 s: the queue takes what fits and the bridge (a ring of 8 s) keeps the rest
{
  const start = bridge.made;
  pump.setPort(null);
  for (let i = 0; i < 90; i += 1) {
    bridge.made += 800;
    await turn();
  }
  const kept = bridge.made - pump.queue.since;
  check('while a session is replaced the bridge keeps what does not fit', kept > 0 && kept < 8 * 8000 && pump.queue.lost === 0, `${kept} ${pump.queue.lost}`);
  const c = decoder(true);
  pump.setPort(c);
  for (let i = 0; i < 12; i += 1) {
    await tick();
    await turn();
  }
  const list = samplesOf(c);
  check('and all of it is read afterwards', pump.queue.lost === 0 && bridge.made === pump.queue.since && inOrder(list, list[0]) && list.length >= 9 * 8000 - 2048, `${start} ${list.length} ${pump.queue.lost}`);
}

// a decoder that stands still: at most the queue waits, the rest is counted
const stuck = decoder(false);
pump.port.back = null;
pump.port.postMessage = (b) => stuck.postMessage(b);
stuck.onmessage = pump.port.onmessage;
for (let i = 0; i < 6; i += 1) {
  bridge.made += 16000;
  await turn();
}
for (let i = 0; i < 60 && stuck.due; i += 1) stuck.back();
const lost = stuck.got.at(-1)[0];
check('what does not fit into 6 s is counted as lost', lost > 0 && lost + MAX_QUEUE >= 96000 - 16000 && stuck.got.length * 2048 <= MAX_QUEUE + 2 * 2048, `${lost} ${stuck.got.length}`);
check('and it is a hole', stuck.holes.length > 0 && stuck.holes[0][1].offset === 0 && stuck.holes[0][1].filled === 0, JSON.stringify(stuck.holes));
pump.stop();
const n = told.length;
await turn();
check('stopped is stopped', told.length === n);
console.log(failed === 0 ? 'ALL PASS (sdr-pump)' : `${failed} FAILED (sdr-pump)`);
process.exit(failed === 0 ? 0 : 1);
