// The trial page of FUNC5.2: what file does a browser make of a film? One HTML file without a server, like the one the program will write:
//   node tools/web/film-check.mjs OUT.html [DIR]   DIR: the output of the example film_scenes; its `pile-up` becomes the second recording
//   node tools/web/film-check.mjs --measure FILE...   measures recordings of the measuring picture (needs ffmpeg and ffprobe)
// The thresholds: docs/QUESTIONS.md, "2026-12-23 — FUNC5.2".
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { STRINGS } from '../../web/strings.js';

const root = path.resolve(import.meta.dirname, '../..');
export const SECONDS = 10;
export const FPS = 30;

/** The measuring picture: runs in the page. The number of the frame in nine squares, a flash and a tone at every full second. */
function pattern(g, n) {
  g.setTransform(1, 0, 0, 1, 0, 0);
  g.fillStyle = '#060914'; g.fillRect(0, 0, 1080, 1920);
  for (let i = 0; i < 400; i++) { g.fillStyle = `hsl(${(i * 37 + n * 5) % 360} 70% 45%)`; g.fillRect((i * 97 + n * 7) % 1080, 300 + ((i * 53 + n * 11) % 1200), 60, 14); }
  for (let b = 0; b < 9; b++) { g.fillStyle = (n >> b) & 1 ? '#fff' : '#000'; g.fillRect(b * 120, 0, 120, 120); }
  g.fillStyle = n % 30 < 3 && n >= 30 ? '#fff' : '#000'; g.fillRect(0, 1560, 1080, 200);
  g.fillStyle = '#fff'; g.font = '800 90px sans-serif'; g.textAlign = 'center'; g.fillText((n / 30).toFixed(1), 540, 260);
}
function tones(rate, seconds) {
  return Float32Array.from({ length: rate * seconds }, (_, i) => (i >= rate && i % rate < rate / 10 ? 0.6 * Math.sin((2 * Math.PI * 1000 * i) / rate) : 0));
}

/** A module of web/ as an inline script; `window[name]` is what it exports. */
function inline(file, name) {
  const code = fs.readFileSync(path.join(root, 'web', file), 'utf8');
  const names = [...code.matchAll(/^export (?:async )?(?:const|function) (\w+)/gm)].map((m) => m[1]);
  return `<script type="module">${code}\nwindow.${name} = { ${names.join(', ')} };</script>`;
}

/** The script of the page. */
function run(SECONDS_, FPS_) {
  const $ = (id) => document.getElementById(id);
  const canvas = $('c');
  const g = canvas.getContext('2d', { alpha: false });
  const data = JSON.parse($('film').textContent);
  const format = window.save.filmFormat();
  const browser = navigator.userAgentData?.brands?.map((b) => `${b.brand} ${b.version}`).join(', ') || navigator.userAgent;
  $('about').textContent = `${browser} | ${location.protocol} | ${format ? format.type : 'ta przeglądarka nie nagrywa filmów'}`;
  if (format?.ext === 'webm') $('webm').hidden = false;
  const short = /Firefox/.test(navigator.userAgent) ? 'firefox' : /Edg/.test(navigator.userAgent) ? 'edge' : /Chrome/.test(navigator.userAgent) ? 'chrome' : /Safari/.test(navigator.userAgent) ? 'safari' : 'inna';
  const device = /iPhone|iPad|Android/.exec(navigator.userAgent)?.[0].toLowerCase() ?? 'komputer';
  const jobs = {
    pomiar: () => ({ draw: (t) => window.pattern(g, Math.round(t * FPS_)), samples: window.tones(8000, SECONDS_), rate: 8000, duration: SECONDS_, fps: FPS_ }),
    film: () => {
      const s = Int16Array.from(atob(data.sound).match(/../gs), (x) => x.charCodeAt(0) | (x.charCodeAt(1) << 8));
      const film = window.film.openFilm(data.film, s, 8000, data.texts, (w, h) => Object.assign(document.createElement('canvas'), { width: w, height: h }));
      return { draw: (t) => window.film.drawFilm(g, film, t), samples: window.film.filmSound(s, 8000, data.film.cuts), rate: 8000, duration: film.duration, fps: window.film.FILM_FPS };
    },
  };
  window.record = async (kind) => {
    const job = jobs[kind]();
    const r = await window.save.recordFilm({ canvas, ...job, progress: (t) => { $('bar').value = t / job.duration; } });
    return { ...r, wanted: Math.ceil(job.duration * job.fps), name: `cw-${kind}-${short}-${device}-${location.protocol === 'file:' ? 'dysk' : 'serwer'}.${r.ext}` };
  };
  for (const kind of ['pomiar', 'film']) {
    if (kind === 'film' && !data.film) { $('film-box').hidden = true; continue; }
    $(`go-${kind}`).onclick = async () => {
      const box = $(`out-${kind}`);
      document.querySelectorAll('button').forEach((b) => { b.disabled = true; });
      box.textContent = 'Nagrywam. Nie zasłaniaj tej karty i nie przełączaj okna.';
      try {
        const r = await window.record(kind);
        const url = URL.createObjectURL(r.blob);
        const link = Object.assign(document.createElement('a'), { href: url, download: r.name, textContent: `Zapisz ${r.name}`, className: 'save' });
        const video = Object.assign(document.createElement('video'), { src: url, controls: true, playsInline: true });
        box.textContent = `Gotowe: ${r.type}, ${(r.blob.size / 1e6).toFixed(1)} MB, narysowane klatki ${r.drawn} z ${r.wanted}.`;
        box.append(link);
        const file = new File([r.blob], r.name, { type: r.blob.type });
        if (navigator.canShare?.({ files: [file] })) {
          const share = Object.assign(document.createElement('button'), { textContent: 'Udostępnij' });
          share.onclick = () => navigator.share({ files: [file] }).catch(() => {});
          box.append(share);
        }
        box.append(video);
      } catch (e) {
        box.textContent = e.name === 'Hidden' ? 'Przerwane, bo karta zniknęła z widoku. Nagraj jeszcze raz.' : `Nie udało się: ${e.name}: ${e.message}`;
      }
      document.querySelectorAll('button').forEach((b) => { b.disabled = false; });
    };
  }
  window.ready = true;
}

/** The HTML of the trial page; `dir` holds `pile-up.json` and `pile-up.wav`, or is not given. */
export function checkPage(dir) {
  const data = {};
  if (dir) {
    data.film = { ...JSON.parse(fs.readFileSync(path.join(dir, 'pile-up.json'), 'utf8')), note: 'Film próbny: znaki zmyślone, dźwięk z symulatora' };
    data.sound = fs.readFileSync(path.join(dir, 'pile-up.wav')).subarray(44).toString('base64');
    data.texts = Object.fromEntries(Object.entries(STRINGS.pl).filter(([k]) => k.startsWith('film_')));
  }
  return `<!DOCTYPE html><html lang="pl"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; media-src blob:; img-src blob: data:">
<title>Próba zapisu filmu</title>
<style>body{font:18px/1.5 system-ui,sans-serif;max-width:44rem;margin:0 auto;padding:1rem;background:#0b1020;color:#eef6fb}button,.save{font:inherit;font-weight:700;padding:.7rem 1.1rem;margin:.4rem .4rem .4rem 0;border:0;border-radius:.6rem;background:#ffc53d;color:#1b1300;display:inline-block;text-decoration:none}button:disabled{opacity:.4}canvas,video{display:block;height:50vh;margin:.6rem 0;background:#000}progress{width:100%}#about{color:#8fa6ba;font-size:.85rem;overflow-wrap:anywhere}section{border-top:1px solid #33456f;padding:.6rem 0}</style></head><body>
<h1>Próba zapisu filmu</h1><p>Strona nagrywa dwa filmy na tym urządzeniu i niczego nie wysyła. Nagranie trwa tyle co film. Nie zasłaniaj karty.</p>
<p id="webm" hidden><b>Ta przeglądarka zapisze WebM, a nie MP4.</b> Część komunikatorów i telefonów go nie otworzy.</p>
<p id="about"></p><progress id="bar" value="0"></progress>
<section><h2>1. Pomiar (10 s)</h2><button id="go-pomiar">Nagraj pomiar</button><div id="out-pomiar"></div></section>
<section id="film-box"><h2>2. Film z łączności (22 s)</h2><button id="go-film">Nagraj film</button><div id="out-film"></div></section>
<canvas id="c" width="1080" height="1920"></canvas>
<script type="application/json" id="film">${JSON.stringify(data).replace(/</g, '\\u003c')}</script>
${inline('film.js', 'film')}
${inline('film-save.js', 'save')}
<script type="module">window.pattern = ${pattern}; window.tones = ${tones}; (${run})(${SECONDS}, ${FPS});</script></body></html>`;
}

/** Measures a recording of the measuring picture: the codecs, how many of its frames are in the file and how far the flashes are from the tones. */
export function measure(file) {
  const ff = (cmd, args) => execFileSync(cmd, ['-v', 'error', ...args], { maxBuffer: 1 << 30 });
  const info = JSON.parse(ff('ffprobe', ['-show_entries', 'stream=codec_type,codec_name,width,height:format=format_name', '-of', 'json', file]));
  const of = (type) => info.streams.find((s) => s.codec_type === type);
  const [video, audio] = [of('video'), of('audio')];
  const result = { video: video?.codec_name, audio: audio?.codec_name, size: `${video?.width}x${video?.height}` };
  if (!video || !audio) return { ...result, frames: 0, worst_ms: Infinity };
  // the times of the frames and of the sound on one clock, that of the file
  const shown = JSON.parse(ff('ffprobe', ['-select_streams', 'v', '-show_entries', 'frame=pts_time', '-of', 'json', file])).frames.map((f) => Number(f.pts_time));
  const px = ff('ffmpeg', ['-i', file, '-map', '0:v', '-fps_mode', 'passthrough', '-enc_time_base', '1:90000', '-vf', `scale=1080:1920,crop=1080:120:0:0,scale=9:1:flags=area,format=gray`, '-f', 'rawvideo', '-']);
  const start = Number(JSON.parse(ff('ffprobe', ['-select_streams', 'a', '-show_entries', 'frame=pts_time', '-read_intervals', '%+1', '-of', 'json', file])).frames[0].pts_time);
  const pcm = ff('ffmpeg', ['-i', file, '-map', '0:a', '-af', 'aresample=async=1', '-ac', '1', '-ar', '48000', '-f', 'f32le', '-']);
  const s = new Float32Array(pcm.buffer.slice(pcm.byteOffset, pcm.byteOffset + (pcm.length & ~3)));
  if (px.length !== 9 * shown.length) throw new Error(`${file}: ${px.length / 9} pictures, ${shown.length} times`);
  const first = new Map(); // the number of a frame: when it is shown first
  shown.forEach((at, i) => { let n = 0; for (let b = 0; b < 9; b++) if (px[9 * i + b] > 127) n |= 1 << b; if (n < SECONDS * FPS && !first.has(n)) first.set(n, at); });
  const beeps = [];
  for (let i = 0, quiet = Infinity; i < s.length; i++) { if (Math.abs(s[i]) > 0.15) { if (quiet > 24000) beeps.push(start + i / 48000); quiet = 0; } else quiet++; }
  const offs = beeps.map((at, k) => { let n = (k + 1) * FPS; while (!first.has(n) && n < SECONDS * FPS) n++; return Math.round(1000 * (first.get(n) - at)); });
  // the first frame stands still while the encoder starts, so the gaps count from the second
  const times = [...first].filter(([n]) => n > 0).map(([, at]) => at).sort((a, b) => a - b);
  const gap = Math.max(...times.slice(1).map((t, i) => t - times[i]));
  const complete = beeps.length === SECONDS - 1 && offs.every(Number.isFinite);
  return { ...result, frames: first.size, of: SECONDS * FPS, longest_gap_ms: Math.round(1000 * gap), offsets_ms: offs, worst_ms: complete ? Math.max(...offs.map(Math.abs)) : Infinity };
}

if (process.argv[1] === import.meta.filename) {
  const [a, ...rest] = process.argv.slice(2);
  if (a === '--measure') {
    for (const f of rest) { const m = measure(f); console.log(path.basename(f), m.frames >= 0.95 * SECONDS * FPS && m.worst_ms <= 50 ? 'OK' : 'NIE', JSON.stringify(m)); }
  } else if (a) { fs.writeFileSync(a, checkPage(rest[0])); console.log(a, fs.statSync(a).size); }
}
