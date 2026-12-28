// The page whose window changes its size while it is open (T67.38p). usage: node tools/web/test-resize.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('resize');
const { check } = t;
/** 24 transmissions of six channels, with the default end long enough to wrap in a narrow window. */
const feed = (p, end = ' THE QUICK BROWN FOX', longer = '') => p.evaluate(([end, longer]) => {
  const events = [];
  let s = 1;
  for (let i = 0; i < 24; i++) {
    const channel = 1 + (i % 6);
    events.push({ type: 'opened', channel, freq_hz: 500 + channel * 100 }, { type: 'paragraph', channel, t_start: s, clock: `00:${10 + i}` });
    for (const text of `CQ TEST DL${channel}ABC DL${channel}ABC TEST ${i}${end}${longer.repeat(i)}`) events.push({ type: 'char', channel, text, conf: 0.95, time_s: (s += 0.06), alt: null, alt_prob: 0 });
    s += 1;
  }
  window.__cwTest.inject(events);
}, [end, longer]);
const area = (call, field) => ({ call, to: null, report: '5NN', field, field_display: field, times: 1, alts: [], zone_ok: null, zone_note: null });
/** Callsigns of a full band, two of them with other readings, and an exchange: the lists over the text at their longest. */
const cards = {
  workspace: 'contest', dx: null, notes: null,
  calls: Array.from({ length: 12 }, (_, i) => ({ id: i, call: `DL${i % 10}AB${'ABCDEFGHIJKL'[i]}`, alts: i % 7 === 0 ? [`DL${i % 10}AD`] : [], t_last: 0, count: 3, country: 'DL' })),
  exchange: { caption: 'zone', ...area('DL1ABC', '14'), sender: true, run: area('DL1ABC', '14'), caller: area('OK1ABC', '15'), previous: [] },
};
/** A recording of two channels (I and Q) at 96 kHz with one carrier; its name does not tell the centre frequency. */
function iqWav(seconds) {
  const [rate, bytes] = [96000, 8];
  const wav = Buffer.alloc(44 + rate * seconds * bytes);
  wav.write('RIFF', 0);
  wav.writeUInt32LE(wav.length - 8, 4);
  wav.write('WAVEfmt ', 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(3, 20); // 32-bit float
  wav.writeUInt16LE(2, 22);
  wav.writeUInt32LE(rate, 24);
  wav.writeUInt32LE(rate * bytes, 28);
  wav.writeUInt16LE(bytes, 32);
  wav.writeUInt16LE(32, 34);
  wav.write('data', 36);
  wav.writeUInt32LE(rate * seconds * bytes, 40);
  for (let i = 0; i < rate * seconds; i++) {
    const phase = (2 * Math.PI * 10000 * i) / rate;
    wav.writeFloatLE(0.1 * Math.cos(phase), 44 + i * bytes);
    wav.writeFloatLE(0.1 * Math.sin(phase), 48 + i * bytes);
  }
  return wav;
}
/** How many rows of the text are whole and over the status bar, and whether the page itself stays in the window. */
const wholeRows = (p) => p.evaluate(() => {
  const text = document.getElementById('decoded-text');
  const box = text.getBoundingClientRect();
  const foot = document.querySelector('footer').getBoundingClientRect();
  const rows = [...text.querySelectorAll('.row')].map((r) => r.getBoundingClientRect());
  return { rows: rows.filter((r) => r.height > 0 && r.top >= box.top && r.bottom <= Math.min(box.bottom, foot.top) + 0.5).length, over: Math.round(box.bottom - foot.top), page: Math.round(foot.bottom - innerHeight) };
});
const settle = (p) => p.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(r, 60)))));
const look = (p) => p.evaluate(() => {
  const text = document.getElementById('decoded-text');
  const b = text.getBoundingClientRect();
  return { bottom: Math.round(b.bottom), height: Math.round(b.height), footer: Math.round(document.querySelector('footer').getBoundingClientRect().top), hidden: Math.round(text.scrollHeight - text.scrollTop - text.clientHeight) };
});
try {
  await t.each(['one', 'many'].flatMap((mode) => ['pl', 'de'].map((lang) => [mode, lang])), async ([mode, lang], check) => {
    const p = await t.open({ width: 1366, height: 768, lang });
    await p.evaluate((m) => { document.getElementById('ws-contest-btn').click(); document.getElementById(`mode-${m}-btn`).click(); }, mode);
    await feed(p);
    await p.evaluate((c) => window.__cwTest.cardsJson(JSON.stringify(c)), cards);
    await p.setViewportSize({ width: 800, height: 600 });
    await settle(p);
    const small = await look(p);
    check(`${mode} ${lang}: resized to 800x600 the text ends over the status bar and keeps two rows`, small.bottom <= small.footer && small.height >= 80, JSON.stringify(small));
    check(`${mode} ${lang}: ... and shows the newest text`, small.hidden <= 1, JSON.stringify(small));
    const last = await p.evaluate(() => {
      const card = document.getElementById('calls-card');
      const chips = document.getElementById('calls-list').children;
      card.scrollTop = card.scrollHeight;
      return { chip: Math.round(chips[chips.length - 1].getBoundingClientRect().bottom), card: Math.round(card.getBoundingClientRect().bottom), callsigns: chips.length };
    });
    check(`${mode} ${lang}: ... the last callsign is reached by scrolling the list`, last.callsigns === 12 && last.chip <= last.card + 1, JSON.stringify(last));
    await p.evaluate(() => { document.getElementById('decoded-text').scrollTop = 0; });
    await settle(p);
    await p.setViewportSize({ width: 1000, height: 640 });
    await settle(p);
    check(`${mode} ${lang}: a view that was scrolled up stays up`, (await p.evaluate(() => document.getElementById('decoded-text').scrollTop)) < 5);
    await p.close();
  });
  // two rows of the text are always there: also under a waterfall as high as it goes, and under the picture of an IQ file with its list of data
  const rooms = [[800, 600], [1366, 600], [1000, 700]].flatMap(([w, h]) => [false, true].map((high) => [w, h, high, false]));
  await t.each([...rooms, ...[[1366, 720], [1366, 701], [1000, 700], [1024, 640], [1024, 600], [1024, 560]].map(([w, h]) => [w, h, false, true])], async ([width, height, high, iq], check) => {
    const p = await t.open({ width: 1366, height: 768, lang: 'pl' });
    if (iq) {
      await p.setInputFiles('#open-wav-input', { name: 'plain.wav', mimeType: 'audio/wav', buffer: iqWav(2) });
      await p.waitForFunction(() => window.__cw.wide?.state === 'ready', null, { timeout: 30000 });
    }
    await p.evaluate(() => { document.getElementById('ws-contest-btn').click(); document.getElementById('mode-many-btn').click(); });
    await feed(p, ''); // (one line each)
    await p.evaluate((c) => window.__cwTest.cardsJson(JSON.stringify({ ...c, exchange: null })), cards);
    await p.setViewportSize({ width, height });
    await settle(p);
    if (high) {
      await p.focus('#wf-split');
      for (let i = 0; i < 60; i++) await p.keyboard.press('Shift+ArrowDown');
      await settle(p);
    }
    const seen = await wholeRows(p);
    check(`${width}x${height}${high ? ', the waterfall at its highest' : ''}${iq ? ', an IQ file' : ''}: ${height < 600 ? 'a row' : 'two rows'} of text whole, over the status bar`, seen.rows >= (height < 600 ? 1 : 2) && seen.over <= 0 && seen.page <= 0, JSON.stringify(seen));
    await p.close();
  });
  // the reader scrolls in the very frame in which the field gets another size: the place is the reader's all the same
  {
    const p = await t.open({ width: 1366, height: 768, lang: 'pl' });
    await feed(p);
    await settle(p);
    const top = await p.evaluate(() => { const e = document.getElementById('decoded-text'); e.style.maxHeight = '150px'; e.scrollTop = 200; return e.scrollTop; });
    await settle(p);
    const now = await p.evaluate(() => document.getElementById('decoded-text').scrollTop);
    check('a scroll in the frame of a resize is the reader\'s', top === 200 && now === top, `${top} ${now}`);
    await p.close();
  }
  // the text over the end gets higher while the field keeps its size: the view stays at the newest text, a reader's place is not touched
  await t.each(['one', 'many'], async (mode, check) => {
    const p = await t.open({ width: 1366, height: 768, lang: 'pl' });
    await p.evaluate((m) => { document.getElementById('ws-contest-btn').click(); document.getElementById(`mode-${m}-btn`).click(); }, mode);
    await p.evaluate(() => { const c = document.getElementById('text-time'); if (c.checked) c.click(); });
    for (let i = 0; i < 6; i++) await feed(p, ' THE QUICK BROWN FOX', ' TU'); // (24 lengths: some rows end just before the edge)
    await settle(p);
    const steps = {
      'larger letters': () => { const e = document.getElementById('text-size'); e.value = Number(e.value) + 6; e.dispatchEvent(new Event('input')); },
      'the times on': () => document.getElementById('text-time').click(),
      'a longer correction of an older row': () => {
        const tr = window.__cw.transcript;
        const row = tr.rows[tr.rows.length - 3];
        const chars = row.chars.slice(0, 7);
        const raw = chars.map((c) => c.raw).join('');
        window.__cwTest.inject([{ type: 'revision', channel: row.channel, t_start: chars[0].time, t_end: chars[6].time, raw, ctx: `${raw}${' AND MORE OF IT'.repeat(12)}`, alternatives: [] }]);
      },
      'other readings between the letters': () => {
        const tr = window.__cw.transcript;
        tr.setAltMode('off');
        for (const row of tr.rows) for (const c of row.chars) if (c.raw !== ' ') Object.assign(c, { alt: 'MMM', altProb: 0.4, alt_prob: 0.4, conf: 0.4 });
        tr.setAltMode('inline');
      },
    };
    for (const [name, step] of Object.entries(steps)) {
      const before = await p.evaluate(() => document.getElementById('decoded-text').scrollHeight);
      await p.evaluate(step);
      await settle(p);
      const now = await look(p);
      const grown = (await p.evaluate(() => document.getElementById('decoded-text').scrollHeight)) - before;
      check(`${mode}: ${name}: the view stays at the newest text`, now.hidden <= 1, JSON.stringify({ hidden: now.hidden, grown }));
      check(`${mode}: ... (test set-up) the text got higher`, grown > 20, String(grown));
    }
    // after Stop there are no events: the thresholds, and Undo after Clear
    const still = await p.evaluate(async () => {
      const tr = window.__cw.transcript;
      const e = document.getElementById('decoded-text');
      const left = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(Math.round(e.scrollHeight - e.scrollTop - e.clientHeight)))));
      tr.setAltMode('inline');
      tr.setThresholds({ altMin: 1 });
      await left();
      const height = e.scrollHeight;
      tr.setThresholds({ altMin: 0 });
      const grown = e.scrollHeight - height;
      const thresholds = await left();
      tr.restore(tr.clear());
      return { grown, thresholds, undo: await left() };
    });
    check(`${mode}: at the newest text after other thresholds and after Undo`, still.grown > 20 && still.thresholds <= 1 && still.undo <= 1, JSON.stringify(still));
    // a slow scroll up, 5 px between two letters, is the reader's from its first step
    const slow = await p.evaluate(async () => {
      const e = document.getElementById('decoded-text');
      window.__cw.transcript.scrollToEnd();
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      const from = e.scrollTop;
      const channel = window.__cw.transcript.rows.at(-1).channel;
      for (let i = 0; i < 8; i++) {
        e.scrollTop -= 5;
        if (i % 2) await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); // (with and without the event of the scroll)
        window.__cwTest.inject([{ type: 'char', channel, text: 'E', conf: 0.95, time_s: 9000 + i * 0.1, alt: null, alt_prob: 0 }]);
      }
      const up = from - e.scrollTop;
      e.scrollTop = e.scrollHeight - e.clientHeight - 20; // back, nearly at the end
      window.__cwTest.inject([{ type: 'char', channel, text: 'T', conf: 0.95, time_s: 9001, alt: null, alt_prob: 0 }]);
      return { up: Math.round(up), back: Math.round(e.scrollHeight - e.scrollTop - e.clientHeight) };
    });
    check(`${mode}: a slow scroll up is not pulled back, and back near the end the view follows`, slow.up === 40 && slow.back <= 1, JSON.stringify(slow));
    // a reader who scrolls up at the moment in which events come keeps the place
    const place = await p.evaluate(() => {
      const e = document.getElementById('decoded-text');
      e.scrollTop -= 200;
      const top = e.scrollTop;
      window.__cwTest.inject([{ type: 'settled', channel: 1, t: 0 }]);
      return [top, e.scrollTop];
    });
    check(`${mode}: a view that is just scrolled up is not pulled back`, place[0] === place[1], place.join());
    await p.close();
  });
  // the text was hidden while more came or its letters got larger: it is at the newest text again; a place in the middle is kept
  for (const [first, last, more] of [['contest', 'contest', true], ['ragchew', 'contest', false]]) {
    const p = await t.open({ width: 1366, height: 768, lang: 'pl', storage: { textsize_ragchew: 18, textsize_contest: 30 } });
    const go = (ws) => p.evaluate((w) => document.getElementById(`ws-${w}-btn`).click(), ws);
    await go(first);
    for (let i = 0; i < 3; i++) await feed(p);
    await settle(p);
    await go('learn');
    await settle(p);
    if (more) await feed(p);
    await settle(p);
    await go(last);
    await settle(p);
    const back = await look(p);
    await feed(p);
    await settle(p);
    const after = await look(p);
    check(`${first} -> Learn -> ${last}${more ? ', more text meanwhile' : ', larger letters'}: at the newest text, and on with it`, back.height > 100 && back.hidden <= 1 && after.hidden <= 1, JSON.stringify([back, after]));
    const top = await p.evaluate(() => { const e = document.getElementById('decoded-text'); e.scrollTop = 300; return e.scrollTop; });
    await settle(p);
    await go('learn');
    await settle(p);
    await feed(p);
    await settle(p);
    await go(last);
    await settle(p);
    const kept = await p.evaluate(() => document.getElementById('decoded-text').scrollTop);
    check(`... a view in the middle of the text (${last}) keeps its place`, Math.abs(kept - top) <= 1 && top === 300, `${top} ${kept}`);
    await p.close();
  }
  // the list of callsigns that scrolls: a press on a callsign does not bring it back, and the ring of the focus is whole
  {
    const p = await t.open({ width: 1024, height: 600, lang: 'pl', storage: { chips: '30' } });
    await p.evaluate(() => document.getElementById('ws-contest-btn').click());
    // three rows and more: two are seen (T67.46b)
    await p.evaluate((c) => window.__cwTest.cardsJson(JSON.stringify(c)), { ...cards, exchange: null, calls: [...cards.calls, ...cards.calls.map((c) => ({ ...c, id: c.id + 100, call: c.call.replace('DL', 'SM') }))] });
    await settle(p);
    await p.focus('#calls-list button.chip');
    const down = await p.evaluate(() => { const card = document.getElementById('calls-card'); card.scrollTop = card.scrollHeight; return card.scrollTop; });
    const drawn = await p.evaluate(() => { // (as after the freeze of the list)
      const old = document.activeElement;
      window.__cw.sideCards.forceCalls = true;
      window.__cw.sideCards.renderCalls();
      return !old.isConnected;
    });
    const after = await p.evaluate(() => ({ top: document.getElementById('calls-card').scrollTop, focus: document.activeElement.className }));
    check('a new drawing of the callsigns does not scroll their list back to the one that has the focus', drawn && down > 0 && after.top === down && /chip/.test(after.focus), JSON.stringify({ drawn, down, ...after }));
    const ring = (sel) => p.evaluate((sel) => {
      const card = document.getElementById('calls-card').getBoundingClientRect();
      const e = document.querySelector(sel);
      e.focus({ focusVisible: true });
      const [b, s] = [e.getBoundingClientRect(), getComputedStyle(e)];
      const out = parseFloat(s.outlineWidth) + parseFloat(s.outlineOffset);
      return { out, left: b.left - out - card.left, top: b.top - out - card.top, right: card.right - b.right - out, bottom: card.bottom - b.bottom - out };
    }, sel);
    for (const [name, sel] of [['the heading', '#calls-card > summary'], ['the first callsign', '#calls-list .chip-wrap:first-child .chip'], ['the last callsign', '#calls-list .chip-wrap:last-child .chip'], ['the order', '#calls-sort']]) {
      const r = await ring(sel);
      check(`the ring of the focus of ${name} is not cut`, r.out >= 3 && Math.min(r.left, r.top, r.right, r.bottom) >= -0.5, JSON.stringify(r));
    }
    await p.evaluate(() => document.querySelector('#calls-card > summary').click());
    const folded = await ring('#calls-card > summary');
    check('... also of the heading of the folded list', Math.min(folded.left, folded.top, folded.right, folded.bottom) >= -0.5, JSON.stringify(folded));
    // the edge of the waterfall stays under the pointer in a low window
    const edge = await p.locator('#wf-split').boundingBox();
    await p.mouse.move(edge.x + 300, edge.y + edge.height / 2);
    await p.mouse.down();
    await p.mouse.move(edge.x + 300, 560, { steps: 5 });
    await p.mouse.up();
    const height = await p.evaluate(() => [Number(document.getElementById('wf-split').getAttribute('aria-valuenow')), Math.round(document.getElementById('waterfall').getBoundingClientRect().height + 26)]);
    check('the height the waterfall is told is the one it has', height[0] === height[1], height.join());
    await p.close();
  }
  // the cards of a page that becomes narrow while it is open, beside a logger
  const p = await t.open({ width: 1366, height: 768, lang: 'pl' });
  const side = () => p.evaluate(() => ({ cards: document.getElementById('side').getClientRects().length > 0, text: Math.round(document.getElementById('decoded-text').getBoundingClientRect().top), expanded: document.getElementById('side-toggle').getAttribute('aria-expanded') }));
  const to = async (width, height) => { await p.setViewportSize({ width, height }); await settle(p); return side(); };
  await p.evaluate(() => document.getElementById('ws-contest-btn').click());
  const wide = await side();
  const narrow = await to(683, 728);
  const fresh = await t.open({ width: 683, height: 728, lang: 'pl' });
  await fresh.evaluate(() => document.getElementById('ws-contest-btn').click());
  await settle(fresh);
  const freshText = await fresh.evaluate(() => Math.round(document.getElementById('decoded-text').getBoundingClientRect().top));
  await fresh.close();
  check('1366 -> 683: the cards fold and the text starts where it does on a page opened that narrow', wide.cards && !narrow.cards && narrow.expanded === 'false' && narrow.text === freshText, JSON.stringify([wide, narrow, freshText]));
  check('683 -> 1366: the cards are back', (await to(1366, 768)).cards);
  await to(683, 728);
  await p.click('#side-toggle');
  check('opened by hand they are open', (await side()).cards);
  await to(1366, 768);
  const again = await to(683, 728);
  check('... and the choice made in the narrow page holds the next time', again.cards && again.expanded === 'true', JSON.stringify(again));
  await p.click('#side-toggle');
  check('folded by hand they are there in the wide page', (await to(1366, 768)).cards);
  await p.close();
} catch (err) {
  check('test ran to the end', false, err.message.split('\n')[0]);
}
await t.finish();
