// "Replay of the DX" (FUNC5.3): draws the film of one contact. The same file makes the film on the page and inside the HTML file that the
// program writes (FUNC5.5), so it imports nothing, asks the network for nothing and reads no clock: `drawFilm(g, film, t)` draws the frame of
// the time `t`, always the same one. What is in the film is decided in the decoder (`cw_lang::replay`, SPEC §30); this file decides how it looks.
//
// The data: {v: 1, me, dx, band, wpm, when, cuts, script, note?}; `script` is the JSON of `Script`. The texts from the air are only ever drawn
// with fillText.

export const FILM_W = 1080;
export const FILM_H = 1920;
export const FILM_FPS = 30;
export const FILM_URL = 'sp9eps.github.io/modern-cw-decoder';
/** The texts of the film, keys of web/strings.js. */
export const FILM_TEXTS = ['film_calling', 'film_callers', 'film_will_answer', 'film_answers', 'film_you', 'film_sends', 'film_own_call', 'film_on_air', 'film_others', 'film_try'];

const TOP = 372; // the waterfall, its newest line at the bottom
const BOTTOM = 1346;
const PX_S = 120; // the film goes up so many pixels a second
const EDGE = 60;
const GOLD = '#ffc53d';
const GOLD_LIGHT = '#ffe49a';
const INK = '#eef6fb';
const DIM = '#8fa6ba';
const DX_INK = '#7fe3f2';
const BACK = '#060914';
const DARK = '#1b1300';
// "Cw film": the font that whoever shows the film loads for Japanese, Chinese and Korean before the first frame
const SANS = 'Inter, "Segoe UI", system-ui, "Noto Sans", "Cw film", sans-serif';
const MONO = '"JetBrains Mono", Consolas, "DejaVu Sans Mono", ui-monospace, monospace';
const SIZE = { dx: 58, own: 58, other: 38 };
const LETTER_W = 0.62; // the width of a letter of MONO against its size (rounded up)
const LETTER_H = 0.78; // the least distance between two letters one under the other

const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
const ramp = (t, a, b) => clamp((t - a) / (b - a));
const easeOut = (x) => 1 - (1 - x) ** 3;
const easeBoth = (x) => x * x * (3 - 2 * x);

/** The sound of the film: 10 ms of silence-to-sound at both ends and at each side of a cut, a fade at the end, the loudest sample at 0.85. */
export function filmSound(samples, rate, cuts) {
  const out = new Float32Array(samples.length);
  let peak = 0;
  for (const x of samples) peak = Math.max(peak, Math.abs(x));
  if (!peak) return out;
  const edges = [0, ...cuts.map((c) => Math.round(c * rate)), samples.length];
  const soft = Math.round(0.01 * rate);
  const last = 0.4 * rate;
  for (let k = 0; k + 1 < edges.length; k++) {
    for (let i = edges[k]; i < edges[k + 1]; i++) {
      const edge = Math.min((i - edges[k]) / soft, (edges[k + 1] - 1 - i) / soft, 1);
      out[i] = (samples[i] / peak) * 0.85 * edge * Math.min(1, (samples.length - i) / last);
    }
  }
  return out;
}

/** In-place radix-2 FFT of a power-of-two length. */
function fft(re, im) {
  const n = re.length;
  for (let i = 1, j = 0; i < n; i++) {
    let bit = n >> 1;
    for (; j & bit; bit >>= 1) j ^= bit;
    j ^= bit;
    if (i < j) { [re[i], re[j]] = [re[j], re[i]]; [im[i], im[j]] = [im[j], im[i]]; }
  }
  for (let len = 2; len <= n; len <<= 1) {
    const half = len >> 1;
    for (let k = 0; k < half; k++) {
      const c = Math.cos((-2 * Math.PI * k) / len);
      const s = Math.sin((-2 * Math.PI * k) / len);
      for (let i = k; i < n; i += len) {
        const j = i + half;
        const x = re[j] * c - im[j] * s;
        const y = re[j] * s + im[j] * c;
        re[j] = re[i] - x; im[j] = im[i] - y;
        re[i] += x; im[i] += y;
      }
    }
  }
}

const STOPS = [[0, 6, 9, 20], [0.18, 10, 26, 58], [0.42, 17, 84, 140], [0.68, 52, 176, 206], [0.88, 190, 240, 236], [1, 255, 255, 255]];

/** The picture of the sound: one row for each pixel of the film's time, `w` columns from `lo` to `hi` Hz, RGBA. */
export function waterfallPixels(samples, rate, lo, hi, w) {
  const n = 2048;
  const win = Math.round(0.045 * rate);
  const h = Math.max(1, Math.round((samples.length / rate) * PX_S));
  const db = new Float32Array(w * h);
  const re = new Float64Array(n);
  const im = new Float64Array(n);
  for (let y = 0; y < h; y++) {
    re.fill(0); im.fill(0);
    const from = Math.round((y / PX_S) * rate) - (win >> 1);
    for (let i = 0; i < win; i++) re[i] = (samples[from + i] ?? 0) * (0.5 - 0.5 * Math.cos((2 * Math.PI * i) / win));
    fft(re, im);
    for (let x = 0; x < w; x++) {
      const pos = ((lo + ((x + 0.5) / w) * (hi - lo)) * n) / rate;
      const k = Math.floor(pos);
      const a = Math.hypot(re[k], im[k]);
      db[y * w + x] = 20 * Math.log10(a + (Math.hypot(re[k + 1], im[k + 1]) - a) * (pos - k) + 1e-6);
    }
  }
  // from a little above the noise to the strongest signal, at least 24 dB; the rows of a muted receiver say nothing about the noise
  const some = (list, q) => Float32Array.from(list).sort()[Math.floor(q * (list.length - 1))];
  const rows = [];
  for (let y = 0; y < h; y += 4) rows.push(some(db.subarray(y * w, (y + 1) * w), 0.6));
  const noise = some(rows, 0.5);
  const top = Math.max(some(db.filter((_, i) => i % 7 === 0), 0.998), noise + 24);
  const px = new Uint8ClampedArray(4 * w * h);
  for (let i = 0; i < w * h; i++) {
    const v = clamp((db[i] - noise - 2) / (top - noise - 2)) ** 1.15;
    let k = 1;
    while (k < STOPS.length - 1 && STOPS[k][0] < v) k++;
    const [a, b] = [STOPS[k - 1], STOPS[k]];
    const f = (v - a[0]) / (b[0] - a[0]);
    for (let c = 1; c < 4; c++) px[4 * i + c - 1] = a[c] + (b[c] - a[c]) * f;
    px[4 * i + 3] = 255;
  }
  return { w, h, px };
}

/** Places at least `gap` apart in the order of `want`, as close to it as can be (letters in the way of each other share the way). */
export function spread(want, gap) {
  const groups = [];
  want.forEach((x, i) => {
    groups.push({ sum: x - i * gap, n: 1 });
    while (groups.length > 1) {
      const [a, b] = groups.slice(-2);
      if (a.sum / a.n <= b.sum / b.n) break;
      groups.splice(-2, 2, { sum: a.sum + b.sum, n: a.n + b.n });
    }
  });
  return groups.flatMap((g) => Array(g.n).fill(g.sum / g.n)).map((x, i) => x + i * gap);
}

/** Where every letter of the waterfall stands: `x` px, `at` film seconds of its middle. Words that would cover another one are left out. */
export function placeLetters(script, xOf) {
  const words = [];
  const hz = xOf(1) - xOf(0); // the letters stand beside the trace, which is the wider the narrower the band
  for (const voice of ['dx', 'own', 'other']) {
    const mine = script.letters.map((l, i) => ({ ...l, i })).filter((l) => l.voice === voice && (voice !== 'other' || l.call));
    const size = SIZE[voice];
    const gap = (size * LETTER_H) / PX_S;
    // the letters of the DX are one line from the first to the last, those of another station one for each word
    const lines = voice === 'other' ? [...Map.groupBy(mine, (l) => l.word).values()] : [mine];
    for (const line of lines) {
      const at = spread(line.map((l) => (l.t0 + l.t1) / 2), gap);
      const put = line.map((l, k) => ({ i: l.i, text: l.text, voice, size, at: at[k], shown: l.t1, word: l.word, sure: l.confidence >= 0.6, hz: l.hz }));
      for (const w of Map.groupBy(put, (l) => l.word).values()) {
        const x = xOf(w[0].hz) + (voice === 'other' ? Math.max(13, 32 * hz) : Math.max(22, 48 * hz));
        const wide = Math.max(...w.map((l) => [...l.text].length)) * size * LETTER_W;
        const left = Math.min(x, FILM_W - 8 - wide);
        for (const l of w) l.x = left + (size * LETTER_W) / 2;
        words.push({ letters: w, left, right: left + wide, from: w[0].at - gap / 2, to: w[w.length - 1].at + gap / 2 });
      }
    }
  }
  const kept = [];
  for (const w of words) if (!kept.some((k) => k.left < w.right && w.left < k.right && k.from < w.to - 1e-9 && w.from < k.to - 1e-9)) kept.push(w);
  return kept.flatMap((w) => w.letters);
}

/** The band of the picture, Hz: all tones with some room; at least 700 Hz, so a DX alone has a wide trace. */
export function filmBand(script) {
  const tones = [script.dx_hz];
  if (script.callers) for (const l of script.letters) if (l.voice === 'other' && l.call) tones.push(l.hz);
  let lo = Math.min(...tones) - 160;
  let hi = Math.max(...tones) + 260;
  if (hi - lo < 700) [lo, hi] = [script.dx_hz - 350, script.dx_hz + 350];
  const up = Math.max(0, 100 - lo);
  return [lo + up, Math.min(3900, hi + up)];
}

/**
 * Prepares a film. `samples` is its sound (without the end card), `texts` the strings of FILM_TEXTS, `canvas(w, h)` makes an empty canvas,
 * `ready` is the `picture` of the same sound from an earlier call.
 */
export function openFilm(data, samples, rate, texts, canvas, ready = null) {
  const s = data.script;
  const [lo, hi] = filmBand(s);
  let picture = ready;
  if (!picture) {
    const wf = waterfallPixels(samples, rate, lo, hi, FILM_W / 2);
    picture = canvas(wf.w, wf.h);
    picture.getContext('2d').putImageData(new ImageData(wf.px, wf.w, wf.h), 0, 0);
  }
  const scene = (kind) => s.scenes.find((x) => x.kind === kind);
  const xOf = (hz) => ((hz - lo) / (hi - lo)) * FILM_W;
  const own = new Set(s.slots.map((x) => x.letter));
  const dxLetters = s.letters.map((l, i) => ({ ...l, i })).filter((l) => l.voice === 'dx');
  return {
    data, script: s, texts, picture, xOf, own,
    letters: placeLetters(s, xOf),
    duration: s.film_s,
    first: Math.min((scene('answer') ?? scene('own_call')).t0, scene('own_call').t0),
    call: scene('own_call'),
    end: scene('end_card').t0,
    after: dxLetters.filter((l) => l.t0 >= scene('own_call').t1 - 1e-6),
    dx: data.dx || 'DX',
  };
}

const say = (film, key, ...args) => args.reduce((x, a) => x.replace('{}', () => a), film.texts[key]);

function font(g, size, weight, family) { g.font = `${weight} ${size}px ${family}`; }

/** Draws a line of text not wider than `max`: a longer one gets smaller letters. Returns the size used. */
function line(g, text, x, y, size, weight, color, { align = 'left', family = SANS, max = FILM_W - 2 * EDGE } = {}) {
  font(g, size, weight, family);
  const w = g.measureText(text).width;
  const fit = w > max ? Math.floor((size * max) / w) : size;
  if (fit !== size) font(g, fit, weight, family);
  g.fillStyle = color;
  g.textAlign = align;
  g.textBaseline = 'alphabetic';
  g.fillText(text, x, y);
  return fit;
}

function box(g, x, y, w, h, r) { g.beginPath(); g.roundRect(x, y, w, h, r); }

function head(g, film, t) {
  const { first, call, end, script, data, dx } = film;
  const before = 1 - ramp(t, first - 0.35, first - 0.05);
  const during = ramp(t, first - 0.05, first + 0.25) * (1 - ramp(t, call.t1 - 0.05, call.t1 + 0.05));
  const done = ramp(t, call.t1, call.t1 + 0.12) * (1 - ramp(t, end, end + 0.4));
  if (before > 0) {
    g.globalAlpha = before;
    line(g, script.callers ? say(film, 'film_callers', script.callers) : say(film, 'film_calling', data.me), EDGE, 214, 76, 900, INK);
    g.globalAlpha = before * easeOut(ramp(t, 0.5, 1));
    line(g, say(film, 'film_will_answer', dx), EDGE, 308, 76, 900, DX_INK);
  }
  if (during > 0) {
    g.globalAlpha = during;
    line(g, dx, EDGE, 214, 76, 900, DX_INK);
    line(g, say(film, 'film_answers'), EDGE, 308, 76, 900, INK);
  }
  if (done > 0) {
    const k = 1 + 0.35 * (1 - ramp(t, call.t1, call.t1 + 0.35)) ** 3;
    g.globalAlpha = done;
    g.save(); g.translate(EDGE, 300); g.scale(k, k);
    line(g, say(film, 'film_you'), 0, 0, 170, 900, GOLD, { max: (FILM_W - 2 * EDGE) / 1.35 });
    g.restore();
  }
  g.globalAlpha = 1;
}

function band(g, film, t) {
  const { script, picture, xOf, own, first, data } = film;
  const h = BOTTOM - TOP;
  const yOf = (q) => BOTTOM - (t - q) * PX_S;
  g.save();
  g.beginPath(); g.rect(0, TOP, FILM_W, h); g.clip();
  g.imageSmoothingEnabled = true;
  g.drawImage(picture, 0, yOf(0), FILM_W, picture.height);
  g.fillStyle = BACK;
  if (yOf(0) > TOP) g.fillRect(0, TOP, FILM_W, yOf(0) - TOP);
  // the others step back when the DX answers
  const back = script.callers ? easeBoth(ramp(t, first, first + 0.5)) : 0;
  const x = xOf(script.dx_hz) + Math.max(22, 48 * (xOf(1) - xOf(0))) + SIZE.dx;
  if (back > 0) { g.fillStyle = `rgba(6,9,20,${0.55 * back})`; g.fillRect(x, TOP, FILM_W - x, h); }
  for (const [a, b] of script.own_tx) {
    if (t < a) continue;
    const y0 = yOf(a);
    const y1 = Math.min(BOTTOM, yOf(b));
    g.fillStyle = 'rgba(255,197,61,.13)'; g.fillRect(0, y0, FILM_W, y1 - y0);
    g.fillStyle = GOLD; g.fillRect(0, y0, FILM_W, 2);
    if (y1 < BOTTOM) g.fillRect(0, y1 - 2, FILM_W, 2);
    if (y1 - y0 > 56) line(g, say(film, 'film_on_air'), FILM_W - 40, (y0 + y1) / 2 + 14, 40, 800, GOLD, { align: 'right', max: 460 });
  }
  g.save();
  g.setLineDash([14, 12]); g.lineWidth = 4; g.strokeStyle = DIM;
  for (const c of data.cuts) if (t >= c) { g.beginPath(); g.moveTo(0, yOf(c)); g.lineTo(FILM_W, yOf(c)); g.stroke(); }
  g.restore();
  for (const l of film.letters) {
    const y = yOf(l.at);
    if (t < l.shown || y < TOP - l.size) continue;
    const pop = 1 + 0.9 * (1 - ramp(t, l.shown, l.shown + 0.22)) ** 2;
    g.save();
    g.globalAlpha = ramp(y, TOP, TOP + 140) * (l.sure ? 1 : 0.55) * (l.voice === 'other' ? 1 - 0.62 * back : 1);
    g.translate(l.x, y); g.scale(pop, pop);
    // a dark edge, not a blurred shadow: a browser does not draw that one the same way every time
    font(g, l.size, 800, MONO); g.textAlign = 'center'; g.lineJoin = 'round'; g.lineWidth = 8; g.strokeStyle = 'rgba(6,9,20,.85)'; g.strokeText(l.text, 0, l.size * 0.36);
    line(g, l.text, 0, l.size * 0.36, l.size, 800, own.has(l.i) || l.voice === 'own' ? GOLD : l.voice === 'dx' ? '#ffffff' : '#d8f3f7', { align: 'center', family: MONO });
    g.restore();
  }
  g.restore();
  g.fillStyle = 'rgba(127,227,242,.55)'; g.fillRect(0, BOTTOM, FILM_W, 3);
}

/** The boxes of the own callsign: `x` of the first, width, step and the size of a letter. 3 to 12 letters fit in the width of the film. */
export function slotBoxes(n) {
  const gap = n > 8 ? 10 : 16;
  const w = Math.min(196, (FILM_W - 2 * EDGE - gap * (n - 1)) / n);
  return { x: (FILM_W - n * w - gap * (n - 1)) / 2, w, step: w + gap, size: Math.min(130, Math.floor(w / LETTER_W) - 8) };
}

function slots(g, film, t) {
  const { script, call, after, first, dx } = film;
  const b = slotBoxes(script.slots.length);
  const y = 1458;
  const h = 196;
  const done = t >= call.t1;
  line(g, t >= first && !done ? say(film, 'film_sends', dx) : say(film, 'film_own_call'), EDGE, y - 28, 34, 800, done ? GOLD : DIM);
  script.slots.forEach((s, i) => {
    const l = script.letters[s.letter];
    const read = l && t >= l.t1;
    const k = read ? 1 + 0.22 * (1 - ramp(t, l.t1, l.t1 + 0.3)) ** 2 : 1;
    g.save();
    g.translate(b.x + i * b.step + b.w / 2, y + h / 2); g.scale(k, k);
    box(g, -b.w / 2, -h / 2, b.w, h, 26); g.fillStyle = '#0f1730'; g.fill();
    if (l && t > l.t0) {
      const f = ramp(t, l.t0, l.t1);
      g.save(); g.clip(); g.fillStyle = read ? GOLD : 'rgba(255,197,61,.28)'; g.fillRect(-b.w / 2, h / 2 - h * f, b.w, h); g.restore();
    }
    // a letter that was not read keeps an empty box with a broken line
    if (!l && done) g.setLineDash([12, 10]);
    box(g, -b.w / 2, -h / 2, b.w, h, 26); g.lineWidth = 3; g.strokeStyle = read ? GOLD_LIGHT : '#2a3a60'; g.stroke();
    line(g, s.text, 0, b.size * 0.36, b.size, 800, read ? DARK : '#3a4c76', { align: 'center', family: MONO });
    g.restore();
  });
  // what the DX sends after the callsign, as it was read
  let text = '';
  after.forEach((l, i) => { if (t >= l.t1) text += (i && l.word !== after[i - 1].word ? ' ' : '') + l.text; });
  if (text) {
    line(g, dx, EDGE, y + h + 46, 28, 800, DIM);
    line(g, text, EDGE, y + h + 118, 72, 800, '#ffffff', { family: MONO });
  }
}

const noise = (i) => { const x = Math.sin(i * 127.1 + 311.7) * 43758.5453; return x - Math.floor(x); };

function burst(g, film, t) {
  const u = t - film.call.t1;
  if (u < 0 || u > 2.2) return;
  g.fillStyle = `rgba(255,214,110,${0.62 * (1 - ramp(u, 0, 0.55)) ** 2})`; g.fillRect(0, 0, FILM_W, FILM_H);
  g.save();
  for (let i = 0; i < 90; i++) {
    const a = -Math.PI * (0.08 + 0.84 * noise(i));
    const v = 520 + 980 * noise(i + 500);
    const size = 6 + 12 * noise(i + 900);
    const q = u / (1.1 + noise(i + 70));
    if (q >= 1) continue;
    g.save(); g.globalAlpha = 1 - q;
    g.translate(540 + Math.cos(a) * v * u * 0.8, 1536 + Math.sin(a) * v * u + 760 * u * u); g.rotate(u * 8 * (noise(i + 33) - 0.5) + i);
    g.fillStyle = i % 4 === 0 ? DX_INK : i % 3 === 0 ? '#fff' : GOLD; g.fillRect(-size / 2, -size / 4, size, size / 2);
    g.restore();
  }
  g.restore();
}

function endCard(g, film, t) {
  const { data, script, end, dx, after } = film;
  const a = easeBoth(ramp(t, end, end + 0.45));
  if (a <= 0) return;
  g.globalAlpha = a; g.fillStyle = BACK; g.fillRect(0, 0, FILM_W, FILM_H);
  const glow = g.createRadialGradient(540, 820, 60, 540, 820, 900);
  glow.addColorStop(0, 'rgba(255,197,61,.20)'); glow.addColorStop(1, 'rgba(255,197,61,0)');
  g.fillStyle = glow; g.fillRect(0, 0, FILM_W, FILM_H);
  const part = (k, draw) => { const q = easeOut(ramp(t, end + 0.2 + k * 0.12, end + 0.6 + k * 0.12)); g.globalAlpha = a * q; g.save(); g.translate(0, 34 * (1 - q)); draw(); g.restore(); };
  const mid = { align: 'center' };
  // the report between the callsigns only when it was read
  const report = [...Map.groupBy(after, (l) => l.word).values()].map((w) => w.map((l) => l.text).join('')).find((w) => /^[1-5][1-9N][1-9N]$/.test(w));
  part(0, () => line(g, data.me, 540, 640, 190, 900, GOLD, mid));
  part(1, () => {
    g.strokeStyle = '#33456f'; g.lineWidth = 4; g.beginPath(); g.moveTo(240, 732);
    if (report) { g.lineTo(452, 732); g.moveTo(628, 732); }
    g.lineTo(840, 732); g.stroke();
    if (report) line(g, report, 540, 752, 56, 800, DIM, { align: 'center', family: MONO });
  });
  part(2, () => line(g, dx, 540, 930, 190, 900, DX_INK, mid));
  part(3, () => {
    line(g, [data.band, 'CW', data.wpm && `${Math.round(data.wpm)} WPM`].filter(Boolean).join('  ·  '), 540, 1056, 46, 600, INK, mid);
    if (data.when) line(g, data.when, 540, 1122, 46, 600, INK, mid);
  });
  if (script.callers) part(4, () => line(g, say(film, 'film_others', script.callers), 540, 1236, 42, 500, DIM, mid));
  part(5, () => {
    line(g, 'Modern CW Decoder', 540, 1476, 54, 800, INK, mid);
    line(g, say(film, 'film_try'), 540, 1550, 36, 500, DIM, mid);
    line(g, FILM_URL, 540, 1608, 42, 700, DX_INK, mid);
  });
  g.globalAlpha = 1;
}

/** Draws the frame of the film time `t` (seconds) on the 2D context `g` of a canvas of FILM_W x FILM_H. */
export function drawFilm(g, film, t) {
  g.setTransform(1, 0, 0, 1, 0, 0); g.globalAlpha = 1; g.setLineDash([]);
  g.fillStyle = BACK; g.fillRect(0, 0, FILM_W, FILM_H);
  const u = t - film.call.t1;
  const shake = u > 0 && u < 0.35 ? (1 - u / 0.35) * 14 : 0;
  g.save(); g.translate(Math.sin(t * 90) * shake, Math.cos(t * 77) * shake);
  // the picture is still while the end card comes
  const now = Math.min(t, film.end);
  band(g, film, now); head(g, film, t); slots(g, film, now); burst(g, film, t);
  g.restore();
  endCard(g, film, t);
  if (film.data.note) line(g, film.data.note, 540, FILM_H - 60, 32, 600, DIM, { align: 'center' });
  g.globalAlpha = 1;
}
