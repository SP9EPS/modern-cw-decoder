// AudioWorklet of the monitor of the Learn area (M49, T49.4): takes the first input channel, keeps it for five minutes (`MonitorCore`) and
// plays it on its output: the live sound with a small delay, or a replay, or nothing during a pause. The page tells it what to do over
// the port (`{cmd: 'on' | 'volume' | 'replay' | 'replayfrom' | 'pause' | 'live' | 'speed', ...}`; `{cmd: 'clip', id, t0, t1, fLo, fHi}` is answered with `{clip: {id, samples, lead, len}}` or `{clip: {id, refusal}}`; `{stretchPort}` connects it to the worker that stretches
// the time of a slow replay, T49.5) and gets the state back ten times a second
// (`{view: {mode, lagS, heardS, headS}}`). Nothing is allocated in process() but the small message of the state, once in about 0.1 s,
// and, during a slow replay only, a request to the stretcher (at most 1600 samples, a few times a second: a message cannot be sent without it).
import { MonitorCore } from './monitor.js';

const REPORT_EVERY_S = 0.1;

class MonitorProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super();
    const o = options.processorOptions || {};
    this.core = new MonitorCore(sampleRate, { volume: o.volume ?? 0.5, on: !!o.on });
    this.every = Math.max(1, Math.round((REPORT_EVERY_S * sampleRate) / 128));
    this.count = 0;
    this.pick = o.channel === 'right' ? 1 : 0;
    this.stopped = false;
    this.port.onmessage = (e) => {
      if (e.data && e.data.stop) this.stopped = true;
      else if (e.data && e.data.cmd === 'clip') this.sendClip(e.data);
      else if (e.data && e.data.cmd) this.core.command(e.data);
      else if (e.data && e.data.stretchPort) this.connectStretch(e.data.stretchPort);
    };
  }

  /** The sound of a selection (T50.7): cut out of the buffer and sent back with the number of the request; the samples are handed over, not copied. */
  sendClip(m) {
    const c = this.core.clip({ t0: m.t0, t1: m.t1, fLo: m.fLo, fHi: m.fHi });
    this.port.postMessage({ clip: { id: m.id, ...c } }, c.samples ? [c.samples.buffer] : []);
  }

  /** The port to the decoder worker, which runs the time stretch (`cw_stretch`, the same code as the program): requests go out, the stretched sound comes back. */
  connectStretch(port) {
    port.onmessage = (e) => this.core.onStretched(e.data);
    this.core.stretch = { request: (m) => port.postMessage(m, [m.samples.buffer]) };
  }

  process(inputs, outputs) {
    if (this.stopped) return false;
    const input = inputs[0];
    const ch = input && input.length > 0 ? input[this.pick < input.length ? this.pick : 0] : null;
    const out = outputs[0];
    if (ch) this.core.write(ch, ch.length);
    if (out && out.length > 0) {
      this.core.render(out[0], out[0].length);
      for (let c = 1; c < out.length; c++) out[c].set(out[0]);
    }
    if (++this.count >= this.every) {
      this.count = 0;
      this.port.postMessage({ view: this.core.view() });
    }
    return true;
  }
}

registerProcessor('monitor-processor', MonitorProcessor);
