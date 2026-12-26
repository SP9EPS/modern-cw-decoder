// T18.1: the waterfall of the page: rows from the decoder, axis, tuning by click and wheel,
// contrast, height by work area. usage: node tools/web/test-waterfall.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { setMode, withSettings } from './ui.mjs';

const t = await start('waterfall');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700 });
  check('the waterfall canvas exists', (await page.$('canvas#waterfall')) !== null);
  const geo = await page.evaluate(() => window.__cw.loaded.geometry);
  check('geometry comes from the decoder', geo.cols === 486 && geo.axis[0].label === '200' && geo.axis.at(-1).label.endsWith(' Hz'), JSON.stringify(geo.axis.map((a) => a.label)));

  // decode the clip: rows arrive while it plays
  await setMode(page, 'fixed');
  const r = await page.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
  const info = await page.evaluate(() => window.__cwTest.waterfallInfo());
  check('rows were added to the waterfall', info.rows >= Math.floor(3.5 * r.audioS), `${info.rows} rows for ${r.audioS.toFixed(1)} s (4 columns per second by default, T38.16)`);
  await page.waitForTimeout(300);
  const lit = await page.evaluate(() => {
    const c = document.getElementById('waterfall');
    const d = c.getContext('2d').getImageData(0, 0, c.width, c.height - 18).data;
    let n = 0;
    for (let i = 0; i < d.length; i += 4) if (d[i] + d[i + 1] + d[i + 2] > 30) n++;
    return n;
  });
  check('the canvas is not empty', lit > 5000, `${lit} lit pixels`);

  // the tone of the clip (600 Hz) is a bright column: find the column with the most bright pixels. Not the green channel:
  // with the automatic level (T39.3) the tone sits at the top of the palette, where green falls (orange), so a green sum
  // moves to the skirts of the tone; the count of bright pixels (R+G+B > 300) is the same with the level on and off.
  const peakHz = await page.evaluate(() => {
    const c = document.getElementById('waterfall');
    const g = window.__cw.loaded.geometry;
    const d = c.getContext('2d').getImageData(0, 0, c.width, c.height - 18).data;
    const sums = new Float64Array(c.width);
    for (let y = 0; y < c.height - 18; y++) for (let x = 0; x < c.width; x++) {
      const i = (y * c.width + x) * 4;
      if (d[i] + d[i + 1] + d[i + 2] > 300) sums[x] += 1;
    }
    let best = 0;
    for (let x = 0; x < c.width; x++) if (sums[x] > sums[best]) best = x;
    const frac = (best + 0.5) / c.width;
    return (frac - g.frac_at_zero) / g.frac_per_hz;
  });
  check('the keyed tone is drawn at 600 Hz', Math.abs(peakHz - 600) < 15, `${peakHz.toFixed(0)} Hz`);

  // click = tuning
  const box = await page.locator('#waterfall').boundingBox();
  const xOf = (hz) => box.x + (geo.frac_at_zero + hz * geo.frac_per_hz) * box.width;
  await page.mouse.click(xOf(800), box.y + 40);
  await page.waitForFunction(() => Math.abs(Number(document.getElementById('freq-input').value) - 800) <= 5, null, { timeout: 5000 }).catch(() => {});
  const f1 = Number(await page.inputValue('#freq-input'));
  check('a click at the 800 Hz position sets the frequency field to 800 +/- 5', Math.abs(f1 - 800) <= 5, `${f1}`);

  // wheel: 10 Hz, Shift 50 Hz, up is higher
  await page.mouse.move(xOf(800), box.y + 40);
  await page.mouse.wheel(0, -100);
  await page.waitForFunction((want) => Number(document.getElementById('freq-input').value) === want, f1 + 10, { timeout: 5000 }).catch(() => {});
  check('wheel up: +10 Hz', Number(await page.inputValue('#freq-input')) === f1 + 10, `${await page.inputValue('#freq-input')} from ${f1}`);
  await page.keyboard.down('Shift');
  await page.mouse.wheel(0, 100);
  await page.keyboard.up('Shift');
  await page.waitForFunction((want) => Number(document.getElementById('freq-input').value) === want, f1 - 40, { timeout: 5000 }).catch(() => {});
  check('Shift + wheel down: -50 Hz', Number(await page.inputValue('#freq-input')) === f1 - 40, `${await page.inputValue('#freq-input')} from ${f1}`);

  // many signals: a click switches to following that signal
  await setMode(page, 'multi');
  await page.mouse.click(xOf(700), box.y + 40);
  await page.waitForFunction(() => document.getElementById('mode-select').value === 'single', null, { timeout: 5000 }).catch(() => {});
  check('in many-signals mode a click switches to following a signal', (await page.inputValue('#mode-select')) === 'single' && Math.abs(Number(await page.inputValue('#freq-input')) - 700) <= 5);

  // T39.61: the part above 3500 Hz is dimmed and a click there tunes nothing (the tuning stays, the status bar says so);
  // in the many-signals mode the click does not switch the mode either
  await setMode(page, 'multi');
  await page.evaluate(() => { document.getElementById('status-note').textContent = ''; });
  await page.mouse.click(xOf(3800), box.y + 40);
  await page.waitForTimeout(400);
  check('a click above 3500 Hz tunes nothing and keeps the many-signals mode', (await page.inputValue('#mode-select')) === 'multi' && Math.abs(Number(await page.inputValue('#freq-input')) - 700) <= 5, `${await page.inputValue('#mode-select')} ${await page.inputValue('#freq-input')}`);
  check('... and the status bar names the range and the tuning that stays', /200–3500 Hz, zostaje \d+ Hz/.test(await page.textContent('#status-note')), await page.textContent('#status-note'));
  await setMode(page, 'fixed');
  // the mouse still stands at 3800 Hz: its label is drawn over the part that is measured
  await page.mouse.move(5, 5);
  await page.waitForTimeout(300);
  const dimmed = await page.evaluate(([fx0, fx1]) => {
    const c = document.getElementById('waterfall');
    const d = c.getContext('2d').getImageData(0, 0, c.width, c.height - 18).data;
    const mean = (x0, x1) => {
      let sum = 0;
      let n = 0;
      for (let y = 0; y < c.height - 18; y += 3) for (let x = Math.floor(x0 * c.width); x < Math.floor(x1 * c.width); x++) { const i = (y * c.width + x) * 4; sum += d[i] + d[i + 1] + d[i + 2]; n++; }
      return sum / n;
    };
    return { inside: mean(fx0 - 0.01, fx0), outside: mean(fx1 + 0.005, fx1 + 0.015) };
  }, [geo.frac_at_zero + 3500 * geo.frac_per_hz, geo.frac_at_zero + 3500 * geo.frac_per_hz]);
  check('the part above 3500 Hz is not brighter than the part under it (dimmed)', dimmed.outside <= dimmed.inside + 1, JSON.stringify(dimmed));
  // the note of a tuning beyond the narrow view: arrow and frequency (parity with the program's `off_view_text`)
  const notes = await page.evaluate(async () => {
    const { offViewText } = await import('./waterfall.js');
    return [offViewText(1.4, 2500, false), offViewText(-0.2, 250, false), offViewText(1.4, 2500, true), offViewText(-0.2, 250, true), offViewText(0.5, 800, false), offViewText(0, 300, false)];
  });
  // the arrow of a tuning outside the picture stands in every mode but many signals (single, fixed), the edge flash only in single
  const arrowState = await page.evaluate(() => {
    const sel = document.getElementById('mode-select');
    const out = {};
    for (const mode of ['single', 'fixed', 'multi']) {
      sel.value = mode;
      sel.dispatchEvent(new Event('change'));
      out[mode] = [window.__cw.wf.tuneHz, window.__cw.wf.flashHz];
    }
    sel.value = 'single';
    sel.dispatchEvent(new Event('change'));
    return out;
  });
  const f = Number(await page.inputValue('#freq-input'));
  check('arrow of a tuning outside the view: single and fixed have it, multi not; the flash only in single', arrowState.single[0] === f && arrowState.single[1] === f && arrowState.fixed[0] === f && arrowState.fixed[1] === null && arrowState.multi[0] === null && arrowState.multi[1] === null, JSON.stringify(arrowState));
  check('off-view note: right, left, down, up, none inside', JSON.stringify(notes) === JSON.stringify(['→ 2500 Hz', '← 250 Hz', '↓ 2500 Hz', '↑ 250 Hz', null, null]), JSON.stringify(notes));

  // the marker text, in single mode with the band
  await setMode(page, 'fixed');
  await page.fill('#freq-input', '600');
  await page.dispatchEvent('#freq-input', 'change');

  // contrast slider changes the colours of new rows
  const sample = async (db) => {
    await withSettings(page, 'text', async () => {
      await page.fill('#contrast-range', String(db));
      await page.dispatchEvent('#contrast-range', 'input');
    });
    await page.click('#clear-btn');
    await page.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
    await page.waitForTimeout(300);
    return page.evaluate(() => {
      const c = document.getElementById('waterfall');
      const d = c.getContext('2d').getImageData(0, 0, c.width, c.height - 18).data;
      let s = 0;
      for (let i = 0; i < d.length; i += 4) s += d[i] + d[i + 1] + d[i + 2];
      return s;
    });
  };
  const narrow = await sample(25);
  const wide = await sample(70);
  check('a narrower contrast range is brighter', narrow > wide, `${narrow} vs ${wide}`);
  await withSettings(page, 'text', async () => {
    await page.fill('#contrast-range', '45');
    await page.dispatchEvent('#contrast-range', 'input');
  });

  // heights by work area
  const heights = {};
  for (const ws of ['ragchew', 'contest', 'dx']) {
    await page.click(`[data-ws="${ws}"]`);
    heights[ws] = (await page.locator('#waterfall').boundingBox()).height;
  }
  check('height by work area: 110 / 150 / 190 px of the panel, the canvas (image + axis) 26 px lower (U1)', heights.ragchew === 84 && heights.contest === 124 && heights.dx === 164, JSON.stringify(heights));
  // T39.40: the horizontal view of the Ragchew area is taller (170 px of image + axis); back to the vertical view afterwards
  const spanBefore = await page.inputValue('#wf-span');
  await page.evaluate(() => { const s = document.getElementById('wf-orient'); s.value = 'horizontal'; s.dispatchEvent(new Event('change')); });
  await page.click('[data-ws="ragchew"]');
  const hHeight = (await page.locator('#waterfall').boundingBox()).height;
  check('T39.40: the horizontal ragchew panel is 170 px, the canvas 26 px lower (U1)', hHeight === 144, String(hHeight));
  await page.evaluate(() => { const s = document.getElementById('wf-orient'); s.value = 'vertical'; s.dispatchEvent(new Event('change')); });
  // the horizontal view starts on the wide span (T39.12): the span is put back as it was
  await page.evaluate((v) => { const s = document.getElementById('wf-span'); s.value = v; s.dispatchEvent(new Event('change')); }, spanBefore);
  await page.click('[data-ws="ragchew"]');
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));

  // I6: the brightness of the picture (the night): the rows are the same, the picture is dimmer, the markers stay
  const dim = await page.evaluate(() => {
    const w = window.__cw.wf;
    const c = document.getElementById('waterfall');
    const sum = () => {
      w.draw();
      const d = c.getContext('2d').getImageData(0, 0, c.width, c.height - 18).data;
      let n = 0;
      for (let i = 0; i < d.length; i += 4) n += d[i] + d[i + 1] + d[i + 2];
      return n;
    };
    w.setMarkers([], null);
    const rows = w.rowsAdded;
    w.setBrightness(1);
    const bright = sum();
    w.setBrightness(0.5);
    const half = sum();
    w.setBrightness(1);
    return { bright, half, same: rows === w.rowsAdded };
  });
  check('I6: half brightness halves the light of the picture and changes no rows', dim.same && dim.half < dim.bright * 0.6 && dim.half > dim.bright * 0.4, JSON.stringify(dim));
  await withSettings(page, 'text', async () => {
    await page.fill('#wf-brightness', '40');
    await page.dispatchEvent('#wf-brightness', 'input');
  });
  check('I6: the slider in the Appearance tab sets and keeps it', (await page.evaluate(() => window.__cw.wf.brightness)) === 0.4 && (await page.evaluate(() => localStorage.getItem('cw.wfdim'))) === '40');
  await page.evaluate(() => {
    document.getElementById('wf-brightness').value = '100';
    document.getElementById('wf-brightness').dispatchEvent(new Event('input'));
  });

  // U7: the label of a marker stands clear of its line (it used to be drawn across it: "6|00 Hz")
  const clear = await page.evaluate(async () => {
    const w = window.__cw.wf;
    const c = document.getElementById('waterfall');
    const dpr = window.devicePixelRatio || 1;
    w.off.getContext('2d').fillStyle = '#000';
    w.off.getContext('2d').fillRect(0, 0, w.off.width, w.off.height); // a black picture: only the markers are lit
    w.setMarkers([{ hz: 600, label: '600 Hz', alarm: false }, { hz: 685, label: '', plain: true }], null);
    w.draw();
    const px = Math.round(w.viewFracOfHz(600) * c.width);
    const d = c.getContext('2d').getImageData(0, 0, c.width, c.height - 18 * dpr).data;
    const lit = (x, y) => d[(y * c.width + x) * 4] + d[(y * c.width + x) * 4 + 1] + d[(y * c.width + x) * 4 + 2] > 60;
    let between = 0;
    let text = 0;
    for (let y = 1; y < 15 * dpr; y++) {
      for (let x = px + 2 * dpr; x <= px + 4 * dpr; x++) if (lit(x, y)) between++;
      for (let x = px + 6 * dpr; x < px + 40 * dpr; x++) if (lit(x, y)) text++;
    }
    const line = lit(px, 40 * dpr) || lit(px - 1, 40 * dpr);
    return { between, text, line, px };
  });
  check('U7: the line is drawn and the label starts clear of it', clear.line && clear.between === 0 && clear.text > 20, JSON.stringify(clear));
  // the label of the space tone of the RTTY pair is its letter alone (it was "undefinedS": the plain marker had no arrow)
  const spaceText = await page.evaluate(() => {
    const w = window.__cw.wf;
    const ctx = document.getElementById('waterfall').getContext('2d');
    const texts = [];
    const orig = ctx.fillText;
    ctx.fillText = function (t, ...rest) {
      texts.push(String(t));
      return orig.call(this, t, ...rest);
    };
    w.setMarkers([{ hz: 600, label: 'M', alarm: false }, { hz: 770, label: 'S', plain: true }], null);
    w.draw();
    ctx.fillText = orig;
    return texts;
  });
  check('RTTY: the label of the space tone is "S", no "undefined" in any label', spaceText.includes('S') && !spaceText.some((s) => s.includes('undefined')), JSON.stringify(spaceText));
  await page.evaluate(() => window.__cw.wf.setMarkers([], null));

  // RTTY (L3, decisions 8 and 9): a click puts the MARK tone at the click (NOR: the lower one, REV: the upper one);
  // a click that would put a tone out of band is rejected, nothing is fitted; the wheel moves both tones together
  await page.click('#mode-rtty-btn');
  await page.waitForFunction(() => document.getElementById('mode-rtty-btn').getAttribute('aria-pressed') === 'true');
  await page.mouse.click(xOf(1500), box.y + 40);
  const mark1 = Number(await page.inputValue('#freq-input'));
  const tones1 = await page.evaluate(() => window.__cw.wf.markers.map((m) => m.hz));
  check('RTTY: a click puts the mark tone at the click (NOR: the space tone 170 Hz above)', Math.abs(mark1 - 1500) <= 5 && Math.abs(tones1[0] - mark1) < 1e-9 && Math.abs(tones1[1] - (mark1 + 170)) < 1e-9, `${mark1} ${tones1}`);
  await page.check('#rtty-reverse', { force: true }).catch(async () => {
    await page.evaluate(() => { const c = document.getElementById('rtty-reverse'); c.checked = true; c.dispatchEvent(new Event('change')); });
  });
  await page.mouse.click(xOf(1500), box.y + 40);
  const tones2 = await page.evaluate(() => window.__cw.wf.markers.map((m) => m.hz));
  const mark2 = Number(await page.inputValue('#freq-input'));
  check('RTTY: reversed, the mark is the upper tone and the click is on it', Math.abs(mark2 - 1500) <= 5 && Math.abs(tones2[0] - mark2) < 1e-9 && Math.abs(tones2[1] - (mark2 - 170)) < 1e-9, `${mark2} ${tones2}`);
  await page.evaluate(() => { const c = document.getElementById('rtty-reverse'); c.checked = false; c.dispatchEvent(new Event('change')); });
  await page.evaluate(() => {
    document.getElementById('rtty-shift').value = '850';
    document.getElementById('rtty-center').value = '2210';
    document.getElementById('rtty-shift').dispatchEvent(new Event('change'));
  });
  const before850 = await page.evaluate(() => [document.getElementById('rtty-center').value, document.getElementById('rtty-shift').value]);
  await page.mouse.click(xOf(3700), box.y + 40);
  const after850 = await page.evaluate(() => [document.getElementById('rtty-center').value, document.getElementById('rtty-shift').value]);
  check('RTTY 850 Hz: a click at 3700 Hz is rejected (nothing changes, nothing is fitted)', before850.join() === after850.join() && (await page.textContent('#status-note')) === 'ton poza pasmem', `${before850} ${after850} ${await page.textContent('#status-note')}`);
  await page.mouse.move(xOf(1500), box.y + 40);
  const c0 = Number(await page.inputValue('#rtty-center'));
  await page.mouse.wheel(0, -100);
  await page.waitForFunction((want) => Number(document.getElementById('rtty-center').value) === want, c0 + 10, { timeout: 5000 }).catch(() => {});
  check('RTTY: the wheel moves both tones together (+10 Hz)', Number(await page.inputValue('#rtty-center')) === c0 + 10);
  await page.evaluate(() => {
    document.getElementById('rtty-shift').value = '170';
    document.getElementById('rtty-shift').dispatchEvent(new Event('change'));
  });
  await page.click('#mode-one-btn');
  await page.context().close();

  // T39.12: the quick choice on the picture is the span setting (both agree), and the horizontal view starts on the wide CW span
  const quick = await t.open({ width: 1200, height: 700 });
  check('T39.12: the quick choice shows the chosen span (whole band at the start)', (await quick.getAttribute('#wf-quick button[data-span="full"]', 'aria-pressed')) === 'true');
  await quick.click('#wf-quick button[data-span="cw"]');
  check('T39.12: a quick choice sets the span of the Appearance tab and of the picture', (await quick.inputValue('#wf-span')) === 'cw' && (await quick.getAttribute('#wf-quick button[data-span="cw"]', 'aria-pressed')) === 'true' && (await quick.evaluate(() => window.__cwTest.waterfallInfo() !== null)));
  await quick.evaluate(() => {
    document.getElementById('wf-span').value = 'full';
    document.getElementById('wf-span').dispatchEvent(new Event('change'));
  });
  check('T39.12: the Appearance tab sets it back and the quick choice follows', (await quick.getAttribute('#wf-quick button[data-span="full"]', 'aria-pressed')) === 'true');
  await quick.evaluate(() => {
    document.getElementById('wf-orient').value = 'horizontal';
    document.getElementById('wf-orient').dispatchEvent(new Event('change'));
  });
  check('T39.12: the horizontal view starts on the wide CW span (not the whole band)', (await quick.inputValue('#wf-span')) === 'wide' && (await quick.isVisible('#wf-quick')) && (await quick.evaluate(() => document.getElementById('wf-panel').classList.contains('horizontal'))));
  await quick.evaluate(() => {
    document.getElementById('wf-span').value = 'cw';
    document.getElementById('wf-span').dispatchEvent(new Event('change'));
  });
  await quick.evaluate(() => {
    document.getElementById('wf-orient').value = 'vertical';
    document.getElementById('wf-orient').dispatchEvent(new Event('change'));
  });
  check('T39.12: a span the user chose is kept when the direction changes', (await quick.inputValue('#wf-span')) === 'cw');
  await quick.close();

  // the scene for the screenshot
  const shotPage = await t.open({ width: 1200, height: 700 });
  await setMode(shotPage, 'fixed');
  await shotPage.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  await shotPage.click('[data-ws="dx"]');
  await shotPage.waitForTimeout(400);
  await shotPage.shot('t181-waterfall.png');
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
