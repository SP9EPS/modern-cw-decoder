// Makes the trial films of FUNC5.3 with the drawing code of the product (web/film.js):
//   cargo run --release -p cw-engine --example film_scenes -- OUT
//   node tools/web/render-film.mjs OUT NAME [LANG]            OUT/NAME.mp4 from OUT/NAME.json and OUT/NAME.wav
//   node tools/web/render-film.mjs OUT NAME LANG 1.6 9.2 ...  single frames, OUT/NAME-LANG-1.60.jpg
// Needs playwright and ffmpeg. OUT lies outside the repository.
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';
import { STRINGS } from '../../web/strings.js';

const { chromium } = createRequire(import.meta.url)('playwright');
const root = path.resolve(import.meta.dirname, '../..');

/** The texts of the film in `lang`. */
export async function filmTexts(lang) {
  const all = STRINGS[lang] ?? (await import(`../../web/lang/${lang}.js`)).default;
  return Object.fromEntries(Object.entries(all).filter(([k]) => k.startsWith('film_')));
}

/** A page with web/film.js as an inline module (the way of the program's HTML file); `window.film` is what it exports. */
export async function filmPage(browser) {
  const page = await browser.newPage({ viewport: { width: 1080, height: 1920 } });
  page.on('pageerror', (e) => { console.error('PAGE', e.message); process.exitCode = 1; });
  await page.setContent('<!DOCTYPE html><meta charset="utf-8"><canvas id="c" width="1080" height="1920"></canvas>');
  const code = fs.readFileSync(path.join(root, 'web/film.js'), 'utf8');
  const names = [...code.matchAll(/^export (?:const|function) (\w+)/gm)].map((m) => m[1]);
  await page.addScriptTag({ type: 'module', content: `${code}\nwindow.film = { ${names.join(', ')} };` });
  await page.waitForFunction(() => window.film);
  await page.evaluate(() => {
    window.make = (w, h) => Object.assign(document.createElement('canvas'), { width: w, height: h });
    window.g = document.getElementById('c').getContext('2d', { alpha: false });
    window.load = (data, sound, rate, texts) => { window.open_ = window.film.openFilm(data, Int16Array.from(sound), rate, texts, window.make); return window.open_.duration; };
    window.shot = (t) => { window.film.drawFilm(window.g, window.open_, t); return window.g.canvas.toDataURL('image/jpeg', 0.93); };
  });
  return page;
}

async function main([out, name, lang = 'pl', ...times]) {
  const wav = fs.readFileSync(path.join(out, `${name}.wav`));
  const sound = Array.from(new Int16Array(wav.buffer.slice(wav.byteOffset + 44, wav.byteOffset + wav.length)));
  const rate = wav.readUInt32LE(24);
  const data = JSON.parse(fs.readFileSync(path.join(out, `${name}.json`), 'utf8'));
  data.note = lang === 'pl' ? 'Film próbny: znaki zmyślone, dźwięk z symulatora' : 'Trial film: made-up callsigns, simulated sound';
  const browser = await chromium.launch();
  const texts = await filmTexts(lang);
  const open = async () => { const p = await filmPage(browser); return { p, dur: await p.evaluate((a) => load(...a), [data, sound, rate, texts]) }; };
  const shot = async (p, t) => Buffer.from((await p.evaluate((x) => shot(x), t)).split(',')[1], 'base64');
  const { p, dur } = await open();
  if (times.length) {
    for (const t of times.map(Number)) fs.writeFileSync(path.join(out, `${name}-${lang}-${t.toFixed(2)}.jpg`), await shot(p, t));
  } else {
    const pages = [p, (await open()).p, (await open()).p, (await open()).p];
    const pcm = Buffer.from((await p.evaluate(([s, r, c]) => Array.from(film.filmSound(Int16Array.from(s), r, c), (x) => Math.round(x * 32767)), [sound, rate, data.cuts])).reduce((b, x, i) => { b[i] = x; return b; }, new Int16Array(sound.length)).buffer);
    fs.writeFileSync(path.join(out, `${name}.pcm`), pcm);
    const fps = await p.evaluate(() => film.FILM_FPS);
    const args = ['-y', '-loglevel', 'error', '-f', 'image2pipe', '-framerate', fps, '-c:v', 'mjpeg', '-i', '-', '-f', 's16le', '-ar', rate, '-ac', 1, '-i', `${name}.pcm`, '-af', 'apad',
      '-t', dur, '-c:v', 'libx264', '-preset', 'veryfast', '-crf', 21, '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-ar', 48000, '-b:a', '128k', '-movflags', '+faststart', `${name}.mp4`];
    const ff = spawn('ffmpeg', args.map(String), { cwd: out, stdio: ['pipe', 'inherit', 'inherit'] });
    const n = Math.floor(dur * fps);
    for (let i = 0; i < n; i += pages.length) {
      const frames = await Promise.all(pages.map((q, k) => (i + k < n ? shot(q, (i + k) / fps) : null)));
      for (const f of frames) if (f && !ff.stdin.write(f)) await new Promise((r) => ff.stdin.once('drain', r));
    }
    ff.stdin.end();
    const code = await new Promise((r) => ff.on('close', r));
    fs.unlinkSync(path.join(out, `${name}.pcm`));
    console.log(`${name}.mp4: ${n} frames, ${dur.toFixed(1)} s`);
    if (code) process.exitCode = 1;
  }
  await browser.close();
}

if (process.argv[1] === import.meta.filename) await main(process.argv.slice(2));
