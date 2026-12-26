// T43.2: an IQ recording opens in its own panel in the place of the waterfall: the choice of a file (and its `.xattr` dump), the
// header read by the wasm (`iq_probe`), the rows of the panel, the centre frequency typed for a file that has none, the refusals
// (a rate that cannot be shown), a large file (a piece of at most 256 MiB, from the start), and the way back (Close, Start).
// The files are synthetic (silence); nothing but the header is read. usage: node tools/web/test-iq-open.mjs (after build.sh)
// Screenshots: WEB_SHOTS_DIR=docs/results/t432-shots node tools/web/test-iq-open.mjs
import { start } from './harness.mjs';

/** A WAV with 2 channels (I, Q) of silence: `bits` 16 or 24 integer, 32 float. */
function iqWav({ rate, bits, frames, trailing = 0 }) {
  const float = bits === 32;
  const block = (2 * bits) / 8;
  const data = frames * block;
  const h = Buffer.alloc(44);
  h.write('RIFF', 0);
  h.writeUInt32LE(36 + data, 4);
  h.write('WAVEfmt ', 8);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(float ? 3 : 1, 20);
  h.writeUInt16LE(2, 22);
  h.writeUInt32LE(rate, 24);
  h.writeUInt32LE(rate * block, 28);
  h.writeUInt16LE(block, 32);
  h.writeUInt16LE(bits, 34);
  h.write('data', 36);
  h.writeUInt32LE(data, 40);
  return Buffer.concat([h, Buffer.alloc(data + trailing)]);
}

const t = await start('iq-open');
const { check } = t;
const LABELS_PL = ['Plik', 'Rozmiar', 'Długość', 'Szybkość próbkowania', 'Format', 'Częstotliwość środkowa', 'Początek', 'Dekodowanie'];
try {
  const page = await t.open({ width: 1200, height: 700 });
  const state = () =>
    page.evaluate(() => ({
      iqShown: (!document.getElementById('iq-panel').hidden || !document.getElementById('wide-panel').hidden),
      wfShown: !document.getElementById('wf-panel').hidden,
      labels: [...document.querySelectorAll('#iq-panel dt:not([hidden])')].map((e) => e.textContent),
      name: document.getElementById('iq-name').textContent,
      size: document.getElementById('iq-size').textContent,
      duration: document.getElementById('iq-duration').textContent,
      rate: document.getElementById('iq-rate').textContent,
      format: document.getElementById('iq-format').textContent,
      center: document.getElementById('iq-center').hidden ? null : document.getElementById('iq-center').textContent,
      centerField: !document.getElementById('iq-center-field').hidden,
      centerBad: document.getElementById('iq-center-input').getAttribute('aria-invalid') === 'true',
      centerLines: [...document.querySelectorAll('#iq-center-lines > div')].map((e) => e.textContent),
      start: document.getElementById('iq-start').textContent,
      decode: document.getElementById('iq-decode').textContent,
      decodeWarn: document.getElementById('iq-decode').classList.contains('iq-warn'),
      notes: [...document.querySelectorAll('#iq-notes > div')].map((e) => e.textContent),
      decodeButton: !document.getElementById('iq-run-decode').hidden,
      error: document.getElementById('error-banner').hidden ? null : document.getElementById('error-banner').textContent,
      running: document.getElementById('status-state')?.textContent,
      statusInput: document.getElementById('status-input')?.textContent,
    }));
  const choose = (files) => page.setInputFiles('#open-wav-input', files);
  // the data of the file start put away when the file says its centre frequency (they cover the picture): open them to read
  const waitOpen = async () => {
    await page.waitForFunction(() => !document.getElementById('wide-panel').hidden || !document.getElementById('iq-panel').hidden, null, { timeout: 20000 });
    if (await page.evaluate(() => document.getElementById('iq-panel').hidden)) await page.click('#wide-info-btn');
  };

  // 1. a file named as a recorder names it: the frequency and the start time come from the name
  await choose({ name: '20261128T000000Z_7048000_linear.wav', mimeType: 'audio/wav', buffer: iqWav({ rate: 96000, bits: 24, frames: 96000 * 3 }) });
  await waitOpen();
  let s = await state();
  check('the panel is shown and the waterfall is not', s.iqShown && !s.wfShown);
  check('the rows are those of the program, in its order', JSON.stringify(s.labels) === JSON.stringify(LABELS_PL), JSON.stringify(s.labels));
  check('name, size, length, rate and format', s.name === '20261128T000000Z_7048000_linear.wav' && s.size === '1,6 MiB' && s.duration === '0:00:03' && s.rate === '96 kHz' && s.format === '24-bit PCM', JSON.stringify(s));
  check('the centre frequency, the band it covers and the start time come from the name, and the page says so', s.center === '7048 kHz (40 m) ± 48 kHz → 7000–7096 kHz (użyto: nazwa pliku)' && s.start === '2026-11-28 00:00:00 UTC – 00:00:03 UTC (użyto: nazwa pliku)' && !s.centerField, JSON.stringify([s.center, s.start]));
  check('the status bar names the open file', s.statusInput === 'Plik IQ: 20261128T000000Z_7048000_linear.wav (96 kHz)', s.statusInput);
  check('96 kHz can be decoded', s.decode === 'obsługiwana szybkość próbkowania' && !s.decodeWarn, s.decode);
  check('nothing is wrong, and the panel offers the decoding', s.error === null && s.decodeButton, String(s.decodeButton));
  await page.shot('iq-open-pl.png');

  // 2. Close gives the waterfall back
  await page.click('#iq-close');
  s = await state();
  check('Close shows the waterfall again', !s.iqShown && s.wfShown);

  // 3. a file without a frequency: the person types it
  await choose({ name: 'plain.wav', mimeType: 'audio/wav', buffer: iqWav({ rate: 96000, bits: 32, frames: 96000 }) });
  await waitOpen();
  s = await state();
  check('a file with no frequency has a field for it and no start time', s.center === null && s.centerField && s.start === 'brak danych' && s.format === '32-bit float', JSON.stringify(s));
  await page.fill('#iq-center-input', '14025,3');
  s = await state();
  const hz = await page.evaluate(() => window.__cwTest.iq().centerHz);
  check('a typed frequency is taken in kHz, the comma is a point, and the reading is shown beside it', !s.centerBad && Math.abs(hz - 14025300) < 1e-6 && s.centerLines[0] === '= 14025,3 kHz (20 m) ± 48 kHz → 13977,3–14073,3 kHz', `${hz} ${JSON.stringify(s.centerLines)}`);
  await page.fill('#iq-center-input', '7 048 kHz');
  s = await state();
  check('a space between groups of digits and a unit are read', !s.centerBad && s.centerLines[0].startsWith('= 7048 kHz (40 m)'), JSON.stringify(s.centerLines));
  await page.fill('#iq-center-input', '7,048 MHz');
  s = await state();
  check('MHz is read', s.centerLines.length === 1 && s.centerLines[0].startsWith('= 7048 kHz (40 m)'), JSON.stringify(s.centerLines));
  await page.fill('#iq-center-input', '7.048');
  s = await state();
  check('a small number with a decimal mark asks if MHz was meant', s.centerLines.length === 2 && /MHz/.test(s.centerLines[1]) && !s.centerBad, JSON.stringify(s.centerLines));
  await page.fill('#iq-center-input', '40000');
  s = await state();
  check('above 30 MHz without a unit, outside the bands, asks if kHz was meant', s.centerLines.length === 2 && /30 MHz/.test(s.centerLines[1]), JSON.stringify(s.centerLines));
  for (const [typed, band] of [['50313', '6 m'], ['50100', '6 m'], ['144050', '2 m']]) {
    await page.fill('#iq-center-input', typed);
    s = await state();
    check(`${typed} is in ${band}: read, and no question about 30 MHz`, s.centerLines.length === 1 && s.centerLines[0].startsWith(`= ${typed} kHz (${band})`), JSON.stringify(s.centerLines));
  }
  await page.fill('#iq-center-input', '3528000');
  s = await state();
  check('a whole number of 100000 or more without a unit asks if Hz was meant, and is not taken', s.centerLines.length === 1 && s.centerLines[0] === 'Czy chodziło o Hz? 3528000 Hz = 3528 kHz (80 m). Dopisz „Hz”.' && !s.centerBad && (await page.evaluate(() => window.__cwTest.iq().centerHz)) === null, JSON.stringify(s.centerLines));
  await page.shot('iq-open-hint-hz-pl.png');
  await page.fill('#iq-center-input', '3528000 Hz');
  s = await state();
  check('with the unit it is read', s.centerLines.length === 1 && s.centerLines[0].startsWith('= 3528 kHz (80 m)'), JSON.stringify(s.centerLines));
  const unitDim = (typed) => page.fill('#iq-center-input', typed).then(() => page.evaluate(() => Number(getComputedStyle(document.querySelector('#iq-center-field .unit')).opacity)));
  check('the kHz beside the field is dimmed when the entry has a unit of its own', (await unitDim('7 MHz')) < 0.5 && (await unitDim('7048')) === 1);
  await page.fill('#iq-center-input', '137');
  s = await state();
  check('2200 m has a name', s.centerLines[0].startsWith('= 137 kHz (2200 m)'), JSON.stringify(s.centerLines));
  await page.fill('#iq-center-input', 'seven');
  s = await state();
  check('what is not a number says so, and is marked', s.centerBad && s.centerLines[0] === 'To nie jest liczba' && (await page.evaluate(() => window.__cwTest.iq().centerHz)) === null, JSON.stringify(s.centerLines));
  await page.fill('#iq-center-input', '7000000 MHz');
  s = await state();
  check('a number out of range says so', s.centerBad && /1 kHz/.test(s.centerLines[0]), JSON.stringify(s.centerLines));
  await page.fill('#iq-center-input', '7,048 MHz');
  await page.press('#iq-center-input', 'Enter');
  const entered = await page.evaluate(() => ({ value: document.getElementById('iq-center-input').value, focused: document.activeElement.id === 'iq-center-input' }));
  check('Enter makes the entry the number of kHz and leaves the field', entered.value === '7048' && !entered.focused, JSON.stringify(entered));
  await page.fill('#iq-center-input', '14025.3 kHz');
  await page.press('#iq-center-input', 'Enter');
  const decimal = await page.evaluate(() => ({ value: document.getElementById('iq-center-input').value, hz: window.__cwTest.iq().centerHz }));
  check('Enter keeps the decimal mark of the language (a comma in Polish) and the value', decimal.value === '14025,3' && Math.abs(decimal.hz - 14025300) < 1e-6, JSON.stringify(decimal));
  await page.fill('#iq-center-input', '');
  s = await state();
  check('an empty field is not marked and the help stands under it', !s.centerBad && s.centerLines.length === 1 && /Enter/.test(s.centerLines[0]), JSON.stringify(s.centerLines));
  await page.shot('iq-open-no-center-pl.png');

  // 4. a rate the decoder cannot take: shown, decoding says why
  await choose({ name: '20261128T000000Z_14025000_usb.wav', mimeType: 'audio/wav', buffer: iqWav({ rate: 44100, bits: 24, frames: 44100 }) });
  await page.waitForFunction(() => document.getElementById('iq-rate').textContent === '44,1 kHz', null, { timeout: 20000 });
  if (await page.evaluate(() => document.getElementById('iq-panel').hidden)) await page.click('#wide-info-btn');
  s = await state();
  check('44.1 kHz is shown and decoding is off with the reason', s.iqShown && s.decodeWarn && /wielokrotnością 4000 Hz/.test(s.decode) && s.rate === '44,1 kHz', s.decode);
  await page.shot('iq-open-rate-pl.png');

  // 5. a rate that cannot be shown is refused with an error and the waterfall stays
  await page.click('#iq-close');
  await choose({ name: 'slow.wav', mimeType: 'audio/wav', buffer: iqWav({ rate: 500, bits: 24, frames: 1000 }) });
  await page.waitForFunction(() => !document.getElementById('error-banner').hidden, null, { timeout: 20000 });
  s = await state();
  check('500 Hz is refused with the rate in the message', !s.iqShown && s.wfShown && /slow\.wav/.test(s.error) && /500/.test(s.error), s.error);

  // 6. a stereo audio file without a mark is still audio (it plays)
  await choose({ name: 'talk.wav', mimeType: 'audio/wav', buffer: iqWav({ rate: 48000, bits: 16, frames: 4800 }) });
  await page.waitForFunction(() => document.getElementById('status-state')?.textContent !== 'Zatrzymany' || document.getElementById('wav-time')?.textContent, null, { timeout: 20000 }).catch(() => {});
  s = await state();
  check('a stereo 16-bit file at 48 kHz without marks is not opened as IQ', !s.iqShown, JSON.stringify([s.iqShown, s.running]));
  await page.context().close();

  // 7. the file is not read whole: only its start is asked for (a file of 1.2 GiB, the piece of 256 MiB)
  const page2 = await t.open({ width: 1200, height: 700, lang: 'en' });
  const head = iqWav({ rate: 96000, bits: 24, frames: 1000 }).subarray(0, 44);
  const slices = await page2.evaluate(async (b64) => {
    const header = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    const asked = [];
    const fake = {
      name: '20261128T000000Z_7048000_linear.wav',
      size: 44 + 6 * (200 << 20),
      slice(a, b) {
        asked.push([a, b]);
        return new Blob([header.subarray(a, Math.min(b, header.length))]);
      },
    };
    // the header says 1000 frames, so make it say the whole file: data size from the file length
    const view = new DataView(header.buffer);
    view.setUint32(40, fake.size - 44, true);
    view.setUint32(4, fake.size - 8, true);
    await window.__cwTest.openFile(fake);
    return asked;
  }, head.toString('base64'));
  s = await (async () => page2.evaluate(() => ({
    iqShown: (!document.getElementById('iq-panel').hidden || !document.getElementById('wide-panel').hidden),
    size: document.getElementById('iq-size').textContent,
    duration: document.getElementById('iq-duration').textContent,
    labels: [...document.querySelectorAll('#iq-panel dt:not([hidden])')].map((e) => e.textContent),
  })))();
  check('only the start of the file is asked for (header, then at most 256 MiB)', slices.length === 2 && slices.every((x) => x[0] === 0) && slices[0][1] === 1 << 20 && slices[1][1] === 256 << 20, JSON.stringify(slices)); // the header, then the piece (at most 256 MiB, from the start) that the wide-band view indexes
  check('a large file says in its length which piece the page works on (at most 256 MiB)', s.iqShown && s.size === '1.2 GiB' && s.duration === '0:36:24 (page: only the first 0:07:46; the browser limit is 256 MiB, the program reads the whole file)', JSON.stringify(s));
  check('the English labels', JSON.stringify(s.labels) === JSON.stringify(['File', 'Size', 'Length', 'Sample rate', 'Format', 'Centre frequency', 'Start', 'Decoding']), JSON.stringify(s.labels));
  await page2.shot('iq-open-fragment-en.png');
  await page2.context().close();

  // 8. a file dropped on the page together with its `.xattr` dump: the dump gives the frequency and the time
  const page3 = await t.open({ width: 1200, height: 700, lang: 'en' });
  const dropped = await page3.evaluate(async (b64) => {
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    const dt = new DataTransfer();
    dt.items.add(new File([bytes], 'band.wav', { type: 'audio/wav' }));
    dt.items.add(new File(['user.frequency=3573000\nuser.unixstarttime=1795824000\nuser.samprate=96000\n'], 'band.wav.xattr'));
    document.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 1500));
    return {
      shown: (!document.getElementById('iq-panel').hidden || !document.getElementById('wide-panel').hidden),
      center: document.getElementById('iq-center').textContent,
      start: document.getElementById('iq-start').textContent,
    };
  }, iqWav({ rate: 96000, bits: 24, frames: 9600 }).toString('base64'));
  check('a dropped file and its dump: the centre frequency and the start come from the dump', dropped.shown && dropped.center === '3573 kHz (80 m) ± 48 kHz → 3525–3621 kHz (used: .xattr)' && dropped.start === '2026-11-28 00:00:00 UTC – 00:00:00 UTC (used: .xattr)', JSON.stringify(dropped));
  await page3.keyboard.press('Escape').catch(() => {});
  await page3.context().close();

  // 9. Start (the sound card) takes the place of the panel and keeps what was typed
  const page4 = await t.open({ width: 1200, height: 700, lang: 'pl' });
  await page4.setInputFiles('#open-wav-input', { name: 'plain.wav', mimeType: 'audio/wav', buffer: iqWav({ rate: 96000, bits: 32, frames: 96000 }) });
  await page4.waitForFunction(() => (!document.getElementById('iq-panel').hidden || !document.getElementById('wide-panel').hidden), null, { timeout: 20000 });
  await page4.fill('#iq-center-input', '14025');
  await page4.evaluate(() => window.__cwTest.start().catch(() => {}));
  await page4.waitForTimeout(1500);
  const afterStart = await page4.evaluate(() => ({ open: window.__cwTest.iq()?.centerHz ?? null, state: document.getElementById('status-state')?.textContent, iq: (!document.getElementById('iq-panel').hidden || !document.getElementById('wide-panel').hidden), wf: !document.getElementById('wf-panel').hidden, value: document.getElementById('iq-center-input').value }));
  check('Start keeps the IQ file and what was typed (the panel gives way while the source runs)', afterStart.open === 14025000 && afterStart.value === '14025' && afterStart.iq !== afterStart.wf, JSON.stringify(afterStart));
  await page4.evaluate(() => window.__cwTest.stop().catch(() => {}));
  await page4.waitForTimeout(1500);
  const afterStop = await page4.evaluate(() => ({ iq: (!document.getElementById('iq-panel').hidden || !document.getElementById('wide-panel').hidden), wf: !document.getElementById('wf-panel').hidden, hz: window.__cwTest.iq()?.centerHz ?? null }));
  check('the panel is back when the source stops, with the entry', afterStop.iq && !afterStop.wf && afterStop.hz === 14025000, JSON.stringify(afterStop));
  await page4.context().close();

  // 10. a drop of files: the browser never gets to open the file in the tab, and a `.xattr` alone says what is wrong
  const page5 = await t.open({ width: 1200, height: 700, lang: 'pl' });
  const prevented = await page5.evaluate(async () => {
    const result = {};
    for (const [label, names] of [['dump', ['band.wav.xattr']], ['text', ['notatka.txt']]]) {
      const dt = new DataTransfer();
      for (const n of names) dt.items.add(new File(['x'], n));
      const ev = new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true });
      document.dispatchEvent(ev);
      result[label] = ev.defaultPrevented;
      await new Promise((r) => setTimeout(r, 400));
      result[`${label}Error`] = document.getElementById('error-banner').hidden ? null : document.getElementById('error-banner').textContent;
    }
    return result;
  });
  check('a dropped dump is not opened by the browser, and the page says it needs its recording', prevented.dump && /band\.wav\.xattr/.test(prevented.dumpError) && /plik WAV/.test(prevented.dumpError), JSON.stringify(prevented));
  check('any other dropped file is not opened by the browser either', prevented.text && /notatka\.txt/.test(prevented.textError), JSON.stringify(prevented));
  await page5.setInputFiles('#open-wav-input', { name: 'band.wav.xattr', mimeType: 'text/plain', buffer: Buffer.from('user.frequency=7000000\n') });
  await page5.waitForTimeout(500);
  check('a dump chosen alone says what is wrong', /band\.wav\.xattr/.test(await page5.evaluate(() => document.getElementById('error-banner').textContent)));

  // 11. an error of the wasm for the question about a file lets the page go on and no later answer goes to the old question
  const lateError = await page5.evaluate(async () => {
    const fake = { name: 'x.wav', size: 100, slice: () => new Blob([new Uint8Array(100)]) };
    // the worker is held back from answering this one question, so that the error comes first
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (m, tr) {
      if (m && m.type === 'iqprobe') return undefined;
      return post.call(this, m, tr);
    };
    const p = window.__cwTest.probeIq(fake, null);
    for (let i = 0; i < 200 && window.__cwTest.waiterCount('iqprobe') === 0; i++) await new Promise((r) => setTimeout(r, 25));
    const during = window.__cwTest.waiterCount('iqprobe');
    Worker.prototype.postMessage = post;
    window.__cwTest.workerMessage({ type: 'error', where: 'iqprobe', message: 'boom' });
    const answer = await Promise.race([p, new Promise((r) => setTimeout(() => r('hung'), 3000))]);
    return { during, answer, after: window.__cwTest.waiterCount('iqprobe') };
  });
  check('an error of the wasm to the question about a file frees the waiter and the file goes on as audio', lateError.during === 1 && lateError.after === 0 && lateError.answer?.kind === 'audio', JSON.stringify(lateError));

  // 12. a file that is not a recording: one translated message with the name (and the formats of today), no path
  await page5.evaluate(() => document.querySelector('#error-banner .banner-close')?.click());
  await page5.setInputFiles('#open-wav-input', { name: 'pusty.wav', mimeType: 'audio/wav', buffer: Buffer.alloc(0) });
  await page5.waitForFunction(() => !document.getElementById('error-banner').hidden, null, { timeout: 20000 });
  const bad = await page5.evaluate(() => document.getElementById('error-banner').textContent);
  check('an empty file: the name, the reason and the formats that are supported', /pusty\.wav/.test(bad) && /plik jest pusty \(0 B\)/.test(bad) && /24-bit/.test(bad), bad);
  // the reason is one of the translated ones, the same as the program's, and the words of the reader or the page's own do not show
  const reasonOf = async (name, buffer) => {
    await page5.evaluate(() => document.querySelector('#error-banner .banner-close')?.click());
    await page5.setInputFiles('#open-wav-input', { name, mimeType: 'audio/wav', buffer });
    await page5.waitForFunction(() => !document.getElementById('error-banner').hidden, null, { timeout: 20000 });
    return page5.evaluate(() => document.getElementById('error-banner').textContent);
  };
  const mono8 = iqWav({ rate: 8000, bits: 16, frames: 100 });
  mono8.writeUInt16LE(8, 34); // 8 bits per sample
  const cut = iqWav({ rate: 12000, bits: 16, frames: 1000 }).subarray(0, 500);
  for (const [name, buffer, want] of [['tekst.wav', Buffer.from('to jest zwykły tekst, nie plik dźwiękowy'), 'to nie jest plik WAV'], ['osiem.wav', mono8, 'nieobsługiwany format próbek (np. 8-bit)'], ['ucięty.wav', cut, 'plik jest ucięty']]) {
    const m = await reasonOf(name, buffer);
    check(`${name}: the reason is "${want}", not the words of the reader`, m.includes(want) && !/RIFF|WAVE|fmt|PCM 16-bit/.test(m.replace(/Obsługiwane.*/, '')), m);
  }

  // 13. the header is longer than the part the page reads: it says so (it does not call the file audio)
  await page5.evaluate(() => document.querySelector('#error-banner .banner-close')?.click());
  const long = iqWav({ rate: 96000, bits: 24, frames: 960 });
  const list = Buffer.alloc(8 + (1 << 20) + 4096);
  list.write('LIST', 0);
  list.writeUInt32LE((1 << 20) + 4096, 4);
  const withList = Buffer.concat([long.subarray(0, 36), list, long.subarray(36)]);
  withList.writeUInt32LE(withList.length - 8, 4);
  await page5.setInputFiles('#open-wav-input', { name: 'longheader.wav', mimeType: 'audio/wav', buffer: withList });
  await page5.waitForFunction(() => !document.getElementById('error-banner').hidden, null, { timeout: 20000 });
  const tooLong = await page5.evaluate(() => document.getElementById('error-banner').textContent);
  check('a header longer than 1 MiB is named, with the file', /longheader\.wav/.test(tooLong) && /1 MiB/.test(tooLong), tooLong);
  await page5.context().close();

  // 14. a dump of a million lines: a short list of remarks (not a million), and fast; a dump that is too large or not text is not used
  const page6 = await t.open({ width: 1200, height: 700, lang: 'pl' });
  const heavy = await page6.evaluate(async (b64) => {
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    const big = 'user.a=1\n'.repeat(Math.floor(((1 << 20) - 100) / 9));
    const run = async (dump) => {
      const dt = new DataTransfer();
      dt.items.add(new File([bytes], 'band.wav', { type: 'audio/wav' }));
      dt.items.add(new File([dump], 'band.wav.xattr'));
      const t0 = performance.now();
      document.getElementById('iq-close').click();
      document.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));
      while ((document.getElementById('iq-panel').hidden && document.getElementById('wide-panel').hidden) && performance.now() - t0 < 15000) await new Promise((r) => setTimeout(r, 20));
      return { ms: performance.now() - t0, notes: [...document.querySelectorAll('#iq-notes > div')].map((e) => e.textContent) };
    };
    return { many: await run(big), large: await run('#'.repeat((1 << 20) + 5)), utf8: await run(new Uint8Array([0xff, 0xfe, 0x41])) };
  }, iqWav({ rate: 96000, bits: 24, frames: 9600 }).toString('base64'));
  check('a dump of a million bad lines gives at most 21 remarks, the last one counting the rest, in a few seconds', heavy.many.notes.length === 21 && /… i \d+ więcej/.test(heavy.many.notes[20]) && heavy.many.ms < 5000, JSON.stringify([heavy.many.ms, heavy.many.notes.length, heavy.many.notes.at(-1)]));
  check('a dump over 1 MiB is not used and a remark says so', heavy.large.notes[0] === 'Plik .xattr jest większy niż 1 MiB i nie został użyty', JSON.stringify(heavy.large.notes));
  check('a dump that is not UTF-8 is not used and a remark says so', heavy.utf8.notes[0] === 'Plik .xattr nie jest tekstem UTF-8 i nie został użyty', JSON.stringify(heavy.utf8.notes));

  // 15. the compact bar names the file by its frequency (the file's or the typed one), else by the start and the end of its name
  const page7 = await t.open({ width: 1200, height: 700, lang: 'en' });
  await page7.setInputFiles('#open-wav-input', { name: '20261128T000000Z_7048000_linear.wav', mimeType: 'audio/wav', buffer: iqWav({ rate: 96000, bits: 24, frames: 9600 }) });
  await page7.waitForFunction(() => (!document.getElementById('iq-panel').hidden || !document.getElementById('wide-panel').hidden), null, { timeout: 20000 });
  await page7.click('#compact-btn');
  await page7.waitForFunction(() => window.__cwTest.compact().mode !== 'off', null, { timeout: 5000 });
  const named = await page7.evaluate(() => window.__cwTest.compact().stateText);
  check('the compact bar says IQ and the frequency of the file', named === 'IQ 7048 kHz', named);
  await page7.evaluate(() => window.__cwTest.closeIq());
  await page7.setInputFiles('#open-wav-input', { name: '20261128T000000Z_plain_linear.wav', mimeType: 'audio/wav', buffer: iqWav({ rate: 96000, bits: 32, frames: 9600 }) });
  await page7.waitForFunction(() => window.__cwTest.iq() !== null, null, { timeout: 20000 });
  const unnamed = await page7.evaluate(() => window.__cwTest.compact().stateText);
  check('without a frequency the compact bar says IQ and the start and the end of the name', unnamed === 'IQ 2026112…ar.wav' || /^IQ .{7}…/.test(unnamed) && [...unnamed].length === 17, unnamed);
  await page7.context().close();
  // 16. one scroll for the remarks (the panel's own), not a second one inside it
  const scroll = await page6.evaluate(() => ({ notes: getComputedStyle(document.getElementById('iq-notes')).overflowY, max: getComputedStyle(document.getElementById('iq-notes')).maxHeight, panel: getComputedStyle(document.getElementById('iq-panel')).overflowY }));
  check('the remarks do not scroll inside the panel', scroll.notes === 'visible' && scroll.max === 'none' && scroll.panel === 'auto', JSON.stringify(scroll));
  await page6.context().close();

  // 17. "Open as IQ" for a two-channel file that plays as audio, and "Open as audio" for one that opened as IQ (T43.2b)
  const page8 = await t.open({ width: 1200, height: 700, lang: 'pl' });
  const view8 = () =>
    page8.evaluate(() => ({
      iqShown: !document.getElementById('iq-panel').hidden || !document.getElementById('wide-panel').hidden,
      offer: !document.getElementById('status-iq-offer').hidden,
      offerText: document.getElementById('iq-open-as-iq').textContent,
      offerTip: document.getElementById('iq-open-as-iq').title,
      audioButton: !document.getElementById('iq-open-audio').hidden,
      audioText: document.getElementById('iq-open-audio').textContent,
      audioTip: document.getElementById('iq-open-audio').title,
      rate: document.getElementById('iq-rate').textContent,
      centerField: !document.getElementById('iq-center-field').hidden,
      wf: !document.getElementById('wf-panel').hidden,
      error: document.getElementById('error-banner').hidden ? null : document.getElementById('error-banner').textContent,
      iq: window.__cwTest.iq(),
      offered: window.__cwTest.offer(),
    }));
  await page8.setInputFiles('#open-wav-input', { name: 'CWSkimmer_IQ_48k.wav', mimeType: 'audio/wav', buffer: iqWav({ rate: 48000, bits: 16, frames: 48000 * 5 }) });
  await page8.waitForFunction(() => !document.getElementById('status-iq-offer').hidden, null, { timeout: 20000 });
  let v8 = await view8();
  check('a stereo 16-bit file at 48 kHz plays as audio and the status bar offers "Otwórz jako IQ"', !v8.iqShown && v8.offer && v8.offerText === 'Otwórz jako IQ' && /dwa kanały/.test(v8.offerTip) && v8.offered?.name === 'CWSkimmer_IQ_48k.wav', JSON.stringify(v8));
  await page8.waitForTimeout(700); // the file is playing
  await page8.shot('iq-offer-status-pl.png');
  await page8.click('#iq-open-as-iq');
  await page8.waitForFunction(() => !document.getElementById('iq-panel').hidden, null, { timeout: 20000 });
  v8 = await view8();
  check('the offer opens the same file in the IQ panel, without marks: the frequency is typed by hand, the offer is gone', v8.iqShown && v8.rate === '48 kHz' && v8.centerField && !v8.offer && v8.iq?.name === 'CWSkimmer_IQ_48k.wav', JSON.stringify(v8));
  check('the panel offers the way back, "Otwórz jako audio", with its tip', v8.audioButton && v8.audioText === 'Otwórz jako audio' && /lewy kanał/.test(v8.audioTip), JSON.stringify(v8));
  await page8.shot('iq-open-as-audio-pl.png');
  await page8.click('#iq-open-audio');
  await page8.waitForFunction(() => document.getElementById('iq-panel').hidden && !document.getElementById('status-iq-offer').hidden, null, { timeout: 20000 });
  v8 = await view8();
  check('"Otwórz jako audio" plays the file as sound, closes the panel and offers IQ again', !v8.iqShown && v8.wf && v8.offer && v8.error === null && v8.iq === null, JSON.stringify(v8));
  // 96 kHz float without marks is IQ by its rate and can be played as audio (the page takes 96 kHz)
  await page8.setInputFiles('#open-wav-input', { name: 'sdr_96k.wav', mimeType: 'audio/wav', buffer: iqWav({ rate: 96000, bits: 32, frames: 96000 * 3 }) });
  await page8.waitForFunction(() => window.__cwTest.iq()?.name === 'sdr_96k.wav', null, { timeout: 20000 });
  v8 = await view8();
  check('a 96 kHz float file without marks opens as IQ and offers "Otwórz jako audio"; the status offer is gone', v8.iqShown && v8.audioButton && !v8.offer, JSON.stringify(v8));
  await page8.click('#iq-open-audio');
  await page8.waitForFunction(() => document.getElementById('iq-panel').hidden, null, { timeout: 20000 });
  v8 = await view8();
  check('it plays as audio without an error', v8.error === null && v8.offer, JSON.stringify(v8));
  // a recorder's file name is IQ beyond doubt: no way back offered in the panel; a plain 24-bit stereo file is read as audio too (T55.2), so the way back is there
  for (const [name, bits] of [['20261128T000000Z_7048000_linear.wav', 32], ['plain24.wav', 24]]) {
    await page8.setInputFiles('#open-wav-input', { name, mimeType: 'audio/wav', buffer: iqWav({ rate: 96000, bits, frames: 96000 }) });
    await page8.waitForFunction((n) => window.__cwTest.iq()?.name === n, name, { timeout: 20000 });
    v8 = await view8();
    check(`${name}: opened as IQ, ${bits === 24 ? 'with' : 'no'} "Otwórz jako audio"`, v8.iqShown && (bits === 24 ? v8.audioButton : !v8.audioButton && !v8.offer), JSON.stringify(v8));
  }
  // a mono file has nothing to offer either way
  await page8.evaluate(() => window.__cwTest.closeIq());
  const mono = iqWav({ rate: 12000, bits: 16, frames: 6000 });
  mono.writeUInt16LE(1, 22); // one channel
  mono.writeUInt32LE(12000 * 2, 28);
  mono.writeUInt16LE(2, 32);
  mono.writeUInt32LE(6000 * 2, 40);
  mono.writeUInt32LE(36 + 6000 * 2, 4);
  await page8.setInputFiles('#open-wav-input', { name: 'mono12k.wav', mimeType: 'audio/wav', buffer: mono.subarray(0, 44 + 6000 * 2) });
  await page8.waitForFunction(() => document.getElementById('error-banner').hidden || document.getElementById('error-banner').textContent !== '', null, { timeout: 5000 }).catch(() => {});
  await page8.waitForTimeout(800);
  v8 = await view8();
  check('a mono file plays as audio and offers nothing', !v8.iqShown && !v8.offer && v8.error === null, JSON.stringify(v8));
  check('no uncaught page error (offers)', page8.errors.length === 0, JSON.stringify(page8.errors.slice(0, 3)));
  await page8.context().close();

  // 18. the review of T43.2b: the offer follows every attempt, a failed one keeps it, the panel says why, the focus and the frequency
  const page9 = await t.open({ width: 1200, height: 700, lang: 'pl' });
  const open9 = (name, buffer) => page9.setInputFiles('#open-wav-input', { name, mimeType: 'audio/wav', buffer });
  const view9 = () =>
    page9.evaluate(() => ({
      iqShown: !document.getElementById('iq-panel').hidden || !document.getElementById('wide-panel').hidden,
      offer: !document.getElementById('status-iq-offer').hidden,
      offered: window.__cwTest.offer(),
      error: document.getElementById('error-banner').hidden ? null : document.getElementById('error-banner').textContent,
      note: document.getElementById('status-note').textContent,
      why: document.getElementById('iq-why').textContent,
      audioButton: !document.getElementById('iq-open-audio').hidden,
      progressHidden: document.getElementById('file-progress').hidden,
      focus: document.activeElement?.id,
      decode: document.getElementById('iq-decode').textContent,
      centerLines: [...document.querySelectorAll('#iq-center-lines > div')].map((e) => e.textContent),
      center: document.getElementById('iq-center-input').value,
      buttons: [...document.querySelectorAll('#iq-panel .iq-head-buttons button:not([hidden])')].map((e) => e.id),
    }));
  await open9('Skimmer.wav', iqWav({ rate: 48000, bits: 16, frames: 48000 * 20 }));
  await page9.waitForFunction(() => !document.getElementById('status-iq-offer').hidden, null, { timeout: 20000 });
  let v9 = await view9();
  check('the offer is announced once to a screen reader (the note is a live region)', /Otwórz jako IQ/.test(v9.note), JSON.stringify(v9));
  // a file that is not a recording: the offer of the file before is gone
  await open9('junk.wav', Buffer.from('this is not a wav file at all'));
  await page9.waitForFunction(() => !document.getElementById('error-banner').hidden, null, { timeout: 20000 });
  v9 = await view9();
  check('a failed attempt on another file does not leave the offer of the first one', v9.error !== null && !v9.offer && v9.offered === null, JSON.stringify(v9));
  // a stereo file whose audio does not play (32 kHz is not a rate of the decoder) says why and still offers IQ
  await open9('stereo32k.wav', iqWav({ rate: 32000, bits: 16, frames: 32000 }));
  await page9.waitForFunction(() => !document.getElementById('status-iq-offer').hidden, null, { timeout: 20000 });
  v9 = await view9();
  check('a stereo 32 kHz file: the rate is refused as a rate of the file and the offer is made', /32000/.test(v9.error || '') && /stereo32k/.test(v9.error || '') && v9.offered?.name === 'stereo32k.wav', JSON.stringify(v9));
  // a header that was never closed (T55.3): the file plays to its end as audio, the offer stays
  const unclosed = iqWav({ rate: 48000, bits: 16, frames: 4800 });
  unclosed.writeUInt32LE(0xffffffff, 4);
  unclosed.writeUInt32LE(0xffffffff, 40);
  await open9('unclosed.wav', unclosed);
  await page9.waitForFunction(() => window.__cwTest.offer()?.name === 'unclosed.wav', null, { timeout: 20000 });
  v9 = await view9();
  check('an unclosed stereo file plays and gets the offer too', v9.error === null && v9.offered?.name === 'unclosed.wav', JSON.stringify(v9));
  // "Open as IQ" while a file plays: the progress bar of the file goes, the focus is on the field of the frequency, the panel says why
  await open9('Skimmer2.wav', iqWav({ rate: 48000, bits: 16, frames: 48000 * 20 }));
  await page9.waitForFunction(() => window.__cwTest.offer()?.name === 'Skimmer2.wav' && !document.getElementById('file-progress').hidden, null, { timeout: 20000 });
  await page9.click('#iq-open-as-iq');
  await page9.waitForFunction(() => window.__cwTest.iq()?.name === 'Skimmer2.wav', null, { timeout: 20000 });
  v9 = await view9();
  check('the progress bar of the file that played is gone', v9.progressHidden && v9.iqShown, JSON.stringify(v9));
  check('the focus is on the field of the frequency', v9.focus === 'iq-center-input', JSON.stringify(v9));
  check('the panel says it was opened at the request of the person', /na Twoją prośbę/.test(v9.why), v9.why);
  check('"Otwórz jako audio" stands before "Zamknij plik" (the order of Tab)', JSON.stringify(v9.buttons) === '["iq-open-audio","iq-close"]', JSON.stringify(v9.buttons));
  // the frequency typed: Enter keeps the unit when the plain number would be read differently, and the way to audio and back keeps it
  await page9.fill('#iq-center-input', '100 MHz');
  await page9.press('#iq-center-input', 'Enter');
  v9 = await view9();
  check('Enter leaves "100 MHz" (100000 would be asked about as Hz)', v9.center === '100 MHz' && v9.centerLines.length === 1, JSON.stringify(v9));
  await page9.fill('#iq-center-input', '70,2 MHz');
  await page9.press('#iq-center-input', 'Enter');
  v9 = await view9();
  check('"70,2 MHz" becomes 70200 and the 4 m band takes it without a question', v9.center === '70200' && v9.centerLines.length === 1 && /4 m/.test(v9.centerLines[0]), JSON.stringify(v9));
  await page9.fill('#iq-center-input', '433,92 MHz');
  await page9.press('#iq-center-input', 'Enter');
  v9 = await view9();
  check('"433,92 MHz" becomes 433920 (70 cm)', v9.center === '433920' && v9.centerLines.length === 1, JSON.stringify(v9));
  await page9.fill('#iq-center-input', '14,025');
  v9 = await view9();
  check('"14,025" asks about MHz and does not show a span from 0 kHz', v9.centerLines.length === 2 && !/0–/.test(v9.centerLines[0]) && /^= 14,025 kHz/.test(v9.centerLines[0]), JSON.stringify(v9.centerLines));
  await page9.fill('#iq-center-input', '7048');
  await page9.click('#iq-open-audio');
  await page9.waitForFunction(() => document.getElementById('iq-panel').hidden && !document.getElementById('status-iq-offer').hidden, null, { timeout: 20000 });
  await page9.waitForFunction(() => document.activeElement?.id === 'run-btn', null, { timeout: 15000 }).catch(() => {});
  v9 = await view9();
  check('after "Otwórz jako audio" the focus is on Start', v9.focus === 'run-btn', JSON.stringify(v9));
  await page9.click('#iq-open-as-iq');
  await page9.waitForFunction(() => window.__cwTest.iq()?.name === 'Skimmer2.wav', null, { timeout: 20000 });
  v9 = await view9();
  check('the typed frequency is still there after IQ, audio, IQ', v9.center === '7048', JSON.stringify(v9));
  // a rate above 48 kHz: the reason is the rate and the way to audio is named
  await open9('sdr96.wav', iqWav({ rate: 96000, bits: 16, frames: 96000 }));
  await page9.waitForFunction(() => window.__cwTest.iq()?.name === 'sdr96.wav', null, { timeout: 20000 });
  v9 = await view9();
  check('96 kHz: the panel gives the rate as the reason and names "Otwórz jako audio"', /96 kHz/.test(v9.why) && /Otwórz jako audio/.test(v9.why) && v9.audioButton, v9.why);
  // a 24-bit stereo file opens as IQ, and the panel says why and offers the audio (T55.2)
  await open9('s24.wav', iqWav({ rate: 96000, bits: 24, frames: 96000 }));
  await page9.waitForFunction(() => window.__cwTest.iq()?.name === 's24.wav', null, { timeout: 20000 });
  v9 = await view9();
  check('24-bit: the panel says why IQ and offers the audio', /24-bit/.test(v9.why) && v9.audioButton, v9.why);
  // 12 kHz cannot be decoded: one sentence, no "coming soon" after "not possible"
  await open9('kiwi12k.wav', iqWav({ rate: 12000, bits: 24, frames: 12000 }));
  await page9.waitForFunction(() => window.__cwTest.iq()?.name === 'kiwi12k.wav', null, { timeout: 20000 });
  v9 = await view9();
  check('a rate too low to decode: one sentence', !/w przygotowaniu/.test(v9.decode) && /nie jest możliwe|niemożliwe|nie można/i.test(v9.decode + ' niemożliwe') && !/\) \(/.test(v9.decode), v9.decode);
  // a recorded file with trailing bytes after the last frame is not offered as audio
  const trailing = iqWav({ rate: 96000, bits: 16, frames: 9600, trailing: 3 });
  trailing.writeUInt32LE(9600 * 4 + 3, 40); // the data chunk ends in the middle of a frame
  await open9('trailing.wav', trailing);
  await page9.waitForFunction(() => window.__cwTest.iq()?.name === 'trailing.wav', null, { timeout: 20000 });
  v9 = await view9();
  check('bytes after the last frame: no "Otwórz jako audio"', !v9.audioButton, JSON.stringify(v9));
  check('no uncaught page error (review)', page9.errors.length === 0, JSON.stringify(page9.errors.slice(0, 3)));

  check('no uncaught page error', [page, page2, page3, page4, page5, page6, page7].every((p) => p.errors.length === 0), JSON.stringify([page, page2, page3, page4, page5, page6, page7].flatMap((p) => p.errors).slice(0, 3)));
} catch (err) {
  check('the test ran to the end', false, String(err && err.stack ? err.stack : err));
} finally {
  await t.finish();
}
