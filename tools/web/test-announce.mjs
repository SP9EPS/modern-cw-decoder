// What a screen reader is told of the text (T67.38p): in Contest the overs of a busy frequency stand in one paragraph that stays open for minutes; every
// finished over is told, no single letter, everything once, and two announcements are some seconds apart.
// usage: node tools/web/test-announce.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('announce');
const { check } = t;
try {
  const p = await t.open({ width: 1366, height: 768, lang: 'en', storage: { ws: 'contest' } });
  // two minutes of a run without a pause longer than 1.5 s, one letter every 0.25 s; the clock of the page goes with the stream
  const run = async (overs) =>
    p.evaluate(async (texts) => {
      const transcript = window.__cw.transcript;
      transcript.beginSession();
      const region = document.getElementById('transcript-announce');
      region.replaceChildren();
      const said = [];
      const real = window.setTimeout;
      const due = [];
      window.setTimeout = (f, ms) => (ms === 5000 ? due.push([now + ms / 1000, f]) : real(f, ms));
      let now = 0;
      const seen = new MutationObserver(() => {});
      seen.observe(region, { childList: true });
      const look = () => { for (const m of seen.takeRecords()) for (const n of m.addedNodes) said.push([Math.round(now * 100) / 100, n.textContent.trim()]); };
      const tick = () => {
        transcript.setNow(now);
        while (due.length > 0 && due[0][0] <= now) due.shift()[1]();
        look();
      };
      for (const text of texts) {
        for (const ch of `${text} `) {
          now += 0.25;
          window.__cwTest.inject([{ type: 'char', channel: 0, time_s: now, text: ch, conf: 0.95, alt: null, alt_prob: 0 }]);
          tick();
        }
        now += 1;
        tick();
      }
      const open = transcript.rows.filter((r) => r.session === transcript.session).length;
      transcript.closeAll();
      for (let i = 0; i < 30; i++) { now += 0.5; tick(); }
      window.setTimeout = real;
      seen.disconnect();
      return { said, open, now };
    }, overs);
  const squeeze = (s) => s.replace(/[\s.]+/g, ' ').trim();

  const qso = ['CQ TEST DL1ABC TEST', 'OK1ABC', 'OK1ABC 5NN 14', 'R 5NN 15', 'TU DL1ABC TEST', 'S52AB', 'S52AB 5NN 14', '5NN 28', 'TU DL1ABC TEST'];
  const overs = [...qso, ...qso, ...qso];
  const busy = await run(overs);
  const heard = busy.said.map((x) => x[1]).join(' ');
  check('the overs stand in one paragraph (the case of the review)', busy.open === 1, `${busy.open}`);
  check('the first text is told within 10 s', busy.said.length > 0 && busy.said[0][0] <= 10, JSON.stringify(busy.said[0]));
  const gaps = busy.said.slice(1).map((x, i) => x[0] - busy.said[i][0]);
  check('two announcements are at least 5 s and at most 25 s apart', Math.min(...gaps) >= 5 - 1e-6 && Math.max(...gaps) <= 25, gaps.map((g) => g.toFixed(1)).join(' '));
  check('every word is told once, in its order', squeeze(heard) === squeeze(overs.join(' ')), `${squeeze(heard).length} of ${squeeze(overs.join(' ')).length} signs`);
  check('no word is cut', busy.said.every((x) => squeeze(x[1]).split(' ').every((w) => overs.join(' ').split(' ').includes(w))), busy.said.slice(0, 5).map((x) => x[1]).join(' | '));

  // a text without a word that ends an over is told all the same
  const long = await run(['5NN 14 '.repeat(12).trim()]);
  check('a text without an end is told in parts too', long.said.length >= 2 && long.said[0][0] <= 20, JSON.stringify(long.said.map((x) => x[0])));

  // a correction after the announcement: what was told is not told again
  const again = await p.evaluate(() => {
    const transcript = window.__cw.transcript;
    transcript.beginSession();
    const told = [];
    const keep = transcript.onRowDone;
    transcript.onRowDone = (text) => told.push(text);
    let now = 1000;
    const send = (text) => { for (const ch of text) { now += 0.25; window.__cwTest.inject([{ type: 'char', channel: 0, time_s: now, text: ch, conf: 0.95, alt: null, alt_prob: 0 }]); } };
    send('TU DL1ABC TEST ');
    const end = now;
    send('S52AB 5NN 14 ');
    transcript.setNow(now + 0.1);
    const before = told.length;
    window.__cwTest.inject([{ type: 'revision', channel: 0, t_start: 1000.75, t_end: 1002.25, raw: ' DL1ABC', ctx: ' DL1ABCD' }]);
    transcript.setNow(now + 0.2);
    transcript.closeAll();
    transcript.onRowDone = keep;
    return { told, before };
  });
  check('a correction of a told text is not told again, the rest is told when the row ends', again.before === 1 && again.told.join('|') === 'TU DL1ABC TEST|S52AB 5NN 14', JSON.stringify(again));

  // the correction of a word that was not told yet, in a row whose text before it was told: a letter or a whole callsign put in is told with its word
  const insert = (first, second, revision, tail) => p.evaluate(([first, second, [raw, ctx], tail]) => {
    const transcript = window.__cw.transcript;
    transcript.beginSession();
    const told = [];
    const keep = transcript.onRowDone;
    transcript.onRowDone = (text) => told.push(text);
    let now = 2000;
    const send = (text) => { for (const ch of text) { now += 0.25; window.__cwTest.inject([{ type: 'char', channel: 0, time_s: now, text: ch, conf: 0.95, alt: null, alt_prob: 0 }]); } };
    send(first);
    transcript.setNow(now + 2.9);
    transcript.setNow(now + 2.95); // (the pause is just shorter than the one that ends a paragraph)
    now += 2.8;
    send(second);
    transcript.tellFinished(transcript.last.get(0));
    const before = told.length;
    const row = transcript.last.get(0);
    const at = row.chars.map((c) => c.raw).join('').indexOf(raw);
    const ok = transcript.applyRevision({ type: 'revision', channel: 0, t_start: row.chars[at].time, t_end: row.chars[at + raw.length - 1].time, raw, ctx });
    send(tail);
    transcript.closeAll();
    transcript.onRowDone = keep;
    return { ok, before, told };
  }, [first, second, revision, tail]);
  const letter = await insert('TU ', 'L1ABC TEST', ['TU L1ABC', 'TU DL1ABC'], '');
  check('a letter put in before an untold word is told with it', letter.ok && letter.before === 1 && letter.told.join('|') === 'TU|DL1ABC TEST', JSON.stringify(letter));
  const call = await insert('TU ', 'TEST', ['TU TEST', 'TU DL1ABC TEST'], '');
  check('a callsign put in is told', call.ok && call.before === 1 && call.told.join('|') === 'TU|DL1ABC TEST', JSON.stringify(call));
  const between = await insert('R 5NN TU ', 'S52AB', ['5NN TU', '5NN 15 TU'], '');
  check('a number put in between told words is told apart from the next word', between.ok && between.told.join('|') === 'R 5NN TU|15 S52AB', JSON.stringify(between));

  // the area "Learn" hides the text until it is time (the mask, the blind mode, the quiz): the reader is told nothing there
  const say = (ws, text) => p.evaluate(([w, x]) => { document.getElementById(`ws-${w}-btn`).click(); window.__cw.transcript.onRowDone(x); }, [ws, text]);
  await p.evaluate(() => document.getElementById('transcript-announce').replaceChildren());
  await say('learn', 'OK1ABC');
  await say('contest', 'S52AB');
  const region = p.locator('#transcript-announce');
  await p.waitForFunction(() => document.getElementById('transcript-announce').textContent.includes('S52AB'), null, { timeout: 15000 });
  const heardThere = (await region.textContent()).trim();
  check('in "Learn" nothing is told, in Contest again', !heardThere.includes('OK1ABC'), heardThere);
  await p.close();
} catch (err) {
  check('test ran to the end', false, err.message.split('\n')[0]);
}
await t.finish();
