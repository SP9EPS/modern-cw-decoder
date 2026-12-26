// FUNC5.5: the film file of the program (`cw_engine::replay::film_file`, written by the example film_scenes from simulated contacts), opened from the
// disk: the same frames as on the page, text from the air stays text, nothing is asked of the network, and the file is saved as a video.
// It records in real time, so tools/web/test-all.sh runs it alone. The thresholds: docs/QUESTIONS.md, "2026-12-23 — FUNC5.5".
// usage: node tools/web/test-film-file.mjs [FILE.html ...]   (FILE: more film files, e.g. of `CW_FILM_OUT=FILE cargo test -p cw-app a_contact_becomes`)
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { pathToFileURL } from 'node:url';
import { start, root } from './harness.mjs';
import { MARK, TEMPLATE, template } from './film-file.mjs';

const t = await start('film file');
const { check } = t;
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'film-file-'));
const shots = process.env.WEB_SHOTS_DIR ? path.resolve(root, process.env.WEB_SHOTS_DIR) : '';
const sha = (s) => crypto.createHash('sha256').update(s).digest('hex').slice(0, 16);
const TIMES = [0, 1.5, 4, 6.6, 8, 9.3, 10.1, 11, 12.5, 14, 16, 18];

/** Opens a film file from the disk; `page.asked` lists what it asked for beside itself, `page.errors` what went wrong. */
async function openFile(file, viewport = { width: 1000, height: 800 }) {
  const ctx = await t.browser.newContext({ viewport });
  const page = await ctx.newPage();
  page.asked = [];
  page.errors = [];
  const url = pathToFileURL(file).href;
  page.on('request', (r) => { if (r.url() !== url && !/^(data|blob):/.test(r.url())) page.asked.push(r.url()); });
  page.on('pageerror', (e) => page.errors.push(e.message));
  page.on('console', (m) => { if (m.type() === 'error') page.errors.push(m.text()); });
  await page.goto(url);
  await page.waitForFunction(() => window.filmPage?.opened, null, { timeout: 15000 });
  return page;
}
const frames = (page, ui, times) => page.evaluate(([from, at]) => {
  const r = from === 'file' ? window.filmPage : window.__cw.replay;
  return at.map((x) => { r.draw(x); return document.getElementById('replay-canvas').toDataURL('image/png'); });
}, [ui, times]);

try {
  check('the template is what the sources give', fs.readFileSync(TEMPLATE, 'utf8') === await template(), 'node tools/web/film-file.mjs');
  try {
    execFileSync('cargo', ['run', '--release', '--quiet', '-p', 'cw-engine', '--example', 'film_scenes', '--', dir], { cwd: root, stdio: ['ignore', 'ignore', 'pipe'] });
  } catch (e) {
    if (e.code !== 'ENOENT') throw e;
  }
  const file = path.join(dir, 'pile-up.html');
  if (!fs.existsSync(file)) console.log('SKIP the files are not checked: no cargo');
  else {
    const page = await openFile(file);
    // the page of the decoder with the same contact
    const site = await t.open({ width: 1000, height: 800 });
    const film = JSON.parse(fs.readFileSync(path.join(dir, 'pile-up.json'), 'utf8'));
    const wav = fs.readFileSync(path.join(dir, 'pile-up.wav')).subarray(44).toString('base64');
    await site.evaluate(async ([f, pcm]) => {
      const r = window.__cw.replay;
      const s = new Int16Array(Uint8Array.from(atob(pcm), (c) => c.charCodeAt(0)).buffer);
      r.add({ ...f, session: 0, sound: s, clock: '17:42:00' });
      await r.openFor();
    }, [film, wav]);
    const [a, b] = [await frames(page, 'file', TIMES), await frames(site, 'page', TIMES)];
    check('the frames are those of the page, pixel for pixel', a.length === TIMES.length && a.every((x, i) => x === b[i]) && new Set(a).size === a.length, a.map((x, i) => (x === b[i] ? 'ok' : TIMES[i])).join(' '));

    check('the window is the one of the page', await page.isVisible('#replay-save') && await page.isVisible('#replay-play') && !(await page.isVisible('#replay-close')) && !(await page.isVisible('#replay-list-field')) && (await page.inputValue('#replay-dx')) === 'VK0QRV');
    check('the title names the contact', (await page.title()).startsWith('SP9QSO – VK0QRV'), await page.title());
    if (shots) await page.screenshot({ path: path.join(shots, 'film-file.png') });
    await page.keyboard.press('Escape');
    await page.mouse.click(5, 5);
    check('nothing closes the film', await page.isVisible('#replay-canvas'));

    // the callsign put right is in the picture and in the name of the file; the file is a video with sound
    await page.fill('#replay-dx', 'vk0abc');
    await page.waitForFunction(() => window.filmPage.opened?.data.dx === 'VK0ABC');
    const [dl] = await Promise.all([page.waitForEvent('download', { timeout: 60000 }), page.click('#replay-save')]);
    const video = shots ? path.join(shots, dl.suggestedFilename()) : path.join(dir, 'saved');
    await dl.saveAs(video);
    check('the film is saved with the corrected callsign', /^cw-SP9QSO-VK0ABC-20261223-1742\.(mp4|webm)$/.test(dl.suggestedFilename()), dl.suggestedFilename());
    try {
      const info = JSON.parse(execFileSync('ffprobe', ['-v', 'error', '-show_entries', 'stream=codec_type,width:packet=pts_time', '-of', 'json', video], { maxBuffer: 1 << 28 }));
      const length = Math.max(...info.packets.map((p) => Number(p.pts_time)).filter(Number.isFinite));
      const want = await page.evaluate(() => window.filmPage.opened.duration);
      check('it has the picture and the sound and is as long as the film', info.streams.length === 2 && info.streams.some((s) => s.width === 1080) && Math.abs(length - want) <= 0.7, `${length} s, the film ${want} s`);
    } catch (e) {
      if (e.code !== 'ENOENT') throw e;
      console.log('SKIP the film is not measured: no ffprobe');
    }
    check('nothing was asked of the network', page.asked.length === 0 && page.errors.length === 0, JSON.stringify([page.asked, page.errors]));

    // the rule of the page stops every connection
    const blocked = await page.evaluate(async () => {
      const tried = [() => fetch('https://example.com/'), () => new Promise((ok, no) => { const i = new Image(); i.onload = ok; i.onerror = no; i.src = 'https://example.com/x.png'; })];
      const out = [];
      for (const f of tried) out.push(await f().then(() => 'went', () => 'blocked'));
      return out;
    });
    check('the rule of the page blocks connections', blocked.every((x) => x === 'blocked'), JSON.stringify(blocked));

    // the film of a contact that was going on says so
    fs.writeFileSync(path.join(dir, 'part.html'), fs.readFileSync(file, 'utf8').replace('"partial":false', '"partial":true'));
    const part = await openFile(path.join(dir, 'part.html'));
    check('a film that is not complete says so', (await part.textContent('#replay-note')).startsWith('Film niepełny') && !(await page.textContent('#replay-note')).includes('niepełny'));

    // text that tries to be code: as the program writes it, and as if its writing had failed
    const evil = '</script><script>window.pwned = 1</script><img src=x onerror="window.pwned = 2">';
    const [head, rest] = fs.readFileSync(file, 'utf8').split('id="film">');
    const json = rest.slice(0, rest.indexOf('</script>'));
    const tail = rest.slice(json.length);
    const written = JSON.stringify({ ...JSON.parse(json), dx: evil, me: evil }).replaceAll('<', '\\u003c').replaceAll('>', '\\u003e');
    fs.writeFileSync(path.join(dir, 'evil.html'), `${head}id="film">${written}${tail}`);
    const bad = await openFile(path.join(dir, 'evil.html'));
    check('a text that ends the block stays a text', await bad.evaluate(() => window.pwned === undefined && document.images.length === 0 && window.filmPage.opened.data.dx.includes('<script>')) && bad.errors.length === 0, JSON.stringify(bad.errors));
    fs.writeFileSync(path.join(dir, 'worse.html'), `${head}id="film">${evil}${json}${tail}`);
    const worse = await (await t.browser.newContext()).newPage();
    await worse.goto(pathToFileURL(path.join(dir, 'worse.html')).href);
    await worse.waitForTimeout(500);
    check('a script that got in all the same does not run', await worse.evaluate(() => window.pwned === undefined && document.scripts.length > 3));

    // every language, also on a phone; the Japanese, Chinese and Korean letters come with the file
    const narrow = [];
    for (const [i, lang] of Object.keys(await page.evaluate(() => JSON.parse(document.getElementById('texts').textContent))).entries()) {
      const font = { ja: 'ja', zh: 'zh', ko: 'ko' }[lang];
      const bytes = font ? fs.readFileSync(path.join(root, `crates/cw-app/assets/fonts/NotoSansCJK-${font}-subset.otf`)).toString('base64') : null;
      const f = path.join(dir, `l${i}.html`);
      fs.writeFileSync(f, fs.readFileSync(TEMPLATE, 'utf8').replace(MARK, () => JSON.stringify({ ...JSON.parse(json), lang, font: bytes }).replaceAll('<', '\\u003c')));
      const p = await openFile(f, { width: 390, height: 844 });
      const r = await p.evaluate(() => ({ lang: document.documentElement.lang, wide: document.documentElement.scrollWidth > innerWidth, font: [...document.fonts].some((x) => x.family.includes('Cw film') && x.status === 'loaded'), empty: [...document.querySelectorAll('[data-i18n]')].some((e) => !e.textContent || /^replay_/.test(e.textContent)) }));
      if (r.lang !== lang || r.wide || r.empty || r.font !== Boolean(font) || p.errors.length) narrow.push(`${lang} ${JSON.stringify(r)} ${p.errors}`);
      if (shots && lang === 'ja') await p.screenshot({ path: path.join(shots, 'film-file-ja.png') });
      await p.context().close();
    }
    check('every language fits on a phone and has its letters', narrow.length === 0, narrow.join('; '));
  }
  for (const f of process.argv.slice(2)) {
    const p = await openFile(f);
    const one = await frames(p, 'file', TIMES);
    check(`${path.basename(f)} opens and draws`, new Set(one.map(sha)).size > 5 && p.asked.length === 0 && p.errors.length === 0, JSON.stringify([p.asked, p.errors]));
    if (shots) await p.screenshot({ path: path.join(shots, 'film-file-program.png') });
  }
} catch (e) {
  check('the test ran to its end', false, e.stack);
}
fs.rmSync(dir, { recursive: true, force: true });
await t.finish();
