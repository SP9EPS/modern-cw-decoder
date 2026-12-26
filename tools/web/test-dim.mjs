// B2: a closed transmission of a low mean confidence is drawn dimmed (the neural CW decoder; the switch of the settings, on by default).
// The rule is checked on the vectors the program's Rust test reads too (testdata/ui/dim-vectors.json), then on the page: the rows, the
// alarm, the raw confidences after a revision, the copy unchanged, the switch kept over a reload, the classic decoder and RTTY.
// usage: node tools/web/test-dim.mjs (after tools/web/build.sh)
import fs from 'node:fs';
import path from 'node:path';
import { start, root } from './harness.mjs';
import { openSettings, closeSettings, choose, setMode } from './ui.mjs';
import { isDimmed, isClosed, meanConfidence, dimMeanText, DIM_BELOW } from '../../web/transcript.js';

const t = await start('dim');
const { check } = t;
try {
  // 1. the rule on the shared vectors
  const vectors = JSON.parse(fs.readFileSync(path.join(root, 'testdata/ui/dim-vectors.json'), 'utf8'));
  check('the vectors are there', vectors.dim.length >= 10 && vectors.closed.length >= 5);
  const badDim = vectors.dim.filter((v) => isDimmed(v.confs, v.closed, v.alarm) !== v.dimmed).map((v) => v.name);
  check('every dimming vector gives the same answer as the program', badDim.length === 0, badDim.join(' | '));
  const badClosed = vectors.closed.filter((v) => isClosed(v.successor, v.channel_closed, v.t_end, v.now) !== v.closed_is).map((v) => v.name);
  check('every closing vector gives the same answer as the program', badClosed.length === 0, badClosed.join(' | '));
  check('the threshold is the f32 of 0.7 and the mean is in f32', DIM_BELOW === Math.fround(0.7) && meanConfidence([]) === null && Math.abs(meanConfidence([0.5, 1]) - 0.75) < 1e-6);
  // the vectors tell f32 arithmetic from f64: a mirror that computes in f64 (with the threshold of 0.7 or of its f32, on the numbers as
  // they are or rounded to f32) gets at least one of them wrong; this one does not (it passed all of them above)
  const mean64 = (c) => c.reduce((a, b) => a + b, 0) / c.length;
  const open64 = (f) => (v) => v.closed && !v.alarm && v.confs.length > 0 && f(v.confs);
  const variants = {
    'f64, threshold 0.7': (c) => mean64(c) < 0.7,
    'f64, threshold f32(0.7)': (c) => mean64(c) < Math.fround(0.7),
    'f32 inputs, f64 sums, threshold 0.7': (c) => mean64(c.map(Math.fround)) < 0.7,
    'f32 inputs, f64 sums, threshold f32(0.7)': (c) => mean64(c.map(Math.fround)) < Math.fround(0.7),
  };
  for (const [name, f] of Object.entries(variants)) {
    const wrong = vectors.dim.filter((v) => open64(f)(v) !== v.dimmed);
    check(`the vectors catch a mirror in ${name}`, wrong.length >= 1 && wrong.some((v) => v.name.startsWith('f32 arithmetic')), wrong.map((v) => v.name).join(' | '));
  }
  const badText = vectors.mean_text.filter((v) => dimMeanText(Math.fround(v.mean)) !== v.text && dimMeanText(Math.fround(v.mean), ',') !== v.text.replace('.', ',')).map((v) => `${v.mean}: ${dimMeanText(Math.fround(v.mean))} != ${v.text}`);
  check('the mean of the tooltip is the one of the program for every vector (two decimals, halves up, never 0.70)', vectors.mean_text.length >= 8 && badText.length === 0, badText.join(' | '));

  // 2. the page
  const page = await t.open({ width: 1200, height: 700 });
  check('the neural decoder is the default', (await page.inputValue('#decoder-select')) === 'neural');
  // `conf` is one number for every character or a list of them
  const send = (channel, t0, text, conf) =>
    page.evaluate(
      ([ch, t0, text, conf]) => {
        const events = [{ type: 'paragraph', channel: ch, t_start: t0, clock: '12:00:00' }];
        [...text].forEach((c, i) => events.push({ type: 'char', channel: ch, time_s: t0 + i * 0.2, text: c, conf: Array.isArray(conf) ? conf[i] : conf, alt: null, alt_prob: 0 }));
        window.__cwTest.inject(events);
      },
      [channel, t0, text, conf],
    );
  const state = () => page.$$eval('#decoded-text .row', (els) => els.map((e) => ({ dim: e.classList.contains('dim'), mark: !!e.querySelector('.dim-mark:not([hidden])'), tip: e.querySelector('.dim-slot').title })));
  await send(3, 100, 'QRZ', 0.5);
  check('the newest transmission of an open channel is not dimmed (it is still growing)', JSON.stringify((await state()).map((r) => r.dim)) === '[false]');
  await page.evaluate(() => window.__cw.transcript.setNow(102));
  check('2 s after the last letter it is still open', !(await state())[0].dim);
  await page.evaluate(() => window.__cw.transcript.setNow(104));
  let rows = await state();
  check('more than 3 s of silence close it: dimmed, with the sign and the mean in its tooltip', rows[0].dim && rows[0].mark && /0[.,]50/.test(rows[0].tip), JSON.stringify(rows));
  const copyDim = await page.evaluate(() => window.__cw.transcript.plainText());
  await page.evaluate(() => window.__cw.transcript.setDim(false));
  check('the copy is the same with the dimming on and off', copyDim === (await page.evaluate(() => window.__cw.transcript.plainText())), copyDim);
  await page.evaluate(() => window.__cw.transcript.setDim(true));
  await send(3, 110, 'CQ DE', 0.9);
  rows = await state();
  check('a transmission of a high mean is plain, and the one before it is closed by it and stays dimmed', rows.length === 2 && rows[0].dim && !rows[1].dim && !rows[1].mark, JSON.stringify(rows));
  // a revision replaces the characters (and has no confidence): the mean stays that of the raw characters
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 3, t_start: 100, t_end: 100.4, raw: 'QRZ', ctx: 'QRX' }]));
  await page.evaluate(() => window.__cw.transcript.refreshAllDim());
  check('after a revision the first row is still dimmed (the raw confidences count)', (await state())[0].dim);
  // T67.7: the letters a second opinion replaced count as sure (two decoders agree on them); a revision of the network does not change the raw mean
  await send(8, 300, 'QRMX', 0.5);
  await page.evaluate(() => window.__cwTest.inject([{ type: 'closed', channel: 8 }]));
  const dimOf = () => page.$$eval('#decoded-text .row', (els) => els.at(-1).classList.contains('dim'));
  check('a closed transmission of a low mean is dimmed', await dimOf());
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 8, t_start: 300, t_end: 300.6, raw: 'QRMX', ctx: 'QRMY' }]));
  check('a revision of the network leaves it dimmed', await dimOf());
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 8, t_start: 300, t_end: 300.6, raw: 'QRMY', ctx: 'QRMY', second: true }]));
  check('the second opinion that confirms the text takes the dimming away (its letters count 1.0)', !(await dimOf()));
  await send(9, 310, 'QRMX', 0.5);
  await page.evaluate(() => window.__cwTest.inject([{ type: 'closed', channel: 9 }]));
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 9, t_start: 310, t_end: 310.6, raw: 'QRMX', ctx: 'QR', second: true }]));
  check('letters the second opinion took away count 1.0 too, and its text is that of the row', !(await dimOf()) && (await page.evaluate(() => window.__cw.transcript.rows.at(-1).text)) === 'QR');
  await send(10, 320, 'QRMX', 0.5);
  await page.evaluate(() => window.__cwTest.inject([{ type: 'closed', channel: 10 }]));
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 10, t_start: 320, t_end: 320.6, raw: 'QRMX', ctx: 'QRMXZZZZ', second: true }]));
  check('letters the second opinion added have no raw confidence: the row of the changed one is judged by the replaced ones', !(await dimOf()));
  // the alarm: a transmission with a highlight is never dimmed, and is dimmed again when it goes
  await send(4, 120, 'SP9XYZ', 0.4);
  await page.evaluate(() => window.__cwTest.inject([{ type: 'closed', channel: 4 }]));
  check('a closed channel closes its transmission: dimmed', (await state()).at(-1).dim);
  await page.evaluate(() => window.__cw.transcript.addHighlight({ channel: 4, t_start: 120, t_end: 121, kind: 'exact' }));
  const alarmed = await page.$$eval('#decoded-text .row:last-child', (els) => ({ dim: els[0].classList.contains('dim'), exact: !!els[0].querySelector('.mc-exact') }));
  check('a transmission with the alarm of the own callsign is not dimmed and keeps the class of the alarm', !alarmed.dim && alarmed.exact, JSON.stringify(alarmed));
  // a pause of exactly 3.0 s does not close; a letter after a closing by the status time reopens the row
  await send(5, 200, 'AB', 0.3);
  await page.evaluate(() => window.__cw.transcript.setNow(203.2)); // last letter at 200.2: 3.0 s
  check('exactly 3.0 s after the last letter it is still open', !(await state()).at(-1).dim);
  await page.evaluate(() => window.__cw.transcript.setNow(203.3));
  check('a moment later it is closed and dimmed', (await state()).at(-1).dim);
  // one or two characters follow the same rule
  await send(6, 300, 'E', 0.2);
  await page.evaluate(() => window.__cw.transcript.setNow(310));
  check('a transmission of one character of a low confidence is dimmed too', (await state()).at(-1).dim);

  // 3. the switch: in the Appearance tab, on by default, kept over a reload, greyed out for the classic decoder and RTTY
  await openSettings(page, 'text');
  check('the switch is there, on and enabled by default', (await page.isChecked('#dim-check')) && !(await page.isDisabled('#dim-check')));
  await page.click('#dim-check');
  rows = await state();
  check('off: nothing is dimmed, no sign', rows.every((r) => !r.dim && !r.mark), JSON.stringify(rows));
  await closeSettings(page);
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await openSettings(page, 'text');
  check('the choice is kept over a reload', !(await page.isChecked('#dim-check')));
  await page.click('#dim-check');
  check('on again, kept as on', await page.evaluate(() => localStorage.getItem('cw.dim') === '1'));
  await openSettings(page, 'decoder');
  await choose(page, '#decoder-select', 'classic');
  await openSettings(page, 'text');
  const inactive = await page.$eval('#dim-note', (e) => ({ text: e.textContent, visible: !!e.offsetParent }));
  check('the classic decoder: the switch is greyed out, with the reason in its tooltip', (await page.isDisabled('#dim-check')) && (await page.$eval('#dim-check', (e) => e.closest('label').title)).length > 20);
  check('the classic decoder: the reason stands under the switch as a visible line, and the whole line of the switch is greyed (not the reason)', inactive.visible && inactive.text.length > 20 && (await page.$eval('#dim-check', (e) => getComputedStyle(e.closest('label')).opacity)) === '0.5' && (await page.$eval('#dim-note', (e) => getComputedStyle(e).opacity)) === '1', JSON.stringify(inactive));
  check('the reason is tied to the switch for a reader of the screen (aria-describedby)', (await page.getAttribute('#dim-check', 'aria-describedby')) === 'dim-note');
  await send(7, 100, 'QRZ', 0.5);
  await page.evaluate(() => window.__cw.transcript.setNow(110));
  check('the classic decoder: nothing is dimmed', (await state()).every((r) => !r.dim));
  await openSettings(page, 'decoder');
  await choose(page, '#decoder-select', 'neural');
  await openSettings(page, 'text');
  check('back to the neural decoder: the switch works again and says what the sign looks like', !(await page.isDisabled('#dim-check')) && (await page.$eval('#dim-note', (e) => e.textContent)) !== inactive.text);
  rows = await state();
  check('I-2: the row the classic decoder made stays plain after the switch back to the neural decoder (a text is judged by the decoder it came from)', !rows.at(-1).dim && !rows.at(-1).mark, JSON.stringify(rows.slice(-2)));
  await send(7, 300, 'QRZ', 0.5); // closes the classic row, is itself neural
  await page.evaluate(() => window.__cw.transcript.setNow(310));
  rows = await state();
  check('I-2: a row the neural decoder makes after it is dimmed, the classic row before it is not', rows.at(-1).dim && !rows.at(-2).dim, JSON.stringify(rows.slice(-2)));
  // RTTY: the text of the page that was made then is not judged either (the same rule of origin), and the Multi mode shows no dimming
  await setMode(page, 'multi');
  const multi = await page.evaluate(() => ({ note: document.getElementById('dim-note').textContent, disabled: document.getElementById('dim-check').disabled, slot: getComputedStyle(document.querySelector('#decoded-text .row .dim-slot')).display, dimmed: document.querySelectorAll('#decoded-text .row.dim').length }));
  check('the "All" mode: nothing is dimmed (slot gone), the switch is greyed out with a reason of its own', multi.dimmed === 0 && multi.disabled && multi.slot === 'none' && multi.note.length > 20 && multi.note !== inactive.text, JSON.stringify(multi));
  await setMode(page, 'single');
  check('and one signal again: the dimming is back', (await state()).at(-1).dim && !(await page.isDisabled('#dim-check')));
  // 4. the look of a dimmed row: the slot of the sign keeps the text in its place, the callsign and the zone warning keep their colours,
  // the sign is a drawing (not text), the colours are seen in every palette on the ground the page draws the text on
  await closeSettings(page);
  for (const width of [1200, 800, 390]) {
    await page.setViewportSize({ width, height: 700 });
    await page.evaluate(() => window.__cw.transcript.clear());
    await send(10, 400, 'ABCDEFGHIJ', 0.9);
    await send(10, 410, 'ABCDEFGHIJ', 0.4);
    await send(11, 420, 'ABCDEFGHIJ', 0.9);
    await send(11, 430, 'ABCDEFGHIJ', 0.4);
    await page.evaluate(() => window.__cw.transcript.setNow(450));
    const geo = await page.$$eval('#decoded-text .row', (els) => els.map((e) => ({ dim: e.classList.contains('dim'), left: e.querySelector('.txt').getBoundingClientRect().left, time: e.querySelector('.time').getBoundingClientRect().left, h: e.getBoundingClientRect().height, w: e.querySelector('.txt').getBoundingClientRect().width })));
    check(`I-1/U-1 at ${width} px: the text of a dimmed row starts where the text of a plain row does, in the same width and the same height of the row`, geo.length === 4 && geo.filter((g) => g.dim).length === 2 && geo.every((g) => Math.abs(g.left - geo[0].left) < 0.5 && Math.abs(g.time - geo[0].time) < 0.5 && Math.abs(g.h - geo[0].h) < 0.5 && Math.abs(g.w - geo[0].w) < 0.5), JSON.stringify(geo));
  }
  await page.setViewportSize({ width: 1200, height: 700 });
  // the text moves by the slot only when the dimming is switched off (the page of before B2)
  const withSlot = await page.$eval('#decoded-text .row .txt', (e) => e.getBoundingClientRect().left);
  await page.evaluate(() => window.__cw.transcript.setDim(false));
  const noSlot = await page.$eval('#decoded-text .row .txt', (e) => e.getBoundingClientRect().left);
  await page.evaluate(() => window.__cw.transcript.setDim(true));
  check('with the dimming off the rows have no slot (the layout of before B2), with it on every row has one', withSlot - noSlot > 15 && withSlot - noSlot < 30, `${withSlot} ${noSlot}`);
  // the sign: no text in it, not selectable, readable by a screen reader, the copy of the text without it
  const sign = await page.evaluate(() => {
    const row = document.querySelector('#decoded-text .row.dim');
    const mark = row.querySelector('.dim-mark');
    const st = getComputedStyle(mark);
    return { text: mark.textContent, userSelect: st.userSelect, label: mark.getAttribute('aria-label') || '', role: mark.getAttribute('role'), inner: row.innerText, shape: st.borderRadius };
  });
  check('D-4: the sign is a drawn circle with no text, not selectable, with the tooltip as its label; the text of the row has nothing of it', sign.text === '' && sign.userSelect === 'none' && sign.label.length > 5 && sign.role === 'img' && !/[≈◐○●]/.test(sign.inner) && sign.shape !== '0px', JSON.stringify(sign));
  // the callsign keeps its colour and ground, the zone warning keeps its colour, the rest takes the dimmed colour
  const looks = await page.evaluate(() => {
    const rows = [...document.querySelectorAll('#decoded-text .row')];
    const plain = rows.find((r) => !r.classList.contains('dim'));
    const dim = rows.find((r) => r.classList.contains('dim'));
    const put = (row, cls) => {
      const span = document.createElement('span');
      span.className = cls;
      span.textContent = 'DL1ABC';
      row.querySelector('.txt').append(span);
      const st = getComputedStyle(span);
      const look = { color: st.color, bg: st.backgroundColor };
      span.remove();
      return look;
    };
    const out = { callPlain: put(plain, 'k-call'), callDim: put(dim, 'k-call'), zonePlain: put(plain, 'zone-mark'), zoneDim: put(dim, 'zone-mark'), procPlain: put(plain, 'k-proc'), procDim: put(dim, 'k-proc'), uncertainCallDim: put(dim, 'k-call u'), plainText: getComputedStyle(plain.querySelector('.txt span')).color, dimText: getComputedStyle(dim.querySelector('.txt span')).color };
    return out;
  });
  check('P-1: the callsign keeps its colour and its ground in a dimmed row', looks.callDim.color === looks.callPlain.color && looks.callDim.bg === looks.callPlain.bg && looks.callDim.bg !== 'rgba(0, 0, 0, 0)', JSON.stringify(looks));
  check('I-3: the zone warning keeps its colour in a dimmed row', looks.zoneDim.color === looks.zonePlain.color, JSON.stringify(looks));
  check('the text and the procedure words of a dimmed row have the dimmed colour, the doubtful callsign too (its ground stays)', looks.dimText !== looks.plainText && looks.procDim.color === looks.dimText && looks.uncertainCallDim.color === looks.dimText && looks.uncertainCallDim.bg === looks.callPlain.bg, JSON.stringify(looks));
  // contrast in the four palettes, on the ground of the text (`--bg-window`, what the transcript is painted with): the dimmed text is read
  // (3 : 1 and more; 4.5 : 1 where the palette allows it) and seen against the plain text (1.6 : 1 in the contrast and night palettes; T51.4: it was 1.8, the night colour was brightened to 4.5 : 1 for WCAG AA)
  const lum = (rgb) => {
    const [r, g, b] = rgb.match(/[\d.]+/g).slice(0, 3).map(Number).map((v) => { const c = v / 255; return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4; });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
  for (const theme of ['dark', 'light', 'contrast', 'night']) {
    const c = await page.evaluate((th) => {
      document.documentElement.dataset.theme = th;
      const rows = [...document.querySelectorAll('#decoded-text .row')];
      const css = getComputedStyle(document.querySelector('#decoded-text'));
      return { bg: css.backgroundColor, plain: getComputedStyle(rows.find((r) => !r.classList.contains('dim')).querySelector('.txt span')).color, dim: getComputedStyle(rows.find((r) => r.classList.contains('dim')).querySelector('.txt span')).color, faint: getComputedStyle(document.documentElement).getPropertyValue('--text-faint').trim(), mark: getComputedStyle(rows.find((r) => r.classList.contains('dim')).querySelector('.dim-mark')).borderTopColor };
    }, theme);
    const own = theme === 'contrast' || theme === 'night';
    const onBg = ratio(c.dim, c.bg);
    const fromPlain = ratio(c.dim, c.plain);
    check(`D-8/U-3 ${theme}: the dimmed text is read on the ground of the transcript (${onBg.toFixed(2)} : 1) and seen against the plain text (${fromPlain.toFixed(2)} : 1)`, onBg >= 4.5 && (own ? fromPlain >= 1.6 : fromPlain > 1.2), JSON.stringify(c));
    check(`U-3 ${theme}: the sign is read on the ground (${ratio(c.mark, c.bg).toFixed(2)} : 1)`, ratio(c.mark, c.bg) >= 4.5, JSON.stringify(c));
  }
  await page.evaluate(() => { document.documentElement.dataset.theme = 'dark'; });

  // 5. the tooltip: two decimals, halves up in both editions, never the threshold itself
  await page.evaluate(() => window.__cw.transcript.clear());
  await send(12, 600, 'AB', [0.5, 0.75]);
  await send(13, 610, 'ABCDEFG', 0.7);
  await page.evaluate(() => window.__cw.transcript.setNow(650));
  rows = await state();
  check('D-2: the mean 0.625 shows 0.63 and seven times 0.7 (dimmed in f32) shows 0.69, not 0.70', rows.length === 2 && /0[.,]63/.test(rows[0].tip) && /0[.,]69/.test(rows[1].tip) && rows[1].dim, JSON.stringify(rows));

  // 6. D-1: Clear and Undo: the row that was open when the text was cleared is closed with it and is dimmed when it comes back
  await send(20, 700, 'QRZ', 0.3);
  const back = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    const taken = tr.clear();
    tr.setNow(1000);
    tr.restore(taken);
    tr.setNow(2000);
    tr.refreshAllDim();
    return [...document.querySelectorAll('#decoded-text .row')].map((e) => e.classList.contains('dim'));
  });
  check('D-1: after Clear and Undo the row that was open is closed and dimmed', back.length >= 1 && back.at(-1) === true, JSON.stringify(back));
  check('no page errors', page.errors.length === 0, page.errors.join('|'));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
