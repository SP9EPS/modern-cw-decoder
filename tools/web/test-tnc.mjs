// T13.9: web/tnc.js against a stand-in for navigator.serial (no browser needed).
import assert from 'node:assert/strict';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const { TncPort, CAPACITY, OPEN_OPTIONS, TEST_TEXT } = await import(pathToFileURL(path.join(root, 'web/tnc.js')).href);
// T39.46: the level in words and the TNC mark (the limits of `statusbar.rs`)
const { HELD_MAX_DBFS, LevelClock, levelWord, shownPeak, tncMark, tncLabel } = await import(pathToFileURL(path.join(root, 'web/levelword.js')).href);

let failures = 0;
async function test(name, fn) {
  try {
    await fn();
    console.log(`PASS ${name}`);
  } catch (e) {
    failures++;
    console.log(`FAIL ${name}: ${e && e.stack ? e.stack : e}`);
  }
}

class MockPort extends EventTarget {
  constructor() {
    super();
    this.openOptions = null;
    this.chunks = [];
    this.failWrites = false;
    this.hold = null;
    this.closed = false;
    this.readableTouched = false;
    this.openError = null;
    this._writable = null;
    this.forgotten = false;
    this.forgetError = null;
    this.stuckClose = false;
    this.aborts = 0;
    this.rejectOnAbort = true; // as in Chrome: the pending write of an aborted stream is rejected
  }
  async forget() {
    if (this.forgetError) throw this.forgetError;
    this.forgotten = true;
  }
  get readable() {
    this.readableTouched = true;
    return null;
  }
  get writable() {
    return this._writable;
  }
  async open(options) {
    if (this.openError) throw this.openError;
    this.openOptions = options;
    // a real port makes a new stream at every open
    this._writable = new WritableStream({
      write: async (chunk, controller) => {
        // as in Chrome: aborting the stream ends the pending write of the driver (its signal fires)
        const aborted = new Promise((r) =>
          controller.signal.addEventListener('abort', () => {
            this.aborts++;
            r();
          }),
        );
        let wasAborted = false;
        if (this.hold) await (this.deaf ? this.hold : Promise.race([this.hold, aborted.then(() => (wasAborted = true))]));
        if (wasAborted && this.rejectOnAbort) throw new Error('This operation was aborted');
        if (this.failWrites) throw new Error('write failed');
        this.chunks.push(Uint8Array.from(chunk));
      },
    });
  }
  async close() {
    // as in Chrome: a port whose stream is still locked cannot be closed
    if (this.stuckClose || (this._writable && this._writable.locked)) throw new TypeError('The port cannot be closed: a stream is locked.');
    this.closed = true;
  }
  get bytes() {
    return Buffer.concat(this.chunks.map((c) => Buffer.from(c)));
  }
}

function setup({ port = new MockPort(), requestError = null, granted = [] } = {}) {
  const states = [];
  const dropped = [];
  const serial = {
    calls: 0,
    granted,
    requestPort: async () => {
      serial.calls++;
      if (requestError) throw requestError;
      return port;
    },
    getPorts: async () => [...serial.granted, port],
  };
  const tnc = new TncPort({ serial, onState: (s) => states.push(s), onDropped: (n) => dropped.push(n) });
  return { port, tnc, states, dropped, serial };
}
const settle = () => new Promise((r) => setTimeout(r, 20));

await test('open with the five parameters, nothing is read', async () => {
  const { port, tnc, serial } = setup();
  await tnc.connect();
  assert.equal(serial.calls, 1);
  assert.deepEqual(port.openOptions, { baudRate: 9600, dataBits: 8, stopBits: 1, parity: 'none', flowControl: 'none' });
  assert.deepEqual(Object.keys(port.openOptions).sort(), Object.keys(OPEN_OPTIONS).sort());
  assert.equal(tnc.state, 'open');
  tnc.enqueue(new TextEncoder().encode('X\r\n'));
  await settle();
  assert.equal(port.readableTouched, false);
});

await test('bytes are written unchanged and in order', async () => {
  const { port, tnc } = setup();
  await tnc.connect();
  const parts = ['CQ TEST', ' DE SP9ABC', '\r\n', 'K\r\n'];
  for (const p of parts) tnc.enqueue(new TextEncoder().encode(p));
  await settle();
  assert.equal(port.bytes.toString('latin1'), parts.join(''));
  assert.equal(tnc.written, parts.join('').length);
});

await test('the test button sends the test line', async () => {
  const { port, tnc } = setup();
  await tnc.connect();
  tnc.test();
  await settle();
  assert.equal(port.bytes.toString('latin1'), 'CQ TEST DE TEST K\r\n');
  assert.equal(TEST_TEXT, 'CQ TEST DE TEST K\r\n');
});

await test('the queue holds at most 4096 bytes and drops the oldest', async () => {
  const { port, tnc, dropped } = setup();
  await tnc.connect();
  let release;
  port.hold = new Promise((r) => (release = r));
  const fill = (ch, n) => new TextEncoder().encode(ch.repeat(n));
  tnc.enqueue(fill('A', 3000)); // taken by the pump, blocked in the write
  await settle();
  tnc.enqueue(fill('B', 3000));
  tnc.enqueue(fill('C', 3000));
  assert.equal(tnc.queued, CAPACITY);
  assert.deepEqual(dropped, [1904]);
  tnc.enqueue(fill('D', 5000)); // more than the capacity in one piece
  assert.equal(tnc.queued, CAPACITY);
  release();
  await settle();
  const got = port.bytes.toString('latin1');
  assert.equal(got, 'A'.repeat(3000) + 'D'.repeat(CAPACITY));
  // 1904 from B and C, then 904 cut from D and the 4096 queued bytes pushed out by it
  // the count is the sum since the gap began (the page shows one number), and it starts again when the gap is over
  assert.deepEqual(dropped.slice(0, 2), [1904, 1904 + 904 + 4096]);
  assert.equal(dropped.at(-1), 0, 'the write returned: the gap is over');
});

await test('a write that does not return is reported as not answering, and as resumed when it returns (T12.6)', async () => {
  const port = new MockPort();
  const states = [];
  const dropped = [];
  const serial = { requestPort: async () => port };
  const tnc = new TncPort({ serial, onState: (s) => states.push(s), onDropped: (n) => dropped.push(n), stallMs: 30 });
  await tnc.connect();
  let release;
  port.hold = new Promise((r) => (release = r));
  tnc.enqueue(new TextEncoder().encode('A'));
  await new Promise((r) => setTimeout(r, 80));
  assert.equal(states.filter((s) => s.kind === 'stalled').length, 1, 'reported once');
  assert.equal(tnc.state, 'open', 'the port stays open: decoding goes on');
  // the queue goes on taking text and dropping the oldest, with the count
  tnc.enqueue(new Uint8Array(CAPACITY + 10).fill(66));
  assert.deepEqual(dropped, [10]);
  assert.equal(tnc.stalled, true, 'the page shows the waiting state');
  release();
  await settle();
  assert.equal(states.filter((s) => s.kind === 'resumed').length, 1);
  assert.equal(tnc.stalled, false);
  // a quick write reports nothing
  const before = states.length;
  tnc.enqueue(new TextEncoder().encode('C'));
  await new Promise((r) => setTimeout(r, 80));
  assert.equal(states.length, before);
});

await test('dropped byte count is exact', async () => {
  const { port, tnc, dropped } = setup();
  await tnc.connect();
  let release;
  port.hold = new Promise((r) => (release = r));
  tnc.enqueue(new Uint8Array(10).fill(65));
  await settle();
  tnc.enqueue(new Uint8Array(4000).fill(66)); // fits
  tnc.enqueue(new Uint8Array(200).fill(67)); // 104 over
  tnc.enqueue(new Uint8Array(CAPACITY + 50).fill(68)); // 50 cut from the piece, the whole old queue dropped
  assert.deepEqual(dropped, [104, 104 + 50 + 4096]);
  release();
  await settle();
  assert.equal(port.bytes.length, 10 + CAPACITY);
});

await test('a failed write pauses writing and is reported once, no exception', async () => {
  const { port, tnc, states } = setup();
  await tnc.connect();
  port.failWrites = true;
  tnc.enqueue(new TextEncoder().encode('ABC'));
  await settle();
  assert.equal(tnc.state, 'error');
  const err = states.filter((s) => s.kind === 'write');
  assert.equal(err.length, 1);
  assert.match(err[0].error, /write failed/);
  tnc.enqueue(new TextEncoder().encode('DEF')); // ignored while paused
  await settle();
  assert.equal(tnc.queued, 0);
  assert.equal(port.bytes.length, 0);
});

await test('after an error the port can be connected again', async () => {
  const { port, tnc } = setup();
  await tnc.connect();
  port.failWrites = true;
  tnc.enqueue(new TextEncoder().encode('A'));
  await settle();
  assert.equal(tnc.state, 'error');
  port.failWrites = false;
  await tnc.connect();
  assert.equal(tnc.state, 'open');
  tnc.enqueue(new TextEncoder().encode('OK'));
  await settle();
  assert.equal(port.bytes.toString('latin1'), 'OK');
});

await test('a disconnect event closes the port and tells the page', async () => {
  const { port, tnc, states } = setup();
  await tnc.connect();
  port.dispatchEvent(new Event('disconnect'));
  await settle();
  assert.equal(tnc.state, 'closed');
  assert.equal(port.closed, true);
  assert.ok(states.some((s) => s.kind === 'lost'));
  tnc.enqueue(new TextEncoder().encode('X'));
  assert.equal(tnc.queued, 0);
});

await test('disconnect() releases the port', async () => {
  const { port, tnc } = setup();
  await tnc.connect();
  await tnc.disconnect();
  assert.equal(tnc.state, 'closed');
  assert.equal(port.closed, true);
  await tnc.disconnect(); // twice is fine
});

await test('closing the chooser is not an error; other failures are', async () => {
  let r = setup({ requestError: Object.assign(new Error('No port selected by the user.'), { name: 'NotFoundError' }) });
  await r.tnc.connect();
  assert.equal(r.tnc.state, 'closed');
  assert.equal(r.states.length, 0);
  r = setup({ requestError: Object.assign(new Error('blocked by policy'), { name: 'SecurityError' }) });
  await r.tnc.connect();
  assert.equal(r.states.length, 1);
  assert.equal(r.states[0].kind, 'open');
});

await test('a port that cannot be opened is reported and closed again', async () => {
  const port = new MockPort();
  port.openError = Object.assign(new Error('Failed to open serial port.'), { name: 'NetworkError' });
  const { tnc, states } = setup({ port });
  await tnc.connect();
  assert.equal(tnc.state, 'closed');
  assert.equal(states.at(-1).kind, 'open');
  assert.match(states.at(-1).error, /Failed to open/);
});

await test('without Web Serial nothing happens', async () => {
  const tnc = new TncPort({ serial: undefined, onState: () => assert.fail('no state change expected') });
  assert.equal(tnc.supported, false);
  await tnc.connect();
  tnc.enqueue(new Uint8Array([65]));
  assert.equal(tnc.queued, 0);
});

await test('the level is said in words only while a signal runs (T39.46)', async () => {
  const clock = new LevelClock();
  clock.tick(0, true, -50);
  assert.equal(levelWord(false, -20, false, clock, 9), null, 'nothing runs');
  assert.equal(levelWord(false, -100, false, clock, 9), null, 'nothing runs, silence');
  assert.equal(levelWord(true, -100, false, clock, 4.9), null, 'silence for a moment');
  assert.equal(levelWord(true, -100, false, clock, 5), 'silent', 'no sound at all for five seconds (T67.38a)');
  assert.equal(levelWord(true, -3, false, clock, 0.1), 'loud', 'above -6 dBFS');
  assert.equal(levelWord(true, shownPeak(0, true), false, clock, 0.1), 'good', 'a peak of the level control of a receiver is not too loud (T44.38)');
  assert.deepEqual([shownPeak(0, true), shownPeak(-20, true), shownPeak(0, null)], [HELD_MAX_DBFS, -20, 0]);
  assert.equal(levelWord(true, -50, true, clock, 0.1), 'loud', 'the overload light');
  assert.equal(levelWord(true, -20, false, clock, 0.1), 'good');
  assert.equal(levelWord(true, -50, false, clock, 4.9), 'good', 'quiet only after five seconds');
  assert.equal(levelWord(true, -50, false, clock, 5), 'quiet');
  clock.tick(6, true, -20);
  assert.equal(clock.aboveQuietS, 6, 'the level came up: the clock restarts');
  clock.tick(7, false, -20);
  assert.equal(clock.aboveQuietS, 7, 'nothing runs: the clock follows the time');
});

await test('the TNC mark: open, closed while the decoder runs (an error), idle (T39.46)', async () => {
  assert.equal(tncMark(true, false), 'open');
  assert.equal(tncMark(false, true), 'closedWhileRunning');
  assert.equal(tncMark(false, false), 'idle');
  const t = (key, ...a) => (key === 'tnc_status' ? `TNC ${a[0]}` : key === 'tnc_waiting_word' ? 'waiting for N1MM' : 'closed');
  assert.equal(tncMark(true, true, true), 'waiting', 'open, but N1MM takes nothing: not an error');
  assert.equal(tncMark(true, true, false), 'open');
  assert.equal(tncLabel('waiting', 'COM16', t), '◐ TNC COM16: waiting for N1MM');
  assert.equal(tncLabel('open', 'COM16', t), '● TNC COM16');
  assert.equal(tncLabel('closedWhileRunning', 'COM16', t), '✕ TNC COM16: closed');
  assert.equal(tncLabel('idle', '', t), '○ TNC');
});

await test('earlier grants are forgotten before the chosen port is opened, the chosen one stays (T12.7b)', async () => {
  const other = new MockPort();
  const { port, tnc } = setup({ granted: [other] });
  await tnc.connect();
  assert.equal(tnc.state, 'open');
  assert.equal(other.forgotten, true, 'the other end of the pair is forgotten');
  assert.equal(port.forgotten, false, 'the chosen port is kept while it is open');
  assert.equal(await tnc.forgetPorts(), 1, 'the button forgets the others and spares the open port');
});

await test('Disconnect forgets the port too (T12.7b)', async () => {
  const { port, tnc } = setup();
  await tnc.connect();
  await tnc.disconnect();
  assert.equal(port.closed, true);
  assert.equal(port.forgotten, true);
});

await test('without forget() nothing is forgotten and nothing breaks (T12.7b)', async () => {
  const port = new MockPort();
  port.forget = undefined;
  const { tnc, states } = setup({ port, granted: [Object.assign(new MockPort(), { forget: undefined })] });
  await tnc.connect();
  assert.equal(await tnc.forgetPorts(), 0);
  await tnc.disconnect();
  assert.equal(port.closed, true);
  assert.equal(states.at(-1).state, 'closed');
  const bare = new TncPort({ serial: { requestPort: async () => port }, onState: () => {} });
  assert.equal(await bare.forgetPorts(), 0, 'no getPorts: nothing to do');
});

await test('a failing forget() does not stop the connection (T12.7b)', async () => {
  const other = Object.assign(new MockPort(), { forgetError: new Error('gone') });
  const { tnc } = setup({ granted: [other] });
  await tnc.connect();
  assert.equal(tnc.state, 'open');
});

await test('Disconnect during a pending write aborts it and closes the port (T12.7c)', async () => {
  const { port, tnc, states } = setup();
  await tnc.connect();
  port.hold = new Promise(() => {}); // never returns by itself
  tnc.enqueue(new TextEncoder().encode('AB'));
  await settle(); // the write is pending: the other side is not open
  await tnc.disconnect();
  assert.equal(port.aborts, 1, 'the pending write was aborted');
  assert.equal(port.closed, true, 'and the port is closed');
  assert.equal(tnc.state, 'closed');
  assert.ok(!states.some((s) => s.kind === 'busy'), 'no "still busy" message');
});

await test('a pending write that the abort cannot end does not hang Disconnect (T12.7c)', async () => {
  const port = new MockPort();
  const states = [];
  const tnc = new TncPort({ serial: { requestPort: async () => port }, onState: (s) => states.push(s), abortWaitMs: 30 });
  await tnc.connect();
  port.deaf = true; // the driver ignores the abort
  port.hold = new Promise(() => {}); // never returns
  tnc.enqueue(new TextEncoder().encode('AB'));
  await settle();
  const t0 = Date.now();
  await tnc.disconnect();
  assert.ok(Date.now() - t0 < 1000, 'bounded wait');
  assert.equal(tnc.state, 'closed');
});

await test('a port that cannot be closed is reported as still busy, not silently (T12.7c)', async () => {
  const { port, tnc, states } = setup();
  await tnc.connect();
  port.stuckClose = true;
  await tnc.disconnect();
  assert.equal(tnc.state, 'closed');
  const busy = states.filter((s) => s.kind === 'busy');
  assert.equal(busy.length, 1);
  assert.equal(port.forgotten, false, 'a port that is still open is not forgotten');
});

await test('Disconnect during a pending write shows no write error: the abort is not a failure (W1)', async () => {
  const { port, tnc, states } = setup();
  await tnc.connect();
  port.hold = new Promise(() => {});
  tnc.enqueue(new TextEncoder().encode('AB'));
  await settle();
  await tnc.disconnect();
  await settle();
  assert.equal(port.aborts, 1);
  assert.ok(!states.some((s) => s.kind === 'write' || s.state === 'error'), JSON.stringify(states));
  assert.equal(tnc.state, 'closed');
  assert.deepEqual(states.at(-1), { state: 'closed' });
});

await test('a lost device during a pending write is a "lost", not a write error (W1)', async () => {
  const { port, tnc, states } = setup();
  await tnc.connect();
  port.hold = new Promise(() => {});
  tnc.enqueue(new TextEncoder().encode('AB'));
  await settle();
  port.dispatchEvent(new Event('disconnect'));
  await settle();
  assert.ok(!states.some((s) => s.kind === 'write'), JSON.stringify(states));
  assert.equal(states.filter((s) => s.kind === 'lost').length, 1);
});

await test('Disconnect pressed while the lost port is being released reports no loss (D3)', async () => {
  const { port, tnc, states } = setup();
  await tnc.connect();
  port.dispatchEvent(new Event('disconnect')); // the release starts
  await tnc.disconnect(); // the user presses Disconnect at the same moment
  await settle();
  assert.ok(!states.some((s) => s.kind === 'lost'), JSON.stringify(states));
  assert.equal(tnc.state, 'closed');
});

await test('a write the abort cannot end does not stop the next connection from writing (W2)', async () => {
  const port = new MockPort();
  const states = [];
  const tnc = new TncPort({ serial: { requestPort: async () => port }, onState: (s) => states.push(s), abortWaitMs: 20, stallMs: 40 });
  await tnc.connect();
  port.deaf = true;
  port.hold = new Promise(() => {}); // the first write never returns
  tnc.enqueue(new TextEncoder().encode('OLD'));
  await settle();
  await tnc.disconnect();
  assert.equal(tnc.state, 'closed');
  // the next connection gets a working stream; the old pump is still stuck in its write
  port.deaf = false;
  port.hold = null;
  await tnc.connect();
  assert.equal(tnc.state, 'open');
  tnc.enqueue(new TextEncoder().encode('NEW'));
  await settle();
  assert.equal(port.bytes.toString('latin1'), 'NEW', 'the new connection writes');
  // and a new connection that is stuck again is reported as not answering
  port.hold = new Promise(() => {});
  tnc.enqueue(new TextEncoder().encode('X'));
  await new Promise((r) => setTimeout(r, 100));
  assert.ok(states.some((s) => s.kind === 'stalled'), 'the new pump reports');
});

await test('Connect in the error state does not forget the old port before one is chosen (D2)', async () => {
  const { port, tnc } = setup();
  await tnc.connect();
  port.failWrites = true;
  tnc.enqueue(new TextEncoder().encode('A'));
  await settle();
  assert.equal(tnc.state, 'error');
  let chosen;
  const second = new MockPort();
  let sawForgotten;
  tnc.serial.requestPort = () =>
    new Promise((r) => {
      chosen = () => {
        sawForgotten = port.forgotten;
        r(second);
      };
    });
  const connecting = tnc.connect();
  await settle();
  assert.equal(tnc.connecting, true, 'the chooser is open');
  chosen();
  await connecting;
  assert.equal(sawForgotten, false, 'the old port was kept while the chooser was open');
  assert.equal(port.closed, true, 'but released');
  assert.equal(tnc.connecting, false);
  assert.equal(tnc.state, 'open');
});

await test('a failed close sets the busy flag, a new connection clears it (W4)', async () => {
  const { port, tnc } = setup();
  await tnc.connect();
  port.stuckClose = true;
  await tnc.disconnect();
  assert.equal(tnc.busy, true);
  port.stuckClose = false;
  await tnc.connect();
  assert.equal(tnc.busy, false);
});

await test('the dropped count is the sum since the gap began and ends with it (W5)', async () => {
  const { port, tnc, dropped } = setup();
  await tnc.connect();
  port.hold = new Promise(() => {});
  tnc.enqueue(new TextEncoder().encode('A'));
  await settle();
  tnc.enqueue(new Uint8Array(CAPACITY + 10).fill(66));
  tnc.enqueue(new Uint8Array(CAPACITY + 20).fill(67));
  assert.deepEqual(dropped.slice(0, 2), [10, 10 + 20 + CAPACITY]);
  await tnc.disconnect();
  assert.equal(dropped.at(-1), 0, 'releasing the port ends the gap');
});

console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
