// Service worker: the page works offline after the first visit.
//
// The files of the page, the wasm of the variant this browser uses (SIMD or not) and the default
// model are stored at install time in a cache named after the build (`cw-<commit>`); everything
// else from the same origin (the language model, callsign data) is stored when it is first used.
// Nothing is ever fetched from, or sent to, another origin. A new build installs next to the old
// one and waits until the page asks it to take over (`skipWaiting`); then old caches are deleted.
importScripts('./dist/build-id.js');

const CACHE = `cw-${self.CW_BUILD}`;
const SHELL = [
  './', 'index.html', 'style.css', 'app.js', 'strings.js', 'transcript.js', 'tnc.js', 'waterfall.js', 'waterfall-levels.js', 'waterfall-looks.js', 'cards.js', 'chipslots.js', 'segmented.js', 'cardkit.js',
  'decoder-worker.js', 'second-worker.js',
  ...['de', 'es', 'fr', 'it', 'pt-BR', 'pt', 'ru', 'uk', 'cs', 'nl', 'sv', 'ja', 'zh', 'ko'].map((l) => `lang/${l}.js`),
  ...['ja', 'zh', 'ko'].map((l) => `fonts/NotoSansCJK-names-${l}.woff2`), 'capture-processor.js', 'monitor.js', 'tone-shift.js', 'monitor-processor.js', 'magnify.js', 'magnify-ui.js', 'learn.js', 'keybar.js', 'stations.js', 'radar.js', 'radar-map.js', 'wflabel.js', 'wf-letters.js', 'exchcard.js', 'film.js', 'film-save.js', 'replay-ui.js', 'cqplace.js', 'trace.js', 'autopace.js', 'hand.js', 'wav.js', 'iq-info.js', 'waterfall-wide.js', 'shortcuts.js', 'bar-plan.js', 'about.js', 'levelword.js', 'rxstate.js', 'rig.js', 'settings.js', 'sdr.js', 'sdr-pump.js', 'sdr-worker.js', 'spots.js', 'manifest.webmanifest',
  'icon.svg', 'icon-192.png', 'icon-512.png', 'dist/build-id.js',
];
const MODEL = [`dist/models/${self.CW_MODEL}/model.json`, `dist/models/${self.CW_MODEL}/model-stream.onnx`];
const SIMD_PROBE = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11,
]);

function precacheList() {
  const variant = WebAssembly.validate(SIMD_PROBE) ? 'pkg-simd' : 'pkg';
  return [...SHELL, `dist/${variant}/cw_web.js`, `dist/${variant}/cw_web_bg.wasm`, ...MODEL];
}

// Files the page can do without (the country file, the contest catalogue and its lists): stored
// when they exist, a missing one does not stop the installation.
async function precacheOptional(cache) {
  const add = (url) => cache.add(new Request(url, { cache: 'reload' })).then(() => true, () => false);
  await add('dist/data/cty.dat');
  if (await add('dist/contests/contests.json')) {
    try {
      const text = await (await cache.match('dist/contests/contests.json')).text();
      const names = [...new Set([...text.matchAll(/"list"\s*:\s*"([^"]+)"/g)].map((m) => m[1]))];
      await Promise.all(names.map((n) => add(`dist/contests/${n}`)));
    } catch {
      /* the catalogue is read again when the page asks for it */
    }
  }
}

self.addEventListener('install', (event) => {
  event.waitUntil(
    (async () => {
      const cache = await caches.open(CACHE);
      // `reload`: take the files from the network, not from the HTTP cache of an older build
      await Promise.all(precacheList().map((url) => cache.add(new Request(url, { cache: 'reload' }))));
      await precacheOptional(cache);
    })(),
  );
});

// The CJK font of the language in use is fetched when that language is chosen and stored at run time (it is not in the
// precache: nobody pays for a font of a language they do not use). A new build must not lose it, or Japanese, Chinese and
// Korean would have no font offline after the update (L5-11): it is copied into the new cache before the old one goes, marked
// as kept from an older build (a header of our own), and the first time it is used it is renewed from the network, once
// (`cache: 'reload'` passes the HTTP cache, which could hand back the same old file); a font of this build is not refetched.
const KEPT = 'x-cw-kept';
const CJK_FONT = /\/fonts\/NotoSansCJK-(ja|zh|ko)\.woff2$/;

async function keepCjkFonts(fromCaches) {
  const cache = await caches.open(CACHE);
  for (const name of fromCaches) {
    const old = await caches.open(name);
    for (const request of await old.keys()) {
      if (!CJK_FONT.test(new URL(request.url).pathname) || (await cache.match(request))) continue;
      const response = await old.match(request);
      if (!response) continue;
      const headers = new Headers(response.headers);
      headers.set(KEPT, '1');
      await cache.put(request, new Response(await response.blob(), { status: 200, headers }));
    }
  }
}

self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      const older = (await caches.keys()).filter((name) => name.startsWith('cw-') && name !== CACHE);
      await keepCjkFonts(older).catch(() => {});
      for (const name of older) await caches.delete(name);
      await self.clients.claim();
    })(),
  );
});

self.addEventListener('message', (event) => {
  if (event.data === 'skipWaiting') self.skipWaiting();
});

self.addEventListener('fetch', (event) => {
  const request = event.request;
  const url = new URL(request.url);
  if (request.method !== 'GET' || url.origin !== self.location.origin) return;
  // the bridge to the radio and the SDR may be on the page's own server (serve.mjs --rig): its answers are of this moment, never kept
  if (url.pathname.startsWith('/api/')) return;
  event.respondWith(
    (async () => {
      const cache = await caches.open(CACHE);
      // a page with a query (?nosimd=1) is the same page
      const hit = await cache.match(request, { ignoreSearch: request.mode === 'navigate' });
      if (hit) {
        // a font kept from an older build may lack a glyph of the new texts: it is renewed in the background, once, from the
        // network and not from the HTTP cache; one of this build stays as it is
        if (CJK_FONT.test(url.pathname) && hit.headers.get(KEPT)) {
          event.waitUntil(
            fetch(new Request(request, { cache: 'reload' }))
              .then((r) => (r.ok && r.status === 200 ? cache.put(request, r) : undefined))
              .catch(() => {}),
          );
        }
        return hit;
      }
      try {
        const response = await fetch(request);
        if (response.ok && response.status === 200) cache.put(request, response.clone());
        return response;
      } catch (err) {
        if (request.mode === 'navigate') {
          const shell = await cache.match('index.html');
          if (shell) return shell;
        }
        throw err;
      }
    })(),
  );
});
