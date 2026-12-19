// T41.7d: the spots on the page: the section of the Radio tab, the status, and the way from the page to a logger: page -> bridge (`/api/spots`) -> telnet.
// Needs the Rust bridge: SPOTS_BRIDGE_BIN=<cw-cli> (default target/release/cw-cli or target/debug/cw-cli when it has `--spots-port`); without one the
// test says so and passes (the Node bridge has no spots, decision D2 of M41). The decoder's part (set_spots, take_spots) is tested in crates/cw-web/tests/spots.rs.
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { start, root } from './harness.mjs';
import { openSettings, closeSettings, choose } from './ui.mjs';

const candidates = [process.env.SPOTS_BRIDGE_BIN, path.join(root, 'target/release/cw-cli'), path.join(root, 'target/release/cw-cli.exe'), path.join(root, 'target/debug/cw-cli'), path.join(root, 'target/debug/cw-cli.exe')].filter(Boolean);
const BIN = candidates.find((b) => fs.existsSync(b) && /--spots-port/.test(spawnSync(b, ['bridge', '--help'], { encoding: 'utf8' }).stdout ?? ''));
if (!BIN) {
  console.log('SKIP spots page: no cw-cli with `bridge --spots-port` (set SPOTS_BRIDGE_BIN)');
  process.exit(0);
}

const t = await start('spots-page', { fakeAudio: true });
const { check } = t;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = (page, fn, arg, ms = 10000) => page.waitForFunction(fn, arg, { timeout: ms }).then(() => true, () => false);
const origin = new URL(t.server.url).origin;

async function bridge(extra) {
  const child = spawn(BIN, ['bridge', '--port', '0', '--allow-origin', origin, ...extra], { stdio: ['ignore', 'pipe', 'inherit'] });
  let out = '';
  const ports = await new Promise((resolve, reject) => {
    child.stdout.on('data', (d) => {
      out += d;
      const h = /127\.0\.0\.1:(\d+)\/api\/rig/.exec(out);
      const tn = /listening on 127\.0\.0\.1:(\d+) \(telnet/.exec(out);
      if (h && (!extra.includes('--spots-port') || tn)) resolve({ http: Number(h[1]), telnet: tn ? Number(tn[1]) : null });
    });
    child.on('exit', () => reject(new Error('the bridge did not start')));
  });
  return { ports, close: () => new Promise((r) => (child.once('exit', r), child.kill())) };
}

async function logger(port) {
  const sock = net.connect(port, '127.0.0.1');
  let got = '';
  sock.on('data', (d) => (got += d));
  sock.on('error', () => {});
  const wait = async (pred, ms = 8000) => {
    const t0 = Date.now();
    while (!pred(got) && Date.now() - t0 < ms) await sleep(20);
    return pred(got);
  };
  await wait((g) => g.includes('Login:'));
  sock.write('n1mm\r\n');
  await wait((g) => g.includes('elcome'));
  return { wait, text: () => got, close: () => sock.destroy() };
}

const withSpots = await bridge(['--spots-port', '0', '--spots-node', 'SP0XXX']);
const without = await bridge([]);
try {
  const page = await t.open({ width: 1200, height: 700 });
  await openSettings(page, 'rig');
  check('the Radio tab has the spots section: category note and the switch, off at first', (await page.isVisible('#spots-category')) && (await page.isVisible('#spots-enable')) && !(await page.isChecked('#spots-enable')));
  check('with the switch off the details are hidden and the bar is empty', !(await page.isVisible('#spots-details')) && (await page.textContent('#status-spots')) === '');
  await page.check('#spots-enable');
  check('the switch shows the details and the bridge address', (await page.isVisible('#spots-details')) && (await page.isVisible('#rig-bridge')));
  check('without a callsign the status says where to enter it (the tab name)', await until(page, () => document.getElementById('spots-status').textContent.includes('Mój znak i alarm')), await page.textContent('#spots-status'));
  check('the bar has the short text and the whole sentence on hover', (await page.textContent('#status-spots')) === 'Spoty: czekają' && (await page.getAttribute('#status-spots', 'title')).includes('Mój znak i alarm'), await page.textContent('#status-spots'));
  check('the state is in the warning colour', await page.$eval('#spots-status', (e) => e.classList.contains('warn-text')));
  check('a button leads to the tab with the callsign', (await page.isVisible('#spots-mycall')) && (await page.textContent('#spots-mycall')) === 'Mój znak i alarm');
  await page.click('#spots-mycall');
  check('and the button opens that tab', await page.isVisible('#my-call-input'));
  await page.click('#tab-btn-rig');
  check('the address field is empty: a button writes the usual address, and the command names the page', (await page.isVisible('#spots-fill')) && (await page.textContent('#spots-fill')).includes('http://127.0.0.1:8765') && (await page.textContent('#spots-command')).includes(`--allow-origin ${origin}`) && (await page.textContent('#spots-command')).includes('<CALL>'), await page.textContent('#spots-command'));
  await page.click('#spots-fill');
  check('the button fills the address in and hides itself', (await page.inputValue('#rig-bridge')) === 'http://127.0.0.1:8765' && !(await page.isVisible('#spots-fill')));

  // callsign
  await page.click('#tab-btn-mycall');
  await page.fill('#my-call-input', 'sp0xxx');
  await page.dispatchEvent('#my-call-input', 'change');
  await page.waitForFunction(() => window.__cwTest.spotsSent().node === 'SP0XXX', null, { timeout: 10000 });
  check('the decoder is told the node (the callsign)', (await page.evaluate(() => window.__cwTest.spotsSent())).node === 'SP0XXX');
  await page.click('#tab-btn-rig');

  // a bridge without spots
  await page.fill('#rig-bridge', `http://localhost:${without.ports.http}`);
  await page.dispatchEvent('#rig-bridge', 'change');
  check('a bridge without spots: the status says so', await until(page, () => document.getElementById('spots-status').textContent.includes('most działa bez spotów')), await page.textContent('#spots-status'));
  await page.fill('#rig-bridge', 'http://localhost:9');
  await page.dispatchEvent('#rig-bridge', 'change');
  check('no bridge at the address: another sentence', await until(page, () => document.getElementById('spots-status').textContent.includes('nie odpowiada żaden most')), await page.textContent('#spots-status'));
  await page.fill('#rig-bridge', `http://localhost:${without.ports.http}`);
  await page.dispatchEvent('#rig-bridge', 'change');

  // the bridge with spots, no radio frequency yet
  await page.fill('#rig-bridge', `http://localhost:${withSpots.ports.http}`);
  await page.dispatchEvent('#rig-bridge', 'change');
  check('the bridge with spots, no capture yet: the status waits for it', await until(page, () => document.getElementById('spots-status').textContent.includes('odbiór CW na żywo')), await page.textContent('#spots-status'));
  check('the howto line names the port of the bridge', await until(page, (p) => document.getElementById('spots-howto').textContent.includes(`127.0.0.1:${p}`), withSpots.ports.telnet), await page.textContent('#spots-howto'));
  await closeSettings(page);
  await page.evaluate(() => window.__cwTest.start());
  await openSettings(page, 'rig');
  check('a live capture without a radio frequency: the status waits for the frequency', await until(page, () => document.getElementById('spots-status').textContent.includes('czekają na częstotliwość radia')), await page.textContent('#spots-status'));
  await choose(page, '#rig-source', 'manual');
  await page.fill('#rig-manual', '7010');
  await page.dispatchEvent('#rig-manual', 'change');
  check('with a frequency the status counts the loggers and the spots', await until(page, () => document.getElementById('spots-status').textContent.includes('połączonych loggerów 0, wysłanych spotów 0')), await page.textContent('#spots-status'));
  check('and the bar has the short form, in the normal colour', (await page.textContent('#status-spots')) === 'Spoty: loggerów 0, wysłanych 0' && !(await page.$eval('#status-spots', (e) => e.classList.contains('warn-text'))), await page.textContent('#status-spots'));

  // a logger connects, a spot comes from the decoder
  const log = await logger(withSpots.ports.telnet);
  check('the status counts the connected logger', await until(page, () => document.getElementById('spots-status').textContent.includes('połączonych loggerów 1')), await page.textContent('#spots-status'));
  await page.evaluate(() => window.__cwTest.workerMessage({ type: 'spots', json: JSON.stringify([{ call: 'SP9ABC', freq_hz: 7010100, snr_db: 15, wpm: 25, cq: true }]) }));
  check('the spot reaches the logger as a DX cluster line', await log.wait((g) => /DX de SP0XXX-#:\s+7010\.1\s+SP9ABC/.test(g)), JSON.stringify(log.text().slice(-200)));
  check('and is counted', await until(page, () => document.getElementById('spots-status').textContent.includes('wysłanych spotów 1')), await page.textContent('#spots-status'));

  // the capture tells the decoder the radio
  check('a live capture gives the decoder the radio frequency', await until(page, () => { const r = window.__cwTest.spotsSent().radio; return r !== 'null' && JSON.parse(r).freq_hz === 7010000; }), await page.evaluate(() => window.__cwTest.spotsSent().radio));
  await page.evaluate(() => window.__cwTest.stop());
  check('after Stop the decoder has no radio', await until(page, () => window.__cwTest.spotsSent().radio === 'null'));
  check('after Stop the status says it waits for a live capture', await until(page, () => document.getElementById('status-spots').title.includes('odbiór CW na żywo')));
  await closeSettings(page);
  await page.keyboard.press('Control+.');
  check('the dot of the small bar shows the switch is on, in the warning state while the spots wait', await until(page, () => { const d = window.__cwTest.spotsDot(); return !d.hidden && d.state === 'wait' && d.title.includes('odbiór CW na żywo'); }), JSON.stringify(await page.evaluate(() => window.__cwTest.spotsDot())));
  await page.keyboard.press('Control+.');

  // switched off: nothing more goes to the logger
  await openSettings(page, 'rig');
  await page.uncheck('#spots-enable');
  check('switched off: no status, no node, no dot', (await page.textContent('#status-spots')) === '' && (await page.evaluate(() => window.__cwTest.spotsSent())).node === null && (await page.evaluate(() => window.__cwTest.spotsDot().hidden)));
  const before = log.text();
  await page.evaluate(() => window.__cwTest.workerMessage({ type: 'spots', json: JSON.stringify([{ call: 'SP9XYZ', freq_hz: 7010200, cq: true }]) }));
  await sleep(1500);
  check('switched off: a spot that comes late is not sent', log.text() === before && !log.text().includes('SP9XYZ'));
  log.close();
  await closeSettings(page);
} finally {
  await withSpots.close();
  await without.close();
}
await t.finish();
