// The serial port for N1MM's CW Reader (TNC engine): Web Serial, write only.
//
// Nothing is ever read from the port (SPEC section 14). Bytes come from the decoder
// (`Session.take_tnc_bytes`) and are written in order; the queue holds at most `CAPACITY` bytes
// and drops the oldest when it is full (the count is reported). A failed write pauses writing and is
// reported, the decoding goes on. A write that stays pending (the other side of a virtual pair, N1MM,
// is not open: the driver buffer is full) is reported as "not answering" after `STALL_MS` and as
// resumed when it returns (T12.6, as in the program). Open parameters: 9600 8N1, no flow control.
//
// Permissions (T12.7): Chrome and Edge keep the permission to a serial port per site, and a site that
// was granted BOTH ends of a virtual pair (com0com) makes the browser hold both, so N1MM sees them busy.
// So the page forgets every earlier grant except the port chosen now (`forgetPorts`), forgets the port
// after Disconnect, and has a button for it. `SerialPort.forget()` is missing in older browsers: then
// nothing is forgotten and the permissions are removed in the browser settings (docs/web.md).
export const CAPACITY = 4096;
export const STALL_MS = 2000;
/** How long `disconnect()` waits for `writer.abort()` to end a pending write (it may never return). */
export const ABORT_WAIT_MS = 500;
export const OPEN_OPTIONS = Object.freeze({ baudRate: 9600, dataBits: 8, stopBits: 1, parity: 'none', flowControl: 'none' });
export const TEST_TEXT = 'CQ TEST DE TEST K\r\n';

export class TncPort {
  /**
   * @param {{serial: object|undefined, onState: (s: {state: string, error?: string, kind?: string}) => void,
   *          onDropped?: (n: number) => void, onChange?: () => void, stallMs?: number, abortWaitMs?: number}} options  `serial` is `navigator.serial` (or a stand-in).
   */
  constructor({ serial, onState, onDropped, onChange, stallMs = STALL_MS, abortWaitMs = ABORT_WAIT_MS }) {
    this.serial = serial;
    this.onState = onState;
    this.onDropped = onDropped || (() => {});
    this.onChange = onChange || (() => {});
    this.state = 'closed'; // closed | open | error
    this.port = null;
    this.writer = null;
    this.buf = new Uint8Array(CAPACITY);
    this.len = 0;
    this.pumpWriter = null; // the writer the running pump belongs to (a pump of a released writer never blocks the next one)
    this.written = 0;
    this.dropped = 0; // bytes dropped (queue full) since the gap began; zero again at the next write that returns
    this.busy = false; // the last close failed: the browser still holds the port
    this.connecting = false; // connect() is under way (the chooser is open or the port is being opened)
    this.epoch = 0; // counts the user's disconnects: a late `lost()` of an earlier port reports nothing after one
    this.stallMs = stallMs;
    this.abortWaitMs = abortWaitMs;
    this.stalled = false; // a write has been pending for longer than `stallMs`
    this._onDisconnect = () => this.lost();
  }

  /** Whether the browser has Web Serial (feature detection, not a browser name). */
  get supported() {
    return !!this.serial && typeof this.serial.requestPort === 'function';
  }

  /** Whether this browser can forget a granted port (`SerialPort.prototype.forget`). */
  get canForget() {
    const P = globalThis.SerialPort;
    return !!(P && P.prototype && typeof P.prototype.forget === 'function');
  }

  /**
   * Forgets the permission to every port the site was granted earlier, except `keep` and the port in
   * use. Returns how many were forgotten; without `getPorts()` or `forget()` it does nothing.
   */
  async forgetPorts(keep = null) {
    if (!this.serial || typeof this.serial.getPorts !== 'function') return 0;
    let ports;
    try {
      ports = await this.serial.getPorts();
    } catch {
      return 0;
    }
    let n = 0;
    for (const p of ports || []) {
      if (p === keep || p === this.port || typeof p.forget !== 'function') continue;
      try {
        await p.forget();
        n++;
      } catch {
        /* it is gone already */
      }
    }
    return n;
  }

  /** Tells the page that something other than the state changed (`connecting`): it draws again, nothing is reported. */
  _refresh() {
    this.onChange();
  }

  _set(state, extra = {}) {
    this.state = state;
    this.onState({ state, ...extra });
  }

  /**
   * Asks the user for a port and opens it. Call it directly from a click handler: the browser
   * allows `requestPort()` only during a user gesture, so nothing may be awaited before it.
   */
  async connect() {
    if (!this.supported || this.state === 'open' || this.connecting) return;
    this.connecting = true;
    this._refresh();
    try {
      await this._connect();
    } finally {
      this.connecting = false;
      this._refresh();
    }
  }

  async _connect() {
    let port;
    const ask = this.serial.requestPort();
    // an old port left in the error state is released while the chooser is open; it is not forgotten
    // here (the chooser may be cancelled): `forgetPorts` below forgets it once a port is chosen
    if (this.state === 'error') await this.disconnect({ forget: false });
    try {
      port = await ask;
    } catch (e) {
      // the user closed the chooser: not an error
      if (e && e.name === 'NotFoundError') return;
      this._set('closed', { error: String((e && e.message) || e), kind: 'open' });
      return;
    }
    // only the port chosen now stays granted: an earlier grant to the other end of the pair would
    // make the browser hold it too (T12.7)
    await this.forgetPorts(port);
    try {
      await port.open({ ...OPEN_OPTIONS });
      this.writer = port.writable.getWriter();
    } catch (e) {
      try {
        await port.close();
      } catch {
        /* it was not open */
      }
      this._set('closed', { error: String((e && e.message) || e), kind: 'open' });
      return;
    }
    this.port = port;
    this.busy = false;
    this.len = 0;
    this.written = 0;
    this.dropped = 0;
    port.addEventListener('disconnect', this._onDisconnect);
    this._set('open');
    this._pump();
  }

  /**
   * Releases the port: a pending write is aborted (it would keep the port busy and make `close()` fail),
   * the port is closed and its permission forgotten. Returns whether the close succeeded.
   */
  async _release({ forget = true } = {}) {
    const port = this.port;
    const writer = this.writer;
    this.port = null;
    this.writer = null; // from here the pump of this writer reports nothing (its write is aborted below)
    this.len = 0;
    this.stalled = false;
    this._gapOver();
    if (port) port.removeEventListener('disconnect', this._onDisconnect);
    if (writer) {
      try {
        // a write that never returns (the other side of the pair is not open) is ended here; the
        // abort itself may wait for it, so it gets a limited time
        const aborted = Promise.resolve(writer.abort()).catch(() => {});
        await Promise.race([aborted, new Promise((r) => setTimeout(r, this.abortWaitMs))]);
      } catch {
        /* nothing to abort */
      }
      try {
        writer.releaseLock();
      } catch {
        /* the lock is released with the stream */
      }
    }
    if (!port) return true;
    try {
      await port.close();
    } catch {
      return false;
    }
    if (forget && typeof port.forget === 'function') {
      try {
        await port.forget();
      } catch {
        /* not forgotten: the permission stays */
      }
    }
    return true;
  }

  /**
   * Releases the port. Pending bytes are discarded; a close that fails is reported as `kind: 'busy'`.
   * `forget: false` keeps the permission (the Connect button of an error state: the chooser is open).
   */
  async disconnect({ forget = true } = {}) {
    const had = !!this.port;
    this.epoch++; // a `lost()` still releasing an earlier port is overtaken: the user did it
    const ok = await this._release({ forget });
    this.busy = had && !ok;
    if (had && !ok) this._set('closed', { kind: 'busy', error: '' });
    else if (this.state !== 'closed') this._set('closed');
  }

  /** The device went away (cable pulled, virtual port removed). */
  lost() {
    if (!this.port) return;
    const epoch = this.epoch;
    this._release().then(() => {
      // the user pressed Disconnect meanwhile: he closed it himself, there is nothing to report
      if (epoch === this.epoch) this._set('closed', { kind: 'lost', error: '' });
    });
  }

  /** Queues bytes for the port; the oldest are dropped when more than CAPACITY wait. */
  enqueue(bytes) {
    if (this.state !== 'open' || !bytes || bytes.length === 0) return;
    let data = bytes;
    let drop = 0;
    if (data.length > CAPACITY) {
      drop += data.length - CAPACITY;
      data = data.subarray(data.length - CAPACITY);
    }
    const over = this.len + data.length - CAPACITY;
    if (over > 0) {
      this.buf.copyWithin(0, over, this.len);
      this.len -= over;
      drop += over;
    }
    this.buf.set(data, this.len);
    this.len += data.length;
    if (drop > 0) {
      this.dropped += drop;
      this.onDropped(this.dropped); // the sum since the gap began, not the last overflow
    }
    this._pump();
  }

  /** Queues the test line. */
  test() {
    this.enqueue(new TextEncoder().encode(TEST_TEXT));
  }

  /** Bytes waiting in the queue. */
  get queued() {
    return this.len;
  }

  /** The gap in the output is over (the queue is empty and nothing is stalled, or the port was released): the count starts again. */
  _gapOver() {
    if (this.dropped > 0 && this.len === 0 && !this.stalled) {
      this.dropped = 0;
      this.onDropped(0);
    }
  }

  async _pump() {
    const writer = this.writer;
    // one pump per writer: a write of a released writer that never returns must not block the next connection
    if (!writer || this.pumpWriter === writer) return;
    this.pumpWriter = writer;
    try {
      while (this.state === 'open' && this.writer === writer && this.len > 0) {
        const chunk = this.buf.slice(0, this.len);
        this.len = 0;
        // a write that does not return is reported once; the queue goes on dropping the oldest bytes
        const timer = setTimeout(() => {
          if (this.state !== 'open' || this.writer !== writer) return; // released meanwhile
          this.stalled = true;
          this.onState({ state: 'open', kind: 'stalled' });
        }, this.stallMs);
        try {
          await writer.write(chunk);
          if (this.writer !== writer) return; // released while the write was pending: nothing to report
          this.written += chunk.length;
        } catch (e) {
          // released on purpose (Disconnect aborts the pending write): not an error
          if (this.writer !== writer) return;
          // writing is paused until the port is connected again; decoding is not affected
          this.len = 0;
          this.stalled = false;
          this._set('error', { error: String((e && e.message) || e), kind: 'write' });
          return;
        } finally {
          clearTimeout(timer);
        }
        if (this.stalled) {
          this.stalled = false;
          this.onState({ state: 'open', kind: 'resumed' });
        }
      }
      this._gapOver();
    } finally {
      if (this.pumpWriter === writer) this.pumpWriter = null;
    }
  }
}
