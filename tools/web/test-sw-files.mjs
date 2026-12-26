// FUNC7.9: the service worker's list of files against what the page really loads, and what it must never keep. No browser and no build needed.
// usage: node tools/web/test-sw-files.mjs
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const web = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../web');
let failed = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok || !detail ? '' : ' | ' + detail}`);
  if (!ok) failed += 1;
};

// the worker runs against a stand-in of its globals
const handlers = {};
const puts = [];
const cache = { match: async () => undefined, put: async (r) => puts.push(r.url) };
const sandbox = {
  importScripts: () => {},
  self: { CW_BUILD: 'x', CW_MODEL: 'm', location: { origin: 'http://localhost' }, addEventListener: (n, f) => (handlers[n] = f) },
  caches: { open: async () => cache },
  fetch: async () => ({ ok: true, status: 200, clone: () => ({}) }),
  WebAssembly, URL, Uint8Array, Set, Promise,
};
vm.createContext(sandbox);
const shell = vm.runInContext(`${fs.readFileSync(path.join(web, 'sw.js'), 'utf8')}\nSHELL`, sandbox);

// every module reached by a static import from the page and the worker of the decoder, and the files the audio thread loads by name
const seen = new Set();
const walk = (file) => {
  if (seen.has(file)) return;
  seen.add(file);
  const text = fs.readFileSync(path.join(web, file), 'utf8');
  for (const m of text.matchAll(/^\s*(?:import|export)\b[^;'"]*?(?:from\s*)?['"](\.{1,2}\/[^'"]+)['"]/gm)) {
    const next = path.posix.normalize(path.posix.join(path.posix.dirname(file), m[1]));
    if (!next.startsWith('dist/')) walk(next);
  }
  for (const m of text.matchAll(/(?:addModule|new Worker)\(\s*(?:new URL\(\s*)?['"](?:\.\/)?([\w./-]+\.js)['"]/g)) walk(m[1]);
};
walk('app.js');
const missing = [...seen].filter((f) => !shell.includes(f));
check('the walk finds the modules', seen.size > 30 && seen.has('magnify-ui.js') && seen.has('decoder-worker.js') && seen.has('capture-processor.js') && seen.has('sdr-pump.js'), [...seen].join(' '));
check('every module of the page is in the list for the first visit', missing.length === 0, missing.join(' '));
const gone = [...shell].filter((f) => f !== './' && !f.startsWith('dist/') && !fs.existsSync(path.join(web, f)));
check('every file of the list exists', gone.length === 0, gone.join(' '));

const ask = async (url) => {
  let answer = null;
  handlers.fetch({ request: { method: 'GET', url, mode: 'cors' }, respondWith: (p) => (answer = p), waitUntil: () => {} });
  await answer;
  return answer !== null;
};
check('the answers of the bridge are left to the network', !(await ask('http://localhost/api/rig/state')) && !(await ask('http://localhost/api/rig/key')) && !(await ask('http://localhost/api/sdr/audio?since=5')) && puts.length === 0, puts.join(' '));
check('a file of the page is kept when it is first used', (await ask('http://localhost/dist/data/x.lm')) && puts.length === 1);
console.log(failed === 0 ? 'ALL PASS (sw-files)' : `${failed} FAILED (sw-files)`);
process.exit(failed === 0 ? 0 : 1);
