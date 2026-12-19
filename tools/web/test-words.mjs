// T18.3: colours of finished words (kind from the decoder), callsign click copies to the clipboard.
// usage: node tools/web/test-words.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { setMode, withSettings, openSettings, closeSettings } from './ui.mjs';

const t = await start('words');
const { check } = t;
const CLIPBOARD = () => {
  window.__clip = [];
  window.__clipFail = false;
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: {
      writeText: async (text) => {
        if (window.__clipFail) throw new Error('refused');
        window.__clip.push(text);
      },
    },
  });
};
try {
  const page = await t.open({ width: 1200, height: 700, init: CLIPBOARD });
  await setMode(page, 'fixed');
  await page.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
  const info = await page.evaluate(() => {
    const spans = [...document.querySelectorAll('#decoded-text .txt span')];
    const word = (cls) => {
      const sel = spans.filter((s) => s.classList.contains(cls));
      return sel.map((s) => s.textContent).join('');
    };
    return { call: word('k-call'), proc: word('k-proc'), text: document.querySelector('#decoded-text .txt').textContent };
  });
  check('SP9ABC has the callsign class (twice)', info.call === 'SP9ABCSP9ABC', JSON.stringify(info));
  check('CQ, DE and K have the procedural class', info.proc.includes('CQ') && info.proc.includes('DE') && info.proc.endsWith('K'), JSON.stringify(info));
  const colors = await page.evaluate(() => {
    const root = getComputedStyle(document.documentElement);
    const call = document.querySelector('#decoded-text .k-call');
    const proc = document.querySelector('#decoded-text .k-proc');
    const probe = document.createElement('i');
    const rgb = (v) => {
      probe.style.color = v;
      document.body.append(probe);
      const c = getComputedStyle(probe).color;
      probe.remove();
      return c;
    };
    return { call: getComputedStyle(call).color, wantCall: rgb(root.getPropertyValue('--call')), proc: getComputedStyle(proc).color, wantProc: rgb(root.getPropertyValue('--proc')) };
  });
  check('the callsign is drawn in the `call` colour and procedural words in `proc`', colors.call === colors.wantCall && colors.proc === colors.wantProc, JSON.stringify(colors));
  const plain = await page.evaluate(() => {
    const s = [...document.querySelectorAll('#decoded-text .txt span')].find((x) => x.textContent === 'D' && !x.className.includes('k-'));
    return s ? 'found' : 'none';
  });
  console.log('INFO plain word letters:', plain);

  // confidence wins over the kind
  const dim = await page.evaluate(() => {
    const s = document.querySelector('#decoded-text .k-call');
    const before = getComputedStyle(s).color;
    s.classList.add('u');
    const grey = getComputedStyle(s).color;
    const want = getComputedStyle(document.documentElement).getPropertyValue('--text-dim').trim();
    s.classList.remove('u');
    return { before, grey, want };
  });
  check('a doubtful character of a callsign stays grey', dim.grey !== dim.before, JSON.stringify(dim));

  // T23.2: a doubtful character is also italic (the second carrier), a finished callsign stands on the callsign ground,
  // and the own callsign in full is drawn in its own colours, also in the callsign class (the page's specificity)
  const marks = await page.evaluate(() => {
    const s = document.querySelector('#decoded-text .k-call');
    const plainStyle = getComputedStyle(s);
    const before = { italic: plainStyle.fontStyle, ground: plainStyle.backgroundColor };
    s.classList.add('u');
    const doubtful = getComputedStyle(s).fontStyle;
    s.classList.remove('u');
    s.classList.add('mc-exact');
    const own = getComputedStyle(s);
    const ownColor = own.color;
    const ownGround = own.backgroundColor;
    s.classList.remove('mc-exact');
    const root = getComputedStyle(document.documentElement);
    return { before, doubtful, ownColor, ownGround, wantOwnColor: root.getPropertyValue('--mycall-fg').trim(), wantOwnGround: root.getPropertyValue('--mycall-bg').trim() };
  });
  check('a doubtful character is italic and a callsign has its ground', marks.doubtful === 'italic' && marks.before.italic !== 'italic' && marks.before.ground !== 'rgba(0, 0, 0, 0)', JSON.stringify(marks));
  check('the own callsign in the callsign class keeps its own colour and ground', marks.ownColor === 'rgb(255, 212, 121)' && marks.ownGround !== marks.before.ground, JSON.stringify(marks));

  // a click copies the callsign
  await page.click('#decoded-text .k-call');
  const clip = await page.evaluate(() => window.__clip);
  check('a click on SP9ABC writes it to the clipboard', clip.length === 1 && clip[0] === 'SP9ABC', JSON.stringify(clip));
  await page.waitForFunction(() => document.getElementById('status-state').textContent.includes('SP9ABC'), null, { timeout: 2000 }).catch(() => {});
  check('"skopiowano SP9ABC" is shown', (await page.textContent('#status-state')) === 'skopiowano SP9ABC', await page.textContent('#status-state'));
  await page.click('#decoded-text .k-proc');
  check('a click on a procedural word copies nothing', (await page.evaluate(() => window.__clip.length)) === 1);
  // a refused write does not break the page
  await page.evaluate(() => (window.__clipFail = true));
  await page.click('#decoded-text .k-call');
  await page.waitForTimeout(200);
  check('a refused clipboard write is handled', page.errors.length === 0, page.errors.join(' | '));

  // words of a revision: the replaced characters get the kind again
  await page.click('#clear-btn');
  await page.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
  const rev = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    const row = tr.rows[0];
    const raw = row.chars.map((c) => c.raw).join('');
    const t0 = row.chars[0].time;
    const t1 = row.chars.at(-1).time;
    const ctx = raw.replace('SP9ABC', 'SP9A8C');
    tr.applyRevision({ channel: row.channel, t_start: t0, t_end: t1, raw, ctx, alternatives: [] }, 'x');
    const times = row.chars.map((c) => c.time);
    const i = ctx.indexOf('SP9A8C');
    const w = { channel: row.channel, t_start: times[i], t_end: times[i + 5], text: 'SP9A8C', kind: 'call' };
    tr.applyWords([w], 'tip');
    return [...row.body.querySelectorAll('[data-call]')].map((s) => s.dataset.call);
  });
  check('after a revision the words event colours the revised callsign', rev.length === 6 && rev.every((c) => c === 'SP9A8C'), JSON.stringify(rev));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));

  // the screenshot: the contest scene with its callsigns
  const shot = await t.open({ width: 1200, height: 700 });
  await setMode(shot, 'fixed');
  await shot.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  await shot.waitForTimeout(300);
  await shot.shot('t183-words.png');
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
