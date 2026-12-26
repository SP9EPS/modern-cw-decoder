// T40.11b: the page and the radio bridge: the tab "Radio", the QRG in the status bar and on the axis, the refusals, and "Tune radio here" from the menu
// of the waterfall, against a stand-in rigctld and the page's own server with `--rig`. usage: node tools/web/test-rig-page.mjs
import net from 'node:net';
import { start } from './harness.mjs';
import { openSettings, closeSettings, choose } from './ui.mjs';

const radio = { freq: 7030123, mode: 'CW', ptt: '0', sets: [] };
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

const t = await start('rig-page', { audioFile: 'testdata/web/cq-sp9abc-8k.wav', rig: `rigctld://127.0.0.1:${rigctld.address().port}` });
const { check } = t;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = (page, fn, arg) => page.waitForFunction(fn, arg, { timeout: 10000 }).then(() => true, () => false);
try {
  const page = await t.open({ width: 1200, height: 700 });
  check('the tab Radio is there and the source is off at first', (await page.$eval('#rig-source', (e) => e.value)) === 'off' && (await page.textContent('#status-rig')) === '');
  await openSettings(page, 'rig');
  check('with the source off only the source is shown', !(await page.isVisible('#rig-bridge-field')) && !(await page.isVisible('#rig-tune')));
  await choose(page, '#rig-source', 'bridge');
  check('the bridge shows its address, the convention and the switches', (await page.isVisible('#rig-bridge')) && (await page.isVisible('#rig-display')) && (await page.isVisible('#rig-tune')) && (await page.isVisible('#rig-axis')));
  check('the QRG comes to the status bar from the bridge', await until(page, () => document.getElementById('status-rig').textContent === 'QRG 7030.1 kHz CW'), await page.textContent('#status-rig'));
  check('and to the tab', (await page.textContent('#rig-status')) === 'QRG 7030.1 kHz CW');

  // the axis in radio kHz
  const audio = await page.evaluate(() => window.__cwTest.axisLabels());
  await page.check('#rig-axis');
  const rf = await page.evaluate(() => window.__cwTest.axisLabels());
  check('the axis stays in Hz until it is asked for kHz', audio.every((l) => /Hz|^\d+$/.test(l)) && !audio.includes('7030.1'), JSON.stringify(audio));
  check('the axis in radio kHz: every label is a frequency near the QRG', rf.length > 2 && rf.every((l) => Math.abs(Number(l) - 7030.1) < 5), JSON.stringify(rf));
  await page.uncheck('#rig-axis');
  check('the audio axis is back when the switch is off', JSON.stringify(await page.evaluate(() => window.__cwTest.axisLabels())) === JSON.stringify(audio));
  await closeSettings(page);

  // tuning: refused while the setting is off
  await page.click('#waterfall', { button: 'right', position: { x: 300, y: 60 } });
  check('the menu has "Tune radio here", disabled while the setting is off', (await page.isVisible('#wf-menu-tune')) && (await page.isDisabled('#wf-menu-tune')));
  await page.keyboard.press('Escape');
  await openSettings(page, 'rig');
  await page.check('#rig-tune');
  await closeSettings(page);
  await page.click('#waterfall', { button: 'right', position: { x: 300, y: 60 } });
  check('with the setting on the item can be used', !(await page.isDisabled('#wf-menu-tune')));
  const hz = Math.round(Number(await page.$eval('#wf-menu', (e) => e.dataset.hz)));
  const before = radio.freq;
  await page.click('#wf-menu-tune');
  const want = before + (hz - 600);
  for (let i = 0; i < 80 && radio.freq !== want; i++) await sleep(100);
  check('the radio is set so that the clicked signal lands on the pitch (CW, signal display)', radio.sets.length === 1 && radio.freq === want, `${hz} ${before} -> ${radio.freq} want ${want} ${radio.sets}`);
  check('the status bar shows the new QRG', await until(page, (w) => document.getElementById('status-rig').textContent === w, `QRG ${(want / 1000).toFixed(1)} kHz CW`), await page.textContent('#status-rig'));
  const tone = Number(await page.inputValue('#freq-input'));
  check('the tuned tone followed the radio by the step', tone === Math.min(3500, Math.max(200, 600 - (hz - 600))) || tone === 600 - (hz - 600), `tone ${tone} hz ${hz}`);

  // refusals
  radio.ptt = '1';
  check('the page shows that the radio transmits', await until(page, () => document.getElementById('status-rig').textContent.includes('NADAJE')), await page.textContent('#status-rig'));
  await page.click('#waterfall', { button: 'right', position: { x: 400, y: 60 } });
  const sets = radio.sets.length;
  await page.click('#wf-menu-tune');
  check('refused while the radio transmits: nothing is sent', (await page.textContent('#status-rig')).includes('Radio nadaje') && radio.sets.length === sets, await page.textContent('#status-rig'));
  radio.ptt = '0';
  check('the radio can be tuned again after it stops', await until(page, () => !document.getElementById('status-rig').textContent.includes('NADAJE')));
  // T40.9: the decoder is told that the operator transmits only while a live capture runs and the radio's PTT is fresh and on
  radio.ptt = '1';
  await sleep(1200);
  check('PTT on, no capture running: the decoder is not told (a file has its own time)', (await page.evaluate(() => window.__cwTest.txSent())) === false);
  radio.ptt = '0';
  await page.evaluate(() => window.__cwTest.start());
  await until(page, () => document.getElementById('status-state')?.textContent.length > 0);
  radio.ptt = '1';
  check('PTT on in a live capture: the decoder is told', await until(page, () => window.__cwTest.txSent() === true));
  radio.ptt = '0';
  check('PTT off: the gate opens again', await until(page, () => window.__cwTest.txSent() === false));
  // T39.36: the dial of the radio turned by hand takes the callsign away from the tone, and brings it back
  await page.evaluate(() => { document.getElementById('freq-input').value = '600'; document.getElementById('freq-input').dispatchEvent(new Event('change')); });
  const calls = () => page.evaluate(() => Object.values(window.__cwTest.channelLabels()));
  const named = (timeout) => page.waitForFunction(() => Object.values(window.__cwTest.channelLabels()).includes('CQ SP9ABC'), null, { timeout }).then(() => true, () => false);
  const nobody = () => until(page, () => Object.keys(window.__cwTest.channelLabels()).length === 0);
  check('the station at the tone has its callsign', await named(40000), JSON.stringify(await calls()));
  radio.freq += 10;
  await sleep(1000);
  check('fine tuning with the dial: the callsign stays', JSON.stringify(await calls()) === '["CQ SP9ABC"]', JSON.stringify(await calls()));
  radio.freq += 900; // further than one hears: the callsign is known all the same
  check('the dial brings another signal to the tone: it has no callsign yet', await nobody(), JSON.stringify(await calls()));
  radio.freq -= 910;
  check('and back: the callsign is there again, before the station sends it once more', await named(3000), JSON.stringify(await calls()));
  check('the tone of the page stays where it is', (await page.inputValue('#freq-input')) === '600', await page.inputValue('#freq-input'));
  radio.ptt = '1';
  await until(page, () => window.__cwTest.txSent() === true);
  rigctld.close();
  for (const c of sockets) c.destroy();
  check('the bridge loses the radio while it transmits: the gate opens within a few seconds', await until(page, () => window.__cwTest.txSent() === false));
  await page.evaluate(() => window.__cwTest.stop());
  // (the browser logs the bridge's 502 once the radio is gone: that is the case under test, not an error of the page)
  const errors = page.errors.filter((e) => !/status of 502/.test(e));
  check('no page errors', errors.length === 0, errors.join('|'));
} catch (e) {
  console.log('FAIL exception', e);
  t.check('no exception', false, String(e));
}
await t.finish();
