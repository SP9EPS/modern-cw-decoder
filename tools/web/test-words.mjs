// T18.3: colours of finished words (kind from the decoder), callsign click copies to the clipboard.
// usage: node tools/web/test-words.mjs (after tools/web/build.sh)
import fs from 'node:fs';
import path from 'node:path';
import { start, root } from './harness.mjs';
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
  await page.context().close();

  // T67.7: the words of a text revised in parts. The events are the ones the library makes (`testdata/ui/words-sequences.json`, written by a test of
  // cw-web); after EVERY event the whole page is checked: each word that looks like a callsign and has ended is drawn as one, and a click on any letter of it
  // copies exactly the word that is shown; no letter carries the click text of another word.
  const pg = await t.open({ width: 1200, height: 700, init: CLIPBOARD });
  const seqs = JSON.parse(fs.readFileSync(path.join(root, 'testdata/ui/words-sequences.json'), 'utf8'));
  check('the sequences are there', Object.keys(seqs).length >= 9);
  const audit = () =>
    pg.evaluate(async () => {
      const tr = window.__cw.transcript;
      const bad = [];
      const looksCall = (w) => /^[A-Z]{1,2}\d[A-Z]{1,3}$/.test(w) && !/[?]/.test(w);
      const newest = new Map();
      for (const row of tr.rows) newest.set(row.channel, row);
      for (const row of tr.rows) {
        // the words of the row: runs of characters between spaces (a prosign is one character)
        const runs = [];
        let cur = [];
        for (const c of row.chars) {
          if (c.raw === ' ') {
            if (cur.length) runs.push(cur);
            cur = [];
          } else cur.push(c);
        }
        if (cur.length) runs.push(cur);
        for (const cs of runs) {
          const w = cs.map((c) => c.raw).join('');
          const n = cs.length;
          // the word still being sent (last of the newest row, no space after it) has no look yet
          const open = row.chars.indexOf(cs[0]) + n === row.chars.length && newest.get(row.channel) === row && !row.closed && !row.channelClosed;
          const classes = cs.map((c) => c.span.classList.contains('k-call'));
          const clicks = cs.map((c) => c.span.dataset.call ?? '');
          if (clicks.some((c) => c !== '' && c !== w)) bad.push(`${w}: a letter has the click text ${[...new Set(clicks)].join(',')}`);
          if (classes.some((x) => x) && !classes.every((x) => x)) bad.push(`${w}: only some letters are drawn as a callsign`);
          if (cs.some((c) => tr.shownWord(c.span) !== w)) bad.push(`${w}: the shown word of a letter is ${tr.shownWord(cs[0].span)}`);
          if (looksCall(w) && !open) {
            if (!classes.every((x) => x)) bad.push(`${w}: not drawn as a callsign`);
            if (!clicks.every((c) => c === w)) bad.push(`${w}: the click text is ${[...new Set(clicks)].join(',')}`);
            window.__clip.length = 0;
            cs[0].span.dispatchEvent(new MouseEvent('click', { bubbles: true }));
            await new Promise((r) => setTimeout(r, 20));
            if (window.__clip.at(-1) !== w) bad.push(`${w}: a click copied ${window.__clip.at(-1)}`);
          }
        }
      }
      return bad;
    });
  for (const [name, steps] of Object.entries(seqs)) {
    await pg.click('#clear-btn');
    await pg.evaluate(() => window.__cw.transcript.beginSession?.());
    const problems = [];
    for (const [k, e] of steps.entries()) {
      await pg.evaluate((e) => {
        const tr = window.__cw.transcript;
        if (e.op === 'clear') window.__taken = tr.clear();
        else if (e.op === 'undo') tr.restore(window.__taken);
        else window.__cwTest.inject([e]);
      }, e);
      // between a revision (or a space) and the `words` event that follows it the page is in the middle of the library's answer
      if (steps[k + 1]?.type === 'words') continue;
      for (const b of await audit()) problems.push(`#${k} ${e.type ?? e.op}: ${b}`);
    }
    check(`${name}: after every event every word is as shown and a click copies it`, problems.length === 0, problems.slice(0, 6).join(' | '));
  }
  // the end state of some of them
  const final = (name) =>
    pg.evaluate(async (steps) => {
      await window.__cw.transcript.clear();
      for (const e of steps) {
        if (e.op === 'clear') window.__taken = window.__cw.transcript.clear();
        else if (e.op === 'undo') window.__cw.transcript.restore(window.__taken);
        else window.__cwTest.inject([e]);
      }
      return window.__cw.transcript.rows.map((r) => ({ text: r.chars.map((c) => c.raw).join(''), sender: r.sender.textContent, calls: [...new Set([...r.body.querySelectorAll('[data-call]')].map((s) => s.dataset.call))] }));
    }, seqs[name]);
  let rowsOf = await final('cut_forward');
  check('a word cut by the border of two parts is one callsign', rowsOf.length === 1 && rowsOf[0].text === 'CQ DE SP9ABC K ' && rowsOf[0].calls.join() === 'SP9ABC', JSON.stringify(rowsOf));
  rowsOf = await final('sender_older_paragraph');
  check('the label of the older paragraph follows the corrected text', rowsOf.length === 2 && rowsOf[0].sender === 'DL1ABC', JSON.stringify(rowsOf));
  rowsOf = await final('clear_mid');
  check('after Clear in the middle of a transmission the revision is refused and nothing wrong is copied', rowsOf.length === 1 && rowsOf[0].text === 'C K ' && rowsOf[0].calls.length === 0, JSON.stringify(rowsOf));
  rowsOf = await final('second');
  check('the second opinion takes the text of a paragraph away and corrects the word of the next', rowsOf.length === 2 && rowsOf[0].text === '' && rowsOf[1].text === 'CQ DE SP9ABC' && rowsOf[1].calls.join() === 'SP9ABC', JSON.stringify(rowsOf));
  rowsOf = await final('gone_between');
  check('a text that is taken away between two letters leaves two words', rowsOf.length === 1 && rowsOf[0].text === 'CQ DE SP9ABC K R ' && rowsOf[0].calls.join() === 'SP9ABC', JSON.stringify(rowsOf));
  rowsOf = await final('gone_before');
  check('... also when the second one comes after it', rowsOf.length === 1 && rowsOf[0].text === 'CQ DE SP9ABC DL1ABC K ' && rowsOf[0].calls.join() === 'SP9ABC,DL1ABC', JSON.stringify(rowsOf));
  check('no page errors in the sequences', pg.errors.length === 0, pg.errors.join(' | '));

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
