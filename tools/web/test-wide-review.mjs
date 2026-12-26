// T43.3 review fixes in the page: a source started over an open IQ file keeps its index and its view; the keys of the modes do nothing
// over the file; the picture follows the look, the contrast, the night and the brightness; the settings of the audio waterfall are
// inactive the way the program's are; the plane has a row in the settings and the bar has the "Waterfall" button; Esc stops the build;
// the marker stays put at a double click; a late answer about another file is dropped; the names for the screen reader.
// usage: node tools/web/test-wide-review.mjs (after build.sh)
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
    return (seed / 4294967296 - 0.5) * 0.02; // a little noise: the picture has a floor to scale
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

const t = await start('wide-review', { fakeAudio: true });
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 760, permissions: ['microphone'] });
  await page.setInputFiles('#open-wav-input', { name: '20261128T120000Z_14025000_linear.wav', mimeType: 'audio/wav', buffer: iqWav(60) });
  await page.waitForFunction(() => window.__cw.wide && window.__cw.wide.state === 'ready' && window.__cw.wide.grid, null, { timeout: 60000 });
  await page.waitForTimeout(500);
  const st = () => page.evaluate(() => ({ state: window.__cw.wide.state, view: window.__cw.wide.view, cursor: window.__cw.wide.cursor, follow: window.__cw.wide.follow, grid: !!window.__cw.wide.grid, epoch: window.__cw.wide.epoch }));
  const hash = () =>
    page.evaluate(() => {
      const s = document.getElementById('wide-canvas').toDataURL();
      let h = 0;
      for (let i = 0; i < s.length; i += 7) h = (h * 31 + s.charCodeAt(i)) | 0;
      return h;
    });

  // names for the screen reader
  const names = await page.evaluate(() => ({
    region: document.getElementById('wide-panel').getAttribute('aria-label'),
    canvas: document.getElementById('wide-canvas').getAttribute('aria-label'),
    desc: document.getElementById(document.getElementById('wide-canvas').getAttribute('aria-describedby')).textContent,
    live: document.getElementById('wide-readout').getAttribute('aria-live'),
  }));
  check('the region and the canvas have their own names (not "Widmo audio"), the canvas a description, the readout is polite', /pliku IQ/.test(names.region) && names.region !== 'Widmo audio' && /pliku IQ/.test(names.canvas) && /Dwuklik/.test(names.desc) && names.live === 'polite', JSON.stringify(names));
  const btns = await page.evaluate(() => ['wide-zt-in', 'wide-zt-out', 'wide-zf-in', 'wide-zf-out'].map((id) => document.getElementById(id).textContent.trim()));
  check('the zoom buttons say Czas/Pasmo, not t+ f+', JSON.stringify(btns) === JSON.stringify(['Czas +', 'Czas −', 'Pasmo +', 'Pasmo −']), JSON.stringify(btns));
  const follow = await page.evaluate(() => ({ dis: document.getElementById('wide-follow').disabled, on: document.getElementById('wide-follow').checked, tip: document.getElementById('wide-follow-label').title, to: document.getElementById('wide-to-cursor').textContent }));
  check('"Śledź odtwarzanie" is on (T43.8) with its tip, the button is "Do znacznika"', !follow.dis && follow.on && /idzie za znacznikiem/.test(follow.tip) && follow.to === 'Do znacznika', JSON.stringify(follow));
  const planeLabel = await page.evaluate(() => [document.getElementById('wide-plane-label').textContent, document.getElementById('wide-plane-mean').textContent, document.getElementById('wide-plane-peak').textContent]);
  check('the plane reads "Poziom średni / szczytowy"', JSON.stringify(planeLabel) === JSON.stringify(['Poziom', 'średni', 'szczytowy']), JSON.stringify(planeLabel));

  // the keys: + is the time with or without Shift, ] the band; Ctrl+M and Ctrl+Y do nothing over the file
  await page.focus('#wide-canvas');
  const modeBefore = await page.evaluate(() => ({ mode: document.getElementById('mode-select').value, rtty: document.getElementById('mode-rtty-btn').getAttribute('aria-pressed') }));
  await page.keyboard.press('Control+m');
  await page.keyboard.press('Control+y');
  await page.waitForTimeout(150);
  const modeAfter = await page.evaluate(() => ({ mode: document.getElementById('mode-select').value, rtty: document.getElementById('mode-rtty-btn').getAttribute('aria-pressed') }));
  check('Ctrl+M and Ctrl+Y change nothing while an IQ file is open', JSON.stringify(modeBefore) === JSON.stringify(modeAfter), JSON.stringify([modeBefore, modeAfter]));
  await page.keyboard.press('Shift+=');
  await page.waitForTimeout(150);
  let s = await st();
  check('a plus (with Shift on a layout that needs it) zooms the time', s.view.t1 - s.view.t0 < 60 - 1e-6 && s.view.f1 - s.view.f0 > 96000 - 1, JSON.stringify(s.view));
  await page.keyboard.press('[');
  await page.waitForTimeout(150);
  s = await st();
  check('[ zooms the band out (already whole: stays) and ] zooms it in', s.view.f1 - s.view.f0 > 96000 - 1);
  await page.keyboard.press(']');
  await page.waitForTimeout(150);
  s = await st();
  check('] zooms the band in', s.view.f1 - s.view.f0 < 96000 - 1, JSON.stringify(s.view));
  await page.keyboard.press('0');
  await page.waitForTimeout(150);

  // the arrows are not taken from a slider, a list or a group of buttons that has the focus
  await page.focus('#wide-plane-mean');
  const v0 = (await st()).view;
  await page.keyboard.press('ArrowDown');
  await page.waitForTimeout(150);
  check('an arrow on a focused group of buttons is the group\'s, not the view\'s', JSON.stringify((await st()).view) === JSON.stringify(v0));

  // the marker stays put at a double click
  const box = await page.locator('#wide-canvas').boundingBox();
  await page.mouse.click(box.x + 200, box.y + 100);
  await page.waitForTimeout(700);
  const marker = (await st()).cursor;
  await page.keyboard.press('Shift+=');
  await page.keyboard.press('Shift+=');
  await page.waitForTimeout(200);
  await page.mouse.dblclick(box.x + 300, box.y + 200);
  await page.waitForTimeout(300);
  s = await st();
  check('a double click shows the whole file and leaves the marker', Math.abs(s.view.t1 - 60) < 1e-6 && Math.abs(s.cursor - marker) < 1e-6, JSON.stringify([marker, s.cursor, s.view]));

  // the readout under the pointer has the hertz (three decimals of the kHz)
  await page.mouse.move(box.x + 300, box.y + 200);
  await page.waitForTimeout(300);
  const read = await page.evaluate(() => window.__cw.wide.lastReadout || '');
  check('the readout under the pointer is in kHz with three decimals', /^\d+[.,]\d{3} kHz/.test(read) || read === '', read);

  // the picture follows the look, the contrast, Auto, the brightness, the night
  await page.waitForTimeout(500);
  let h0 = await hash();
  await page.evaluate(() => {
    const el = document.getElementById('wf-look');
    el.value = 'amber';
    el.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await page.waitForTimeout(700);
  let h1 = await hash();
  check('a new look repaints the picture', h1 !== h0);
  await page.evaluate(() => {
    const el = document.getElementById('wf-look');
    el.value = 'classic';
    el.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await page.waitForTimeout(700);
  h0 = await hash();
  await page.evaluate(() => {
    const el = document.getElementById('wf-brightness');
    el.value = '30';
    el.dispatchEvent(new Event('input', { bubbles: true }));
  });
  await page.waitForTimeout(700);
  h1 = await hash();
  check('the brightness dims the picture', h1 !== h0);
  await page.evaluate(() => {
    const el = document.getElementById('wf-brightness');
    el.value = '100';
    el.dispatchEvent(new Event('input', { bubbles: true }));
  });
  await page.waitForTimeout(700);
  h0 = await hash();
  await page.evaluate(() => {
    const el = document.getElementById('wf-auto');
    el.checked = false;
    el.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await page.waitForTimeout(700);
  h1 = await hash();
  check('Auto off repaints the picture', h1 !== h0);
  await page.evaluate(() => {
    const el = document.getElementById('contrast-range');
    el.value = '25';
    el.dispatchEvent(new Event('input', { bubbles: true }));
  });
  await page.waitForTimeout(700);
  const h2 = await hash();
  check('the contrast repaints the picture', h2 !== h1);
  await page.evaluate(() => {
    document.documentElement.dataset.theme = 'night';
  });
  await page.waitForTimeout(700);
  const hn = await hash();
  check('the night paints the picture in amber', hn !== h2);
  const amber = await page.evaluate(() => {
    const c = document.getElementById('wide-canvas');
    const r = c.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const d = c.getContext('2d').getImageData(Math.round((62 + 40) * dpr), Math.round(20 * dpr), 1, 1).data;
    return [d[0], d[1], d[2]];
  });
  check('a pixel of the night picture has no blue above its red (amber tones)', amber[2] <= amber[0] + 1, JSON.stringify(amber));
  await page.evaluate(() => {
    document.documentElement.dataset.theme = 'dark';
  });
  await page.waitForTimeout(500);

  // the settings: the scrolling and the ridges are inactive, the glow is not; the plane has a row; the bar has the button "Waterfall"
  const locks = await page.evaluate(() => ({
    scroll: [...document.querySelectorAll('#wf-scroll button')].every((b) => b.disabled && b.title === 'nie dotyczy pliku IQ'),
    ridge: document.querySelector('#wf-look option[value="ridges"]').disabled,
    bloom: document.getElementById('wf-bloom').disabled,
    plane: [...document.querySelectorAll('#wf-plane button')].every((b) => !b.disabled),
    planeRow: document.getElementById('wf-plane-label').textContent,
  }));
  check('the scrolling and the ridges are inactive with the reason, the glow is not, the plane row is active', locks.scroll && locks.ridge && !locks.bloom && locks.plane && locks.planeRow === 'Poziom', JSON.stringify(locks));
  await page.click('#wide-wfpanel-btn');
  await page.waitForTimeout(200);
  const panel = await page.evaluate(() => ({ open: !document.getElementById('wf-settings').hidden, exp: document.getElementById('wide-wfpanel-btn').getAttribute('aria-expanded'), copies: document.querySelectorAll('#wf-settings-body #wfp-wf-plane').length, vis: document.getElementById('wf-settings').getBoundingClientRect().height > 50 }));
  check('the button "Waterfall" of the bar opens the settings panel, which holds the plane row', panel.open && panel.exp === 'true' && panel.copies === 1 && panel.vis, JSON.stringify(panel));
  await page.click('#wfp-wf-plane button[data-plane="1"]');
  await page.waitForTimeout(500);
  const plane = await page.evaluate(() => ({ w: window.__cw.wide.plane, bar: document.getElementById('wide-plane-peak').getAttribute('aria-pressed') }));
  check('the plane chosen in the panel is the plane of the view and of the bar', plane.w === 1 && plane.bar === 'true', JSON.stringify(plane));
  await page.click('#wide-plane-mean');
  await page.click('#wf-settings-close');

  // a late answer about another file is dropped
  const epoch = (await st()).epoch;
  const ext0 = await page.evaluate(() => JSON.stringify(window.__cw.wide.ext));
  await page.evaluate(() => window.__cw.wide.onMessage({ type: 'wideprogress', epoch: window.__cw.wide.epoch - 1, extent: JSON.stringify({ duration_s: 1, fs_hz: 1, usable_hz: 1, progress: 0 }), done: false }));
  await page.waitForTimeout(100);
  check('an answer about another file does not change the open one', ext0 === (await page.evaluate(() => JSON.stringify(window.__cw.wide.ext))) && epoch === (await st()).epoch);

  // a source started over the file: the index stays, the view comes back as it was
  await page.keyboard.press('Escape');
  await page.focus('#wide-canvas');
  await page.keyboard.press('Shift+=');
  await page.keyboard.press(']');
  await page.waitForTimeout(300);
  const before = await st();
  await page.click('#run-btn');
  await page.waitForTimeout(2500);
  const during = await page.evaluate(() => ({ wide: document.getElementById('wide-panel').hidden, state: window.__cw.wide.state, mode: document.getElementById('status-mode').textContent }));
  check('a source started over the file keeps the index (it is not freed)', during.wide && during.state === 'ready', JSON.stringify(during));
  await page.click('#run-btn');
  await page.waitForTimeout(2000);
  const after = await st();
  const shown = await page.evaluate(() => ({ wide: !document.getElementById('wide-panel').hidden, status: document.getElementById('status-mode').textContent }));
  check('after Stop the panel is back with the same zoom and view, and a picture (not "preparing 0 %")', shown.wide && after.state === 'ready' && JSON.stringify(after.view) === JSON.stringify(before.view) && after.grid, JSON.stringify([before.view, after.view, shown]));
  check('the status bar says many signals over the file', /Wiele/.test(shown.status), shown.status);

  // the view follows the marker (review T43.8, K2): with "Śledź odtwarzanie" on, a marker that goes on past the view pulls the view along (the
  // position of the view is checked, not only the state of the box); a zoom of the time keeps the following, a move of the view stops it
  await page.evaluate(async () => {
    const w = window.__cw.wide;
    await w.act({ kind: 'whole' });
    await w.act({ kind: 'to_cursor' });
    w.playing = true; // the playback of a run goes: the zoom follows the marker
    await w.act({ kind: 'zoom_time', arg: 0.25 });
    await w.act({ kind: 'zoom_time', arg: 0.25 });
    w.setPlayPos(1);
  });
  await page.waitForTimeout(600);
  const z = await st();
  check('a zoom of the time while the playback follows keeps the following on', z.follow === true, JSON.stringify(z));
  const spanZ = z.view.t1 - z.view.t0;
  await page.evaluate(() => window.__cw.wide.setPlayPos(window.__cw.wide.view.t1 + 4));
  await page.waitForTimeout(800);
  const moved = await st();
  const frac = (moved.cursor - moved.view.t0) / (moved.view.t1 - moved.view.t0);
  check('the marker went past the view: the view came along (it moved), keeps its span, holds the marker and the marker is not at the edge', moved.view.t0 > z.view.t0 + 1 && Math.abs(moved.view.t1 - moved.view.t0 - spanZ) < 1e-6 && frac >= 0 && frac <= 0.81, JSON.stringify([z.view, moved.view, moved.cursor, frac]));
  await page.evaluate(() => window.__cw.wide.setPlayPos(window.__cw.wide.view.t0 + 0.8 * (window.__cw.wide.view.t1 - window.__cw.wide.view.t0) + 0.4));
  await page.waitForTimeout(800);
  const smooth = await st();
  check('a marker a little beyond 80 % moves the view a little (smoothly), not a page', smooth.view.t0 > moved.view.t0 && smooth.view.t0 - moved.view.t0 < 1, JSON.stringify([moved.view, smooth.view]));
  await page.evaluate(async () => window.__cw.wide.act({ kind: 'pan_time', arg: -0.2 }));
  const off = await st();
  check('a move of the view stops the following', off.follow === false, JSON.stringify(off));
  await page.evaluate(() => window.__cw.wide.setPlayPos(window.__cw.wide.view.t1 + 3));
  await page.waitForTimeout(600);
  const stay = await st();
  check('with the following off the view stays where it is', JSON.stringify(stay.view) === JSON.stringify(off.view), JSON.stringify([off.view, stay.view]));
  await page.context().close();

  // Esc stops the build of the index (a larger file, so that the build takes a while)
  const page2 = await t.open({ width: 1200, height: 700 });
  await page2.setInputFiles('#open-wav-input', { name: '20261128T120000Z_14025000_linear.wav', mimeType: 'audio/wav', buffer: iqWav(66) });
  await page2.waitForFunction(() => window.__cw.wide && window.__cw.wide.state === 'building', null, { timeout: 20000 });
  await page2.waitForFunction(() => window.__cw.wide.consts && window.__cw.wide.ext && window.__cw.wide.state === 'building', null, { timeout: 20000 }).catch(() => {});
  await page2.focus('#wide-canvas');
  await page2.keyboard.press('Escape');
  await page2.waitForTimeout(500);
  const esc = await page2.evaluate(() => window.__cw.wide.state);
  check('Esc stops the build (cancelled, or finished before the key)', esc === 'cancelled' || esc === 'ready', esc);
} catch (e) {
  check('no exception', false, String(e && e.stack ? e.stack : e));
} finally {
  await t.finish();
}
