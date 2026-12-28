// T18.8: the session journal (event log of SPEC §12.5) as a file to download: the same characters as
// the text, header, anchors, alarms and marks; no audio. usage: node tools/web/test-journal.mjs
import fs from 'node:fs';
import { start } from './harness.mjs';
import { setMode, withSettings, openSettings, closeSettings } from './ui.mjs';

const t = await start('journal', { fakeAudio: true });
const { check } = t;
const download = async (page) => {
  await openSettings(page, 'session');
  const [dl] = await Promise.all([page.waitForEvent('download', { timeout: 10000 }), page.click('#journal-btn')]);
  await closeSettings(page);
  const path = await dl.path();
  return { name: dl.suggestedFilename(), lines: fs.readFileSync(path, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)) };
};
try {
  const page = await t.open({ width: 1200, height: 700 });
  await setMode(page, 'fixed');

  // nothing yet: a message, no file
  await withSettings(page, 'session', () => page.click('#journal-btn'));
  await page.waitForTimeout(300);
  check('without a session there is nothing to download', (await page.textContent('#status-state')).includes('brak dziennika'), await page.textContent('#status-state'));

  // a decoded clip with the own callsign
  await withSettings(page, 'mycall', async () => {
    await page.fill('#my-call-input', 'SP9XYZ');
    await page.dispatchEvent('#my-call-input', 'change');
  });
  await page.waitForFunction(() => window.__cw.myCall === 'SP9XYZ');
  await page.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  const text = await page.evaluate(() => window.__cwTest.text().replace(/\n/g, ' '));
  const j = await download(page);
  check('the file is named by the UTC time: YYYYMMDD-HHMMSS.events.jsonl', /^\d{8}-\d{6}\.events\.jsonl$/.test(j.name), j.name);
  check('the first line is the header of format version 1', j.lines[0].ev === 'header' && j.lines[0].version === 1 && j.lines[0].source === 'live' && j.lines[0].mode === 'fixed' && j.lines[0].decoder === 'neural', JSON.stringify(j.lines[0]));
  check('the second line is the anchor of stream time 0', j.lines[1].ev === 'anchor' && j.lines[1].t_stream === 0 && /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/.test(j.lines[1].utc), JSON.stringify(j.lines[1]));
  // the page shows a character below confidence 0.3 as "?" (the journal keeps what was decoded)
  const chars = j.lines.filter((l) => l.ev === 'char').map((l) => (l.c !== ' ' && l.conf < 0.3 ? '?' : l.c)).join('');
  const shown = text.replace(/\s+/g, ' ').trim();
  check('the characters of the journal are the characters on the page', chars.replace(/\s+/g, ' ').trim() === shown && chars.includes('SP9XYZ'), `${chars.slice(0, 80)} | ${shown.slice(0, 80)}`);
  check('the journal has the alarms of the own callsign', j.lines.some((l) => l.ev === 'mycall' && l.kind === 'exact' && l.heard === 'SP9XYZ'));
  check('the journal has the callsigns found', j.lines.some((l) => l.ev === 'call'));
  check('no audio in the journal', !j.lines.some((l) => 'samples' in l || 'audio' in l));

  // the page shows a full journal (a really full one is at the end)
  await page.evaluate(() => window.__cw.worker.dispatchEvent(new MessageEvent('message', { data: { type: 'journalfull', size: 60 * 1048576 } })));
  await page.waitForTimeout(300);
  await page.shot('t188-journal.png');
  await page.evaluate(() => {
    document.getElementById('warning-banner').hidden = true;
  });

  // a mark made with Ctrl+B while the fake microphone runs
  await page.click('#clear-btn');
  await page.keyboard.press('Control+Shift+Enter');
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  await page.waitForTimeout(1500);
  await page.keyboard.press('Control+b');
  await page.waitForTimeout(300);
  const running = await download(page);
  check('the journal of a running session has the mark', running.lines.some((l) => l.ev === 'mark' && l.kind === 'bad'), JSON.stringify(running.lines.filter((l) => l.ev === 'mark')));
  await page.keyboard.press('Control+Shift+Enter');
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
  const after = await download(page);
  check('after stopping the journal of that session can still be downloaded', after.lines.some((l) => l.ev === 'mark') && after.lines[0].ev === 'header');
  const txt = await page.evaluate(() => window.__cw.transcript.plainText());
  check('the mark is also in the text file', txt.includes('⚑ źle zdekodowane'), JSON.stringify(txt));

  // the limit: the page says so (a really full one is at the end)
  await page.evaluate(() => window.__cw.worker.dispatchEvent(new MessageEvent('message', { data: { type: 'journalfull', size: 60 * 1048576 } })));
  await page.waitForTimeout(100);
  check('a full journal is shown on the page', (await page.isVisible('#warning-banner')) && (await page.textContent('#warning-banner')).includes('60 MB'), await page.textContent('#warning-banner'));
  // T67.35b: a journal that is really filled up, in the running decoder: 60 MB of whole lines, and the decoder goes on
  await page.click('#clear-btn');
  await page.keyboard.press('Control+Shift+Enter');
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  await page.evaluate(() => {
    document.getElementById('warning-banner').hidden = true;
    const text = 'x'.repeat(100_000);
    for (let i = 0; i < 700; i++) window.__cw.worker.postMessage({ type: 'mark', kind: 'note', text });
  });
  await page.waitForFunction(() => !document.getElementById('warning-banner').hidden, null, { timeout: 30000 }).catch(() => {});
  check('a journal of 60 MB says by itself that it is full', (await page.textContent('#warning-banner')).includes('60 MB'), await page.textContent('#warning-banner'));
  const t0 = await page.evaluate(() => window.__cw.stats.streamTime);
  await page.waitForTimeout(1500);
  const t1 = await page.evaluate(() => window.__cw.stats.streamTime);
  check('the decoder goes on with a full journal', t1 > t0, `${t0} ${t1}`);
  const full = await download(page);
  const notes = full.lines.filter((l) => l.ev === 'mark' && l.text.length === 100_000).length;
  check('the full journal is downloaded whole: about 60 MB, every line reads back', notes >= 620 && notes <= 630 && full.lines[0].ev === 'header', String(notes));
  await page.keyboard.press('Control+Shift+Enter');
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
  const stopped = await download(page);
  check('and also after Stop', stopped.lines.filter((l) => l.ev === 'mark').length === notes, String(stopped.lines.length));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
