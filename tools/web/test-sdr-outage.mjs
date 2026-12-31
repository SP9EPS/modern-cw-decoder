// T44.41: the receiver of the bridge is away for 40 s and comes back: the hours of what is read afterwards are those of the clock, what was read before keeps
// its own, and a line parts the two. Then a bridge that was started before its receiver was plugged in. The outage is made up on the way (the header of the
// bridge and the state), the sound is that of the simulator. Needs the Rust bridge, as test-sdr-page.mjs. usage: node tools/web/test-sdr-outage.mjs
import fs from 'node:fs';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { start, root } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';

const candidates = [process.env.SDR_BRIDGE_BIN, path.join(root, 'target/release/cw-cli'), path.join(root, 'target/release/cw-cli.exe'), path.join(root, 'target/debug/cw-cli'), path.join(root, 'target/debug/cw-cli.exe')].filter(Boolean);
const BIN = candidates.find((b) => fs.existsSync(b) && /--sdr\b/.test(spawnSync(b, ['bridge', '--help'], { encoding: 'utf8' }).stdout ?? ''));
if (!BIN) {
  console.log('SKIP sdr outage: no cw-cli with `bridge --sdr` (set SDR_BRIDGE_BIN)');
  process.exit(0);
}

const t = await start('sdr-outage');
const { check } = t;
const origin = new URL(t.server.url).origin;
// a station at 700 Hz that says where it listens, so that the DX card has an age
const SCENE = 'sim:noise=0.02,seed=7,cw=15700/0.30/22/TU SP9DX UP SP9DX UP';
const child = spawn(BIN, ['bridge', '--port', '0', '--allow-origin', origin, '--sdr', '--sdr-device', SCENE], { stdio: ['ignore', 'pipe', 'inherit'] });
process.on('exit', () => child.kill());
let out = '';
const port = await new Promise((resolve, reject) => {
  child.stdout.on('data', (d) => {
    out += d;
    const h = /127\.0\.0\.1:(\d+)\/api\/rig/.exec(out);
    if (h) resolve(Number(h[1]));
  });
  child.on('exit', () => reject(new Error('the bridge did not start')));
});
const url = `http://127.0.0.1:${port}`;
const until = (page, fn, arg, ms = 20000) => page.waitForFunction(fn, arg, { timeout: ms }).then(() => true, () => false);
const AWAY = 40;
const seconds = (clock) => clock.split(':').reduce((a, x) => a * 60 + Number(x), 0);
const cors = { 'Access-Control-Allow-Origin': origin };

try {
  const page = await t.open({ width: 1200, height: 700, storage: { ws: 'dx' } });
  // the bridge sees no receiver at first; the request to open brings it, under the name that a bridge has for a receiver of a helper
  let plugged = false;
  let held = null; // the sample from which on nothing comes: the receiver is away
  let asked = 0;
  await page.route(`${url}/api/sdr/state`, async (route) => {
    const r = await route.fetch();
    const s = { ...(await r.json()), name: 'SDR', ...(held === null ? {} : { link: 'reconnecting' }) };
    const none = { link: 'ended', ended: true, audio_end: 0, error: 'helper: no device' };
    await route.fulfill({ status: 200, headers: cors, json: plugged ? s : { ...s, ...none } });
  });
  await page.route(`${url}/api/sdr/open`, async (route) => {
    if (route.request().method() !== 'POST') return route.continue();
    asked += 1;
    plugged = asked > 1;
    return route.fulfill({ status: 200, headers: cors, json: { opening: true } });
  });
  let clock = null; // the header, once the outage is made
  let fetched = 0; // the sample that the page asks for: it has all before it
  await page.route(`${url}/api/sdr/audio*`, async (route) => {
    fetched = Number(new URL(route.request().url()).searchParams.get('since') ?? fetched);
    if (held !== null) {
      const none = Buffer.alloc(16);
      none.writeBigUInt64LE(BigInt(new URL(route.request().url()).searchParams.get('since') ?? 0), 0);
      none.writeDoubleLE(NaN, 8);
      return route.fulfill({ status: 200, headers: cors, body: none });
    }
    const r = await route.fetch();
    const headers = clock ? { ...cors, 'X-CW-Clock': clock, 'Access-Control-Expose-Headers': 'X-CW-Clock' } : cors;
    await route.fulfill({ status: r.status(), headers, body: await r.body() });
  });
  await openSettings(page, 'audio');
  await page.check('#sdr-use');
  await page.fill('#sdr-bridge', url);
  await page.dispatchEvent('#sdr-bridge', 'change');
  const none = 'Nie widać odbiornika SDR. Czy jest podłączony?';
  check('the tab says that no receiver is seen', await until(page, (s) => document.getElementById('sdr-status').textContent.startsWith(s), none), await page.textContent('#sdr-status'));
  await closeSettings(page);
  await page.fill('#freq-input', '700'); // the first station of the Demo
  await page.dispatchEvent('#freq-input', 'change');
  await page.click('#run-btn');
  check('so does a Start, which has asked the bridge to try again', await until(page, (s) => document.getElementById('error-banner').textContent.includes(s), none) && asked === 1, `${asked} ${await page.textContent('#error-banner')}`);
  await until(page, () => window.__cw.state === 'idle');
  await page.click('#run-btn');
  check('the next Start receives the one that was plugged in', await until(page, () => window.__cw.stats.streamTime > 1 && window.__cw.state === 'running') && asked === 2, String(asked));
  check('the strip says SDR once', (await page.textContent('#sdr-strip-name')) === 'SDR', await page.textContent('#sdr-strip-name'));

  const rows = () => page.evaluate(() => window.__cw.transcript.plainText().split('\n').filter((x) => x.trim()));
  check('text comes', await until(page, () => window.__cwTest.text().replace(/\s/g, '').length > 12, null, 40000));
  // the age on the DX card ("UP (4 s temu)"): the time without a receiver counts, though no sound comes
  const age = () => page.evaluate(() => {
    const text = document.getElementById('dx-listens').innerText;
    const [ago, now] = [/(\d+) s temu/.exec(text), /teraz/.exec(text)];
    return { age: ago ? Number(ago[1]) : now ? 0 : null, sound: window.__cw.stats.streamTime, at: performance.now() / 1000 };
  });
  check('the DX card says how long ago', await until(page, () => /UP/.test(document.getElementById('dx-listens').innerText), null, 40000), await page.textContent('#dx-listens'));
  held = 0;
  await page.waitForFunction(() => { const w = window; const s = window.__cw.stats.streamTime; if (w.lastSound !== s) (w.lastSound = s), (w.lastAt = performance.now()); return performance.now() - w.lastAt > 1500; }, null, { polling: 100, timeout: 15000 });
  const first = await age();
  await page.waitForTimeout(4500);
  const later = await age();
  held = null;
  check('it counts on while the receiver is away', later.sound === first.sound && Math.abs(later.age - first.age - (later.at - first.at)) <= 1.6, JSON.stringify([first, later]));
  const old = await rows();
  const st = await (await fetch(`${url}/api/sdr/state`)).json();
  // from this sample on it is 40 s later than the sound says
  clock = `${st.audio_end + 4000} ${(Date.now() / 1000 + 0.5 + AWAY).toFixed(3)}`;
  check('a line says that the receiver is back', await until(page, () => document.querySelectorAll('.divider-line').length === 1), String(await rows()));
  const said = await page.textContent('.divider-line');
  const whole = await until(page, (n) => Number(/(\d+) s temu/.exec(document.getElementById('dx-listens').innerText)?.[1]) >= n, AWAY, 4000);
  check('and the outage is in it when the receiver is back', whole, JSON.stringify([later, await age()]));
  const now = seconds(new Date(Date.now()).toISOString().slice(11, 19));
  const near = (c, want) => Math.abs((((seconds(c) - want) % 86400) + 86400 + 43200) % 86400 - 43200);
  check('with its name and its hour', /SDR/.test(said) && near(/\d\d:\d\d:\d\d/.exec(said)[0], now + AWAY) < 5, said);
  const more = await until(page, () => { const d = document.querySelector('.divider-line'); return !!d?.nextElementSibling && d.nextElementSibling.textContent.length > 10; }, null, 40000);
  const all = await rows();
  const at = all.findIndex((x) => x.includes(said.trim()));
  check('new text stands under it', more && at > 0 && at < all.length - 1, JSON.stringify(all));
  const hour = /\d\d:\d\d:\d\d/;
  const here = seconds(new Date().toISOString().slice(11, 19));
  const last = hour.exec(all.at(-1))?.[0] ?? '';
  check('with the hour of the clock', near(last, here + AWAY) < 30 && near(last, here) > 15, `${last} ${here}`);
  check('the hours of before stay', hour.exec(old[0])[0] === hour.exec(all[0])[0], `${old[0]} | ${all[0]}`);

  // T44.45 l: once more, and now the bridge tells the hour of a sample that the page has fetched already, as it does for the middle of a silence.
  // The line says the hour 1.5 s after that sample, wherever the page had to put the hour.
  const [told, wasAt] = clock.split(' ').map(Number);
  const from = Date.now();
  while (fetched < told + 24000 && Date.now() - from < 20000) await page.waitForTimeout(100);
  const sample = fetched - 16000;
  const backAt = (wasAt + (sample - told) / 8000 + 2).toFixed(3); // 2 s more without a receiver, so that the ages on the card stay in seconds
  clock = `${sample} ${backAt}`;
  const again = await until(page, () => document.querySelectorAll('.divider-line').length === 2);
  const line = again ? await page.locator('.divider-line').last().textContent() : '';
  const back = new Date((Number(backAt) + 1.5) * 1000).toISOString().slice(11, 19);
  check('the hour of the line is that of the sample that the bridge told', /\d\d:\d\d:\d\d/.exec(line)?.[0] === back, `${line} ${back} ${await rows()}`);

  // the receiver is away once more and the operator presses Stop: nothing on the card gets younger by it
  await until(page, () => Number(/(\d+) s temu/.exec(document.getElementById('dx-listens').innerText)?.[1] ?? 0) < 20, null, 40000);
  held = 0;
  await page.waitForFunction(() => { const w = window; const s = window.__cw.stats.streamTime; if (w.lastSound !== s) (w.lastSound = s), (w.lastAt = performance.now()); return performance.now() - w.lastAt > 6000; }, null, { polling: 100, timeout: 25000 });
  const seen = await age();
  await page.click('#run-btn');
  await until(page, () => window.__cw.state === 'idle');
  await page.waitForTimeout(1500);
  const stopped = await age();
  check('Stop while the receiver is away keeps the age', seen.age >= 5 && stopped.age >= seen.age && stopped.age - seen.age <= 4, JSON.stringify([seen, stopped]));
  await page.waitForTimeout(2500);
  const stands = await age();
  check('and it stands from then on', stands.age === stopped.age, JSON.stringify([stopped, stands]));
} finally {
  child.kill();
}
await t.finish();
