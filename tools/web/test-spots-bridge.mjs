// T41.7a: the contract of the spots part of the bridge (`/api/spots/*` and the telnet server of `--spots-port`) against `cw-cli bridge` (the Rust bridge):
// a logger that logs in over TCP gets the lines the page posts; every refusal and every limit. Needs SPOTS_BRIDGE_BIN=<path of cw-cli>
// (`cargo test -p cw-cli --test bridge` sets it); without it the script says so and passes (the Node bridge has no spots, decision D2 of M41 is open).
import net from 'node:net';
import http from 'node:http';
import { spawn } from 'node:child_process';

const BIN = process.env.SPOTS_BRIDGE_BIN;
if (!BIN) {
  console.log('SKIP spots bridge: SPOTS_BRIDGE_BIN is not set (the Node bridge has no spots)');
  process.exit(0);
}
let total = 0;
let failed = 0;
const check = (name, ok, detail = '') => {
  total++;
  if (!ok) failed++;
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok || !detail ? '' : ' | ' + detail}`);
};

/** Starts `cw-cli bridge`; {http port, telnet port (or null), call(...), close}. */
async function bridge(extra = [], rate = 1000) {
  const child = spawn(BIN, ['bridge', '--port', '0', '--rate-per-s', String(rate), ...extra], { stdio: ['ignore', 'pipe', 'inherit'] });
  let out = '';
  const ports = await new Promise((resolve, reject) => {
    child.stdout.on('data', (d) => {
      out += d;
      const h = /127\.0\.0\.1:(\d+)\/api\/rig/.exec(out);
      const wantsSpots = extra.includes('--spots-port');
      const t = /listening on 127\.0\.0\.1:(\d+) \(telnet/.exec(out);
      if (h && (!wantsSpots || t)) resolve({ http: Number(h[1]), telnet: t ? Number(t[1]) : null });
    });
    child.on('exit', () => reject(new Error('the bridge did not start')));
  });
  const call = (method, path, headers = {}, body = undefined, host = `localhost:${ports.http}`) =>
    new Promise((resolve) => {
      const h = { Host: host, ...headers };
      if (body !== undefined) h['Content-Length'] = Buffer.byteLength(body);
      const r = http.request({ host: '127.0.0.1', port: ports.http, path, method, headers: h, setHost: false }, (res) => {
        let t = '';
        res.on('data', (d) => (t += d));
        res.on('end', () => {
          let json = null;
          try {
            json = JSON.parse(t);
          } catch {}
          resolve({ status: res.statusCode, json, headers: res.headers });
        });
      });
      r.on('error', (e) => resolve({ status: 0, json: { error: String(e) }, headers: {} }));
      r.end(body);
    });
  const key = async () => (await call('GET', '/api/spots/key')).json?.key;
  const post = async (body, k) => call('POST', '/api/spots', { ...(k === null ? {} : { 'X-CW-Spots': k ?? (await key()) }), 'Content-Type': 'application/json' }, typeof body === 'string' ? body : JSON.stringify(body));
  const close = () => new Promise((r) => (child.once('exit', r), child.kill()));
  return { ports, call, key, post, close };
}

/** A logger: connects, logs in with any callsign, collects what it receives. */
async function logger(port) {
  const sock = net.connect(port, '127.0.0.1');
  let got = '';
  sock.on('data', (d) => (got += d));
  sock.on('error', () => {});
  const until = async (pred, ms = 5000) => {
    const t0 = Date.now();
    while (!pred(got) && Date.now() - t0 < ms) await new Promise((r) => setTimeout(r, 20));
    return pred(got);
  };
  await until((g) => g.includes('Login:'));
  sock.write('n1mm\r\n');
  await until((g) => /elcome/i.test(g));
  return { sock, text: () => got, until, close: () => sock.destroy() };
}

const spot = (over = {}) => ({ call: 'SP9ABC', freq_hz: 7010100, snr_db: 14.4, wpm: 25.2, cq: true, ...over });

// ---- a bridge with spots ----
{
  const b = await bridge(['--spots-port', '0', '--spots-node', 'sp0xxx']);
  let r = await b.call('GET', '/api/spots/state');
  check('state: enabled with the telnet port', r.status === 200 && r.json.enabled === true && r.json.port === b.ports.telnet, JSON.stringify(r.json));
  const lg = await logger(b.ports.telnet);
  r = await b.post({ spots: [spot()] });
  check('a post is accepted', r.status === 200 && r.json.accepted === 1 && r.json.dropped === 0, JSON.stringify(r));
  const got = await lg.until((g) => g.includes('DX de'));
  const line = lg.text().split('\r\n').find((l) => l.startsWith('DX de')) ?? '';
  check('the logger gets a cluster line made by the bridge', got && line.startsWith('DX de SP0XXX-#:') && line.includes('7010.1') && line.includes(' SP9ABC ') && line.includes('14 dB') && line.includes('25 WPM') && line.includes(' CQ ') && /\d{4}Z$/.test(line), JSON.stringify(line));
  const k = await b.key();
  check('a session key serves many posts', (await b.post({ spots: [spot()] }, k)).status === 200 && (await b.post({ spots: [spot()] }, k)).status === 200);
  // the server thread writes the lines on its next step: wait for the count
  for (let i = 0; i < 100; i++) {
    r = await b.call('GET', '/api/spots/state');
    if (r.json.sent >= 3) break;
    await new Promise((t) => setTimeout(t, 30));
  }
  check('state counts the clients and the lines sent', r.json.clients === 1 && r.json.sent >= 3, JSON.stringify(r.json));
  check('no key, wrong key, the key of a tune', (await b.post({ spots: [spot()] }, null)).status === 403 && (await b.post({ spots: [spot()] }, 'nope')).status === 403 && (await b.post({ spots: [spot()] }, (await b.call('GET', '/api/rig/key')).json.key)).status === 403);
  await new Promise((t) => setTimeout(t, 200));
  const sent = (await b.call('GET', '/api/spots/state')).json.sent;
  const bad = [
    ['a call with a space', { spots: [spot({ call: 'SP9 ABC' })] }, 'call'],
    ['a call with a line break', { spots: [spot({ call: 'SP9ABC\r\nDX de X' })] }, 'call'],
    ['a call that is too short', { spots: [spot({ call: 'AB' })] }, 'call'],
    ['a frequency below 0.1 MHz', { spots: [spot({ freq_hz: 10 })] }, 'range'],
    ['a frequency above 60 MHz', { spots: [spot({ freq_hz: 99e6 })] }, 'range'],
    ['a frequency that is a string', { spots: [spot({ freq_hz: '7010100' })] }, 'range'],
    ['a speed that is a string', { spots: [spot({ wpm: 'fast' })] }, 'number'],
    ['cq that is not a boolean', { spots: [spot({ cq: 'yes' })] }, 'cq'],
    ['no spots', { spots: [] }, 'count'],
    ['nine spots', { spots: Array.from({ length: 9 }, () => spot()) }, 'count'],
    ['one wrong spot among good ones', { spots: [spot(), spot({ call: '??' })] }, 'call'],
  ];
  for (const [name, body, why] of bad) {
    const x = await b.post(body);
    check(`refused: ${name}`, x.status === 400 && x.json?.error === why, JSON.stringify(x));
  }
  check('a body that is not JSON is a 400', (await b.post('nope')).status === 400);
  const big = await b.call('POST', '/api/spots', { 'X-CW-Spots': await b.key() }, ' '.repeat(2049));
  check('a body over 2 KiB is a 413', big.status === 413, JSON.stringify(big));
  check('chunked bodies are refused', (await b.call('POST', '/api/spots', { 'X-CW-Spots': await b.key(), 'Transfer-Encoding': 'chunked' }, '0\r\n\r\n')).status === 400);
  await new Promise((t) => setTimeout(t, 200));
  check('nothing of the refused posts was sent', (await b.call('GET', '/api/spots/state')).json.sent === sent);
  check('a foreign origin is refused', (await b.call('POST', '/api/spots', { 'X-CW-Spots': await b.key(), Origin: 'http://evil.example' }, JSON.stringify({ spots: [spot()] }))).status === 403);
  check('a foreign Host is refused (DNS rebinding)', (await b.call('GET', '/api/spots/state', {}, undefined, 'evil.example:80')).status === 403);
  check('a cross-site request is refused', (await b.call('GET', '/api/spots/state', { 'Sec-Fetch-Site': 'cross-site' })).status === 403);
  check('what the logger typed never comes back', !/n1mm/i.test(lg.text()));
  // spots work without a radio: the default rigctld address has nothing behind it
  check('the radio part answers an error while the spots work', (await b.call('GET', '/api/rig/state')).status === 502);
  lg.close();
  await b.close();
}

// ---- the rate limit is shared ----
{
  const b = await bridge(['--spots-port', '0', '--spots-node', 'SP0XXX'], 5);
  const k = await b.key();
  const statuses = [];
  for (let i = 0; i < 9; i++) statuses.push((await b.post({ spots: [spot()] }, k)).status);
  check('posts over the request rate get a 429', statuses.includes(429), statuses.join(','));
  await b.close();
}

// ---- a bridge without --spots-port ----
{
  const b = await bridge();
  const s = await b.call('GET', '/api/spots/state');
  check('without --spots-port: state says off, no telnet port', s.status === 200 && s.json.enabled === false && b.ports.telnet === null, JSON.stringify(s.json));
  check('without --spots-port: no key, no post', (await b.call('GET', '/api/spots/key')).status === 404 && (await b.post({ spots: [spot()] }, 'x')).status === 403);
  await b.close();
}

// ---- command line ----
{
  const bad = await new Promise((resolve) => {
    const c = spawn(BIN, ['bridge', '--port', '0', '--spots-port', '0'], { stdio: ['ignore', 'ignore', 'pipe'] });
    let err = '';
    c.stderr.on('data', (d) => (err += d));
    c.on('exit', (code) => resolve({ code, err }));
  });
  check('--spots-port without --spots-node is refused', bad.code !== 0 && /spots-node/.test(bad.err), JSON.stringify(bad));
  const bad2 = await new Promise((resolve) => {
    const c = spawn(BIN, ['bridge', '--port', '0', '--spots-port', '0', '--spots-node', 'BAD NODE'], { stdio: ['ignore', 'ignore', 'pipe'] });
    let err = '';
    c.stderr.on('data', (d) => (err += d));
    c.on('exit', (code) => resolve({ code, err }));
  });
  check('a node that is not a callsign is refused', bad2.code !== 0 && /spots-node/.test(bad2.err), JSON.stringify(bad2));
}

console.log(failed === 0 ? `ALL PASS (${total})` : `${failed} FAILED of ${total}`);
process.exit(failed === 0 ? 0 : 1);
