// FUNC5.4: "Replay of the DX" on the page with the sound of the simulator (testdata/web/scene-dx-8k.wav): from the click to the file.
// It records in real time, so tools/web/test-all.sh runs it alone. The thresholds: docs/QUESTIONS.md, "2026-12-23 — FUNC5.4".
// usage: node tools/web/test-replay.mjs   (WEB_SHOTS_DIR=dir keeps the screenshots and the films)
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { start, root } from './harness.mjs';
import { setMode, withSettings } from './ui.mjs';
import { cleanCall, fileName, holds } from '../../web/replay-ui.js';
import { LANGUAGES } from '../../web/strings.js';

const t = await start('replay');
const { check } = t;
const shots = process.env.WEB_SHOTS_DIR ? path.resolve(root, process.env.WEB_SHOTS_DIR) : '';
let ffmpeg = true;
try { execFileSync('ffprobe', ['-version'], { stdio: 'ignore' }); } catch { ffmpeg = false; console.log('SKIP the films are not measured: no ffprobe'); }

check('a callsign is typed in capitals without other characters', cleanCall('sp9 qso/p<b>') === 'SP9QSO/PB');
check('the name of the file', fileName('SP9QSO/P', 'VK0QRV', '2026-12-23 17:42 UTC', 'mp4') === 'cw-SP9QSO-P-VK0QRV-20261223-1742.mp4' && fileName('SP9QSO', '', '', 'webm') === 'cw-SP9QSO-DX.webm');
const f = { session: 2, script: { pieces: [[10, 20], [25, 30]] } };
check('a film belongs to an alarm of its own session and time', holds(f, 2, 22) && !holds(f, 1, 22) && !holds(f, 2, 40));

/** Loads a page and decodes the scene with the operator's callsign; `film` messages and answers to `filmnow` asked on the way are kept in `window.seen`. */
async function decoded(options) {
  const page = await t.open(options);
  await setMode(page, 'fixed');
  await withSettings(page, 'mycall', async () => {
    await page.fill('#my-call-input', 'SP9XYZ');
    await page.dispatchEvent('#my-call-input', 'change');
  });
  await page.waitForFunction(() => window.__cw.myCall === 'SP9XYZ');
  await page.evaluate(() => {
    window.seen = { film: [], filmnow: [] };
    const watch = setInterval(() => {
      const w = window.__cw.worker;
      if (!w || window.__cw.state !== 'running') return;
      if (!window.seen.on) { window.seen.on = true; w.addEventListener('message', (e) => window.seen[e.data.type]?.push(e.data)); }
      w.postMessage({ type: 'filmnow' });
    }, 100);
    window.unwatch = () => clearInterval(watch);
  });
  await page.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  await page.evaluate(() => window.unwatch());
  return page;
}
const state = (page) => page.evaluate(() => { const r = window.__cw.replay; return { open: r.open, films: r.films.length, live: Boolean(r.film?.live), recording: r.recording !== null, playing: r.playing !== null, duration: r.opened?.duration, note: document.getElementById('replay-note').textContent, me: r.opened?.data.me, dx: r.opened?.data.dx }; });
/** Clicks Save and gives the file. */
async function save(page, name) {
  const [dl] = await Promise.all([page.waitForEvent('download', { timeout: 60000 }), page.click('#replay-save')]);
  const file = shots ? path.join(shots, name) : await dl.path();
  if (shots) await dl.saveAs(file);
  return { name: dl.suggestedFilename(), file, size: fs.statSync(file).size };
}

try {
  const page = await decoded({ width: 1366, height: 768 });
  let s = await state(page);
  check('the contact of the scene has one film', s.films === 1, JSON.stringify(s));
  const seen = await page.evaluate(() => {
    const text = (m) => JSON.parse(m.json).script.letters.map((l) => l.text).join('');
    return { film: window.seen.film.map(text), now: window.seen.filmnow.filter((m) => m.json).map(text) };
  });
  check('the film has the callsign that the DX sent', seen.film.length === 1 && seen.film[0].includes('SP9XYZ5NN'), JSON.stringify(seen));
  check('the worker gives the film of a contact that is still going on', seen.now.some((x) => x.includes('SP9XYZ')), JSON.stringify(seen.now));
  check('the alarm has the button of the film', await page.isVisible('#alert-replay-btn'));
  check('the card of the alarms has it too', await page.evaluate(() => !document.getElementById('alerts-replay-btn').hidden && !document.getElementById('dx-replay-btn').hidden));

  // from the click to the file; nothing is asked of the network
  const asked = [];
  page.on('request', (r) => { if (!/^(data|blob):/.test(r.url())) asked.push(r.url()); });
  await page.click('#alert-replay-btn');
  await page.waitForFunction(() => window.__cw.replay.opened !== null);
  s = await state(page);
  check('the DX is the one that called itself ZL7DX, the operator the one of the settings', s.dx === 'ZL7DX' && s.me === 'SP9XYZ', JSON.stringify(s));
  await page.shot('replay-pl.png');
  // both callsigns can be put right, and a letter that no callsign has does not get in
  await page.fill('#replay-dx', 'zl7dx/p<');
  await page.waitForFunction(() => window.__cw.replay.opened?.data.dx === 'ZL7DX/P');
  // the preview plays, with the keyboard
  await page.focus('#replay-play');
  await page.keyboard.press('Space');
  await page.waitForFunction(() => Number(document.getElementById('replay-progress').value) > 0.02, null, { timeout: 8000 });
  await page.click('#replay-play');
  check('the preview plays and stops', !(await state(page)).playing);
  const film = await save(page, 'replay-pl.mp4');
  await page.waitForFunction(() => window.__cw.replay.recording === null);
  s = await state(page);
  check('the file has the callsigns and the time in its name', /^cw-SP9XYZ-ZL7DX-P-\d{8}-\d{4}\.(mp4|webm)$/.test(film.name) && film.size > 1e5, JSON.stringify(film));
  check('the window says what was saved', s.note.includes(film.name), s.note);
  if (ffmpeg) {
    const info = JSON.parse(execFileSync('ffprobe', ['-v', 'error', '-count_packets', '-show_entries', 'stream=codec_type,width,height,nb_read_packets:packet=pts_time,stream_index', '-of', 'json', film.file], { maxBuffer: 1 << 28 }));
    const [v, a] = ['video', 'audio'].map((k) => info.streams.find((x) => x.codec_type === k));
    const length = Math.max(...info.packets.map((p) => Number(p.pts_time)).filter(Number.isFinite));
    check('the file has the picture and the sound', v?.width === 1080 && v?.height === 1920 && Number(a?.nb_read_packets) > 100, JSON.stringify(info.streams));
    check('it is as long as the film', Math.abs(length - s.duration) <= 0.7, `${length} s, the film ${s.duration} s`);
  }
  check('no request went to the network', asked.length === 0, JSON.stringify(asked));

  // sharing is there where the system has it, and only a click opens it
  const share = await page.evaluate(() => {
    const calls = [];
    Object.defineProperty(navigator, 'canShare', { configurable: true, value: (d) => d.files.length === 1 });
    Object.defineProperty(navigator, 'share', { configurable: true, value: async (d) => { calls.push(d.files[0].name); throw new DOMException('closed', 'AbortError'); } });
    window.__cw.replay.render();
    const before = calls.length;
    document.getElementById('replay-share').click();
    return { shown: !document.getElementById('replay-share').hidden, before, calls };
  });
  check('Share gives the file to the system after a click', share.shown && share.before === 0 && share.calls[0] === film.name, JSON.stringify(share));

  // a recording can be stopped, also by closing the window
  await page.click('#replay-save');
  await page.waitForFunction(() => window.__cw.replay.recording !== null && /\d/.test(document.getElementById('replay-note').textContent));
  check('the callsigns are locked while the film is recorded', await page.isDisabled('#replay-dx'));
  await page.mouse.click(5, 5);
  check('a click beside the window does not throw the recording away', (await state(page)).recording);
  await page.click('#replay-save');
  await page.waitForFunction(() => window.__cw.replay.recording === null);
  check('a stopped recording says so', (await state(page)).note.includes('przerwane'), (await state(page)).note);
  await page.click('#replay-save');
  await page.waitForFunction(() => window.__cw.replay.recording !== null);
  await page.keyboard.press('Escape');
  await page.waitForFunction(() => window.__cw.replay.recording === null);
  s = await state(page);
  check('Escape closes the window and the recording', !s.open && !s.recording, JSON.stringify(s));

  // a contact that is still going on: its film so far, then the whole one with the callsign as it was put right
  const live = await page.evaluate(async () => {
    const r = window.__cw.replay;
    const [whole] = r.films;
    r.films = [];
    const ask = r.d.ask;
    r.d.ask = async () => ({ ...whole, live: undefined, picture: undefined });
    await r.openFor({ session: whole.session, t: whole.script.answer_s });
    r.d.ask = ask;
    const first = { live: r.film.live, note: document.getElementById('replay-note').textContent };
    const el = document.getElementById('replay-dx');
    el.value = 'ZL7ABC';
    el.dispatchEvent(new Event('input'));
    r.add({ ...whole, dx: 'ZL7DX' });
    await new Promise((ok) => setTimeout(ok, 1000));
    return { first, live: r.film.live, dx: r.opened.data.dx, field: el.value, films: r.films.length };
  });
  check('a contact going on shows its film so far', live.first.live === true && live.first.note.includes('jeszcze trwa'), JSON.stringify(live));
  check('the whole film takes its place and keeps the corrected callsign', !live.live && live.dx === 'ZL7ABC' && live.field === 'ZL7ABC' && live.films === 1, JSON.stringify(live));

  // ten films at most, the newest first
  const kept = await page.evaluate(() => { const r = window.__cw.replay; for (let i = 0; i < 12; i++) r.add({ ...r.films[0], dx: `DL${i}QSL` }); return { n: r.films.length, first: document.getElementById('replay-list').options[0].text }; });
  // a contact that ends while its film so far plays: the preview is not cut off, the whole film comes after it
  const later = await page.evaluate(async () => {
    const r = window.__cw.replay;
    const whole = r.films[0];
    r.film = Object.assign({ ...whole }, { live: true, id: 0, asked: { me: whole.me, dx: whole.dx } });
    await r.prepare();
    await r.play();
    r.add({ ...whole });
    const during = { live: r.film.live, playing: r.playing !== null, note: document.getElementById('replay-note').textContent };
    document.getElementById('replay-play').click();
    await new Promise((ok) => setTimeout(ok, 500));
    return { during, live: Boolean(r.film.live), playing: r.playing !== null };
  });
  check('the end of a contact does not cut the preview off', later.during.live && later.during.playing && !later.during.note.includes('jeszcze trwa') && !later.live && !later.playing, JSON.stringify(later));
  // the contact going on stays in the list while another film is in the window
  const both = await page.evaluate(async () => {
    const r = window.__cw.replay;
    const list = document.getElementById('replay-list');
    const pick = async (v) => { list.value = v; list.dispatchEvent(new Event('change')); await new Promise((ok) => setTimeout(ok, 400)); };
    const live = { ...r.films[0], session: 98, id: undefined, picture: undefined };
    const ask = r.d.ask;
    r.d.ask = async () => live;
    await r.openFor({ session: 98, t: live.script.answer_s });
    r.d.ask = ask;
    await pick(String(r.films[1].id));
    const other = { live: Boolean(r.film.live), row: list.options[0].text };
    await pick('0');
    const back = Boolean(r.film.live);
    // the window without a film gets the one it waits for, and not another
    await r.openFor({ session: 97, t: live.script.answer_s });
    r.add({ ...r.films[1], session: 96 });
    const none = r.film === null;
    r.add({ ...r.films[1], session: 97 });
    await new Promise((ok) => setTimeout(ok, 400));
    return { other, back, none, came: r.film?.session === 97, note: document.getElementById('replay-note').textContent };
  });
  check('the contact going on stays in the list', !both.other.live && both.other.row.endsWith('(trwa)') && both.back, JSON.stringify(both));
  check('a film that comes to the window without one is shown, with the time that saving takes', both.none && both.came && both.note.startsWith('Zapis potrwa'), JSON.stringify(both));
  // the button that opened the window is gone: the focus does not go to Stop. V opens the newest film
  const focus = await page.evaluate(async () => {
    const r = window.__cw.replay;
    r.close();
    const b = document.createElement('button');
    document.body.append(b);
    b.focus();
    await r.openFor();
    b.remove();
    r.close();
    return document.activeElement.id;
  });
  await page.keyboard.press('v');
  await page.waitForFunction(() => window.__cw.replay.film !== null);
  check('closing leaves the focus on the text and V opens the newest film', focus === 'decoded-text' && await page.evaluate(() => window.__cw.replay.film === window.__cw.replay.films[0]), focus);
  check('the last ten films are kept', kept.n === 10 && kept.first.includes('DL11QSL'), JSON.stringify(kept));
  await page.keyboard.press('Escape');
  // an alarm without a film
  await page.evaluate(() => window.__cw.replay.openFor({ session: 99, t: 5 }));
  check('without a film the window says why, and nothing can be saved', (await state(page)).note.startsWith('Z tej łączności nie ma filmu') && await page.isDisabled('#replay-save'));
  await page.keyboard.press('Escape');

  // the film of a played file has no date (nobody told the page when the sound was made), also the one that comes with the end of the file; it plays
  // in real time beside the languages below: the last 27 s of the scene
  const wav = fs.readFileSync(path.join(root, 'testdata/web/scene-dx-8k.wav'));
  const data = wav.subarray(44 + 71 * 16000);
  const head = Buffer.from(wav.subarray(0, 44));
  head.writeUInt32LE(36 + data.length, 4);
  head.writeUInt32LE(data.length, 40);
  const played = await t.open({ storage: { mycall: 'SP9XYZ' } });
  await setMode(played, 'fixed');
  const ended = (async () => {
    await played.setInputFiles('#open-wav-input', { name: 'scene.wav', mimeType: 'audio/wav', buffer: Buffer.concat([head, data]) });
    await played.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 20000 });
    await played.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 60000 });
    return played.evaluate(() => window.__cw.replay.films.map((x) => ({ me: x.me, when: x.when, band: x.band })));
  })();

  // the languages and the sizes: nothing runs out of the window
  const phone = await decoded({ width: 390, height: 844, touch: true });
  await page.evaluate(() => window.__cw.replay.openFor());
  await phone.evaluate(() => window.__cw.replay.openFor());
  for (const [name, p] of [['1366x768', page], ['390x844', phone]]) {
    const bad = [];
    for (const { code } of LANGUAGES) {
      await p.setLang(code);
      await p.waitForFunction((c) => window.__cw.replay.opened && document.getElementById('replay-save').disabled === false && window.__cw.lang === c, code);
      // the longest note and the warning of WebM
      const r = await p.evaluate(async () => {
        const ui = window.__cw.replay;
        await ui.prepare();
        ui.note = () => ui.d.t('replay_hidden');
        ui.render();
        const w = document.getElementById('replay-webm');
        w.textContent = ui.d.t('replay_webm');
        w.hidden = false;
        const box = document.querySelector('#replay-dialog .dialog-box');
        const b = box.getBoundingClientRect();
        const wide = [...box.querySelectorAll('button, p, label, h2, input, select')].filter((e) => e.getClientRects().length && (e.scrollWidth > e.clientWidth + 1 && e.clientWidth > 0 && getComputedStyle(e).display !== 'inline' || e.getBoundingClientRect().right > b.right + 1)).map((e) => e.id || e.textContent.slice(0, 20));
        return { wide, scrollX: box.scrollWidth > box.clientWidth + 1, tall: box.scrollHeight - box.clientHeight, right: b.right <= innerWidth + 1 && b.bottom <= innerHeight + 1 };
      });
      if (r.wide.length || r.scrollX || !r.right || (name === '1366x768' && r.tall > 1)) bad.push(`${code} ${JSON.stringify(r)}`);
      if (['pl', 'ja'].includes(code)) await p.shot(`replay-${name}-${code}.png`);
    }
    check(`${name}: the window fits in every language`, bad.length === 0, bad.join('; '));
  }
  const files = await ended;
  check('the film of a played file has no date and no band', files.length === 1 && files[0].me === 'SP9XYZ' && files[0].when === '' && files[0].band === '', JSON.stringify(files));
  check('the errors of the page', page.errors.length === 0 && phone.errors.length === 0 && played.errors.length === 0, JSON.stringify([page.errors, phone.errors, played.errors]));
} catch (e) {
  check('the test ran to its end', false, e.stack);
}
await t.finish();
