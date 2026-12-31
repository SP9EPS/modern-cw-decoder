// T13.11: work areas, context and profiles in the page; revisions in the transcript.
// usage: node tools/web/test-context.mjs
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { startServer } from './serve.mjs';
import { readWav, upsample } from './lib.mjs';
import { setMode, withSettings, openSettings, closeSettings, choose } from './ui.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};

const clip8k = readWav(fs.readFileSync(path.join(root, 'testdata/web/cq-sp9abc-8k.wav')));
const clip48k = upsample(clip8k.samples, clip8k.rate, 48000);
const server = await startServer({ root: path.join(root, 'web') });
const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1100, height: 800 }, deviceScaleFactor: 1 });
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
await page.route('**/clip48k.f32', (route) => route.fulfill({ body: Buffer.from(clip48k.buffer, clip48k.byteOffset, clip48k.byteLength), contentType: 'application/octet-stream' }));
// no service worker: it would answer the route above before Playwright sees the request
await page.addInitScript(() => {
  try {
    localStorage.setItem('cw.setup', '1'); // no first-run tutorial in front of the page
    if (localStorage.getItem('cw.second_opinion') === null) localStorage.setItem('cw.second_opinion', '0'); // the context alone is tested here (tools/web/test-second.mjs: with the second opinion)
  } catch {}
});
await page.goto(`${server.url}?nosw=1`);
await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
await withSettings(page, 'text', () => choose(page, '#lang-select', 'en'));

const feed = (config = { mode: 'fixed', freq_hz: 600 }) =>
  page.evaluate(async (cfg) => {
    const samples = new Float32Array(await (await fetch('/clip48k.f32')).arrayBuffer());
    const r = await window.__cwTest.feedPcm(samples, 48000, { config: cfg });
    return { stats: r.stats, state: window.__cw.state };
  }, config);
const text = async () => (await page.textContent('#decoded-text')).replace(/\s+/g, ' ');

try {
  // work areas
  check('Ragchew is the default area', (await page.getAttribute('#ws-ragchew-btn', 'aria-pressed')) === 'true');
  await openSettings(page, 'context');
  const exchangeInRagchew = await page.isHidden('#exchange-field');
  await closeSettings(page);
  check('exchange and DX fields hidden in Ragchew', exchangeInRagchew && (await page.isHidden('#dxcall-field')));
  await page.click('#ws-contest-btn');
  await openSettings(page, 'context');
  const exchangeInContest = await page.isVisible('#exchange-field');
  await closeSettings(page);
  check('Contest shows the exchange field', exchangeInContest && (await page.isHidden('#dxcall-field')));
  check('only Contest is pressed', (await page.getAttribute('#ws-contest-btn', 'aria-pressed')) === 'true' && (await page.getAttribute('#ws-ragchew-btn', 'aria-pressed')) === 'false');
  await page.click('#ws-dx-btn');
  await openSettings(page, 'context');
  const exchangeInDx = await page.isHidden('#exchange-field');
  await closeSettings(page);
  check('DX shows the callsign field', (await page.isVisible('#dxcall-field')) && exchangeInDx);

  // the configuration the page builds for each area
  const cfg = async () => page.evaluate(() => {
    const sel = (id) => document.getElementById(id);
    return JSON.stringify({ ws: window.__cw.ws, ctx: sel('context-check').checked });
  });
  console.log('INFO', await cfg());

  // context on, Ragchew: loaded on demand, decoding with context
  await page.click('#ws-ragchew-btn');
  await withSettings(page, 'context', () => page.check('#context-check'));
  const r1 = await feed();
  check('Ragchew with context: SP9ABC decoded', (await text()).includes('SP9ABC'), JSON.stringify(await text()));
  check('context data was loaded (note in the page)', (await page.textContent('#context-note')).includes('language model loaded'), await page.textContent('#context-note'));
  check('the bundled callsign book is used', (await page.textContent('#context-note')).includes('bundled'));
  check('no error, idle again', (await page.isHidden('#error-banner')) && r1.state === 'idle');

  // Contest with the zone exchange (needs cty.dat), then DX with a callsign
  await page.click('#clear-btn');
  await page.click('#ws-contest-btn');
  await withSettings(page, 'context', () => page.selectOption('#exchange-select', 'RstZone'));
  await feed();
  check('Contest (zone): runs and decodes', (await text()).includes('SP9ABC') && (await page.isHidden('#error-banner')), await text());
  await page.click('#clear-btn');
  await page.click('#ws-dx-btn');
  await page.fill('#dx-call-input', 'sp9abc');
  await page.dispatchEvent('#dx-call-input', 'change');
  await feed();
  check('DX with a callsign: runs and decodes', (await text()).includes('SP9ABC') && (await page.isHidden('#error-banner')), await text());

  // a callsign that is not one: the decoder refuses the session with a readable error
  await page.click('#clear-btn');
  const startWith = (dx) => page.evaluate(async (call) => {
    const samples = new Float32Array(await (await fetch('/clip48k.f32')).arrayBuffer());
    const config = { mode: 'fixed', freq_hz: 600 };
    if (call !== null) config.context = { ...window.__cwTest.config().context, profile: { Dx: { dx_call: call } } };
    try {
      await window.__cwTest.feedPcm(samples.subarray(0, 48000), 48000, { config });
      return 'started';
    } catch (e) {
      return String(e.message);
    }
  }, dx);
  const bad = await startWith('X');
  check('a bad DX callsign is refused', bad !== 'started' && bad.includes('profile'), bad);
  check('the page is idle again after the refused start', (await page.evaluate(() => window.__cw.state)) === 'idle');
  // the page never sends one: a text in the field that is no callsign is not used, and the card says so, as in the program (T67.51)
  await page.fill('#dx-call-input', 'x');
  await page.dispatchEvent('#dx-call-input', 'change');
  const typed = await startWith(null);
  check('such a text in the field does not refuse the session, and the card says that it is not used', typed === 'started' && (await page.isVisible('#dx-call-error')) && (await page.textContent('#dx-call-error')).includes('X'), typed);
  await page.fill('#dx-call-input', '');

  // an own MASTER.SCP file
  const before = await page.textContent('#context-note');
  await withSettings(page, 'context', () => page.setInputFiles('#scp-file', { name: 'my.scp', mimeType: 'text/plain', buffer: Buffer.from('SP9ABC\nDL1XYZ\n') }));
  await page.waitForFunction(() => document.getElementById('context-note').textContent.includes('my.scp'));
  check('own callsign file is announced', (await page.textContent('#context-note')).includes('my.scp'), before);

  // revisions: the DOM logic with a revision made from the real row
  await page.click('#ws-ragchew-btn');
  await page.click('#clear-btn');
  await withSettings(page, 'context', () => page.uncheck('#context-check'));
  await feed();
  const applied = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    const row = tr.rows[0];
    const raw = row.chars.map((c) => c.raw).join('');
    const t0 = row.chars[0].time;
    const t1 = row.chars[row.chars.length - 1].time;
    const ctx = raw.replace('SP9ABC', 'SP9A8C');
    const ok = tr.applyRevision({ channel: row.channel, t_start: t0, t_end: t1, raw, ctx, alternatives: [] }, 'revised fragment');
    const marked = [...row.body.querySelectorAll('.rev')].map((s) => `${s.textContent}:${s.title}`);
    return { ok, text: row.text, marked, count: marked.length };
  });
  check('a revision replaces the text', applied.ok && applied.text.includes('SP9A8C'), JSON.stringify(applied));
  check("changed characters are marked with the raw text", applied.count === 1 && applied.marked.every((m) => m.includes('B')), JSON.stringify(applied.marked));
  // a revision that does not match what is on the page is ignored
  const ignored = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    const row = tr.rows[0];
    const before = row.text;
    const ok = tr.applyRevision({ channel: row.channel, t_start: 0, t_end: 1e9, raw: 'SOMETHING ELSE', ctx: 'SOMETHING ELSE!', alternatives: [] });
    return { ok, same: before === row.text };
  });
  check('a revision of other text is ignored', !ignored.ok && ignored.same);
  // T67.79: a word that waits for the next stretch: the first revision ends before it, the second one begins with it, inside the other stretch
  await page.click('#clear-btn');
  await feed();
  const two = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    const row = tr.rows[0];
    const raw = row.chars.map((c) => c.raw).join('');
    const times = row.chars.map((c) => c.time);
    const k = raw.indexOf('SP9ABC');
    const apply = (from, to, ctx) => tr.applyRevision({ channel: row.channel, t_start: times[from], t_end: to, raw: raw.slice(from, from === 0 ? k : undefined), ctx, alternatives: [], second: true }, 'revised fragment');
    const first = apply(0, times[k] - 0.016, raw.slice(0, k));
    const second = apply(k, times[times.length - 1], raw.slice(k).replace('SP9ABC', 'SP9A8C'));
    return { k, first, second, text: row.text, want: raw.replace('SP9ABC', 'SP9A8C') };
  });
  check('two revisions that meet before a word replace their texts', two.k > 0 && two.first && two.second && two.text === two.want, JSON.stringify(two));

  // T67.19: with the RTTY receiver the Context tab stays: the contest of the exchange card and the callsign file count there too; the three
  // switches are for CW and say so (as in the program)
  const { STRINGS } = await import('../../web/strings.js');
  const tab = () => page.evaluate(() => {
    const $ = (id) => document.getElementById(id);
    const shown = (id) => $(id).getClientRects().length > 0;
    return {
      contest: shown('contest-select') && !$('contest-select').disabled,
      listed: [...$('contest-select').options].filter((o) => o.value).map((o) => window.__cw.catalogue.find((c) => c.id === o.value)?.mode ?? 'cw'),
      rule: shown('contest-rule') ? $('rule-text').textContent : '',
      off: ['context-check', 'rolling-check', 'second-check', 'later-check'].map((id) => $(id).disabled),
      title: $('context-check').title,
      label: $('context-label').classList.contains('off') ? $('context-label').title : '',
      ready: $('context-note').textContent,
      notes: ['rolling-note', 'second-note', 'later-note'].map((id) => (shown(id) ? $(id).textContent : '')),
      tips: ['context-label', 'rolling-label', 'second-label', 'later-label'].map((id) => $(id).title),
      area: shown('area-field') ? $('area-field').textContent : '',
      areaLeft: shown('area-field') ? Math.round($('area-field').firstElementChild.getBoundingClientRect().left - $('area-field').getBoundingClientRect().left) : 0,
      file: $('scp-file').disabled || !shown('adv-context'),
      none: shown('tab-rtty-note'),
    };
  });
  await withSettings(page, 'context', () => page.check('#context-check'));
  await page.click('#ws-contest-btn');
  await openSettings(page, 'context');
  const cw = await tab();
  await closeSettings(page);
  check('CW: the list has the contests of CW and the switch of the context is open', cw.contest && cw.listed.length > 0 && cw.listed.every((m) => m !== 'rtty') && !cw.off[0] && cw.title === '' && cw.label === '', JSON.stringify(cw));
  await page.click('#mode-rtty-btn');
  await openSettings(page, 'context');
  const rtty = await tab();
  check('RTTY: the contest can be chosen in the Context tab, from the contests of RTTY', rtty.contest && rtty.listed.length > 0 && rtty.listed.every((m) => m === 'rtty') && !rtty.file && !rtty.none, JSON.stringify(rtty));
  check('RTTY: the switches of CW are greyed out and say that they are for CW', rtty.off.every(Boolean) && [rtty.title, rtty.label, ...rtty.tips].every((s) => s === STRINGS.en.context_rtty), JSON.stringify(rtty));
  check('RTTY: one line under the switches says it, not one under each (T67.33a)', rtty.notes.filter(Boolean).join() === STRINGS.en.context_rtty, JSON.stringify(rtty.notes));
  check('RTTY: nothing says that the context of CW is ready', !rtty.ready.includes('language model loaded'), rtty.ready);
  const first = await page.evaluate(() => [...document.getElementById('contest-select').options].find((o) => o.value).value);
  await page.selectOption('#contest-select', first);
  const chosen = await tab();
  check('RTTY: the chosen contest is the one of the card, and the rule that it has for RTTY is shown', (await page.evaluate(() => window.__cw.contest)) === first && chosen.rule === STRINGS.en.rule_multi_forbidden, JSON.stringify(chosen));
  await page.selectOption('#contest-select', 'ea-rtty');
  const other = await tab();
  check('RTTY: a contest without a rule of its own says that the rules were checked for CW only', other.rule === STRINGS.en.rule_rtty, JSON.stringify(other));
  check('RTTY: the hint of the exchange card that sends to this tab is gone', await page.evaluate(() => document.getElementById('exchange-contest-hint').hidden));
  await page.selectOption('#contest-select', '');
  await closeSettings(page);
  await page.click('#ws-ragchew-btn');
  await openSettings(page, 'context');
  const ragchew = await tab();
  check('RTTY in the Ragchew area: the same reason, not the one of the area', ragchew.off.every(Boolean) && ragchew.notes.filter(Boolean).join() === STRINGS.en.context_rtty && !ragchew.contest, JSON.stringify(ragchew));
  check('the Ragchew area says that the contest is set after switching the area, the Contest area does not (T67.33a)', ragchew.area === STRINGS.en.ctx_area_general && rtty.area === '' && cw.area === '', JSON.stringify([ragchew.area, rtty.area, cw.area]));
  check('the sentence of the area starts at the left edge, not in the column of the controls (T67.33a)', ragchew.areaLeft === 0, String(ragchew.areaLeft));
  await page.click('#tab-btn-n1mm');
  check('RTTY: the N1MM tab still says that it has no settings', await page.isVisible('#tab-rtty-note'));
  await closeSettings(page);
  await page.click('#mode-one-btn');
  await openSettings(page, 'context');
  const back = await tab();
  check('back in CW the switches are open again, as they were left', back.off.slice(0, 3).every((x) => !x) && back.off[3] && back.notes[2] === STRINGS.en.later_sound_needs && back.title === '' && back.label === '' && (await page.isChecked('#context-check')), JSON.stringify(back));
  await closeSettings(page);
  await page.screenshot({ path: '/tmp/cw-context.png' });
  check('no page errors', errors.length === 0, errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
} finally {
  await browser.close();
  await server.close();
}
console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
