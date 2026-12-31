// FUNC8.5: a stopped waterfall knows where the radio was. Sound of a station at 900 Hz with a radio on 7030.00, the knob turned on the way; the stopped picture
// keeps the frequencies of that time, and a click or "Tune radio here" on it finds the station again. usage: node tools/web/test-wf-back-rig.mjs
import net from 'node:net';
import { start } from './harness.mjs';
import { openSettings, closeSettings, choose } from './ui.mjs';

const radio = { freq: 7030000, mode: 'CW', ptt: '0', sets: [] };
const rigctld = net.createServer((c) => {
  let buf = '';
  c.on('data', (d) => {
    buf += d;
    let i;
    while ((i = buf.indexOf('\n')) >= 0) {
      const cmd = buf.slice(0, i);
      buf = buf.slice(i + 1);
      if (cmd === 'f') c.write(`${radio.freq}\n`);
      else if (cmd === 'm') c.write(`${radio.mode}\n500\n`);
      else if (cmd === 't') c.write(`${radio.ptt}\n`);
      else if (cmd.startsWith('F ')) {
        radio.sets.push(Number(cmd.slice(2)));
        radio.freq = Number(cmd.slice(2));
        c.write('RPRT 0\n');
      } else c.write('RPRT -1\n');
    }
  });
  c.on('error', () => {});
});
await new Promise((r) => rigctld.listen(0, '127.0.0.1', r));

const t = await start('wf-back-rig', { rig: `rigctld://127.0.0.1:${rigctld.address().port}` });
const { check } = t;
const drawn = (page) => page.evaluate(() => new Promise((ok) => requestAnimationFrame(() => requestAnimationFrame(ok))));

/** A page with the radio `mode` on 7030.00: 80 s of a station at 900 Hz, the knob goes to `to` after 60 s (the station moves in the audio with it); then stopped and back to 48 s. */
async function scene(mode, to, { rig = true } = {}) {
  Object.assign(radio, { freq: 7030000, mode, ptt: '0', sets: [] });
  const page = await t.open({ width: 1200, height: 800, storage: { wfspan: 'wide', ws: 'ragchew', wfspeed: 8, wfspeedv: 8, rig_axis: '1', rig_tune: '1' } });
  if (rig) {
    await openSettings(page, 'rig');
    await choose(page, '#rig-source', 'bridge');
    await closeSettings(page);
    await page.waitForFunction(() => document.getElementById('status-rig').textContent.includes('7030.0'), null, { timeout: 10000 });
  }
  const moved = 900 + (7030000 - to) * (mode === 'CWR' ? -1 : 1);
  await page.evaluate((moved) => {
    let s = 7;
    const noise = () => ((s = (s * 48271) % 2147483647) / 2147483647) * 2 - 1;
    const x = Float32Array.from({ length: 48000 * 80 }, (_, i) => {
      const at = i / 48000;
      const hz = at < 62 || !(moved > 0 && moved < 4000) ? 900 : moved;
      return (at % 1 < 0.5 ? 0.1 : 0) * Math.sin(2 * Math.PI * hz * at) + 0.002 * noise();
    });
    window.__run = window.__cwTest.feedPcm(x, 48000, { pace: 8, config: { mode: 'fixed', freq_hz: 1500 } }).then(() => {});
  }, moved);
  await page.waitForFunction(() => window.__cw.wf.log.seq >= 488, null, { timeout: 60000 });
  if (to !== radio.freq) {
    radio.freq = to;
    await page.waitForFunction((to) => document.getElementById('status-rig').textContent.includes((to / 1000).toFixed(1)), to, { timeout: 10000 });
  }
  await page.evaluate(() => window.__run);
  await page.evaluate(() => {
    const { wf } = window.__cw;
    wf.backStop();
    wf.backStep(1);
    wf.backStep(1);
  });
  await page.waitForFunction(() => window.__cw.wf.past.history.blank.subarray(0, window.__cw.wf.past.history.rows).every((b) => b === 0), null, { timeout: 10000 });
  await drawn(page);
  return page;
}
/** Where the tone `hz` stands on the picture (vertical). */
const place = (page, hz) =>
  page.evaluate((hz) => {
    const { wf } = window.__cw;
    const r = document.getElementById('waterfall').getBoundingClientRect();
    const { l, r: right, t, b } = wf.picBox;
    const view = wf.shownView();
    return { x: r.x + l + ((hz - view[0]) / (view[1] - view[0])) * (right - l), y: r.y + (t + b) / 2 };
  }, hz);
const read = (page) =>
  page.evaluate(() => {
    const { wf } = window.__cw;
    return {
      past: wf.past?.end ?? null,
      freq: Number(document.getElementById('freq-input').value),
      labels: window.__cwTest.axisLabels(),
      plate: wf.past ? wf.pastPlate : null,
      line: wf.seenMarkers().filter((m) => m.target).length,
      status: document.getElementById('status').textContent,
    };
  });
const khz = (labels) => labels.map((l) => Number(String(l).replace(',', '.')));

try {
  for (const [mode, to] of [['CW', 7030200], ['CWR', 7029800]]) {
    const page = await scene(mode, to);
    const s = await read(page);
    const sign = mode === 'CWR' ? -1 : 1;
    const audio = await page.evaluate(() => window.__cw.wf.ticks().map((x) => x.hz));
    const want = audio.map((hz) => 7030 + (sign * (hz - 600)) / 1000);
    check(`${mode}: the axis of the stopped picture is that of the radio of that time`, khz(s.labels).every((v, i) => Math.abs(v - want[i]) < 0.06), JSON.stringify([s.labels, want]));
    check(`${mode}: no line of the tuned tone where it does not belong; the mark says where the radio was`, s.line === 0 && /wtedy 7030[.,]0 kHz$/.test(s.plate.sentence) && /wtedy/.test(s.plate.text), JSON.stringify(s.plate));
    const tuned = await page.evaluate(async () => {
      const { wf } = window.__cw;
      const { band, markers, tones } = wf;
      wf.setMarkers([{ hz: 1500, label: 'M 1500 Hz', rtty: true }], { from: 1400, to: 1600 });
      wf.tones = [1500, 1670];
      const seen = { band: wf.bandSeen(), lines: wf.seenMarkers().length };
      wf.tones = tones;
      wf.setMarkers(markers, band);
      return seen;
    });
    check(`${mode}: neither the lit band of the tuning nor the tones of RTTY stand on it`, !tuned.band && tuned.lines === 0, JSON.stringify(tuned));
    const p = await place(page, 900);
    await page.mouse.click(p.x, p.y);
    await page.waitForFunction(() => !window.__cw.wf.stopped && Number(document.getElementById('freq-input').value) !== 600, null, { timeout: 10000 }).catch(() => {});
    const after = await read(page);
    check(`${mode}: a click on the old trace listens to where the station is now, and the live picture is back`, after.past === null && Math.abs(after.freq - 700) <= 10, JSON.stringify([after.past, after.freq]));
    await page.context().close();
  }

  for (const [to, far] of [[7030200, false], [7033000, true]]) {
    const page = await scene('CW', to);
    const p = await place(page, 900);
    if (far) {
      const was = (await read(page)).freq;
      await page.mouse.click(p.x, p.y);
      await drawn(page);
      const s = await read(page);
      check('the station is out of the audio now: a click changes no tuning and says so', s.freq === was && /200/s?.test(s.status) && radio.sets.length === 0, JSON.stringify(s.status));
      await page.evaluate(() => {
        const { wf } = window.__cw;
        wf.backStop();
        wf.backStep(1);
        wf.backStep(1);
      });
      await drawn(page);
    }
    await page.mouse.click(p.x, p.y, { button: 'right' });
    await page.click('#wf-menu-tune');
    for (let i = 0; i < 100 && radio.sets.length === 0; i++) await page.waitForTimeout(100);
    check(`"Tune radio here" goes to the station that was seen (${far ? '3 kHz' : '200 Hz'} away)`, radio.sets.length === 1 && Math.abs(radio.sets[0] - 7030300) <= 20, JSON.stringify(radio.sets));
    check('and the live picture is back', (await read(page)).past === null);
    await page.context().close();
  }

  // a refusal of the rules leaves the stopped picture
  {
    const page = await scene('CW', 7030200);
    radio.ptt = '1';
    await page.waitForFunction(() => document.getElementById('status-rig').textContent.includes('·'), null, { timeout: 10000 });
    const was = (await read(page)).past;
    const p = await place(page, 900);
    await page.mouse.click(p.x, p.y, { button: 'right' });
    await page.click('#wf-menu-tune');
    await page.waitForTimeout(500);
    check('a tuning refused (transmitting) leaves the stopped picture', (await read(page)).past === was && radio.sets.length === 0, JSON.stringify(radio.sets));
    // and the radio back where it was: nothing to say
    Object.assign(radio, { ptt: '0', freq: 7030000 });
    await page.waitForFunction(() => document.getElementById('status-rig').textContent.includes('7030.0'), null, { timeout: 10000 });
    await drawn(page);
    const s = await read(page);
    check('the radio back where it was: the mark as without it, the line is there', s.line === 1 && !/wtedy/.test(s.plate.sentence), JSON.stringify(s.plate));
    await page.context().close();
  }

  // without a radio nothing changes
  {
    const page = await scene('CW', 7030000, { rig: false });
    const same = await page.evaluate(() => [200, 901.25, 3999].every((hz) => window.__cw.wf.toneNow(hz) === hz) && window.__cw.wf.dialMoved() === null);
    const s = await read(page);
    check('without a radio: the audio axis, no words about it, every tone as it is', same && s.labels.every((l) => !String(l).includes('7030')) && s.line === 1 && !/wtedy/.test(s.plate.sentence), JSON.stringify(s));
    await page.context().close();
  }

  // the log: 10,000 changes leave at most 4096 entries, and `at` is right for every row that is kept
  {
    const { DialLog, DIAL_MAX, LOG } = await import('../../web/waterfall-back.js');
    const reading = (hz) => ({ state: { freq_hz: hz, mode: 'CW' }, conv: { display: 'signal', pitchHz: 600 } });
    const log = new DialLog();
    const all = [];
    let row = 100;
    let most = 0;
    for (let i = 0; i < 10000; i++) {
      row += 1 + (i % 3);
      log.note(row, reading(7e6 + i));
      log.note(row + 1, reading(7e6 + i));
      all.push([row, 7e6 + i]);
      most = Math.max(most, log.entries.length);
    }
    let bad = 0;
    for (let back = 0; back < 4000; back++) {
      const want = all.findLast((e) => e[0] <= row - back)?.[1];
      if (log.at(row - back)?.state.freq_hz !== want) bad++;
    }
    const few = new DialLog();
    for (const [r, hz] of [[1, 1e6], [2, 2e6], [3 + LOG, 3e6]]) few.note(r, reading(hz));
    check('the log of the radio keeps at most 4096 entries, drops what is older than the kept sound, and answers for every row', most <= DIAL_MAX && bad === 0 && few.entries.length === 2 && few.at(3).state.freq_hz === 2e6 && few.at(0).state.freq_hz === 2e6, JSON.stringify({ most, bad, few: few.entries.length }));
  }
} catch (e) {
  check('the test ran to its end', false, String(e.message ?? e));
}
rigctld.close();
await t.finish();
