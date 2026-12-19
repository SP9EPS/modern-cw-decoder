// The bridge between the page and the radio (M40, T40.11a). The page cannot open a socket, so a small HTTP API in front of the radio's
// own server does it: `rigctld` (Hamlib) or `flrig` (XML-RPC), the same two the program talks to. The rules are the program's (SPEC
// "Synchronizacja z radiem"): only the operator's tune request sets the frequency, never while the radio transmits or does not say,
// within 0.1-60 MHz, read back after. The API (the Rust `cw-cli bridge` of T40.11c has the same one):
//   GET  /api/rig/state  -> {freq_hz, mode, ptt}   (ptt: true | false | null when the radio does not say)
//   GET  /api/rig/key    -> {key}                  (a key for ONE tune, valid KEY_TTL_MS)
//   POST /api/rig/tune   header X-CW-Rig: <key>, body {"freq_hz": N} -> {freq_hz} read back, or an error
// Every error is {error: "<short reason>"} with the status: 403 (host, origin, site, key, transmitting), 405, 429, 400, 502 (radio).
import net from 'node:net';
import http from 'node:http';
import crypto from 'node:crypto';

export const MAX_LINE = 4096;
export const CONNECT_MS = 2000;
export const IO_MS = 1000;
export const RATE_PER_S = 20;
export const KEY_TTL_MS = 30000;
export const FREQ_MIN_HZ = 100000;
export const FREQ_MAX_HZ = 60000000;
export const TOLERANCE_HZ = 1;
const READ_BACK_MS = 1000;
const MAX_BODY = 256;

/** Parses "host:port", "rigctld://host:port" or "flrig://host:port" into {kind, host, port}. */
export function parseRig(spec) {
  const m = /^(?:(rigctld|flrig):\/\/)?([^:/]+):(\d{1,5})$/.exec(spec ?? '');
  if (!m) throw new Error(`bad radio address: ${spec}`);
  return { kind: m[1] ?? 'rigctld', host: m[2], port: Number(m[3]) };
}

const inRange = (f) => Number.isFinite(f) && f >= FREQ_MIN_HZ && f <= FREQ_MAX_HZ;
const modeOf = (t) => (/^[A-Za-z0-9-]{1,16}$/.test(t) ? t : null);

/** One exchange with a rigctld: sends `commands` and resolves the lines of the answer when `lines` of them are in (or the first RPRT). */
function rigctld(rig, commands, lines) {
  return new Promise((resolve, reject) => {
    const s = net.connect({ host: rig.host, port: rig.port });
    let buf = '';
    let done = false;
    const end = (err, v) => {
      if (done) return;
      done = true;
      clearTimeout(t1);
      s.destroy();
      err ? reject(new Error(err)) : resolve(v);
    };
    const t1 = setTimeout(() => end('timeout'), CONNECT_MS + IO_MS);
    s.setTimeout(IO_MS, () => end('io timeout'));
    s.once('connect', () => s.write(commands));
    s.on('error', (e) => end(e.code ?? 'error'));
    s.on('data', (d) => {
      buf += d.toString('latin1');
      if (buf.length > MAX_LINE) return end('too long');
      const got = buf.split('\n');
      got.pop(); // the unfinished rest
      if (got.length >= lines) end(null, got.map((l) => l.replace(/\r$/, '')));
    });
  });
}

async function rigctldState(rig) {
  // f (1 line), m (2 lines), t (1 line); a radio that does not know `t` answers `RPRT`, which is "ptt unknown", not an error
  const l = await rigctld(rig, 'f\nm\nt\n', 4);
  if (!/^\d{4,12}(\.\d+)?$/.test(l[0].trim())) throw new Error('bad answer');
  const freq_hz = Number(l[0]);
  const mode = modeOf(l[1].trim());
  if (!inRange(freq_hz) || mode === null) throw new Error('bad answer');
  const t = l[3].trim();
  const ptt = t === '0' ? false : ['1', '2', '3'].includes(t) ? true : null;
  return { freq_hz, mode: mode === 'CWR' ? 'CW-R' : mode, ptt };
}

async function rigctldSet(rig, hz) {
  const l = await rigctld(rig, `F ${Math.round(hz)}\n`, 1);
  if (l[0].trim() !== 'RPRT 0') throw new Error('radio refused');
}

/** An XML-RPC call to flrig: resolves the one value of the answer (string | number). */
function flrigCall(rig, method, param) {
  return new Promise((resolve, reject) => {
    const body = `<?xml version="1.0"?><methodCall><methodName>${method}</methodName><params>${param === undefined ? '' : `<param><value><double>${param.toFixed(6)}</double></value></param>`}</params></methodCall>`;
    const req = http.request(
      { host: rig.host, port: rig.port, path: '/RPC2', method: 'POST', timeout: IO_MS, headers: { 'Content-Type': 'text/xml', 'Content-Length': Buffer.byteLength(body), Connection: 'close' } },
      (res) => {
        let b = '';
        res.setEncoding('latin1');
        res.on('data', (d) => {
          b += d;
          if (b.length > 3 * MAX_LINE) req.destroy(new Error('too long'));
        });
        res.on('end', () => {
          if (res.statusCode !== 200) return reject(new Error('http status'));
          if (b.includes('<fault>')) return reject(new Error('fault'));
          const m = /<methodResponse>\s*<params>\s*<param>\s*<value>\s*(?:<(string|int|i4|i8|double)>([^<&]*)<\/\1>|([^<&]*))\s*<\/value>/.exec(b);
          if (!m) return reject(new Error('bad answer'));
          resolve(m[1] === undefined ? m[3] : m[1] === 'string' ? m[2] : Number(m[2]));
        });
      },
    );
    req.on('timeout', () => req.destroy(new Error('io timeout')));
    req.on('error', (e) => reject(new Error(e.code ?? e.message)));
    req.end(body);
  });
}

async function flrigState(rig) {
  const f = Number(await flrigCall(rig, 'rig.get_vfo'));
  const mode = modeOf(String(await flrigCall(rig, 'rig.get_mode')).trim());
  const p = Number(await flrigCall(rig, 'rig.get_ptt'));
  if (!inRange(f) || mode === null || ![0, 1].includes(p)) throw new Error('bad answer');
  return { freq_hz: f, mode: mode === 'CWR' ? 'CW-R' : mode, ptt: p === 1 };
}

/** Reads the state of the radio: {freq_hz, mode, ptt}. */
export const readState = (rig) => (rig.kind === 'flrig' ? flrigState(rig) : rigctldState(rig));

/** Tunes the radio to `hz` after the checks of the program (not transmitting, known PTT, in range) and reads it back: resolves the frequency read. */
export async function tune(rig, hz) {
  if (!inRange(hz)) throw Object.assign(new Error('range'), { status: 400 });
  const before = await readState(rig);
  if (before.ptt !== false) throw Object.assign(new Error(before.ptt === true ? 'transmitting' : 'ptt unknown'), { status: 403 });
  if (rig.kind === 'flrig') await flrigCall(rig, 'rig.set_frequency', Math.round(hz));
  else await rigctldSet(rig, hz);
  const end = Date.now() + READ_BACK_MS;
  for (;;) {
    await new Promise((r) => setTimeout(r, 100));
    const st = await readState(rig);
    if (Math.abs(st.freq_hz - hz) <= TOLERANCE_HZ) return st.freq_hz;
    if (Date.now() >= end) throw Object.assign(new Error(`read back ${Math.round(st.freq_hz)} Hz`), { status: 502 });
  }
}

/**
 * The handler of `/api/rig/*` for the server on `port`; `rig` is {kind, host, port} (see [parseRig]); `allowedOrigins` are the pages
 * of other origins that may call it (the CORS list of a bridge on its own port; empty for the page's own server). Returns `true` when
 * it answered the request. `ratePerS` is the limit of requests in a second (the tests of the other checks raise it).
 */
export function makeRigHandler({ rig, port, allowedOrigins = [], ratePerS = RATE_PER_S }) {
  const hosts = new Set([`localhost:${port}`, `127.0.0.1:${port}`]);
  const own = new Set([...hosts].map((h) => `http://${h}`));
  const allowed = new Set(allowedOrigins);
  const keys = new Map(); // key -> expiry; one tune each
  let window_ = { at: 0, n: 0 };
  return (req, res) => {
    const url = new URL(req.url, 'http://localhost');
    if (!url.pathname.startsWith('/api/rig/')) return false;
    const origin = req.headers.origin;
    const cors = origin !== undefined && allowed.has(origin);
    const head = (code, extra = {}) => {
      const h = { 'Content-Type': 'application/json', 'Cache-Control': 'no-store', ...extra };
      if (cors) Object.assign(h, { 'Access-Control-Allow-Origin': origin, Vary: 'Origin' });
      res.writeHead(code, h);
    };
    const send = (code, obj) => {
      head(code);
      res.end(JSON.stringify(obj));
      return true;
    };
    // DNS rebinding: the Host of a request to this server is its own address, nothing else
    if (!hosts.has(req.headers.host ?? '')) return send(403, { error: 'host' });
    // a page of another origin: only the listed ones; a request that carries no Origin must not be a cross-site one
    if (origin !== undefined && !own.has(origin) && !cors) return send(403, { error: 'origin' });
    const site = req.headers['sec-fetch-site'];
    if (site !== undefined && site !== 'same-origin' && site !== 'none' && !cors) return send(403, { error: 'site' });
    if (req.method === 'OPTIONS') {
      // the preflight of a listed origin (the custom header, the private network); everybody else got a 403 above
      if (!cors) return send(403, { error: 'origin' });
      const h = {
        'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
        'Access-Control-Allow-Headers': 'X-CW-Rig, Content-Type',
        'Access-Control-Max-Age': '60',
      };
      if (req.headers['access-control-request-private-network'] === 'true') h['Access-Control-Allow-Private-Network'] = 'true';
      head(204, h);
      res.end();
      return true;
    }
    const now = Date.now();
    if (now - window_.at >= 1000) window_ = { at: now, n: 0 };
    if (++window_.n > ratePerS) return send(429, { error: 'rate' });
    for (const [k, exp] of keys) if (exp < now) keys.delete(k);
    if (req.method === 'GET' && url.pathname === '/api/rig/key') {
      const key = crypto.randomBytes(16).toString('hex');
      keys.set(key, now + KEY_TTL_MS);
      if (keys.size > 8) keys.delete(keys.keys().next().value);
      return send(200, { key });
    }
    if (req.method === 'GET' && url.pathname === '/api/rig/state') {
      readState(rig).then(
        (st) => send(200, st),
        (e) => send(502, { error: e.message }),
      );
      return true;
    }
    if (req.method === 'POST' && url.pathname === '/api/rig/tune') {
      const key = req.headers['x-cw-rig'];
      if (typeof key !== 'string' || !keys.delete(key)) return send(403, { error: 'key' });
      let body = '';
      req.on('data', (d) => {
        body += d;
        if (body.length > MAX_BODY) req.destroy();
      });
      req.on('end', () => {
        let hz;
        try {
          hz = Number(JSON.parse(body).freq_hz);
        } catch {
          return send(400, { error: 'body' });
        }
        tune(rig, hz).then(
          (f) => send(200, { freq_hz: f }),
          (e) => send(e.status ?? 502, { error: e.message }),
        );
      });
      return true;
    }
    return send(405, { error: 'method' });
  };
}

// A bridge on its own port, for a page of another origin (a hosted page): `node tools/web/rig-bridge.mjs --rig HOST:PORT --port 8765
// --allow-origin https://page.example` (off unless started; 127.0.0.1 only; no page is served).
import { fileURLToPath } from 'node:url';
import path from 'node:path';
if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const opts = (name) => args.flatMap((a, i) => (a === name ? [args[i + 1]] : []));
  const rig = opts('--rig')[0];
  if (!rig) {
    console.error('usage: node tools/web/rig-bridge.mjs --rig [rigctld://|flrig://]HOST:PORT [--port 8765] [--allow-origin ORIGIN]...');
    process.exit(2);
  }
  const port = Number(opts('--port')[0] ?? 8765);
  const handler = makeRigHandler({ rig: parseRig(rig), port, allowedOrigins: opts('--allow-origin') });
  http
    .createServer((req, res) => {
      if (!handler(req, res)) res.writeHead(404).end();
    })
    .listen(port, '127.0.0.1', () => console.log(`rig bridge on http://127.0.0.1:${port}/api/rig/ (radio ${rig}; Ctrl+C to stop)`));
}
