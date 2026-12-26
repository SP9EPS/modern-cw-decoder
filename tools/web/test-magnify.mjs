// T50.7: "Magic selection". Part 1 (pure Node): the rules of web/magnify.js (the same vectors as `cw_lang::magnify` of the program), the sound of a selection through the wasm
// (`cw_stretch::magnify`, the code of the program: the hash of crates/cw-web/tests/magnify.rs), the cut of the monitor buffer. Part 2 (Chromium with a fake microphone): the panel,
// the keys, a drag on the waterfall in both directions, the reading of the selection next to the main reading, and the main reading unchanged.
// usage: node tools/web/test-magnify.mjs
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { start } from './harness.mjs';
import { Latest, HeardLog, Refusal, PANEL_W, panelPlace, check as checkSel, compare, cutClip, defaultAround, startNotBefore, makeSelection, nudge, ageFrac, timeAt, lenS, widthHz, centreHz } from '../../web/magnify.js';
import { ReplayBuffer, MonitorCore, RATE } from '../../web/monitor.js';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const pkg = path.join(root, 'web/dist/pkg');
const glue = await import(pathToFileURL(path.join(pkg, 'cw_web.js')).href);
glue.initSync({ module: fs.readFileSync(path.join(pkg, 'cw_web_bg.wasm')) });

let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};

// T50.10 P3: where the panel stands (the vectors of `magnify::panel_place` of the program)
check('P3: no side panel, the corner', JSON.stringify(panelPlace(1100, 0)) === JSON.stringify([8, PANEL_W]));
check('P3: left of a 380 px side panel, 8 px from it, full width where it fits', JSON.stringify(panelPlace(1100, 380)) === JSON.stringify([388, 440]) && 1100 - 388 - 440 >= 0);
check('P3: a narrow free part makes it narrower, not under 280', panelPlace(800, 380)[1] === 404 && panelPlace(600, 380)[1] === 280);
const near = (a, b, e = 1e-9) => Math.abs(a - b) <= e;

// ---- the rules (the vectors of crates/cw-lang/src/magnify.rs) ----
{
  const s = makeSelection(10, 4, 900, 700);
  check('corners come in any order', s.t0 === 4 && s.t1 === 10 && s.fLo === 700 && s.fHi === 900 && near(centreHz(s), 800));
  const d = defaultAround(100, 700);
  check('the default is 6 s and 300 Hz round the tuning', near(lenS(d), 6) && near(widthHz(d), 300) && near(centreHz(d), 700) && d.t1 === 100 && checkSel(d, 0, 100) === null);
  const ok = makeSelection(10, 14, 600, 800);
  check('the limits are refused one by one',
    checkSel(makeSelection(10, 10.3, 600, 800), 0, 20) === Refusal.TooShort &&
      checkSel(makeSelection(0, 21, 600, 800), 0, 30) === Refusal.TooLong &&
      checkSel(makeSelection(10, 14, 600, 620), 0, 20) === Refusal.BandTooNarrow &&
      checkSel(makeSelection(10, 14, 100, 1200), 0, 20) === Refusal.BandTooWide &&
      checkSel(makeSelection(10, 14, 3800, 4000), 0, 20) === Refusal.AboveLimit &&
      checkSel({ t0: 10, t1: 14, fLo: NaN, fHi: 800 }, 0, 20) === Refusal.AboveLimit &&
      checkSel(ok, 12, 20) === Refusal.Expired &&
      checkSel(ok, 0, 10) === Refusal.NoSamples &&
      checkSel(ok, 5, 5) === Refusal.NoSamples &&
      checkSel(ok, 0, 20) === null);
  let k = makeSelection(10, 14, 600, 800);
  k = nudge(k, 2, 0, false, 20);
  check('the right arrow moves the rectangle 0.5 s later, twice', near(k.t0, 11));
  k = nudge(k, 100, 0, false, 20);
  check('never later than the head', near(k.t1, 20));
  k = nudge(k, 0, -3, false, 20);
  check('down arrows move the band 10 Hz each', near(k.fLo, 570));
  k = nudge(k, 0, 1, true, 20);
  check('Shift widens the band 10 Hz each side', near(widthHz(k), 220));
  for (let i = 0; i < 100; i++) {
    k = nudge(k, -1, 0, true, 20);
    k = nudge(k, 0, -1, true, 20);
  }
  check('and shrinks to the limits and not below', lenS(k) >= 0.5 - 1e-9 && widthHz(k) >= 40 - 1e-9);
  for (let i = 0; i < 200; i++) {
    k = nudge(k, 1, 0, true, 20);
    k = nudge(k, 0, 1, true, 20);
    k = nudge(k, 0, 50, false, 20);
  }
  check('and grows to the limits and not above', lenS(k) <= 20 + 1e-9 && widthHz(k) <= 1000 + 1e-9 && k.fHi <= 3900 + 1e-9 && checkSel(k, 0, 20) === null);
  const [a, b] = compare('CQ DX DL1ABC K', 'CQ DX DL1ABD K');
  check('the comparison marks the words that differ', a.filter((w) => w.differs).length === 1 && b.filter((w) => w.differs).length === 1 && a[2].differs && b[2].differs);
  const [a2, b2] = compare('', 'TEST');
  check('an empty reading marks the other', a2.length === 0 && b2[0].differs);
  const early = startNotBefore(defaultAround(3.5, 700), 0, 3.5);
  check('the start does not reach before the buffer', early.t0 === 0 && near(early.t1, 3.5) && checkSel(early, 0, 3.5) === null && checkSel(startNotBefore(defaultAround(0.2, 700), 0, 0.2), 0, 0.2) === Refusal.TooShort);
  const h = new HeardLog();
  [...'CQ DE W1AW'].forEach((c, i) => h.push(10 + i * 0.2, 700, c));
  h.push(10.5, 1500, 'X');
  check('the heard text is what lies in the rectangle', h.textIn(makeSelection(10, 13, 600, 800)) === 'CQ DE W1AW');
  h.push(400, 700, 'K');
  check('the old characters are forgotten', h.textIn(makeSelection(10, 13, 600, 800)) === '');
  const l = new Latest();
  const first = l.advance();
  const second = l.advance();
  check('a late result is dropped', !l.isCurrent(first) && l.isCurrent(second) && !new Latest().isCurrent(0));
  check('the time axis round-trips', [0, 3.3, 27.9].every((t) => near(timeAt(30, ageFrac(30, t, 30), 30), t)));
}

// ---- the cut of the buffer (the vectors of the program's `Core::clip`) ----
{
  const buf = new ReplayBuffer(RATE * 60);
  for (let i = 0; i < RATE * 20; i++) buf.push(i);
  const c = cutClip(buf, RATE, makeSelection(5, 9, 600, 800));
  check('a clip has its margin and the length of the selection', c.len === RATE * 4 && c.lead === 2400 && c.samples.length === 2400 + 32000 + 2400 && c.samples[c.lead] === RATE * 5);
  const small = new ReplayBuffer(RATE * 10);
  for (let i = 0; i < RATE * 30; i++) small.push(i);
  check('an old selection has expired', cutClip(small, RATE, makeSelection(5, 9, 600, 800)).refusal === Refusal.Expired);
  check('one that reaches past the head is cut at it', cutClip(small, RATE, makeSelection(29, 31, 600, 800)).len === RATE);
  check('one in the future has no sound', cutClip(small, RATE, makeSelection(31, 33, 600, 800)).refusal === Refusal.NoSamples);
  const core = new MonitorCore(RATE, { seconds: 60 });
  core.write(Float32Array.from({ length: RATE * 20 }, (_, i) => i), RATE * 20);
  const again = core.clip(makeSelection(5, 9, 600, 800));
  check('the monitor core cuts the same clip and its view has the oldest time', again.len === RATE * 4 && core.view().oldestS === 0 && core.view().headS === 20);
}

// ---- the sound through the wasm: the hash of crates/cw-web/tests/magnify.rs ----
{
  const x = Float32Array.from({ length: RATE * 3 }, (_, i) => {
    const v = Number((BigInt(i) * 1103515245n + 12345n) % 2147483648n);
    return Math.fround(v / 2147483648 - 0.5);
  });
  const play = glue.magnify_render(x, 2400, RATE * 2, 650, 750, 600, 0.5);
  const bits = new Uint32Array(play.buffer, play.byteOffset, play.length);
  let h = 2166136261;
  for (const v of bits) h = Math.imul(h ^ v, 16777619) >>> 0;
  check('the sound of a selection is the program\'s, bit for bit (hash of the native test)', play.length === 32000 && h === 2272093734, `${h}`);
  const again = glue.magnify_render(x, 2400, RATE * 2, 650, 750, 600, 0.5);
  check('and the same twice', again.every((v, i) => v === play[i]));
  const slow = glue.magnify_render(x, 2400, RATE * 2, 650, 750, NaN, 0.35);
  check('35 % is 1/0.35 as long', Math.abs(slow.length / (RATE * 2) - 1 / 0.35) < 0.02);
}

// ---- the page ----
const t = await start('magnify', { fakeAudio: true });
try {
  const page = await t.open({ width: 1100, height: 700 });
  await page.click('#ws-learn-btn');
  await page.evaluate(() => window.__cwTest.start());
  await page.waitForFunction(() => window.__cw.state === 'running' && window.__cw.monitor && window.__cw.monitor.view, null, { timeout: 15000 });
  const press = (key, extra = {}) =>
    page.evaluate(([k, x]) => {
      const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...x });
      document.body.dispatchEvent(e);
      return e.defaultPrevented;
    }, [key, extra]);
  const ui = () => page.evaluate(() => {
    const m = window.__cwTest.magnify();
    return { open: m.open, sel: m.sel, clip: !!m.clip, reread: m.reread, refusal: m.refusal, playing: !!m.source, speed: m.speedIdx };
  });
  check('the panel is hidden before Z', await page.isHidden('#mg-panel'));
  await page.waitForTimeout(8000);
  const text0 = await page.evaluate(() => window.__cwTest.text());
  check('Z opens the panel', (await press('z')) === true && (await page.isVisible('#mg-panel')));
  // T50.10 P3: the panel stands left of the side panel (the queue and the rows of the Radar stay visible), or in the corner without one
  const place = await page.evaluate(() => {
    const p = document.getElementById('mg-panel').getBoundingClientRect();
    const side = document.getElementById('side');
    const r = side.hidden ? null : side.getBoundingClientRect();
    return { right: p.right, left: p.left, sideLeft: r && r.width > 0 ? r.left : null, vw: window.innerWidth };
  });
  check('the panel does not cover the side panel', place.left >= 0 && (place.sideLeft === null ? place.right <= place.vw - 7 : place.right <= place.sideLeft - 7), JSON.stringify(place));
  // T61.2: the panel takes the focus when it opens (a screen reader announces the dialog), and Tab stays among its controls first
  check('Z gives the focus to the panel', await page.evaluate(() => document.activeElement && document.activeElement.id === 'mg-panel'));
  await page.keyboard.press('Tab');
  check('Tab goes to the first control of the panel', await page.evaluate(() => !!document.activeElement.closest('#mg-panel') && document.activeElement.id !== 'mg-panel'));
  let s = await ui();
  check('with the last 6 s round the tuning', s.open && s.sel && Math.abs(s.sel.fHi - s.sel.fLo - 300) < 1e-6 && Math.abs(s.sel.t1 - s.sel.t0 - 6) < 1e-6, JSON.stringify(s.sel));
  const l0 = await page.textContent('#mg-sel');
  check('the line says how long and what band', /6\.0/.test(l0) && /Hz/.test(l0), l0);
  const before = s.sel;
  await press('ArrowLeft');
  await press('ArrowUp');
  s = await ui();
  check('the arrows move the rectangle (0.5 s earlier, 10 Hz higher)', Math.abs(before.t0 - s.sel.t0 - 0.5) < 1e-6 && Math.abs(s.sel.fLo - before.fLo - 10) < 1e-6);
  await press('ArrowRight', { shiftKey: true });
  await press('ArrowUp', { shiftKey: true });
  const grown = (await ui()).sel;
  check('Shift with an arrow resizes it', grown.t1 - grown.t0 > 6 - 1e-6 && Math.abs(grown.fHi - grown.fLo - 320) < 1e-6, JSON.stringify(grown));
  // Enter confirms: the monitor cuts the sound, the worker makes it and reads it
  check('Enter is taken', (await press('Enter')) === true);
  await page.waitForFunction(() => window.__cwTest.magnify().clip !== null, null, { timeout: 10000 });
  await page.waitForFunction(() => window.__cwTest.magnify().reread !== null, null, { timeout: 20000 });
  s = await ui();
  check('the selection was cut and read again', s.clip && (typeof s.reread === 'string' || (s.reread && s.reread.error === undefined)), JSON.stringify(s.reread));
  check('the main reading is the same (nothing was written into it)', (await page.evaluate(() => window.__cwTest.text())).startsWith(text0));
  check('the two readings stand side by side', (await page.isVisible('#mg-orig')) && (await page.isVisible('#mg-new')));
  // the speed key
  await press('s');
  s = await ui();
  check('S takes the next speed', s.speed === 1);
  check('Space is taken', (await press(' ')) === true);
  // a drag on the waterfall makes a rectangle (the vertical view)
  const box = await page.evaluate(() => {
    const r = document.getElementById('waterfall').getBoundingClientRect();
    return { x: r.left, y: r.top, w: r.width, h: r.height };
  });
  await page.mouse.move(box.x + box.w * 0.15, box.y + 5);
  await page.mouse.down();
  await page.mouse.move(box.x + box.w * 0.22, box.y + 25, { steps: 4 });
  await page.mouse.move(box.x + box.w * 0.3, box.y + 45, { steps: 4 });
  await page.mouse.up();
  await page.waitForTimeout(300);
  s = await ui();
  check('a drag makes a rectangle in the band of the drag', s.sel && s.sel.fHi > s.sel.fLo && s.sel.t1 > s.sel.t0 && s.sel.fLo > 300 && s.sel.fHi < 1400, JSON.stringify(s.sel));
  // a new speed while the selection is read makes the sound again and does not end the reading (review M50)
  await page.waitForFunction(() => window.__cwTest.magnify().clip !== null, null, { timeout: 10000 });
  await press('s');
  await page.waitForFunction(() => window.__cwTest.magnify().reread !== null, null, { timeout: 20000 });
  check('a new speed during the reading leaves the reading to end', (await ui()).reread !== null);
  // the picture and the time and frequency map back and forth, in both directions
  for (const horizontal of [false, true]) {
    if (horizontal) await page.evaluate(() => window.__cw.wf.setOrientation(true));
    await page.waitForTimeout(300);
    const r = await page.evaluate(() => {
      const wf = window.__cw.wf;
      const c = wf.canvas.getBoundingClientRect();
      const out = [];
      for (const [dt, hz] of [[2, 700], [5, 500], [10, 900]]) {
        const head = wf.headS();
        const p = wf.posOf(head - dt, hz);
        if (!p) continue;
        const q = wf.tfAt(c.left + p.x, c.top + p.y, true);
        out.push({ dt, hz, t: head - q.t, f: q.hz, row: wf.columnS() });
      }
      return out;
    });
    check(`the pixel and the (time, Hz) map back and forth, ${horizontal ? 'horizontal' : 'vertical'} view`, r.length > 0 && r.every((o) => Math.abs(o.t - o.dt) <= o.row + 1e-6 && Math.abs(o.f - o.hz) <= 1), JSON.stringify(r));
  }
  await page.evaluate(() => window.__cw.wf.setOrientation(false));
  // the keys of the tuning do not move while the panel is open: an arrow moves the rectangle only
  const tuning = await page.inputValue('#freq-input');
  await press('ArrowRight');
  check('an arrow does not tune while the panel is open', (await page.inputValue('#freq-input')) === tuning);
  // Esc closes
  check('Esc closes the panel and forgets the rectangle', (await press('Escape')) === true && (await page.isHidden('#mg-panel')) && (await ui()).sel === null);
  check('the focus does not fall on the body at the close', await page.evaluate(() => document.activeElement && document.activeElement !== document.body && !document.getElementById('mg-panel').contains(document.activeElement)));
  // a selection that has left the buffer is refused with a sentence
  await press('z');
  await page.evaluate(() => {
    const m = window.__cwTest.magnify();
    m.sel = { t0: -50, t1: -45, fLo: 600, fHi: 800 };
  });
  await press('Enter');
  s = await ui();
  const note = await page.textContent('#mg-note');
  check('a selection that has left the buffer is refused with a sentence', s.refusal === 'Expired' && note.length > 3 && !(await page.isHidden('#mg-note')), `${s.refusal}: ${note}`);
  await press('Escape');
  // the menu item
  await page.evaluate(() => document.getElementById('wf-menu-magnify').click());
  check('the menu of the waterfall opens it too', (await ui()).open);
  // the stop ends the monitor: the selection of its stream is forgotten (review M50, as the program)
  await page.evaluate(() => window.__cwTest.stop());
  await page.waitForTimeout(300);
  check('the stop closes the panel and forgets the rectangle', !(await ui()).open && (await ui()).sel === null && (await page.isHidden('#mg-panel')));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
} finally {
  await t.browser.close();
  await t.server.close();
}
// (not `t.finish()`: it knows only the checks of the harness, and these are counted here, with those made before the page)
console.log(failures === 0 ? 'ALL PASS (magnify)' : `${failures} FAILED (magnify)`);
process.exit(failures === 0 ? 0 : 1);
