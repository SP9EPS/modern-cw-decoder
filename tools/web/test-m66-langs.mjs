// T66.10: the new cards (Radar, exchange, DX, Learn) in all sixteen languages: no text widens a card or the side panel (rule UX38-8), no text
// spills out of its box, and the text of a button never breaks inside the button (rows of buttons wrap by whole buttons). Contest with the Radar,
// DX with a station, Learn, at 1366x768 (the low window with the compact exchange card, T66.9) in every language and at 1920x1080 in the long ones.
// One page for an area and a size: it is opened and decodes once, in the first language, and goes through the others (page.setLang).
// usage: node tools/web/test-m66-langs.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { LANGUAGES } from '../../web/strings.js';

const t = await start('m66-langs');
const { check } = t;

const cw = (channel, freq_hz, call, wpm, snr, phase, extra = {}) => ({ channel, mode: 'cw', freq_hz, call: { text: call, uncertain: call.includes('?'), in_book: true }, last_read_s: 10, age_s: 2, freshness: 'live', closed_for_s: null, wpm, baud: null, shift_hz: null, snr_db: snr, doubt: null, tail: '', phase, cq_count: 0, events: [], ...extra });
const ph = (kind, source, quote, ongoing = false) => ({ kind, source, t_end: 10, ongoing, quote });
const ev = (kind, quote, supposition = false) => ({ kind, t: 5, supposition, quote });
const rows = [
  cw(1, 612, 'DL1ABC', 21, 17.5, ph('cq', 'words', 'CQ TEST DL1ABC'), { cq_count: 3, events: [ev('cq', 'CQ TEST DL1ABC'), ev('repeat', 'AGN'), ev('closing', 'TU DL1ABC', true)] }),
  cw(2, 700, 'OK1ABC', 24, 14.2, ph('exchange', 'automaton', 'OK1ABC 5NN 15'), { age_s: 9, freshness: 'recent' }),
  cw(3, 805, 'K1A?C', 34, 9.1, ph('cq', 'words', 'CQ CQ DE K1A?C', true), { doubt: { unsure: 12, of: 60 } }),
  cw(4, 910, 'SP9XYZ', 26, 18, ph('closing', 'words_and_station', 'TU 73'), { age_s: 6 }),
];
const r = (kind, value = null, fact = true) => ({ kind, value, fact });
const sc = (channel, group, points, reasons, caveats) => ({ channel, outside: null, group, window_left_s: group === 'window' ? 6 : null, points, coverage: 1, parts: [], reasons, caveats });
const scores = [sc(1, 'window', 97, [r('cq_ended'), r('tempo_ok', 21)], []), sc(2, 'watch', 71, [r('tempo_ok', 24)], []), sc(3, 'prepare', 34, [r('cq_going')], [r('call_unsure')]), sc(4, 'prepare', 78, [r('ending', null, false)], [])];
const sap = { version: 'sap-1', profile: { own_wpm: 22, strategy: 'easy' }, scores, queue: { epoch: 1, pinned: null, lost: null, slots: [1, 2, 4], selected: 1, can_back: false } };

const stations = [
  { channel: 1, freq_hz: 612, wpm: 15.4, snr_db: 25.36, grade: 'ok', tempo: 'ok', strength: 'ok' },
  { channel: 2, freq_hz: 700, wpm: 21, snr_db: 11.25, grade: 'borderline', tempo: 'borderline', strength: 'borderline' },
  { channel: 3, freq_hz: 805, wpm: 42, snr_db: 9.5, grade: 'hard', tempo: 'bad', strength: 'bad' },
];

// the marks around received text, as each language writes them: the words of the phase on the details card and the tips of the pills
const QUOTES = { pl: '„”', en: '“”', de: '„“', es: '«»', fr: '« »', it: '«»', 'pt-BR': '“”', pt: '«»', ru: '«»', uk: '«»', cs: '„“', nl: '„”', sv: '””', ja: '「」', zh: '“”', ko: '“”' };

// what is wrong on the page: elements of the visible cards past the right edge of their card, texts wider than their box (not clipped with an
// ellipsis), text of a button on more than one line, the side panel wider than its box
const measure = () => {
  const visible = (e) => { const s = getComputedStyle(e); const b = e.getBoundingClientRect(); return s.display !== 'none' && s.visibility !== 'hidden' && b.width > 0 && b.height > 0; };
  const name = (e) => `${e.tagName.toLowerCase()}${e.id ? '#' + e.id : ''}${e.className && typeof e.className === 'string' ? '.' + e.className.trim().split(/\s+/).join('.') : ''} "${(e.textContent || '').trim().slice(0, 24)}"`;
  const cards = [...document.querySelectorAll('#side .card, #learn-side > .learn-bar, #learn-side > .learn-stations, #learn-keybar')].filter((c) => !c.hidden && visible(c));
  const out = [];
  for (const card of cards) {
    const cb = card.getBoundingClientRect();
    if (card.scrollWidth > card.clientWidth + 1) out.push(`card ${name(card)} scrolls sideways (${card.scrollWidth} > ${card.clientWidth})`);
    for (const e of card.querySelectorAll('*')) {
      if (!visible(e) || e.closest('[hidden]')) continue;
      // a box inside a scroll area is checked against that area, not the card
      const clip = e.parentElement.closest('.rd-list, #radar-list, #dx-worked, [style*="overflow"]');
      const b = e.getBoundingClientRect();
      if (!clip && b.right > cb.right + 1) out.push(`${name(e)} past the card by ${Math.round(b.right - cb.right)} px`);
      const s = getComputedStyle(e);
      const clipped = s.overflow === 'hidden' || s.overflowX === 'hidden' || s.textOverflow === 'ellipsis' || s.overflowX === 'auto';
      if (!clipped && e.children.length === 0 && e.scrollWidth > e.clientWidth + 1 && s.display !== 'inline') out.push(`${name(e)} text wider than its box (${e.scrollWidth} > ${e.clientWidth})`);
    }
    // the words of a button stay on one line: every text node of a button has one line (a button may have the label and its key on two lines)
    for (const btn of card.querySelectorAll('button')) {
      if (!visible(btn)) continue;
      if (btn.scrollWidth > btn.clientWidth + 1) out.push(`button ${name(btn)} clips its words (${btn.scrollWidth} > ${btn.clientWidth})`);
      const walker = document.createTreeWalker(btn, NodeFilter.SHOW_TEXT);
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        if (!n.textContent.trim()) continue;
        const range = document.createRange();
        range.selectNodeContents(n);
        const tops = new Set([...range.getClientRects()].filter((x) => x.width > 0).map((x) => Math.round(x.top)));
        if (tops.size > 1) out.push(`button ${name(btn)} breaks "${n.textContent.trim()}" over ${tops.size} lines`);
      }
    }
  }
  // the role of a compact area (`::before` of `.xarea`, T66.9) is whole in its column: measured with the font of the pseudo-element
  const canvas = document.createElement('canvas').getContext('2d');
  for (const a of document.querySelectorAll('#card-exchange .xarea[data-role]')) {
    const st = getComputedStyle(a, '::before');
    if (st.content === 'none' || st.display === 'none' || !visible(a)) continue;
    canvas.font = `${st.fontWeight} ${st.fontSize} ${st.fontFamily}`;
    const need = canvas.measureText(a.dataset.role).width;
    if (need > parseFloat(st.width) + 0.5) out.push(`the role "${a.dataset.role}" needs ${Math.round(need)} px of ${st.width}`);
  }
  // a word of state of a station (in reach, too fast and weak) stays whole on its line
  for (const e of document.querySelectorAll('#learn-stations .st-reach, #radar-list .rd-group, #card-exchange .xarea .note')) {
    if (!visible(e)) continue;
    const tops = new Set([...e.getClientRects()].filter((x) => x.width > 0).map((x) => Math.round(x.top)));
    if (tops.size > 1) out.push(`${name(e)} breaks over ${tops.size} lines`);
  }
  const side = document.getElementById('side');
  const sideW = side && visible(side) ? Math.round(side.getBoundingClientRect().width) : null;
  if (side && visible(side) && side.scrollWidth > side.clientWidth + 1) out.push(`the side panel scrolls sideways (${side.scrollWidth} > ${side.clientWidth})`);
  return { out, sideW, cards: cards.length };
};

/** One area at one size in the languages `langs`, one after the other on one page; the widths of the side panel by language. */
async function scene({ langs, w, h, area }, check) {
  const page = await t.open({ width: w, height: h, lang: langs[0], search: '?nosw=1' });
  await page.click(`#ws-${area}-btn`);
  if (area === 'dx') {
    await page.fill('#dx-call-input', 'ZL7DX');
    await page.dispatchEvent('#dx-call-input', 'change');
  }
  await page.feed(area === 'learn' ? 'contest' : area, { config: { mode: 'fixed', freq_hz: 600 } });
  const widths = {};
  for (const lang of langs) {
    if (lang !== langs[0]) {
      page.errors.length = 0; // each language answers for its own
      await page.setLang(lang);
    }
    if (area === 'learn') await page.evaluate((r) => window.__cwTest.workerMessage({ type: 'stations', json: JSON.stringify({ max_wpm: 18, min_snr_db: 11.7, border_snr_db: 10.8, rows: r }) }), stations);
    if (area === 'contest') await page.evaluate(({ r, s }) => window.__cwTest.workerMessage({ type: 'radar', json: JSON.stringify({ epoch: 1, running: true, rows: r, sap: s, forecasts: [{ channel: 1, from_s: 6, to_s: 9, cycles: 3 }] }) }), { r: rows, s: sap });
    await page.waitForTimeout(300);
    const m = await page.evaluate(measure);
    if (process.env.WEB_SHOTS_DIR) await page.shot(`m66-${lang}-${area}-${w}x${h}.png`);
    check(`T66.10 ${lang} ${area} ${w}x${h}: no text widens or leaves a card, no button breaks its words (${m.cards} cards)`, m.out.length === 0 && m.cards > 0, m.out.slice(0, 6).join(' | '));
    check(`T66.10 ${lang} ${area} no page errors`, page.errors.length === 0, page.errors.join(' | '));
    if (area === 'contest') {
      const quoted = await page.evaluate(() => [...document.querySelectorAll('#card-radar .rd-quote')].map((e) => e.textContent).concat([...document.querySelectorAll('#card-radar .rd-pill')].map((e) => e.title)));
      const marks = QUOTES[lang].length === 3 ? [`${QUOTES[lang][0]} `, ` ${QUOTES[lang][2]}`] : [...QUOTES[lang]];
      check(`${lang}: the Radar quotes the text in the marks of the language`, quoted.length > 1 && quoted.every((q) => q.startsWith(marks[0]) && q.endsWith(marks[1])), quoted.join(' | '));
    }
    widths[lang] = m.sideW;
  }
  await page.close();
  return widths;
}

// the tightest exchanges of the compact card (T66.9) at the narrowest window with the panel of the cards, with the sign of a wrong zone in the
// run area: a CW contest with a cut zone (`A5` for 15) and CQ WW RTTY with a second field (the state; RTTY sends the zone in digits). Every role,
// value and sign stays inside its area on one line, and the callsign, the report and the zone stand at one place in both areas (RU6-7)
const tightArea = (call, field, extra = {}) => ({ call, to: null, report: '5NN', field, field_display: field, times: 1, alts: [], zone_ok: null, zone_note: null, ...extra });
const wrongZone = { zone_ok: false, zone_note: { zone: 15, call: 'DL1ABC', allowed: [14] } };
async function tight(langs, check) {
  const page = await t.open({ width: 900, height: 768, lang: langs[0], search: '?nosw=1' });
  await page.click('#ws-contest-btn');
  await page.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  const cases = {
    cut: [tightArea('DL1ABC', 'A5', { field_display: 'A5 (15)', ...wrongZone }), tightArea('S52AB', '14'), false],
    'two fields': [tightArea('DL1ABC', '15', { field2: 'CA', alts2: [], ...wrongZone }), tightArea('S52AB', '14', { field2: 'ON', alts2: [] }), true],
  };
  for (const lang of langs) {
    if (lang !== langs[0]) await page.setLang(lang);
    for (const [what, [run, caller, two]] of Object.entries(cases)) {
      await page.evaluate((d) => window.__cw.sideCards.update(d), { workspace: 'contest', calls: [], dx: null, notes: null,
        exchange: { caption: 'zone', call: caller.call, report: '5NN', field: '14', field_display: '14', times: 1, alts: [], zone_ok: null, zone_note: null, sender: true, ...(two ? { two_fields: true } : {}), run, caller, previous: [] } });
      const m = await page.evaluate(() => [...document.querySelectorAll('#card-exchange .xarea')].map((a) => {
        const ab = a.getBoundingClientRect();
        const past = [...a.querySelectorAll('*')].filter((e) => { const b = e.getBoundingClientRect(); return b.width > 0 && getComputedStyle(e).display !== 'none' && b.right > ab.right + 0.5; }).map((e) => `${e.className} "${e.textContent.trim().slice(0, 12)}"`);
        return { role: a.dataset.role, h: Math.round(ab.height), past, cols: [...a.querySelectorAll('.xf')].filter((f) => getComputedStyle(f).display !== 'none').map((f) => Math.round(f.getBoundingClientRect().left)) };
      }));
      check(`T66.10 ${lang} 900x768 ${what}: the compact exchange with a wrong zone stays inside its areas, one line each, callsign, report and zone line up`,
        m.length === 2 && m.every((a) => a.past.length === 0 && a.h <= 40 && a.cols.length === (two ? 4 : 3)) && m[0].cols.slice(0, 3).join() === m[1].cols.slice(0, 3).join(), JSON.stringify(m));
    }
    // T67.50: a long callsign has smaller letters, so up to ten are whole at the default width of the panel, read or taken from the list; nothing moves for it
    const long = await page.evaluate(([d, calls]) => calls.flatMap((call) => [null, 'SP9ABD'].map((read) => {
      window.__cw.sideCards.update({ ...d, exchange: { ...d.exchange, run: { ...d.exchange.run, call, read } } });
      const a = document.querySelector('#card-exchange .xarea');
      const b = a.querySelector('.xf:first-child button.big');
      return { call, read, text: b.textContent, whole: b.scrollWidth <= b.clientWidth, pt: parseFloat(getComputedStyle(b).fontSize), h: Math.round(a.getBoundingClientRect().height), next: Math.round(a.querySelector('.xf:nth-child(2)').getBoundingClientRect().left) };
    })), [{ workspace: 'contest', calls: [], dx: null, notes: null, exchange: { caption: 'zone', call: 'OK1XYZ', report: '5NN', field: '14', field_display: '14', times: 1, alts: [],
      zone_ok: null, zone_note: null, sender: true, run: tightArea('DL1ABC', '14'), caller: tightArea('OK1XYZ', '14'), previous: [] } }, ['DL1ABC', 'LZ1ABC/P', 'DL/SP9ABC', 'SP9ABC/QRP']]);
    check(`T67.50 ${lang}: a callsign of up to ten characters is whole in the compact exchange, and nothing moves for it`,
      long.every((m) => m.text === m.call && m.whole && m.pt >= 9.5 && m.h === long[0].h && m.next === long[0].next) && long[0].pt >= 14, JSON.stringify(long));
    // T67.38a: a panel dragged narrow: the number is whole inside its area, whatever the callsign, and the numbers stand under each other
    for (const px of [200, 243, 300]) {
      const m = await page.evaluate(([d, w]) => {
        document.documentElement.style.setProperty('--side-w', `${w}px`);
        window.__cw.sideCards.update(d);
        return [...document.querySelectorAll('#card-exchange .xarea')].map((a) => {
          const b = a.querySelector('.xf:nth-child(3) button.big');
          const r = b.getBoundingClientRect();
          return { text: b.textContent, whole: b.scrollWidth <= b.clientWidth + 1, left: Math.round(r.left), inside: r.right <= a.getBoundingClientRect().right + 0.5 };
        });
      }, [{ workspace: 'contest', calls: [], dx: null, notes: null, exchange: { caption: 'nr', call: 'OK1XYZ', report: '5NN', field: '1015', field_display: '1015', times: 1, alts: [],
        zone_ok: null, zone_note: null, sender: true, run: tightArea('SP4/DL1AB', '1034'), caller: tightArea('OK1XYZ', '7'), previous: [] } }, px]);
      check(`T67.38a ${lang} a panel of ${px} px: the number is whole in both areas`, m.length === 2 && m[0].text === '1034' && m.every((a) => a.whole && a.inside) && m[0].left === m[1].left, JSON.stringify(m));
    }
    // ... nor does the sign of a wrong zone pass the frame at a width between the steps, where the words of the role are long
    const past = await page.evaluate((d) => {
      const out = [];
      for (let w = 200; w <= 320; w += 4) {
        document.documentElement.style.setProperty('--side-w', `${w}px`);
        window.__cw.sideCards.update(d);
        const a = document.querySelector('#card-exchange .xarea');
        const edge = a.getBoundingClientRect().right + 0.5;
        const over = [...a.querySelectorAll('.xf .warn-mark, .xf button.big')].filter((e) => e.getBoundingClientRect().right > edge);
        if (over.length || !a.querySelector('.warn-mark')) out.push(w);
      }
      return out;
    }, { workspace: 'contest', calls: [], dx: null, notes: null, exchange: { caption: 'zone', call: 'OK1XYZ', report: '5NN', field: '14', field_display: '14', times: 1, alts: [],
      zone_ok: null, zone_note: null, sender: true, run: tightArea('SP4/DL1AB', 'A5', { field_display: 'A5 (15)', ...wrongZone }), caller: tightArea('OK1XYZ', '14'), previous: [] } });
    check(`T67.38a ${lang} panels of 200 to 320 px: the sign of a wrong zone stays inside the frame`, past.length === 0, past.join(' '));
    await page.evaluate(() => document.documentElement.style.removeProperty('--side-w'));
  }
  await page.close();
}

try {
  const langs = LANGUAGES.map((l) => l.code);
  const chosen = langs.filter((l) => !process.env.LANGS || process.env.LANGS.split(',').includes(l));
  const sizes = [[1366, 768, langs], [1920, 1080, langs.filter((l) => ['de', 'ja', 'ru'].includes(l))]];
  const scenes = sizes.flatMap(([w, h, list]) => ['contest', 'dx', 'learn'].map((area) => ({ langs: list, w, h, area })));
  const [, ...widths] = await t.each([chosen, ...scenes], (job, check) => (Array.isArray(job) ? tight(job, check) : scene(job, check)));
  for (const [i, { langs: list, w, h, area }] of scenes.entries()) {
    if (area === 'learn') continue;
    const first = widths[i][list[0]]; // of the first language of a size (Polish at 1366x768)
    for (const lang of list) check(`T66.10 ${lang} ${area} ${w}x${h}: the side panel is as wide as in Polish (UX38-8)`, widths[i][lang] === first, `${widths[i][lang]} vs ${first}`);
  }
} catch (e) {
  check('no exception', false, e.stack);
}
await t.finish();
