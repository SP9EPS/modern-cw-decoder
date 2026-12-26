// T43.3d: the wide-band view of an IQ file in the page, in a browser: the panel stands in the place of the waterfall, the index is built
// in the worker, the picture shows the signals where they are, the keys, the mouse and the buttons change the view, the arrows do not
// tune, and the way back (Close) works. The recording is synthetic (two tones, one keyed), made here.
// usage: node tools/web/test-wide-view.mjs (after build.sh). Screenshots: WEB_SHOTS_DIR=docs/results/t433d-shots node tools/web/test-wide-view.mjs
import { start } from './harness.mjs';

/** A 96 kHz float IQ WAV of `seconds`: a steady tone at +10 kHz and a tone at -20 kHz keyed on for one second in two. */
function iqWav(seconds) {
  const rate = 96000;
  const frames = rate * seconds;
  const wav = Buffer.alloc(44 + frames * 8);
  wav.write('RIFF', 0);
  wav.writeUInt32LE(36 + frames * 8, 4);
  wav.write('WAVEfmt ', 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(3, 20);
  wav.writeUInt16LE(2, 22);
  wav.writeUInt32LE(rate, 24);
  wav.writeUInt32LE(rate * 8, 28);
  wav.writeUInt16LE(8, 32);
  wav.writeUInt16LE(32, 34);
  wav.write('data', 36);
  wav.writeUInt32LE(frames * 8, 40);
  let seed = 12345;
  const noise = () => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return (seed / 4294967296 - 0.5) * 0.02; // a little noise: the floor of the picture is a floor, not the rounding of the samples
  };
  for (let i = 0; i < frames; i++) {
    const p1 = (2 * Math.PI * 10000 * i) / rate;
    const p2 = (2 * Math.PI * -20000 * i) / rate;
    const on = Math.floor(i / rate) % 2 === 0 ? 0.2 : 0;
    wav.writeFloatLE(0.2 * Math.cos(p1) + on * Math.cos(p2) + noise(), 44 + i * 8);
    wav.writeFloatLE(0.2 * Math.sin(p1) + on * Math.sin(p2) + noise(), 48 + i * 8);
  }
  return wav;
}

const t = await start('wide-view');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 760 });
  await page.setInputFiles('#open-wav-input', { name: '20261128T120000Z_14025000_linear.wav', mimeType: 'audio/wav', buffer: iqWav(60) });
  await page.waitForFunction(() => window.__cw.wide && window.__cw.wide.state === 'ready' && window.__cw.wide.grid, null, { timeout: 60000 });
  const st = () =>
    page.evaluate(() => {
      const w = window.__cw.wide;
      return { state: w.state, view: w.view, cursor: w.cursor, follow: w.follow, plane: w.plane, grid: !!w.grid, mapGrid: !!w.mapGrid };
    });
  const shown = await page.evaluate(() => ({ wide: !document.getElementById('wide-panel').hidden, wf: !document.getElementById('wf-panel').hidden, iq: !document.getElementById('iq-panel').hidden }));
  check('the wide panel stands in the place of the waterfall; the data of the file start put away (the file says its centre frequency)', shown.wide && !shown.wf && !shown.iq, JSON.stringify(shown));
  await page.click('#wide-info-btn');
  check('the data of the file open at the button', await page.evaluate(() => !document.getElementById('iq-panel').hidden));
  await page.click('#wide-info-btn');
  let s = await st();
  check('the view is the whole file and the whole band', Math.abs(s.view.t1 - 60) < 1e-6 && Math.abs(s.view.f0 + 48000) < 1e-6 && s.grid && s.mapGrid, JSON.stringify(s.view));
  await page.waitForTimeout(800); // the picture of the finished index (the grid at the moment of 'ready' may still be the one of the build)
  const tone = await page.evaluate(() => {
    const g = window.__cw.wide.grid;
    const row = g.codes.slice(Math.floor(g.h / 2) * g.w, Math.floor(g.h / 2) * g.w + g.w);
    let best = 0;
    best = Math.floor(g.w / 2);
    for (let i = Math.floor(g.w / 2); i < g.w; i++) if (row[i] > row[best]) best = i; // the upper half of the band: the steady tone
    return -48000 + ((best + 0.5) * 96000) / g.w;
  });
  check('the steady tone is drawn at +10 kHz of the baseband', Math.abs(tone - 10000) < 1500, `${tone}`);
  await page.waitForTimeout(600); // the picture of the finished index
  await page.shot('wide-whole-pl.png');
  const locks = await page.evaluate(() => ({ one: document.getElementById('mode-one-btn').disabled, many: document.getElementById('mode-many-btn').getAttribute('aria-pressed'), rtty: document.getElementById('mode-rtty-btn').disabled, speed: document.getElementById('wf-speed').disabled, speedTip: document.getElementById('wf-speed').title, contrast: document.getElementById('contrast-range').disabled }));
  check('only the many-signals mode and the audio settings are inactive with the reason', locks.one && locks.rtty && locks.many === 'true' && locks.speed && locks.speedTip === 'nie dotyczy pliku IQ' && !locks.contrast, JSON.stringify(locks));

  // the arrows move the view and do not tune
  const tuneBefore = await page.evaluate(() => document.getElementById('freq-input').value);
  await page.focus('#wide-canvas');
  await page.keyboard.press('+');
  await page.waitForTimeout(150);
  s = await st();
  check('+ zooms the time in (about the middle)', s.view.t1 - s.view.t0 < 45 && Math.abs((s.view.t0 + s.view.t1) / 2 - 30) < 0.5, JSON.stringify(s.view));
  await page.keyboard.press('ArrowDown');
  await page.waitForTimeout(150);
  const s2 = await st();
  check('the arrow moves the view (down = earlier) and the tuning is untouched', s2.view.t0 < s.view.t0 && (await page.evaluate(() => document.getElementById('freq-input').value)) === tuneBefore, JSON.stringify(s2.view));
  const spanBefore = s.view.t1 - s.view.t0;
  await page.keyboard.press('Shift+=');
  await page.waitForTimeout(150);
  s = await st();
  check('a plus with Shift is the time too (the layouts differ in whether a plus needs it)', s.view.t1 - s.view.t0 < spanBefore - 1e-6 && s.view.f1 - s.view.f0 > 96000 - 1, JSON.stringify(s.view));
  await page.keyboard.press(']');
  await page.waitForTimeout(150);
  s = await st();
  check('] zooms the band', s.view.f1 - s.view.f0 < 96000 - 1, JSON.stringify(s.view));
  await page.keyboard.press('0');
  await page.waitForTimeout(150);
  s = await st();
  check('0 shows the whole file', Math.abs(s.view.t1 - 60) < 1e-6 && Math.abs(s.view.f1 - 48000) < 1e-6);

  // the mouse: click = cursor, drag pans, Ctrl+wheel zooms, double click = whole
  const box = await page.locator('#wide-canvas').boundingBox();
  const lay = await page.evaluate(() => ({ w: document.getElementById('wide-canvas').getBoundingClientRect().width }));
  await page.mouse.click(box.x + 200, box.y + 100);
  await page.waitForTimeout(100);
  s = await st();
  check('a click puts the cursor there (later on top)', s.cursor > 40 && s.cursor < 60, `${s.cursor}`);
  await page.mouse.move(box.x + 300, box.y + 100);
  await page.keyboard.down('Control');
  await page.mouse.wheel(0, -300);
  await page.keyboard.up('Control');
  await page.waitForTimeout(250);
  s = await st();
  check('Ctrl and the wheel zoom the time', s.view.t1 - s.view.t0 < 59, JSON.stringify(s.view));
  const before = s.view;
  await page.mouse.move(box.x + 300, box.y + 150);
  await page.mouse.down();
  await page.mouse.move(box.x + 300, box.y + 250, { steps: 4 });
  await page.mouse.up();
  await page.waitForTimeout(250);
  s = await st();
  check('dragging moves the view and stops following', s.view.t0 !== before.t0 && s.follow === false, JSON.stringify([before, s.view]));
  // the button is let go before the worker has answered the last moves: the view ends where the pointer ended all the same
  const from = s.view;
  const way = (100 * (from.t1 - from.t0)) / (await page.evaluate(() => window.__cw.wide.lay().pic.h));
  await page.mouse.move(box.x + 300, box.y + 250);
  await page.mouse.down();
  await page.mouse.move(box.x + 300, box.y + 150, { steps: 4 });
  await page.mouse.up();
  await page.waitForFunction((t0) => Math.abs(window.__cw.wide.view.t0 - t0) < 1e-6, from.t0 - way, { timeout: 5000 }).catch(() => {});
  s = await st();
  check('a quick drag moves the view the whole way of the pointer', from.t0 > way && Math.abs(from.t0 - way - s.view.t0) < 1e-6, `${(from.t0 - s.view.t0).toFixed(3)} s of ${way.toFixed(3)} s`);
  await page.mouse.dblclick(box.x + 300, box.y + 150);
  await page.waitForTimeout(250);
  s = await st();
  check('a double click shows the whole file', Math.abs(s.view.t1 - 60) < 1e-6);

  // the map moves the view; the plane switch changes the picture
  await page.keyboard.press('+');
  await page.keyboard.press('+');
  await page.waitForTimeout(150);
  const beforeMap = (await st()).view;
  await page.mouse.click(box.x + box.width - 12, box.y + 20);
  await page.waitForTimeout(250);
  s = await st();
  check('a click on the map (the end of the file is on top) moves the view there', s.view.t0 > beforeMap.t0 && Math.abs(s.view.t1 - 60) < 1e-6 && s.view.t1 - s.view.t0 < 59, JSON.stringify([beforeMap, s.view]));
  await page.click('#wide-plane-peak');
  await page.waitForTimeout(500);
  s = await st();
  check('the Peaks plane is chosen and the picture comes again', s.plane === 1 && s.grid);
  await page.shot('wide-zoomed-peak-pl.png');
  await page.click('#wide-plane-mean');
  await page.click('#wide-whole');
  await page.waitForTimeout(300);

  // the data panel can be put away; Close gives the waterfall back
  await page.click('#wide-info-btn');
  check('the data of the file can be shown', await page.evaluate(() => !document.getElementById('iq-panel').hidden));
  await page.shot('wide-info-pl.png');
  // U7: with the data open the picture gives it room; the text area and the buttons of the text stay whole above the status bar
  const room = () => page.evaluate(() => {
    const r = (q) => document.querySelector(q).getBoundingClientRect();
    const clear = r('#clear-btn');
    const wrap = r('.transcript-wrap');
    const status = r('#status');
    return { clearTop: clear.top, clearBottom: clear.bottom, wrapBottom: wrap.bottom, wrapH: wrap.height, statusTop: status.top, scroll: document.documentElement.scrollHeight - innerHeight };
  });
  const roomOk = (m) => m.clearTop >= 0 && m.clearBottom <= m.statusTop && m.wrapBottom <= m.statusTop + 1 && m.scroll <= 1;
  const big = await room();
  check('U7: data open at 1200x760: the buttons of the text are whole above the status bar and at least four text rows (4 x 20 px) remain', roomOk(big) && big.wrapH - (big.clearBottom - big.clearTop) >= 80, JSON.stringify(big));
  await page.setViewportSize({ width: 1024, height: 640 });
  await page.waitForTimeout(300);
  const small = await room();
  check('U7: data open at 1024x640: the buttons of the text are whole above the status bar', roomOk(small), JSON.stringify(small));
  await page.setViewportSize({ width: 1200, height: 760 });
  // U11: the title of the data (the program shows it as the title of a window) is centred in the bar and not bold
  const title = await page.evaluate(() => {
    const e = document.getElementById('iq-title').getBoundingClientRect();
    const p = document.getElementById('iq-panel').getBoundingClientRect();
    return { mid: (e.left + e.right) / 2, panelMid: (p.left + p.right) / 2, weight: getComputedStyle(document.getElementById('iq-title')).fontWeight };
  });
  check('U11: the title of the IQ data is centred and has the weight of the other window titles (500)', Math.abs(title.mid - title.panelMid) < 12 && title.weight === '500', JSON.stringify(title));
  await page.click('#iq-close');
  const after = await page.evaluate(() => ({ wide: document.getElementById('wide-panel').hidden, wf: !document.getElementById('wf-panel').hidden, state: window.__cw.wide.state }));
  check('Close shows the waterfall again and frees the index', after.wide && after.wf && after.state === 'closed', JSON.stringify(after));
  check('the modes and the settings are back', await page.evaluate(() => !document.getElementById('mode-one-btn').disabled && !document.getElementById('wf-speed').disabled && document.getElementById('mode-one-btn').getAttribute('aria-pressed') === 'true'));
} catch (e) {
  check('no exception', false, String(e && e.stack ? e.stack : e));
} finally {
  await t.finish();
}
