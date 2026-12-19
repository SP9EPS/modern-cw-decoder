// T44.13: the SDR as the source of the frequency and as a panadapter of a radio on the page: with an SDR running the window's frequency is the SDR's
// (the bar says "SDR"), the radio's PTT still mutes decoding, with "Follow the radio" the dial goes after the radio, and a click tunes the radio and
// the dial follows. Needs the Rust bridge with `--sdr` (SDR_BRIDGE_BIN=<cw-cli>); without one the test says so and passes.
// usage: node tools/web/test-sdr-follow-page.mjs
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { start, root } from './harness.mjs';
import { openSettings, closeSettings, choose } from './ui.mjs';

const candidates = [process.env.SDR_BRIDGE_BIN, path.join(root, 'target/release/cw-cli'), path.join(root, 'target/release/cw-cli.exe'), path.join(root, 'target/debug/cw-cli'), path.join(root, 'target/debug/cw-cli.exe')].filter(Boolean);
const BIN = candidates.find((b) => fs.existsSync(b) && /--sdr\b/.test(spawnSync(b, ['bridge', '--help'], { encoding: 'utf8' }).stdout ?? ''));
if (!BIN) {
  console.log('SKIP sdr follow page: no cw-cli with `bridge --sdr` (set SDR_BRIDGE_BIN)');
  process.exit(0);
}

const radio = { freq: 7030000, mode: 'CW', ptt: '0', sets: [] };
const sockets = new Set();
const rigctld = net.createServer((c) => {
  sockets.add(c);
  let buf = '';
  c.on('data', (d) => {
    buf += d;
    let i;
    while ((i = buf.indexOf('\n')) >= 0) {
      const cmd = buf.slice(0, i);
      buf = buf.slice(i + 1);
      if (cmd === 'f') c.write(`${radio.freq}\n`);
      else if (cmd === 'm') c.write(`${radio.mode}\n500\n`);
      else if (cmd === 't') c.write(`${radio.ptt}\n`);
      else if (cmd.startsWith('F ')) {
        radio.sets.push(cmd);
        radio.freq = Number(cmd.slice(2));
        c.write('RPRT 0\n');
      } else c.write('RPRT -1\n');
    }
  });
  c.on('error', () => {});
});
await new Promise((r) => rigctld.listen(0, '127.0.0.1', r));

const t = await start('sdr-follow-page', { fakeAudio: true });
const { check } = t;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = (page, fn, arg, ms = 15000) => page.waitForFunction(fn, arg, { timeout: ms }).then(() => true, () => false);
const origin = new URL(t.server.url).origin;

const child = spawn(BIN, ['bridge', '--port', '0', '--allow-origin', origin, '--sdr', '--rigctld', `127.0.0.1:${rigctld.address().port}`], { stdio: ['ignore', 'pipe', 'inherit'] });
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
const sdrDial = () => fetch(`${url}/api/sdr/state`).then((r) => r.json()).then((s) => s.dial_hz);
const dialIs = async (hz, ms = 12000) => {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (Math.abs((await sdrDial()) - hz) < 1) return true;
    await sleep(100);
  }
  return false;
};

try {
  const page = await t.open({ width: 1200, height: 700 });
  await openSettings(page, 'audio');
  await page.check('#sdr-use');
  await page.fill('#sdr-bridge', url);
  await page.dispatchEvent('#sdr-bridge', 'change');
  check('the SDR tab has "Follow the radio", off at first', (await page.isVisible('#sdr-follow-rig')) && !(await page.isChecked('#sdr-follow-rig')));
  await closeSettings(page);
  await openSettings(page, 'rig');
  await choose(page, '#rig-source', 'bridge');
  await page.fill('#rig-bridge', url);
  await page.dispatchEvent('#rig-bridge', 'change');
  await page.check('#rig-tune');
  await closeSettings(page);
  await page.click('#run-btn');
  check('the SDR runs on its own dial and the bar says SDR (no following yet)', await until(page, () => /SDR/.test(document.getElementById('status-rig').textContent)) && (await dialIs(7030000)), await page.textContent('#status-rig'));
  radio.freq = 7035000;
  await sleep(1500);
  check('without "Follow the radio" the dial stays', Math.abs((await sdrDial()) - 7030000) < 1);

  await openSettings(page, 'audio');
  await page.check('#sdr-follow-rig');
  await closeSettings(page);
  check('with it on the dial goes to the radio (the signal at the listening tone: 7035000 - 600 Hz)', await dialIs(7034400));
  radio.freq = 7036500;
  check('and after the knob', await dialIs(7035900));

  // the PTT of the radio still mutes the decoding, and the dial does not move while it transmits
  radio.ptt = '1';
  check('the radio\'s PTT closes the transmit gate of the decoder', await until(page, () => window.__cwTest.txSent() === true));
  radio.freq = 7038000;
  await sleep(1500);
  check('the dial waits while the radio transmits', Math.abs((await sdrDial()) - 7035900) < 1);
  radio.ptt = '0';
  check('and goes on when it stops', await dialIs(7037400) && (await until(page, () => window.__cwTest.txSent() === false)));

  // a click tunes the radio (the signal under it lands on the pitch) and the dial follows
  await page.evaluate(() => window.__cwTest.tuneRadio(1200));
  check('"Tune radio here" sets the radio to the signal under the click (dial + 1200 Hz)', await (async () => { for (let i = 0; i < 80 && radio.sets.length === 0; i += 1) await sleep(100); return radio.sets.length === 1 && radio.freq === 7037400 + 1200; })(), `${radio.sets} ${radio.freq}`);
  check('and the dial follows the radio', await dialIs(7037400 + 1200 - 600));

  // between two moves of the radio the operator's own dial stays
  await page.fill('#sdr-strip-dial', '7.043');
  await page.press('#sdr-strip-dial', 'Enter');
  check('the operator moves the dial and it stays until the radio moves', (await dialIs(7043000)) && (await sleep(1500), Math.abs((await sdrDial()) - 7043000) < 1));

  // off again: the dial is where the operator puts it
  await openSettings(page, 'audio');
  await page.uncheck('#sdr-follow-rig');
  await closeSettings(page);
  radio.freq = 7010000;
  await sleep(1500);
  check('with it off the dial stays again', Math.abs((await sdrDial()) - 7043000) < 1, String(await sdrDial()));
} finally {
  for (const s of sockets) s.destroy();
  rigctld.close();
  child.kill();
}
await t.finish();
