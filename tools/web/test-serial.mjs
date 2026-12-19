// T13.9: Web Serial in the page, with a stand-in for navigator.serial (headless Chromium has no
// serial port chooser). Real decoding of the fake audio device; the bytes are read from the stand-in.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { startServer } from './serve.mjs';
import { keyedTone, wavBuffer } from './lib.mjs';
import { setMode, openSettings, closeSettings, choose } from './ui.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'cw-serial-'));
const wav = path.join(tmp, 'cq-test.wav');
fs.writeFileSync(wav, wavBuffer(keyedTone(['CQ', 'TEST'], { leadS: 3, tailS: 4 }), 48000));
const server = await startServer({ root: path.join(root, 'web') });
const browser = await chromium.launch({
  args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', `--use-file-for-fake-audio-capture=${wav}%noloop`],
});

const MOCK = () => {
  class MockPort extends EventTarget {
    constructor() {
      super();
      this.opts = null;
      this.readableTouched = false;
      this.closedCount = 0;
    }
    get readable() {
      this.readableTouched = true;
      return null;
    }
    get writable() {
      return this.stream;
    }
    async open(opts) {
      this.opts = opts;
      this.stream = new WritableStream({
        write: (chunk) => {
          if (window.__serialFail) throw new Error('mock write failure');
          window.__serialWrites.push(...chunk);
        },
      });
    }
    async close() {
      this.closedCount++;
    }
    async forget() {
      window.__forgotten++;
    }
  }
  window.__forgotten = 0;
  window.SerialPort = class {
    async forget() {}
  };
  const port = new MockPort();
  window.__mockPort = port;
  window.__serialWrites = [];
  window.__requestPortCalls = 0;
  window.__serialFail = false;
  Object.defineProperty(navigator, 'serial', {
    configurable: true,
    value: {
      requestPort: async () => {
        window.__requestPortCalls++;
        return port;
      },
      getPorts: async () => window.__granted || [],
      addEventListener() {},
      removeEventListener() {},
    },
  });
};
const written = (page) => page.evaluate(() => new TextDecoder('latin1').decode(new Uint8Array(window.__serialWrites)));

try {
  // ---- without Web Serial ----
  {
    const ctx = await browser.newContext();
    await ctx.addInitScript(() => Object.defineProperty(navigator, 'serial', { configurable: true, value: undefined }));
    const page = await ctx.newPage();
    await page.addInitScript(() => {
      try {
        localStorage.setItem('cw.setup', '1'); // no first-run tutorial in front of the page
      } catch {}
    });
    await page.goto(server.url);
    await openSettings(page, 'text');
    await choose(page, '#lang-select', 'en');
    await openSettings(page, 'n1mm');
    check('no Web Serial: message shown', await page.isVisible('#tnc-unsupported'));
    check('no Web Serial: message text', (await page.textContent('#tnc-unsupported')).includes('Web Serial'));
    check('no Web Serial: buttons disabled', (await page.isDisabled('#tnc-connect-btn')) && (await page.isDisabled('#tnc-test-btn')));
    await ctx.close();
  }

  // ---- a port that refuses every write while the text is decoded ----
  {
    const ctx = await browser.newContext();
    await ctx.addInitScript(MOCK);
    const page = await ctx.newPage();
    await page.addInitScript(() => {
      try {
        localStorage.setItem('cw.setup', '1'); // no first-run tutorial in front of the page
      } catch {}
    });
    await page.goto(server.url);
    await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    await openSettings(page, 'n1mm');
    await page.click('#tnc-connect-btn');
    await page.waitForFunction(() => window.__cw.tnc.state === 'open');
    await page.evaluate(() => (window.__serialFail = true));
    await closeSettings(page);
    await setMode(page, 'single');
    await page.click('#run-btn');
    await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
    await page.waitForFunction(() => document.getElementById('decoded-text').textContent.includes('CQ TEST'), null, { timeout: 25000 });
    check('text is decoded although every write fails', true);
    check('the port is in the error state', (await page.evaluate(() => window.__cw.tnc.state)) === 'error');
    check('nothing reached the port', (await page.evaluate(() => window.__serialWrites.length)) === 0);
    check('the page is still running', (await page.evaluate(() => window.__cw.state)) === 'running');
    await ctx.close();
  }

  // ---- with the stand-in ----
  const ctx = await browser.newContext();
  await ctx.addInitScript(MOCK);
  const page = await ctx.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.addInitScript(() => {
    try {
      localStorage.setItem('cw.setup', '1'); // no first-run tutorial in front of the page
    } catch {}
  });
  await page.goto(server.url);
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await openSettings(page, 'n1mm');
  check('Web Serial detected: no warning', await page.isHidden('#tnc-unsupported'));
  check('test and disconnect disabled before connecting', (await page.isDisabled('#tnc-test-btn')) && (await page.isDisabled('#tnc-disconnect-btn')));

  check('T12.7: the forget button is enabled when the browser has forget()', await page.isEnabled('#tnc-forget-btn'));
  await page.evaluate(() => (window.__granted = [{ forget: async () => window.__forgotten++ }]));
  await page.click('#tnc-forget-btn');
  check('T12.7: the button forgets the granted ports and says how many', (await page.textContent('#tnc-forget-result')).includes('1'), await page.textContent('#tnc-forget-result'));
  await page.evaluate(() => (window.__granted = []));
  check('M6: before a port is chosen the status bar says nothing about the TNC', (await page.textContent('#status-tnc')) === '');
  await page.click('#tnc-connect-btn');
  await page.waitForFunction(() => window.__cw.tnc.state === 'open');
  check('M6: once it is chosen the status bar names its state', (await page.textContent('#status-tnc')) === '● TNC', await page.textContent('#status-tnc'));
  const opts = await page.evaluate(() => window.__mockPort.opts);
  check('open() gets the five parameters', JSON.stringify(opts) === JSON.stringify({ baudRate: 9600, dataBits: 8, stopBits: 1, parity: 'none', flowControl: 'none' }), JSON.stringify(opts));
  check('requestPort called once, from the click', (await page.evaluate(() => window.__requestPortCalls)) === 1);

  await page.click('#tnc-test-btn');
  await page.waitForFunction(() => window.__serialWrites.length >= 19);
  check('test button writes the test line', (await written(page)) === 'CQ TEST DE TEST K\r\n', JSON.stringify(await written(page)));
  await page.evaluate(() => (window.__serialWrites.length = 0));

  // decode the fake audio: the bytes must be the text and a CRLF
  await closeSettings(page);
  await setMode(page, 'single');
  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  await page.waitForFunction(() => document.getElementById('decoded-text').textContent.includes('CQ TEST'), null, { timeout: 25000 });
  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
  await page.waitForTimeout(200);
  const bytes = await written(page);
  check('the port got the decoded text and CRLF, nothing else', bytes === 'CQ TEST\r\n', JSON.stringify(bytes));
  check('nothing was read from the port', !(await page.evaluate(() => window.__mockPort.readableTouched)));

  // a rejected write: reported, paused, decoding goes on
  await page.evaluate(() => {
    window.__serialFail = true;
    window.__serialWrites.length = 0;
  });
  await openSettings(page, 'n1mm');
  await page.click('#tnc-test-btn');
  await page.waitForFunction(() => window.__cw.tnc.state === 'error');
  const banner = await page.textContent('#error-banner');
  check('a rejected write is shown', banner.includes('mock write failure'), banner);
  check('TNC state shows the error', (await page.textContent('#tnc-status')).includes('mock write failure') || (await page.textContent('#tnc-status')).length > 0);

  // reconnect, then the device goes away
  await page.evaluate(() => (window.__serialFail = false));
  await page.click('#tnc-disconnect-btn');
  await page.waitForFunction(() => window.__cw.tnc.state === 'closed');
  await page.click('#tnc-connect-btn');
  await page.waitForFunction(() => window.__cw.tnc.state === 'open');
  // W1 UX: the other side (N1MM) not open yet is the normal order: a waiting state in the status bar and the tab, not an error banner
  const waitingState = () =>
    page.evaluate(() => ({
      bannerHidden: document.getElementById('error-banner').hidden,
      tab: document.getElementById('tnc-status').textContent,
      tabClass: document.getElementById('tnc-status').className,
      bar: document.getElementById('status-tnc').textContent,
      barClass: document.getElementById('status-tnc').className,
      note: document.getElementById('tnc-wait-note').hidden ? '' : document.getElementById('tnc-wait-note').textContent,
    }));
  await page.evaluate(() => {
    window.__cw.tnc.stalled = true;
    window.__cw.tnc.onState({ state: 'open', kind: 'stalled' });
  });
  let b = await waitingState();
  check('the stalled port is a waiting state, not an error banner', b.bannerHidden && b.tabClass === 'waiting' && b.barClass === 'tnc-waiting' && b.bar.startsWith('◐') && b.note.length > 20, JSON.stringify(b));
  check('the tab does not say "port open" while the write hangs', !/open|otwarty/.test(b.tab), b.tab);
  await page.evaluate(() => {
    window.__cw.tnc.stalled = false;
    window.__cw.tnc.onState({ state: 'open', kind: 'resumed' });
  });
  b = await waitingState();
  check('the waiting state ends with the port taking text again', b.tabClass === 'open' && b.note === '' && b.barClass === 'tnc-open', JSON.stringify(b));
  await page.evaluate(() => {
    window.__cw.tnc.stalled = true;
    window.__cw.tnc.onState({ state: 'open', kind: 'stalled' });
  });
  await openSettings(page, 'n1mm');
  await page.click('#tnc-disconnect-btn');
  await page.waitForFunction(() => window.__cw.tnc.state === 'closed');
  check('T12.7: Disconnect forgets the port', (await page.evaluate(() => window.__forgotten)) >= 2);
  b = await waitingState();
  check('Disconnect ends the waiting state', b.bannerHidden && b.note === '' && b.tabClass === 'closed', JSON.stringify(b));
  // W5 UX: the warning about the lost text names the sum and goes away with the gap
  await page.evaluate(() => window.__cw.tnc.onDropped(3000));
  const warn = await page.evaluate(() => ({ hidden: document.getElementById('warning-banner').hidden, text: document.getElementById('warning-banner').textContent }));
  check('the overflow warning is shown with the count', !warn.hidden && warn.text.includes('3000'), JSON.stringify(warn));
  await page.evaluate(() => window.__cw.tnc.onDropped(0));
  check('the overflow warning goes away when the gap is over', await page.isHidden('#warning-banner'));
  // D3: the banner has a close button
  await closeSettings(page); // the settings dialog is modal and would cover the banner
  await page.evaluate(() => window.__cw.tnc.onState({ state: 'closed', kind: 'lost', error: '' }));
  check('the error banner has a close button', await page.isVisible('#error-banner .banner-close'));
  await page.click('#error-banner .banner-close');
  check('the close button puts the banner away', await page.isHidden('#error-banner'));
  await openSettings(page, 'n1mm');
  // W6 UX: the forget button explains itself and says what it did, also when there was nothing to forget
  check('the forget button has a hint', (await page.textContent('#tnc-forget-hint')).length > 20);
  await page.click('#tnc-forget-btn');
  check('nothing to forget is said so', (await page.textContent('#tnc-forget-result')).length > 5 && !/\d/.test(await page.textContent('#tnc-forget-result')), await page.textContent('#tnc-forget-result'));
  // D4: in the many-signal mode the tab says that nothing is sent
  check('the single-signal note is hidden in the single mode', await page.isHidden('#tnc-single-only'));
  await page.click('#tnc-connect-btn');
  await page.waitForFunction(() => window.__cw.tnc.state === 'open');
  // W3 UX: after a write error (N1MM closed its port) Connect is enabled: it asks for the port again
  await page.evaluate(() => (window.__serialFail = true));
  await page.click('#tnc-test-btn');
  await page.waitForFunction(() => window.__cw.tnc.state === 'error');
  check('Connect is enabled in the error state', await page.isEnabled('#tnc-connect-btn'));
  check('the error text says what to do', /Po\u0142\u0105cz|Connect/.test(await page.textContent('#error-banner')), await page.textContent('#error-banner'));
  await page.evaluate(() => (window.__serialFail = false));
  await page.click('#tnc-connect-btn');
  await page.waitForFunction(() => window.__cw.tnc.state === 'open');
  await page.evaluate(() => window.__mockPort.dispatchEvent(new Event('disconnect')));
  await page.waitForFunction(() => window.__cw.tnc.state === 'closed');
  await page.waitForFunction(() => !document.getElementById('error-banner').hidden);
  const lost = await page.textContent('#error-banner');
  check('a disconnect event is reported', /TNC/.test(lost), lost);
  check('the port was closed', (await page.evaluate(() => window.__mockPort.closedCount)) >= 1);
  check('no page errors', errors.length === 0, errors.join(' | '));
  await ctx.close();
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
} finally {
  await browser.close();
  await server.close();
}
console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
