// T43.8: listening to a track of an IQ file in the page, in a browser: a click on a track trace picks it, the sound is made only at 1x, a second click or Esc ends it.
// usage: node tools/web/test-iq-listen.mjs (after build.sh).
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

// fakeAudio: a machine without an audio device (a cloud session) gives the page an AudioContext that fails to render and no sound is ever made
const t = await start('iq-listen', { fakeAudio: true });
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 800 });
  const buffer = iqWav(40, [
    ['CQ CQ DE DL1ABC DL1ABC K', 12000, 1],
    ['CQ TEST DE OK1ABC OK1ABC', -18000, 3],
  ]);
  await page.setInputFiles('#open-wav-input', { name: '20261128T120000Z_7048000_linear.wav', mimeType: 'audio/wav', buffer });
  await page.waitForFunction(() => window.__cw.wide && window.__cw.wide.state === 'ready' && window.__cw.wide.grid, null, { timeout: 60000 });
  await page.waitForTimeout(800);
  const q = (fn, arg) => page.evaluate(fn, arg);
  check('no listening group before a track is picked', await q(() => document.getElementById('iq-listen').hidden && !window.__cw.listen));
  await page.click('#iq-run-decode');
  await page.waitForFunction(() => window.__cw.iqRun && window.__cw.iqRun.state && window.__cw.iqRun.state.phase === 'done', null, { timeout: 240000 });
  await page.waitForFunction(() => window.__cw.wide.tracks.length >= 2 && window.__cw.iqRun.pos && window.__cw.iqRun.pos.t !== null, null, { timeout: 60000 });
  // a point on the trace of the track at about 12 kHz: found with the picture's own hit test
  const spot = await q(() => {
    const w = window.__cw.wide;
    const lay = w.lay();
    const tr = w.tracks.find((x) => Math.abs(x.bb_hz - 12000) < 300);
    for (let y = lay.pic.y; y < lay.pic.y + lay.pic.h; y += 2) {
      for (let x = lay.pic.x; x < lay.pic.x + lay.pic.w; x += 2) {
        const hit = w.trackAt(lay, { x, y });
        if (hit && hit.id === tr.id) return { x, y, id: tr.id };
      }
    }
    return null;
  });
  check('the track at 12 kHz has a point in the picture', !!spot);
  const box = await page.locator('#wide-canvas').boundingBox();
  // a click within half a second of the one before is the second click of a double click: the tests wait that long between clicks
  const clickSpot = async () => {
    await page.waitForTimeout(650);
    await page.mouse.click(box.x + spot.x, box.y + spot.y);
  };
  // Play: make sure it plays at 1x
  await page.selectOption('#iq-run-speed', '1');
  const playing = await q(() => window.__cw.iqRun.playing);
  if (!playing) await page.click('#iq-run-play');
  await clickSpot();
  await page.waitForFunction(() => window.__cw.listen && window.__cw.listen.total > 0, null, { timeout: 30000 });
  const heard = await q(() => ({ id: window.__cw.listen.id, label: document.getElementById('iq-listen-label').textContent, shown: !document.getElementById('iq-listen').hidden, mark: window.__cw.wide.listenId, first: window.__cw.listen.firstMs }));
  check('the click picks the track, the group shows it and the picture marks it', heard.id === spot.id && heard.shown && heard.mark === spot.id && /^Słuchasz: .*kHz/.test(heard.label), JSON.stringify(heard));
  console.log(`first sound after ${Math.round(heard.first)} ms`);
  await page.waitForTimeout(4000);
  const run1 = await q(() => ({ total: window.__cw.listen.total, under: window.__cw.listen.underruns, ct: window.__cw.listen.ctx.currentTime }));
  check('about as much sound is made as time passed (at least 2 s in 4 s)', run1.total / 8000 > 2, JSON.stringify(run1));
  await page.shot('iq-listen-pl.png');
  // another speed: no sound, a note
  await page.selectOption('#iq-run-speed', '2');
  await page.waitForFunction(() => window.__cw.listen && !window.__cw.listen.active, null, { timeout: 5000 });
  check('at 2x the sound is off with a note', /1×/.test(await page.textContent('#iq-listen-note')));
  await page.selectOption('#iq-run-speed', '1');
  await page.waitForFunction(() => window.__cw.listen && window.__cw.listen.active && window.__cw.listen.total > 0, null, { timeout: 10000 });
  check('back at 1x the sound goes on', true);
  // Esc ends
  await page.keyboard.press('Escape');
  await page.waitForFunction(() => !window.__cw.listen, null, { timeout: 5000 });
  check('Esc ends the listening', await q(() => document.getElementById('iq-listen').hidden && window.__cw.wide.listenId === null));
  // the second click on the same track ends it too
  await clickSpot();
  await page.waitForFunction(() => window.__cw.listen, null, { timeout: 5000 });
  // (a second click within half a second is the second click of a double click: it does not end what the first began)
  await page.waitForTimeout(700);
  await clickSpot();
  await page.waitForFunction(() => !window.__cw.listen, null, { timeout: 5000 });
  check('the same track clicked again ends the listening', true);
  // a click on the frequency of a row of the text (the page's signal list) picks the track at that frequency too
  const row = await q(() => {
    const tr = window.__cw.wide.tracks.find((x) => Math.abs(x.bb_hz - 12000) < 300);
    for (const [channel, hz] of window.__cw.transcript.freq) {
      if (Math.abs(hz - tr.rf_hz) < 0.5) {
        const r = window.__cw.transcript.rows.find((x) => x.channel === channel);
        if (r) {
          r.label.click();
          return { id: tr.id, picked: window.__cw.listen ? window.__cw.listen.id : null };
        }
      }
    }
    return null;
  });
  check('a click on the frequency of a row picks the track at that frequency', !!row && row.picked === row.id, JSON.stringify(row));
  await q(() => window.__cw.wide.d.onPickTrack(null));
  // the row of the text of the track that is listened to is marked (as the row of the table in the program), and a label is a button for the keyboard
  await clickSpot();
  await page.waitForFunction(() => window.__cw.listen, null, { timeout: 5000 });
  const marked = await q(() => {
    const tr = window.__cw.wide.tracks.find((x) => x.id === window.__cw.listen.id);
    const rows = window.__cw.transcript.rows.filter((r) => Math.abs((window.__cw.transcript.freq.get(r.channel) ?? 0) - tr.rf_hz) < 0.5);
    const label = rows[0] && rows[0].label;
    return { n: rows.length, on: rows.every((r) => r.el.classList.contains('listened')), role: label && label.getAttribute('role'), tab: label && label.tabIndex, text: label && label.textContent, pressed: label && label.getAttribute('aria-pressed') };
  });
  check('the rows of the listened track are marked, their label is a button with a kHz text (3 decimals)', marked.n > 0 && marked.on && marked.role === 'button' && marked.tab === 0 && /^\d+,\d{3} kHz$|^\d+\.\d{3} kHz$/.test(marked.text) && marked.pressed === 'true', JSON.stringify(marked));
  // the keyboard: Enter on the label of the row picks (and ends) the listening
  await q(() => {
    const tr = window.__cw.wide.tracks.find((x) => x.id === window.__cw.listen.id);
    const r = window.__cw.transcript.rows.find((x) => Math.abs((window.__cw.transcript.freq.get(x.channel) ?? 0) - tr.rf_hz) < 0.5);
    r.label.focus();
  });
  await page.keyboard.press('Enter');
  await page.waitForFunction(() => !window.__cw.listen, null, { timeout: 5000 });
  check('Enter on the label of the row ends the listening of that track', true);
  // the screen reader: the label of the listening is a polite live region, the volume says its value
  await clickSpot();
  await page.waitForFunction(() => window.__cw.listen, null, { timeout: 5000 });
  const aria = await q(() => ({ live: document.getElementById('iq-listen-label').getAttribute('aria-live'), vt: document.getElementById('iq-listen-vol').getAttribute('aria-valuetext'), pressed: document.getElementById('iq-listen-mute').getAttribute('aria-pressed') }));
  check('the label of the listening is aria-live polite and the volume has an aria-valuetext with its value', aria.live === 'polite' && /Głośność \d+ %/.test(aria.vt || ''), JSON.stringify(aria));
  // mute
  await page.click('#iq-listen-mute');
  const muted = await q(() => ({ gain: window.__cw.listen.gain.gain.value, pressed: document.getElementById('iq-listen-mute').getAttribute('aria-pressed'), text: document.getElementById('iq-listen-mute').textContent }));
  check('the mute button silences the sound and says it is pressed', muted.gain === 0 && muted.pressed === 'true' && muted.text === 'Włącz dźwięk', JSON.stringify(muted));
  await page.click('#iq-listen-mute');
  check('the second press gives the volume back', (await q(() => window.__cw.listen.gain.gain.value)) > 0);
  // a double click on a track does not end the listening that its first click began
  await q(() => window.__cw.wide.d.onPickTrack(null));
  await page.waitForTimeout(700);
  await page.mouse.dblclick(box.x + spot.x, box.y + spot.y);
  await page.waitForTimeout(400);
  check('a double click on the track of the listening does not end it', await q(() => !!window.__cw.listen));
  // the wider filter raises the tone and says so (not silently)
  await q(() => {
    document.getElementById('iq-listen-pitch').value = '400';
    document.getElementById('iq-listen-width').value = '800';
    document.getElementById('iq-listen-width').dispatchEvent(new Event('change'));
  });
  const raised = await q(() => ({ pitch: window.__cw.listen.pitch, note: document.getElementById('iq-listen-note').textContent }));
  check('a wider filter raises the tone and the note says so', raised.pitch === 550 && /550/.test(raised.note), JSON.stringify(raised));
  await q(() => {
    document.getElementById('iq-listen-width').value = '400';
    document.getElementById('iq-listen-width').dispatchEvent(new Event('change'));
  });
  // the sound waits at the frontier of the decoding (the bar stands there): no sound while the playback stands on it, the sound on when the decoding went on
  const edge = await q(() => {
    const run = window.__cw.iqRun;
    const keep = { state: run.state, pos: run.pos, playing: run.playing, speed: run.speed };
    run.state = { ...run.state, phase: 'decode' };
    run.playing = true;
    run.speed = 1;
    run.pos = { ...run.pos, t: 20, until: 20.1, finished: false };
    const at = window.__cwTest.listenWanted();
    run.pos = { ...run.pos, t: 20, until: 40, finished: false };
    const away = window.__cwTest.listenWanted();
    Object.assign(run, keep);
    return { at, away };
  });
  check('no sound while the playback waits at the frontier of the decoding, sound once it went on', edge.at === false && edge.away === true, JSON.stringify(edge));
  await q(() => window.__cw.wide.d.onPickTrack(null));
  // a click on a station when the playback is paused (or not at 1x) starts it from the beginning of the station at 1x
  await page.click('#iq-run-play');
  await page.selectOption('#iq-run-speed', '5');
  await page.waitForTimeout(300);
  await clickSpot();
  await page.waitForFunction(() => window.__cw.listen, null, { timeout: 5000 });
  await page.waitForTimeout(600);
  const started = await q(() => {
    const tr = window.__cw.wide.tracks.find((x) => x.id === window.__cw.listen.id);
    return { playing: window.__cw.iqRun.playing, speed: window.__cw.iqRun.speed, sel: document.getElementById('iq-run-speed').value, t: window.__cw.iqRun.pos.t, first: tr.t_first };
  });
  check('a click on a station starts the playback from its beginning at 1x', started.playing && started.speed === 1 && started.sel === '1' && started.t >= started.first - 0.5 && started.t < started.first + 6, JSON.stringify(started));
  // an output device that is not there is said by its name, and a good one clears it
  await q(() => {
    const sel = document.getElementById('listen-device');
    sel.append(new Option('Wyjście zz', 'no-such-device'));
    sel.value = 'no-such-device';
    sel.dispatchEvent(new Event('change'));
  });
  await page.waitForFunction(() => !document.getElementById('iq-listen-error').hidden, null, { timeout: 5000 });
  const devErr = await page.textContent('#iq-listen-error');
  check('a missing output device is said by its name', /Wyjście słuchania „Wyjście zz” niedostępne/.test(devErr), devErr);
  await q(() => {
    const sel = document.getElementById('listen-device');
    sel.value = '';
    sel.dispatchEvent(new Event('change'));
  });
  await page.waitForFunction(() => document.getElementById('iq-listen-error').hidden, null, { timeout: 5000 });
  check('back on the default output the message is gone', true);
  await q(() => window.__cw.wide.d.onPickTrack(null));
  // a browser without Web Audio: the group says there is no audio output instead of saying "Słuchasz" and being silent
  await q(() => {
    window.__realAudioContext = window.AudioContext;
    window.AudioContext = undefined;
  });
  await clickSpot();
  await page.waitForFunction(() => window.__cw.listen, null, { timeout: 5000 });
  const none = await q(() => ({ err: document.getElementById('iq-listen-error').textContent, hidden: document.getElementById('iq-listen-error').hidden, ctx: window.__cw.listen.ctx }));
  check('without Web Audio the group says "Brak wyjścia audio"', !none.hidden && none.err === 'Brak wyjścia audio' && none.ctx === null, JSON.stringify(none));
  await q(() => window.__cw.wide.d.onPickTrack(null));
  await q(() => {
    window.AudioContext = window.__realAudioContext;
  });
  // a browser that refuses to start the sound: the group asks for another click
  await q(() => {
    window.__realResume = AudioContext.prototype.resume;
    AudioContext.prototype.resume = () => Promise.reject(new DOMException('not allowed', 'NotAllowedError'));
  });
  await clickSpot();
  await page.waitForFunction(() => window.__cw.listen && !document.getElementById('iq-listen-error').hidden, null, { timeout: 5000 });
  const blocked = await page.textContent('#iq-listen-error');
  check('a refused start of the sound says "kliknij ponownie"', /kliknij ponownie/.test(blocked), blocked);
  await q(() => window.__cw.wide.d.onPickTrack(null));
  await q(() => {
    AudioContext.prototype.resume = window.__realResume;
  });
  // the button
  await clickSpot();
  await page.waitForFunction(() => window.__cw.listen, null, { timeout: 5000 });
  await page.click('#iq-listen-off');
  await page.waitForFunction(() => !window.__cw.listen, null, { timeout: 5000 });
  check('the button ends the listening', true);
  await clickSpot();
  await page.waitForFunction(() => window.__cw.listen, null, { timeout: 5000 });
  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'idle' && !window.__cw.listen, null, { timeout: 30000 });
  check('stopping the run ends the listening', true);
  // L3: how fast the worker makes the audio of a track (no sound is played: the page has no listening now)
  const speed = await q(async () => {
    const w = window.__cw.worker;
    const blocks = 20;
    let got = 0;
    let done;
    const fin = new Promise((r) => (done = r));
    const on = (e) => {
      if (e.data.type !== 'iqlistenaudio') return;
      got += e.data.samples.length;
      if (got >= blocks * 16000) done();
      else w.postMessage({ type: 'iqlistenread', n: 16000, gen: 0 });
    };
    w.addEventListener('message', on);
    w.postMessage({ type: 'iqlisten', bb: 12000, t: 0, pitch: 600, width: 400 });
    const t0 = performance.now();
    w.postMessage({ type: 'iqlistenread', n: 16000, gen: 0 });
    await fin;
    const ms = performance.now() - t0;
    w.removeEventListener('message', on);
    w.postMessage({ type: 'iqlistenstop' });
    return { audioS: got / 8000, ms };
  });
  console.log(`L3: ${speed.audioS} s of audio in ${Math.round(speed.ms)} ms = ${(speed.audioS * 1000 / speed.ms).toFixed(0)}x real time`);
  check('the audio of a track is made at least 5x faster than real time', (speed.audioS * 1000) / speed.ms >= 5, JSON.stringify(speed));
  check('no error and no page error', (await q(() => document.getElementById('error-banner').hidden)) && page.errors.length === 0, page.errors.join(' | '));
} catch (err) {
  check('the test ran to the end', false, String(err && err.stack ? err.stack : err));
} finally {
  await t.finish();
}
