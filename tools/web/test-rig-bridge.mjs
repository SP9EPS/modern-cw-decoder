// T40.11a: the contract of the radio bridge (`/api/rig/*`) against stand-in radios (rigctld and flrig) on 127.0.0.1: reads, tunes, every
// refusal and every limit. `node tools/web/test-rig-bridge.mjs` (the Node bridge); with RIG_BRIDGE_BIN=<path of cw-cli> the same checks run against
// `cw-cli bridge` (the Rust bridge, T40.11c; `cargo test -p cw-cli --test bridge` does it).
import net from 'node:net';
import http from 'node:http';
import { spawn } from 'node:child_process';
import { makeRigHandler, parseRig } from './rig-bridge.mjs';

const results = [];
const check = (name, ok, detail = '') => {
  results.push(ok);
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok || !detail ? '' : ' | ' + detail}`);
};

// ---- stand-in radio: state shared by both kinds ----
const radio = { freq: 7030123, mode: 'CW', ptt: '0', sets: [], ignoreSet: false };
const rigctldServer = net.createServer((c) => {
  let buf = '';
  c.on('data', (d) => {
    buf += d;
    let i;
    while ((i = buf.indexOf('\n')) >= 0) {
      const cmd = buf.slice(0, i);
      buf = buf.slice(i + 1);
      if (cmd === 'f') c.write(`${radio.freq}\n`);
      else if (cmd === 'm') c.write(`${radio.mode}\n500\n`);
      else if (cmd === 't') c.write(radio.ptt === 'unknown' ? 'RPRT -11\n' : `${radio.ptt}\n`);
      else if (cmd.startsWith('F ')) {
        radio.sets.push(cmd);
        if (!radio.ignoreSet) radio.freq = Number(cmd.slice(2));
        c.write('RPRT 0\n');
      } else c.write('RPRT -1\n');
    }
  });
  c.on('error', () => {});
});
const flrigServer = http.createServer((req, res) => {
  let b = '';
  req.on('data', (d) => (b += d));
  req.on('end', () => {
    const m = /<methodName>([^<]+)</.exec(b)?.[1];
    const val = (v) => `<?xml version="1.0"?><methodResponse><params><param><value>${v}</value></param></params></methodResponse>`;
    let out;
    if (m === 'rig.get_vfo') out = val(`<string>${radio.freq}</string>`);
    else if (m === 'rig.get_mode') out = val(`<string>${radio.mode === 'CWR' ? 'CW-R' : radio.mode}</string>`);
    else if (m === 'rig.get_ptt') out = val(`<int>${radio.ptt === '1' ? 1 : 0}</int>`);
    else if (m === 'rig.set_frequency') {
      radio.sets.push(`flrig ${/<double>([^<]+)</.exec(b)?.[1]}`);
      if (!radio.ignoreSet) radio.freq = Math.round(Number(/<double>([^<]+)</.exec(b)?.[1]));
      out = val('<double>0</double>');
    } else out = '<?xml version="1.0"?><methodResponse><fault><value><struct></struct></value></fault></methodResponse>';
    // with a Content-Length, as flrig sends it (the Rust client does not read a chunked answer)
    res.writeHead(200, { 'Content-Type': 'text/xml', 'Content-Length': Buffer.byteLength(out) }).end(out);
  });
});
await new Promise((r) => rigctldServer.listen(0, '127.0.0.1', r));
await new Promise((r) => flrigServer.listen(0, '127.0.0.1', r));
const radios = {
  rigctld: `rigctld://127.0.0.1:${rigctldServer.address().port}`,
  flrig: `flrig://127.0.0.1:${flrigServer.address().port}`,
};

/** Starts the bridge on a free port: {port, call(method, path, headers, body), close}. */
async function bridge(spec, allowedOrigins = [], ratePerS = 1000) {
  let port;
  let close;
  if (process.env.RIG_BRIDGE_BIN) {
    // the Rust bridge: its own process on a free port, named by its first line
    const rig = parseRig(spec);
    const args = ['bridge', rig.kind === 'flrig' ? '--flrig' : '--rigctld', `${rig.host}:${rig.port}`, '--port', '0', '--rate-per-s', String(ratePerS)];
    for (const o of allowedOrigins) args.push('--allow-origin', o);
    const child = spawn(process.env.RIG_BRIDGE_BIN, args, { stdio: ['ignore', 'pipe', 'inherit'] });
    port = await new Promise((resolve, reject) => {
      let out = '';
      child.stdout.on('data', (d) => {
        out += d;
        const m = /127\.0\.0\.1:(\d+)\/api\/rig/.exec(out);
        if (m) resolve(Number(m[1]));
      });
      child.on('exit', () => reject(new Error('the bridge did not start')));
    });
    close = () => new Promise((r) => (child.once('exit', r), child.kill()));
  } else {
    const server = http.createServer();
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    port = server.address().port;
    const handler = makeRigHandler({ rig: parseRig(spec), port, allowedOrigins, ratePerS });
    server.on('request', (req, res) => {
      if (!handler(req, res)) res.writeHead(404).end();
    });
    close = () => new Promise((r) => server.close(r));
  }
  const call = (method, p, headers = {}, body = undefined) =>
    new Promise((resolve) => {
      const h = { Host: `localhost:${port}`, ...headers };
      if (body !== undefined) h['Content-Length'] = Buffer.byteLength(body);
      const r = http.request({ host: '127.0.0.1', port, path: p, method, headers: h, setHost: false }, (res) => {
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
  const key = async () => (await call('GET', '/api/rig/key')).json.key;
  const tuneTo = async (hz, k) => call('POST', '/api/rig/tune', { 'X-CW-Rig': k ?? (await key()), 'Content-Type': 'application/json' }, JSON.stringify({ freq_hz: hz }));
  return { port, call, key, tuneTo, close };
}
const reset = () => Object.assign(radio, { freq: 7030123, mode: 'CW', ptt: '0', sets: [], ignoreSet: false });

for (const kind of ['rigctld', 'flrig']) {
  const b = await bridge(radios[kind]);
  reset();
  let r = await b.call('GET', '/api/rig/state');
  check(`${kind}: state`, r.status === 200 && r.json.freq_hz === 7030123 && r.json.mode === 'CW' && r.json.ptt === false, JSON.stringify(r));
  radio.mode = 'CWR';
  r = await b.call('GET', '/api/rig/state');
  check(`${kind}: CW-R is named CW-R`, r.json?.mode === 'CW-R', JSON.stringify(r.json));
  reset();
  r = await b.tuneTo(7030200);
  check(`${kind}: tune sets the radio and reads it back`, r.status === 200 && r.json.freq_hz === 7030200 && radio.freq === 7030200, JSON.stringify(r.json));
  const k = await b.key();
  const first = await b.tuneTo(7030300, k);
  const again = await b.tuneTo(7030400, k);
  check(`${kind}: a key serves one tune`, first.status === 200 && again.status === 403 && again.json.error === 'key' && radio.freq === 7030300, `${first.status} ${again.status}`);
  check(`${kind}: no key, wrong key`, (await b.call('POST', '/api/rig/tune', {}, '{"freq_hz":7030500}')).status === 403 && (await b.tuneTo(7030500, 'nope')).status === 403 && radio.freq === 7030300);
  radio.ptt = '1';
  const before = radio.sets.length;
  r = await b.tuneTo(7031000);
  check(`${kind}: a transmitting radio is not set`, r.status === 403 && r.json.error === 'transmitting' && radio.sets.length === before, JSON.stringify(r.json));
  if (kind === 'rigctld') {
    radio.ptt = 'unknown';
    r = await b.tuneTo(7031000);
    check('rigctld: PTT unknown is not set either', r.status === 403 && r.json.error === 'ptt unknown' && radio.sets.length === before, JSON.stringify(r.json));
  }
  radio.ptt = '0';
  for (const bad of [10, 99e6, NaN, -5]) {
    const x = await b.tuneTo(bad);
    check(`${kind}: ${bad} Hz is refused as out of range or a bad body`, x.status === 400 && radio.sets.length === before, `${x.status}`);
  }
  check(`${kind}: a body that is not JSON is a 400`, (await b.call('POST', '/api/rig/tune', { 'X-CW-Rig': await b.key() }, 'nope')).status === 400);
  radio.ignoreSet = true;
  r = await b.tuneTo(7032000);
  check(`${kind}: a radio that does not follow is a 502 (no read-back)`, r.status === 502 && /read back/.test(r.json.error), JSON.stringify(r.json));
  radio.ignoreSet = false;
  check(`${kind}: methods other than GET/POST are refused`, (await b.call('DELETE', '/api/rig/state')).status === 405);
  await b.close();
}

// ---- headers and limits (rigctld) ----
{
  const b = await bridge(radios.rigctld, ['https://page.example']);
  const lim = await bridge(radios.rigctld, [], 20);
  reset();
  check('DNS rebinding: a foreign Host is refused', (await b.call('GET', '/api/rig/state', { Host: `evil.example:${b.port}` })).status === 403);
  check('a foreign Origin is refused', (await b.call('GET', '/api/rig/state', { Origin: 'http://evil.example' })).status === 403);
  check('a cross-site request without Origin is refused', (await b.call('GET', '/api/rig/state', { 'Sec-Fetch-Site': 'cross-site' })).status === 403);
  let r = await b.call('GET', '/api/rig/state', { Origin: 'https://page.example', 'Sec-Fetch-Site': 'cross-site' });
  check('a listed origin reads the state and gets its CORS headers', r.status === 200 && r.headers['access-control-allow-origin'] === 'https://page.example' && r.headers.vary === 'Origin', JSON.stringify(r.headers));
  r = await b.call('OPTIONS', '/api/rig/tune', { Origin: 'https://page.example', 'Access-Control-Request-Method': 'POST', 'Access-Control-Request-Headers': 'x-cw-rig', 'Access-Control-Request-Private-Network': 'true' });
  check('the preflight of a listed origin allows the header and the private network', r.status === 204 && /X-CW-Rig/.test(r.headers['access-control-allow-headers'] ?? '') && r.headers['access-control-allow-private-network'] === 'true', JSON.stringify(r.headers));
  r = await b.call('OPTIONS', '/api/rig/tune', { Origin: 'https://evil.example', 'Access-Control-Request-Method': 'POST' });
  check('the preflight of another origin is refused', r.status === 403 && r.headers['access-control-allow-origin'] === undefined);
  r = await b.tuneTo(7030250, await b.key());
  check('a tune from the same side works with the key', r.status === 200);
  r = await b.call('GET', '/api/rig/state', { Origin: `http://localhost:${b.port}` });
  check('the own origin needs no CORS header', r.status === 200 && r.headers['access-control-allow-origin'] === undefined);
  let limited = 0;
  for (let i = 0; i < 40; i++) if ((await lim.call('GET', '/api/rig/key')).status === 429) limited++;
  check('more than 20 requests in a second get 429', limited > 0, `limited=${limited}`);
  await b.close();
  await lim.close();
}
// ---- the radio is down ----
{
  const dead = net.createServer();
  await new Promise((r) => dead.listen(0, '127.0.0.1', r));
  const addr = `rigctld://127.0.0.1:${dead.address().port}`;
  await new Promise((r) => dead.close(r));
  const b = await bridge(addr);
  const t0 = Date.now();
  const r = await b.call('GET', '/api/rig/state');
  check('a radio that is not there is a 502 within 3 s', r.status === 502 && Date.now() - t0 < 3000, `${r.status} ${Date.now() - t0} ms`);
  const t = await b.tuneTo(7030200);
  check('and a tune to it is a 502 without a hang', t.status === 502);
  await b.close();
}
check('parseRig: forms and refusals', (() => {
  const a = parseRig('127.0.0.1:4532');
  const f = parseRig('flrig://localhost:12345');
  let bad = 0;
  for (const s of ['', 'x', 'http://h:1', 'h:99999x']) {
    try {
      parseRig(s);
    } catch {
      bad++;
    }
  }
  return a.kind === 'rigctld' && f.kind === 'flrig' && f.port === 12345 && bad === 4;
})());
rigctldServer.close();
flrigServer.close();
const failed = results.filter((x) => !x).length;
console.log(failed ? `FAILED (${failed} of ${results.length})` : `ALL PASS (${results.length})`);
process.exit(failed ? 1 : 0);
