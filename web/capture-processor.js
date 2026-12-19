// AudioWorklet: collects the audio of the first input into blocks and hands them over a MessagePort.
//
// Pool of buffers instead of SharedArrayBuffer (no COOP/COEP needed): the worklet fills a buffer,
// transfers it to the decoder worker, and the worker transfers it back when it is done. A block
// that finds no free buffer is dropped and counted. Nothing is allocated in process().
//
// A buffer is a Float32Array of HEADER + blockSize values:
//   [0] dropped blocks so far, [1] sequence number of the block, [2 ...] the samples.
// The message is the ArrayBuffer itself; the list that transfers it is made when the buffer
// is made when the buffer enters the pool, so that process() never builds an array.
const HEADER = 2;

class CaptureProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super();
    const o = options.processorOptions || {};
    this.size = o.blockSize || 2048;
    this.pick = o.channel === 'right' ? 1 : 0; // the channel of a stereo input ('left' is the first)
    this.mix = o.channel === 'mix'; // or the mean of all channels
    this.out = null;
    this.stopped = false; // set by {stop:true}: process() then returns false and the browser frees the node
    this.free = [];
    this.cur = null;
    this.pos = 0;
    this.dropped = 0;
    this.seq = 0;
    const n = o.pool || 16;
    for (let i = 0; i < n; i++) this.give(new ArrayBuffer((HEADER + this.size) * 4));
    this.port.onmessage = (e) => {
      if (e.data && e.data.stop) {
        this.stopped = true;
        this.out = null;
      } else if (e.data && e.data.port) {
        this.out = e.data.port;
        this.out.onmessage = (m) => {
          if (m.data instanceof ArrayBuffer) this.give(m.data);
        };
      }
    };
  }

  // Puts a buffer into the pool (outside process()).
  // The list that transfers the buffer is kept on the view, so that process() builds no array.
  give(arrayBuffer) {
    const view = new Float32Array(arrayBuffer);
    view.transferList = [arrayBuffer];
    this.free.push(view);
  }

  process(inputs) {
    const input = inputs[0];
    const nch = input ? input.length : 0;
    const ch = nch > 0 ? input[this.pick < nch ? this.pick : 0] : null;
    if (this.stopped) return false;
    if (!ch || !this.out) return true;
    for (let i = 0; i < ch.length; i++) {
      if (this.cur === null) {
        if (this.free.length === 0) {
          this.dropped += ch.length - i;
          break;
        }
        this.cur = this.free.pop();
        this.pos = HEADER;
      }
      let s = ch[i];
      if (this.mix && nch > 1) {
        s = 0;
        for (let k = 0; k < nch; k++) s += input[k][i];
        s /= nch;
      }
      this.cur[this.pos++] = s;
      if (this.pos === HEADER + this.size) {
        this.cur[0] = this.dropped;
        this.cur[1] = this.seq++;
        const full = this.cur;
        this.cur = null;
        this.out.postMessage(full.buffer, full.transferList);
      }
    }
    return true;
  }
}

registerProcessor('capture-processor', CaptureProcessor);
