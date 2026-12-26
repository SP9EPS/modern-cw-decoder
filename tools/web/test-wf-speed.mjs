// T38.16, D-4, UX38-1, UX38-13: the speed of the waterfall. The unit of the speed is shown in the language of the page (no
// "undefined"); each direction keeps its own speed (horizontal 8 columns a second, FUNC6.3; vertical 16 rows, T39.66), the slider and + / -
// change the one of the direction on the screen, and the speeds survive a change of the direction.
// usage: node tools/web/test-wf-speed.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';

const t = await start('wf-speed');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 800, lang: 'pl' });
  const speedOut = () => page.textContent('#speed-out');
  const slider = () => page.evaluate(() => Number(document.getElementById('wf-speed').value));
  const setOrient = (v) =>
    page.evaluate((o) => {
      const sel = document.getElementById('wf-orient');
      sel.value = o;
      sel.dispatchEvent(new Event('change'));
    }, v);
  const setSlider = (n) =>
    page.evaluate((x) => {
      const s = document.getElementById('wf-speed');
      s.value = String(x);
      s.dispatchEvent(new Event('input'));
    }, n);
  const press = (key) =>
    page.evaluate((k) => {
      document.body.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    }, key);
  const stored = (k) => page.evaluate((key) => localStorage.getItem(`cw.${key}`), k);

  await openSettings(page, 'text');
  const vertical = await slider();
  check('D-4, T39.66: the vertical picture starts at 16 rows a second', vertical === 16, `${vertical}`);
  const outV = await speedOut();
  check('UX38-1: the speed text has no "undefined" and the unit of the language (pl: w./s)', !/undefined/.test(outV) && outV.trim().endsWith('w./s'), JSON.stringify(outV));
  await closeSettings(page);

  await openSettings(page, 'text');
  await setSlider(5);
  check('D-4: the slider changes the vertical speed', (await slider()) === 5 && (await stored('wfspeedv')) === '5', `${await slider()} ${await stored('wfspeedv')}`);
  check('D-4: the horizontal speed is not written: whoever has not chosen one has the default', (await stored('wfspeed')) === null, `${await stored('wfspeed')}`);
  check('UX38-13: the Polish unit reads "5 w./s" (no inflection)', (await speedOut()).trim() === '5 w./s', JSON.stringify(await speedOut()));

  await setOrient('horizontal');
  check('D-4: the horizontal view shows its own speed (8 columns a second, FUNC6.3)', (await slider()) === 8, `${await slider()}`);
  await setSlider(7);
  check('D-4: the slider changes the horizontal speed', (await stored('wfspeed')) === '7' && (await stored('wfspeedv')) === '5');
  await setOrient('vertical');
  check('D-4: back to the vertical view, its 5 is back', (await slider()) === 5, `${await slider()}`);
  await closeSettings(page);

  // the keys + and - change the speed of the direction on the screen: the picture is drawn once a clip has been decoded
  await page.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
  await page.waitForTimeout(300);
  await press('+');
  check('D-4: + changes the vertical speed (5 to 6)', (await stored('wfspeedv')) === '6', `${await stored('wfspeedv')}`);
  check('D-4: + leaves the horizontal speed alone', (await stored('wfspeed')) === '7');
  check('the unit after + has no "undefined"', !/undefined/.test(await speedOut()));
  // UX38b-5, CR38b-7: a decoder row merged into the column being made changes no column; the picture is drawn again when a flash
  // lights or goes out (the lit set changes), not at every merged row
  const merged = await page.evaluate(() => {
    const wf = window.__cw.wf;
    const cols = wf.g.cols;
    const bytes = new Uint8Array(new Float32Array(cols).fill(-80).buffer);
    const realAdd = wf.addRow;
    const wasEdge = wf.anim.edge;
    let lit = false;
    wf.addRow = () => 0; // a row merged into the column being made
    wf.anim.edge = true;
    wf.flashTones = () => [1000];
    wf.flashLit = () => lit;
    wf.litSig = undefined;
    wf.dirty = false;
    wf.addDb(bytes); // the first merged row: the state is new
    const first = wf.dirty;
    wf.dirty = false;
    wf.addDb(bytes); // the same state again
    const same = wf.dirty;
    lit = true;
    wf.dirty = false;
    wf.addDb(bytes); // the flash lights up
    const lights = wf.dirty;
    wf.dirty = false;
    wf.anim.edge = false;
    lit = false;
    wf.addDb(bytes); // the flash is off: nothing to draw
    const off = wf.dirty;
    delete wf.flashTones;
    delete wf.flashLit;
    wf.addRow = realAdd;
    wf.anim.edge = wasEdge;
    wf.litSig = undefined;
    return { first, same, lights, off };
  });
  check('UX38b-5: a merged row redraws when a flash lights up', merged.lights === true, JSON.stringify(merged));
  check('CR38b-7: a merged row with the same lit flashes does not redraw', merged.same === false, JSON.stringify(merged));
  check('UX38b-5: a merged row with the flash off needs no redraw', merged.off === false, JSON.stringify(merged));
  // T39.64: the range reaches 31 (nearly every decoder row), and at a speed of M the vertical picture makes M rows a second,
  // measured in real time: decoder rows at 31.25 a second go in, the rows of the history are counted
  check('T39.64: the slider of the speed goes up to 31', (await page.evaluate(() => document.getElementById('wf-speed').max)) === '31');
  for (const m of [8, 16, 31]) {
    await openSettings(page, 'text');
    await setSlider(m);
    await closeSettings(page);
    const rate = await page.evaluate(async (secs) => {
      const wf = window.__cw.wf;
      const cols = wf.g.cols;
      let pushes = 0;
      const real = wf.history.push.bind(wf.history);
      wf.history.push = (...a) => {
        pushes++;
        return real(...a);
      };
      const t0 = performance.now();
      let n = 0;
      const row = new Float32Array(cols).fill(-80);
      await new Promise((res) => {
        const tick = () => {
          const el = (performance.now() - t0) / 1000;
          while (n < Math.floor(el * 31.25)) {
            wf.addDb(new Uint8Array(row.buffer.slice(0)));
            n++;
          }
          if (el >= secs) res();
          else setTimeout(tick, 8);
        };
        tick();
      });
      wf.history.push = real;
      return { perS: pushes / secs, vertical: !wf.horizontal };
    }, 4);
    check(`T39.64: vertical at speed ${m} makes ${m} rows a second (measured ${rate.perS.toFixed(2)})`, rate.vertical && Math.abs(rate.perS - m) <= Math.max(0.5, m * 0.04), JSON.stringify(rate));
  }
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
  // T39.66, FUNC6.3: whoever has a speed stored keeps it (the default is only for whoever has none)
  const old = await t.open({ width: 1200, height: 800, lang: 'pl', storage: { wfspeedv: '8', wfspeed: '4' } });
  await openSettings(old, 'text');
  const speedOf = () => old.evaluate(() => Number(document.getElementById('wf-speed').value));
  check('T39.66: a stored vertical speed of 8 stays 8', (await speedOf()) === 8, `${await speedOf()}`);
  await old.evaluate(() => {
    const sel = document.getElementById('wf-orient');
    sel.value = 'horizontal';
    sel.dispatchEvent(new Event('change'));
  });
  check('FUNC6.3: a stored horizontal speed of 4 stays 4', (await speedOf()) === 4, `${await speedOf()}`);
  check('no page errors (stored speed)', old.errors.length === 0, old.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
