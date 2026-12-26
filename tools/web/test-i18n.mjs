// The sixteen languages of the page: every language has every key of the English table, the
// placeholders `{}` match, nothing that was left in English outside the list of identical texts (tools/i18n/identical.json),
// the language of the browser is chosen on the first visit, the list shows every language in its own language, the
// decimal mark follows the language, and the CJK fonts are fetched only for a CJK language (and every character of the
// texts is in the subset). usage: node tools/web/test-i18n.mjs (after tools/web/build.sh; the list checks need no browser)
import fs from 'node:fs';
import path from 'node:path';
import { start, root } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';
import { STRINGS, LANGUAGES, languageFor, text } from '../../web/strings.js';

const t = await start('i18n');
const { check } = t;
const ALLOWED = JSON.parse(fs.readFileSync(path.join(root, 'tools/i18n/identical.json'), 'utf8'));
try {
  // 1. the tables
  const codes = LANGUAGES.map((l) => l.code);
  check('sixteen languages (Portuguese twice), Polish first, then English, in the order of the program', codes.join() === 'pl,en,de,es,fr,it,pt-BR,pt,ru,uk,cs,nl,sv,ja,zh,ko', codes.join());
  const tables = { pl: STRINGS.pl, en: STRINGS.en };
  for (const code of codes.slice(2)) tables[code] = STRINGS[code] = (await import(`../../web/lang/${code}.js`)).default;
  const en = tables.en;
  const placeholders = (s) => (s.match(/\{\}/g) ?? []).length;
  // every key the page's code names has a text in the English table: a key known only to the program (the page showed the raw name
  // "mark_margin_tip" under a marked row of Learn) or misspelled would be shown as its name. Seen are the literal keys of `t('…')`,
  // `this.t('…')`, `text(lang, '…')` and the `data-i18n…` attributes; a key built at run time (`'decoder_' + kind`) is not seen here
  {
    const webDir = path.join(root, 'web');
    const sources = fs.readdirSync(webDir).filter((f) => (f.endsWith('.js') && f !== 'strings.js') || f === 'index.html');
    const used = new Map();
    const patterns = [/\bt\(\s*(['"`])(\w+)\1(?!\s*\+)/g, /\btext\(\s*[\w.]+\s*,\s*(['"`])(\w+)\1(?!\s*\+)/g, /data-i18n(?:-[\w-]+)?=(["'])(\w+)\1/g];
    for (const f of sources) {
      const src = fs.readFileSync(path.join(webDir, f), 'utf8');
      for (const re of patterns) for (const m of src.matchAll(re)) used.set(m[2], [...(used.get(m[2]) ?? []), f]);
    }
    const unknown = [...used].filter(([k]) => !(k in en)).map(([k, fs]) => `${k} (${[...new Set(fs)].join(', ')})`);
    check(`every key the page's code names has an English text (${used.size} keys in ${sources.length} files)`, used.size > 500 && unknown.length === 0, JSON.stringify(unknown));
  }
  for (const code of codes) {
    const table = tables[code];
    const missing = Object.keys(en).filter((k) => !(k in table));
    const extra = Object.keys(table).filter((k) => !(k in en));
    check(`${code}: every key of the English table is there, and no other`, missing.length === 0 && extra.length === 0, JSON.stringify({ missing: missing.slice(0, 5), extra: extra.slice(0, 5) }));
    const bad = Object.keys(en).filter((k) => k in table && (typeof table[k] !== 'string' || table[k].length === 0 || placeholders(table[k]) !== placeholders(en[k])));
    check(`${code}: no empty text, the placeholders {} match the English ones`, bad.length === 0, bad.slice(0, 5).join());
    // T51.9: "Waterfall" is the term in Polish and English; the other fourteen translate the button and the texts that quote it
    const term = code === 'pl' || code === 'en';
    check(`${code}: the button of the waterfall panel ${term ? 'is the term "Waterfall"' : 'is translated and quoted by the tutorial'}`, (table.wf_panel_button === 'Waterfall') === term && table.tut_panel_where.includes(table.wf_panel_button), table.wf_panel_button);
    if (!term) check(`${code}: no English "waterfall" left in the tutorial texts`, !/waterfall/i.test(table.tut_panel_where + table.tut_panel_now + table.tut_areas_text), table.tut_panel_where);
    if (code === 'pl' || code === 'en') continue;
    const allowed = new Set([...ALLOWED.all, ...(ALLOWED[code] ?? [])]);
    const same = Object.keys(en).filter((k) => table[k] === en[k] && !k.startsWith('sc_') && !allowed.has(k));
    check(`${code}: no text left in English (outside tools/i18n/identical.json)`, same.length === 0, same.slice(0, 8).join());
  }
  check('the text lookup falls back to English for a missing key and fills the placeholders', text('de', 'tut_title', 2, 5) === 'Erster Start: Schritt 2 von 5' && text('de', 'tut_title', 2) === 'Erster Start: Schritt 2 von {}' && text('zz', 'start') === 'Start');
  check('the language of the browser: the first one the page has, else English', languageFor(['de-AT', 'en']) === 'de' && languageFor(['xx', 'zh-CN']) === 'zh' && languageFor(['xx']) === 'en' && languageFor([]) === 'en' && languageFor(['pt-BR']) === 'pt-BR' && languageFor(['pt-PT']) === 'pt' && languageFor(['pt']) === 'pt' && languageFor(['xx', 'pt-br']) === 'pt-BR');
  // default of review loop 8: the first language of the list the page has wins, traditional Chinese is not one it has; the simplified script wins over the region
  check('traditional Chinese is English alone and gives way to the next language of a list, simplified Chinese is Chinese (as in the program)', ['zh-TW', 'zh-HK', 'zh-MO', 'zh-Hant', 'zh-Hant-TW', 'ZH_tw'].every((t) => languageFor([t]) === 'en' && languageFor([t, 'de']) === 'de') && ['zh-CN', 'zh-Hans', 'zh-SG', 'zh', 'zh-Hans-HK', 'zh-Hans-MO', 'zh-hans-tw'].every((t) => languageFor([t]) === 'zh'));

  // 2. the font subsets hold every character of the CJK texts
  for (const code of ['ja', 'zh', 'ko']) {
    const size = fs.statSync(path.join(root, `web/fonts/NotoSansCJK-${code}.woff2`)).size;
    check(`${code}: the font subset is small (${size} bytes) and the licence is next to it (the coverage of the characters: tools/i18n/subset-fonts.py --check, pytest tools/i18n)`, size < 150000 && fs.existsSync(path.join(root, 'web/fonts/OFL.txt')));
  }

  // 3. the page
  const first = await t.browser.newContext({ viewport: { width: 1200, height: 700 }, locale: 'de-DE' });
  const fresh = await first.newPage();
  const requests = [];
  fresh.on('request', (r) => requests.push(new URL(r.url()).pathname));
  await fresh.goto(`${t.server.url}?nosw=1`);
  await fresh.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  check('a first visit with a German browser starts in German', (await fresh.evaluate(() => window.__cw.lang)) === 'de' && (await fresh.textContent('#run-btn')) === 'Start', await fresh.evaluate(() => window.__cw.lang));
  check('... and loaded only the file of that language, no CJK font', requests.some((r) => r.endsWith('/lang/de.js')) && !requests.some((r) => r.includes('/lang/ja.js') || /NotoSansCJK-(ja|zh|ko)\.woff2/.test(r)), requests.filter((r) => /lang|fonts/.test(r)).join());
  const names = await fresh.locator('#lang-select option').allTextContents();
  check('the list names every language in its own language', names.join() === LANGUAGES.map((l) => l.name).join(), names.join());
  await first.close();

  const page = await t.open({ width: 1200, height: 700 });
  const reqs = [];
  page.on('request', (r) => reqs.push(new URL(r.url()).pathname));
  const pick = async (code) => {
    await openSettings(page, 'text');
    await page.selectOption('#lang-select', code);
    await page.waitForFunction((c) => window.__cw.lang === c && document.fonts.status !== 'loading', code, { timeout: 15000 });
    await closeSettings(page);
  };
  await pick('ja');
  await page.waitForTimeout(500);
  check('choosing Japanese loads its texts and its font only', reqs.some((r) => r.endsWith('/lang/ja.js')) && reqs.some((r) => r.endsWith('NotoSansCJK-ja.woff2')) && !reqs.some((r) => /NotoSansCJK-(zh|ko)\.woff2/.test(r)), reqs.filter((r) => /lang|fonts/.test(r)).join());
  const ja = await page.evaluate(() => ({ run: document.getElementById('run-btn').textContent, lang: document.documentElement.lang, font: getComputedStyle(document.body).fontFamily, ok: document.fonts.check('14px "Cw ja"', '開始') }));
  check('Japanese: the buttons are in Japanese, the font is Noto CJK', ja.run === '開始' && ja.lang === 'ja' && ja.font.includes('Cw ja') && ja.ok, JSON.stringify(ja));
  await pick('zh');
  check('Chinese sets the language tag zh-Hans and keeps the stored choice', (await page.evaluate(() => document.documentElement.lang)) === 'zh-Hans' && (await page.evaluate(() => localStorage.getItem('cw.lang'))) === 'zh');

  // decimal marks by language
  await pick('de');
  await page.click('#mode-rtty-btn');
  await openSettings(page, 'decoder');
  const de = await page.evaluate(() => ({ tones: document.getElementById('rtty-tones').textContent, baud: [...document.querySelectorAll('#rtty-baud-preset-seg button')].map((b) => b.textContent).join() }));
  check('German writes the decimal comma (45,45 Bd)', de.baud.startsWith('45,45 Bd'), JSON.stringify(de));
  await closeSettings(page);
  await pick('ko');
  await openSettings(page, 'decoder');
  const ko = await page.evaluate(() => [...document.querySelectorAll('#rtty-baud-preset-seg button')].map((b) => b.textContent).join());
  check('Korean writes the decimal point (45.45 Bd)', ko.startsWith('45.45 Bd'), ko);
  // a stored choice of an old page ("pl", "en") loads
  const old = await t.open({ width: 1000, height: 700, lang: 'en' });
  check('an old stored "en" loads as English', (await old.evaluate(() => window.__cw.lang)) === 'en');
  await page.context().close(); await old.context().close();

  // the layout in every language: the bar does not wrap more than it does in Polish, nothing sticks out of the page, no label of the
  // bar is cut (the texts are shortened in the language files, the layout stays), at 1000 and 800 px and at the width of a phone
  for (const width of [1000, 800, 375]) {
    const heights = {};
    await t.each(codes, async (code, check) => {
      const p = await t.open({ width, height: 700, lang: code });
      await p.waitForFunction((c) => window.__cw.lang === c, code, { timeout: 15000 });
      await p.waitForTimeout(150);
      const m = await p.evaluate(() => {
        const bar = document.getElementById('topbar');
        const cut = [...bar.querySelectorAll('button, label, span, output')].filter((e) => e.offsetParent !== null && e.clientWidth >= 8 && e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).overflow !== 'visible').map((e) => e.id || e.textContent.slice(0, 12));
        const wav = document.getElementById('open-wav-btn');
        const shown = wav.getClientRects().length > 0 && getComputedStyle(wav).display !== 'none';
        const name = wav.getAttribute('aria-label') ?? wav.textContent;
        return { barHeight: bar.offsetHeight, overflow: document.documentElement.scrollWidth - window.innerWidth, cut, wav: { shown, form: wav.dataset.form, name, title: wav.title, svg: !!wav.querySelector('svg'), width: Math.round(wav.getBoundingClientRect().width) } };
      });
      heights[code] = m.barHeight;
      if (width >= 800) {
        // decision after loop 6: the button for a file is in the bar in every language, whole, as "WAV…" or as the folder icon;
        // the icon (an inline drawing) has the whole name for its title and its aria-label
        const full = STRINGS[code].open_wav;
        const ok = m.wav.shown && (m.wav.form === 'full' ? m.wav.name === full : m.wav.title === full && m.wav.name === full && (m.wav.form === 'icon' ? m.wav.svg : m.wav.form === 'short'));
        check(`${code} @${width}: the button for a file is in the bar (${m.wav.form}, ${m.wav.width} px), with its whole name as the title when it is not whole`, ok, JSON.stringify(m.wav));
      }
      check(`${code} @${width}: nothing sticks out of the page, no label of the bar is cut`, m.overflow <= 0 && m.cut.length === 0, JSON.stringify(m));
      check(`${code} @${width}: a page opened in the language has no errors`, p.errors.length === 0, p.errors.join(' | '));
      await p.context().close();
    });
    const base = heights.en;
    const worse = Object.entries(heights).filter(([, h]) => h > base + 2).map(([c, h]) => `${c}:${h}`);
    check(`@${width}: the bar wraps no more than in English (${base} px)`, worse.length === 0, worse.join());
  }
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
