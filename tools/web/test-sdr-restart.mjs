// FUNC7.10: the bridge with the SDR is started again while the page receives: its samples count from zero, and the page must follow it instead of waiting
// for the old number, and ask for the frequency that was listened to. Then: what the page says when the decoder stops. Needs the Rust bridge, as test-sdr-page.mjs. usage: node tools/web/test-sdr-restart.mjs
import fs from 'node:fs';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { start, root } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';

const candidates = [process.env.SDR_BRIDGE_BIN, path.join(root, 'target/release/cw-cli'), path.join(root, 'target/release/cw-cli.exe'), path.join(root, 'target/debug/cw-cli'), path.join(root, 'target/debug/cw-cli.exe')].filter(Boolean);
const BIN = candidates.find((b) => fs.existsSync(b) && /--sdr\b/.test(spawnSync(b, ['bridge', '--help'], { encoding: 'utf8' }).stdout ?? ''));
if (!BIN) {
  console.log('SKIP sdr restart: no cw-cli with `bridge --sdr` (set SDR_BRIDGE_BIN)');
  process.exit(0);
}

const t = await start('sdr-restart');
const { check } = t;
const origin = new URL(t.server.url).origin;

async function bridge(port) {
  const child = spawn(BIN, ['bridge', '--port', String(port), '--allow-origin', origin, '--sdr'], { stdio: ['ignore', 'pipe', 'inherit'] });
  let out = '';
  const got = await new Promise((resolve, reject) => {
    child.stdout.on('data', (d) => {
      out += d;
      const h = /127\.0\.0\.1:(\d+)\/api\/rig/.exec(out);
      if (h) resolve(Number(h[1]));
    });
    child.on('exit', () => reject(new Error('the bridge did not start')));
  });
  return { port: got, close: () => new Promise((r) => (child.once('exit', r), child.kill())) };
}

let sdr = await bridge(0);
try {
  const page = await t.open({ width: 1200, height: 700 });
  await openSettings(page, 'audio');
  await page.check('#sdr-use');
  await page.fill('#sdr-bridge', `http://127.0.0.1:${sdr.port}`);
  await page.dispatchEvent('#sdr-bridge', 'change');
  await page.waitForFunction(() => /^SDR Pokaz/.test(document.getElementById('sdr-status').textContent), null, { timeout: 15000 });
  await closeSettings(page);
  // the first bridge has a head start of 20 s: without following the new count the page would be silent for longer than this test waits
  await page.waitForTimeout(15000);
  await page.click('#run-btn');
  const rows = () => page.evaluate(() => window.__cwTest.waterfallInfo()?.rows ?? 0);
  await page.waitForFunction(() => (window.__cwTest.waterfallInfo()?.rows ?? 0) > 100, null, { timeout: 20000 });
  // off the frequency the bridge starts with: after the new start the page has to ask for it again
  await page.fill('#sdr-strip-dial', '7017');
  await page.press('#sdr-strip-dial', 'Enter');
  await page.waitForFunction(() => document.getElementById('status-input').textContent.includes('7017.000'), null, { timeout: 5000 });
  await sdr.close();
  sdr = await bridge(sdr.port);
  await page.waitForTimeout(1500);
  const before = await rows();
  const on = await page.waitForFunction((n) => (window.__cwTest.waterfallInfo()?.rows ?? 0) > n + 60, before, { timeout: 8000 }).then(() => true, () => false);
  check('the sound goes on after the bridge was started again', on, `${before} -> ${await rows()}`);
  const state = await fetch(`http://127.0.0.1:${sdr.port}/api/sdr/state`).then((r) => r.json());
  check('on the frequency that was listened to', Math.abs(state.dial_hz - 7017000) < 1 && (await page.textContent('#status-input')).includes('7017.000'), `${state.dial_hz} ${await page.textContent('#status-input')}`);
  check('and the page still says that it receives', (await page.textContent('#status-input')).includes('SDR Pokaz') && (await page.isHidden('#error-banner')));
  // FUNC7.11: another decoder while it receives: the session is replaced, the worker of the sound takes the new port and nothing is lost
  for (const kind of ['classic', 'neural']) {
    const t0 = await page.evaluate((k) => {
      const e = document.getElementById('decoder-select');
      e.value = k;
      e.dispatchEvent(new Event('change', { bubbles: true }));
      return window.__cw.stats.streamTime;
    }, kind);
    // (the new session counts from zero: first the time falls, then it goes on)
    const replaced = await page.waitForFunction((x) => window.__cw.stats.streamTime < x, t0, { timeout: 15000 })
      .then(() => page.waitForFunction(() => window.__cw.stats.streamTime > 3, null, { timeout: 15000 })).then(() => true, () => false);
    const stats = await page.evaluate(() => window.__cw.stats);
    check(`the sound goes on in a new session (${kind}), none of it lost`, replaced && stats.dropped === 0, `${t0} ${JSON.stringify(stats)}`);
  }
  // FUNC7.8: the model failed (the event is made up): said with what to do, and the state stays after the banner is closed
  await page.evaluate((events) => window.__cwTest.inject(events), [{ type: 'decoder_stopped', message: 'backend error: x' }]);
  const banner = await page.evaluate(() => [document.getElementById('error-banner').textContent, document.getElementById('error-banner').title]);
  check('a stopped decoder is said with what to do, the error itself in the tooltip', banner[0].includes('Stop, potem Start') && banner[1] === 'backend error: x', JSON.stringify(banner));
  await page.keyboard.press('Escape');
  check('and the status goes on saying it', (await page.isHidden('#error-banner')) && (await page.isVisible('#status-state')) && (await page.textContent('#status-state')) === 'awaria dekodera', await page.textContent('#status-state'));
  await page.click('#run-btn');
  await page.waitForFunction(() => document.getElementById('status-input').textContent === '', null, { timeout: 10000 });
  await page.click('#run-btn');
  await page.waitForFunction(() => document.getElementById('status-input').textContent.includes('SDR Pokaz'), null, { timeout: 10000 });
  check('a new Start takes it away', !(await page.textContent('#status-state')).includes('awaria'), await page.textContent('#status-state'));
  // the worker of the decoder dies while the SDR is received: the run ends by itself, and Start works again
  await page.evaluate(() => { const w = window.__cw.worker; w.onerror({ message: 'gone' }); });
  const idle = await page.waitForFunction(() => window.__cw.state === 'idle' && !window.__cw.sdrRun && !window.__cw.swapping, null, { timeout: 5000 }).then(() => true, () => false);
  check('a dead decoder ends the run with its error', idle && (await page.textContent('#error-banner')).includes('gone'), await page.textContent('#error-banner'));
  await page.click('#run-btn');
  check('and Start receives again', await page.waitForFunction(() => window.__cw.stats.streamTime > 2 && window.__cw.state === 'running', null, { timeout: 20000 }).then(() => true, () => false));
} finally {
  await sdr.close();
}
await t.finish();
