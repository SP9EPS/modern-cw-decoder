// T66.11: accessibility and keyboard of the new cards. The Tab order goes as the eye (the buttons of the queue over the exchange card, the header of the
// Radar, the map, the list), the map is one tab stop and the arrows go from pin to pin by pitch, the
// focus stays where it was when the list is drawn anew, every element of the cards shows a focus ring, the pins, the lines and the labels of the
// waterfall say whether they are chosen (`aria-pressed`), the labels of the waterfall stand as text for a screen reader, and with
// `prefers-reduced-motion` nothing moves by itself.
// usage: node tools/web/test-m66-a11y.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('m66-a11y', { fakeAudio: true });
const { check } = t;

const cw = (channel, freq_hz, call) => ({ channel, mode: 'cw', freq_hz, call: { text: call, uncertain: false, in_book: true }, last_read_s: 10, age_s: 2, freshness: 'live', closed_for_s: null, wpm: 24, baud: null, shift_hz: null, snr_db: 15, doubt: null, tail: '', phase: null, cq_count: 0, events: [] });
const rows = [cw(1, 612, 'DL1ABC'), cw(2, 700, 'OK1ABC'), cw(3, 805, 'K1ABC'), cw(4, 540, 'G4AAA')];
const sc = (channel, group, points) => ({ channel, outside: null, group, window_left_s: group === 'window' ? 5 : null, points, coverage: 1, parts: [], reasons: [], caveats: [] });
const sap = (selected) => ({ version: 'sap-1', profile: { own_wpm: 22, strategy: 'easy' }, scores: [sc(1, 'window', 90), sc(2, 'prepare', 70), sc(3, 'watch', 50), sc(4, 'watch', 40)], queue: { epoch: 1, pinned: null, lost: null, slots: [1, 2], selected, can_back: false } });
const radar = (p, selected = 1, r = rows) => p.evaluate(({ r, s }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap: s }) }), { r, s: sap(selected) });
// what has the focus: the kind of element of the Radar (its `data-fk`), or its id
const where = (p) => p.evaluate(() => { const e = document.activeElement; return e?.dataset?.fk ?? (e?.id ? `#${e.id}` : e?.tagName.toLowerCase()); });

try {
  for (const [w, h, low] of [[1920, 1080, false], [1280, 720, true]]) {
    const p = await t.open({ width: w, height: h, lang: 'en', search: '?nosw=1' });
    await p.click('#ws-contest-btn');
    await radar(p);
    // the Tab order from the first button of the queue, the first thing of the panel
    await p.focus('#sap-queue .sq-buttons button:not(:disabled)');
    const seq = [];
    for (let i = 0; i < 16; i++) {
      seq.push(await where(p));
      await p.keyboard.press('Tab');
    }
    const kinds = seq.map((k) => String(k).split(':')[0]);
    const firstOf = (k) => kinds.indexOf(k);
    const pins = kinds.filter((k) => k === 'pin').length;
    const [exch, head] = [seq.indexOf('#exchange-fold'), seq.indexOf('#radar-fold')];
    const order = exch > kinds.lastIndexOf('qb') && exch < head && head < firstOf('pin') && firstOf('pin') < firstOf('line');
    check(`T66.11 ${w}x${h}: Tab goes queue → exchange → header of the Radar → map → list, the map is one tab stop`, kinds[0] === 'qb' && pins === 1 && order, seq.join(' '));
    // the visual order is the same as the Tab order: the queue buttons stand over the exchange card in every window
    const vis = await p.evaluate(() => ({ exch: document.getElementById('card-exchange').getBoundingClientRect().top, map: document.querySelector('#radar-list .rd-map').getBoundingClientRect().top, queue: document.querySelector('#sap-queue .sq-buttons').getBoundingClientRect().top, line: document.querySelector('#radar-list .rd-listline').getBoundingClientRect().top }));
    check(`T66.11 ${w}x${h}: the eye sees the same order`, vis.queue < vis.exch && vis.exch < vis.map && vis.map < vis.line, JSON.stringify(vis));
    // the arrows of the map: by pitch (540 G4AAA, 612 DL1ABC, 700 OK1ABC, 805 K1ABC), Home and End; the tab stop follows
    await p.focus('#radar-list .rd-pin[tabindex="0"]');
    const start = await where(p);
    const steps = [];
    for (const key of ['Home', 'ArrowRight', 'ArrowRight', 'ArrowLeft', 'End', 'ArrowRight']) {
      await p.keyboard.press(key);
      steps.push(await where(p));
    }
    check(`T66.11 ${w}x${h}: the arrows go from pin to pin by pitch (Home, →, →, ←, End, → at the end)`, start === 'pin:1' && steps.join() === 'pin:4,pin:1,pin:2,pin:1,pin:3,pin:3', `${start} ${steps.join()}`);
    const stops = await p.$$eval('#radar-list .rd-pin', (bs) => bs.filter((b) => b.tabIndex === 0).map((b) => b.dataset.ch));
    check(`T66.11 ${w}x${h}: one pin is the tab stop, the one the arrows reached`, stops.join() === '3', stops.join());
    // Enter on a pin outside the queue shows it in the details card and the pin says it is pressed
    await p.keyboard.press('Enter');
    const shown = await p.evaluate(() => ({ details: document.querySelector('#radar-list .rd-details')?.dataset.ch, pressed: [...document.querySelectorAll('#radar-list .rd-pin[aria-pressed="true"]')].map((b) => b.dataset.ch), line: [...document.querySelectorAll('#radar-list .rd-listline[aria-pressed="true"]')].map((b) => b.closest('li').dataset.ch) }));
    check(`T66.11 ${w}x${h}: Enter on a pin shows its station, the pin and the line say they are pressed`, (low || shown.details === '3') && shown.pressed.join() === '3' && shown.line.join() === '3', JSON.stringify(shown));
    check(`T66.11 ${w}x${h}: the focus stays on the pin after Enter (the list is drawn anew)`, (await where(p)) === 'pin:3', await where(p));
    // the focus stays where it was when a new list comes: a pin, a line, a button of the queue
    for (const sel of ['#radar-list .rd-listline', '#sap-queue .sq-buttons button[data-act="skip"]']) {
      await p.focus(sel);
      const before = await where(p);
      await radar(p, 2);
      await radar(p, 2);
      check(`T66.11 ${w}x${h}: ${before} keeps the focus through two new lists`, (await where(p)) === before, `${before} → ${await where(p)}`);
    }
    await p.focus('#radar-list .rd-pin[tabindex="0"]');
    const pinBefore = await where(p);
    await radar(p, 1);
    check(`T66.11 ${w}x${h}: a pin keeps the focus through a new list`, (await where(p)) === pinBefore, `${pinBefore} → ${await where(p)}`);
    // a station that goes away gives the focus to another of the same kind, never to the page
    await p.focus('#radar-list .rd-listitem[data-ch="4"] .rd-listline');
    await radar(p, 1, rows.slice(0, 3));
    const after = await where(p);
    check(`T66.11 ${w}x${h}: when the focused station goes, the focus goes to another line, not to the page`, String(after).startsWith('line:'), String(after));
    await p.close();
  }

  // every element of the cards that takes Tab shows a ring (an outline or a shadow) while it has the focus from the keyboard
  for (const [area, setup] of [['contest', async (p) => { await p.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } }); await radar(p); }], ['dx', async (p) => { await p.fill('#dx-call-input', 'ZL7DX'); await p.dispatchEvent('#dx-call-input', 'change'); await p.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } }); }]]) {
    for (const look of ['new']) {
      const p = await t.open({ width: 1920, height: 1080, lang: 'en', search: '?nosw=1' });
      await p.click(`#ws-${area}-btn`);
      await setup(p);
      const cards = area === 'contest' ? '#card-exchange, #card-radar' : '#card-dx';
      // a key press first: the browser shows `:focus-visible` after keyboard use, also for a focus moved by the page
      await p.keyboard.press('Shift');
      const res = await p.evaluate((c) => {
        const els = [...document.querySelectorAll(c)].flatMap((k) => [...k.querySelectorAll('button, summary, input, select, [tabindex="0"]')]).filter((e) => !e.disabled && e.tabIndex >= 0 && e.getClientRects().length > 0);
        const bad = [];
        let reached = 0;
        for (const e of els) {
          e.focus();
          // a control of a folded part (the settings of the scoring) takes no focus: Tab does not reach it either
          if (document.activeElement !== e) continue;
          reached++;
          const s = getComputedStyle(e);
          const ring = e.matches(':focus-visible') && ((s.outlineStyle !== 'none' && parseFloat(s.outlineWidth) > 0) || (s.boxShadow && s.boxShadow !== 'none'));
          if (!ring) bad.push(`${e.tagName.toLowerCase()}.${e.className} ${(e.getAttribute('aria-label') || e.textContent || '').trim().slice(0, 16)}`);
        }
        return { seen: reached, bad };
      }, cards);
      const seen = res.seen;
      const bad = res.bad;
      check(`T66.11 ${area}: every element of the cards that takes Tab shows a focus ring (${seen})`, seen > 0 && bad.length === 0, bad.join(' | '));
      await p.close();
    }
  }

  // the labels of the waterfall as text: the same stations as on the picture, in the order of the pitch; a station of the queue is a button that says
  // whether it is chosen and is no tab stop
  {
    const p = await t.open({ width: 1366, height: 900, lang: 'en', search: '?nosw=1' });
    await p.click('#ws-contest-btn');
    const live = rows;
    await p.evaluate(() => { window.__cw.state = 'running'; });
    await p.evaluate((j) => window.__cwTest.channelsJson(j), JSON.stringify(rows.map((r) => ({ channel: r.channel, freq_hz: r.freq_hz, wpm: 24, closed: false }))));
    await radar(p, 1);
    const sr = await p.evaluate(() => ({ name: document.getElementById('wf-labels-sr').getAttribute('aria-label'), items: [...document.querySelectorAll('#wf-labels-sr li')].map((li) => ({ text: li.textContent, button: !!li.querySelector('button'), pressed: li.querySelector('button')?.getAttribute('aria-pressed') ?? null, tab: li.querySelector('button')?.tabIndex ?? null })), hidden: getComputedStyle(document.getElementById('wf-labels-sr')).clip }));
    check('T66.11: the labels of the waterfall stand as a named hidden list, a station of the queue as a pressed button out of the Tab order',
      sr.name === 'Station labels on the waterfall' && sr.items.length === live.length && sr.items.some((x) => x.button && x.pressed === 'true' && x.tab === -1) && sr.items.every((x) => x.text.length > 0) && sr.items.filter((x) => x.button).length === 2 && sr.items[0].text.startsWith('G4AAA') && sr.items[1].text.startsWith('DL1ABC'), JSON.stringify({ live: live.length, sr }));
    // the level "off": the waterfall writes no label, so the list is empty, as in the program (review T66.12)
    await p.evaluate(() => { const s = document.getElementById('wf-labels'); s.value = 'off'; s.dispatchEvent(new Event('change', { bubbles: true })); });
    await radar(p, 1);
    const off = await p.evaluate(() => document.querySelectorAll('#wf-labels-sr li').length);
    check('T66.12: at the label level "off" the list for the screen reader is empty', off === 0, String(off));
    await p.close();
  }

  // prefers-reduced-motion: no transition and no animation in the cards (the countdown of the window changes in one step)
  {
    const p = await t.open({ width: 1920, height: 1080, lang: 'en', search: '?nosw=1' });
    await p.emulateMedia({ reducedMotion: 'reduce' });
    await p.click('#ws-contest-btn');
    await radar(p);
    const moving = await p.evaluate(() => [...document.querySelectorAll('#card-radar *, #card-exchange *, .topbar button')].filter((e) => {
      const s = getComputedStyle(e);
      const t = s.transitionDuration.split(',').some((d) => parseFloat(d) > 0);
      const a = s.animationName !== 'none' && s.animationDuration.split(',').some((d) => parseFloat(d) > 0);
      return t || a;
    }).map((e) => e.className).slice(0, 5));
    check('T66.11: with prefers-reduced-motion nothing in the cards moves by itself', moving.length === 0, moving.join(' | '));
    const bar = await p.evaluate(() => document.querySelector('#radar-list .rd-dscore .rd-bar > span') !== null);
    check('T66.11: the countdown bar of the window is there (it changes in one step)', bar);
    await p.emulateMedia({ reducedMotion: 'no-preference' });
    const normal = await p.evaluate(() => getComputedStyle(document.querySelector('.topbar button')).transitionDuration);
    check('T66.11: without the preference the buttons keep their short transition', parseFloat(normal) > 0, normal);
    await p.close();
  }

  // review T66.12: the steps and the previous exchanges fold while the Radar has stations; the exchange card folds to its heading
  //; the facts of the details card never end a line on a dot
  {
    const p = await t.open({ width: 1600, height: 1000, lang: 'en', search: '?nosw=1' });
    await p.click('#ws-contest-btn');
    await p.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } }); // the exchange card has its steps
    const state = () => p.evaluate(() => {
      const b = document.getElementById('exchange-more');
      const card = document.getElementById('card-exchange');
      const steps = card.querySelector('.xsteps-row');
      return { shown: !b.hidden && b.offsetParent !== null, text: b.textContent, expanded: b.getAttribute('aria-expanded'), fold: card.classList.contains('xfold'), steps: steps ? steps.offsetParent !== null : null };
    });
    await p.evaluate(() => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: [], sap: null }) }));
    const none = await state();
    await radar(p);
    const folded = await state();
    await p.click('#exchange-more');
    const open = await state();
    check('T66.12: no stations, no button; with stations the steps are folded behind it', !none.shown && !none.fold && folded.shown && folded.fold && folded.expanded === 'false' && folded.steps === false && folded.text.includes('QSO'), JSON.stringify({ none, folded }));
    check('T66.12: the button opens them', open.expanded === 'true' && !open.fold && open.steps === true, JSON.stringify(open));
    await p.click('#exchange-fold');
    const card = await p.evaluate(() => ({ expanded: document.getElementById('exchange-fold').getAttribute('aria-expanded'), label: document.getElementById('exchange-fold').getAttribute('aria-label'), body: [...document.querySelectorAll('#card-exchange > :not(.card-head)')].some((e) => e.offsetParent !== null), h: Math.round(document.getElementById('card-exchange').getBoundingClientRect().height) }));
    check('T66.12: the exchange card folds to its heading', card.expanded === 'false' && card.label === 'Unfold the Exchange card' && !card.body && card.h < 80, JSON.stringify(card));
    await p.click('#exchange-fold');
    check('T66.12: and opens again', (await p.evaluate(() => document.getElementById('card-exchange').classList.contains('folded'))) === false);
    // a narrow panel: the facts wrap, and a fact that starts a line has no separator in front of it
    await p.setViewportSize({ width: 1000, height: 1000 });
    await radar(p, 1, rows.map((r) => ({ ...r, age_s: 25 })));
    const facts = await p.evaluate(() => [...document.querySelectorAll('.rd-dmeta .rd-fact')].map((f) => ({ top: Math.round(f.getBoundingClientRect().top), sep: !!f.querySelector('.rd-sep') })));
    const bad = facts.filter((f, i) => i > 0 && f.sep && f.top !== facts[i - 1].top);
    check('T66.12: no line of the facts ends on a dot (a fact that starts a line has no separator)', facts.length >= 3 && bad.length === 0 && facts.slice(1).every((f, i) => f.sep || f.top !== facts[i].top), JSON.stringify(facts));
    await p.close();
  }
} catch (e) {
  check('no exception', false, e.stack);
}
await t.finish();
