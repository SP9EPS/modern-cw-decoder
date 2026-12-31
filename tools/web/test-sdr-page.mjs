// T44.12: the SDR on the page: the switch and the fields of the Audio tab, the way from the receiver of `cw-cli bridge --sdr` (the simulator `sim`) to the
// decoder, the RF axis from the dial, the dial typed and set by a click on the waterfall, the overload banner and the refusals (no SDR on the bridge, no
// bridge). Needs the Rust bridge: SDR_BRIDGE_BIN=<cw-cli> (default target/release/cw-cli or target/debug/cw-cli that has `--sdr`); without one the test says so
// and passes. usage: node tools/web/test-sdr-page.mjs
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { start, root } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';

const candidates = [process.env.SDR_BRIDGE_BIN, path.join(root, 'target/release/cw-cli'), path.join(root, 'target/release/cw-cli.exe'), path.join(root, 'target/debug/cw-cli'), path.join(root, 'target/debug/cw-cli.exe')].filter(Boolean);
const BIN = candidates.find((b) => fs.existsSync(b) && /--sdr\b/.test(spawnSync(b, ['bridge', '--help'], { encoding: 'utf8' }).stdout ?? ''));
if (!BIN) {
  console.log('SKIP sdr page: no cw-cli with `bridge --sdr` (set SDR_BRIDGE_BIN)');
  process.exit(0);
}

const t = await start('sdr-page');
const { check } = t;
const until = (page, fn, arg, ms = 15000) => page.waitForFunction(fn, arg, { timeout: ms }).then(() => true, () => false);
const origin = new URL(t.server.url).origin;

async function bridge(extra) {
  const child = spawn(BIN, ['bridge', '--port', '0', '--allow-origin', origin, ...extra], { stdio: ['ignore', 'pipe', 'inherit'] });
  process.on('exit', () => child.kill()); // also when the test ends with an error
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
  return { url, state: () => fetch(`${url}/api/sdr/state`).then((r) => r.json()), close: () => new Promise((r) => (child.once('exit', r), child.kill())) };
}

const sdr = await bridge(['--sdr']);
const plain = await bridge([]);
const both = await bridge(['--sdr', '--spots-port', '0', '--spots-node', 'SP0XXX']);
try {
  const page = await t.open({ width: 1200, height: 700 });
  await openSettings(page, 'audio');
  check('the Audio tab has the SDR switch, off at first, and no fields', (await page.isVisible('#sdr-use')) && !(await page.isChecked('#sdr-use')) && !(await page.isVisible('#sdr-dial')));
  await page.check('#sdr-use');
  check('the switch shows the address, the dial and the status', (await page.isVisible('#sdr-bridge')) && (await page.isVisible('#sdr-dial')) && (await page.isVisible('#sdr-status')));
  check('with no address the page looks on its own server: no SDR there', await until(page, () => document.getElementById('sdr-status').textContent.length > 0), await page.textContent('#sdr-status'));
  await page.fill('#sdr-bridge', sdr.url);
  await page.dispatchEvent('#sdr-bridge', 'change');
  check('the status names the receiver, the rate and the link', await until(page, () => /^SDR Pokaz \(symulowany odbiornik\) · 96 kS\/s · /.test(document.getElementById('sdr-status').textContent)), await page.textContent('#sdr-status'));
  check('the dial field shows the receiver\'s dial', await until(page, () => document.getElementById('sdr-dial').value === '7030,000'), await page.inputValue('#sdr-dial'));
  check('the settings give the command with the address of the page', (await page.textContent('#sdr-command')).includes(`--sdr --allow-origin ${origin}`), await page.textContent('#sdr-command'));
  // the gain and the AGC: the controls follow the bridge, a change reaches it (one key per request)
  // no raw key of a text table may be on the screen (the gain texts were missing once: the labels read "sdr_gain")
  const raw = await page.evaluate(() => [...document.querySelectorAll('#sdr-details *, #sdr-strip *')].filter((e) => e.offsetParent !== null && e.children.length === 0).map((e) => e.textContent.trim()).filter((s) => /^[a-z]+(_[a-z0-9]+)+$/.test(s)));
  check('no raw text key is shown in the SDR fields', raw.length === 0, JSON.stringify(raw));
  check('the gain and the AGC are on the Audio tab', (await page.isVisible('#sdr-gain-on')) && (await page.isVisible('#sdr-agc')));
  const st0 = await sdr.state();
  check('the gain switch follows the bridge (off while the receiver keeps its own gain)', (await page.isChecked('#sdr-gain-on')) === (typeof st0.gain_db === 'number'), JSON.stringify(st0));
  // switching the gain on sends the value of the slider and the slider sends its own right after it: the first request is held on its way, so that
  // two requests in flight would reach the receiver the other way round (seen once in a full run: the receiver stayed at 30 dB)
  let held = false;
  await page.route('**/api/sdr/set', async (route) => {
    if (!held && 'gain_db' in (route.request().postDataJSON() ?? {})) {
      held = true;
      await new Promise((r) => setTimeout(r, 1000));
    }
    await route.continue();
  });
  await page.check('#sdr-gain-on');
  await page.fill('#sdr-gain', '42');
  await page.dispatchEvent('#sdr-gain', 'change');
  check('a gain set on the page reaches the receiver', await (async () => { for (let i = 0; i < 50; i += 1) { if (Math.round((await sdr.state()).gain_db) === 42) return true; await new Promise((r) => setTimeout(r, 100)); } return false; })(), JSON.stringify(await sdr.state()));
  await page.waitForTimeout(1200); // (past the hold of the first request)
  check('the last gain set stays, although the first request was held on its way', held && Math.round((await sdr.state()).gain_db) === 42, JSON.stringify(await sdr.state()));
  await page.unroute('**/api/sdr/set');
  check('and the readout says so', (await page.textContent('#sdr-gain-out')).includes('42'), await page.textContent('#sdr-gain-out'));
  await page.check('#sdr-agc');
  check('the AGC switch reaches the receiver', await (async () => { for (let i = 0; i < 50; i += 1) { if ((await sdr.state()).agc === true) return true; await new Promise((r) => setTimeout(r, 100)); } return false; })(), JSON.stringify(await sdr.state()));
  await page.uncheck('#sdr-agc');
  check('and switches off again', await (async () => { for (let i = 0; i < 50; i += 1) { if ((await sdr.state()).agc === false) return true; await new Promise((r) => setTimeout(r, 100)); } return false; })());
  await closeSettings(page);

  // the run
  await page.click('#run-btn');
  check('Start receives the SDR: the bar says so and the audio is 8 kHz', await until(page, () => document.getElementById('status-input').textContent.includes('SDR Pokaz 7030.000 kHz') && document.getElementById('status-input').textContent.includes('8000')), await page.textContent('#status-input'));
  check('the waterfall fills from the receiver', await until(page, () => (window.__cwTest.waterfallInfo()?.rows ?? 0) > 20));
  check('the status time runs (a live capture)', await until(page, () => /[1-9]/.test(document.getElementById('status-time').textContent.replace(/[^0-9]/g, ''))));
  check('the state is "receiving", not a file', !(await page.textContent('#status-state')).toLowerCase().includes('plik'), await page.textContent('#status-state'));
  const labels = await page.evaluate(() => window.__cwTest.axisLabels());
  check('the axis is in radio kHz around the dial', labels.length > 2 && labels.every((l) => Math.abs(Number(l) - 7030.5) < 4), JSON.stringify(labels));

  // the strip under the bar: the dial, steps, bands (a jump to another band: the stream cannot cover both)
  check('the strip shows the receiver (not in the warning colour while the link runs, as in the program), the dial and the RF of the tone', (await page.isVisible('#sdr-strip')) && (await page.textContent('#sdr-strip-name')) === 'SDR Pokaz (symulowany odbiornik)' && !(await page.$eval('#sdr-strip-name', (e) => e.classList.contains('warn-text'))) && (await page.inputValue('#sdr-strip-dial')) === '7030,000' && (await page.textContent('#sdr-strip-rf')).includes('RF'), await page.textContent('#sdr-strip-rf'));
  await page.click('#sdr-plus');
  check('+ moves the dial by 1 kHz', await until(page, () => document.getElementById('sdr-strip-dial').value === '7031,000'), await page.inputValue('#sdr-strip-dial'));
  await page.evaluate(() => document.activeElement && document.activeElement.blur());
  const bridgeDial = async (hz) => { for (let i = 0; i < 60; i += 1) { if (Math.abs((await sdr.state()).dial_hz - hz) < 1) return true; await new Promise((r) => setTimeout(r, 100)); } return false; };
  await page.keyboard.press('PageDown');
  check('PgDn moves the dial down by 1 kHz', await bridgeDial(7030000) && await until(page, () => document.getElementById('sdr-strip-dial').value === '7030,000'), await page.inputValue('#sdr-strip-dial'));
  await page.keyboard.press('Shift+PageUp');
  check('Shift+PgUp moves it up by 10 kHz', await bridgeDial(7040000), JSON.stringify(await sdr.state()));
  await page.keyboard.press('Shift+PageDown');
  await page.keyboard.press('PageUp');
  await page.keyboard.press('PageUp');
  check('keys pressed faster than the bridge answers add up (-10 +1 +1 kHz)', await bridgeDial(7032000), JSON.stringify(await sdr.state()));
  await page.keyboard.press('PageDown');
  await page.keyboard.press('PageDown');
  check('and back to 7030', await bridgeDial(7030000) && await until(page, () => document.getElementById('sdr-strip-dial').value === '7030,000'), await page.inputValue('#sdr-strip-dial'));
  await page.fill('#sdr-strip-dial', '7.030');
  await page.dispatchEvent('#sdr-strip-dial', 'change');
  check('7.030 is read as megahertz', await until(page, () => document.getElementById('sdr-strip-dial').value === '7030,000'), await page.inputValue('#sdr-strip-dial'));
  await page.click('#sdr-bands button:has-text("20")');
  let jumped = false;
  for (let i = 0; i < 60 && !jumped; i += 1) { jumped = Math.abs((await sdr.state()).dial_hz - 14030000) < 1; if (!jumped) await new Promise((r) => setTimeout(r, 100)); }
  check('the band button 20 retunes the receiver to 14.030 MHz', jumped, JSON.stringify(await sdr.state()));
  check('and the stream goes on (the receiver did not end, audio keeps coming)', await until(page, () => document.getElementById('sdr-strip-dial').value === '14030,000') && !(await sdr.state()).ended && await (async () => { const a = (await sdr.state()).audio_end; await new Promise((r) => setTimeout(r, 1200)); return (await sdr.state()).audio_end > a + 4000; })());
  await page.click('#sdr-bands button:has-text("40")');
  check('and back to 40 m', await until(page, () => document.getElementById('sdr-strip-dial').value === '7030,000') && await (async () => { for (let i = 0; i < 60; i += 1) { if (Math.abs((await sdr.state()).dial_hz - 7030000) < 1) return !(await sdr.state()).ended; await new Promise((r) => setTimeout(r, 100)); } return false; })());
  // two quick jumps in a row: the receiver keeps going (the first retune must not meet the dial of the second)
  await page.click('#sdr-bands button:has-text("20")');
  await page.click('#sdr-bands button:has-text("15")');
  check('two quick band jumps do not end the receiver', await until(page, () => document.getElementById('sdr-strip-dial').value === '21030,000') && await (async () => { await new Promise((r) => setTimeout(r, 1500)); const st = await sdr.state(); return !st.ended && Math.abs(st.dial_hz - 21030000) < 1; })(), JSON.stringify(await sdr.state()));
  await page.click('#sdr-bands button:has-text("40")');
  for (let i = 0; i < 60 && !(Math.abs((await sdr.state()).dial_hz - 7030000) < 1); i += 1) await new Promise((r) => setTimeout(r, 100));
  await new Promise((r) => setTimeout(r, 800));

  // a click on the waterfall sets the dial: the signal under it lands on 600 Hz
  await page.evaluate(() => window.__cwTest.tuneRadio(1200));
  check('"Tune radio here" sets the dial of the receiver (dial + 1200 - 600 Hz)', await until(page, () => document.getElementById('sdr-dial').value === '7030,600'), await page.inputValue('#sdr-dial'));
  check('the bridge has the new dial', Math.abs((await sdr.state()).dial_hz - 7030600) < 1, JSON.stringify(await sdr.state()));
  check('the bar shows the new dial', await until(page, () => document.getElementById('status-input').textContent.includes('7030.600')), await page.textContent('#status-input'));
  const moved = await page.evaluate(() => window.__cwTest.axisLabels());
  check('and the axis follows it', moved.every((l) => Math.abs(Number(l) - 7031.1) < 4) && JSON.stringify(moved) !== JSON.stringify(labels), JSON.stringify(moved));

  // the dial typed
  await openSettings(page, 'audio');
  check('the switch and the address are locked while the SDR runs', (await page.isDisabled('#sdr-use')) && (await page.isDisabled('#sdr-bridge')) && !(await page.isDisabled('#sdr-dial')));
  await page.fill('#sdr-dial', '7.04 MHz');
  await page.dispatchEvent('#sdr-dial', 'change');
  check('a dial typed with a unit reaches the receiver', (await (async () => { for (let i = 0; i < 50; i += 1) { if (Math.abs((await sdr.state()).dial_hz - 7040000) < 1) return true; await new Promise((r) => setTimeout(r, 100)); } return false; })()));
  await page.fill('#sdr-dial', 'abc');
  await page.dispatchEvent('#sdr-dial', 'change');
  check('text that is no frequency is refused in the status line and the receiver stays', (await page.textContent('#status-state')).includes('7030') && Math.abs((await sdr.state()).dial_hz - 7040000) < 1);
  await closeSettings(page);
  await page.fill('#sdr-strip-dial', 'abc');
  await page.press('#sdr-strip-dial', 'Enter');
  check('a refused frequency is said next to the field and the field gets the dial back', await until(page, () => document.getElementById('sdr-strip-note').textContent.length > 0 && document.getElementById('sdr-strip-dial').value === '7040,000'), `${await page.textContent('#sdr-strip-note')} / ${await page.inputValue('#sdr-strip-dial')}`);
  await page.fill('#sdr-strip-dial', '7.041');
  await page.press('#sdr-strip-dial', 'Enter');
  check('Enter takes the frequency, the note goes and the field gives the keys back', await bridgeDial(7041000) && (await page.textContent('#sdr-strip-note')) === '' && !(await page.evaluate(() => document.activeElement && document.activeElement.id === 'sdr-strip-dial')));
  await page.keyboard.press('PageDown');
  check('so PgDn tunes at once', await bridgeDial(7040000));

  // a change the receiver refuses (the simulator receives up to 30 MHz)
  await page.fill('#sdr-strip-dial', '50 MHz');
  await page.press('#sdr-strip-dial', 'Enter');
  check('a frequency the receiver refuses is said in the strip with the frequency asked for and the reason', await until(page, () => /50000,000 kHz: .*out of range/.test(document.getElementById('sdr-strip-refused').textContent)), await page.textContent('#sdr-strip-refused'));
  check('and both fields show the frequency that is received', (await page.inputValue('#sdr-strip-dial')) === '7040,000' && (await page.inputValue('#sdr-dial')) === '7040,000' && Math.abs((await sdr.state()).dial_hz - 7040000) < 1, `${await page.inputValue('#sdr-strip-dial')} ${await page.inputValue('#sdr-dial')} ${JSON.stringify(await sdr.state())}`);
  const tone = await page.inputValue('#freq-input');
  await page.evaluate(() => window.__cwTest.tuneRadio(600 + 43e6)); // a click that would need 50.04 MHz
  await new Promise((r) => setTimeout(r, 700));
  check('a refused click moves neither the dial nor the tones', Math.abs((await sdr.state()).dial_hz - 7040000) < 1 && (await page.inputValue('#freq-input')) === tone, `${tone} ${await page.inputValue('#freq-input')}`);
  if (process.env.SHOT_DIR) await page.screenshot({ path: path.join(process.env.SHOT_DIR, 'web-strip.png') });
  await openSettings(page, 'audio');
  check('the tab says it too', (await page.textContent('#sdr-refused')).includes('out of range'), await page.textContent('#sdr-refused'));
  if (process.env.SHOT_DIR) await page.screenshot({ path: path.join(process.env.SHOT_DIR, 'web-tab.png') });
  // another gain in force than asked for, and a refused AGC: the bridge's answers are made up here (the simulator takes everything)
  await page.route('**/api/sdr/set', (r) => (JSON.parse(r.request().postData()).agc === undefined ? r.fulfill({ status: 200, json: { ok: true, gain_db: 20, agc: false }, headers: { 'Access-Control-Allow-Origin': origin } }) : r.fulfill({ status: 409, json: { error: 'no automatic gain' }, headers: { 'Access-Control-Allow-Origin': origin } })));
  await page.route('**/api/sdr/state', async (r) => { const a = await r.fetch(); r.fulfill({ response: a, json: { ...(await a.json()), gain_db: 20, agc: false } }); });
  await page.focus('#sdr-gain');
  await page.fill('#sdr-gain', '55');
  await page.dispatchEvent('#sdr-gain', 'change');
  check('the slider goes to the gain in force and the words of the refusal are gone', await until(page, () => document.getElementById('sdr-gain').value === '20' && document.getElementById('sdr-refused').textContent === ''), await page.inputValue('#sdr-gain'));
  await page.focus('#sdr-agc');
  await page.click('#sdr-agc');
  check('a refused AGC is said and its box is off again', await until(page, () => document.getElementById('sdr-refused').textContent.includes('no automatic gain') && !document.getElementById('sdr-agc').checked), await page.textContent('#sdr-refused'));
  await page.unrouteAll({ behavior: 'wait' }); // an answer on its way must not meet a route that is gone
  await closeSettings(page);
  await page.click('#sdr-plus');
  check('the next change that works takes the words away', await bridgeDial(7041000) && await until(page, () => document.getElementById('sdr-strip-refused').textContent === ''));
  // Start with a frequency the receiver refuses: it is there, so it is received where it is, and the reason is said
  await page.click('#run-btn');
  await until(page, () => document.getElementById('status-input').textContent === '');
  await until(page, () => !window.__cw.sdrRun); // the run is really over: a frequency typed before that goes to the receiver at once
  await openSettings(page, 'audio');
  await page.fill('#sdr-dial', '50 MHz');
  await page.dispatchEvent('#sdr-dial', 'change');
  await closeSettings(page);
  await page.click('#run-btn');
  check('Start with a refused frequency receives where the receiver is and says why', await until(page, () => document.getElementById('sdr-strip-dial').value === '7041,000' && document.getElementById('sdr-strip-refused').textContent.includes('out of range')) && (await page.isHidden('#error-banner')), await page.textContent('#sdr-strip-refused'));
  check('and the field of the tab has that frequency', await until(page, () => document.getElementById('sdr-dial').value === '7041,000'), await page.inputValue('#sdr-dial'));
  await page.click('#run-btn');
  await until(page, () => document.getElementById('status-input').textContent === '');
  await page.click('#run-btn');
  check('the next Start does not repeat the old refusal', await until(page, () => document.getElementById('sdr-strip-dial').value === '7041,000' && document.getElementById('status-input').textContent.includes('7041')) && (await page.textContent('#sdr-strip-refused')) === '' && (await page.textContent('#sdr-refused')) === '');

  await page.click('#run-btn');
  check('Stop ends the run', await until(page, () => document.getElementById('status-input').textContent === ''));
  check('the page has no errors (the one 404 is the probe of its own server, which has no SDR; the 409s are the four refusals)', page.errors.filter((e) => !/409/.test(e)).length === 1 && page.errors.filter((e) => /409/.test(e)).length === 4 && /404/.test(page.errors.find((e) => !/409/.test(e))), JSON.stringify(page.errors));

  // refusals
  await openSettings(page, 'audio');
  await page.fill('#sdr-bridge', plain.url);
  await page.dispatchEvent('#sdr-bridge', 'change');
  check('a bridge without --sdr says so', await until(page, () => document.getElementById('sdr-status').textContent.includes('--sdr')), await page.textContent('#sdr-status'));
  await closeSettings(page);
  await page.click('#run-btn');
  check('Start on it is refused with the same words and the page stays idle', await until(page, () => !document.getElementById('error-banner').hidden && document.getElementById('error-banner').textContent.includes('--sdr')) && (await page.textContent('#run-btn')) === 'Start', await page.textContent('#error-banner'));
  await openSettings(page, 'audio');
  await page.fill('#sdr-bridge', 'http://127.0.0.1:9');
  await page.dispatchEvent('#sdr-bridge', 'change');
  check('a bridge that is not there says so', await until(page, () => document.getElementById('sdr-status').textContent.includes('cw-cli bridge --sdr')), await page.textContent('#sdr-status'));
  // T58.3: an address without http:// is completed (it was asked of the page's own server and answered with a false "this bridge has no SDR")
  await page.fill('#sdr-bridge', sdr.url.replace('http://', ''));
  await page.dispatchEvent('#sdr-bridge', 'change');
  check('an address without http:// finds the bridge and is completed in the field', (await until(page, () => /^SDR Pokaz \(symulowany odbiornik\) · /.test(document.getElementById('sdr-status').textContent))) && (await page.inputValue('#sdr-bridge')) === sdr.url, `${await page.textContent('#sdr-status')} | ${await page.inputValue('#sdr-bridge')}`);
  // T44.38: the helper behind the bridge does not work: said in the language of the page with what helps, the technical words in brackets
  await page.route('**/api/sdr/state', async (r) => { const a = await r.fetch(); r.fulfill({ response: a, json: { ...(await a.json()), ended: true, link: 'ended', error: 'helper: end of stream' } }); });
  check('a fault of the helper is said in the language of the page', await until(page, () => /Pomocnik SDR nie działa\. .*SDR\.md \(end of stream\)$/.test(document.getElementById('sdr-status').textContent)), await page.textContent('#sdr-status'));
  await page.unrouteAll({ behavior: 'wait' });
  // T44.45: lost sound is said in seconds, the frames in the tooltip; holes that come often add the sentence, under the bar while the SDR is received
  let lost = 0;
  await page.route('**/api/sdr/state', async (r) => { const a = await r.fetch(); lost += 1; r.fulfill({ response: a, json: { ...(await a.json()), lost_frames: 501120, holes: lost, audio_end: 8000 * 3 * lost } }); });
  check('the status says the lost sound in seconds, not in frames', await until(page, () => document.getElementById('sdr-status').textContent.includes('utracony dźwięk: 5,2 s') && document.getElementById('sdr-status').title === 'utracone ramki: 501120'), await page.textContent('#sdr-status'));
  check('holes that come often say that callsigns are missing', await until(page, () => document.getElementById('sdr-status').textContent.includes('część znaków nie trafia na listę'), null, 20000), await page.textContent('#sdr-status'));
  await closeSettings(page);
  await page.click('#run-btn');
  check('the strip under the bar says both', await until(page, () => document.getElementById('sdr-strip-lost').textContent === 'utracony dźwięk: 5,2 s' && document.getElementById('sdr-strip-lost').title === 'utracone ramki: 501120' && document.getElementById('sdr-strip-lossy').textContent === 'odbiornik gubi dźwięk, więc część znaków nie trafia na listę', null, 20000), `${await page.textContent('#sdr-strip-lost')} | ${await page.textContent('#sdr-strip-lossy')}`);
  await page.click('#run-btn');
  await openSettings(page, 'audio');
  await page.unrouteAll({ behavior: 'wait' });
  await page.uncheck('#sdr-use');
  check('the switch off hides the fields and the status', !(await page.isVisible('#sdr-dial')) && (await page.textContent('#sdr-status')) === '');
  await page.context().close();

  // T44.38: the states of a real receiver, which the bridge has instead of its Demo: `now` says what the page is told
  const real = await t.open({ width: 1366, height: 768 });
  let now = { link: 'connecting', audio_end: 0, error: '' };
  await real.route('**/api/sdr/state', async (r) => { if (!r.request().url().startsWith(sdr.url)) return r.continue(); const a = await r.fetch(); return r.fulfill({ response: a, json: { ...(await a.json()), name: 'SDR', ...now } }); });
  await openSettings(real, 'audio');
  await real.check('#sdr-use');
  await real.fill('#sdr-bridge', sdr.url);
  await real.dispatchEvent('#sdr-bridge', 'change');
  await until(real, () => /^SDR SDR · /.test(document.getElementById('sdr-status').textContent));
  await closeSettings(real);
  const words = () => real.evaluate(() => ({ run: document.getElementById('run-btn').textContent, rx: document.getElementById('status-rx').textContent, empty: document.getElementById('decoded-text').dataset.placeholder, radar: document.getElementById('radar-none').textContent, level: document.getElementById('status-level').textContent, error: document.getElementById('error-banner').hidden ? '' : document.getElementById('error-banner').firstChild.textContent }));
  const opens = () => until(real, () => /łączenie/.test(document.getElementById('status-rx').textContent) && document.getElementById('run-btn').textContent === 'Stop');
  await real.click('#run-btn');
  check('Start waits for the receiver the bridge is opening and says so', await opens(), JSON.stringify(await words()));
  const w1 = await words();
  check('nothing asks for a Start meanwhile', /^Otwieram odbiornik SDR/.test(w1.empty) && w1.radar === 'łączenie' && w1.error === '', JSON.stringify(w1));
  await real.click('#run-btn');
  check('Stop gives that up without a word', await until(real, () => document.getElementById('run-btn').textContent === 'Start') && (await words()).error === '' && /Naciśnij Start/.test((await words()).radar), JSON.stringify(await words()));
  await real.click('#run-btn');
  await opens();
  now = { link: 'reconnecting', audio_end: 0, error: 'the receiver is in use' };
  check('a receiver that did not open begins no session: the banner says why', await until(real, () => !document.getElementById('error-banner').hidden && document.getElementById('run-btn').textContent === 'Start'), JSON.stringify(await words()));
  const w2 = await words();
  check('the banner has the words of the driver and no name of the decoder', w2.error === 'Odbiornik SDR nie dał się otworzyć. Czy używa go inny program? (the receiver is in use)', w2.error);
  now = { link: 'running' };
  await real.click('#run-btn');
  await until(real, () => /poziom/.test(document.getElementById('status-level').textContent), null, 20000);
  check('the receiver runs: the level has its word', /poziom/.test((await words()).level), JSON.stringify(await words()));
  now = { link: 'reconnecting' };
  check('a lost receiver is said in place of the reception and its level', await until(real, () => /urządzenie utracone/.test(document.getElementById('status-rx').textContent) && document.getElementById('status-level').textContent === ''), JSON.stringify(await words()));
  const meter = () => real.evaluate(() => ({ lit: document.querySelectorAll('#level-meter .on, #level-meter .hot').length, db: document.getElementById('level-db').textContent }));
  check('and its level meter is dark: the last level is old', await until(real, () => document.querySelectorAll('#level-meter .on, #level-meter .hot').length === 0 && document.getElementById('level-db').textContent === '-- dBFS'), JSON.stringify(await meter()));
  now = { link: 'running' };
  check('the receiver is back: so is its level', await until(real, () => document.querySelectorAll('#level-meter .on, #level-meter .hot').length > 0 && /poziom/.test(document.getElementById('status-level').textContent)), JSON.stringify([await meter(), await words()]));
  now = { link: 'ended', ended: true, error: 'the driver has ended' };
  check('what ended the receiver is not an error of the decoder', await until(real, () => document.getElementById('error-banner').firstChild?.textContent === 'the driver has ended'), JSON.stringify(await words()));
  await until(real, () => document.getElementById('run-btn').textContent === 'Start');
  await real.unrouteAll({ behavior: 'wait' });
  await real.context().close();

  // T67.19: the stations of the Demo send texts that are read; they are not on the air, so none of them is a spot
  const demo = await t.open({ width: 1200, height: 700, storage: { mycall: 'SP0XXX' } });
  await openSettings(demo, 'audio');
  await demo.check('#sdr-use');
  await demo.fill('#sdr-bridge', both.url);
  await demo.dispatchEvent('#sdr-bridge', 'change');
  await until(demo, () => /^SDR Pokaz \(symulowany odbiornik\) · /.test(document.getElementById('sdr-status').textContent));
  await closeSettings(demo);
  await openSettings(demo, 'rig');
  await demo.check('#spots-enable');
  await demo.fill('#rig-bridge', both.url);
  await demo.dispatchEvent('#rig-bridge', 'change');
  await closeSettings(demo);
  await demo.fill('#freq-input', '700');
  await demo.dispatchEvent('#freq-input', 'change');
  await demo.click('#run-btn');
  check('the Demo sends a text: the callsign of its station is read', await until(demo, () => document.getElementById('decoded-text').textContent.includes('DL1ABC'), null, 60000), await demo.textContent('#decoded-text'));
  // the QRG is the signal that is decoded (the tone of 700 Hz above the dial), as in the strip (T67.33b)
  const qrg = () => demo.textContent('#rig-status');
  check('the QRG is the dial and the decoded tone', (await qrg()) === 'QRG 7030.7 kHz SDR' && (await demo.textContent('#sdr-strip-rf')).includes('7030,700'), `${await qrg()} / ${await demo.textContent('#sdr-strip-rf')}`);
  await demo.fill('#freq-input', '900');
  await demo.dispatchEvent('#freq-input', 'change');
  check('and it follows the tone', await until(demo, () => document.getElementById('rig-status').textContent === 'QRG 7030.9 kHz SDR'), await qrg());
  await demo.fill('#freq-input', '700');
  await demo.dispatchEvent('#freq-input', 'change');
  // with several signals the field of the tone is off: its old value (900) is nobody's
  await demo.fill('#freq-input', '900');
  await demo.dispatchEvent('#freq-input', 'change');
  await demo.evaluate(() => document.getElementById('mode-many-btn').click());
  check('with several signals the QRG is the dial and the listening tone', await until(demo, () => document.getElementById('rig-status').textContent === 'QRG 7030.6 kHz SDR'), await qrg());
  await demo.evaluate(() => document.getElementById('mode-one-btn').click());
  await demo.fill('#freq-input', '700');
  await demo.dispatchEvent('#freq-input', 'change');
  // the name of the Demo follows the language, in the strip and in the label of the input
  const names = () => demo.evaluate(() => [document.getElementById('sdr-strip-name').textContent, document.getElementById('status-input').textContent]);
  const lang = (code) => demo.evaluate((c) => { const s = document.getElementById('lang-select'); s.value = c; s.dispatchEvent(new Event('change', { bubbles: true })); }, code);
  await lang('es'); // (its texts are loaded first)
  check('the name of the Demo is in the language of the page', await until(demo, () => document.getElementById('sdr-strip-name').textContent === 'SDR Demostración (receptor simulado)' && document.getElementById('status-input').textContent.includes('SDR Demostración 7030.000 kHz')), JSON.stringify(await names()));
  await lang('pl');
  await until(demo, () => document.getElementById('sdr-strip-name').textContent.startsWith('SDR Pokaz'));
  const spots = () => demo.textContent('#spots-status');
  const waits = 'Stacji z „Pokazu” nie ma w eterze, dlatego nie trafiają do spotów.';
  check('while the Demo is received there are no spots, and the tab says why (T67.33b)', (await spots()) === waits && (await demo.evaluate(() => window.__cwTest.spotsSent())).radio === 'null', `${await spots()} ${JSON.stringify(await demo.evaluate(() => window.__cwTest.spotsSent()))}`);
  check('and the status bar does not wait for them either', (await demo.textContent('#status-spots')) === 'Spoty: brak (Pokaz)', await demo.textContent('#status-spots'));
  // the same with a receiver of another name: the spots no longer wait for it
  await demo.route('**/api/sdr/state', async (r) => { const a = await r.fetch(); r.fulfill({ response: a, json: { ...(await a.json()), name: 'SDR' } }); });
  check('with a real receiver they do not', await until(demo, (w) => document.getElementById('spots-status').textContent !== w, waits), await spots());
  await demo.unrouteAll({ behavior: 'wait' }); // the state is asked for twice a second: an answer on its way must not meet a closed page
  await demo.click('#run-btn');
  check('the page of the Demo has no errors (a 404 is the probe of its own server, which has no bridge)', demo.errors.every((e) => /404/.test(e)), JSON.stringify(demo.errors));
  await demo.context().close();

  // T44.41: the receiver is taken by another program when the bridge starts (its helper refuses twice) and free after that: a Start on the page asks for
  // one new try, without a new start of the bridge
  const SIM = path.join(path.dirname(BIN), 'cw-sdr-sim');
  if (process.platform === 'win32' || !fs.existsSync(SIM)) {
    console.log('SKIP a receiver that is tried again: no cw-sdr-sim next to cw-cli (cargo build --release -p cw-sdr --bin cw-sdr-sim), or Windows');
  } else {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cw-sdr-again-'));
    fs.writeFileSync(path.join(dir, 'helper.sh'), `cd '${dir}'; echo start >> log; if [ $(grep -c start log) -le 2 ]; then '${SIM}' --refuse; else '${SIM}' --realtime; fi; echo end >> log`);
    const helpers = () => fs.readFileSync(path.join(dir, 'log'), 'utf8').trim().replaceAll('\n', ' ');
    const taken = await bridge(['--sdr', '--sdr-device', `helper:sh ${dir}/helper.sh`]);
    try {
      for (let i = 0; i < 100 && !(await taken.state()).error; i += 1) await new Promise((r) => setTimeout(r, 100));
      const again = await t.open({ width: 1200, height: 700 });
      await openSettings(again, 'audio');
      await again.check('#sdr-use');
      await again.fill('#sdr-bridge', taken.url);
      await again.dispatchEvent('#sdr-bridge', 'change');
      await until(again, () => document.getElementById('sdr-status').textContent.length > 0);
      await closeSettings(again);
      await again.waitForTimeout(2500);
      check('nobody asks: the bridge does not try by itself', helpers() === 'start end', helpers());
      const said = 'Odbiornik SDR nie dał się otworzyć. Czy używa go inny program? (refused: the receiver is in use)';
      const banner = () => again.evaluate(() => (document.getElementById('error-banner').hidden ? '' : document.getElementById('error-banner').firstChild?.textContent));
      await again.click('#run-btn');
      check('a Start asks for one new try; a new refusal is said with its reason', await until(again, (w) => !document.getElementById('error-banner').hidden && document.getElementById('error-banner').firstChild?.textContent === w && document.getElementById('run-btn').textContent === 'Start', said), await banner());
      const card = await again.evaluate(() => document.getElementById('sdr-status').textContent);
      check('the card says why as well, not that the receiver was lost', card === said, card);
      check('it was one try, and its helper began after the first had ended', helpers().startsWith('start end start') && helpers().split('start').length === 3, helpers());
      await again.click('#run-btn');
      check('the next Start receives, and the banner is gone', await until(again, () => document.getElementById('run-btn').textContent !== 'Start' && (window.__cwTest.waterfallInfo()?.rows ?? 0) > 5, null, 30000) && (await banner()) === '', `${await banner()} ${JSON.stringify(await taken.state())}`);
      check('by a third helper', helpers() === 'start end start end start', helpers());
      // a second tab, a Stop and a reload leave the receiver that works alone
      const second = await t.open({ width: 1200, height: 700 });
      await openSettings(second, 'audio');
      await second.check('#sdr-use');
      await second.fill('#sdr-bridge', taken.url);
      await second.dispatchEvent('#sdr-bridge', 'change');
      await until(second, () => document.getElementById('sdr-status').textContent.length > 0);
      await closeSettings(second);
      await second.click('#run-btn');
      check('a second tab receives too', await until(second, () => (window.__cwTest.waterfallInfo()?.rows ?? 0) > 5, null, 30000));
      const end = (await taken.state()).audio_end;
      await again.click('#run-btn');
      await again.reload();
      await again.waitForTimeout(1000);
      await again.click('#run-btn');
      check('and so does the first one after a reload', await until(again, () => (window.__cwTest.waterfallInfo()?.rows ?? 0) > 5, null, 30000));
      check('the receiver that works was left alone', helpers() === 'start end start end start' && (await taken.state()).audio_end > end, `${helpers()} ${JSON.stringify(await taken.state())}`);
      check('the pages have no errors (a 404 is the probe of their own server)', [...again.errors, ...second.errors].every((e) => /404/.test(e)), JSON.stringify([again.errors, second.errors]));
      await second.context().close();
      await again.context().close();
    } finally {
      await taken.close();
      for (let i = 0; i < 50 && !helpers().endsWith('end'); i += 1) await new Promise((r) => setTimeout(r, 100)); // (the helper ends after its bridge)
      fs.rmSync(dir, { recursive: true, force: true });
    }

    // the cable falls out while the page receives (its helper ends) and is back at the second try: the page says so meanwhile and goes on by itself
    const dir2 = fs.mkdtempSync(path.join(os.tmpdir(), 'cw-sdr-cable-'));
    fs.writeFileSync(path.join(dir2, 'helper.sh'), `cd '${dir2}'; echo start >> log; case $(grep -c start log) in 1) exec 3<&0; '${SIM}' --realtime <&3 & p=$!; while kill -0 $p 2>/dev/null && [ ! -e out ]; do sleep 0.1; done; kill $p;; 2) ;; *) '${SIM}' --realtime;; esac; echo end >> log`);
    const cable = await bridge(['--sdr', '--sdr-device', `helper:sh ${dir2}/helper.sh`]);
    try {
      const p = await t.open({ width: 1200, height: 700 });
      await openSettings(p, 'audio');
      await p.check('#sdr-use');
      await p.fill('#sdr-bridge', cable.url);
      await p.dispatchEvent('#sdr-bridge', 'change');
      await until(p, () => document.getElementById('sdr-status').textContent.length > 0);
      await closeSettings(p);
      await p.click('#run-btn');
      check('the receiver is received', await until(p, () => (window.__cwTest.waterfallInfo()?.rows ?? 0) > 5, null, 30000), JSON.stringify(await cable.state()));
      fs.writeFileSync(path.join(dir2, 'out'), '');
      check('the cable is out: the page says that the receiver is lost and opened again', await until(p, () => document.getElementById('status-rx').textContent.includes('urządzenie utracone, otwieram ponownie'), null, 20000), await p.textContent('#status-rx'));
      const end = (await cable.state()).audio_end;
      check('the cable is back: the reception goes on by itself', await until(p, () => !document.getElementById('status-rx').textContent.includes('utracone') && !document.getElementById('status-rx').textContent.includes('łączenie'), null, 40000) && (await p.textContent('#run-btn')) !== 'Start' && (await cable.state()).link === 'running' && (await cable.state()).audio_end > end, `${await p.textContent('#status-rx')} ${JSON.stringify(await cable.state())}`);
      await p.context().close();
    } finally {
      await cable.close();
      await new Promise((r) => setTimeout(r, 1000)); // (the helper ends after its bridge)
      fs.rmSync(dir2, { recursive: true, force: true });
    }
  }
} finally {
  await sdr.close();
  await plain.close();
  await both.close();
}
await t.finish();
