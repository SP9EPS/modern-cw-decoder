// The decoded letters on the waterfall: on the traces of the horizontal view (FUNC6.3), and as whole words beside the traces of the vertical one (FUNC6.4).
// What the page asks the decoder for, and how it draws the answer. Which letters stand there, and where, is decided in the decoder
// (`cw_lang::wf_letters`, SPEC §29). The program draws them the same way (crates/cw-app/src/wf_letters_ui.rs): testdata/ui/wf-letter-looks.json and
// testdata/ui/wf-vertical.json hold the numbers, the colours and the places of both.

/** The size of the letters, CSS pixels. */
export const LETTER_PX = 12;
/** The height of a letter with the free line around it, CSS pixels. */
export const LETTER_H = 13.2;
/** The height of the letters alone, CSS pixels: a pointer this near a word is on it. The trace of another station right beside a word stays free. */
export const LETTER_HIT = 9;
/** Two stations whose traces are closer than this do not both show their letters, CSS pixels: a letter (8.75) and the outline around it (1.75). Nearer, the outline of one would cut into the other. */
export const LETTER_ROW = 10.5;
/** The width of the outline of a letter, CSS pixels: half of it is outside the letter. No ground under it, so that a trace is seen between the letters. */
export const LETTER_EDGE = 3.5;
/** A picture smaller than this shows no letters, CSS pixels (a hidden one has no size at all). */
export const LETTER_MIN_W = 80;
export const LETTER_MIN_H = 40;
/** Words whose tone is this near that of a station are its words, Hz: half of the reach of a click. */
const SAME_TONE_HZ = 15;
/** The height of a line of words of the vertical picture, CSS pixels, and the least distance of its middle from the top edge. */
export const LINE_H = 14;
export const LINE_TOP = LINE_H / 2;

// The colours of the text, for the ground of a picture: `plain`, `call`, `own` (on `ownBack`, in a frame of its own colour), `dim` for a letter the decoder
// is not sure of, and `edge`, the outline. The callsigns of the dark palette stand on the dark picture of the light theme too.
const DARK = { plain: '#ffffff', call: '#60caff', own: '#ffd479', ownBack: '#4a3305', dim: '#9cacc0', edge: '#020610' };
const CONTRAST = { plain: '#ffffff', call: '#5ce1ff', own: '#ffff4d', ownBack: '#3d3300', dim: '#f2f2f2', edge: '#000000' };
// at night the letters are brighter than in the text: there the plain ones have the amber of the traces, and the callsigns are too close to them
const NIGHT = { plain: '#ecc8a4', call: '#f0c060', own: '#f0c060', ownBack: '#3a2806', dim: '#aa7d4e', edge: '#0a0602' };
// the look with dark signals on a light ground, and the same picture in amber
const PAPER = { plain: '#12234a', call: '#005a95', own: '#794600', ownBack: '#ffe7a8', dim: '#526579', edge: '#f5f2ea' };
const PAPER_NIGHT = { plain: '#1c1006', call: '#5a1f00', own: '#f0c060', ownBack: '#3a2806', dim: '#523a22', edge: '#d08c50' };

/** The colours of the letters in the theme of the page; `lightLook`: the look of the picture is dark on light. */
export function letterInks(theme, lightLook) {
  if (lightLook) return theme === 'night' ? PAPER_NIGHT : PAPER;
  return theme === 'night' ? NIGHT : theme === 'contrast' ? CONTRAST : DARK;
}

/** The font of the letters at `dpr` canvas pixels a CSS pixel; the ones the decoder is not sure of are slanted, as in the text. */
export function letterFont(dpr, slanted = false) {
  return `${slanted ? 'italic ' : ''}600 ${LETTER_PX * dpr}px ui-monospace, Consolas, monospace`;
}

/**
 * What the letters stand on (the `picture` of `cw_web::letters`): `w` by `h` CSS pixels that show `across` columns and the tones from `loHz` (top) to
 * `hiHz`, with letters `charW` wide; `choices` are the settings of the operator. `null` when the picture shows none.
 */
export function letterAsk({ w, h, loHz, hiHz, across, charW, choices }) {
  if (!choices || !(w >= LETTER_MIN_W) || !(h >= LETTER_MIN_H) || !(charW > 0) || !(hiHz > loHz)) return null;
  return { letter_cols: (charW * across) / w, height: h, lo_hz: loHz, hi_hz: hiHz, letter_h: LETTER_H, row_h: LETTER_ROW, ...choices };
}

/**
 * Where the words stand, in whole canvas pixels: `{kind, hz, x, y, w, letters: [{dx, w, text, dim, slanted}]}` with `hz` the tone of the station, `x` the
 * left edge of the first letter, `w` the width up to the right edge of the last one, `dx` the left edge of a letter from `x`, and `y` the middle of the
 * height. `box` is the picture `{x, y, w, h}`, which shows `across` columns; `place(at_s)` is the column of a time (null: it is not known); `charW` the
 * width of a letter. The letters of a word keep their distances while the picture moves, so that none trembles beside its neighbour. A word that is not
 * on the picture is left out. A letter the decoder is not sure of is dim and slanted, as in the text; a `?` in place of one that it could not read is
 * dim and upright.
 */
export function letterSpots(words, { box, across, place, charW, dpr }) {
  const step = box.w / across;
  const out = [];
  for (const word of words) {
    const column = place(word.at_s);
    if (column === null || word.letters.length === 0) continue;
    const lefts = word.letters.map((l) => Math.round(l.ahead * step - (charW * l.text.length) / 2));
    const x = Math.round(box.x + column * step) + lefts[0];
    const letters = word.letters.map((l, i) => ({ dx: lefts[i] - lefts[0], w: charW * l.text.length, text: l.text, dim: l.uncertain, slanted: l.uncertain && l.text !== '?' }));
    const last = letters[letters.length - 1];
    const w = last.dx + last.w;
    if (x + w >= box.x && x <= box.x + box.w) out.push({ kind: word.kind, hz: word.hz, x, y: Math.round(box.y + word.y * dpr), w, letters });
  }
  return out;
}

/**
 * What the lines of words of the vertical picture stand on (the `lines` of `cw_web::letters`): `w` by `h` CSS pixels that show `rows` rows and the tones
 * from `loHz` (left) to `hiHz`, with letters `charW` wide. `null` when the picture shows none.
 */
export function lineAsk({ w, h, loHz, hiHz, rows, charW, choices }) {
  if (!choices || !(w >= LETTER_MIN_W) || !(h >= LETTER_MIN_H) || !(charW > 0) || !(hiHz > loHz)) return null;
  return { letter_w: charW, width: w, lo_hz: loHz, hi_hz: hiHz, row_h: h / rows, ...choices };
}

/**
 * Where the lines of the decoder (in the order in which they were begun) stand on a picture `height` CSS pixels high: `[number of the line, middle of its
 * height]`, CSS pixels from the top edge. `depth(at_s)` says how far a time is below that edge (null: it is not known), `rowH` is the height of a row and
 * `letterW` the width of a letter. A line that would touch one of the boxes `taken` (`[left, top, right, bottom]`: the labels, the marks at the scale) is
 * left out, and so is one that would stand over a line before it: at the top edge it waits until that one has gone on. The twin of `line_places` in
 * `cw_lang::wf_letters`.
 */
export function linePlaces(lines, { letterW, rowH, height }, taken, depth) {
  const drawn = [];
  const out = [];
  lines.forEach((line, i) => {
    const deep = depth(line.at_s);
    if (deep === null) return;
    const y = Math.max(LINE_TOP, deep - line.ahead * rowH);
    const [top, bottom] = [y - LINE_H / 2, y + LINE_H / 2];
    if (!(top <= height)) return;
    const letters = line.words.reduce((sum, word) => sum + 1 + word.letters.reduce((n, l) => n + l.text.length, 0), -1);
    const [left, right] = [line.x, line.x + letters * letterW];
    const free = (b, play) => left >= b[2] || right <= b[0] || top >= b[3] - play || bottom <= b[1] + play;
    // a picture has whole rows, so two lines stand a step apart only to the nearest row; the letters are lower than their lines by more than that
    if (!taken.every((b) => free(b, 1e-6)) || !drawn.every((b) => free(b, rowH))) return;
    drawn.push([left, top, right, bottom]);
    out.push([i, y]);
  });
  return out;
}

/**
 * Where the words of the `lines` stand, in whole canvas pixels, as `letterSpots` says it; `places` are those of `linePlaces`, and the picture begins at
 * `box.x`, `box.y`. `hit` is the box in which the pointer is on the word, its width from `x` and its height around `y`: the space before the next word is
 * a part of it and the lines of a station touch, so a click in its text always means it.
 */
export function lineSpots(lines, places, { box, letterW, dpr }) {
  const out = [];
  for (const [i, at] of places) {
    const line = lines[i];
    const place = (letters) => Math.round(box.x + (line.x + letters * letterW) * dpr);
    let before = 0; // letters of the line, with the spaces
    line.words.forEach((word, k) => {
      const x = place(before);
      let n = 0;
      const letters = word.letters.map(({ text, uncertain }) => {
        const letter = { dx: Math.round(n * letterW * dpr), w: text.length * letterW * dpr, text, dim: uncertain, slanted: uncertain && text !== '?' };
        n += text.length;
        return letter;
      });
      before += n + 1;
      const w = n * letterW * dpr;
      out.push({ kind: word.kind, hz: word.hz, x, y: Math.round(box.y + at * dpr), w, hit: [k + 1 === line.words.length ? w : place(before) - x, LINE_H * dpr], letters });
    });
  }
  return out;
}

/** Whether the words of the station of the tone `hz`, whose trace stands at `x`, are on the left of it: the last one before the right edge writes there. */
export function leftOfTrace(spots, hz, x) {
  return spots.some((s) => Math.abs(s.hz - hz) < SAME_TONE_HZ && s.x + s.w <= x);
}

/** The word of `spots` under the point `x`, `y` (canvas pixels), or null; where two words meet, the nearer one. A click there means its `hz`. */
export function spotAt(spots, x, y, dpr) {
  let found = null;
  for (const s of spots) {
    const far = Math.abs(y - s.y);
    // on a trace only the letters are the word; the box of the own callsign hides what is under it, so all of it is the word
    const [wide, high] = s.hit ?? [s.w, (s.kind === 'own' ? LETTER_H : LETTER_HIT) * dpr];
    if (x < s.x || x > s.x + wide || far > high / 2) continue;
    if (!found || far < Math.abs(y - found.y)) found = s;
  }
  return found;
}

/**
 * Draws the words of the picture. Text with an outline is slow to draw, and a word stands on the picture for half a minute: each is drawn once, on a
 * canvas of its own, which is then copied to its place (840 letters of ten stations: 0.5 ms a frame, not 3 ms).
 */
export class LetterPainter {
  constructor() {
    this.pictures = new Map(); // by what the word looks like: only the words of the last frame
  }

  /** Draws `spots` (of `letterSpots` or `lineSpots`) over the picture `box` in the colours `ink`, and nothing outside it. */
  paint(ctx, spots, box, ink, dpr) {
    const now = new Map();
    ctx.save();
    ctx.beginPath();
    ctx.rect(box.x, box.y, box.w, box.h);
    ctx.clip();
    for (const s of spots) {
      const key = `${dpr} ${ink.plain} ${ink.edge} ${s.kind} ${s.letters.map((l) => `${l.dx}${l.text}${l.dim ? 'd' : ''}${l.slanted ? 's' : ''}`).join(' ')}`;
      const picture = now.get(key) || this.pictures.get(key) || wordPicture(s, ink, dpr);
      now.set(key, picture);
      ctx.drawImage(picture.img, s.x - picture.pad, s.y - picture.img.height / 2);
    }
    ctx.restore();
    this.pictures = now;
  }
}

/** A word on a canvas of its own: its first letter begins `pad` pixels from the left and the middle of the letters is the middle of the canvas. */
function wordPicture({ kind, w, letters }, ink, dpr) {
  const own = kind === 'own';
  const pad = Math.ceil(LETTER_EDGE * dpr); // the outline, the frame, the top of a slanted letter
  const half = Math.round((LETTER_H / 2) * dpr);
  const img = document.createElement('canvas');
  img.width = Math.ceil(w) + 2 * pad;
  img.height = 2 * (half + pad);
  const g = img.getContext('2d');
  const y = img.height / 2;
  if (own) {
    // the own callsign is one box, however far its letters are from each other
    const left = pad - 2 * dpr;
    const width = Math.round(w + 4 * dpr);
    g.fillStyle = ink.ownBack;
    g.fillRect(left, y - half, width, 2 * half);
    g.strokeStyle = ink.own;
    g.lineWidth = dpr;
    g.strokeRect(left + dpr / 2, y - half + dpr / 2, width - dpr, 2 * half - dpr);
  }
  g.textBaseline = 'middle';
  g.lineJoin = 'round';
  g.lineWidth = LETTER_EDGE * dpr;
  g.strokeStyle = ink.edge;
  // all outlines first, so that none covers a part of the letter before it
  if (!own) {
    for (const l of letters) {
      g.font = letterFont(dpr, l.slanted);
      g.strokeText(l.text, pad + l.dx, y);
    }
  }
  for (const l of letters) {
    g.font = letterFont(dpr, l.slanted);
    g.fillStyle = l.dim && !own ? ink.dim : ink[kind];
    g.fillText(l.text, pad + l.dx, y);
  }
  return { img, pad };
}
