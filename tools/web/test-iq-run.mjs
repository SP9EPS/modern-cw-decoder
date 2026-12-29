// T43.5: the decoding of an IQ file in the page, in a browser: Shift-drag chooses a stretch and a band, "Decode selection" scans and decodes
// them in the worker, the tracks are drawn in the picture, the text plays in the order of the file's time, the playback can go back, and
// Stop ends the run. The recording is synthetic (two keyed stations at 20 wpm), made here.
// usage: node tools/web/test-iq-run.mjs (after build.sh). Screenshots: WEB_SHOTS_DIR=docs/results/t435-shots node tools/web/test-iq-run.mjs
import { start } from './harness.mjs';

const MORSE = { A: '.-', B: '-...', C: '-.-.', D: '-..', E: '.', F: '..-.', G: '--.', H: '....', I: '..', J: '.---', K: '-.-', L: '.-..', M: '--', N: '-.', O: '---', P: '.--.', Q: '--.-', R: '.-.', S: '...', T: '-', U: '..-', V: '...-', W: '.--', X: '-..-', Y: '-.--', Z: '--..', 0: '-----', 1: '.----', 2: '..---', 3: '...--', 4: '....-', 5: '.....', 6: '-....', 7: '--...', 8: '---..', 9: '----.' };

/** The key states (1 = down) of `text` at `wpm`, as a list of [on, units]. */
function keying(text, wpm) {
  const out = [];
  for (const word of text.split(' ')) {
    for (const ch of word) {
      for (const el of MORSE[ch]) {
        out.push([1, el === '.' ? 1 : 3], [0, 1]);
      }
      out.push([0, 2]);
    }
    out.push([0, 4]);
  }
  return { out, unit: 1.2 / wpm };
}

/** A 96 kHz float IQ WAV of `seconds` with the stations `[text, offsetHz, startS]`, repeated every `gapS` s. */
function iqWav(seconds, stations) {
  const rate = 96000;
  const frames = rate * seconds;
  const wav = Buffer.alloc(44 + frames * 8);
  wav.write('RIFF', 0);
  wav.writeUInt32LE(36 + frames * 8, 4);
  wav.write('WAVEfmt ', 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(3, 20);
  wav.writeUInt16LE(2, 22);
  wav.writeUInt32LE(rate, 24);
  wav.writeUInt32LE(rate * 8, 28);
  wav.writeUInt16LE(8, 32);
  wav.writeUInt16LE(32, 34);
  wav.write('data', 36);
  wav.writeUInt32LE(frames * 8, 40);
  const key = new Float32Array(frames * stations.length);
  stations.forEach(([text, , startS], k) => {
    const { out, unit } = keying(text, 20);
    let t = startS;
    while (t < seconds - 1) {
      for (const [on, units] of out) {
        const a = Math.round(t * rate);
        const b = Math.min(frames, Math.round((t + units * unit) * rate));
        if (on) for (let i = a; i < b; i++) key[k * frames + i] = 1;
        t += units * unit;
      }
      t += 2;
    }
  });
  let seed = 4321;
  const noise = () => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return (seed / 4294967296 - 0.5) * 0.02;
  };
  const sm = stations.map(() => 0);
  for (let i = 0; i < frames; i++) {
    let re = noise();
    let im = noise();
    stations.forEach(([, off], k) => {
      sm[k] += (key[k * frames + i] - sm[k]) * 0.01; // a soft key: no clicks
      const ph = (2 * Math.PI * off * i) / rate;
      re += 0.15 * sm[k] * Math.cos(ph);
      im += 0.15 * sm[k] * Math.sin(ph);
    });
    wav.writeFloatLE(re, 44 + i * 8);
    wav.writeFloatLE(im, 48 + i * 8);
  }
  return wav;
}

const t = await start('iq-run');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 800 });
  const buffer = iqWav(30, [
    ['CQ CQ DE DL1ABC DL1ABC K', 12000, 1],
    ['CQ TEST DE OK1ABC OK1ABC', -18000, 3],
  ]);
  await page.setInputFiles('#open-wav-input', { name: '20261128T120000Z_7048000_linear.wav', mimeType: 'audio/wav', buffer });
  await page.waitForFunction(() => window.__cw.wide && window.__cw.wide.state === 'ready' && window.__cw.wide.grid, null, { timeout: 60000 });
  await page.waitForTimeout(800);
  const q = (fn, arg) => page.evaluate(fn, arg);
  // K1 of the review: the file is read in the "All" view for real (the select, the footer), not only on the button
  check('an open IQ file is in the All view for real', await q(() => document.getElementById('mode-select').value === 'multi' && /Wiele/.test(document.getElementById('status-mode').textContent) && document.getElementById('mode-many-btn').getAttribute('aria-pressed') === 'true'));
  check('the row of the run stands under the picture, Decode is ready', await q(() => !document.getElementById('iq-run-decode').disabled && document.getElementById('iq-run-stop').hidden && document.getElementById('iq-run-play').disabled));

  // Shift-drag chooses a stretch and a band
  const box = await page.locator('#wide-canvas').boundingBox();
  const x0 = box.x + box.width * 0.2;
  const y0 = box.y + box.height * 0.2;
  await page.keyboard.down('Shift');
  await page.mouse.move(x0, y0);
  await page.mouse.down();
  await page.mouse.move(x0 + box.width * 0.4, y0 + box.height * 0.4, { steps: 6 });
  await page.mouse.up();
  await page.keyboard.up('Shift');
  const sel = await q(() => ({ sel: window.__cw.wide.sel, band: window.__cw.iqBand, from: document.getElementById('iq-run-from').value, to: document.getElementById('iq-run-to').value }));
  check('Shift-drag chooses a stretch and a band, the fields name the stretch', sel.sel && sel.band && /^\d+:\d\d$/.test(sel.from) && /^\d+:\d\d$/.test(sel.to), JSON.stringify(sel));
  check('the band of the choice stands in the row, with its cross', await q(() => !document.getElementById('iq-run-band').hidden && /\d+([.,]\d+)?\u2013\d+([.,]\d+)? kHz/.test(document.getElementById('iq-run-band-text').textContent)), await q(() => document.getElementById('iq-run-band-text').textContent));
  await page.mouse.dblclick(box.x + box.width * 0.4, box.y + box.height * 0.4);
  const kept = await q(() => ({ sel: window.__cw.wide.sel !== null, band: window.__cw.iqBand !== null }));
  check('a double click does one thing (the whole file): the choice stays', kept.sel && kept.band, JSON.stringify(kept));
  await page.click('#iq-run-band-clear');
  const cleared = await q(() => ({ sel: window.__cw.wide.sel, band: window.__cw.iqBand, from: document.getElementById('iq-run-from').value }));
  check('the cross takes the choice back', cleared.sel === null && cleared.band === null && cleared.from === '', JSON.stringify(cleared));
  await page.fill('#iq-run-from', '1:xx');
  check('a bad time is marked', (await page.getAttribute('#iq-run-from', 'aria-invalid')) === 'true');
  await page.fill('#iq-run-from', '');

  // the run
  await page.selectOption('#iq-run-speed', '1000000');
  await page.click('#iq-run-decode');
  await page.waitForFunction(() => window.__cw.state === 'running' && window.__cw.iqRun, null, { timeout: 30000 });
  check('the run is the running state, the picture stays', await q(() => !document.getElementById('wide-panel').hidden && !document.getElementById('iq-run-stop').hidden && document.getElementById('iq-run-decode').hidden));
  check('no context for an IQ file: the switch is inactive with the reason', await q(() => document.getElementById('context-check').disabled && document.getElementById('context-check').title.length > 10));
  check('"Revise as it goes" is greyed out for an IQ file too, with its own reason (T48.5b), and is not in force', await q(() => document.getElementById('rolling-check').disabled && document.getElementById('rolling-note').textContent === 'nie działa przy dekodowaniu pliku IQ' && !document.getElementById('rolling-note').hidden && window.__cw.transcript.rollingActive === false));
  // the playback starts with the button (as in the program)
  await page.waitForFunction(() => window.__cw.iqRun.pos && window.__cw.iqRun.pos.start !== null, null, { timeout: 120000 });
  check('nothing plays before Play', await q(() => !window.__cw.iqRun.playing && /^\u25b6/.test(document.getElementById('iq-run-play').textContent)));
  await page.click('#iq-run-play');
  await page.waitForFunction(() => /^\u23f8/.test(document.getElementById('iq-run-play').textContent) || window.__cw.iqRun.pos.finished, null, { timeout: 20000 });
  check('Play gives the pause button', true);
  await page.waitForFunction(() => window.__cw.iqRun && window.__cw.iqRun.state && window.__cw.iqRun.state.phase === 'done', null, { timeout: 240000 });
  const done = await q(() => ({ status: document.getElementById('iq-run-status').textContent, tracks: window.__cw.wide.tracks.map((x) => Math.round(x.bb_hz)) }));
  check('the status says how many tracks were decoded', /Zdekodowano torów: [1-9]/.test(done.status), done.status);
  check('the run is done: Decode is offered again, without Stop', await q(() => !document.getElementById('iq-run-decode').hidden && !document.getElementById('iq-run-decode').disabled && document.getElementById('iq-run-stop').hidden));
  check('the tracks of both stations are in the picture', done.tracks.some((f) => Math.abs(f - 12000) < 300) && done.tracks.some((f) => Math.abs(f + 18000) < 300), JSON.stringify(done.tracks));
  await page.waitForFunction(() => /DL1ABC/.test(window.__cwTest.text()) && /OK1ABC/.test(window.__cwTest.text()), null, { timeout: 120000 });
  check('the text of both stations is in the transcript', true);
  // K2 of the review: the lines carry the UTC of the file (it began at 12:00:00), not the clock of the wall
  check('the lines of the text carry the time of the file', await q(() => [...document.querySelectorAll('#decoded-text .row .time')].some((el) => /^12:00:\d\d$/.test(el.textContent))), await q(() => [...document.querySelectorAll('#decoded-text .row .time')].map((el) => el.textContent).join(' ')));
  await page.waitForFunction(() => window.__cw.iqRun.pos && window.__cw.iqRun.pos.finished, null, { timeout: 120000 });
  check('the playback ends and the button offers Play again', (await page.textContent('#iq-run-play')) === '\u25b6 Odtwarzaj');
  await page.shot('iq-run-pl.png');

  // Space pauses and plays, as the button does (at 1x the playback does not end by itself in the meantime)
  await page.selectOption('#iq-run-speed', '1');
  await page.click('#iq-run-play');
  await page.waitForFunction(() => window.__cw.iqRun.playing && !window.__cw.iqRun.pos.finished, null, { timeout: 20000 });
  await page.keyboard.press('Space');
  await page.waitForFunction(() => !window.__cw.iqRun.playing, null, { timeout: 5000 });
  check('Space pauses the playback', true);
  await page.keyboard.press('Space');
  await page.waitForFunction(() => window.__cw.iqRun.playing, null, { timeout: 5000 });
  check('Space plays again', true);

  // back to the cursor at the start: the text is made again, from the beginning
  await q(() => {
    window.__cw.wide.cursor = 0;
  });
  await page.selectOption('#iq-run-speed', '1000000');
  await page.click('#clear-btn');
  check('a Clear in the run can be taken back', await page.isVisible('#undo-clear-btn'));
  await page.click('#iq-run-from-cursor');
  await page.waitForFunction(() => /DL1ABC/.test(window.__cwTest.text()), null, { timeout: 120000 });
  check('a jump back plays the text again from the start', true);
  // the text can still be the end of the playback before the jump; the undo would go by itself after ten seconds
  const undoEnded = await page.waitForSelector('#undo-clear-btn', { state: 'hidden', timeout: 5000 }).then(() => true, () => false);
  check('and the Clear before it cannot be taken back any more: the text would stand twice', undoEnded);

  // a row that is no track of the run (every row of a file without a centre frequency is one): the line under the picture says so
  await q(() => {
    window.__cw.transcript.setFreq(99, 1);
    window.__cw.transcript.onChannelClick(99);
  });
  check('a click on the frequency of a row without a track is answered', /Brak toru dla tego wiersza/.test(await page.textContent('#iq-run-status')), await page.textContent('#iq-run-status'));

  // Stop
  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'idle' && !window.__cw.iqRun, null, { timeout: 30000 });
  const ended = await q(() => ({ wide: !document.getElementById('wide-panel').hidden, note: document.getElementById('iq-run-status').textContent, tracks: window.__cw.wide.tracks.length, decode: !document.getElementById('iq-run-decode').hidden }));
  check('Stop gives the idle state with the picture, the tracks and a note', ended.wide && /Zdekodowano torów/.test(ended.note) && ended.tracks > 0 && ended.decode, JSON.stringify(ended));

  // the note stays after the run, and so does the answer to the click, in the language of the page
  await page.setLang('en');
  const noteEn = await page.textContent('#iq-run-status');
  await page.setLang('pl');
  check('the note of the run that ended follows the language', /^\d+ tracks decoded · No track for this row\./.test(noteEn) && (await page.textContent('#iq-run-status')) === ended.note, noteEn);

  // a second run over a stretch and a band is possible, and Stop in the middle says "Przerwano"
  await page.fill('#iq-run-from', '0:02');
  await page.fill('#iq-run-to', '0:20');
  await page.click('#iq-run-decode');
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 30000 });
  await page.click('#iq-run-stop');
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 30000 });
  const second = await q(() => document.getElementById('iq-run-status').textContent);
  check('a run stopped by the button says so or says it was done', /Przerwano: zdekodowano \d+ z \d+ torów|Zdekodowano torów/.test(second), second);
  // closing the file brings the view of before back
  await q(() => window.__cw.wide && window.__cw.wide.state && void 0);
  await page.click('#wide-info-btn');
  await page.click('#iq-close');
  check('closing the file brings the view back and the footer follows', await q(() => document.getElementById('mode-select').value === 'single' && /Jeden/.test(document.getElementById('status-mode').textContent)), await q(() => `${document.getElementById('mode-select').value} ${document.getElementById('status-mode').textContent}`));
  // T67.50a: a centre frequency typed for a file that has none is in the rows, the copy, the file and the picture, whenever it is typed
  await page.setInputFiles('#open-wav-input', { name: 'plain.wav', mimeType: 'audio/wav', buffer: iqWav(20, [['CQ CQ DE DL1ABC DL1ABC K', -20000, 1]]) });
  await page.waitForFunction(() => window.__cw.wide && window.__cw.wide.state === 'ready' && window.__cw.wide.grid && !document.getElementById('iq-run-decode').disabled, null, { timeout: 60000 });
  const labels = () => q(() => [...window.__cw.transcript.freq.values()].map((f) => Math.round(f)));
  const near = (list, hz) => list.length > 0 && list.every((f) => Math.abs(f - hz) < 60);
  await page.click('#iq-run-decode');
  await page.waitForFunction(() => window.__cw.iqRun && window.__cw.iqRun.pos && window.__cw.iqRun.pos.start !== null, null, { timeout: 120000 });
  await page.click('#iq-run-play');
  await page.waitForFunction(() => /DL1ABC/.test(window.__cwTest.text()), null, { timeout: 120000 });
  check('without a centre frequency the rows have the offset', near(await labels(), -20000), JSON.stringify(await labels()));
  await page.waitForFunction(() => window.__cw.iqRun.state.phase === 'done' && window.__cw.iqRun.pos.finished, null, { timeout: 240000 });
  if (!(await page.isVisible('#iq-center-input'))) await page.click('#wide-info-btn');
  await page.fill('#iq-center-input', '7030');
  await page.press('#iq-center-input', 'Enter');
  const moved = await page.waitForFunction(() => { const f = [...window.__cw.transcript.freq.values()]; return f.length > 0 && f.every((x) => Math.abs(x - 7010000) < 60) && /DL1ABC/.test(window.__cwTest.text()); }, null, { timeout: 20000 }).then(() => true, () => false);
  const at = await q(() => ({ row: document.querySelector('#decoded-text .row .label, #decoded-text .row .freq')?.textContent ?? '', plain: window.__cw.transcript.plainText(), tracks: window.__cw.wide.tracks.map((x) => Math.round(x.rf_hz)), select: [...document.getElementById('channel-select').options].map((o) => o.textContent).join('|') }));
  check('a typed centre frequency moves the rows at once, and the text is there again', moved, JSON.stringify([await labels(), at]));
  check('the text that is copied and saved has it', /70(10|09)[.,]\d/.test(at.plain) && !/-?20[.,]0/.test(at.plain), at.plain);
  check('the tracks of the picture have it', near(at.tracks, 7010000), JSON.stringify(at.tracks));
  check('the list of signals has it as the rows', !/\d{7} Hz/.test(at.select), at.select);
  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'idle' && !window.__cw.iqRun, null, { timeout: 30000 });
  const shown = () => q(() => window.__cw.transcript.plainText());
  const says = (khz) => page.waitForFunction((k) => { const s = window.__cw.transcript.plainText(); return s.includes(k) && /DL1ABC/.test(s) && s.trim().split('\n').every((l) => l.includes(`${k},`)); }, khz, { timeout: 5000 }).then(() => true, () => false);
  await page.fill('#iq-center-input', '7040');
  check('also after Stop', (await says('7020')) && near(await labels(), 7020000), await shown());
  await page.click('#clear-btn');
  await page.fill('#iq-center-input', '7050');
  await page.press('#iq-center-input', 'Enter');
  await page.click('#undo-clear-btn');
  check('and in the rows that an Undo brings back', await says('7030'), await shown());
  await page.fill('#iq-center-input', '');
  const none = await page.waitForFunction(() => window.__cw.transcript.plainText().includes('-20000 Hz'), null, { timeout: 5000 }).then(() => true, () => false);
  check('a centre that is taken away gives the offset back', none, await shown());
  // typed during the decoding, and while Stop ends the run (without the text of the run before: its rows keep the frequencies they were given, unless the
  // plan of the new run is there already when the centre is typed, for then the text begins anew; which of the two happens depends on the load)
  await page.click('#clear-btn');
  await page.click('#iq-run-decode');
  await page.waitForFunction(() => window.__cw.iqRun && window.__cw.iqRun.state, null, { timeout: 30000 });
  await page.fill('#iq-center-input', '7030');
  await page.press('#iq-center-input', 'Enter');
  await page.waitForFunction(() => window.__cw.iqRun.pos && window.__cw.iqRun.pos.start !== null, null, { timeout: 120000 });
  if (await q(() => !window.__cw.iqRun.playing)) await page.click('#iq-run-play');
  await page.waitForFunction(() => /DL1ABC/.test(window.__cwTest.text()), null, { timeout: 120000 });
  check('typed during the decoding it is in the first rows', await says('7010'), await shown());
  await page.fill('#iq-center-input', '7040');
  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'idle' && !window.__cw.iqRun, null, { timeout: 30000 });
  check('typed just before Stop it is not lost', await says('7020'), await shown());
  await page.shot('iq-run-typed-centre.png');
  await page.click('#iq-close');
  check('no error and no page error', (await q(() => document.getElementById('error-banner').hidden)) && page.errors.length === 0, page.errors.join(' | '));
} catch (err) {
  check('the test ran to the end', false, String(err && err.stack ? err.stack : err));
} finally {
  await t.finish();
}
