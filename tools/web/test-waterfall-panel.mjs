// T39.23, T39.28: the settings panel of the waterfall in the page is a floating panel that opens at the right edge of the window
// under the button, is dragged by its head and stays on the screen; it does not block the page:
// the button of the picture opens and closes it (with its state stored), the page stays usable with it open, Esc closes it only
// while the keyboard focus is in it, and every change in it applies at once (the controls of the Appearance tab are the same
// settings). usage: node tools/web/test-waterfall-panel.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { setMode } from './ui.mjs';

const t = await start('waterfall-panel');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700 });
  await setMode(page, 'fixed');
  await page.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
  await page.waitForTimeout(300);

  const hidden = () => page.evaluate(() => document.getElementById('wf-settings').hidden);
  check('the panel is closed at the start, and its button says so', (await hidden()) === true && (await page.getAttribute('#wf-panel-btn', 'aria-expanded')) === 'false');
  check('the button of the picture has a name and a tooltip', (await page.textContent('#wf-panel-btn')).trim().length > 0 && (await page.getAttribute('#wf-panel-btn', 'title')));

  // open: a floating panel beside the picture, with the controls of the waterfall
  await page.click('#wf-panel-btn');
  check('the button opens the panel', (await hidden()) === false && (await page.getAttribute('#wf-panel-btn', 'aria-expanded')) === 'true');
  const box = await page.locator('#wf-settings').boundingBox();
  const view = page.viewportSize();
  check('the panel is a small window, not the whole page', box.width <= 360 && box.height < view.height * 0.8, JSON.stringify(box));
  check('the panel holds the waterfall settings (look, presets, animation, span, direction)', (await page.locator('#wf-settings select, #wf-settings [data-wf-preset], #wf-settings #wfp-wf-scroll button').count()) >= 8);
  // T39.28: one close control (the cross of the head), at the right edge, under the button
  const geo = await page.evaluate(() => {
    const p = document.getElementById('wf-settings').getBoundingClientRect();
    const b = document.getElementById('wf-panel-btn').getBoundingClientRect();
    return { right: p.right, top: p.top, width: p.width, bottom: p.bottom, btnBottom: b.bottom, vw: innerWidth, vh: innerHeight };
  });
  check('the panel opens at the right edge of the window, under the button', Math.abs(geo.right - (geo.vw - 4)) < 1.5 && Math.abs(geo.top - (geo.btnBottom + 4)) < 1.5, JSON.stringify(geo));
  const stored = await page.evaluate(() => localStorage.getItem('cw.wfpanel'));
  check('the open state is stored', stored === '1', `${stored}`);

  // non-modal: the rest of the page takes clicks while the panel is open
  await page.click('#ws-contest-btn');
  check('a click outside the panel works (the work area changes)', (await page.getAttribute('#ws-contest-btn', 'aria-pressed')) === 'true');
  check('the panel stays open after a click outside', (await hidden()) === false);
  const covered = await page.evaluate(() => {
    const p = document.getElementById('wf-settings').getBoundingClientRect();
    // beside the panel: at its left (the panel opens at the right edge of the window, T39.28)
    const hit = document.elementFromPoint(p.left - 12, p.top + p.height / 2);
    return hit && !hit.closest('#wf-settings');
  });
  check('no backdrop covers the page beside the panel', covered === true);

  const closes = await page.evaluate(() => [...document.querySelectorAll('#wf-settings button')].filter((b) => /zamknij|close|✕/i.test(b.textContent + ' ' + (b.getAttribute('aria-label') || ''))).map((b) => b.textContent.trim()));
  check('one close control only (the cross in the head)', closes.length === 1 && closes[0] === '✕', JSON.stringify(closes));

  // T39.28: dragged by its head; a drag past the edge stops at the edge
  const headAt = async (dx, dy) => {
    const r = await page.locator('#wf-settings-head').boundingBox();
    return { x: r.x + 40, y: r.y + r.height / 2, dx, dy };
  };
  const h0 = await headAt();
  const b0 = await page.locator('#wf-settings').boundingBox();
  await page.mouse.move(h0.x, h0.y);
  await page.mouse.down();
  await page.mouse.move(h0.x - 120, h0.y + 40, { steps: 6 });
  await page.mouse.up();
  const b1 = await page.locator('#wf-settings').boundingBox();
  check('the head drags the panel', Math.abs(b1.x - (b0.x - 120)) < 2 && Math.abs(b1.y - (b0.y + 40)) < 2, `${JSON.stringify(b0)} -> ${JSON.stringify(b1)}`);
  const h1 = await headAt();
  await page.mouse.move(h1.x, h1.y);
  await page.mouse.down();
  await page.mouse.move(5000, 5000, { steps: 6 });
  await page.mouse.up();
  const b2 = await page.locator('#wf-settings').boundingBox();
  check('a drag past the corner stops inside the window', b2.x + b2.width <= view.width - 3 && b2.y + b2.height <= view.height - 3 && b2.x >= 0 && b2.y >= 0, JSON.stringify(b2));
  await page.mouse.move(h0.x, h0.y);
  await page.mouse.down();
  await page.mouse.move(h0.x, h0.y + 10, { steps: 2 });
  await page.mouse.up();
  check('the panel is still open after a drag', (await hidden()) === false);

  // a change in the panel applies at once and is the setting of the Appearance tab
  const before = await page.evaluate(() => {
    const c = document.getElementById('waterfall');
    const d = c.getContext('2d').getImageData(0, 0, c.width, c.height - 18).data;
    let r = 0, g = 0, b = 0;
    for (let i = 0; i < d.length; i += 4) { r += d[i]; g += d[i + 1]; b += d[i + 2]; }
    return [r, g, b];
  });
  await page.selectOption('#wfp-wf-look', 'neon');
  await page.waitForTimeout(250);
  check('a look chosen in the panel is stored', (await page.evaluate(() => localStorage.getItem('cw.wflook'))) === 'neon');
  check('the Appearance tab shows the same look', (await page.inputValue('#wf-look')) === 'neon');
  const after = await page.evaluate(() => {
    const c = document.getElementById('waterfall');
    const d = c.getContext('2d').getImageData(0, 0, c.width, c.height - 18).data;
    let r = 0, g = 0, b = 0;
    for (let i = 0; i < d.length; i += 4) { r += d[i]; g += d[i + 1]; b += d[i + 2]; }
    return [r, g, b];
  });
  check('the picture is drawn with the new look at once', JSON.stringify(before) !== JSON.stringify(after), `${before} -> ${after}`);

  await page.click('#wf-settings [data-wf-preset="crt"]');
  await page.waitForTimeout(150);
  check('a preset in the panel sets the animation (stepped scrolling, glow, labels stay on: T39.26)', (await page.evaluate(() => [localStorage.getItem('cw.wfscroll'), localStorage.getItem('cw.wfbloom'), localStorage.getItem('cw.wflabels')].join(','))) === 'stepped,1,1');
  check('the copies follow the originals after a preset', (await page.inputValue('#wfp-wf-look')) === 'neon' && (await page.inputValue('#wfp-wf-labels')) !== 'off');

  await page.check('#wfp-wf-edge');
  await page.waitForTimeout(100);
  check('a checkbox in the panel is the setting', (await page.evaluate(() => localStorage.getItem('cw.wfedge'))) === '1' && (await page.isChecked('#wf-edge')));

  // the copied button groups work with the keyboard as the originals, and their labels follow the language
  const orientBefore = await page.inputValue('#wf-orient');
  await page.focus('#wfp-wf-orient-seg button[aria-pressed="true"]');
  await page.keyboard.press('ArrowRight');
  await page.waitForTimeout(150);
  const orientAfter = await page.inputValue('#wf-orient');
  check('ArrowRight in a copied button group changes the setting (the copy has the keyboard handling)', orientAfter !== orientBefore && (await page.getAttribute('#wfp-wf-orient-seg button[aria-pressed="true"]', 'data-value')) === orientAfter, `${orientBefore} -> ${orientAfter}`);
  check('the copied group has one tab stop, on the chosen button', (await page.locator('#wfp-wf-orient-seg button[tabindex="0"]').count()) === 1 && (await page.getAttribute('#wfp-wf-orient-seg button[aria-pressed="true"]', 'tabindex')) === '0');
  await page.evaluate((v) => { const e = document.getElementById('lang-select'); e.value = v; e.dispatchEvent(new Event('change')); }, 'de');
  await page.waitForFunction(() => window.__cw.lang === 'de', null, { timeout: 10000 });
  await page.waitForTimeout(250);
  const labels = await page.evaluate(() => ['wf-orient-seg', 'wf-span-seg'].map((id) => {
    const o = document.getElementById(id);
    const c = document.getElementById(`wfp-${id}`);
    return { o: [...o.querySelectorAll('button')].map((b) => b.textContent), c: [...c.querySelectorAll('button')].map((b) => b.textContent), oa: o.getAttribute('aria-label'), ca: c.getAttribute('aria-label') };
  }));
  check('after a language change the copied groups show the labels of the original (orientation and span)', labels.every((g) => g.o.length > 1 && JSON.stringify(g.o) === JSON.stringify(g.c) && g.oa === g.ca), JSON.stringify(labels));
  await page.evaluate((v) => { const e = document.getElementById('lang-select'); e.value = v; e.dispatchEvent(new Event('change')); }, 'pl');
  await page.waitForFunction(() => window.__cw.lang === 'pl', null, { timeout: 10000 });

  // Esc closes the panel only while the keyboard focus is in it
  await page.click('body', { position: { x: 5, y: 690 } });
  await page.keyboard.press('Escape');
  check('Esc does not close it while the focus is outside', (await hidden()) === false);
  await page.focus('#wf-settings-close');
  await page.keyboard.press('Escape');
  check('Esc closes it while the focus is inside, and the focus goes back to the button', (await hidden()) === true && (await page.evaluate(() => document.activeElement?.id)) === 'wf-panel-btn');
  check('the closed state is stored', (await page.evaluate(() => localStorage.getItem('cw.wfpanel'))) === '0');

  // the close button of the panel and the button of the picture
  await page.click('#wf-panel-btn');
  check('the button of the picture opens it at the right edge again (the place is not kept)', Math.abs((await page.locator('#wf-settings').boundingBox()).x + (await page.locator('#wf-settings').boundingBox()).width - (view.width - 4)) < 2);
  await page.click('#wf-settings-close');
  check('the close button closes it', (await hidden()) === true);
  await page.click('#wf-panel-btn');
  check('the button of the picture opens it again', (await hidden()) === false);
  await page.click('#wf-panel-btn');
  check('and closes it', (await hidden()) === true);
  await page.context().close();

  // T39.28: on the small window (1024x600) the panel stays inside it, and the cross closes it
  const small = await t.open({ width: 1024, height: 600 });
  await setMode(small, 'fixed');
  await small.click('#wf-panel-btn');
  const sb = await small.locator('#wf-settings').boundingBox();
  check('on 1024x600 the panel is inside the window', sb.x >= 0 && sb.y >= 0 && sb.x + sb.width <= 1024 && sb.y + sb.height <= 600, JSON.stringify(sb));
  await small.click('#wf-settings-close');
  check('on 1024x600 the cross closes it', (await small.evaluate(() => document.getElementById('wf-settings').hidden)) === true);
  // T67.51: a panel left open shows the stored values at once after a reload (the brightness said 100 until the first click)
  const again = await t.open({ storage: { wfpanel: '1', wfdim: '40', contrast: '60' } });
  check('a panel that opens with the page shows the stored brightness and contrast', (await again.inputValue('#wfp-wf-brightness')) === '40' && (await again.inputValue('#wfp-contrast-range')) === '60', await again.inputValue('#wfp-wf-brightness'));
  // T67.51: the keys + and - change the speed: the open panel says the new one at once, not at the next click
  await again.focus('#decoded-text');
  const speeds = () => again.evaluate(() => [document.getElementById('wf-speed').value, document.getElementById('wfp-wf-speed').value, document.getElementById('speed-out').textContent === document.getElementById('wfp-speed-out').textContent]);
  const [was] = await speeds();
  await again.keyboard.press('+');
  await again.waitForTimeout(50);
  const is = await speeds();
  check('the open panel follows the keys that change the speed', is[0] === String(Number(was) + 1) && is[1] === is[0] && is[2], JSON.stringify([was, is]));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
