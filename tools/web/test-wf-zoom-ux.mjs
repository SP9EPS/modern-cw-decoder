// FUNC8.3, the repairs after the UX review (docs/results/ux-func8-2026-12-29.md): the signs at the edge, the two buttons, the keys inside a group of buttons,
// the settings of the waterfall, the language, RTTY, the tooltips, what moves the picture, and the phone. The program: the tests of crates/cw-app/src/wf_zoom.rs.
// usage: node tools/web/test-wf-zoom-ux.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('wf-zoom-ux');
const { check } = t;
const near = (a, b, by = 1e-6) => a.length === b.length && a.every((x, i) => Math.abs(x - b[i]) <= by);
const view = (page) => page.evaluate(() => window.__cw.wf.shownView());
const setView = (page, v) => page.evaluate((v) => window.__cw.wf.setZoom(v), v);
const freq = (page) => page.evaluate(() => Number(document.getElementById('freq-input').value));
const drawn = (page) => page.evaluate(() => new Promise((ok) => requestAnimationFrame(() => requestAnimationFrame(ok))));
const active = (page) => page.evaluate(() => document.activeElement?.id || document.activeElement?.dataset?.span || document.activeElement?.tagName);
const seen = (page) => page.textContent('#wf-seen');
const tune = async (page, hz) => {
  await page.evaluate((hz) => {
    const f = document.getElementById('freq-input');
    f.value = String(hz);
    f.dispatchEvent(new Event('change', { bubbles: true }));
    document.activeElement.blur();
  }, hz);
  await drawn(page);
};
/** Waits until the pointer has rested so long that the picture goes with a station again. */
const rested = async (page) => {
  await page.waitForTimeout(1100);
  await drawn(page);
};
/** The page as it is while the decoder runs: `channels` are the open ones. */
const running = async (page, channels) => {
  await page.evaluate((list) => {
    window.__cw.state = list.length > 0 ? 'running' : 'idle';
    window.__cwTest.channelsJson(JSON.stringify(list));
  }, channels);
  await drawn(page);
};
/** The signs at the edge with their boxes in the coordinates of the page. */
const signs = (page) => page.evaluate(() => {
  const r = window.__cw.wf.canvas.getBoundingClientRect();
  return window.__cw.wf.signs.map(({ box, hz, channel }) => ({ hz, channel, x: r.left + (box[0] + box[2]) / 2, y: r.top + (box[1] + box[3]) / 2, w: box[2] - box[0] }));
});
/** Every text that the picture writes in its next drawing. */
const written = (page) => page.evaluate(() => {
  const { wf } = window.__cw;
  const ctx = wf.canvas.getContext('2d');
  const out = [];
  ctx.fillText = (text, ...at) => {
    out.push(text);
    CanvasRenderingContext2D.prototype.fillText.call(ctx, text, ...at);
  };
  wf.dirty = true;
  wf.draw();
  delete ctx.fillText;
  return out;
});

try {
  for (const way of ['vertical', 'horizontal']) {
    const horizontal = way === 'horizontal';
    const page = await t.open({ width: 1200, height: 800, storage: { wforient: way, wfspan: 'wide', ws: 'ragchew' } });
    const box = await page.locator('#waterfall').boundingBox();
    await drawn(page);
    const pic = await page.evaluate(() => window.__cw.wf.picBox);
    const at = (frac) => (horizontal ? { x: box.x + 400, y: box.y + pic.t + frac * (pic.b - pic.t) } : { x: box.x + pic.l + frac * (pic.r - pic.l), y: box.y + pic.t + 30 });

    // 2 and 9: one sign at the edge, which says what the label said; a hand over it; a click goes back and tunes nothing
    await tune(page, 500);
    await setView(page, [600, 800]);
    const idle = (await written(page)).filter((x) => x.includes('500'));
    check(`${way}: nothing runs: one sign at the edge`, idle.length === 1 && idle[0] === `${horizontal ? '↑' : '←'} 500 Hz`, JSON.stringify(idle));
    await running(page, [{ channel: 1, freq_hz: 504, wpm: 26 }]);
    const texts = await written(page);
    const said = texts.filter((x) => x.includes('504'));
    check(`${way}: a station outside has one sign, with its label`, said.length === 1 && said[0] === (horizontal ? '↑ 504 Hz' : '← 504 Hz · 26 WPM'), JSON.stringify(texts));
    const [sign, ...more] = await signs(page);
    check(`${way}: and one place to click`, sign !== undefined && more.length === 0);
    await page.mouse.move(at(0.5).x, at(0.5).y);
    await drawn(page);
    const look = () => page.evaluate(() => [getComputedStyle(window.__cw.wf.canvas).cursor, window.__cw.wf.canvas.title]);
    check(`${way}: the tooltip of the picture says how it is zoomed and moved`, JSON.stringify(await look()) === JSON.stringify(['crosshair', 'Ctrl+kółko: przybliża. Przeciągnięcie: przesuwa.\nPrzeciągnięcie wzdłuż czasu: cofa obraz.']), JSON.stringify(await look()));
    await page.mouse.move(sign.x, sign.y);
    await drawn(page);
    check(`${way}: over the sign a hand and where a click goes`, JSON.stringify(await look()) === JSON.stringify(['pointer', 'Wróć do 504 Hz']), JSON.stringify(await look()));
    check(`${way}: and no tone of the place under it`, (await written(page)).every((x) => !/^6\d\d Hz/.test(x) || x === '600 Hz' || horizontal), JSON.stringify(await written(page)));
    await page.mouse.click(sign.x, sign.y);
    await drawn(page);
    check(`${way}: a click on it shows the station and tunes nothing`, near(await view(page), [404, 604]) && (await freq(page)) === 500 && (await signs(page)).length === 0, JSON.stringify(await view(page)));

    // 10: a click never moves the picture, a step to the edge and a drift do
    await running(page, []);
    await setView(page, [600, 800]);
    for (const part of [0.02, 0.98, 0.5]) {
      const p = at(part);
      const was = await freq(page);
      await page.mouse.click(p.x, p.y);
      await page.waitForFunction((was) => Number(document.getElementById('freq-input').value) !== was, was, { timeout: 3000 }).catch(() => {});
      await drawn(page);
      check(`${way}: a click at ${part} of the picture leaves it where it is`, near(await view(page), [600, 800]) && Math.abs((await freq(page)) - (600 + 200 * part)) <= 5, `${await freq(page)} in ${JSON.stringify(await view(page))}`);
    }
    await page.evaluate(() => document.activeElement.blur());
    await page.mouse.click(at(0.98).x, at(0.98).y);
    await page.waitForFunction(() => Number(document.getElementById('freq-input').value) === 795, null, { timeout: 3000 });
    await page.keyboard.press('ArrowLeft');
    await drawn(page);
    check(`${way}: a step to the middle moves nothing`, near(await view(page), [600, 800]) && (await freq(page)) < 795, `${await freq(page)}`);
    await page.keyboard.press('ArrowRight');
    await drawn(page);
    const stepped = await view(page);
    check(`${way}: a step to the edge moves the picture`, stepped[0] > 600 && near([stepped[1] - stepped[0]], [200]), JSON.stringify(stepped));
    await rested(page);
    await tune(page, 780);
    await running(page, [{ channel: 4, freq_hz: 795, wpm: 20 }]);
    await setView(page, [600, 800]);
    await running(page, [{ channel: 4, freq_hz: 799, wpm: 20 }]);
    check(`${way}: a station that drifts inside moves nothing`, near(await view(page), [600, 800]));
    await running(page, [{ channel: 4, freq_hz: 802, wpm: 20 }]);
    check(`${way}: one that drifts out takes the picture with it`, near(await view(page), [622, 822]), JSON.stringify(await view(page)));
    for (let hz = 801.5; hz <= 805; hz += 0.5) await running(page, [{ channel: 4, freq_hz: hz, wpm: 20 }]);
    const along = await view(page);
    check(`${way}: one that drifts into the last tenth too, and only as far as it must`, near(along, [625, 825]), JSON.stringify(along));
    for (const hz of [804.5, 805, 804, 804.9]) await running(page, [{ channel: 4, freq_hz: hz, wpm: 20 }]);
    check(`${way}: one that sways there moves nothing`, near(await view(page), along), JSON.stringify(await view(page)));
    await setView(page, [1500, 1700]);
    await running(page, [{ channel: 4, freq_hz: 804, wpm: 20 }]);
    check(`${way}: a picture that was moved away stays there`, near(await view(page), [1500, 1700]));

    // the picture does not go away under the pointer: not while a button is held, nor for a second after a movement, unless the station leaves it
    const drift = async (hz) => {
      await running(page, [{ channel: 4, freq_hz: hz, wpm: 20 }]);
      return view(page);
    };
    const begin = async () => {
      await rested(page);
      await setView(page, [600, 800]);
      await drift(770);
    };
    await begin();
    await page.mouse.move(at(0.5).x, at(0.5).y);
    check(`${way}: a station goes into the last tenth just after a movement of the pointer: nothing moves`, near(await drift(785), [600, 800]));
    await rested(page);
    check(`${way}: a second later the picture goes with it, without a new report`, near(await view(page), [605, 805]), JSON.stringify(await view(page)));
    await begin();
    await page.mouse.move(at(0.4).x, at(0.4).y);
    check(`${way}: one that leaves the picture then is followed at once`, near(await drift(803), [623, 823]), JSON.stringify(await view(page)));
    await begin();
    await page.mouse.move(at(0.5).x, at(0.5).y);
    await page.mouse.down();
    await drift(790);
    await rested(page);
    check(`${way}: while a button is held nothing moves, also when the station has left the picture`, near(await drift(806), [600, 800]), JSON.stringify(await view(page)));
    await page.evaluate(() => (window.__cw.wf.noClick = true)); // (this is about the hold, not about the tuning by a click)
    await page.mouse.up();
    await drawn(page);
    check(`${way}: at the release the picture goes after it`, near(await view(page), [626, 826]), JSON.stringify(await view(page)));
    await begin();
    await page.mouse.move(at(0.3).x, at(0.3).y);
    await page.mouse.down();
    await page.mouse.move(at(0.6).x, at(0.6).y);
    await page.mouse.move(at(0.9).x, at(0.9).y);
    const dragged = await view(page);
    await drift(774);
    await rested(page);
    check(`${way}: a picture that was dragged and is still held does not move`, dragged[1] < 770 && near(await drift(778), dragged), JSON.stringify(dragged));
    await page.mouse.up();
    await rested(page);
    check(`${way}: and stays where it was dragged to`, near(await drift(779), dragged) && (await freq(page)) === 780, JSON.stringify(await view(page)));
    await running(page, []);

    // 3 and 8: two ordinary buttons with the names of their keys; at the limit the focus stays, and one press more does nothing
    await setView(page, [600, 720]);
    check(`${way}: − and + name their keys`, (await page.getAttribute('#wf-out', 'title')) === 'Oddal pasmo (Ctrl+↓)' && (await page.getAttribute('#wf-in', 'title')) === 'Przybliż pasmo (Ctrl+↑)' && (await page.getAttribute('#wf-in', 'aria-label')) === 'Przybliż pasmo');
    const out = async (id) => (await page.getAttribute(id, 'aria-disabled')) === 'true' && Number(await page.evaluate((id) => getComputedStyle(document.querySelector(id)).opacity, id)) < 0.7;
    await page.focus('#wf-quick [tabindex="0"]');
    const stops = [];
    for (let i = 0; i < 4; i++) {
      await page.keyboard.press('Tab');
      stops.push(await active(page));
    }
    check(`${way}: Tab reaches each of them`, stops.join(' ') === 'wf-out wf-in wf-pause wf-panel-btn', stops.join(' '));
    await page.focus('#wf-in');
    await page.keyboard.press('Enter');
    check(`${way}: + goes out at 100 Hz and keeps the focus`, (await out('#wf-in')) && (await active(page)) === 'wf-in', await active(page));
    const closest = await view(page);
    await page.keyboard.press('Enter');
    await page.keyboard.press('Space');
    check(`${way}: one press more does nothing`, near(await view(page), closest) && (await active(page)) === 'wf-in', JSON.stringify(await view(page)));
    await page.focus('#wf-out');
    for (let i = 0; i < 11; i++) await page.keyboard.press('Enter');
    check(`${way}: − goes out at the whole band and keeps the focus`, (await out('#wf-out')) && (await active(page)) === 'wf-out', `${await active(page)} ${JSON.stringify(await view(page))}`);

    // 4: inside a group of buttons the arrows choose, and with Ctrl they are the keys of the view
    await page.focus('#wf-quick [data-span="full"]');
    await setView(page, [600, 800]);
    await page.focus('#wf-quick [data-span="wide"]');
    await page.keyboard.press('Control+ArrowRight');
    check(`${way}: Ctrl and an arrow move the picture also from a group of buttons`, near(await view(page), [640, 840]), JSON.stringify(await view(page)));
    await page.keyboard.press('Control+ArrowUp');
    check(`${way}: and zoom it`, near([(await view(page)).reduce((a, b) => b - a)], [200 / 1.5]));
    const kept = await freq(page);
    await page.keyboard.press('ArrowRight');
    check(`${way}: an arrow alone chooses the next button`, near(await view(page), [300, 1200]) && (await freq(page)) === kept, JSON.stringify(await view(page)));

    // 5: the settings of the waterfall mark no span while zoomed, and any of them is a way back
    await page.click('#wf-panel-btn');
    const marked = () => page.evaluate(() => [...document.querySelectorAll('#wfp-wf-span-seg button, #wf-span-seg button')].filter((b) => b.getAttribute('aria-pressed') === 'true').map((b) => b.dataset.value));
    check(`${way}: the settings mark the span`, JSON.stringify(await marked()) === '["cw","cw"]', JSON.stringify(await marked()));
    await setView(page, [600, 800]);
    check(`${way}: and none while zoomed`, (await marked()).length === 0, JSON.stringify(await marked()));
    await page.click('#wfp-wf-span-seg [data-value="cw"]');
    await drawn(page);
    check(`${way}: the span that was chosen ends the zoom there too`, near(await view(page), [300, 1200]) && JSON.stringify(await marked()) === '["cw","cw"]', JSON.stringify(await marked()));
    await page.click('#wf-settings-close').catch(() => page.keyboard.press('Escape'));

    // 6, 11, 13 and 14: the text of the range: the language, the room, and what a screen reader hears
    await setView(page, [560.4, 760.4]);
    check(`${way}: the range says that it is the tone`, (await seen(page)) === 'widać ton 560–760 Hz, szerokość 200 Hz', await seen(page));
    check(`${way}: the reader hears nothing while the view moves`, (await page.textContent('#wf-seen-sr')) !== (await seen(page)));
    for (let i = 0; i < 5; i++) {
      await setView(page, [560.4 - 10 * i, 760.4]);
      await page.waitForTimeout(200);
    }
    check(`${way}: also a second later, when it still moves`, !(await page.textContent('#wf-seen-sr')).includes('760'), await page.textContent('#wf-seen-sr'));
    await setView(page, [560.4, 760.4]);
    await page.waitForFunction(() => document.getElementById('wf-seen-sr').textContent !== '', null, { timeout: 3000 }).catch(() => {});
    await page.waitForTimeout(750);
    check(`${way}: and the range when it rests`, (await page.textContent('#wf-seen-sr')) === 'widać ton 560–760 Hz, szerokość 200 Hz' && (await page.getAttribute('#wf-seen-sr', 'aria-live')) === 'polite', await page.textContent('#wf-seen-sr'));
    check(`${way}: the two buttons are a group with a name`, await page.evaluate(() => {
      const g = document.getElementById('wf-out').parentElement;
      return g.getAttribute('role') === 'group' && g.getAttribute('aria-label') !== '' && !g.classList.contains('segmented');
    }));
    await page.setLang('en');
    check(`${way}: the range follows the language at once`, (await seen(page)) === 'showing tone 560–760 Hz, 200 Hz wide' && (await page.textContent('#wf-seen-sr')) === (await seen(page)) && (await page.getAttribute('#wf-out', 'title')).endsWith('(Ctrl+↓)') && !(await page.getAttribute('#wf-out', 'title')).startsWith('Oddal'), await seen(page));
    await page.setLang('pl');
    await page.setViewportSize({ width: 610, height: 800 });
    const cut = [];
    const forms = new Set();
    for (const lang of ['pl', 'en', 'de', 'fr', 'it', 'es', 'pt', 'pt-BR', 'nl', 'sv', 'cs', 'uk', 'ru', 'ja', 'zh', 'ko']) {
      await page.setLang(lang);
      const [text, title, whole] = await page.evaluate(() => { const e = document.getElementById('wf-seen'); return [e.textContent, e.title, e.scrollWidth <= e.clientWidth]; });
      forms.add(text === title ? 'long' : text === '560–760 Hz' ? 'short' : text);
      if (!whole) cut.push([lang, text]);
    }
    check(`${way}: without room for the sentence the short form stands there, whole`, cut.length === 0 && forms.has('short') && [...forms].every((f) => ['long', 'short'].includes(f)), JSON.stringify([cut, ...forms]));
    await page.setLang('pl');
    await page.keyboard.press('Control+Home');
    await page.waitForTimeout(800);
    check(`${way}: after the zoom the reader hears the span`, (await page.textContent('#wf-seen-sr')) === 'CW wąski' && (await seen(page)) === '', await page.textContent('#wf-seen-sr'));
    check(`${way}: no error on the page`, page.errors.length === 0, page.errors.join(' | '));
    await page.context().close();
  }

  // 2 in the many-signals mode: the labels at the edge are the signs; a click shows the station, tunes nothing and leaves the mode
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide', ws: 'ragchew', mode: 'multi' } });
    await running(page, [{ channel: 1, freq_hz: 500, wpm: 26 }, { channel: 2, freq_hz: 700, wpm: 20 }, { channel: 3, freq_hz: 1500, wpm: 30 }]);
    await setView(page, [600, 800]);
    await drawn(page);
    const all = await signs(page);
    check('many signals: a sign for each station outside', all.map((s) => s.channel).sort().join() === '1,3', JSON.stringify(all));
    const far = all.find((s) => s.channel === 3);
    const was = await freq(page);
    await page.mouse.click(far.x, far.y);
    await page.waitForTimeout(150);
    check('many signals: a click on one shows it, tunes nothing and leaves the mode', near(await view(page), [1400, 1600]) && (await freq(page)) === was && (await page.inputValue('#mode-select')) === 'multi', JSON.stringify(await view(page)));
    await page.context().close();
  }

  // 1: the keys of the view do nothing to a picture that nobody sees
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide' } });
    await page.keyboard.press('Control+ArrowUp');
    check('Ctrl+up zooms a picture that is seen', (await view(page)).reduce((a, b) => b - a) < 1800);
    await setView(page, null);
    await page.evaluate(() => (document.getElementById('wf-panel').hidden = true));
    for (const key of ['Control+ArrowUp', 'Control+ArrowDown', 'Control+ArrowRight', 'Control+Home']) await page.keyboard.press(key);
    check('and none that is not', near(await view(page), [200, 2000]) && (await page.evaluate(() => window.__cw.wf.zoom)) === null);
    await page.context().close();
  }

  // 11: the axis in the radio's kHz has two decimals when its step is under 1 kHz
  {
    const page = await t.open({ width: 1200, height: 700, storage: { ws: 'ragchew', rig_source: 'manual', rig_manual: '7030', rig_axis: '1' } });
    await setView(page, [500, 1500]);
    await drawn(page);
    const labels = await page.evaluate(() => window.__cwTest.axisLabels());
    check('the axis in kHz has two decimals at a step of 100 Hz', labels.length > 5 && labels.every((l) => /^\d+\.\d\d$/.test(l)), labels.join(' '));
    await page.context().close();
  }

  // the sign at the edge under a finger: 44 px each way and up to the edge of the picture; under a mouse only the text itself
  for (const [touch, way] of [[true, 'vertical'], [true, 'horizontal'], [false, 'vertical']]) {
    const page = await t.open({ width: 360, height: 640, touch, storage: { ws: 'dx', wforient: way, wfspan: 'wide' } });
    await page.locator('#waterfall').scrollIntoViewIfNeeded();
    const bad = [];
    for (const [hz, view0] of [[500, [600, 800]], [900, [600, 800]]]) {
      await tune(page, hz);
      await running(page, [{ channel: 1, freq_hz: hz, wpm: 26 }]);
      await setView(page, view0);
      await drawn(page);
      const [r, box, pic] = await page.evaluate(() => { const { wf } = window.__cw; const c = wf.canvas.getBoundingClientRect(); const p = wf.picBox; return [[c.left, c.top], wf.signs[0].box, [p.l, p.t, p.r, p.b]]; });
      const [x, y] = [(box[0] + box[2]) / 2, (box[1] + box[3]) / 2];
      const area = [Math.min(box[0], x - 22), Math.min(box[1], y - 22), Math.max(box[2], x + 22), Math.max(box[3], y + 22)];
      // what has no room beyond the edge of the picture reaches further in
      for (const [a, b] of [[0, 2], [1, 3]]) {
        if (area[a] < pic[a]) (area[b] += pic[a] - area[a]), (area[a] = pic[a]);
        if (area[b] > pic[b]) (area[a] -= area[b] - pic[b]), (area[b] = pic[b]);
      }
      for (const [px, py, hit] of [[x, y, true], [x, y < (pic[1] + pic[3]) / 2 ? Math.min(area[3], y + 21) : Math.max(area[1], y - 21), touch], [x < (pic[0] + pic[2]) / 2 ? box[2] + 30 : box[0] - 30, y, false]]) {
        if (py > pic[3] || px < pic[0] || px > pic[2]) continue;
        await tune(page, hz);
        await setView(page, view0);
        await drawn(page);
        await (touch ? page.touchscreen.tap(r[0] + px, r[1] + py) : page.mouse.click(r[0] + px, r[1] + py));
        await page.waitForTimeout(250);
        const [now, f] = [await view(page), await freq(page)];
        const went = near(now, [hz - 100, hz + 100]) && f === hz;
        if (went !== hit) bad.push([hz, px - x, py - y, hit, now, f, box, pic]);
      }
    }
    check(`${touch ? 'finger' : 'mouse'}, ${way}: what is hit is the sign`, bad.length === 0, JSON.stringify(bad));
    await page.context().close();
  }

  // 12: the phone: one row whatever the language, the range whole, 44 px to touch, nothing under the picture moves
  for (const width of [320, 360, 390]) {
    const page = await t.open({ width, height: 640, touch: true, storage: { wfspan: 'wide' } });
    const place = () => page.evaluate(() => {
      const bar = document.querySelector('.wf-bar');
      return [bar.offsetHeight, document.getElementById('waterfall').offsetHeight, bar.getBoundingClientRect().bottom, document.getElementById('decoded-text').getBoundingClientRect().top];
    });
    const bad = [];
    for (const lang of ['pl', 'en', 'de', 'fr', 'it', 'es', 'pt', 'pt-BR', 'nl', 'sv', 'cs', 'uk', 'ru', 'ja', 'zh', 'ko']) {
      await setView(page, null);
      await page.setLang(lang);
      for (const span of ['full', 'wide', 'cw']) {
        await setView(page, null);
        await page.click(`#wf-quick [data-span="${span}"]`);
        const before = await place();
        await setView(page, [2790, 3990]);
        const now = await page.evaluate(() => {
          const e = document.getElementById('wf-seen');
          const bar = document.querySelector('.wf-bar');
          const seen = [...bar.querySelectorAll('button')].filter((b) => b.offsetParent !== null);
          return { text: e.textContent, whole: e.scrollWidth <= e.clientWidth, inside: bar.scrollWidth <= bar.clientWidth && document.documentElement.scrollWidth <= window.innerWidth, shown: seen.map((b) => b.id || b.dataset.span), small: seen.filter((b) => b.offsetWidth < 44 || b.offsetHeight < 44).length };
        });
        if (now.text !== '2790–3990 Hz' || !now.whole || !now.inside || now.small > 0 || now.shown.join() !== `${span},wf-out,wf-in,wf-pause` || !near(await place(), before, 0.01)) bad.push([lang, span, now, before, await place()]);
      }
    }
    check(`${width} pixels: the row stays one row, whole and in its place`, bad.length === 0, `${bad.length} ${JSON.stringify(bad).slice(0, 600)}`);
    await page.click('#wf-quick [data-chosen]');
    check(`${width} pixels: the chosen span is the way back`, near(await view(page), [300, 1200]) && (await page.isVisible('#wf-panel-btn')));
    check(`${width} pixels: no error on the page`, page.errors.length === 0, page.errors.join(' | '));
    await page.context().close();
  }
} catch (e) {
  check('test ran to the end', false, e.stack);
}
await t.finish();
