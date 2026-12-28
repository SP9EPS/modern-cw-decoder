// Static file server for the web app, localhost only (M13).
//   node tools/web/serve.mjs [--port 8080] [--root web] [--rig [rigctld://|flrig://]127.0.0.1:4532]
// As a module: `import { startServer } from './serve.mjs'` (used by the browser tests).
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { makeRigHandler, parseRig } from './rig-bridge.mjs';

const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.webmanifest': 'application/manifest+json; charset=utf-8',
  '.wasm': 'application/wasm',
  '.onnx': 'application/octet-stream',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.txt': 'text/plain; charset=utf-8',
};

/**
 * Starts a server on 127.0.0.1; `port` 0 picks a free one. Resolves to {server, port, url, close}.
 * `extra(path)`: the bytes of a path that is not a file under `root` (the clips of the browser tests, harness.mjs), or null;
 * false = there is no such file.
 */
export function startServer({ root, port = 0, rig = null, extra = null }) {
  const base = path.resolve(root);
  // M40: `/api/rig/*` (rigctld or flrig), only with the flag `--rig [rigctld://|flrig://]host:port`
  let rigHandler = null;
  const server = http.createServer((req, res) => {
    if (rigHandler?.(req, res)) return;
    if (req.method !== 'GET' && req.method !== 'HEAD') {
      res.writeHead(405, { Allow: 'GET, HEAD' }).end();
      return;
    }
    let rel;
    try {
      rel = decodeURIComponent(new URL(req.url, 'http://localhost').pathname);
    } catch {
      res.writeHead(400).end();
      return;
    }
    if (rel.endsWith('/')) rel += 'index.html';
    const bytes = extra?.(rel);
    if (bytes === false) {
      res.writeHead(404, { 'Content-Type': 'text/plain' }).end('not found');
      return;
    }
    if (bytes) {
      res.writeHead(200, { 'Content-Type': TYPES[path.extname(rel)] ?? 'application/octet-stream', 'Content-Length': bytes.length, 'Cache-Control': 'no-store' });
      res.end(req.method === 'HEAD' ? undefined : bytes);
      return;
    }
    const file = path.resolve(base, '.' + rel);
    if (file !== base && !file.startsWith(base + path.sep)) {
      res.writeHead(403).end();
      return;
    }
    fs.stat(file, (err, st) => {
      if (err || !st.isFile()) {
        res.writeHead(404, { 'Content-Type': 'text/plain' }).end('not found');
        return;
      }
      res.writeHead(200, {
        'Content-Type': TYPES[path.extname(file)] ?? 'application/octet-stream',
        'Content-Length': st.size,
        'Cache-Control': 'no-cache',
      });
      if (req.method === 'HEAD') res.end();
      else fs.createReadStream(file).pipe(res);
    });
  });
  // a browser opens connections in advance: one that never sends a request would keep `close` waiting for ever
  const close = () =>
    new Promise((done) => {
      server.close(done);
      server.closeAllConnections();
    });
  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, '127.0.0.1', () => {
      const p = server.address().port;
      if (rig) rigHandler = makeRigHandler({ rig: parseRig(rig), port: p });
      resolve({ server, port: p, url: `http://localhost:${p}/`, close });
    });
  });
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const opt = (name, d) => (args.includes(name) ? args[args.indexOf(name) + 1] : d);
  const root = path.resolve(opt('--root', path.join(path.dirname(fileURLToPath(import.meta.url)), '../../web')));
  const { url } = await startServer({ root, port: Number(opt('--port', 8080)), rig: opt('--rig', null) });
  console.log(`serving ${root} at ${url} (Ctrl+C to stop)`);
}
