// T51.2: the reception-state indicator of the status bar: the definition (the same vectors as `rxstate.rs` of the program), the page
// (stopped, a live input, a file, the recording beside it) and the words in every language.
// usage: node tools/web/test-rxstate.mjs (after tools/web/build.sh)
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { start, root } from './harness.mjs';

const { rxState, RX_SYMBOL, mmss, recLabel, WAIT_S } = await import(pathToFileURL(path.join(root, 'web/rxstate.js')).href);
const { levelWordForFooter } = await import(pathToFileURL(path.join(root, 'web/levelword.js')).href);
const t = await start('rxstate', { fakeAudio: true });
const { check } = t;
const CODES = ['pl', 'en', 'de', 'es', 'fr', 'it', 'pt-BR', 'pt', 'ru', 'uk', 'cs', 'nl', 'sv', 'ja', 'zh', 'ko'];
try {
  // the vectors of `the_states_follow_the_definition` in crates/cw-app/src/rxstate.rs
  const live = (overload, quietS, started) => ({ running: true, file: false, overload, quietS, started });
  check('the wait is 10 s', WAIT_S === 10);
  check('nothing runs: stopped, whatever else', rxState({ running: false, file: false, overload: true, quietS: 99, started: true }) === 'stopped');
  check('a file plays: file, its overload is not a state', rxState({ running: true, file: true, overload: true, quietS: 99, started: true }) === 'file');
  check('an overloaded live input: overload', rxState(live(true, 99, true)) === 'overload');
  check('the stream has not begun: waiting', rxState(live(false, 0, false)) === 'waiting');
  check('9.9 s without a character: receiving', rxState(live(false, 9.9, true)) === 'receiving');
  check('10 s without a character: waiting', rxState(live(false, 10, true)) === 'waiting');
  check('a fresh start: receiving', rxState(live(false, 0, true)) === 'receiving');
  check('the five symbols differ (colour is not the only cue)', new Set(Object.values(RX_SYMBOL)).size === 5);
  // T51.9: the footer does not say "overload" twice (the vectors of `level_word_for_footer` in statusbar.rs)
  check('overload: the footer has no level word; other states keep it', levelWordForFooter('overload', 'loud') === null && levelWordForFooter('receiving', 'loud') === 'loud' && levelWordForFooter('waiting', 'quiet') === 'quiet' && levelWordForFooter('receiving', null) === null);
  check('mmss as the program writes it', mmss(83.9) === '01:23' && mmss(0) === '00:00' && mmss(-3) === '00:00');
  check('the recording label has the counter', recLabel(83, (k) => 'Rec') === '● Rec 01:23');

  const page = await t.open({ width: 1200, height: 700, lang: 'en' });
  const wait = (fn, arg, timeout = 20000) => page.waitForFunction(fn, arg, { timeout });
  const chip = () => page.evaluate(() => ({ state: document.getElementById('status-rx').dataset.state, text: document.getElementById('status-rx').textContent, title: document.getElementById('status-rx').title }));

  const idle = await chip();
  check('stopped: "○ Stopped" with its hover text', idle.state === 'stopped' && idle.text === '○ Stopped' && idle.title.length > 10, JSON.stringify(idle));
  check('the plain state text beside it is not said twice', await page.evaluate(() => document.getElementById('status-state').hidden));
  check('no recording chip while nothing records', await page.isHidden('#status-rec'));
  // the colours of the program (`rx_colour`, the recording in the error colour): stopped is the quiet text, the recording reads at 4.5 : 1
  const colours = await page.evaluate(() => {
    const probe = (v) => { const s = document.createElement('span'); s.style.color = `var(${v})`; document.body.append(s); const c = getComputedStyle(s).color; s.remove(); return c; };
    const rec = document.getElementById('status-rec');
    return { stopped: getComputedStyle(document.getElementById('status-rx')).color, rec: getComputedStyle(rec).color, dim: probe('--text-dim'), error: probe('--error') };
  });
  check('stopped in the dimmed text colour and the recording in the error colour, as in the program', colours.stopped === colours.dim && colours.rec === colours.error, JSON.stringify(colours));

  await page.evaluate(() => window.__cwTest.start());
  await wait(() => window.__cw.state === 'running');
  await wait(() => ['receiving', 'waiting', 'overload'].includes(document.getElementById('status-rx').dataset.state));
  const liveChip = await chip();
  check('a live input: one of receiving, waiting or overload, with the symbol of it', /^(● Receiving|◐ Waiting for signal|▲ Overload)$/.test(liveChip.text), JSON.stringify(liveChip));

  // T51.9: overload says it once: the indicator has it, the footer has no "level: too loud"; a loud but not overloaded input keeps the word
  await page.evaluate(() => {
    const handle = window.__cwTest.workerMessage;
    window.__cw.worker.onmessage = (e) => { if (e.data.type !== 'level') handle(e.data); };
  });
  const level = (db, s) => page.evaluate(([d, st]) => window.__cwTest.workerMessage({ type: 'level', db: d, dropped: 0, streamTime: st, busyMs: 0, audioS: st, calls: 1, maxCallMs: 1 }), [db, s]);
  await level(-0.4, 5);
  await page.waitForTimeout(300);
  const over = await page.evaluate(() => ({ rx: document.getElementById('status-rx').dataset.state, level: document.getElementById('status-level').textContent, cb: document.querySelector('.cb-level')?.textContent ?? null }));
  check('overload: "▲ Overload" and no level word in the footer (the compact bar keeps it)', over.rx === 'overload' && over.level === '' && (over.cb === null || over.cb.length > 0), JSON.stringify(over));
  await level(-30, 13);
  await page.waitForTimeout(2300);
  const calm = await page.evaluate(() => ({ rx: document.getElementById('status-rx').dataset.state, level: document.getElementById('status-level').textContent }));
  check('after the overload the footer has its level word again', calm.rx !== 'overload' && calm.level.length > 0, JSON.stringify(calm));

  // T67.38a (finding 5): no sound at all for five seconds: the place of the level says so, once, and the speed is "--"; the sound comes back and both are as before
  const places = () => page.evaluate(() => ({ level: document.getElementById('status-level').textContent, cls: document.getElementById('status-level').className, wpm: document.getElementById('wpm-readout').textContent, cb: document.querySelector('.cb-level')?.textContent ?? '' }));
  const speed = () => page.evaluate(() => { window.__cw.wpm = 24; });
  // the speed is set here, so the channels of the running decoder (the beeps of the fake input) are kept out for a while
  const channels = (out) => page.evaluate((o) => { const handle = window.__cwTest.workerMessage; window.__cw.worker.onmessage = (e) => { if (e.data.type !== 'level' && !(o && e.data.type === 'channels')) handle(e.data); }; }, out);
  await channels(true);
  for (let i = 0; i < 40; i++) await level(-100, 14); // the meter falls 3 dB a message
  await speed();
  // the page times it: a loaded machine is late, never early. The word of the sound before may still stand there: it goes first
  const before = await page.evaluate(() => new Promise((resolve) => {
    const from = performance.now();
    let last = null;
    let empty = false;
    const look = () => {
      const level = document.getElementById('status-level').textContent;
      empty ||= level === '';
      if ((level !== '' && empty) || performance.now() - from > 60000) resolve({ ms: performance.now() - from, last });
      else {
        if (empty) last = document.getElementById('wpm-readout').textContent;
        setTimeout(look, 20);
      }
    };
    look();
  }));
  check('silence for a moment: no word yet and the speed stays', before.ms > 3500 && before.ms < 60000 && before.last === '24', JSON.stringify(before));
  const silent = await places();
  check('no sound for five seconds: "no sound, check the input" as a warning and "--" for the speed', silent.level === 'no sound, check the input' && silent.cls === 'lv-quiet' && silent.wpm === '--', JSON.stringify(silent));
  check('the compact bar does not say it twice', silent.cb === '', silent.cb);
  await page.shot('no-sound.png');
  await level(-30, 20);
  await speed();
  await page.waitForTimeout(300);
  const back = await places();
  check('the sound is back: the level word and the speed too', back.level === 'level: good' && back.wpm === '24', JSON.stringify(back));
  await channels(false);

  // the recording beside the state, independent of it
  await page.click('#record-btn');
  await wait(() => !document.getElementById('status-rec').hidden);
  const rec = await page.textContent('#status-rec');
  check('recording: "● Recording mm:ss" beside the state', /^● Recording \d\d:\d\d$/.test(rec), rec);
  check('the state is still there while it records', /^(● Receiving|◐ Waiting for signal|▲ Overload)$/.test((await chip()).text));
  await page.click('#record-btn');
  await wait(() => document.getElementById('status-rec').hidden, null, 30000).catch(() => {});

  // a file over the capture: "Playing a file", then stopped
  await page.setInputFiles('#open-wav-input', path.join(root, 'testdata/web', 'cq-sp9abc-8k.wav'));
  await wait(() => window.__cw.state === 'running' && window.__cw.wavRun, null, 30000);
  await wait(() => document.getElementById('status-rx').dataset.state === 'file');
  check('a file that plays: "▶ Playing a file"', (await chip()).text === '▶ Playing a file', JSON.stringify(await chip()));
  await wait(() => window.__cw.state === 'idle', null, 60000);
  check('after the file: stopped again', (await chip()).state === 'stopped');
  check('the note that the capture was stopped stays visible beside it', await page.evaluate(() => !document.getElementById('status-state').hidden));

  // T51.9: the five symbols stand at one size. Measured on the screenshot of each symbol: the ink box of the half circle is the one of the filled circle (+-1 px),
  // in the four themes
  for (const theme of ['dark', 'light', 'contrast', 'night']) {
    const tp = await t.open({ width: 1200, height: 700, lang: 'en', theme, scale: 2 });
    // the page draws this chip itself (its own "○ Stopped" when the loading ends): the symbols are drawn after the loading, and a picture taken
    // after the page wrote its chip back over the symbol is taken again. Without this the check measured "○" instead of "◐" or "●" in about
    // half of the runs (the chip was rewritten between the symbol and the screenshot)
    await tp.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    const SYMBOLS = { file: '▶', overload: '▲', waiting: '◐', receiving: '●', stopped: '○' };
    const boxes = {};
    for (const state of Object.keys(SYMBOLS)) {
      const ours = () => tp.evaluate(([st, sy]) => { const c = document.getElementById('status-rx'); return c.dataset.state === st && c.textContent === sy; }, [state, SYMBOLS[state]]);
      let png = null;
      for (let attempt = 0; attempt < 10 && png === null; attempt++) {
        await tp.evaluate(([st, sy]) => { const chip = document.getElementById('status-rx'); chip.dataset.state = st; const sym = document.createElement('span'); sym.className = 'rx-sym'; sym.textContent = sy; chip.replaceChildren(sym); }, [state, SYMBOLS[state]]);
        const r = await tp.evaluate(() => { const b = document.querySelector('#status-rx .rx-sym').getBoundingClientRect(); return { x: b.x - 2, y: b.y - 2, width: b.width + 4, height: b.height + 4 }; });
        const shot = await tp.screenshot({ clip: r });
        if (await ours()) png = shot;
        else await tp.waitForTimeout(200);
      }
      check(`${theme}: the chip held the symbol of "${state}" for its picture`, png !== null);
      if (png === null) continue;
      boxes[state] = await tp.evaluate(async ([b64]) => {
        const bmp = await createImageBitmap(await (await fetch(`data:image/png;base64,${b64}`)).blob());
        const c = new OffscreenCanvas(bmp.width, bmp.height);
        const g = c.getContext('2d');
        g.drawImage(bmp, 0, 0);
        const d = g.getImageData(0, 0, bmp.width, bmp.height).data;
        const bg = [d[0], d[1], d[2]];
        let x0 = 1e9, y0 = 1e9, x1 = -1, y1 = -1;
        for (let y = 0; y < bmp.height; y++) for (let x = 0; x < bmp.width; x++) {
          const i = (y * bmp.width + x) * 4;
          if (Math.abs(d[i] - bg[0]) + Math.abs(d[i + 1] - bg[1]) + Math.abs(d[i + 2] - bg[2]) > 90) { x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y); }
        }
        return { w: (x1 - x0 + 1) / 2, h: (y1 - y0 + 1) / 2 };
      }, [png.toString('base64')]);
    }
    const f = boxes.receiving, h = boxes.waiting;
    check(`${theme}: the half circle has the size of the filled one (${JSON.stringify(h)} vs ${JSON.stringify(f)})`, Math.abs(f.w - h.w) <= 1 && Math.abs(f.h - h.h) <= 1 && h.w > 5, JSON.stringify(boxes));
    await tp.context().close();
  }

  // every language has the five words, the five hover texts and they differ from each other
  const words = await page.evaluate(async (codes) => {
    const { text, loadLanguage } = await import('./strings.js');
    const out = {};
    for (const c of codes) {
      await loadLanguage(c);
      const ks = ['stopped', 'file', 'overload', 'waiting', 'receiving'];
      out[c] = { w: ks.map((k) => text(c, `rx_${k}`)), tip: ks.map((k) => text(c, `rx_${k}_tip`)) };
    }
    return out;
  }, CODES).catch((e) => ({ error: String(e) }));
  const badLang = Object.entries(words).filter(([, v]) => !v.w || new Set(v.w).size !== 5 || new Set(v.tip).size !== 5 || [...v.w, ...v.tip].some((x) => !x || x.startsWith('rx_'))).map(([k]) => k);
  check('16 languages: five different words and five different hover texts', Object.keys(words).length === 16 && badLang.length === 0, badLang.join() || JSON.stringify(words).slice(0, 200));
  check('no page error', page.errors.length === 0, page.errors.join('|'));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
} finally {
  await t.finish();
}
