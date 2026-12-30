// The way of the sound from the SDR of the bridge to the decoder (FUNC7.11). It runs in a worker of its own (sdr-worker.js): a browser slows the
// timers of a page that is not seen (another tab, a minimized window, a logger in front of it) to one a second, and 74 % of the sound was lost then
// (docs/results/sdr-zaslonieta-karta-2026-12-25.md); the timers of a worker keep their pace. Not in the worker of the decoder, because that one
// stands still for seconds while the second opinion reads. The page keeps the settings, the dial and what is shown.
import { AUDIO_RATE, POLL_MS, SdrLink, SdrQueue } from './sdr.js';

const HEADER = 2; // see capture-processor.js
const BLOCK = 2048;
// 6 s, like the pool of the microphone (`POOL` in app.js): more means the decoder is behind and the oldest audio goes. The second opinion reads a
// transmission of 60 s in one go and stops the decoder for up to 2 s (longer on a slower computer); 3 s of queue lost audio then (T67.7).
// The bridge keeps 8 s, so what stays there is still there.
export const MAX_QUEUE = 6 * AUDIO_RATE;
/** The most one answer of the bridge brings (its `MAX_CHUNK`, 2 s). */
const FULL_CHUNK = 2 * AUDIO_RATE;

/**
 * Polls the bridge at `base` from sample `since` on and hands blocks to the port of the decoder, one at a time (the next goes when the buffer comes
 * back). `tell` gets `{type:'turn', failures, dial, samples, again}` after every request (`again`: the bridge was started again and counts from
 * zero) and `{type:'detached'}` after `setPort(null)`, once the decoder has given the last block back.
 */
export class SdrPump {
  constructor(base, since, tell, { fetchFn, sleep = (ms) => new Promise((r) => setTimeout(r, ms)) } = {}) {
    this.link = new SdrLink(base, fetchFn ? { fetchFn } : {});
    this.queue = new SdrQueue(since, MAX_QUEUE);
    this.tell = tell;
    this.sleep = sleep;
    this.port = null;
    this.inflight = false;
    this.leaving = false;
    this.replaced = false; // a session was replaced and what came meanwhile is not read yet
    this.counter = 0;
    this.stopped = false;
  }

  /** The port of the decoder's session; `null` before the session is replaced. The sound that comes meanwhile waits in the queue. */
  setPort(port) {
    if (port === null) {
      this.leaving = true;
      this.replaced = true;
      this.detach();
      return;
    }
    this.port = port;
    port.postMessage({ receiver: true }); // words go to the logger when they are over (T44.43); no answer comes to it
    this.leaving = false;
    port.onmessage = () => {
      this.inflight = false;
      if (this.leaving) this.detach();
      else this.feed();
    };
    this.feed();
  }

  detach() {
    if (this.inflight) return;
    this.port?.close();
    this.port = null;
    this.tell({ type: 'detached' });
  }

  feed() {
    if (!this.port || this.leaving || this.inflight || this.queue.waiting < BLOCK) return;
    const block = new Float32Array(HEADER + BLOCK);
    block[0] = this.queue.lost; // as the microphone's worklet: the decoder reports it as the lost sound of the status bar
    block[1] = this.counter;
    this.counter += 1;
    const clock = this.queue.takePoints(BLOCK);
    if (clock.length > 0) this.port.postMessage({ clock }); // the hours change in this block (an outage of the receiver); no answer comes to it
    const holes = this.queue.takeHoles(BLOCK);
    if (holes.length > 0) this.port.postMessage({ holes }); // sound is missing in this block (T44.43); no answer comes to it
    this.queue.fill(block.subarray(HEADER));
    this.inflight = true;
    this.port.postMessage(block.buffer, [block.buffer]);
  }

  async run() {
    let failures = 0;
    while (!this.stopped) {
      if (this.queue.waiting < BLOCK && this.port && !this.leaving) this.replaced = false;
      // while a session is replaced (a model may have to be loaded first) the ring of the bridge keeps what does not fit here
      if (this.replaced && this.queue.waiting + FULL_CHUNK > MAX_QUEUE) {
        this.tell({ type: 'turn', failures, dial: null, samples: 0, again: false });
        await this.sleep(POLL_MS);
        continue;
      }
      let got = null;
      try {
        got = await this.link.audio(this.queue.since);
        failures = 0;
      } catch {
        failures += 1;
      }
      if (this.stopped) return;
      const again = got !== null && got.start < this.queue.since;
      if (got) this.queue.take(got); // an answer without samples too: it tells that the bridge was started again
      this.feed();
      const samples = got ? got.samples.length : 0;
      this.tell({ type: 'turn', failures, dial: got ? got.dial : null, samples, again });
      // a full chunk means more is waiting; otherwise the pace of the poll (one request per 100 ms, the bridge allows 60 per second)
      await this.sleep(samples >= AUDIO_RATE ? 10 : failures ? 500 : POLL_MS);
    }
  }

  stop() {
    this.stopped = true;
  }
}
