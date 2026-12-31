// FUNC8.5: the ordinary waterfall of the page stopped and moved back in time while the decoder goes on (web/waterfall-back.js, web/waterfall.js); the
// program: crates/cw-app/src/wf_back.rs and its tests, whose cases these follow. C1, C2, C5-C8 of docs/results/func85-cofanie.md.
// usage: node tools/web/test-wf-back.mjs (after tools/web/build.sh)
import fs from 'node:fs';
import path from 'node:path';
import { start, root } from './harness.mjs';
import { ageClock, soundKept, ColumnLog, LOG, ROW_BLOCKS, PLAIN_ROWS_MAX, STEP_PART } from '../../web/waterfall-back.js';

const t = await start('wf-back');
const { check } = t;

// the numbers of the program: which columns can still be made, the step and the age in the mark
const V = JSON.parse(fs.readFileSync(path.join(root, 'testdata/ui/zoom-vectors.json'), 'utf8')).back;
const differ = V.kept.filter(([newest, no, rows, kept]) => soundKept(newest, no, rows) !== kept);
check('the columns that can still be made are those of the engine', V.kept.length > 30 && differ.length === 0, JSON.stringify(differ.slice(0, 5)));
// the oldest column that is kept as a running number gives what a walk back through the whole log gives
{
  const walk = (log, newest, across) => {
    let oldest = null;
    for (let seq = log.seq; ; seq--) {
      const c = log.get(seq);
      if (!c || !soundKept(newest, c.no, c.rows)) break;
      oldest = seq;
    }
    if (oldest === null) return null;
    const end = oldest + Math.min(256, Math.max(1, across)) - 1;
    return end <= log.seq ? end : null;
  };
  let seed = 11;
  const rand = (n) => (seed = (seed * 48271) % 2147483647) % n;
  const log = new ColumnLog();
  const bad = [];
  let no = 0;
  let calls = 0;
  let nulls = 0;
  for (let i = 0; i < 60000; i++) {
    const what = rand(4000);
    if (what === 0) {
      log.forget(); // a new worker: its rows start again
      no = 0;
    } else {
      // one row a column, many, or a column too long to be made
      const rows = what < 5 ? PLAIN_ROWS_MAX + 1 : 1 + rand(what % 7 === 0 ? 31 : 4);
      no += rows;
      log.push(no, rows, 0, [0, 0, 0]);
    }
    if (rand(30) === 0) {
      // (the sound may run on past the newest column that has been made)
      const newest = no + rand(3) * rand(200);
      const across = [256, 42][rand(2)];
      const [got, want] = [log.oldestEnd(newest, across), walk(log, newest, across)];
      calls++;
      if (want === null) nulls++;
      if (got !== want) bad.push([i, newest, across, got, want]);
    }
  }
  check('the oldest column kept as a number is the one a walk finds', bad.length === 0 && calls > 1000 && nulls > 10 && log.seq > 3 * LOG, JSON.stringify({ calls, nulls, seq: log.seq, bad: bad.slice(0, 5) }));
}

check('the numbers of the kept sound are those of the engine', V.log === LOG && V.row_blocks === ROW_BLOCKS && V.rows_max === PLAIN_ROWS_MAX && STEP_PART === 0.5);
const clocks = [[0, '0:00'], [84.2, '1:24'], [84.9, '1:25'], [600, '10:00']].filter(([s, text]) => ageClock(s) !== text);
check('the age reads m:ss', clocks.length === 0, JSON.stringify(clocks));

/** Plays `seconds` of a 700 Hz tone keyed half a second on and half off over a little noise; `from` seconds: another tone joins. */
const play = (page, seconds, { pace = 0, from = Infinity, wait = true } = {}) =>
  page.evaluate(async ([seconds, pace, from, wait]) => {
    let s = 7;
    const noise = () => ((s = (s * 48271) % 2147483647) / 2147483647) * 2 - 1;
    const x = Float32Array.from({ length: 48000 * seconds }, (_, i) => {
      const at = i / 48000;
      const key = at % 1 < 0.5 ? 0.1 : 0;
      return key * Math.sin(2 * Math.PI * 700 * at) + (at >= from ? key * Math.sin(2 * Math.PI * 900 * at) : 0) + 0.002 * noise();
    });
    const run = window.__cwTest.feedPcm(x, 48000, { pace, config: { mode: 'fixed', freq_hz: 700 } });
    window.__run = run.then((r) => r.stats);
    if (wait) await run;
  }, [seconds, pace, from ?? 1e9, wait]);
/** The page takes a run that has ended for one that goes on: the mark and the words for a screen reader are those of a running decoder. */
const asWhileRunning = (page) => page.evaluate(() => (window.__cw.wf.running = () => true));
const drawn = (page) => page.evaluate(() => new Promise((ok) => requestAnimationFrame(() => requestAnimationFrame(ok))));
/** Waits until the columns of the stopped picture that can be made are there. */
const made = (page) =>
  page.waitForFunction(() => {
    const p = window.__cw.wf.past;
    return !p || p.history.blank.subarray(0, p.history.rows).every((b) => b === 0);
  }, null, { timeout: 10000 }).then(() => true, () => false);
/** What a reader of the page knows of the picture: the columns, the mark and the buttons. */
const state = (page) =>
  page.evaluate(() => {
    const { wf } = window.__cw;
    const seen = (id) => !document.getElementById(id).hidden;
    return {
      end: wf.past?.end ?? null,
      newest: wf.log.seq,
      stopped: wf.stopped,
      pause: seen('wf-pause'),
      live: seen('wf-live'),
      older: seen('wf-older'),
      plate: wf.stopped ? wf.pastPlate?.text ?? '' : '',
      said: document.getElementById('wf-back-sr').textContent,
      freq: Number(document.getElementById('freq-input').value),
    };
  });
/** The pixels of the canvas as one text. */
const pixels = (page) => page.evaluate(() => document.getElementById('waterfall').toDataURL());

try {
  for (const horizontal of [false, true]) {
    const way = horizontal ? 'horizontal' : 'vertical';
    // 16 columns a second: a picture is 16 s
    const page = await t.open({ width: 1200, height: 800, storage: { wforient: way, wfspan: 'wide', ws: 'ragchew', wfspeed: 16, wfspeedv: 16 } });
    await play(page, 40);
    await asWhileRunning(page);
    await drawn(page);
    const before = await pixels(page);
    const live = await state(page);
    check(`${way}: live: a pause button, no "live" button and no mark`, live.pause && !live.live && !live.older && live.plate === '' && live.newest > 600, JSON.stringify(live));

    await page.keyboard.press('t');
    await drawn(page);
    const stopped = await state(page);
    check(`${way}: T stops the picture: its buttons, its mark and one word for a screen reader`,
      stopped.stopped && stopped.end === stopped.newest && !stopped.pause && stopped.live && stopped.older && stopped.plate === 'obraz stoi, koniec 0:00 temu' && stopped.said === 'Obraz stoi, dekodowanie trwa', JSON.stringify(stopped));
    check(`${way}: the mark is drawn`, (await pixels(page)) !== before);
    await page.keyboard.press('t');
    await drawn(page);
    check(`${way}: C6: T again: the live picture, pixel for pixel as it was`, (await pixels(page)) === before && !(await state(page)).stopped);
    check(`${way}: a screen reader hears that it runs again`, (await state(page)).said === 'Obraz znów na żywo');

    // drags: along time they move the picture, towards the future a live one stays
    const box = await page.locator('#waterfall').boundingBox();
    const pic = await page.evaluate(() => window.__cw.wf.picBox);
    const mid = { x: box.x + (pic.l + pic.r) / 2, y: box.y + (pic.t + pic.b) / 2 };
    const drag = async (dx, dy) => {
      await page.mouse.move(mid.x, mid.y);
      await page.mouse.down();
      await page.mouse.move(mid.x + dx, mid.y + dy, { steps: 6 });
      await page.mouse.up();
      await drawn(page);
    };
    const [wide, high] = [pic.r - pic.l, pic.b - pic.t];
    const toPast = (part) => (horizontal ? [part * wide, 0] : [0, -part * high]);
    const tuned = (await state(page)).freq;
    await drag(...toPast(-0.3));
    check(`${way}: a drag towards the future in the live picture does nothing`, !(await state(page)).stopped && (await state(page)).freq === tuned);
    await drag(...toPast(0.3));
    let s = await state(page);
    check(`${way}: a drag towards the past stops the picture and moves it back, tuning nothing`, s.stopped && Math.abs(s.newest - s.end - 0.3 * 256) <= 4 && s.freq === tuned, JSON.stringify(s));
    check(`${way}: its columns are made`, await made(page));
    const end = s.end;
    await drag(...toPast(-0.2)); // (a tenth of this low picture is under the 12 pixels at which a drag begins)
    s = await state(page);
    check(`${way}: a drag towards the future moves it forward`, s.stopped && Math.abs(s.end - end - 0.2 * 256) <= 3, JSON.stringify({ end, ...s }));
    await drag(...toPast(-0.9));
    check(`${way}: and to the newest column: live again`, !(await state(page)).stopped);
    check(`${way}: C6: the same pixels after that`, (await pixels(page)) === before);

    // the buttons and the click
    await page.click('#wf-pause');
    check(`${way}: the pause button stops; the focus goes to "live"`, (await state(page)).stopped && (await page.evaluate(() => document.activeElement.id)) === 'wf-live');
    await page.click('#wf-older');
    s = await state(page);
    check(`${way}: "earlier" moves half of the picture`, s.newest - s.end === 128, JSON.stringify(s));
    await page.click('#wf-newer');
    check(`${way}: "later" to the newest column is the live picture`, !(await state(page)).stopped);
    await page.click('#wf-pause');
    await page.click('#wf-older');
    await page.click('#wf-live');
    check(`${way}: "live" brings it back`, !(await state(page)).stopped);
    await page.click('#wf-pause');
    await page.click('#wf-older');
    await made(page);
    await drawn(page);
    const at = horizontal ? { x: mid.x, y: box.y + pic.t + 0.3 * high } : { x: box.x + pic.l + 0.3 * wide, y: mid.y };
    await page.mouse.click(at.x, at.y);
    await page.waitForFunction((f) => Number(document.getElementById('freq-input').value) !== f, tuned);
    check(`${way}: a click in a stopped picture tunes and brings the live one back`, !(await state(page)).stopped);

    // Esc, after what else takes it
    await page.evaluate(() => document.activeElement.blur());
    await page.keyboard.press('t');
    await page.evaluate(() => {
      document.getElementById('error-banner').hidden = false;
    });
    await page.keyboard.press('Escape');
    check(`${way}: Esc first puts the banner away`, (await state(page)).stopped && (await page.evaluate(() => document.getElementById('error-banner').hidden)));
    await page.keyboard.press('Escape');
    check(`${way}: and then brings the live picture back`, !(await state(page)).stopped);

    // as far back as a picture stays full; then speed, direction and zoom keep it standing
    await page.keyboard.press('t');
    for (let i = 0; i < 20; i++) await page.click('#wf-older', { force: true }); // (at the end the button is out: a click changes nothing)
    s = await state(page);
    check(`${way}: "earlier" ends where the picture is still full`, s.stopped && s.end === 256, JSON.stringify(s));
    check(`${way}: the oldest picture is made`, await made(page));
    const age = await page.evaluate(() => window.__cw.wf.pastPlate.text);
    check(`${way}: the mark tells how old its newest edge is`, /koniec 0:2\d temu/.test(age), age);
    await page.keyboard.press('Equal');
    await page.keyboard.press('Control+ArrowUp');
    await drawn(page);
    s = await state(page);
    check(`${way}: another speed and a zoom keep it standing`, s.stopped && s.end === 256, JSON.stringify(s));
    check(`${way}: the finer columns of a zoomed stopped picture come`,
      await page.waitForFunction(() => window.__cw.wf.fine.piece && window.__cw.wf.fine.cols.every((c) => c.seq === 0 || c.done), null, { timeout: 5000 }).then(() => true, () => false));
    await page.keyboard.press('Control+Home');
    await page.click('#wf-live');

    // the automatic returns: a new run, the RTTY mode
    await page.keyboard.press('t');
    await play(page, 1);
    check(`${way}: a new run shows the live picture`, !(await state(page)).stopped);
    await page.keyboard.press('t');
    await page.keyboard.press('Control+y');
    await drawn(page);
    check(`${way}: RTTY brings the live picture back`, !(await state(page)).stopped);
    await page.keyboard.press('Control+y');
    check(`${way}: no error on the page`, page.errors.length === 0, page.errors.join('; '));
    await page.context().close();
  }

  // C1: a column made anew has the colours that it had live; C2: the decoder goes on while the picture stands
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide', ws: 'ragchew', wfspeedv: 8 } });
    await play(page, 40);
    const snapshot = await page.evaluate(() => {
      const { wf } = window.__cw;
      const h = wf.live.history;
      window.__was = { seq: wf.log.seq, db: h.db.slice(), levels: h.levels.slice(), head: h.head, rgba: h.render(wf.range, wf.auto, wf.style) };
      return wf.log.seq;
    });
    await page.evaluate(() => window.__cw.wf.setSpeed(16));
    await play(page, 30);
    await page.evaluate((seq) => window.__cw.wf.showPast(seq), snapshot);
    check('C1: the columns of 40 s ago are made', await made(page));
    // the colour of a point is a step of the scale of 256 steps; the steps of the look are up to 5 units of red, green or blue, told beside
    const c1 = await page.evaluate(async () => {
      const { scaleOf, unitOf } = await import('./waterfall-levels.js');
      const { wf } = window.__cw;
      const was = window.__was;
      const h = wf.history;
      const { cols, rows } = h;
      const step = (db, levels, at, v) => Math.round(unitOf(v, ...Object.values(scaleOf(levels[at * 3], levels[at * 3 + 1], wf.range, wf.auto, levels[at * 3 + 2]))) * 255);
      let far = 0;
      let most = 0;
      for (let n = 0; n < rows; n++) {
        const old = (was.head - rows + n + 512) % 256;
        for (let c = 0; c < cols; c++) {
          const d = Math.abs(step(null, was.levels, old, was.db[old * cols + c]) - step(null, h.levels, n, h.db[n * cols + c]));
          most = Math.max(most, d);
          if (d > 1) far++;
        }
      }
      const now = h.render(wf.range, wf.auto, wf.style);
      let rgbFar = 0;
      let rgbMost = 0;
      for (let i = 0; i < now.length; i += 4) {
        const d = Math.max(...[0, 1, 2].map((k) => Math.abs(was.rgba[i + k] - now[i + k])));
        rgbMost = Math.max(rgbMost, d);
        if (d > 1) rgbFar++;
      }
      return { points: rows * cols, far, most, rgbFar, rgbMost };
    });
    console.log('C1', JSON.stringify(c1));
    check('C1: their colours are those of the live picture, to a step of the scale', c1.points > 100000 && c1.far <= c1.points / 1000 && c1.most <= 3, JSON.stringify(c1));
    await page.context().close();

    // C2: the same run with and without stopping and moving the picture
    const texts = [];
    for (const stop of [false, true]) {
      const p = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide', ws: 'ragchew', wfspeed: 24, wfspeedv: 24 } });
      if (!stop) await p.feed('contest');
      else {
        await p.evaluate(async () => {
          const samples = new Float32Array(await (await fetch('/clip/contest.f32')).arrayBuffer());
          window.__run = window.__cwTest.feedPcm(samples, 48000, { pace: 8 });
        });
        await p.waitForFunction(() => window.__cw.wf.log.seq > 700, null, { timeout: 60000 }); // (two pictures and more)
        await p.evaluate(() => window.__cw.wf.backStop());
        const first = await p.evaluate(() => window.__cw.wf.log.seq);
        for (let i = 0; i < 6; i++) await p.evaluate((i) => (i % 3 === 2 ? window.__cw.wf.backStep(-1) : window.__cw.wf.backStep(1)), i);
        await p.waitForTimeout(500);
        const s = await state(p);
        check('C2: the columns of the decoder go on while the picture stands', s.stopped && s.newest > first, JSON.stringify({ first, ...s }));
        await p.evaluate(() => window.__run);
      }
      texts.push(await p.evaluate(() => window.__cwTest.text()));
      await p.context().close();
    }
    check('C2: the text of the run is the same with a stopped picture', texts[0].length > 20 && texts[0] === texts[1], JSON.stringify(texts));
  }

  // C8: the letters of a stopped picture stand where they stood live, so many columns further on
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wforient: 'horizontal', wfspan: 'wide', ws: 'ragchew', wfspeed: 8 } });
    // "CQ TEST" and a pause, over and over, at 20 WPM
    await page.evaluate(async () => {
      const units = '===.=.===.=...===.===.=.===.......===...=...=.=.=...===.......';
      let s = 7;
      const noise = () => ((s = (s * 48271) % 2147483647) / 2147483647) * 2 - 1;
      const x = Float32Array.from({ length: 48000 * 60 }, (_, i) => (units[Math.floor(i / 48000 / 0.06) % units.length] === '=' ? 0.1 : 0) * Math.sin((2 * Math.PI * 700 * i) / 48000) + 0.002 * noise());
      await window.__cwTest.feedPcm(x, 48000, { pace: 0, config: { mode: 'fixed', freq_hz: 700 } });
    });
    await page.waitForFunction(() => window.__cw.wf.wordSpots.length > 3, null, { timeout: 10000 });
    const spots = () => page.evaluate(() => {
      const { wf } = window.__cw;
      return { at: wf.wordSpots.map((s) => s.x), column: wf.lastLetterColumn };
    });
    const live = await spots();
    await page.evaluate(() => window.__cw.wf.backFrom(window.__cw.wf.log.seq, 32));
    await made(page);
    await page.waitForFunction(() => JSON.parse(window.__cw.wf.lettersAsked).past);
    await page.waitForTimeout(500);
    const past = await spots();
    const width = await page.evaluate(() => window.__cw.wf.spotsColumnPx);
    // a word of the past stands 32 columns right of where it stood live (those at the left edge came from outside the live picture)
    const shift = past.at.filter((x) => x - 32 * width > Math.min(...live.at)).map((x) => Math.min(...live.at.map((k) => Math.abs(k - (x - 32 * width)))) / width);
    console.log('C8', JSON.stringify({ live: live.at.length, past: past.at.length, matched: shift.length, worst: Math.max(...shift) }));
    check('C8: the letters of a stopped picture stand at their signal as on the live one', shift.length > 2 && Math.max(...shift) <= 1, JSON.stringify({ shift, width }));
    await page.context().close();
  }

  // a drag towards the future on the live picture, a drag that reaches the live one and turns back, "Later" after a long stand
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide', ws: 'ragchew', wfspeed: 8, wfspeedv: 8 } });
    // (one run: another one would bring the live picture back by itself)
    await play(page, 460, { wait: false });
    await page.waitForFunction(() => window.__cw.wf.log.seq > 450, null, { timeout: 30000 });
    const drags = await page.evaluate(() => {
      const { wf } = window.__cw;
      const seen = [];
      wf.backDrag(true, 0);
      wf.log.seq += 5; // columns that came while the pointer was held
      wf.backDrag(false, -0.0001);
      seen.push(wf.stopped);
      wf.log.seq -= 5;
      wf.backDrag(true, 0);
      for (const older of [0.5, -1, 0.5]) {
        wf.backDrag(false, older);
        seen.push(wf.stopped);
      }
      wf.backLive();
      wf.backFrom(wf.log.seq, 64);
      return { seen, stood: wf.past.end };
    });
    check('a drag towards the future never stops the live picture, and one that has reached it may turn back', drags.seen.join() === 'false,true,false,true', drags.seen.join());
    await page.evaluate(() => window.__run);
    await page.evaluate(() => window.__cw.wf.backStep(-1));
    const whole = await made(page);
    const after = await page.evaluate(() => window.__cw.wf.past?.end ?? null);
    check('"Later" after a long stand shows what can be made', whole && after !== null && after > drags.stood + 500, JSON.stringify({ ...drags, after, whole }));
    await page.context().close();
  }

  // a drag that began on the live picture, with rows arriving at 31 columns a second (the sound comes at its own pace)
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide', ws: 'ragchew', wfspeed: 31, wfspeedv: 31 } });
    await play(page, 60, { pace: 1, wait: false });
    await page.waitForFunction(() => window.__cw.wf.log.seq > 200, null, { timeout: 30000 });
    const got = await page.evaluate(async () => {
      const { wf } = window.__cw;
      const rest = (ms) => new Promise((ok) => setTimeout(ok, ms));
      const column = 1 / wf.columnsAcross();
      const bad = [];
      const from = wf.log.seq;
      wf.backDrag(true, 0);
      wf.backDrag(false, -2 * column);
      for (let k = 0; k < 30; k++) {
        await rest(100);
        wf.backDrag(false, -(k % 3) * column);
        if (wf.stopped) bad.push(`a${k}`);
      }
      wf.backDrag(true, 0);
      for (let k = 0; k < 10; k++) {
        await rest(100);
        wf.backDrag(false, 0.3 * column);
        if (wf.stopped) bad.push(`b${k}`);
      }
      wf.backDrag(true, 0);
      await rest(2000);
      const now = wf.log.seq;
      wf.backDrag(false, 10 * column);
      if (wf.past?.end !== now - 10) bad.push(`c ${wf.past?.end} ${now}`);
      for (let k = 0; k < 30; k++) {
        await rest(100);
        wf.backDrag(false, 10 * column);
        if (wf.past?.end !== now - 10) bad.push(`held${k}`);
      }
      wf.backDrag(false, -column);
      if (wf.stopped) bad.push('d');
      return { bad, ran: wf.log.seq - from };
    });
    check('a drag from the live picture is counted from the live picture while rows arrive', got.bad.length === 0 && got.ran > 200, JSON.stringify(got));
    await page.context().close();
  }

  // the step is half of the shown columns and the buttons say its time; a held button repeats; a narrow picture has the short mark
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide', ws: 'ragchew', wfspeed: 31, wfspeedv: 31 } });
    await play(page, 100);
    await page.keyboard.press('t');
    const told = () =>
      page.evaluate(() => {
        const { wf } = window.__cw;
        const older = document.getElementById('wf-older');
        const from = wf.past.end;
        wf.backStep(1);
        const moved = from - wf.past.end;
        wf.backStep(-1);
        return { label: older.textContent, newer: document.getElementById('wf-newer').textContent, name: older.getAttribute('aria-label'), title: older.title, moved, columns: wf.columnsAcross() };
      });
    // a stopped picture keeps its columns: the speed of the live one does not change what its buttons say
    await page.evaluate(() => window.__cw.wf.backStep(1));
    const halves = [await told()];
    for (const speed of [4, 8]) {
      await page.evaluate(() => window.__cw.wf.backLive());
      const other = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide', ws: 'ragchew', wfspeed: speed, wfspeedv: speed } });
      await play(other, 90);
      await other.keyboard.press('t');
      await other.evaluate(() => window.__cw.wf.backStep(1));
      halves.push(await other.evaluate(() => ({ label: document.getElementById('wf-older').textContent, moved: window.__cw.wf.stepColumns(), columns: window.__cw.wf.columnsAcross() })));
      await other.context().close();
    }
    check('a press moves by half of what is shown, and the buttons say how long', halves.every((h) => h.moved === h.columns / 2) && halves.map((h) => h.label).join() === '\u22124 s,\u221232 s,\u221216 s' && halves[0].newer === '+4 s' && halves[0].name === 'Wcześniej (\u22124 s)' && halves[0].title === halves[0].name, JSON.stringify(halves));
    await page.evaluate(() => {
      window.__cw.wf.backLive();
      window.__cw.wf.setLook({ ...window.__cw.wf.style, kind: 'ridge' });
      window.__cw.wf.backStop();
    });
    await drawn(page);
    const ridge = await told();
    check('with ridges the step is half of its fewer columns', ridge.moved === Math.round(ridge.columns / 2) && ridge.columns < 64 && ridge.label === `\u2212${Math.round(ridge.moved / 31)} s`, JSON.stringify(ridge));

    // held: (a step of the ridges look is made at once)
    const end = () => page.evaluate(() => window.__cw.wf.past?.end ?? null);
    const count = (ms) =>
      page.evaluate(
        (time) =>
          new Promise((done) => {
            const { wf } = window.__cw;
            let last = wf.past?.end ?? null;
            let n = 0;
            const look = setInterval(() => {
              const now = wf.past?.end ?? null;
              if (now !== last) n++;
              last = now;
            }, 20);
            setTimeout(() => {
              clearInterval(look);
              done(n);
            }, time);
          }),
        ms,
      );
    await page.evaluate(() => window.__cw.wf.backLive());
    await page.keyboard.press('t');
    const centre = async (id) => {
      const r = await page.locator(id).boundingBox();
      return [r.x + r.width / 2, r.y + r.height / 2];
    };
    const older = await centre('#wf-older');
    const first = await end();
    await page.mouse.move(...older);
    await page.mouse.down();
    const onPress = first - (await end());
    const early = await count(300);
    const later = await count(650);
    await page.mouse.move(older[0], older[1] - 200);
    const left = await count(600);
    await page.mouse.move(...older);
    const back = await count(600);
    await page.mouse.up();
    check('a held button: a step on the press, none before 400 ms, then every 150 ms; none after the pointer has left', onPress === ridge.moved && early === 0 && later >= 3 && later <= 5 && left === 0 && back === 0, JSON.stringify({ onPress, early, later, left, back }));
    for (const key of ['Enter', ' ']) {
      await page.evaluate(() => {
        window.__cw.wf.backLive();
        window.__cw.wf.backStop();
        document.getElementById('wf-older').focus();
      });
      const from = await end();
      await page.keyboard.down(key === ' ' ? 'Space' : key);
      const one = from - (await end());
      const more = await count(950);
      await page.keyboard.up(key === ' ' ? 'Space' : key);
      const after = await count(500);
      check(`held ${key === ' ' ? 'Space' : key} on the button repeats the same way`, one === ridge.moved && more >= 3 && more <= 5 && after === 0, JSON.stringify({ one, more, after }));
    }
    // both ends
    await page.mouse.move(...older);
    await page.mouse.down();
    await page.waitForFunction(() => document.getElementById('wf-older').getAttribute('aria-disabled') === 'true', null, { timeout: 90000 });
    const atOldest = await end();
    const still = await count(600);
    await page.mouse.up();
    check('held, "Earlier" ends at the oldest picture', still === 0 && (await page.getAttribute('#wf-older', 'aria-disabled')) === 'true', JSON.stringify({ atOldest, still, first }));
    await page.mouse.move(...(await centre('#wf-newer')));
    await page.mouse.down();
    await page.waitForFunction(() => !window.__cw.wf.stopped, null, { timeout: 60000 });
    const gone = await count(600);
    await page.mouse.up();
    check('held, "Later" ends at the present, and the picture stays live', gone === 0 && (await end()) === null);

    await asWhileRunning(page);
    // the mark: short under 420 CSS pixels
    const marks = await page.evaluate(() => {
      const { wf } = window.__cw;
      wf.backStop();
      const ctx = document.createElement('canvas').getContext('2d');
      const got = [419, 421].map((w) => {
        wf.paintPastMark(ctx, { x: 0, y: 0, w, h: 150 }, 1, { warn: '#fa0', ink: '#000' });
        return { text: wf.pastPlate.text, sentence: wf.pastPlate.sentence, sr: document.getElementById('wf-back-mark').textContent };
      });
      return got;
    });
    check('a narrow picture has the pause sign and the age, the sentence for a screen reader', /^\d+:\d\d$/.test(marks[0].text) && marks[0].sr === marks[0].sentence && marks[0].sentence.includes(marks[0].text) && marks[1].text === marks[1].sentence && marks[1].sr === '', JSON.stringify(marks));
    await page.context().close();
  }

  // "Earlier" goes out at the oldest column that can be made
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide', ws: 'ragchew', wfspeed: 8, wfspeedv: 8 } });
    await play(page, 60);
    await page.keyboard.press('t');
    const out = () => page.getAttribute('#wf-older', 'aria-disabled');
    const before = await out();
    await page.evaluate(() => window.__cw.wf.backFrom(window.__cw.wf.log.seq, 1e9));
    check('"Earlier" goes out at the oldest picture and not before', before === 'false' && (await out()) === 'true', `${before} ${await out()}`);
    await page.context().close();
  }

  // the age that is told counts the time that the receiver was away, as that of the program; the place in the sound does not
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wforient: 'horizontal', wfspan: 'wide', ws: 'ragchew', wfspeed: 8 } });
    await play(page, 60);
    await asWhileRunning(page);
    await page.evaluate(() => (window.__cw.wf.headS = () => 60)); // the newest sound, for the place that the edge has in it
    await page.evaluate(() => window.__cw.wf.backFrom(window.__cw.wf.log.seq, 10 * 8));
    await drawn(page);
    const told = () =>
      page.evaluate(() => {
        const { wf, stats } = window.__cw;
        const scale = [];
        const ctx = document.createElement('canvas').getContext('2d');
        ctx.fillText = (text) => scale.push(Number(/^-(\d+) s$/.exec(text)?.[1]));
        wf.paintTimeScale(ctx, { x: 0, y: 0, w: 900, h: 150 }, 1, { dim: '#999' });
        return { rows: wf.pastAgeS(), told: wf.pastToldS(), mark: wf.pastPlate.text, head: wf.seenHeadS(), scale, ends: wf.past.endsS, now: stats.streamTime };
      });
    const here = await told();
    const counts = (got, away) =>
      Math.abs(got.told - here.rows - away) < 1e-6 && got.mark === `obraz stoi, koniec ${ageClock(here.rows + away)} temu` && got.rows === here.rows && got.head === here.head
      && got.scale.length > 0 && got.scale.every((s) => s > Math.round(here.rows + away));
    check('without an outage the told age is that of the rows', here.rows > 5 && Math.abs(here.head - (60 - here.rows)) < 1e-6 && here.ends < here.now - 5 && counts(here, 0), JSON.stringify(here));
    // the receiver is away, and longer: no row comes, and the mark is drawn again by itself
    const seen = [];
    for (const away of [40, 45]) {
      await page.evaluate((s) => (window.__cw.away = s), away);
      await page.waitForTimeout(800);
      seen.push([await told(), away]);
    }
    check('it counts the time that the receiver is away, and the mark goes on', seen.every(([got, away]) => counts(got, away)), JSON.stringify(seen));
    // it is back: the hours of the session know the outage now
    await page.evaluate(() => {
      const cw = window.__cw;
      cw.away = 0;
      const at = cw.stats.streamTime - 0.5;
      cw.anchorMs = 1000000;
      cw.clockPoints.length = 0;
      cw.clockPoints.push({ t: at, unix: 1000 + at + 40 });
    });
    await page.waitForTimeout(800);
    const back = await told();
    check('and the outage stays in it when the receiver is back', counts(back, 40), JSON.stringify(back));
    // no row comes during an outage: the page's clock for it asks the picture, which is dirtied only when the text has changed
    const asked = await page.evaluate(async () => {
      const { wf } = window.__cw;
      let calls = 0;
      const tell = wf.tellAge;
      wf.tellAge = function () {
        calls++;
        return tell.call(this);
      };
      await new Promise((ok) => setTimeout(ok, 1200));
      wf.tellAge = tell;
      wf.awayS = () => 70;
      const dirtied = [0, 1].map(() => {
        wf.dirty = false;
        wf.tellAge();
        return wf.dirty;
      });
      return { calls, dirtied };
    });
    check('the clock of an outage asks for the age, and only a new text draws again', asked.calls >= 2 && asked.dirtied.join() === 'true,false', JSON.stringify(asked));
    check('the told age: no error on the page', page.errors.length === 0, page.errors.join('; '));
    await page.context().close();
  }

  // C5 and C8: what stands on a stopped picture stands at its time
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wforient: 'horizontal', wfspan: 'wide', ws: 'ragchew', wfspeed: 16 } });
    await play(page, 30, { from: 20 });
    // back until the newest edge stands a little before the second tone began
    await page.evaluate(() => window.__cw.wf.backFrom(window.__cw.wf.log.seq, 8 * 16));
    await made(page);
    const c5 = await page.evaluate(() => {
      const { wf } = window.__cw;
      const h = wf.history;
      const col = Math.round(900 / (8000 / 1024)) - 26;
      let first = null;
      for (let i = 0; i < h.rows && first === null; i++) if (h.db[i * h.cols + col] > h.db[i * h.cols + col - 20] + 20) first = i;
      return { age: wf.pastAgeS(), first, rows: h.rows, at: first === null ? null : wf.times.starts[first] };
    });
    check('C5: the age of the newest edge is that of the run', Math.abs(c5.age - 8) <= 1, JSON.stringify(c5));
    console.log('C5', JSON.stringify(c5));
    check('C5: the tone that began at 20 s stands at its column', c5.at !== null && Math.abs(c5.at - 20) <= 1 / 16, JSON.stringify(c5));
    const c8 = await page.evaluate(() => {
      const { wf } = window.__cw;
      const end = wf.past.endsS;
      return { past: wf.placeOf(end + 0.1), edge: wf.placeOf(end - 0.01), asked: JSON.parse(wf.lettersAsked).past, end, spots: wf.wordSpots.length };
    });
    check('C8: nothing after the newest edge has a place, and the decoder is told the edges', c8.past === null && c8.edge <= 256 && c8.asked?.[1] === c8.end && c8.asked[0] < c8.end, JSON.stringify(c8));

    // hidden on a stopped picture: the labels and signs of stations, the places of the DX station
    const hidden = await page.evaluate(() => {
      const { wf } = window.__cw;
      wf.setPlaces([700, 800]);
      wf.draw();
      const on = { labels: wf.labelHits.length, places: wf.placeTriangles(600, 1).length, marks: wf.seenMarkers().filter((m) => !m.target).length };
      wf.backLive();
      wf.draw();
      return { on, live: wf.placeTriangles(600, 1).length };
    });
    check('a stopped picture has no labels of stations and no places of the DX station', hidden.on.labels === 0 && hidden.on.places === 0 && hidden.on.marks === 0 && hidden.live === 2, JSON.stringify(hidden));

    // C7: whatever is done, the newest column is on the edge if and only if there is neither the mark nor the "live" button
    const c7 = await page.evaluate(async () => {
      const { wf } = window.__cw;
      let s = 11;
      const rand = (n) => (s = (s * 48271) % 2147483647) % n;
      const bad = [];
      const acts = [
        () => wf.backToggle(), () => wf.backStep(1), () => wf.backStep(-1), () => wf.backLive(), () => wf.backStop(),
        () => wf.backDrag(true, 0), () => wf.backDrag(false, (rand(400) - 200) / 100), () => wf.setSpeed(1 + rand(31)),
        () => wf.setOrientation(rand(2) === 1), () => wf.zoomStep(rand(2) ? 1 : -1), () => wf.setZoom(null), () => wf.moveStep(rand(2) ? 1 : -1),
      ];
      for (let i = 0; i < 1000; i++) {
        const k = rand(acts.length);
        acts[k]();
        if (i % 7 === 0) wf.draw();
        const atEdge = !wf.past || wf.past.end === wf.log.seq;
        const marked = !document.getElementById('wf-live').hidden;
        // (a picture that was stopped at the newest column stands: it is marked, and the next column leaves it behind)
        if ((!wf.past) === marked || (!atEdge && !marked)) bad.push([i, k, wf.past?.end ?? null, wf.log.seq, marked]);
      }
      wf.backLive();
      return bad;
    });
    check('C7: 1000 random actions: the mark and "live" stand exactly on a stopped picture', c7.length === 0, JSON.stringify(c7.slice(0, 5)));
    check('C5, C7, C8: no error on the page', page.errors.length === 0, page.errors.join('; '));
    await page.context().close();
  }

  // a phone: the row under the picture keeps its height, one finger along time moves a stopped picture and does not scroll the page
  for (const [width, height] of [[360, 640], [320, 568]]) {
    for (const lang of ['pl', 'de']) {
      const name = `${width}x${height} ${lang}`;
      const page = await t.open({ width, height, lang, touch: true, storage: { wfspan: 'wide', ws: 'ragchew', wfspeedv: 16 } });
      await play(page, 40);
      await drawn(page);
      const row = () => page.evaluate(() => {
        const bar = document.querySelector('.wf-bar').getBoundingClientRect();
        const out = [...document.querySelectorAll('.wf-bar button')].filter((b) => b.offsetParent).map((b) => b.getBoundingClientRect());
        return { h: Math.round(bar.height), wide: document.documentElement.scrollWidth, over: out.filter((r) => r.left < -0.5 || r.right > innerWidth + 0.5).length, low: Math.min(...out.map((r) => r.height)) };
      });
      const live = await row();
      await page.shot(`wf-back-${width}-${lang}-live.png`);
      await page.click('#wf-pause');
      await drawn(page);
      const stopped = await row();
      await page.shot(`wf-back-${width}-${lang}.png`);
      check(`${name}: the row keeps its height and fits, live and stopped`, live.h === stopped.h && live.over === 0 && stopped.over === 0 && live.wide <= width && stopped.wide <= width, JSON.stringify({ live, stopped }));
      check(`${name}: its buttons can be hit by a finger`, stopped.low >= 40, JSON.stringify(stopped));
      if (lang === 'pl') {
        const box = await page.locator('#waterfall').boundingBox();
        const session = await page.context().newCDPSession(page);
        const touch = async (type, y) => session.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x: box.x + box.width / 2, y }] });
        const before = await state(page);
        const scrolled = await page.evaluate(() => scrollY);
        await touch('touchStart', box.y + box.height * 0.7);
        for (let i = 1; i <= 8; i++) await touch('touchMove', box.y + box.height * (0.7 - (0.4 * i) / 8));
        await touch('touchEnd');
        await drawn(page);
        const after = await state(page);
        check(`${name}: one finger along time moves the stopped picture, not the page`, after.stopped && before.end - after.end > 40 && (await page.evaluate(() => scrollY)) === scrolled, JSON.stringify({ before: before.end, after: after.end }));
      }
      check(`${name}: no error on the page`, page.errors.length === 0, page.errors.join('; '));
      await page.context().close();
    }
  }
  // one press is one change (a held key or button does not make the picture flicker), and "Live" stands where the pause button was
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide', ws: 'ragchew', wfspeed: 31, wfspeedv: 31 } });
    await play(page, 30);
    await drawn(page);
    const stopped = () => page.evaluate(() => window.__cw.wf.stopped);
    for (const key of ['Enter', ' ']) {
      await page.focus('#wf-pause');
      await page.keyboard.down(key);
      const flips = [];
      for (let i = 0; i < 6; i++) {
        await page.keyboard.down(key); // (Playwright marks it a repeat)
        flips.push(await stopped());
      }
      await page.keyboard.up(key);
      flips.push(await stopped());
      // (a Space presses a button when it is let go)
      check(`held ${key === ' ' ? 'Space' : key} on the pause button changes the picture once`, flips.at(-1) && new Set(flips.slice(key === ' ' ? flips.length - 1 : 0)).size === 1, JSON.stringify(flips));
      await page.click('#wf-live');
    }
    await page.evaluate(() => document.activeElement?.blur());
    await page.keyboard.down('t');
    const t1 = await stopped();
    for (let i = 0; i < 5; i++) await page.keyboard.down('t');
    const t2 = await stopped();
    await page.keyboard.up('t');
    check('a held T stops the picture once', t1 && t2, JSON.stringify([t1, t2]));
    await page.click('#wf-live');
    for (const key of ['Enter', ' ']) {
      await page.evaluate(() => {
        const { wf } = window.__cw;
        wf.backStop();
        wf.backStep(1);
      });
      await page.focus('#wf-newer');
      await page.keyboard.down(key);
      await page.waitForFunction(() => !window.__cw.wf.stopped, null, { timeout: 5000 });
      const seen = [];
      for (let i = 0; i < 6; i++) {
        await page.keyboard.down(key);
        seen.push(await stopped());
      }
      await page.keyboard.up(key);
      await page.waitForTimeout(100);
      seen.push(await stopped());
      check(`"Later" held with ${key === ' ' ? 'Space' : key} until the present stays live, the focus on the pause button`, seen.every((v) => !v) && (await page.evaluate(() => document.activeElement.id)) === 'wf-pause', JSON.stringify(seen));
    }
    const box = await page.locator('#wf-pause').boundingBox();
    const at = [box.x + box.width / 2, box.y + box.height / 2];
    await page.mouse.click(...at);
    const one = await stopped();
    const live = await page.locator('#wf-live').boundingBox();
    const order = await page.evaluate(() => ['wf-live', 'wf-older', 'wf-newer'].map((id) => document.getElementById(id).getBoundingClientRect().x));
    await page.mouse.click(...at);
    check('"Live" stands where the pause button was: a double click there is live again', one && !(await stopped()) && at[0] >= live.x && at[0] <= live.x + live.width && order[0] < order[1] && order[1] < order[2], JSON.stringify({ one, at, live, order }));
    check('one press: no error on the page', page.errors.length === 0, page.errors.join('; '));
    await page.context().close();
  }

  // once the run is over nothing ages: the mark says only that the picture stands; and it begins under the banner of an alarm
  for (const horizontal of [false, true]) {
    const way = horizontal ? 'horizontal' : 'vertical';
    const page = await t.open({ width: 1200, height: 800, storage: { wforient: way, wfspan: 'wide', ws: 'ragchew', wfspeed: 8, wfspeedv: 8 } });
    await play(page, 30, { pace: 4, wait: false });
    await page.waitForFunction(() => window.__cw.wf.log.seq > 100, null, { timeout: 30000 });
    await page.evaluate(() => window.__cw.wf.backStop());
    await drawn(page);
    const going = await page.evaluate(() => window.__cw.wf.pastPlate.sentence);
    check(`${way}: while the run goes on the mark tells the age`, /^obraz stoi, koniec 0:0\d temu$/.test(going), going);
    await page.evaluate(() => window.__run);
    await drawn(page);
    const mark = () => page.evaluate(() => ({ plate: window.__cw.wf.pastPlate, sr: document.getElementById('wf-back-sr').textContent }));
    const s = await mark();
    check(`${way}: without a running decoder the mark has no age, and a screen reader hears no "decoding goes on"`, s.plate.sentence === 'obraz stoi' && s.plate.text === 'obraz stoi' && s.sr === 'Obraz waterfalla stoi.', JSON.stringify(s));
    const top = s.plate.box[1];
    await page.evaluate((v) => window.__cw.wf.setCovered(v), top + 30);
    await drawn(page);
    const under = (await mark()).plate.box[1];
    await page.evaluate(() => window.__cw.wf.setCovered(5000));
    await drawn(page);
    const none = (await mark()).plate.box[1];
    check(`${way}: the mark begins under the banner, unless too little is left there`, under >= top + 30 && (!horizontal || Math.abs(none - top) < 1), JSON.stringify({ top, under, none }));
    await page.context().close();
  }

  // a drag along time begins 12 pixels from the press: a shorter one is a click where it was pressed
  for (const horizontal of [false, true]) {
    const way = horizontal ? 'horizontal' : 'vertical';
    for (const zoomed of [false, true]) {
      const page = await t.open({ width: 1200, height: 800, storage: { wforient: way, wfspan: 'wide', ws: 'ragchew', wfspeed: 16, wfspeedv: 16 } });
      await play(page, 40);
      if (zoomed) await page.keyboard.press('Control+ArrowUp');
      await drawn(page);
      const box = await page.locator('#waterfall').boundingBox();
      const pic = await page.evaluate(() => window.__cw.wf.picBox);
      const at = { x: box.x + pic.l + (pic.r - pic.l) * 0.6, y: box.y + pic.t + (pic.b - pic.t) * 0.6 };
      const tone = () => page.evaluate(() => Number(document.getElementById('freq-input').value));
      const reset = () =>
        page.evaluate(() => {
          window.__cw.wf.backLive();
          const f = document.getElementById('freq-input');
          f.value = '1500';
          f.dispatchEvent(new Event('change'));
        });
      await reset();
      await page.mouse.click(at.x, at.y);
      await page.waitForFunction(() => document.getElementById('freq-input').value !== '1500', null, { timeout: 5000 });
      const clicked = await tone();
      const got = [];
      for (const [far, sign] of [[5, 1], [8, 1], [11, 1], [8, -1], [14, 1], [14, -1]]) {
        await reset();
        await page.mouse.move(at.x, at.y);
        await page.mouse.down();
        const [dx, dy] = horizontal ? [sign, 0] : [0, -sign];
        await page.mouse.move(at.x + dx * far, at.y + dy * far, { steps: 4 });
        await page.mouse.up();
        await page.waitForTimeout(200);
        got.push({ far, sign, stopped: await page.evaluate(() => window.__cw.wf.stopped), tone: await tone() });
      }
      const ok = got.every((g) => (g.far < 12 ? !g.stopped && Math.abs(g.tone - clicked) <= 10 : g.tone === 1500 && g.stopped === g.sign > 0));
      check(`${way}${zoomed ? ', zoomed' : ''}: a drag along time under 12 pixels is a click, a longer one moves the picture and tunes nothing`, ok, JSON.stringify({ clicked, got }));
      await page.context().close();
    }
  }

  // Shift with an arrow: a step earlier or later, a held one as a held button, never while a field has the keyboard
  {
    const page = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide', ws: 'ragchew', wfspeed: 31, wfspeedv: 31 } });
    await play(page, 120);
    await drawn(page);
    const behind = () => page.evaluate(() => (window.__cw.wf.past ? window.__cw.wf.log.seq - window.__cw.wf.past.end : null));
    await page.keyboard.press('Shift+ArrowDown');
    const none = await behind();
    await page.keyboard.press('Shift+ArrowUp');
    const one = await behind();
    await page.keyboard.press('Shift+ArrowUp');
    const two = await behind();
    await page.keyboard.press('Shift+ArrowDown');
    check('Shift+↑ stops and steps back, Shift+↓ steps forward, and does nothing on the live picture', none === null && one > 0 && two === 2 * one && (await behind()) === one, JSON.stringify({ none, one, two }));
    await page.keyboard.down('Shift');
    await page.keyboard.down('ArrowUp');
    for (let i = 0; i < 6; i++) await page.keyboard.down('ArrowUp'); // (Playwright marks these repeats)
    const early = await behind();
    for (let i = 0; i < 10; i++) {
      await page.waitForTimeout(100);
      await page.keyboard.down('ArrowUp');
    }
    const later = await behind();
    await page.keyboard.up('ArrowUp');
    await page.keyboard.up('Shift');
    check('held Shift+↑: one step at once, more only after 400 ms', early === 2 * one && later >= 4 * one, JSON.stringify({ one, early, later }));
    await page.evaluate(() => {
      document.activeElement?.blur();
      const words = document.createTreeWalker(document.getElementById('shortcuts-text').closest('body').querySelector('.ws-switch, header, main'), NodeFilter.SHOW_TEXT);
      let node = words.nextNode();
      while (node && (node.textContent.trim().length < 3 || !node.parentElement.getClientRects().length)) node = words.nextNode();
      document.getSelection().setBaseAndExtent(node, 0, node, node.textContent.length);
    });
    const picked = await page.evaluate(() => {
      window.__key = null;
      addEventListener('keydown', (e) => (window.__key = e), { once: true });
      return String(document.getSelection());
    });
    await page.keyboard.press('Shift+ArrowUp');
    const taken = await page.evaluate(() => window.__key?.defaultPrevented);
    check('not while a text is selected: the keys stay with the selection', picked.length >= 3 && taken === false && (await behind()) === later, JSON.stringify({ picked, taken, at: await behind(), later }));
    await page.evaluate(() => document.getSelection().removeAllRanges());
    await page.focus('#freq-input');
    await page.keyboard.press('Shift+ArrowUp');
    check('not while a field has the keyboard', (await behind()) === later);
    check('the list of the shortcuts has the row', (await page.evaluate(() => document.getElementById('shortcuts-text').textContent)).includes('Shift+↑/↓ waterfall o krok'));
    await page.context().close();
  }

} catch (e) {
  check('the test ran to its end', false, e.stack);
}
await t.finish();
