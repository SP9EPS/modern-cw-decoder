// FUNC4.3: the panel "A place for CQ" on the page: the words, and a page that listens to a station 700 Hz above the tone through the fake microphone, with a
// stand-in radio on the bridge. usage: node tools/web/test-cqplace.mjs   (WEB_SHOTS_DIR=dir keeps the screenshots)
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { start } from './harness.mjs';
import { openSettings, closeSettings, choose, setMode } from './ui.mjs';
import { spanText, distanceText, nearText } from '../../web/cqplace.js';
import { tempDir } from './tmp.mjs';

// a slow keying of 1300 Hz over noise, 12 s, 16 bit, 48 kHz
const rate = 48000;
const wav = Buffer.alloc(44 + rate * 12 * 2);
wav.write('RIFF', 0); wav.writeUInt32LE(wav.length - 8, 4); wav.write('WAVEfmt ', 8);
wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22); wav.writeUInt32LE(rate, 24); wav.writeUInt32LE(rate * 2, 28); wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34);
wav.write('data', 36); wav.writeUInt32LE(rate * 12 * 2, 40);
let seed = 7;
const noise = () => ((seed = (seed * 48271) % 2147483647) / 2147483647 - 0.5) * 600;
for (let i = 0; i < rate * 12; i++) {
  const s = i / rate;
  const on = s % 0.24 < 0.18;
  wav.writeInt16LE(Math.round(noise() + (on ? 6000 * Math.sin(2 * Math.PI * 1300 * s) : 0)), 44 + 2 * i);
}
const audioFile = path.join(tempDir('cqplace-'), 'band.wav');
fs.writeFileSync(audioFile, wav);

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
      else { radio.sets.push(cmd); c.write('RPRT 0\n'); }
    }
  });
  c.on('error', () => {});
});
await new Promise((r) => rigctld.listen(0, '127.0.0.1', r));

const t = await start('cqplace', { fakeAudio: true, audioFile, rig: `rigctld://127.0.0.1:${rigctld.address().port}` });
const { check } = t;
const until = (page, fn, arg, timeout = 60000) => page.waitForFunction(fn, arg, { timeout }).then(() => true, () => false);
const tr = (key, ...a) => [key, ...a].join(' ');
const dec = (n, k) => n.toFixed(k);
check('the time is whole seconds, then whole minutes', spanText(59.9) === '59 s' && spanText(60) === '1 min' && spanText(400) === '6 min');
check('the distance is no finer than 50 Hz', distanceText(-703, dec) === '700 Hz' && distanceText(974, dec) === '950 Hz' && distanceText(976, dec) === '1.0 kHz');
check('up or down only when the sideband is known', nearText({ hz: 800, strong: true }, 1, tr, dec) === 'cq_up 800 Hz cq_strong' && nearText({ hz: 800, strong: false }, -1, tr, dec) === 'cq_down 800 Hz cq_weak' && nearText({ hz: -800, strong: false }, null, tr, dec) === 'cq_beside 800 Hz cq_weak' && nearText(null, 1, tr, dec) === 'cq_no_near');
try {
  const page = await t.open({ width: 1500, height: 768, lang: 'en' });
  const text = (id) => page.textContent(`#${id}`);
  check('the button has its name, the panel is closed', (await text('cq-btn')) === 'A place for CQ' && !(await page.isVisible('#cq-panel')));
  await page.keyboard.press('q');
  check('Q opens it; without reception it says what is missing', (await page.isVisible('#cq-panel')) && (await text('cq-here')).startsWith('Start live reception') && !(await page.isVisible('#cq-near')) && (await page.getAttribute('#cq-btn', 'aria-expanded')) === 'true');
  await page.keyboard.press('Escape');
  check('Esc closes it', !(await page.isVisible('#cq-panel')) && (await page.getAttribute('#cq-btn', 'aria-expanded')) === 'false');

  await setMode(page, 'fixed');
  await page.click('#run-btn');
  await until(page, () => window.__cw.state === 'running');
  await page.click('#cq-btn');
  check('quiet at 600 Hz, a signal 700 Hz beside, no direction without a radio', await until(page, () => /^On the radio's frequency: quiet so far, for \d+ s$/.test(document.getElementById('cq-here').textContent) && document.getElementById('cq-near').textContent === 'Nearest signal: 700 Hz away, strong'), `${await text('cq-here')} | ${await text('cq-near')}`);
  await page.fill('#freq-input', '1300');
  await page.press('#freq-input', 'Enter');
  check('at the tone of the station a signal is heard', await until(page, () => document.getElementById('cq-here').textContent === "On the radio's frequency: a signal is heard"), await text('cq-here'));
  await page.fill('#freq-input', '600');
  await page.press('#freq-input', 'Enter');

  await openSettings(page, 'rig');
  await choose(page, '#rig-source', 'bridge');
  await closeSettings(page);
  check('with the radio its frequency and the direction', await until(page, () => document.getElementById('cq-here').textContent.includes('(7030.0 kHz)') && document.getElementById('cq-near').textContent === 'Nearest signal: 700 Hz up, strong'), `${await text('cq-here')} | ${await text('cq-near')}`);
  radio.mode = 'CW-R';
  check('on the other sideband it is lower', await until(page, () => document.getElementById('cq-near').textContent === 'Nearest signal: 700 Hz down, strong'), await text('cq-near'));
  await until(page, () => /quiet so far, for ([5-9]|\d\d) s/.test(document.getElementById('cq-here').textContent));
  radio.freq = 7031000;
  check('the time starts again when the radio moves', await until(page, () => /\(7031\.0 kHz\): quiet so far, for [0-3] s/.test(document.getElementById('cq-here').textContent)), await text('cq-here'));
  radio.ptt = '1';
  check('while the radio transmits the panel says that it does not listen', await until(page, () => document.getElementById('cq-here').textContent === 'The radio transmits: not listening' && document.getElementById('cq-near').hidden), await text('cq-here'));
  await page.waitForTimeout(4000);
  radio.ptt = '0';
  // (the seconds are those of the moment in which the panel listens again, not of a later question from here)
  const secs = await page.waitForFunction(() => /quiet so far, for (\d+) s/.exec(document.getElementById('cq-here').textContent)?.[1], null, { timeout: 60000 }).then((h) => h.jsonValue(), () => 99);
  check('the own transmission is no listening', Number(secs) <= 6, String(secs));
  check('the filter of the radio is named', (await text('cq-filter')).startsWith('A narrow filter'));
  radio.mode = 'PKTUSB';
  check('a mode without a known sideband has no direction', await until(page, () => document.getElementById('cq-near').textContent === 'Nearest signal: 700 Hz away, strong'), await text('cq-near'));
  await openSettings(page, 'rig');
  await choose(page, '#rig-source', 'manual');
  await page.fill('#rig-manual', '7012.5');
  await page.press('#rig-manual', 'Enter');
  await closeSettings(page);
  check('nor has a typed frequency', await until(page, () => document.getElementById('cq-here').textContent.includes('(7012.5 kHz)') && document.getElementById('cq-near').textContent === 'Nearest signal: 700 Hz away, strong'), `${await text('cq-here')} | ${await text('cq-near')}`);
  await page.setViewportSize({ width: 1366, height: 768 });
  await page.waitForTimeout(200);
  const box = await page.locator('#cq-panel').boundingBox();
  check('the panel is inside the window, under the waterfall', box.x + box.width <= 1366 && box.y + box.height <= 768 && box.y > 60, JSON.stringify(box));
  await page.shot('cqplace-1366.png');
  await page.focus('#cq-close');
  await page.keyboard.press('Enter');
  check('the close button gives the focus back', !(await page.isVisible('#cq-panel')) && (await page.evaluate(() => document.activeElement.id)) === 'cq-btn');
  await page.setViewportSize({ width: 1250, height: 700 });
  check('a narrower window has the short name', await until(page, () => document.getElementById('cq-btn').textContent === 'CQ' && document.getElementById('cq-btn').getAttribute('aria-label') === 'A place for CQ'));
  await page.setViewportSize({ width: 390, height: 780 });
  check('the smallest have the menu of the waterfall', await until(page, () => document.getElementById('cq-btn').hidden));
  await page.evaluate(() => document.getElementById('wf-menu-cq').click());
  const small = await page.locator('#cq-panel').boundingBox();
  check('and the panel fits the phone', small && small.x >= 0 && small.x + small.width <= 390 && small.y + small.height <= 780, JSON.stringify(small));
  await page.shot('cqplace-390.png');
  await page.setViewportSize({ width: 1366, height: 768 });
  await page.keyboard.press('q');
  check('the small bar has no panel: Q does nothing there', await page.evaluate(async () => {
    const open = () => !document.getElementById('cq-panel').hidden;
    const before = open();
    document.getElementById('compact-btn').click();
    await new Promise((r) => setTimeout(r, 600));
    const small = window.__cwTest.compact().mode !== 'off';
    const was = open();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'q', code: 'KeyQ', bubbles: true }));
    const same = open() === was;
    window.__cwTest.exitCompact();
    return !before && small && same;
  }));
  await page.click('button[data-ws="learn"]');
  check('the Learn area has none of it', !(await page.isVisible('#cq-panel')) && !(await page.isVisible('#cq-btn')));
  await page.keyboard.press('q');
  check('nor the key', !(await page.isVisible('#cq-panel')));
  check('the page tunes nothing', radio.sets.length === 0, radio.sets.join());
  const errors = page.errors.filter((e) => !/status of 502/.test(e));
  check('no page errors', errors.length === 0, errors.join('|'));
} catch (e) {
  console.log('FAIL exception', e);
  t.check('no exception', false, String(e));
}
rigctld.close();
for (const c of sockets) c.destroy();
await t.finish();
