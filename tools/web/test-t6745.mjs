// T67.45 and T67.46b: the looks that it was chosen:. Each part says which point it is of (docs/results/t6745-wyglad.md).
// usage: node tools/web/test-t6745.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('t6745');
const { check } = t;
const area = (call, field, more = {}) => ({ call, to: null, report: '5NN', field, field_display: field, times: 1, alts: [], zone_ok: null, zone_note: null, ...more });
const cards = (run, caller) => ({
  workspace: 'contest', calls: [], channel_calls: [], dx: null, notes: null,
  exchange: { caption: 'serial', ...caller, sender: true, run, caller, swapped: false, swappable: true, previous: [] },
});
const frame = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));

try {
  // ---- point 1: the number of the caller that was read in one transmission only ----
  const HEAR = 'sprawdź ze słuchu';
  await t.each([[1366, 768], [1400, 900], [1024, 600], [390, 844]], async ([width, height], check) => {
    const page = await t.open({ width, height, storage: { ws: 'contest' } });
    if (width < 760) await page.click('#side-toggle');
    const look = async (byEar) => {
      await page.evaluate((x) => window.__cw.sideCards.update(x), cards(area('DL1ABC', '14'), area('SP8ABC', '300', byEar ? { by_ear: true } : {})));
      await page.evaluate(frame);
      return page.evaluate(() => {
        const probe = document.createElement('i');
        document.body.append(probe);
        const of = (v) => ((probe.style.color = `var(${v})`), getComputedStyle(probe).color);
        const [warn, text] = [of('--by-ear, var(--warn)'), of('--text')];
        probe.remove();
        const card = document.getElementById('card-exchange');
        const b = [...card.querySelectorAll('.xf button.big')].map((e) => ({ text: e.textContent, warn: getComputedStyle(e).color === warn, plain: getComputedStyle(e).color === text, title: e.title, name: e.getAttribute('aria-label'), note: e.closest('.xf').dataset.note, box: JSON.stringify(e.getBoundingClientRect()) }));
        const line = document.querySelector('#exchange-line .by-ear');
        return { b, line: line && [line.textContent, line.title, getComputedStyle(line, '::after').content], height: card.getBoundingClientRect().height };
      });
    };
    const once = await look(true);
    const twice = await look(false);
    const at = `P1 ${width}x${height}`;
    const [n, m] = [once.b[5], twice.b[5]];
    check(`${at}: a number read once has a colour and a tip of its own`, n.text === '300' && n.warn && n.title.startsWith(HEAR) && n.name.includes(HEAR) && n.note === '1×', JSON.stringify(n));
    check(`${at}: read twice it is as any other, and the run station's is never marked`, m.plain && !m.title.includes(HEAR) && !m.name.includes(HEAR) && m.note !== '1×' && once.b[2].plain && !once.b[2].title.includes(HEAR), JSON.stringify([m, once.b[2]]));
    check(`${at}: nothing moves`, once.height === twice.height && once.b.every((x, i) => x.box === twice.b[i].box));
    check(`${at}: the one-line form marks the same number`, JSON.stringify(once.line) === JSON.stringify(['300', HEAR, '"?"']) && twice.line === null, JSON.stringify([once.line, twice.line]));
  });

  // ---- point 5: the tip of the switch of the second opinion while corrections are left out ----
  {
    const page = await t.open({ defaults: true });
    const tip = await page.evaluate(() => {
      const label = document.getElementById('second-label');
      const seen = [];
      for (const leftOut of [undefined, 0, 3, 0]) {
        window.__cwTest.workerMessage({ type: 'level', db: -20, dropped: 0, streamTime: 1, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0, elsewhere: null, leftOut });
        seen.push(label.title);
      }
      return seen;
    });
    const more = 'Ten komputer nie nadąża z drugą opinią: część poprawek jest pomijana.';
    check('P5: one line more only while corrections are left out', tip[2] === `${tip[0]}\n${more}` && tip[0] === tip[1] && tip[3] === tip[0] && !tip[0].includes(more), JSON.stringify(tip));
  }
  // ---- point 2: the lines of a contest text are of the picture only ----
  {
    const page = await t.open({ width: 1366, height: 768, storage: { ws: 'contest' } });
    const text = 'CQ DL1ABC SP8ABC TU CQ';
    await page.evaluate((text) => {
      const at = (i) => 1 + 0.3 * i;
      const events = [...text].map((c, i) => ({ type: 'char', channel: 0, time_s: at(i), text: c, conf: 0.95 }));
      const second = text.indexOf('SP8');
      events.splice(second + 1, 0, { type: 'turn', channel: 0, t: at(second) });
      window.__cwTest.inject([{ type: 'paragraph', channel: 0, freq_hz: 600, time_s: 1 }, ...events, { type: 'closed', channel: 0 }]);
    }, text);
    const seen = () => page.evaluate(() => {
      const txt = document.querySelector('#decoded-text .row .txt');
      const tops = [...txt.querySelectorAll('span')].filter((x) => x.textContent.trim().length === 1 && x.children.length === 0).map((x) => [x.textContent, Math.round(x.getBoundingClientRect().bottom)]);
      const lines = [];
      for (const [c, y] of tops) (lines.length && Math.abs(lines.at(-1).y - y) < 4 ? lines.at(-1) : (lines.push({ y, text: '' }), lines.at(-1))).text += c;
      return { lines: lines.map((l) => l.text), plain: window.__cwTest.text() };
    });
    const contest = await seen();
    check('P2: another station, a TU and a CQ begin a line', JSON.stringify(contest.lines) === JSON.stringify(['CQDL1ABC', 'SP8ABC', 'TU', 'CQ']), JSON.stringify(contest));
    await page.click('#ws-ragchew-btn');
    const ragchew = await seen();
    check('P2: a conversation has none', ragchew.lines.length === 1, JSON.stringify(ragchew.lines));
    check('P2: the text for the copy and the file is the same and has no line break inside', contest.plain === ragchew.plain && contest.plain.trim().includes(text) , JSON.stringify([contest.plain, ragchew.plain]));
    await page.close();
  }

  // ---- point 4: a callsign repeated in one CQ is offered as the DX station, beside "Wpisz znak DX" ----
  await t.each([[1366, 768], [1024, 600], [390, 844]], async ([width, height], check) => {
    const page = await t.open({ width, height, storage: { ws: 'dx', mode: 'multi' } });
    if (width < 760) await page.click('#side-toggle');
    const dx = { station: null, suggest: 'ZL7DX', split: null, free: false, rst: null, rate_per_hour: null, worked: [] };
    await page.evaluate((x) => window.__cwTest.cardsJson(JSON.stringify(x)), { workspace: 'dx', calls: [], channel_calls: [], exchange: null, notes: null, dx });
    await page.evaluate(frame);
    const seen = () => page.evaluate(() => {
      const on = (id) => document.getElementById(id).getClientRects().length > 0;
      return { top: document.getElementById('dx-listen-cap').getBoundingClientRect().top, hint: on('dx-suggest-btn') && document.getElementById('dx-suggest-btn').innerText, ask: on('dx-enter') && document.getElementById('dx-enter').innerText, field: document.getElementById('dx-call-input').value };
    });
    const got = await seen();
    check(`P4 ${width}x${height}: the hint and "Wpisz znak DX" stand together, and nothing is taken by itself`, got.hint && got.hint.includes('ZL7DX') && got.ask && got.ask.toLowerCase() === 'wpisz znak dx' && got.field === '', JSON.stringify(got));
    const [row, block] = [await page.locator('.dx-sign').boundingBox(), await page.locator('#dx-now').boundingBox()];
    const button = await page.locator('#dx-suggest-btn').boundingBox();
    check(`P4 ${width}x${height}: the hint is whole in the row of the request`, button.x + button.width <= block.x + block.width - 8 && button.y >= row.y - 1 && button.y + button.height <= row.y + row.height + 1, JSON.stringify([row, block, button]));
    if (width === 1024) {
      // "call now" is never cut for the hint, in any language
      const over = [];
      for (const lang of await page.evaluate(() => [...document.getElementById('lang-select').options].map((o) => o.value))) {
        await page.setLang(lang);
        await page.evaluate((x) => window.__cwTest.cardsJson(JSON.stringify(x)), { workspace: 'dx', calls: [], channel_calls: [], exchange: null, notes: null, dx: { ...dx, free: true } });
        await page.evaluate(frame);
        if (!(await page.evaluate(() => { const [r, b, f] = ['.dx-sign', '#dx-suggest-btn', '#dx-free span'].map((q) => document.querySelector(q).getBoundingClientRect()); return f.width > 0 && f.right <= b.left && b.right <= r.right + 0.5; }))) over.push([lang, await page.evaluate(() => document.querySelector('#dx-suggest-btn').getBoundingClientRect().right - document.querySelector('.dx-sign').getBoundingClientRect().right)].join(' '));
      }
      check('P4: "call now" and the hint are whole side by side in every language', over.length === 0, over.join());
      await page.setLang('pl');
      await page.evaluate((x) => window.__cwTest.cardsJson(JSON.stringify(x)), { workspace: 'dx', calls: [], channel_calls: [], exchange: null, notes: null, dx });
      await page.evaluate(frame);
    }
    await page.click('#dx-suggest-btn');
    const taken = await seen();
    check(`P4 ${width}x${height}: what the DX listens to does not move for it`, Math.abs(taken.top - got.top) < 0.6, JSON.stringify([got.top, taken.top]));
    check(`P4 ${width}x${height}: one click takes it`, taken.field === 'ZL7DX' && !taken.hint && !taken.ask, JSON.stringify(taken));
    await page.close();
  });

  // ---- A6, A10: the empty text field ----
  const words = (page) => page.evaluate(() => {
    const field = document.getElementById('decoded-text');
    const shown = getComputedStyle(field, '::before').content;
    const b = field.getBoundingClientRect();
    return { text: field.dataset.placeholder, shown: shown !== 'none', inside: b.top < innerHeight - 40 };
  });
  const BEGIN = 'Na początek: naciśnij Start, a potem kliknij sygnał na waterfallu. Pod waterfallem pojawi się odczytany tekst.';
  await t.each([[390, 844], [760, 600], [1366, 768]], async ([width, height], check) => {
    const page = await t.open({ width, height, storage: { ws: 'ragchew' } });
    const at = `${width}x${height}`;
    const first = await words(page);
    check(`A10 ${at}: before the first start it says how to begin`, first.text === BEGIN && first.shown && first.inside, JSON.stringify(first));
    const hear = (db, streamTime) => page.evaluate(([db, streamTime]) => {
      window.__cw.state = 'running';
      window.__cw.level = db; // (the meter falls slowly)
      window.__cwTest.workerMessage({ type: 'level', db, dropped: 0, streamTime, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0, elsewhere: null });
    }, [db, streamTime]);
    const over = async (db, seconds) => {
      for (const end = Date.now() + seconds * 1000; Date.now() < end; await page.waitForTimeout(200)) await hear(db, 3);
      return words(page);
    };
    const running = await over(-20, 0.5);
    check(`A10 ${at}: after it the text is waited for`, running.text === 'Tu pojawi się zdekodowany tekst.' && running.shown, JSON.stringify(running));
    const silent = await over(-120, 6);
    check(`A6 ${at}: no sound`, silent.text === 'Brak dźwięku, sprawdź wejście' && silent.shown && silent.inside, JSON.stringify(silent));
    const back = await over(-20, 0.5);
    check(`A6 ${at}: the sound is back`, back.text === running.text, JSON.stringify(back));
    const quiet = await over(-62, 6);
    check(`A6 ${at}: too quiet, and what helps`, quiet.text.includes('Zwiększ poziom wyjścia radia'), JSON.stringify(quiet));
    await page.close();
  });

  // ---- A7, A11: the list of callsigns ----
  const calls = (n, alts) => ({
    workspace: 'ragchew', exchange: null, dx: null, notes: null, channel_calls: [],
    calls: Array.from({ length: n }, (_, i) => ({ id: i + 1, call: `SP${i % 10}A${String.fromCharCode(65 + (i % 26))}C`, count: 2, min_conf: 0.95, mean_conf: 0.95, t_first: 1, t_last: 5, country: null, alts: alts ? [`SP${i % 10}A6C`, `SP${i % 10}EC`] : [], freq_hz: 600 })),
  });
  await t.each([[1024, 600], [1366, 768], [1400, 900], [800, 600], [900, 640], [1000, 500], [700, 480], [568, 320], [390, 844]], async ([width, height], check) => {
    const page = await t.open({ width, height, storage: { ws: 'ragchew', chips: '30' } });
    const look = async (n, alts) => {
      await page.evaluate((x) => { window.__cw.sideCards.forceCalls = true; window.__cw.sideCards.update(x); }, calls(n, alts));
      await page.waitForTimeout(80);
      return page.evaluate(() => {
        const card = document.getElementById('calls-card');
        const box = card.getBoundingClientRect();
        const chips = [...document.querySelectorAll('#calls-list .chip')].map((c) => c.getBoundingClientRect());
        const cut = chips.filter((c) => c.top < box.bottom - 0.5 && c.bottom > box.bottom + 0.5).length;
        return { n: chips.length, cut, rows: new Set(chips.filter((c) => c.bottom <= box.bottom + 0.5).map((c) => Math.round(c.top))).size, top: document.querySelector('.transcript-wrap').getBoundingClientRect().top, box: Math.round(box.height), wrap: Math.round(document.querySelector('.transcript-wrap').getBoundingClientRect().height) };
      });
    };
    const at = `${width}x${height}`;
    const all = [];
    for (const n of [1, 5, 9, 14, 20, 30]) {
      const plain = await look(n, false);
      const more = await look(n, true);
      all.push([n, plain, more]);
    }
    check(`A7 ${at}: the text under the list stays when second readings appear`, all.every(([n, a, b]) => a.n === n && a.top === b.top), JSON.stringify(all));
    if (width === 1024) {
      const kept = await page.evaluate(() => {
        const card = document.getElementById('calls-card');
        card.scrollTop = 46;
        const at = card.scrollTop;
        window.__cw.sideCards.forceCalls = true;
        window.__cw.sideCards.renderCalls();
        return [at, card.scrollTop];
      });
      check(`A11 ${at}: a list that was scrolled keeps its place when it is drawn again`, kept[0] > 0 && kept[0] === kept[1], JSON.stringify(kept));
    }
    check(`A11 ${at}: no row of the list is cut, and one at least is seen`, all.every(([, a, b]) => a.cut === 0 && b.cut === 0 && a.rows >= 1), JSON.stringify(all.map(([n, a]) => [n, a.rows, a.cut, a.box, a.wrap])));
    await page.close();
  });

  // ---- A12: the letters of the waterfall in a window that became narrower ----
  {
    const page = await t.open({ width: 1366, height: 768, storage: { ws: 'ragchew' } });
    const got = await page.evaluate(async () => {
      const wf = window.__cw.wf;
      const asked = [];
      wf.onLettersAsk = (ask, number) => asked.push([JSON.stringify(ask), number]);
      wf.setLetters([{ at: 'old' }]);
      const line = (w) => ({ picture: null, lines: { letter_w: 7, width: w, lo_hz: 300, hi_hz: 3000, row_h: 1.2, front: [] } });
      const out = {};
      wf.askLetters(line(1200));
      const n1 = wf.lettersNumber;
      wf.setLetters([{ words: [] }], n1);
      out.answered = wf.words.length;
      wf.askLetters({ ...line(1200), lines: { ...line(1200).lines, front: [600] } });
      out.sameWidth = wf.words.length;
      wf.askLetters(line(700));
      out.narrower = wf.words.length;
      wf.setLetters([{ words: [] }], n1);
      out.late = wf.words.length;
      wf.setLetters([{ words: [] }], wf.lettersNumber);
      out.fresh = wf.words.length;
      return out;
    });
    check('A12: words asked for another width go at once, and a late answer to the old question is not drawn', JSON.stringify(got) === JSON.stringify({ answered: 1, sameWidth: 1, narrower: 0, late: 0, fresh: 1 }), JSON.stringify(got));
    await page.close();
  }

  // ... and the same with real letters: eight stations, the window from 1366 to 800 px, every drawing of the picture
  {
    const page = await t.open({ width: 1366, height: 768, storage: { ws: 'contest', mode: 'multi' } });
    await page.feed('dxup');
    const far = () => page.evaluate(() => {
      const { wf } = window.__cw;
      return wf.wordSpots.map((s) => Math.round(Math.min(Math.abs(s.x - wf.xOfHz(s.hz) * wf.spotsDpr), Math.abs(s.x + s.w - wf.xOfHz(s.hz) * wf.spotsDpr))));
    });
    await page.evaluate(() => {
      const { wf } = window.__cw;
      wf.xOfHz ??= (hz) => ((hz - wf.g.hz_at_left) / wf.g.hz_span - wf.edges()[0]) / (wf.edges()[1] - wf.edges()[0]) * wf.canvas.clientWidth;
      const draw = wf.letterPainter.paint.bind(wf.letterPainter);
      window.__drawn = [];
      wf.letterPainter.paint = (ctx, spots, ...rest) => {
        window.__drawn.push([wf.canvas.clientWidth, ...spots.map((s) => Math.round(Math.min(Math.abs(s.x - wf.xOfHz(s.hz)), Math.abs(s.x + s.w - wf.xOfHz(s.hz)))))]);
        return draw(ctx, spots, ...rest);
      };
      wf.dirty = true;
    });
    await page.waitForTimeout(400);
    const before = await far();
    await page.setViewportSize({ width: 800, height: 768 });
    await page.waitForTimeout(1200);
    const drawn = await page.evaluate(() => window.__drawn);
    const wide = Math.max(...drawn.filter((d) => d[0] > 1300).flatMap((d) => d.slice(1)));
    const small = drawn.filter((d) => d[0] <= 800);
    const narrow = Math.max(...small.flatMap((d) => d.slice(1)));
    check('A12: from 1366 to 800 px every word drawn stands at its station', before.length > 0 && small.some((d) => d.length > 1) && narrow <= wide + 2, JSON.stringify({ words: before.length, drawings: small.length, wide, narrow }));
    await page.close();
  }
} catch (e) {
  check('no exception', false, e.stack);
}
await t.finish();
