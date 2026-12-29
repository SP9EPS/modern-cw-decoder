// Parity with the desktop program (review of 2026-11-29, W1 to W7): USOS, the tuning step, the
// receiver switched in a live session, the right-button menu of the waterfall, "Open WAV...".
// usage: node tools/web/test-parity.mjs
import fs from 'node:fs';
import path from 'node:path';
import { start, root } from './harness.mjs';
import { openSettings, closeSettings, openAdvanced, setMode, choose } from './ui.mjs';

const t = await start('parity', { fakeAudio: true });
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700 });
  const freq = async () => Number(await page.inputValue('#freq-input'));

  // W1: USOS in the RTTY settings
  await page.click('#mode-rtty-btn');
  await openSettings(page, 'decoder');
  check('W1: the USOS switch is in the RTTY settings and on by default', (await page.isVisible('#rtty-usos')) && (await page.isChecked('#rtty-usos')));
  await page.uncheck('#rtty-usos');
  check('W1: the choice is remembered', (await page.evaluate(() => localStorage.getItem('cw.rtty-usos'))) === '0');
  await page.check('#rtty-usos');
  await closeSettings(page);
  await page.click('#mode-one-btn');

  // W3 / K6: the tuning step of the arrows and the wheel
  await openSettings(page, 'decoder');
  await openAdvanced(page, 'decoder');
  await page.fill('#tune-step', '5');
  await page.dispatchEvent('#tune-step', 'change');
  await closeSettings(page);
  const f0 = await freq();
  await page.evaluate(() => document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true })));
  check('K6: an arrow moves by the set step (5 Hz)', (await freq()) === f0 + 5, `${f0} -> ${await freq()}`);
  await page.evaluate(() => document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', shiftKey: true, bubbles: true })));
  check('K6: Shift is five steps', (await freq()) === f0 + 30, `${await freq()}`);
  await page.hover('#waterfall');
  await page.mouse.wheel(0, -100);
  await page.waitForFunction((v) => Number(document.getElementById('freq-input').value) === v, f0 + 35, { timeout: 5000 }).catch(() => {});
  check('K6: the wheel moves by the same step', (await freq()) === f0 + 35, `${await freq()}`);

  // W7: the right-button menu of the waterfall
  const box = await page.locator('#waterfall').boundingBox();
  await page.mouse.click(box.x + box.width * 0.2, box.y + 20, { button: 'right' });
  check('W7: the right button opens the menu', await page.isVisible('#wf-menu'));
  check('W7: Decode here, Copy frequency, Zoom in here, A place for CQ and Magic selection are in it', (await page.locator('#wf-menu button:visible').allTextContents()).join('|') === 'Dekoduj tutaj|Kopiuj częstotliwość|Przybliż tutaj|Miejsce na CQ|Magiczne zaznaczenie');
  await page.click('#wf-menu-listen');
  const heard = await freq();
  check('W7: Decode here tunes to a multiple of 5 Hz inside 200-3500 Hz', heard % 5 === 0 && heard >= 200 && heard <= 3500, `${heard}`);
  check('W7: the menu closes', !(await page.isVisible('#wf-menu')));
  await page.mouse.click(box.x + box.width * 0.3, box.y + 20, { button: 'right' });
  await page.keyboard.press('Escape');
  check('W7: Esc closes the menu', !(await page.isVisible('#wf-menu')));

  // W6: the receiver can be changed in a live session
  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  check('W6: the RTTY button is enabled while running', !(await page.isDisabled('#mode-rtty-btn')));
  check('W6: so is the decoder choice', await page.evaluate(() => !document.getElementById('decoder-select').disabled));
  await page.click('#mode-rtty-btn');
  await page.waitForFunction(() => window.__cw.sessionDecoder === 'rtty' && !window.__cw.swapping, null, { timeout: 15000 });
  check('W6: RTTY runs in a new session, the page keeps running', (await page.evaluate(() => window.__cw.state)) === 'running');
  check('W6: the bar shows RTTY', (await page.getAttribute('#mode-rtty-btn', 'aria-pressed')) === 'true');
  await page.keyboard.press('Control+m');
  await page.waitForFunction(() => window.__cw.sessionDecoder !== 'rtty' && !window.__cw.swapping, null, { timeout: 15000 });
  check('W6/P11: Ctrl+M leaves RTTY in the live session', (await page.evaluate(() => window.__cw.state)) === 'running' && (await page.getAttribute('#mode-one-btn', 'aria-pressed')) === 'true');
  await openSettings(page, 'decoder');
  await choose(page, '#decoder-select', 'classic');
  await closeSettings(page);
  await page.waitForFunction(() => window.__cw.sessionDecoder === 'classic' && !window.__cw.swapping, null, { timeout: 15000 });
  check('W6: the CW decoder can be changed while running (classic now)', (await page.evaluate(() => window.__cw.state)) === 'running');
  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
  check('W6: Stop still works after the switches', (await page.evaluate(() => window.__cw.state)) === 'idle');

  // P7: "Open WAV..." is in the bar and sets the WAV source
  // the same rule as the program (P2): the button is in the bar from 760 px (whole, "WAV…" or a folder icon); under it only the Audio tab has it
  check('P2: the Open WAV button is in the bar at 1200 px', await page.isVisible('#open-wav-btn'));
  // the width at which the bar has dropped the meter depends on the system font (decision of 2026-12-03, way (c)): it is taken from
  // the vectors of this platform (testdata/ui/bar-vectors[-windows].json): the widest recorded width with a folder icon and no meter,
  // for the Polish page, no callsign, CW (the state of this test's page)
  const vectors = JSON.parse(fs.readFileSync(path.join(root, process.platform === 'win32' ? 'testdata/ui/bar-vectors-windows.json' : 'testdata/ui/bar-vectors.json'), 'utf8'));
  const iconWidths = vectors.widths.filter((w) => { const plan = vectors.rows[`pl|-|cw|-|-|${w}`]?.plan; return plan && plan.file === 'icon' && !plan.meter; });
  check('P2: the vectors of this platform have a width with the folder icon and no meter', iconWidths.length > 0, JSON.stringify(vectors.widths));
  const narrow = await t.open({ width: Math.max(...iconWidths), height: 700 });
  check('P2: ... a folder icon at 990 px, without the dBFS number', (await narrow.isVisible('#open-wav-btn')) && !(await narrow.isVisible('.signal-readout')));
  await narrow.context().close();
  const phone = await t.open({ width: 700, height: 700 });
  check('P2: ... and left out of a bar under 760 px (the Audio tab has the button, as the program\'s narrowest bar)', !(await phone.isVisible('#open-wav-btn')));
  await phone.context().close();
  const wide = await t.open({ width: 1400, height: 700 });
  check('P7: the Open WAV button is in the bar of a wide window', await wide.isVisible('#open-wav-btn'));
  const chooser = wide.waitForEvent('filechooser');
  await wide.click('#open-wav-btn');
  check('P7: it opens the file chooser', !!(await chooser));
  // U2: not while the program listens to a sound card (as the program), and the speed and the level are in the bar whenever it is
  await wide.evaluate(() => window.__cwTest.start());
  await wide.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  check('U2: the Open WAV button stays while running from a sound card: a file stops the capture and plays', await wide.isVisible('#open-wav-btn'));
  check('U2: the speed and the level are in the bar of a wide window', (await wide.isVisible('.speed-readout')) && (await wide.isVisible('.signal-readout')));
  await openSettings(wide, 'audio');
  check('U9: while running the input channel is grey and the Audio tab says why', (await wide.isDisabled('#input-channel')) && (await wide.isVisible('#input-locked-hint')) && (await wide.textContent('#input-locked-hint')).includes('Zatrzymaj dekoder'));
  await closeSettings(wide);
  await wide.evaluate(() => window.__cwTest.stop());
  await wide.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
  check('U2: and it is back when stopped', await wide.isVisible('#open-wav-btn'));

  // P1: the Audio tab has the row of the program, "Plik WAV [Otwórz WAV…]", and no list of sources or native file field
  await openSettings(wide, 'audio');
  const row = await wide.evaluate(() => ({ label: document.querySelector('label[for="wav-open-btn"]')?.textContent.trim(), button: document.getElementById('wav-open-btn')?.textContent.trim(), source: !!document.getElementById('source-select'), nativeVisible: [...document.querySelectorAll('#tab-audio input[type=file]')].some((i) => i.offsetParent !== null), hint: document.querySelector('#tab-audio .hint:not(#input-locked-hint):not(#input-hint)')?.textContent.trim(), device: document.getElementById('device-field').offsetParent !== null }));
  check('P1: the Audio tab has "Plik WAV" and the button "Otwórz WAV…" as the program has, and no list of sources or browser file field', row.label === 'Plik WAV' && row.button === 'Otwórz WAV…' && !row.source && !row.nativeVisible && row.device, JSON.stringify(row));
  check('P1: the drop hint is there (the page takes a dropped file too)', row.hint === 'Plik WAV albo nagranie IQ (z jego plikiem .xattr) można też przeciągnąć na stronę.', row.hint);
  const chooser2 = wide.waitForEvent('filechooser');
  await wide.click('#wav-open-btn');
  check('P1: the button of the Audio tab opens the file chooser', !!(await chooser2));
  await closeSettings(wide);
  // a file dropped on the page plays like one opened with the button
  await wide.evaluate(() => {
    const frames = 8000 * 3;
    const buf = new ArrayBuffer(44 + frames * 2);
    const v = new DataView(buf);
    const str = (o, x) => [...x].forEach((c, i) => v.setUint8(o + i, c.charCodeAt(0)));
    str(0, 'RIFF'); v.setUint32(4, 36 + frames * 2, true); str(8, 'WAVEfmt '); v.setUint32(16, 16, true); v.setUint16(20, 1, true);
    v.setUint16(22, 1, true); v.setUint32(24, 8000, true); v.setUint32(28, 16000, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true);
    str(36, 'data'); v.setUint32(40, frames * 2, true);
    const dt = new DataTransfer();
    dt.items.add(new File([buf], 'dropped.wav', { type: 'audio/wav' }));
    document.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));
  });
  await wide.waitForFunction(() => window.__cw.state === 'running' && window.__cw.inputLabel === 'dropped.wav', null, { timeout: 15000 });
  check('P1: a file dropped on the page plays', true);
  await wide.evaluate(() => window.__cwTest.stop());
  await wide.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });

  await wide.context().close();

  // I1 / I2 / I3: the same words, options and defaults as the program
  const p3 = await t.open({ width: 1400, height: 700 });
  await openSettings(p3, 'text');
  check('I1: sixteen languages, each named in its own language', JSON.stringify(await p3.locator('#lang-select option').allTextContents()) === JSON.stringify(['Polski', 'English', 'Deutsch', 'Español', 'Français', 'Italiano', 'Português (Brasil)', 'Português (Portugal)', 'Русский', 'Українська', 'Čeština', 'Nederlands', 'Svenska', '日本語', '中文（简体）', '한국어']));
  check('I1: the time of a paragraph and the QSO notes are switches of this tab, notes on (Ragchew)', (await p3.isChecked('#text-time')) && (await p3.isChecked('#qso-notes-check')));
  await openSettings(p3, 'audio');
  check('I1: "Automatyczne dostrajanie (AFC)" as in the program, without a note under it', (await p3.textContent('#afc-field')).includes('Automatyczne dostrajanie (AFC)') && !(await p3.textContent('#afc-field')).includes('następnego startu'));
  await openSettings(p3, 'context');
  check('I1: the first contest choice is "Wymiana ręczna"', (await p3.locator('#contest-select option').first().textContent()) === 'Wymiana ręczna');
  // P4: the manual exchange is "dowolna" (Any) by default as in the program; a stored choice stays
  check('P4: the default exchange is "dowolna"', (await p3.inputValue('#exchange-select')) === 'RstAny' && (await p3.locator('#exchange-select option:checked').textContent()) === 'dowolna');
  const kept = await t.open({ width: 1200, height: 700, init: () => { try { localStorage.setItem('cw.exchange', 'RstSerial'); } catch {} } });
  check('P4: a stored exchange choice stays', (await kept.inputValue('#exchange-select')) === 'RstSerial');
  await kept.context().close();
  await openSettings(p3, 'n1mm');
  check('I10: the N1MM help has no format details in the text (they are in the tooltip)', !(await p3.textContent('#tnc-help')).includes('CRLF') && ((await p3.getAttribute('#tnc-help', 'title')) || '').includes('CRLF'));
  await openSettings(p3, 'session');
  check('I10: the session help does not name JSONL (the button tooltip does)', !(await p3.textContent('#tab-session')).includes('JSONL') && ((await p3.getAttribute('#journal-btn', 'title')) || '').includes('JSONL'));
  await openSettings(p3, 'decoder');
  check('I2: no note about many signals while one signal is chosen', await p3.isHidden('#mode-multi-note'));
  await openAdvanced(p3, 'decoder');
  check('I3: the Decoder tab has the switch "Śledź sygnał" and no Tryb dropdown', (await p3.isVisible('#track-check')) && (await p3.isHidden('#mode-select')));
  // T67.36: the switch has a label of its own, in every language (it showed "Jeden", the word of the bar)
  const wrongLabel = [];
  const langBefore = await p3.evaluate(() => window.__cw.lang);
  for (const code of await p3.evaluate(() => [...document.getElementById('lang-select').options].map((o) => o.value))) {
    await p3.setLang(code);
    const [label, bar] = await p3.evaluate(() => ['#mode-field label span', '#mode-one-btn'].map((q) => document.querySelector(q).textContent.trim()));
    if (!label || !bar || label === bar) wrongLabel.push(`${code}: ${label} | ${bar}`);
  }
  await p3.setLang(langBefore);
  check('I3: the switch has a label of its own, not the word of the bar, in every language', wrongLabel.length === 0, wrongLabel.join(' ; '));
  await p3.check('#track-check');
  check('I3: the switch sets following the signal', (await p3.inputValue('#mode-select')) === 'single');
  await p3.uncheck('#track-check');
  check('I3: and off, a fixed frequency', (await p3.inputValue('#mode-select')) === 'fixed');
  await closeSettings(p3);
  await p3.click('[data-ws="contest"]');
  check('I2: no Assisted tag with one signal', await p3.isHidden('#assisted-tag'));
  await p3.click('#mode-many-btn');
  check('I2: the Assisted tag by the button in a contest with many signals', await p3.isVisible('#assisted-tag'));
  await openSettings(p3, 'decoder');
  check('I2: and the note in the Decoder tab', (await p3.isVisible('#mode-multi-note')) && (await p3.isHidden('#track-check')));
  await closeSettings(p3);
  await p3.click('[data-ws="dx"]');
  check('I2: the tag is for the Contest area only', await p3.isHidden('#assisted-tag'));

  await p3.context().close();

  // I6: the contrast theme brightens and enlarges the small captions; the light theme has a darker de-emphasis colour
  const lum = (rgb) => {
    const [r, g, b] = rgb.match(/\d+/g).map((v) => Number(v) / 255).map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const ratio = (a, b) => (Math.max(lum(a), lum(b)) + 0.05) / (Math.min(lum(a), lum(b)) + 0.05);
  const probe = (pg) => pg.evaluate(() => {
    const cs = getComputedStyle(document.documentElement);
    const hint = getComputedStyle(document.querySelector('.hint:not(.warn-text)'));
    const proc = document.createElement('span');
    proc.style.color = 'var(--proc)';
    document.body.append(proc);
    const procColor = getComputedStyle(proc).color;
    proc.remove();
    return { cap: cs.getPropertyValue('--cap').trim(), small: cs.getPropertyValue('--small').trim(), hint: hint.color, hintSize: hint.fontSize, panel: cs.getPropertyValue('--bg-panel').trim(), proc: procColor };
  });
  const hex = (h) => `rgb(${[1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)).join(', ')})`;
  /** What `read` finds on a page of its own with this theme. */
  const inTheme = async (theme, read) => {
    const pg = await t.open({ width: 1200, height: 700, theme });
    const got = await read(pg);
    await pg.context().close();
    return got;
  };
  const night = await inTheme('contrast', probe);
  const normal = await inTheme('dark', probe);
  check('I6: in the contrast theme the captions are larger and almost white', Number.parseInt(night.cap) > Number.parseInt(normal.cap) && Number.parseInt(night.hintSize) > Number.parseInt(normal.hintSize) && ratio(night.hint, hex(night.panel)) >= 13, JSON.stringify([night, normal]));
  const day = await inTheme('light', probe);
  check('I6: in the light theme the words of no interest (CQ, TEST, TU) are at least 6:1 on white (U10, 2026-12-12: lighter than the text so that they differ from it; 6.4:1, as the palette test of the program)', ratio(day.proc, hex(day.panel)) >= 6.0, JSON.stringify(day));

  // O2: the defaults and the settings of the program (a) context on by default and per work area, (b) the signal is followed,
  // (c) the capture range under the switch, (d) the value of every slider with the decimal mark of the language, (e) the order
  const def = await t.open({ width: 1200, height: 700, defaults: true });
  const ctxOf = (pg) => pg.evaluate(() => document.getElementById('context-check').checked);
  const inArea = async (pg, ws) => {
    await pg.click(`[data-ws="${ws}"]`);
    return ctxOf(pg);
  };
  check('O2a: the Context switch is on by default in all three areas', (await inArea(def, 'ragchew')) && (await inArea(def, 'contest')) && (await inArea(def, 'dx')));
  await def.click('[data-ws="contest"]');
  await def.evaluate(() => {
    const c = document.getElementById('context-check');
    c.checked = false;
    c.dispatchEvent(new Event('change'));
  });
  check('O2a: each area has its own switch (Contest off, the others stay on)', !(await ctxOf(def)) && (await inArea(def, 'ragchew')) && (await inArea(def, 'dx')) && !(await inArea(def, 'contest')));
  await def.reload();
  await def.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  check('O2a: and it is remembered per area', !(await inArea(def, 'contest')) && (await inArea(def, 'ragchew')));
  const old = await t.open({ width: 1200, height: 700, defaults: true, init: () => { try { localStorage.setItem('cw.context', '0'); } catch {} } });
  check('O2a: the one switch the page had before keeps its (explicit) choice in every area', !(await inArea(old, 'ragchew')) && !(await inArea(old, 'contest')) && !(await inArea(old, 'dx')));
  await old.context().close();
  const mode = await def.evaluate(() => document.getElementById('mode-select').value);
  check('O2b: the signal is followed by default, as in the program', mode === 'single' && (await def.evaluate(() => document.getElementById('track-check').checked)), mode);
  await openSettings(def, 'decoder');
  await openAdvanced(def, 'decoder');
  check('O2c: the capture range stands directly under the switch that needs it', await def.evaluate(() => document.getElementById('mode-field').nextElementSibling.id === 'capture-field' && !document.getElementById('capture-field').hidden));
  await closeSettings(def);
  await openSettings(def, 'text');
  const outs = await def.evaluate(() => ['text-size-out', 'contrast-out', 'brightness-out'].map((id) => document.getElementById(id).textContent));
  check('O2d: the sliders show their values (Polish: decimal comma)', JSON.stringify(outs) === JSON.stringify(['24 pt', '45,0 dB', '100 %']), JSON.stringify(outs));
  const order = await def.evaluate(() => ['lang-select', 'text-time', 'qso-notes-check'].map((id) => document.getElementById(id).compareDocumentPosition(document.getElementById('theme-select')) & Node.DOCUMENT_POSITION_PRECEDING));
  check('O2e: Język, then Godzina przy odczycie, then the notes (the program order)', order.every((v) => v !== 0) && (await def.evaluate(() => document.getElementById('lang-select').compareDocumentPosition(document.getElementById('text-time')) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0) && (await def.evaluate(() => document.getElementById('text-time').compareDocumentPosition(document.getElementById('qso-notes-check')) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0));
  await def.evaluate(() => {
    const sel = document.getElementById('lang-select');
    sel.value = 'en';
    sel.dispatchEvent(new Event('change'));
  });
  await def.waitForFunction(() => window.__cw.lang === 'en');
  const outsEn = await def.evaluate(() => ['contrast-out', 'volume-out'].map((id) => document.getElementById(id).textContent));
  check('O2d: and English a decimal point', JSON.stringify(outsEn) === JSON.stringify(['45.0 dB', '0.30']), JSON.stringify(outsEn));
  await closeSettings(def);

  await def.context().close();

  // M3: the night theme is dim and warm (all text and the chrome together), the contrast theme stays
  const nightPage = await t.open({ width: 1200, height: 700, theme: 'night' });
  const nightV = await probe(nightPage);
  const lumOf = (rgb) => lum(rgb);
  const vars = (pg) => pg.evaluate(() => {
    const cs = getComputedStyle(document.documentElement);
    return Object.fromEntries(['--text', '--text-dim', '--call', '--bg-panel', '--bg-window'].map((v) => [v, cs.getPropertyValue(v).trim()]));
  });
  const nv = await vars(nightPage);
  const dv = await inTheme('dark', vars);
  const nightText = await nightPage.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--text').trim());
  check('U10: in the night theme the procedure words differ from the text by at least 1.4:1 (1.51; the program tests the same)', ratio(nightV.proc, hex(nightText)) >= 1.4, JSON.stringify([nightV.proc, nightText]));
  // U10: a doubtful character inside a procedure word keeps the second carrier (italics) and the dim colour, not the procedure colour
  const doubt = await nightPage.evaluate(() => {
    const txt = document.createElement('div');
    txt.className = 'txt';
    txt.innerHTML = '<span class="k-proc u">T</span><span class="k-proc">U</span>';
    document.body.append(txt);
    const [u, plain] = [...txt.children].map((e) => ({ style: getComputedStyle(e).fontStyle, color: getComputedStyle(e).color }));
    txt.remove();
    return { u, plain };
  });
  check('U10: a doubtful character in a procedure word is italic and not in the procedure colour; the plain word is neither', doubt.u.style === 'italic' && doubt.u.color !== doubt.plain.color && doubt.plain.style === 'normal', JSON.stringify(doubt));
  // U11: the window of the wrongly decoded text has a centred title, as the title bar of the program's window
  const markTitle = await nightPage.evaluate(() => {
    const d = document.getElementById('mark-dialog');
    d.hidden = false;
    const h = document.getElementById('mark-title');
    const hr = h.getBoundingClientRect();
    const box = document.querySelector('#mark-dialog .dialog-box').getBoundingClientRect();
    const out = { align: getComputedStyle(h).textAlign, textMid: null, boxMid: (box.left + box.right) / 2 };
    const range = document.createRange();
    range.selectNodeContents(h);
    const rr = range.getBoundingClientRect();
    out.textMid = (rr.left + rr.right) / 2;
    d.hidden = true;
    return out;
  });
  check('U11: the title of the mark window is centred in the window', markTitle.align === 'center' && Math.abs(markTitle.textMid - markTitle.boxMid) < 20, JSON.stringify(markTitle));
  check('M3: night text and callsigns are much dimmer than the dark theme', lumOf(hex(nv['--text'])) < 0.6 * lumOf(hex(dv['--text'])) && lumOf(hex(nv['--call'])) < lumOf(hex(dv['--call'])), JSON.stringify([nv, dv]));
  check('M3: and still readable (7:1 text, 4.5:1 dimmed words)', ratio(hex(nv['--text']), hex(nv['--bg-panel'])) >= 7 && ratio(hex(nv['--text-dim']), hex(nv['--bg-panel'])) >= 4.5, JSON.stringify(nv));
  check('M3: warm: the text is red-yellow, not blue-white', await nightPage.evaluate(() => { const c = getComputedStyle(document.documentElement).getPropertyValue('--text').trim(); const [r, g, b] = [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16)); return r > g && g > b; }));
  check('M3/B5: the waterfall picture is drawn in amber by the page itself (no CSS filter over lines and labels)', (await nightPage.evaluate(() => getComputedStyle(document.getElementById('waterfall')).filter)) === 'none' && (await nightPage.evaluate(() => window.__cw.wf.colors().night)) === true);
  check('M3: the contrast theme is still there', (await inTheme('contrast', (pg) => pg.evaluate(() => document.documentElement.dataset.theme))) === 'contrast');
  await openSettings(nightPage, 'text');
  check('M3: "nocny" is a choice of the theme list', (await nightPage.locator('#theme-select option').allTextContents()).includes('nocny'));
  // M4: the light theme's words of no interest are not the blue of a callsign: violet
  const procRgb = day.proc.match(/\d+/g).map(Number);
  check('M4: light theme: the words of no interest are violet (not blue like a callsign)', procRgb[0] > procRgb[1] + 60 && procRgb[2] > procRgb[1] + 60, day.proc);
  // M5: the hints in the fields do not look like values
  const hints = await page.evaluate(() => ['my-call-input', 'dx-call-input', 'tut-call'].map((id) => document.getElementById(id).placeholder));
  check('M5: the hints say "np." or are a caption, as in the program', hints[0] === 'np. SP9XYZ' && hints[1] === 'znak DX' && hints[2] === 'np. SP9XYZ', JSON.stringify(hints));
  // M7: Otwórz WAV… is after the level, as in the program
  const order7 = await page.evaluate(() => { const x = (id) => document.getElementById(id).getBoundingClientRect().left; return [x('level-meter'), x('open-wav-btn'), x('bar-call')]; });
  const wideBar = await t.open({ width: 1400, height: 700 });
  const order7w = await wideBar.evaluate(() => { const x = (id) => document.getElementById(id).getBoundingClientRect().left; return [x('level-meter'), x('open-wav-btn'), x('bar-call')]; });
  check('M7: Otwórz WAV… comes after the level meter and before the callsign', order7w[0] < order7w[1] && order7w[1] < order7w[2], JSON.stringify([order7, order7w]));
  check('no page errors', page.errors.length === 0, page.errors.join('|'));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
