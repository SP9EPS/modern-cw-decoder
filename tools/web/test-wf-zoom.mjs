// FUNC8.3: zooming and moving the ordinary waterfall on the page (web/waterfall-zoom.js, web/waterfall.js); the program: crates/cw-app/src/wf_zoom.rs. The
// arithmetic of the view is held by test-zoom.mjs. Here: the gestures, the keys and the buttons, that a click tunes as before (P5), that the frequency stays
// under the pointer (P6), the finer picture and its past, and the letters after a gesture (P9).
// usage: node tools/web/test-wf-zoom.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('wf-zoom');
const { check } = t;
const near = (a, b, by = 1e-6) => a.length === b.length && a.every((x, i) => Math.abs(x - b[i]) <= by);
const view = (page) => page.evaluate(() => window.__cw.wf.shownView());
const setView = (page, v) => page.evaluate((v) => window.__cw.wf.setZoom(v), v);
const freq = (page) => page.evaluate(() => Number(document.getElementById('freq-input').value));
const drawn = (page) => page.evaluate(() => new Promise((ok) => requestAnimationFrame(() => requestAnimationFrame(ok))));
/** Plays `seconds` of the tones `hz`, keyed half a second on and half off, with a little noise. */
const play = (page, hz, seconds) =>
  page.evaluate(async ([tones, seconds]) => {
    let s = 7;
    const noise = () => ((s = (s * 48271) % 2147483647) / 2147483647) * 2 - 1;
    const x = Float32Array.from({ length: 48000 * seconds }, (_, i) => {
      const at = i / 48000;
      return (at % 1 < 0.5 ? 0.1 : 0) * tones.reduce((a, f) => a + Math.sin(2 * Math.PI * f * at), 0) + 0.002 * noise();
    });
    await window.__cwTest.feedPcm(x, 48000, { config: { mode: 'fixed', freq_hz: tones[0] } });
  }, [hz, seconds]);
const allMade = (page) => page.waitForFunction(() => window.__cw.wf.fine.cols.every((c) => c.seq === 0 || c.done), null, { timeout: 5000 }).then(() => true, () => false);

try {
  for (const horizontal of [false, true]) {
    const way = horizontal ? 'horizontal' : 'vertical';
    const page = await t.open({ width: 1200, height: 800, storage: { wforient: way, wfspan: 'wide', ws: 'ragchew' } });
    const box = await page.locator('#waterfall').boundingBox();
    await drawn(page);
    const pic = await page.evaluate(() => window.__cw.wf.picBox);
    /** The point of the page at a part of the frequencies that are seen. */
    const at = (frac) => (horizontal ? { x: box.x + 400, y: box.y + pic.t + frac * (pic.b - pic.t) } : { x: box.x + pic.l + frac * (pic.r - pic.l), y: box.y + pic.t + 30 });
    const size = horizontal ? pic.b - pic.t : pic.r - pic.l;
    const under = (v, p) => v[0] + ((horizontal ? p.y - box.y - pic.t : p.x - box.x - pic.l) / size) * (v[1] - v[0]);
    const drag = async (a, b) => {
      await page.mouse.move(a.x, a.y);
      await page.mouse.down();
      await page.mouse.move(b.x, b.y, { steps: 6 });
      await page.mouse.up();
    };

    // P5: a click at a thousand places in four views tunes to the frequency at that place, in steps of 5 Hz
    const wrong = await page.evaluate(async ([lo, hi]) => {
      const { wf } = window.__cw;
      const field = document.getElementById('freq-input');
      const out = [];
      for (const v of [[621.3, 721.3], [601.3, 801.3], [300, 1200], [199.21875, 3996.09375]]) {
        const r = wf.canvas.getBoundingClientRect();
        for (let i = 0; i < 1000; i++) {
          wf.setZoom(v);
          wf.signs = []; // (a click on a sign at the edge tunes nothing)
          const frac = (i + 0.5) / 1000;
          const e = new MouseEvent('click', { bubbles: true });
          const along = lo + frac * (hi - lo);
          Object.defineProperties(e, { clientX: { value: r.left + (wf.horizontal ? 400 : along) }, clientY: { value: r.top + (wf.horizontal ? along : 30) } });
          field.value = '0';
          wf.canvas.dispatchEvent(e);
          // the decoder rounds it: its answer comes as a message
          while (window.__cw.tuneWaiters.size > 0) await new Promise((ok) => window.__cw.worker.addEventListener('message', ok, { once: true }));
          await null;
          const five = Math.round((v[0] + frac * (v[1] - v[0])) / 5) * 5;
          const want = five < 200 || five > 3500 ? 0 : five;
          if (Number(field.value) !== want) out.push([v[0], i, Number(field.value), want]);
        }
      }
      return out;
    }, horizontal ? [pic.t, pic.b] : [pic.l, pic.r]);
    check(`${way}: P5: 4 x 1000 clicks tune to the place that was clicked`, wrong.length === 0, JSON.stringify(wrong.slice(0, 5)));

    // Ctrl and the wheel zoom about the pointer, and the page does not zoom
    await page.fill('#freq-input', '700');
    await page.evaluate(() => document.getElementById('freq-input').dispatchEvent(new Event('change', { bubbles: true })));
    await page.evaluate(() => document.activeElement.blur());
    await page.evaluate(() => {
      window.__left = [];
      window.addEventListener('wheel', (e) => window.__left.push(e.defaultPrevented));
    });
    await setView(page, [500, 900]);
    const p = at(0.3);
    await page.mouse.move(p.x, p.y);
    const before = under(await view(page), p);
    await page.keyboard.down('Control');
    let worst = 0;
    for (let i = 0; i < 4; i++) {
      await page.mouse.wheel(0, -100);
      await drawn(page);
      const v = await view(page);
      worst = Math.max(worst, (Math.abs(under(v, p) - before) / (v[1] - v[0])) * size);
    }
    const close = await view(page);
    check(`${way}: Ctrl and the wheel zoom in`, close[1] - close[0] < 200, JSON.stringify(close));
    check(`${way}: P6: the frequency under the pointer stays there`, worst <= 1, `${worst.toFixed(3)} px`);
    check(`${way}: and tune nothing`, (await freq(page)) === 700);
    // at the edge of the band the view stops there, and the whole band is the end
    await setView(page, [199.21875, 399.21875]);
    const low = at(0.9);
    await page.mouse.move(low.x, low.y);
    await page.mouse.wheel(0, 100);
    await drawn(page);
    const edge = await view(page);
    check(`${way}: zooming out at the edge of the band stays in it`, near([edge[0]], [199.21875]) && edge[1] > 420, JSON.stringify(edge));
    for (let i = 0; i < 16; i++) await page.mouse.wheel(0, 100);
    await drawn(page);
    check(`${way}: the farthest view is the whole band`, near(await view(page), [199.21875, 3996.09375]) && (await page.getAttribute('#wf-out', 'aria-disabled').then((x) => x === 'true')) && (await page.getAttribute('#wf-quick [data-span="full"]', 'aria-pressed')) === 'true');
    await page.keyboard.up('Control');
    check(`${way}: Ctrl and the wheel do not zoom the page`, await page.evaluate(() => window.__left.length >= 20 && window.__left.every(Boolean)));

    // a drag moves the picture, and the click that ends it tunes nothing
    await setView(page, [600, 800]);
    await drag(at(0.6), at(0.4));
    const moved = await view(page);
    check(`${way}: a drag moves the picture with the pointer`, Math.abs(moved[0] - 640) <= 200 / size && near([moved[1] - moved[0]], [200]), JSON.stringify(moved));
    check(`${way}: and tunes nothing`, (await freq(page)) === 700, `${await freq(page)}`);
    await drag(at(0.5), { x: box.x + 500, y: box.y + box.height + 150 });
    check(`${way}: nor does one that ends outside the picture`, (await freq(page)) === 700);
    await setView(page, [600, 800]);
    const little = at(0.6);
    await drag(little, { x: little.x + 2, y: little.y + 1 });
    await page.waitForFunction(() => Number(document.getElementById('freq-input').value) !== 700, null, { timeout: 3000 }).catch(() => {});
    check(`${way}: a movement of two pixels is a click`, Math.abs((await freq(page)) - 720) <= 5 && near(await view(page), [600, 800]), `${await freq(page)}`);

    // the wheel alone tunes; the view goes with the tone when that comes near its edge
    await page.mouse.move(at(0.5).x, at(0.5).y);
    const f0 = await freq(page);
    await page.mouse.wheel(0, -100);
    await page.waitForTimeout(100);
    check(`${way}: the wheel alone tunes, and the view stays`, (await freq(page)) === f0 + 10 && near(await view(page), [600, 800]), `${await freq(page)}`);
    for (let i = 0; i < 12; i++) await page.mouse.wheel(0, -100);
    await page.waitForTimeout(150);
    const [followed, tone] = [await view(page), await freq(page)];
    check(`${way}: the view goes with the tone`, followed[0] > 600 && followed[1] >= tone + 20 && near([followed[1] - followed[0]], [200]), `${tone} in ${JSON.stringify(followed)}`);

    // the arrow at the edge shows the station that is heard
    await setView(page, [1500, 1700]);
    await drawn(page);
    const arrow = await page.evaluate(() => window.__cw.wf.arrowBox);
    if (arrow) await page.mouse.click(box.x + (arrow[0] + arrow[2]) / 2, box.y + (arrow[1] + arrow[3]) / 2);
    check(`${way}: a click on the arrow at the edge shows the station that is heard`, arrow !== null && near(await view(page), [tone - 100, tone + 100]) && (await freq(page)) === tone, `${JSON.stringify(arrow)} ${JSON.stringify(await view(page))}`);

    // the keys and the buttons
    const press = (key) => page.keyboard.press(key);
    await press('Control+ArrowUp');
    check(`${way}: Ctrl+up: closer, about the station`, near(await view(page), [tone - 200 / 3, tone + 200 / 3]));
    await page.click('#wf-out');
    check(`${way}: the button −: as before`, near(await view(page), [tone - 100, tone + 100]));
    await press('Control+ArrowRight');
    check(`${way}: Ctrl+right: a fifth up the band`, near(await view(page), [tone - 60, tone + 140]));
    check(`${way}: none of the three spans is pressed, and the range is told`, (await page.locator('#wf-quick [aria-pressed="true"]').count()) === 0 && (await page.textContent('#wf-seen')) === `widać ton ${tone - 60}–${tone + 140} Hz, szerokość 200 Hz`, await page.textContent('#wf-seen'));
    for (let i = 0; i < 3; i++) await page.click('#wf-in').catch(() => {});
    check(`${way}: the closest view is 100 Hz`, near([(await view(page)).reduce((a, b) => b - a)], [100]) && (await page.getAttribute('#wf-in', 'aria-disabled').then((x) => x === 'true')));
    await press('Control+Home');
    check(`${way}: Ctrl+Home: the span that was chosen`, near(await view(page), [200, 2000]) && (await page.textContent('#wf-seen')) === '');
    await setView(page, [600, 800]);
    await page.click('#wf-quick [data-span="wide"]');
    check(`${way}: a click on the span that is chosen goes back to it`, near(await view(page), [200, 2000]) && (await page.getAttribute('#wf-quick [data-span="wide"]', 'aria-pressed')) === 'true');
    await page.focus('#my-call-input').catch(() => {});
    // the menu of the right button
    const here = at(0.5);
    await page.mouse.click(here.x, here.y, { button: 'right' });
    await page.click('#wf-menu-zoom');
    check(`${way}: "Zoom in here" shows 200 Hz about the place`, near(await view(page), [1000, 1200], 1800 / size), JSON.stringify(await view(page)));
    // RTTY has both tones in sight, in the view that is stored too; a change between CW and RTTY ends the zoom
    await setView(page, [600, 800]);
    await page.evaluate(() => window.__cw.wf.setTones([1000, 1170]));
    const span = await view(page);
    await setView(page, [600, 700]);
    const [both, stored] = [await view(page), await page.evaluate(() => window.__cw.wf.zoom)];
    check(`${way}: RTTY has both tones in sight, and that view is the one that is kept`, both[0] <= 970 && both[1] >= 1200 && near(both, stored), JSON.stringify([both, stored]));
    check(`${way}: + is out when the two tones fill the picture, not at 100 Hz`, near([both[1] - both[0]], [230]) && (await page.getAttribute('#wf-in', 'aria-disabled').then((x) => x === 'true')));
    await page.click('#wf-out');
    check(`${way}: and − is at once a step out`, near([(await view(page)).reduce((a, b) => b - a)], [345]) && !(await page.getAttribute('#wf-in', 'aria-disabled').then((x) => x === 'true')));
    await page.evaluate(() => window.__cw.wf.setTones(null));
    check(`${way}: a change between CW and RTTY ends the zoom`, near(span, [200, 2000]) && near(await view(page), [200, 2000]) && (await page.evaluate(() => window.__cw.wf.zoom)) === null);

    // the finer picture: the sound of before the first zoom, and what comes while zoomed
    await page.evaluate(() => window.__cw.wf.setZoom(null));
    await play(page, [660, 700], 5);
    await setView(page, [600, 800]);
    check(`${way}: the first zoom has a past`, (await allMade(page)) && (await page.evaluate(() => window.__cw.wf.fine.seq >= 15 && window.__cw.wf.fine.cols.filter((c) => c.done).length === Math.min(256, window.__cw.wf.fine.seq))));
    const first = await page.evaluate(() => window.__cw.wf.fine.seq);
    await play(page, [660, 700], 5); // a new session while zoomed
    const all = await allMade(page);
    const count = await page.evaluate(() => window.__cw.wf.fine.seq);
    check(`${way}: a new session goes on in the zoomed picture`, all && count >= first + 15 && near(await view(page), [600, 800]), `${first} then ${count}`);
    const seen = await page.evaluate(() => {
      const { fine } = window.__cw.wf;
      const n = fine.piece.cols;
      const [a, b] = fine.part([600, 800]);
      const cell = (hz) => Math.round((a + ((hz - 600) / 200) * (b - a)) * n - 0.5);
      let [rows, apart] = [0, 0];
      for (const c of fine.cols) {
        if (!c.seq) continue;
        const at = (c.seq % 256) * n;
        const [low, mid, high] = [660, 680, 700].map((hz) => fine.db[at + cell(hz)]);
        if (Math.min(low, high) < -45) continue; // between two marks
        rows += 1;
        if (Math.min(low, high) - mid >= 6) apart += 1;
      }
      return { rows, apart };
    });
    check(`${way}: two stations 40 Hz apart are two traces`, seen.rows >= 15 && seen.apart >= 0.95 * seen.rows, JSON.stringify(seen));
    const same = await page.evaluate(async () => {
      const { fine } = window.__cw.wf;
      const was = fine.db.slice();
      for (const c of fine.cols) c.done = c.seq === 0;
      fine.tell();
      await new Promise((ok) => {
        const wait = () => (fine.cols.every((c) => c.done || c.seq === 0) ? ok() : setTimeout(wait, 5));
        wait();
      });
      return fine.db.every((v, i) => v === was[i]);
    });
    check(`${way}: a column that came live is the one that is made of the sound that was kept`, same);

    // "Magic selection": a drag marks, Ctrl and the wheel still zoom
    await press('z');
    await page.evaluate(() => (window.__cw.wf.headS = () => 20)); // the clock of a running reception
    await drag(at(0.3), { x: at(0.5).x - (horizontal ? 60 : 0), y: at(0.5).y + (horizontal ? 0 : 20) });
    check(`${way}: with "Magic selection" open a drag marks`, near(await view(page), [600, 800]) && (await page.evaluate(() => window.__cw.wf.select !== null)));
    await page.keyboard.down('Control');
    await page.mouse.wheel(0, -100);
    await page.keyboard.up('Control');
    await drawn(page);
    check(`${way}: and Ctrl with the wheel zooms`, (await view(page)).reduce((a, b) => b - a) < 190);
    check(`${way}: no error on the page`, page.errors.length === 0, page.errors.join(' | '));
    await page.context().close();
  }

  // P9: the letters of before a gesture are back within a second of its end, and are never gone in between
  for (const way of ['horizontal', 'vertical']) {
    const page = await t.open({ width: 1200, height: 800, storage: { wforient: way, wfspan: 'cw', ws: 'dx' } });
    await page.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
    await page.waitForFunction(() => window.__cw.wf.wordSpots.length > 0, null, { timeout: 5000 }).catch(() => {});
    const texts = () => page.evaluate(() => window.__cw.wf.wordSpots.map((s) => s.letters.map((l) => l.text).join('')));
    // (all of them: the last ones come a moment after the sound has ended)
    let words = await texts();
    for (let still = 0, i = 0; still < 5 && i < 100; i++) {
      await page.waitForTimeout(100);
      const now = await texts();
      still = now.join(' ') === words.join(' ') ? still + 1 : 0;
      words = now;
    }
    const r = await page.evaluate(async () => {
      const { wf } = window.__cw;
      const least = [];
      for (let i = 0; i <= 20; i++) {
        wf.setZoom([300 + i * 10, 1200 - i * 25]);
        await new Promise((ok) => requestAnimationFrame(ok));
        wf.draw();
        least.push(wf.wordSpots.length);
      }
      const end = performance.now();
      while (performance.now() - end < 3000 && !(wf.wordsView && Math.abs(wf.wordsView.lo - 500) < 0.01 && Math.abs(wf.wordsView.hi - 700) < 0.01)) {
        await new Promise((ok) => requestAnimationFrame(ok));
        least.push(wf.wordSpots.length);
      }
      return { least: Math.min(...least), ms: performance.now() - end };
    });
    await drawn(page);
    const after = await texts();
    check(`${way}: P9: the letters are back within a second of the gesture`, words.length > 0 && r.ms <= 1000 && words.every((w) => after.includes(w)), `${words.length} words, ${Math.round(r.ms)} ms: ${words.join(' ')} -> ${after.join(' ')}`);
    check(`${way}: and do not vanish during it`, r.least > 0, `at least ${r.least}`);
    await page.context().close();
  }

  // the axis in the radio's kHz: neighbours read differently, do not meet and stand whole on the canvas, also when the dial is not round
  for (const [size, wforient] of [[1200, 'vertical'], [1200, 'horizontal'], [360, 'vertical'], [360, 'horizontal']]) {
    const bad = [];
    for (const khz of ['7029.437', '14030.05', '50100.005']) {
      const page = await t.open({ width: size, height: 700, storage: { wforient, ws: 'ragchew', rig_source: 'manual', rig_manual: khz, rig_axis: '1' } });
      for (const width of [100, 200, 500, 890]) {
        await setView(page, [421, 421 + width]);
        await drawn(page);
        const { all, seen, w } = await page.evaluate(() => ({ all: window.__cwTest.axisLabels(), seen: window.__cw.wf.axisDrawn, w: window.__cw.wf.canvas.clientWidth }));
        const meet = (a, b) => a.left < b.right && b.left < a.right && (wforient === 'vertical' || (a.top < b.bottom - 0.1 && b.top < a.bottom - 0.1));
        const fine = all.length >= 2 && all.every((l) => Math.abs(Number(l) - Number(khz)) < 5) && new Set(all).size === all.length
          && seen.every((a, i) => a.left >= 0 && a.right <= w + 0.5 && seen.slice(i + 1).every((b) => !meet(a, b))) && (wforient === 'horizontal' || seen.length === all.length);
        if (!fine) bad.push([khz, width, all, seen]);
      }
      await page.context().close();
    }
    check(`${wforient}, ${size} pixels: the axis in kHz tells neighbours apart`, bad.length === 0, JSON.stringify(bad).slice(0, 700));
  }

  // fingers
  const page = await t.open({ width: 360, height: 640, touch: true, storage: { wfspan: 'wide' } });
  const box = await page.locator('#waterfall').boundingBox();
  const cdp = await page.context().newCDPSession(page);
  const touch = (type, points) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: points.map(([x, y], id) => ({ x: box.x + x, y: box.y + y, id })) });
  const strip = () => page.evaluate(() => document.querySelector('.wf-bar').offsetHeight);
  const oneRow = await strip();
  await touch('touchStart', [[150, 30], [210, 30]]);
  for (let i = 1; i <= 6; i++) await touch('touchMove', [[150 - 15 * i, 30], [210 + 15 * i, 30]]);
  await touch('touchEnd', []);
  await drawn(page);
  const wide = await view(page);
  check('two fingers zoom about the place between them', near([wide[1] - wide[0]], [450], 5) && Math.abs((wide[0] + wide[1]) / 2 - 1100) < 6, JSON.stringify(wide));
  check('and the page does not', await page.evaluate(() => window.visualViewport.scale === 1));
  check('they tune nothing', (await freq(page)) === 600);
  await touch('touchStart', [[200, 30]]);
  for (let i = 1; i <= 6; i++) await touch('touchMove', [[200 - 12 * i, 31]]);
  await touch('touchEnd', []);
  await drawn(page);
  const side = await view(page);
  check('one finger sideways moves the picture', Math.abs(side[0] - wide[0] - (72 / 360) * 450) < 8, JSON.stringify(side));
  check('and tunes nothing', (await freq(page)) === 600);
  await touch('touchStart', [[200, 20]]);
  for (let i = 1; i <= 4; i++) await touch('touchMove', [[201, 20 + 10 * i]]);
  await touch('touchEnd', []);
  await drawn(page);
  check('one finger down does not move it', near(await view(page), side));
  check('the strip stays one row while zoomed, with the short range', (await strip()) === oneRow && /^\d+–\d+ Hz$/.test(await page.textContent('#wf-seen')), await page.textContent('#wf-seen'));
  await page.tap('#wf-quick [data-span="wide"]');
  check('a button goes back, and the strip is one row again', near(await view(page), [200, 2000]) && (await strip()) === oneRow);
  check('no error on the page', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, e.stack);
}
await t.finish();
