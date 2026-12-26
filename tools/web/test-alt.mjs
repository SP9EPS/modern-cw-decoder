// T18.5: runner-up readings in the text: modes off / hover / inline, thresholds 0.25 and 0.9,
// plain text without them. usage: node tools/web/test-alt.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { setMode, withSettings, openSettings, closeSettings, choose } from './ui.mjs';

const t = await start('alt');
const { check } = t;
const ch = (time, text, conf, alt = null, alt_prob = 0) => ({ type: 'char', channel: 0, time_s: time, text, conf, alt, alt_prob });
const word = (a, b, text, kind) => ({ type: 'words', words: [{ channel: 0, t_start: a, t_end: b, text, kind }] });
try {
  const page = await t.open({ width: 1200, height: 700 });
  const inject = (events) => page.evaluate((e) => window.__cwTest.inject(e), events);
  const info = () =>
    page.evaluate(() => ({
      marks: [...document.querySelectorAll('#decoded-text .alt-mark')].map((s) => ({ text: s.textContent, title: s.title })),
      sups: [...document.querySelectorAll('#decoded-text .alt-sup')].map((s) => s.textContent),
    }));

  // SP9ABC: "9" (conf 0.5, 6 at 0.3) has an alternative; "A" (conf 0.95, B at 0.4) does not: the
  // character is sure; "B" (conf 0.5, 8 at 0.1) does not: the alternative is too weak
  const clip = [
    { type: 'paragraph', channel: 0, t_start: 1, clock: '12:00:00' },
    ch(1.0, 'S', 0.97),
    ch(1.1, 'P', 0.97),
    ch(1.2, '9', 0.5, '6', 0.3),
    ch(1.3, 'A', 0.95, 'B', 0.4),
    ch(1.4, 'B', 0.5, '8', 0.1),
    ch(1.5, 'C', 0.97),
  ];
  await inject(clip);
  let r = await info();
  check('only the character with a probable alternative and doubt has a mark', r.marks.length === 1 && r.marks[0].text === '9', JSON.stringify(r));
  check('the tooltip names both readings with their numbers', r.marks[0].title === '9 50% · 6 30%', r.marks[0].title);
  check('a word still being sent shows the raised alternative (inline)', r.sups.join() === '6', JSON.stringify(r.sups));

  // the word is finished as a callsign: the alternative stays; "HELLO" (plain) loses the raised one
  await inject([ch(1.6, ' ', 0.99), word(1.0, 1.5, 'SP9ABC', 'call')]);
  r = await info();
  check('in a callsign the raised alternative stays', r.sups.join() === '6', JSON.stringify(r));
  await inject([ch(3.0, 'H', 0.97), ch(3.1, 'E', 0.5, '3', 0.35), ch(3.2, 'L', 0.97), ch(3.3, ' ', 0.99), word(3.0, 3.2, 'HEL', 'plain')]);
  r = await info();
  check('in plain text only the underline is drawn', r.marks.length === 2 && r.sups.join() === '6', JSON.stringify(r));

  // the text for copying has no alternatives
  const copied = await page.evaluate(() => window.__cw.transcript.plainText());
  check('the copied text has no alternative readings', copied.includes('SP9ABC') && !copied.includes('SP6ABC') && !copied.includes('SP96'), JSON.stringify(copied));

  // modes
  await openSettings(page, 'text');
  await choose(page, '#alt-select', 'hover');
  r = await info();
  check('hover: underline and tooltip, no raised character', r.marks.length === 2 && r.sups.length === 0, JSON.stringify(r));
  await choose(page, '#alt-select', 'off');
  r = await info();
  check('off: nothing', r.marks.length === 0 && r.sups.length === 0, JSON.stringify(r));
  await choose(page, '#alt-select', 'inline');
  await closeSettings(page);
  r = await info();
  check('inline again', r.marks.length === 2 && r.sups.join() === '6', JSON.stringify(r));

  // a revision by the context replaces the characters: they carry no alternatives
  const rev = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    const row = tr.rows[0];
    const raw = row.chars.map((c) => c.raw).join('');
    const t0 = row.chars[0].time;
    const t1 = row.chars.at(-1).time;
    const ok = tr.applyRevision({ channel: 0, t_start: t0, t_end: t1, raw, ctx: raw.replace('SP9ABC', 'SP9A8C'), alternatives: [] }, 'x');
    return { ok, marks: document.querySelectorAll('#decoded-text .alt-mark').length, sups: document.querySelectorAll('#decoded-text .alt-sup').length };
  });
  check('a revised stretch has no alternatives (the revision mark has priority)', rev.ok && rev.marks === 0 && rev.sups === 0, JSON.stringify(rev));
  check('default mode is inline', (await t.open({ width: 800, height: 600 }).then((p) => p.evaluate(() => window.__cw.transcript.altMode))) === 'inline');
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
  await page.context().close();

  // screenshot: the weak scene, where doubtful characters and alternatives occur
  const shot = await t.open({ width: 1200, height: 700 });
  await setMode(shot, 'fixed');
  await shot.feed('weak', { config: { mode: 'fixed', freq_hz: 600 } });
  const n = await shot.evaluate(() => ({ marks: document.querySelectorAll('#decoded-text .alt-mark').length, sups: document.querySelectorAll('#decoded-text .alt-sup').length }));
  console.log('INFO weak scene:', JSON.stringify(n));
  check('the weak scene has runner-up readings', n.marks > 0, JSON.stringify(n));
  await shot.waitForTimeout(300);
  await shot.shot('t185-alt.png');
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
