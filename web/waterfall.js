// The waterfall: draws RGBA rows made by the decoder (cw-web, the palette of the desktop window),
// the frequency axis, the channel markers and the tuning band. It computes nothing about
// frequencies itself except the linear map of the geometry the decoder supplied; the rounding of
// a click and the wheel steps come from the decoder (see app.js).
import { placeFloors, MAX_FLOORS } from './wflabel.js';
import { ageFrac, timeAt } from './magnify.js';
import { LevelHistory, ColumnTimes, COLUMN_S, ROWS, HALF_ROW_S, timeTicks, timeStepS, speedGroup, columnSeconds, SPEED_MIN, SPEED_MAX, flashColours, FLASH_V_TOP } from './waterfall-levels.js';
import { DEFAULT_STYLE } from './waterfall-looks.js';
import { FinePicture, addGestures, stepAside, stepView, viewOnTone, wheelView } from './waterfall-zoom.js';
import { Follower, SPAN_VIEWS, followFrom, holdTones, khzDecimals, tickStep, viewName, viewTicks } from './zoom.js';
import { ColumnLog, STEP_PART, NARROW_MARK, DialLog, dialElsewhere, toneNow, ageClock, placeColumns, stoppedPicture } from './waterfall-back.js';
import { LetterPainter, LINE_H, leftOfTrace, letterAsk, letterFont, letterInks, letterSpots, lineAsk, linePlaces, lineSpots, spotAt } from './wf-letters.js';

const AXIS_H = 18;
// a station of the queue "Next Best Station" (M50, T50.4) has its line in this colour (not the red of the channels, not the alarm colour)
// and its place before the label: [1], [2], [3], [P]
const QUEUE_COLOR = '#3fb950';
function queueMark(tag) {
  return `[${tag}]`;
}
function tagged(m, text) {
  return m.tag ? `${queueMark(m.tag)} ${text}` : text;
}

/** The backing and the ink of a text on the picture: dark on light in the light look, in amber at night as its picture (as `label_colours` of the program). */
export function plateLook(ink, light, night) {
  if (!light) return ['rgba(0,0,0,0.6)', ink];
  return night ? ['rgba(208,140,80,0.88)', '#1c1006'] : ['rgba(255,255,255,0.88)', '#12234a'];
}

/** The same for the label of a station: `plate`, but the one the Radar card shows is filled with the colour of its group, as its pin. */
function labelLook(m, col, plate) {
  return m?.chosen ? [col[`group_${m.group}`] || col.group_outside, col.ink] : plate;
}

// the triangle of a listening place of the DX station, CSS pixels (as PLACE_LEN and PLACE_HALF of the program)
const PLACE_LEN = 11;
const PLACE_HALF = 6;
// distance of the label of a marker from its line, CSS pixels (as LABEL_GAP of the program)
const LABEL_GAP = 5;
// the height of a floor of labels at the axis of the vertical view, CSS pixels
export const LABEL_FLOOR_H = 16;
// the height of the text at the cursor with its backing, CSS pixels; a pointer at the top of the vertical picture has it so far below, clear of the word it
// is on and of the arrow of the mouse
export const CURSOR_TEXT_H = 16;
export const CURSOR_TEXT_BELOW = 20;

/**
 * Where the text at the cursor of the vertical view begins, `w` wide in a picture between `edges`: on the `left` of the cursor's line `at` and of the
 * `trace` of the station it is on, else on the right of both, also where there is no room on the left, but always inside the picture. All in canvas
 * pixels, `dpr` of them a CSS pixel. The program's `note_from`.
 */
export function noteFrom(at, trace, left, w, edges, dpr = 1) {
  const [before, after] = [Math.min(at, trace) - LABEL_GAP * dpr - w, Math.max(at, trace) + LABEL_GAP * dpr];
  // its backing is 2 pixels wider on each side
  const [first, last] = [edges[0] + 2 * dpr, edges[1] - w - 2 * dpr];
  return left && before >= first ? before : Math.max(first, Math.min(last, after));
}

// The display spans of the picture (the same as cw_engine::waterfall::SPAN_NAMES): the whole band,
// a wide CW view and a narrow one; only the picture is cropped. [from Hz, to Hz, tick step Hz]
/**
 * The note for a tuning that lies outside the visible part (T39.61): an arrow towards it and the frequency (`→ 2500 Hz`; in the
 * horizontal view, where frequency runs down, `↓`). `view` is the position of the tone in the visible part (outside 0..1 when it
 * is not visible); null when it is inside. The program's `off_view_text`.
 */
export function offViewText(view, hz, horizontal) {
  if (!(view < 0 || view > 1)) return null;
  const arrow = horizontal ? (view > 1 ? '↓' : '↑') : view > 1 ? '→' : '←';
  return `${arrow} ${Math.round(hz)} Hz`;
}

/**
 * U18: which labels of the frequency axis are drawn. `items` are the ticks left to right as `{hz, left, right}` (the box of the
 * label, canvas pixels); the first and the last are always drawn, then the thousands, then the halves and the rest, each only when
 * its box keeps `gap` from the boxes already chosen, so that on a phone "3000" is not the one that goes missing for "3500 Hz".
 * Returns one boolean per item.
 */
export function pickAxisLabels(items, gap) {
  const chosen = items.map(() => false);
  const fits = (i) => items.every((o, j) => !chosen[j] || o.right + gap <= items[i].left || items[i].right + gap <= o.left);
  const rank = (i) => (i === 0 || i === items.length - 1 ? 0 : Math.round(items[i].hz) % 1000 === 0 ? 1 : 2);
  const order = items.map((_, i) => i).sort((x, y) => rank(x) - rank(y) || x - y);
  for (const i of order) {
    if (rank(i) === 0 || fits(i)) chosen[i] = true;
  }
  return chosen;
}
export const SPANS = { full: null, wide: [200, 2000, 200], cw: [300, 1200, 100] };
// the margin kept between an RTTY tone and the edge of the span, Hz (as cw_engine::waterfall)
const TONE_MARGIN_HZ = 30;
// the width of the label strip of the horizontal view, characters (T39.39, as LABEL_CHARS of the program)
const HLABEL_CHARS = 14;
// the horizontal view (T39.2): the width of the axis strip at the left and the smallest distance between two labels, CSS pixels: one line without a gap
// (17 before FUNC6.3), so that two close stations keep their labels beside the picture that gave 13 pixels to the seconds
const HAXIS_W = 52;
const HLABEL_ROW_H = 15;
// the strip of the seconds under the horizontal picture and the lowest canvas that has one, CSS pixels (FUNC6.3; as SECONDS_H and SECONDS_FROM of the
// program): on the picture they covered the trace of the lowest station
export const SECONDS_H = 13;
export const SECONDS_FROM = 60;

/** The height of the horizontal picture in a canvas `h` CSS pixels high: what the strip of the seconds leaves (as `picture_and_seconds`). */
export function pictureHeight(h) {
  return h >= SECONDS_FROM ? h - SECONDS_H : h;
}
// the smallest distance between two labels of the time scale, CSS pixels (UX38-3; as TIME_LABEL_GAP of the program)
const TIME_LABEL_GAP = 16;
// the edge flash (UX38-2): the block at the top (vertical view) or the right edge (horizontal view), CSS pixels, and the level
// from which it shows (T39.22; as FLASH_V, FLASH_H and FLASH_LEVEL of the program)
const FLASH_V = [16, 6];
const FLASH_H = [6, 16];
const FLASH_LEVEL = 0.3;
// the short tone mark at each edge of the horizontal picture, CSS pixels: the keying across the middle stays visible (T39.12)
const TONE_MARK = 10;
// the dash and the gap of the dashed line of the RTTY space tone in the horizontal view, CSS pixels
const DASH = 4;
// the smallest distance between two ticks of the axis of a zoomed view, CSS pixels: under the vertical picture and beside the horizontal one (as TICK_GAP_V and
// TICK_GAP_H of the program)
const TICK_GAP_V = 58;
const TICK_GAP_H = 18;
// the room between two labels of an axis in the radio's kHz, CSS pixels
const KHZ_GAP = 6;
// so long after the last movement a gesture is over: only then the letters are asked for, ms
const GESTURE_MS = 120;
// the profile lines of the ridge look; they stand 1/(RIDGE_ROWS - 4) of the picture apart
const RIDGE_ROWS = 46;
// The night draws the picture itself in amber: the brightness of each pixel scales this colour (as `Theme::night().wf_amber`
// of the program, `amber_rgba`); the lines and labels are drawn after it, in their own colours.
export const NIGHT_AMBER = [0xd0, 0x8c, 0x50];

/** The least size of what a finger has to hit, CSS pixels. */
const FINGER_PX = 44;

/**
 * Where a finger hits the sign that stands in `box` of a picture between `edges`, both `[left, top, right, bottom]` in CSS pixels: at least 44 px each way.
 * A side that is near an edge of the picture reaches that edge; inwards it grows only by what is then missing.
 */
export function fingerBox(box, edges) {
  const out = [...box];
  for (const [a, b] of [[0, 2], [1, 3]]) {
    const [before, after] = [box[a] - edges[a], edges[b] - box[b]];
    if (Math.min(before, after) < FINGER_PX) out[before <= after ? a : b] = before <= after ? Math.min(box[a], edges[a]) : Math.max(box[b], edges[b]);
    const more = Math.max(0, FINGER_PX - (out[b] - out[a]));
    if (Math.min(before, after) >= FINGER_PX) (out[a] -= more / 2), (out[b] += more / 2);
    else if (before <= after) out[b] += more;
    else out[a] -= more;
  }
  return out;
}

/**
 * The width of the label strip at the right edge of the horizontal view (T39.39, as `label_strip_width` of the program): fixed
 * while the labels are on, so the picture keeps its width when a label appears or goes; `charW` is the width of the
 * `HLABEL_CHARS` characters, `gap` the label distance; at most 40% of the picture; none while the labels are off.
 */
/**
 * S-1: places the labels of the vertical view along the top edge. `items` are `{full: [l, r], short: [l, r] | null}` (pixels) in the
 * order given; a label takes its full text where it stays `gap` clear of the labels placed before it, else its short form, else it
 * is left out (`hidden`). The same rule as the program's `place_top_labels`.
 */
export function placeTopLabels(items, gap) {
  const placed = [];
  const clear = (a) => placed.every((p) => a[0] >= p[1] + gap || p[0] >= a[1] + gap);
  return items.map(({ full, short }) => {
    if (clear(full)) {
      placed.push(full);
      return 'full';
    }
    if (short && clear(short)) {
      placed.push(short);
      return 'short';
    }
    return 'hidden';
  });
}

export function labelStripWidth(labelsOn, charW, whole, gap) {
  return labelsOn ? Math.min(charW + 2 * gap, whole * 0.4) : 0;
}

/** The brightness of a grey level in the night picture (T39.17, as `night_lift` in waterfall.rs): a power curve, exponent 0.7. */
export function nightLift(level) {
  return Math.round(Math.pow(Math.min(255, level) / 255, 0.7) * 255);
}

/** The RGBA bytes in amber: black stays black, white becomes `amber` (the weights 299, 587, 114 of the grey conversion; as `amber_rgba`). */
export function amberRgba(rgba, amber = NIGHT_AMBER) {
  const out = new Uint8ClampedArray(rgba.length);
  for (let i = 0; i < rgba.length; i += 4) {
    const l = nightLift(Math.floor((rgba[i] * 299 + rgba[i + 1] * 587 + rgba[i + 2] * 114) / 1000));
    out[i] = Math.floor((l * amber[0]) / 255);
    out[i + 1] = Math.floor((l * amber[1]) / 255);
    out[i + 2] = Math.floor((l * amber[2]) / 255);
    out[i + 3] = rgba[i + 3];
  }
  return out;
}

/** The scanlines and the vignette of the CRT looks over the rectangle `dst` (canvas pixels) of a picture; the wide-band view of an IQ file draws them too. */
export function crtOverlay(ctx, dst, dpr) {
  if (!(dst.w > 0 && dst.h > 0)) return; // a hidden picture has no room left beside its axis: a gradient of a negative size is an error (T67.51)
  ctx.save();
  ctx.fillStyle = 'rgba(0,0,0,0.2)';
  for (let y = dst.y; y < dst.y + dst.h; y += 3 * dpr) ctx.fillRect(dst.x, Math.round(y), dst.w, Math.max(1, Math.round(dpr)));
  const cx = dst.x + dst.w / 2;
  const cy = dst.y + dst.h / 2;
  const g = ctx.createRadialGradient(cx, cy, dst.h * 0.35, cx, cy, dst.w * 0.62);
  g.addColorStop(0, 'rgba(0,0,0,0)');
  g.addColorStop(1, 'rgba(0,0,0,0.55)');
  ctx.fillStyle = g;
  ctx.fillRect(dst.x, dst.y, dst.w, dst.h);
  ctx.restore();
}

/**
 * The span that is drawn: the chosen one, or, for RTTY (`tones` = [mark, space] in Hz), the next wider one
 * that holds both tones with a margin, the whole band at the latest (as cw_engine::waterfall::span_for_tones).
 */
export function spanForTones(name, tones) {
  if (!tones) return name;
  const lo = Math.min(...tones) - TONE_MARGIN_HZ;
  const hi = Math.max(...tones) + TONE_MARGIN_HZ;
  const order = ['cw', 'wide', 'full'];
  for (const n of order.slice(Math.max(0, order.indexOf(name) === -1 ? 2 : order.indexOf(name)))) {
    const s = SPANS[n];
    if (!s || (lo >= s[0] && hi <= s[1])) return n;
  }
  return 'full';
}

/** The triangle of a listening place (`frac` of an axis `len` long) as `[along, away from the axis]`, the tip first (the program's `place_triangle`); `null` for an older place outside. */
export function placeTriangle(frac, len, newest, dpr = 1) {
  const long = PLACE_LEN * dpr;
  const half = PLACE_HALF * dpr;
  if (frac >= 0 && frac <= 1) return [[frac * len, 0], [frac * len - half, long], [frac * len + half, long]];
  if (!newest) return null;
  const tip = frac < 0 ? 0 : len;
  const base = frac < 0 ? long : len - long;
  return [[tip, half + dpr], [base, dpr], [base, 2 * half + dpr]];
}

export class Waterfall {
  /**
   * @param canvas the visible canvas (its CSS size decides the pixel size)
   * @param geometry the object of `waterfall_geometry()`
   * @param colors function returning {panel, text, dim, error, alarm, label, night} (`label`: the colour of the labels, white or amber at night)
   */
  constructor(canvas, geometry, colors) {
    this.canvas = canvas;
    this.g = geometry;
    this.colors = colors;
    this.rowsKept = 256;
    this.off = document.createElement('canvas');
    this.off.width = geometry.cols;
    this.off.height = this.rowsKept;
    this.offCtx = this.off.getContext('2d');
    this.offCtx.fillStyle = '#000';
    this.offCtx.fillRect(0, 0, this.off.width, this.off.height);
    // the dB rows of the decoder and the colours made from them (T39.3); the picture is drawn again when they change
    this.history = new LevelHistory(geometry.cols); // that of the picture that is seen (`live` or the stopped one)
    this.auto = true; // the automatic level (Auto); the contrast is then an offset
    this.range = 45; // the contrast setting, dB
    this.picDirty = false;
    // the horizontal view (T39.2): the picture turned, its own canvases (ROWS columns of time, cols rows of frequency)
    this.horizontal = false;
    this.offH = document.createElement('canvas');
    this.offH.width = ROWS;
    this.offH.height = geometry.cols;
    this.amberH = document.createElement('canvas');
    this.amberH.width = ROWS;
    this.amberH.height = geometry.cols;
    this.amber = document.createElement('canvas'); // the picture in amber, for the night
    this.amber.width = geometry.cols;
    this.amber.height = this.rowsKept;
    this.amberCtx = this.amber.getContext('2d');
    this.amberDirty = true;
    this.preview = null; // RTTY: (hz) => { tones: [mark, space], ok, label }, the pair a click at hz would set
    this.markers = []; // {hz, label, alarm}
    this.placesFresh = true;
    this.places = []; // the listening places of the DX station, Hz, newest first
    this.band = null; // {from, to} in Hz
    this.span = 'full';
    this.brightness = 1; // 0.2 to 1: dims the picture only
    this.tones = null; // RTTY: the two tones, which a span must not hide
    this.pointer = null; // the pointer {x, y} on the canvas, CSS pixels
    this.dirty = true;
    this.rowsAdded = 0;
    // the speed of the horizontal picture (T38.16): columns per second, 0 when every decoder row is a column; the decoder
    // rows of one column are merged by their loudest value per bin (as the program), so no tone is lost at a slow speed
    this.rowsPerS = 0;
    this.engineRows = 0;
    this.pending = null; // the column being made: {g, v, count, startS}
    this.times = new ColumnTimes(ROWS); // when each column began (FUNC6.2): the letters find their place by it
    // the picture stopped and moved back in time (FUNC8.5): rows go on into `live`; `past` is the stopped picture (waterfall-back.js) or null
    this.live = { history: this.history, times: this.times };
    this.past = null;
    this.log = new ColumnLog();
    this.newestRow = 0; // the number of the newest row of the sound
    this.pastId = 0;
    this.dragFrom = null; // the column a drag along time started from
    this.dragBeganLive = false;
    this.onPastAsk = () => {}; // ({id, columns}) => void: the columns of the past that the worker is to make
    this.onBack = () => {}; // the picture stopped, moved or runs again
    this.pastMarkText = (age) => age; // the words of the mark of a stopped picture (set by the page)
    this.pastThenText = () => ''; // and where the radio was, when it has moved since
    this.pastStillText = () => ''; // the mark while the decoder does not run
    this.running = () => true; // whether the decoder runs (set by the page)
    // how long the receiver was away, s, from the stream second `endsS` to now, an outage that goes on included (set by the page)
    this.awayS = () => 0;
    // the reading of the radio now, as the axis uses it: `{state, conv}`, null without one, undefined while a tuning from here waits (set by the page)
    this.dialNow = () => null;
    this.dialLog = new DialLog();
    this.ageShown = '';
    // the letters on the traces (FUNC6.3) or the words beside them (FUNC6.4): the page says whether it wants them and with which settings, the picture asks
    // for its size
    this.lettersWanted = () => null; // () => {uncertain_below, unreadable_below, revised, front} or null
    this.onLettersAsk = () => {}; // ({columns_per_s, picture, lines}) => void: what the decoder is told
    this.lettersOn = { picture: null, lines: null }; // what they stand on: the horizontal picture (`letterAsk`) or the vertical one (`lineAsk`)
    this.lettersAsked = ''; // what the decoder was told last
    this.lettersNumber = 0; // the number of the picture that the last question was about
    this.lettersAt = ''; // the picture that it was asked for
    this.words = []; // its answer: `PictureWord`s of the horizontal picture, `PictureLine`s of the vertical one
    this.wordSpots = []; // where the words stand, as they were last drawn (`letterSpots`, `lineSpots`), and the pixels of the canvas a CSS pixel then
    this.spotsDpr = 1;
    this.letterPainter = new LetterPainter();
    this.noteUntil = 0; // time (ms) until which the note of the speed stays on the picture (after a key)
    this.dimRange = false; // CW: the part of the picture outside the tuning range is dimmed (not in RTTY; T39.61)
    this.hoverStation = () => null; // the tone of the station that a click at this tone takes, or null (set by the page)
    this.hoverNote = () => ''; // where a click at this tone goes, or where a station out of reach is (T39.67; set by the page: it has the capture range and the texts)
    this.outOfRange = () => ''; // the tip "out of range" under the cursor there (set by the page: it has the texts)
    this.followedHz = null; // the last tuning that the zoomed view followed
    this.tuneHz = null; // the tuning of the field outside the many-signals mode: its arrow at the edge when it lies outside the picture (T39.61), or null
    this.flashHz = null; // the tuned station of the single mode, which flashes at its edge too (T38.18), or null
    this.note = '';
    // the look and the animation options (T39.22); the defaults: the look classic (T39.27), no fade, the old animation
    this.style = DEFAULT_STYLE;
    this.anim = { smoothScroll: false, smoothImage: true, bloom: false, edge: false, labels: true };
    this.glow = document.createElement('canvas'); // the glow of the picture, made from the picture when it changes
    this.glowDirty = true;
    this.rowAt = 0; // time (ms) of the newest row, and the time between two rows (smooth scrolling)
    this.rowGap = 0;
    this.onClick = null; // (frac) => void
    this.onLabel = null; // (channel) => true when the click on a label was taken
    this.labelHits = [];
    this.onWheel = null; // (dy, shift) => void
    this.onContext = null; // (frac, clientX, clientY) => void, the right button
    this.rfLabel = null; // (hz) => text | null: the axis in the radio's kHz (M40), null = the audio labels
    // "Magic selection" (T50.7): the rectangle of time and frequency, anchored in stream time; `headS()` is the stream time of the newest row
    this.select = null; // {t0, t1, fLo, fHi} or null
    this.headS = null; // () => seconds, or null
    this.selectMode = false; // a drag makes a rectangle (instead of nothing)
    this.onSelect = null; // (sel, done) => void while a rectangle is dragged
    this.covered = 0; // the banner of an alarm covers this much of the top of the canvas, CSS pixels
    // the picture that is seen, CSS pixels, {l, t, r, b, deep}: set by every draw; `deep` is the height of the whole picture, whose lower end is behind the
    // axis while a banner lies over the top
    this.picBox = null;
    this.drag = null; // {t, hz, x, y, moved}
    this.noClick = false; // the click that ends a drag is not a tuning
    // the zoomed view (FUNC8): `[lowest Hz, highest Hz]`, or null for the span of the setting
    this.zoom = null;
    this.onZoomAsk = () => {}; // ({id, piece, columns}) => void: what the worker is to make
    this.fine = new FinePicture(this.history, (ask) => this.onZoomAsk(ask));
    this.onView = () => {}; // the view has changed: the page shows it beside the buttons
    this.zoomTone = () => null; // the tone that is listened to, Hz, or null (set by the page)
    this.heard = null; // the station that is listened to in the one-signal view, {channel, hz}, or null while none is open (set by the page)
    this.follower = new Follower(); // how the zoomed view goes with it, and what the pointer does on the picture
    this.arrowBox = null; // where the arrow of a tuning outside the picture stands, CSS pixels
    // the signs at the edge of stations outside the picture, {box: [left, top, right, bottom] in CSS pixels, hz, channel}: a click shows the station and tunes nothing
    this.signs = [];
    this.tips = { view: () => '', back: () => '' }; // the tooltips of the picture and of a sign at the edge, () and (hz) => text (set by the page)
    this.movedAt = -Infinity; // when the view changed last, ms
    this.wordsView = null; // the view that the words were asked for: {lo, hi, size, zoomed}
    addGestures(this);
    canvas.addEventListener('pointerdown', (e) => {
      this.noClick = false;
      if (!this.selectMode || e.button !== 0 || !this.picBox || !this.headS) return;
      const p = this.tfAt(e.clientX, e.clientY);
      if (!p) return;
      this.drag = { ...p, x: e.clientX, y: e.clientY, moved: false };
      canvas.setPointerCapture?.(e.pointerId);
    });
    canvas.addEventListener('pointermove', (e) => {
      this.pointer = this.pointOf(e);
      this.dirty = true;
      const d = this.drag;
      if (!d) return;
      if (!d.moved && Math.hypot(e.clientX - d.x, e.clientY - d.y) < 4) return;
      d.moved = true;
      const p = this.tfAt(e.clientX, e.clientY, true);
      if (p && this.onSelect) this.onSelect({ t0: Math.min(d.t, p.t), t1: Math.max(d.t, p.t), fLo: Math.min(d.hz, p.hz), fHi: Math.max(d.hz, p.hz) }, false);
    });
    canvas.addEventListener('pointerup', (e) => {
      const d = this.drag;
      this.drag = null;
      if (!d || !d.moved) return;
      this.noClick = true;
      const p = this.tfAt(e.clientX, e.clientY, true);
      if (p && this.onSelect) this.onSelect({ t0: Math.min(d.t, p.t), t1: Math.max(d.t, p.t), fLo: Math.min(d.hz, p.hz), fHi: Math.max(d.hz, p.hz) }, true);
    });
    // (the click of some browsers does not say what made it)
    canvas.addEventListener('pointerdown', (e) => (this.pressedWith = e.pointerType));
    canvas.addEventListener('pointerleave', () => {
      this.pointer = null;
      this.dirty = true;
    });
    canvas.addEventListener('click', (e) => {
      if (this.noClick) {
        this.noClick = false;
        return;
      }
      // a click on the label of a station chooses it (M66, T66.4); the tuning stays. A drag along time let go before it began is a click where
      // it was pressed
      const p = this.pressedAt ?? this.pointOf(e);
      this.pressedAt = null;
      const sign = this.signAt(p, (e.pointerType || this.pressedWith) === 'touch');
      if (sign) {
        // back to the station of the sign; one of the queue is chosen too, as by its label in the picture
        this.moveTo(viewOnTone(this.shownView(), sign.hz));
        if (sign.channel !== undefined) this.onLabel?.(sign.channel);
        return;
      }
      if (this.onLabel) {
        const hit = this.labelHits.find((b) => p.x >= b.x0 && p.x <= b.x1 && p.y >= b.y0 && p.y <= b.y1);
        if (hit && this.onLabel(hit.channel)) return;
      }
      const at = this.viewFracAt(p);
      if (at === null) return;
      this.onClick?.(this.toImageFrac(at));
      this.backLive(); // a click in the picture tunes as always and brings the live one back
    });
    canvas.addEventListener('contextmenu', (e) => {
      if (!this.onContext) return;
      e.preventDefault();
      const at = this.viewFracAt(this.pointOf(e));
      if (at !== null) this.onContext(this.toImageFrac(at), e.clientX, e.clientY);
    });
    canvas.addEventListener(
      'wheel',
      (e) => {
        if (!this.onWheel) return;
        e.preventDefault(); // also with Ctrl: the page must not zoom
        const view = wheelView(this, e);
        if (view) {
          this.moveTo(view);
          return;
        }
        const d = e.deltaY !== 0 ? e.deltaY : e.deltaX;
        if (d !== 0) this.onWheel(-Math.sign(d), e.shiftKey); // wheel up = higher frequency
      },
      { passive: false },
    );
  }

  /** The time and the frequency under a point of the page (`clamp`: a point outside the picture is taken at its edge); null outside the picture or without a clock. */
  tfAt(clientX, clientY, clamp = false) {
    const b = this.picBox;
    const head = this.seenHeadS();
    if (!b || !Number.isFinite(head)) return null;
    const r = this.canvas.getBoundingClientRect();
    let x = clientX - r.left;
    let y = clientY - r.top;
    if (!clamp && (x < b.l || x > b.r || y < b.t || y > b.b)) return null;
    x = Math.min(b.r, Math.max(b.l, x));
    y = Math.min(b.b, Math.max(b.t, y));
    const spanS = this.columnsAcross() * this.columnS();
    const along = this.horizontal ? (y - b.t) / (b.b - b.t) : (x - b.l) / (b.r - b.l);
    const age = this.horizontal ? (b.r - x) / (b.r - b.l) : (y - b.t) / b.deep;
    return { t: timeAt(head, age, spanS), hz: this.g.hz_at_left + this.toImageFrac(along) * this.g.hz_span };
  }

  /** The point of the picture (CSS pixels, from the canvas corner) of a time and a frequency; null without a clock. */
  posOf(t, hz) {
    const b = this.picBox;
    const head = this.seenHeadS();
    if (!b || !Number.isFinite(head)) return null;
    const age = ageFrac(head, t, this.columnsAcross() * this.columnS());
    const f = this.viewFracOfHz(hz);
    return this.horizontal ? { x: b.r - age * (b.r - b.l), y: b.t + f * (b.b - b.t) } : { x: b.l + f * (b.r - b.l), y: b.t + age * b.deep };
  }

  /** Draws the rectangle of the selection over the picture. */
  paintSelection(ctx, dpr, col) {
    const s = this.select;
    if (!s || !this.picBox) return;
    const a = this.posOf(s.t0, s.fLo);
    const c = this.posOf(s.t1, s.fHi);
    if (!a || !c) return;
    const b = this.picBox;
    const x0 = Math.max(b.l, Math.min(a.x, c.x));
    const x1 = Math.min(b.r, Math.max(a.x, c.x));
    const y0 = Math.max(b.t, Math.min(a.y, c.y));
    const y1 = Math.min(b.b, Math.max(a.y, c.y));
    if (x1 <= x0 || y1 <= y0) return;
    ctx.save();
    ctx.fillStyle = 'rgba(80,200,120,0.18)';
    ctx.fillRect(x0 * dpr, y0 * dpr, (x1 - x0) * dpr, (y1 - y0) * dpr);
    ctx.strokeStyle = col.ok || '#50c878';
    ctx.lineWidth = 2 * dpr;
    ctx.strokeRect(x0 * dpr + dpr, y0 * dpr + dpr, (x1 - x0) * dpr - 2 * dpr, (y1 - y0) * dpr - 2 * dpr);
    ctx.restore();
  }

  /** The rectangle of the selection (or null), and whether a drag makes one: set by the page. */
  setSelection(sel, selectMode = this.selectMode) {
    this.select = sel;
    this.selectMode = selectMode;
    this.dirty = true;
  }

  /** Whether a stopped picture is seen (FUNC8.5). */
  get stopped() {
    return this.past !== null;
  }

  /** How old the newest edge of the stopped picture is, seconds; 0 for the live one. */
  pastAgeS() {
    return this.past ? Math.max(0, this.newestRow - this.past.row) * COLUMN_S : 0;
  }

  /**
   * The age that is told of the stopped picture, seconds: that of `pastAgeS`, which is a place in the sound, plus the time that the receiver was away since
   * its newest edge, as the sound stands still then. Without a stream time of the edge only the first.
   */
  pastToldS() {
    if (!this.past) return 0;
    const ends = this.past.endsS;
    return this.pastAgeS() + (ends === Number.MAX_VALUE ? 0 : this.awayS(ends));
  }

  /** Draws the mark and the scale of a stopped picture again when the age that they tell has changed. */
  tellAge() {
    if (!this.past) return;
    const age = ageClock(this.pastToldS());
    if (age !== this.ageShown) {
      this.dirty = true;
      this.onBack(); // (the oldest column that can be made moves on with time)
    }
    this.ageShown = age;
  }

  /** The stream time at the newest edge of the picture that is seen; null without a clock. */
  seenHeadS() {
    const head = this.headS ? this.headS() : null;
    return Number.isFinite(head) ? head - this.pastAgeS() : null;
  }

  /** Stops the picture as it is. */
  backStop() {
    if (!this.past && this.log.seq > 0) this.showPast(this.log.seq);
  }

  /** Whether a stopped picture can be moved further back. */
  canGoBack() {
    const oldest = this.log.oldestEnd(this.newestRow, this.columnsAcross());
    return this.past !== null && oldest !== null && oldest < this.past.end;
  }

  /** The live picture again. */
  backLive() {
    this.dragFrom = null;
    if (!this.past) return;
    this.past = this.spare = null;
    Object.assign(this, this.live);
    this.fine.see(null);
    this.changed();
  }

  /** `T` and the pause button: stop, or live again. */
  backToggle() {
    if (this.past) this.backLive();
    else this.backStop();
  }

  /**
   * Moves the picture that ends with the column `from` by `older` columns back in time (forward when negative). Never past the oldest column that leaves
   * it full; a move forward that reaches the newest column is the live picture again, and one in the live picture does nothing.
   */
  backFrom(from, older) {
    const now = this.log.seq;
    const shown = this.past?.end ?? null;
    let wanted = from - older;
    // a move forward goes on to what can still be made: after a long stand the sound of what is shown is gone
    const reach = () => this.log.oldestEnd(this.newestRow, this.columnsAcross()) ?? now;
    if (older < 0 && shown !== null) wanted = Math.max(wanted, reach());
    if (wanted >= now) {
      if (older < 0) this.backLive();
      return;
    }
    // older than what can be made: as far as it goes, and never a jump forward from where the picture stands
    const oldest = reach();
    const end = Math.min(now, Math.max(wanted, Math.min(oldest, shown ?? now)));
    if (end < now || shown !== null) this.showPast(end);
  }

  /** "Earlier" (`1`) or "Later" (`-1`): half of what is shown. */
  backStep(older) {
    this.backFrom(this.past?.end ?? this.log.seq, older * this.stepColumns());
  }

  /** A drag along time: at its `start` the column it starts from is kept; `older` is how far the pointer has gone from there, in pictures. */
  backDrag(start, older) {
    if (start) {
      this.dragFrom = this.past?.end ?? this.log.seq;
      this.dragBeganLive = !this.past;
    }
    let from = this.dragFrom;
    if (from === null) return;
    const columns = Math.round(older * this.columnsAcross());
    // the live picture runs on during a drag, so one that began on it is counted from the live picture: it stops the picture only at one column into the
    // past or more, and short of that the picture that it had stopped runs again
    if (this.dragBeganLive && columns <= 0) this.backLive();
    else {
      if (!this.past) from = this.log.seq;
      this.backFrom(from, columns);
    }
    // (a drag that has reached the live picture goes on: it may turn back)
    this.dragFrom = from;
  }

  /** Shows the stopped picture that ends with the column `end`. */
  showPast(end) {
    if (this.past?.end === end) return;
    const live = { cols: this.g.cols, history: this.live.history, seq: this.log.seq };
    const p = stoppedPicture(this.log, end, live, this.past, this.spare);
    this.spare = this.past?.history ?? null; // the next step may take its arrays: nothing shows it then
    this.past = p;
    this.history = p.history;
    this.times = p.times;
    this.fine.see(p);
    this.pastId += 1;
    this.askPast();
    this.changed();
  }

  askPast() {
    const columns = [];
    for (const c of this.past.missing) if (c.no > 0) columns.push(c.no, c.rows);
    this.askedAt = performance.now();
    this.onPastAsk({ id: this.pastId, columns });
  }

  /** Notes where the radio is for the rows heard now. */
  noteDial() {
    const row = this.log.get(this.log.seq)?.no;
    if (!row) return void this.dialLog.clear();
    const at = this.dialNow();
    if (at !== undefined) this.dialLog.note(row, at);
  }

  /** The reading at the newest column of the stopped picture; null while the live one is seen or when there was none. */
  dialThen() {
    return this.past ? this.dialLog.at(this.past.row) : null;
  }

  /** The reading of then and of now, when both are there and the radio was elsewhere then; else null. */
  dialMoved() {
    const then = this.dialThen();
    const now = then && this.dialNow();
    return then && now && dialElsewhere(then, now) ? { then, now } : null;
  }

  /** The tone that the signal seen at the tone `hz` of the picture has now (`toneNow`): `hz` on the live picture. */
  toneNow(hz) {
    return toneNow(this.dialThen(), this.dialNow() ?? null, hz);
  }

  /** Whether the picture of the last step stands: its columns have come. (A column whose sound is gone never does: not waited for long.) */
  pastWhole() {
    const p = this.past;
    return !p || p.missing.every((c) => c.no <= 0 || !p.history.blank[c.seq - p.first]) || performance.now() - this.askedAt > 500;
  }

  /** The time of one press of "Earlier" or "Later", whole seconds: what the buttons say. */
  stepS() {
    const columns = this.past?.columns;
    const columnS = columns?.length ? (columns.reduce((sum, c) => sum + c.rows, 0) / columns.length) * COLUMN_S : this.rowsPerS ? 1 / this.rowsPerS : COLUMN_S;
    return Math.round(this.stepColumns() * columnS);
  }

  stepColumns() {
    return Math.round(STEP_PART * this.columnsAcross());
  }

  /**
   * The answer of the worker: `columns` as in the question, `db` the levels one after the other. A column is known by its rows of the sound, so what was
   * made for the picture before is taken too: while a drag goes on, every answer would be to an earlier question.
   */
  pasts({ columns, db }) {
    if (!this.past) return;
    const got = placeColumns(this.past, columns, db);
    if (got.length === 0) return;
    this.fine.arrived(got);
    this.picDirty = true;
    this.dirty = true;
  }

  /** After a change between the pictures, or of the stopped one. */
  changed() {
    this.ageShown = '';
    this.picDirty = true;
    this.dirty = true;
    this.askLetters(this.lettersOn);
    this.onBack();
  }

  /** The markers that are drawn: on a stopped picture only the line of the tuned tone (both of RTTY), without the labels of stations. */
  seenMarkers() {
    if (!this.past) return this.markers;
    // the radio was elsewhere then: the tone that is heard now is not at this place of the picture
    if (this.dialMoved()) return [];
    if (this.tones) return this.markers.filter((m) => m.rtty);
    return this.tuneHz === null ? [] : [{ hz: this.heard?.hz ?? this.tuneHz, channel: this.heard?.channel, target: true }];
  }

  /** Tells the buttons when the step that they say is another one: the look or the size of the picture has changed. */
  sayStep() {
    if (!this.past) return;
    const step = this.stepS();
    if (step === this.stepTold) return;
    this.stepTold = step;
    this.onBack();
  }

  /** The mark of a stopped picture: a frame in the colour of a warning and a plate at the corner of the newest edge. `box` in canvas pixels. */
  paintPastMark(ctx, box, dpr, col) {
    if (!this.past) return;
    // on a narrow picture: the pause sign, drawn as on the button, and the age; the sentence stays as the tooltip and for a screen reader
    this.sayStep();
    // without a decoder that runs the age would not grow: the mark only says that the picture stands
    const still = !this.running();
    const age = still ? '' : ageClock(this.pastToldS());
    const mark = still ? this.pastStillText() : this.pastMarkText(age);
    const moved = this.dialMoved();
    const then = moved ? this.pastThenText(moved.then.state.freq_hz) : '';
    const sentence = then ? `${mark} \u00b7 ${then}` : mark;
    const narrow = box.w / dpr < NARROW_MARK;
    let text = narrow ? age : sentence;
    const sign = narrow ? 14 * dpr : 0;
    ctx.save();
    ctx.strokeStyle = col.warn;
    ctx.lineWidth = 2 * dpr;
    ctx.strokeRect(box.x + dpr, box.y + dpr, box.w - 2 * dpr, box.h - 2 * dpr);
    ctx.font = `${Math.round(12 * dpr)}px system-ui, sans-serif`;
    // the frequency stays out of a mark that would not fit with it: the axis shows it
    const leftOut = !narrow && then !== '' && ctx.measureText(text).width + 12 * dpr > box.w;
    if (leftOut) text = mark;
    const w = Math.min(box.w - 4 * dpr, ctx.measureText(text).width + sign + 8 * dpr);
    const x = box.x + box.w - 2 * dpr - w;
    // under the banner of an alarm, when at least 60 of the picture is left there
    const under = this.covered * dpr;
    const y = box.y + box.h - under >= 60 * dpr ? Math.max(box.y, under) : box.y;
    ctx.fillStyle = col.warn;
    ctx.fillRect(x, y + 2 * dpr, w, 16 * dpr);
    ctx.fillStyle = col.ink;
    if (narrow) for (const dx of [5, 10]) ctx.fillRect(x + dx * dpr, y + 5 * dpr, 3 * dpr, 10 * dpr);
    ctx.textAlign = 'left';
    ctx.textBaseline = 'middle';
    ctx.fillText(text, x + sign + 4 * dpr, y + 10 * dpr, w - sign - 8 * dpr);
    ctx.restore();
    const short = narrow || leftOut; // the sentence is then the tooltip and what a screen reader reads
    const told = this.pastPlate?.short ? this.pastPlate.sentence : '';
    this.pastPlate = { text, sentence, narrow, short, box: [x / dpr, y / dpr + 2, (x + w) / dpr, y / dpr + 18] }; // read by the tests
    if (told !== (short ? sentence : '')) this.onBack(); // (the sentence for a screen reader)
  }

  /** Changes the display span (`full`, `wide`, `cw`). */
  setSpan(name) {
    this.span = name in SPANS ? name : 'full';
    this.setZoom(null);
  }

  /** The zoomed view, or null for the span of the setting; in RTTY it is kept as it is drawn, with both tones in it. */
  setZoom(view) {
    this.zoom = view && holdTones(view, this.tones);
    this.movedAt = performance.now();
    this.dirty = true;
    this.onView();
  }

  /** A gesture asks for this view: nothing happens when it is the one that is shown. */
  moveTo(view) {
    const now = this.shownView();
    if (view[0] !== now[0] || view[1] !== now[1]) this.setZoom(view);
  }

  /** One step closer (`1`) or out (`-1`), with the keys and the buttons. */
  zoomStep(closer) {
    this.moveTo(stepView(this.shownView(), this.zoomTone(), closer));
  }

  /** One step down (`-1`) or up (`1`) the band. */
  moveStep(up) {
    this.moveTo(stepAside(this.shownView(), up));
  }

  /** The sign at the edge under a point of the canvas (CSS pixels), or null; for a `finger` also one beside the point (`fingerBox`), the nearest. */
  signAt({ x, y }, finger = false) {
    const within = (box) => x >= box[0] && x <= box[2] && y >= box[1] && y <= box[3];
    const hit = this.signs.find(({ box }) => within(box));
    if (hit || !finger || !this.picBox) return hit ?? null;
    const { l, t, r, b } = this.picBox;
    const far = ({ box }) => Math.hypot(Math.max(box[0] - x, x - box[2], 0), Math.max(box[1] - y, y - box[3], 0));
    return this.signs.filter(({ box }) => within(fingerBox(box, [l, t, r, b]))).sort((p, q) => far(p) - far(q))[0] ?? null;
  }

  /** The sign under the pointer, or null; the pointer is a hand there, and the tooltip says what a click does. */
  hoverSign() {
    const sign = this.pointer ? this.signAt(this.pointer) : null;
    this.canvas.classList.toggle('on-sign', sign !== null);
    const plate = this.past && this.pastPlate?.short ? this.pastPlate : null;
    const onPlate = plate && this.pointer && this.pointer.x >= plate.box[0] && this.pointer.x <= plate.box[2] && this.pointer.y >= plate.box[1] && this.pointer.y <= plate.box[3];
    const title = sign ? this.tips.back(sign.hz) : onPlate ? plate.sentence : this.tips.view();
    if (this.canvas.title !== title) this.canvas.title = title;
    return sign;
  }

  /** Whether the marker is that of the tuning, or of the station that is listened to, outside the picture: the arrow at the edge is its only sign. */
  onlyArrow(m) {
    if (this.tuneHz === null || m.rtty) return false;
    const view = this.viewFracOfHz(m.hz);
    return (view < 0 || view > 1) && m.channel === this.heard?.channel;
  }

  /** The view that is drawn, `[from Hz, to Hz]`: in RTTY both tones are in it. */
  shownView() {
    return holdTones(this.zoom ?? SPAN_VIEWS[this.span], this.tones);
  }

  /** The direction of the picture: `true` for the horizontal view (time to the right, frequency down; T39.2). */
  setOrientation(horizontal) {
    if (Boolean(horizontal) !== this.horizontal) {
      // the words are those of the other direction, and so is an answer on its way: it is dropped, the next drawing asks for its own
      this.lettersOn = { picture: null, lines: null };
      this.words = this.wordSpots = [];
    }
    this.horizontal = Boolean(horizontal);
    this.picDirty = true;
    this.dirty = true;
  }

  /** The look of the picture: a style of `styleOf` (waterfall-looks.js); the rows are drawn again (T39.22). */
  setLook(style) {
    this.style = style || DEFAULT_STYLE;
    this.picDirty = true;
    this.dirty = true;
  }

  /** The animation options: smooth or stepped scrolling, smooth or sharp picture, the glow, the edge flash, the labels (T39.22). */
  setAnimation(anim) {
    this.anim = { ...this.anim, ...anim };
    this.picDirty = true;
    this.dirty = true;
  }

  /** The fraction of the way to the next row, `0..1` (smooth scrolling only; the rows are then drawn at this offset). */
  slideFrac() {
    if (!this.anim.smoothScroll || !this.rowAt || this.past) return 0;
    return Math.min(1, Math.max(0, (performance.now() - this.rowAt) / Math.max(10, this.rowGap)));
  }

  /** Dims the picture (the night): 0.2 to 1; the markers and the axis stay as they are. */
  setBrightness(b) {
    this.brightness = Math.min(1, Math.max(0.2, Number(b) || 1));
    this.dirty = true;
  }

  /** The RTTY tones `[mark, space]` that the picture must show, or null for CW. */
  setTones(tones) {
    if (String(tones) === String(this.tones)) return;
    const switched = (tones === null) !== (this.tones === null);
    this.tones = tones;
    this.dirty = true;
    // a change between CW and RTTY ends the zoom; a view of RTTY goes with its tones
    if (switched) this.backLive();
    if (switched) this.zoom = null;
    else if (this.zoom) this.zoom = holdTones(this.zoom, tones);
    this.onView();
  }

  /** The span that is drawn now (the chosen one, widened when RTTY tones would be hidden), or null for a zoomed view. */
  shownSpan() {
    return this.zoom ? viewName(this.shownView()) : spanForTones(this.span, this.tones);
  }

  /** The edges of the visible part as fractions of the whole picture `[left, right]`. */
  edges() {
    const name = this.shownSpan();
    const s = name === null ? this.shownView() : SPANS[name];
    return s ? [this.fracOfHz(s[0]), this.fracOfHz(s[1])] : [0, 1];
  }

  /** The edges of the visible part, Hz `[from, to]`. */
  edgesHz() {
    return this.edges().map((f) => this.g.hz_at_left + f * this.g.hz_span);
  }

  /** The position inside the visible part (0..1) as a fraction of the whole picture. */
  toImageFrac(view) {
    const [a, b] = this.edges();
    return a + view * (b - a);
  }

  /** Where a pointer event is on the canvas, CSS pixels. */
  pointOf(e) {
    const r = this.canvas.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  }

  /** The word of the picture `b` under a point of the canvas, or null. */
  wordUnder({ x, y }, b) {
    const inside = x >= b.l && x <= b.r && y >= b.t && y <= b.b;
    return inside ? spotAt(this.wordSpots, x * this.spotsDpr, y * this.spotsDpr, this.spotsDpr) : null;
  }

  /**
   * What a point of the canvas means along the frequency, as a fraction of the visible part. A point on a word means the trace of its station (FUNC6.3; the
   * part of a word that the edge of the picture cuts off is not there), and one under the horizontal picture, on the seconds, means nothing: null.
   */
  viewFracAt({ x, y }) {
    const b = this.picBox || { l: 0, t: 0, r: this.canvas.clientWidth, b: this.canvas.clientHeight };
    if (this.horizontal && y > b.b) return null;
    const word = this.wordUnder({ x, y }, b);
    if (word) return this.viewFracOfHz(word.hz);
    return Math.min(1, Math.max(0, this.horizontal ? (y - b.t) / (b.b - b.t) : (x - b.l) / (b.r - b.l)));
  }

  /** Sets the radio axis (M40): `fn(hz)` gives the label of a tick in radio kHz, or null for the audio label; `null` removes it. */
  setRfLabel(fn) {
    this.rfLabel = fn;
    this.dirty = true;
  }

  /** Where a frequency is in the visible part, as a fraction of its width (outside 0..1 when not visible). */
  viewFracOfHz(hz) {
    const [a, b] = this.edges();
    return (this.fracOfHz(hz) - a) / (b - a);
  }

  /** The ticks of the axis for the visible part: `{hz, label}`; the first and last come first and last. */
  ticks() {
    const name = this.shownSpan();
    const s = SPANS[name];
    let out;
    if (name === null) {
      const b = this.picBox;
      return this.zoomTicks(this.horizontal ? b.b - b.t : b.r - b.l).ticks;
    } else if (!s) out = this.g.axis.map((t) => ({ hz: t.hz, label: t.label }));
    else {
      out = [];
      for (let hz = s[0]; hz <= s[1] + 1e-9; hz += s[2]) out.push({ hz, label: String(hz) });
      out[out.length - 1].label += ' Hz';
    }
    // the radio's kHz in place of the audio Hz (M40): `rfLabel(hz)` gives the text, or null for "keep the audio label"
    if (this.rfLabel) for (const t of out) t.label = this.rfLabel(t.hz) ?? t.label;
    return out;
  }

  /**
   * The ticks of a zoomed view on an axis `px` CSS pixels long, and the width of the strip that they need beside the horizontal picture. The radio's kHz have
   * as many decimals as the step asks for, and the ticks stand so far apart that the texts do not meet (as `axis_labels` of the program).
   */
  zoomTicks(px) {
    const view = this.shownView();
    for (let gap = this.horizontal ? TICK_GAP_H : TICK_GAP_V; ; ) {
      const decimals = khzDecimals(tickStep(view, px, gap));
      let widest = 0;
      const ticks = viewTicks(view, px, gap).map(([hz, label]) => {
        const text = this.rfLabel?.(hz, decimals) ?? null;
        // (measured in zeros: the strip must not tremble with the digits while the view moves)
        if (text !== null) widest = Math.max(widest, this.axisTextWidth(text.replace(/\d/g, '0')));
        return { hz, label: text ?? label };
      });
      // the first label begins at its tick; the others stand about theirs, the last is kept inside the canvas
      const need = 1.5 * widest + KHZ_GAP;
      if (this.horizontal || widest === 0 || need <= gap) return { ticks, strip: Math.max(HAXIS_W, Math.ceil(widest) + 8) };
      gap = need;
    }
  }

  /** The width of a text of the axis, CSS pixels. */
  axisTextWidth(text) {
    const ctx = this.canvas.getContext('2d');
    ctx.save();
    ctx.font = '11px system-ui, sans-serif';
    const { width } = ctx.measureText(text);
    ctx.restore();
    return width;
  }

  /** Fraction of the width of a frequency (linear map from the geometry). */
  fracOfHz(hz) {
    return this.g.frac_at_zero + hz * this.g.frac_per_hz;
  }

  /** Sets the level: `auto` (the automatic range; the contrast is an offset to it) and the contrast `rangeDb` (dB). */
  setLevels(auto, rangeDb) {
    this.auto = Boolean(auto);
    this.range = Number(rangeDb) || 45;
    this.picDirty = true;
    this.dirty = true;
  }

  /** The banner of an alarm covers this many CSS pixels of the top of the canvas (0: there is none): the vertical picture begins under it (FUNC6.4). */
  setCovered(px) {
    const v = Math.max(0, Math.round(px || 0));
    if (v === this.covered) return;
    this.covered = v;
    this.dirty = true;
  }

  /**
   * Adds dB rows (`cols` little-endian float32 per row, oldest first) from the decoder; the newest row is drawn at the top. `times` are the
   * times of their middles, seconds on the clock of the picture (FUNC6.2).
   * At a speed of `rowsPerS` columns per second (T38.16) the decoder rows are merged into columns: a column is drawn when the
   * next one starts, so the newest column can lag by one column. `numbers` are the numbers of the rows in the sound that the worker keeps, and `zoom`
   * (`{id, rows}`) has for each the finer row of the one before it (FUNC8).
   */
  addDb(bytes, times = [], numbers = [], zoom = null) {
    const cols = this.g.cols;
    const copy = new Uint8Array(bytes); // an aligned copy for the float view
    const f = new Float32Array(copy.buffer);
    const n = Math.floor(f.length / cols);
    let added = 0;
    if (numbers.length > 0) this.newestRow = numbers[numbers.length - 1];
    const finer = zoom && zoom.id === this.fine.id && this.fine.piece ? zoom.rows : null;
    for (let i = 0; i < n; i++) {
      if (finer) this.fine.row(numbers[i] - 1, finer, i * this.fine.piece.cols);
      added += this.addRow(f.subarray(i * cols, (i + 1) * cols), times[i], numbers[i]);
    }
    if (n === 0) return;
    this.noteDial();
    // a stopped picture stands: only the age in its mark goes on
    if (this.past) {
      this.rowsAdded += added;
      this.tellAge();
      return;
    }
    // a row merged into the column being made changes no column, but the edge flash reads the newest row: it is drawn again
    // at once, so that it follows the keying with stepped scrolling too (UX38b-5)
    // the picture is drawn again only when a flash lights or goes out (CR38b-7), not at every merged row
    if (added === 0) {
      if (this.anim.edge) {
        const sig = this.litSignature();
        if (sig !== this.litSig) {
          this.litSig = sig;
          this.dirty = true;
        }
      }
      return;
    }
    if (this.anim.edge) this.litSig = this.litSignature();
    this.rowsAdded += added;
    // the time between two columns (smooth scrolling follows the measured rate, as the program does)
    const now = performance.now();
    if (this.rowAt) {
      const gap = Math.min(1000, Math.max(10, now - this.rowAt));
      this.rowGap = this.rowGap > 0 ? this.rowGap + 0.2 * (gap - this.rowGap) : gap;
    }
    this.rowAt = now;
    this.picDirty = true;
    this.dirty = true;
  }

  /** Forgets the newest decoder row: a clear or the end of a session or file takes the edge flash away (CR38-6). */
  clearNow() {
    this.live.history.clearNow();
    this.picDirty = true;
  }

  /** One decoder row with the time of its middle (T38.16): a column of the history, or merged into the column being made. Returns 1 when a column was added. */
  addRow(row, timeS, no = 0) {
    const n = this.engineRows++;
    const startS = timeS - HALF_ROW_S;
    this.live.history.setNow(row); // the edge flash reads the newest decoder row, whatever the speed (UX38-2, D-1)
    if (this.rowsPerS === 0) return this.writeColumn({ v: row, count: 1, startS, no });
    const g = speedGroup(n, this.rowsPerS);
    if (this.pending && this.pending.g === g) {
      const v = this.pending.v;
      for (let k = 0; k < v.length; k++) if (row[k] > v[k]) v[k] = row[k];
      this.pending.count += 1;
      this.pending.no = no;
      return 0;
    }
    const added = this.pending ? this.writeColumn(this.pending) : 0;
    this.pending = { g, v: Float32Array.from(row), count: 1, startS, no };
    return added;
  }

  /** Writes a column into the history; returns 1. */
  writeColumn({ v, count, startS, no }) {
    const h = this.live.history;
    h.push(v, count);
    this.log.push(no, count, startS, h.levels.subarray(((h.head + ROWS - 1) % ROWS) * 3, ((h.head + ROWS - 1) % ROWS) * 3 + 3));
    this.fine.column(no, count);
    this.live.times.push(startS);
    return 1;
  }

  /**
   * The place of the time `tS` on the horizontal picture, in columns from its left edge (the right edge is `ROWS`, a moment that has left the
   * picture is negative; FUNC6.2); `null` for one that is forgotten or was never on it.
   */
  placeOf(tS) {
    // no word that begins after the newest edge of a stopped picture is on it
    if (this.past && tS > this.past.endsS) return null;
    return this.times.xOf(tS, this.past ? this.past.newestS : this.columnS());
  }

  /**
   * The speed of the horizontal picture in columns per second (T38.16; the setting, 1 to 31; 0 for every decoder row). A change
   * writes the column being made and starts a new one, so the columns of the two speeds are not mixed.
   */
  setSpeed(rowsPerS) {
    const r = rowsPerS === 0 ? 0 : Math.min(SPEED_MAX, Math.max(SPEED_MIN, Math.round(Number(rowsPerS)) || SPEED_MIN));
    if (r === this.rowsPerS) return;
    if (this.pending) {
      this.rowsAdded += this.writeColumn(this.pending);
      this.pending = null;
    }
    this.rowsPerS = r; // the live picture goes by it; a stopped one keeps the columns it has
    this.askLetters(this.lettersOn);
    this.picDirty = true;
    this.dirty = true;
  }

  /** Whether the part outside the tuning range of the CW tone field is dimmed (CW yes, RTTY no; T39.61). */
  setRangeDim(on) {
    if (Boolean(on) === this.dimRange) return;
    this.dimRange = Boolean(on);
    this.dirty = true;
  }

  /** The position of a frequency outside the tuning range in the hover and click rules: true when a click there tunes nothing. */
  /** The words under the cursor at `hz`: the frequency, with the tip of the dimmed part or of a station out of reach; for a click that goes to a station only where it goes (`1170 → 1150 Hz`; T39.67). The program's `cursor_text`. */
  hoverLabel(hz) {
    const f = `${Math.round(hz)} Hz`;
    if (this.outsideRange(hz)) return `${f} - ${this.outOfRange()}`;
    const note = this.hoverNote(hz);
    if (note && this.hoverStation(hz) !== null) return note;
    return note ? `${f} - ${note}` : f;
  }

  outsideRange(hz) {
    const r = Math.round(hz / 5) * 5;
    return this.dimRange && (r < this.g.tune_min_hz || r > this.g.tune_max_hz);
  }

  /**
   * Dims the part outside the tuning range and, when the tuned station lies outside the visible part, writes the note of its
   * side (T39.61), with `labels` (what its label says, the longest first) as far as there is room. `part` is `dim` (right after the picture) or
   * `note` (after the marks, in the colours of `plateLook`); `box` is the picture, `horizontal` its direction. Returns the box of the note `[left, top, right, bottom]`, canvas pixels, or null without one.
   */
  paintRange(ctx, box, horizontal, dpr, [back, ink], part, labels = []) {
    if (part === 'dim') {
      if (!this.dimRange) return null;
      const along = horizontal ? box.h : box.w;
      const lo = Math.min(1, Math.max(0, this.viewFracOfHz(this.g.tune_min_hz))) * along;
      const hi = Math.min(1, Math.max(0, this.viewFracOfHz(this.g.tune_max_hz))) * along;
      ctx.fillStyle = 'rgba(0,0,0,0.43)';
      if (horizontal) {
        ctx.fillRect(box.x, box.y, box.w, lo);
        ctx.fillRect(box.x, box.y + hi, box.w, box.h - hi);
      } else {
        ctx.fillRect(box.x, box.y, lo, box.h);
        ctx.fillRect(box.x + hi, box.y, box.w - hi, box.h);
      }
      return null;
    }
    if (this.tuneHz === null) return null;
    const hz = this.heard?.hz ?? this.tuneHz;
    const view = this.viewFracOfHz(hz);
    const plain = offViewText(view, hz, horizontal);
    if (!plain) return null;
    ctx.font = `${Math.round(12 * dpr)}px ui-monospace, Consolas, monospace`;
    ctx.textBaseline = 'middle';
    const arrow = plain.split(' ')[0];
    const text = labels.filter(Boolean).map((l) => `${arrow} ${l}`).find((l) => ctx.measureText(l).width <= box.w - 36 * dpr) ?? plain;
    const tw = ctx.measureText(text).width;
    const beyondEnd = view > 1;
    let x;
    let y;
    if (horizontal) {
      // away from the axis labels (not "1000 → 2500"; as the program)
      x = box.x + 30 * dpr;
      y = beyondEnd ? box.y + box.h - 11 * dpr : box.y + 11 * dpr;
    } else {
      x = beyondEnd ? box.x + box.w - 3 * dpr - tw : box.x + 3 * dpr;
      y = box.y + box.h / 2;
    }
    ctx.fillStyle = back;
    ctx.fillRect(x - 2 * dpr, y - 8 * dpr, tw + 4 * dpr, 16 * dpr);
    ctx.fillStyle = ink;
    ctx.textAlign = 'left';
    ctx.fillText(text, x, y);
    ctx.textBaseline = 'top';
    return [x - 2 * dpr, y - 8 * dpr, x + tw + 2 * dpr, y + 8 * dpr];
  }

  setArrow(box, dpr) {
    this.arrowBox = box && box.map((v) => v / dpr);
    if (box) this.signs.unshift({ box: this.arrowBox, hz: this.heard?.hz ?? this.tuneHz });
  }

  /**
   * The tuning of the field, for the arrow at the edge when it lies outside the visible part (T39.61): in Hz, or null (RTTY, many signals); `heard` is
   * the station that is listened to, {channel, hz}, or null. A zoomed view goes with a tuning that comes to its edge by a step, and with the station
   * when that drifts into the last tenth of the picture and the pointer lets it (`Follower`); a view that was moved away from it stays away.
   */
  setTuneHz(hz, heard = null) {
    const v = hz === null || hz === undefined || !Number.isFinite(Number(hz)) ? null : Number(hz);
    const before = this.heard;
    this.heard = v === null ? null : heard;
    if (v !== this.tuneHz || before?.hz !== this.heard?.hz || before?.channel !== this.heard?.channel) this.dirty = true;
    this.tuneHz = v;
    const from = this.followedHz ?? v;
    if (v !== null) this.followedHz = v;
    if (v === null || !this.zoom || v !== from) {
      this.follower.see(v !== null && !!this.zoom, performance.now() / 1000, this.heard);
      if (v !== null && this.zoom) this.moveTo(followFrom(this.zoom, from, v));
    } else this.goWithStation();
  }

  /** The zoomed view goes with the station that is heard; asked again with every frame, because the view may have waited for the pointer. */
  goWithStation() {
    if (!this.zoom || this.tuneHz === null) return;
    const next = this.follower.go(this.zoom, performance.now() / 1000, this.heard, this.tuneHz === this.clickedHz ? this.tuneHz : null);
    if (next !== this.zoom) this.moveTo(next);
  }

  /** A click in the picture is about to tune to `hz`: a tone that is in the picture moves nothing, however near the edge. */
  keepFor(hz) {
    const [lo, hi] = this.shownView();
    this.clickedHz = null;
    if (hz >= lo && hz <= hi) this.followedHz = this.clickedHz = hz;
  }

  /** The tuned station that flashes at the edge (T38.18): its frequency in Hz, or null when none (RTTY, multi). */
  setFlashHz(hz) {
    const v = hz === null || hz === undefined ? null : Number(hz);
    if (v === this.flashHz) return;
    this.flashHz = Number.isFinite(v) ? v : null;
    this.dirty = true;
  }

  /** Seconds of one column of the horizontal picture at the speed (the time scale follows the speed). */
  columnS() {
    return this.past ? this.past.meanS : columnSeconds(this.rowsPerS);
  }

  /** The text on the picture for a short time after a key changed the speed (T38.16): shown for `ms` milliseconds. */
  showNote(text, ms = 1500) {
    this.note = text;
    this.noteUntil = performance.now() + ms;
    this.dirty = true;
  }

  /** Draws the note of the speed at the top left of the picture, which begins at `top` (canvas pixels), while it is shown (T38.16). */
  paintNote(ctx, dpr, top = 0) {
    if (!this.noteUntil) return;
    if (performance.now() >= this.noteUntil) {
      this.noteUntil = 0;
      return;
    }
    this.dirty = true; // drawn again until the note goes away
    const col = this.colors();
    ctx.save();
    ctx.font = `${Math.round(13 * dpr)}px system-ui, sans-serif`;
    ctx.textBaseline = 'top';
    ctx.textAlign = 'left';
    const pad = 5 * dpr;
    const width = ctx.measureText(this.note).width + 2 * pad;
    const h = 20 * dpr;
    ctx.fillStyle = 'rgba(0,0,0,0.55)';
    ctx.fillRect(6 * dpr, top + 6 * dpr, width, h);
    ctx.fillStyle = col.label || '#fff';
    ctx.fillText(this.note, 6 * dpr + pad, top + 6 * dpr + 3 * dpr);
    ctx.restore();
  }

  /**
   * Tells the decoder what is new: the speed of the picture, and what the letters stand on, `{picture, lines}` (`letterAsk`, `lineAsk`); both null: the
   * picture shows none, and they go at once. The speed is told also without them: the letters read meanwhile get their places by it (the columns keep the
   * length they were made with).
   */
  askLetters(on) {
    this.lettersOn = on;
    if (!on.picture && !on.lines) this.words = this.wordSpots = [];
    const past = this.past && { past: [this.past.fromS, this.past.endsS] };
    const ask = { columns_per_s: 1 / columnSeconds(this.rowsPerS), ...on, ...past };
    const json = JSON.stringify(ask);
    if (json === this.lettersAsked) return;
    this.lettersAsked = json;
    // the heights and the places across of the words are those of the picture they were asked for: in another one they would stand beside their stations
    // until the answer comes (T67.46b), so they go at once
    // (but those of a view that a gesture has moved are drawn beside their stations: `movedWords`)
    const at = JSON.stringify([on.picture, on.lines].map((a) => a && [a.height, a.width, a.lo_hz, a.hi_hz]));
    if (at !== this.lettersAt) {
      if (!this.zoom && !this.wordsView?.zoomed) this.words = this.wordSpots = [];
      this.lettersNumber++; // an answer to a question about the same picture still stands right
    }
    this.lettersAt = at;
    this.onLettersAsk(ask, this.lettersNumber);
  }

  /** A new decoder worker counts its time from 0 again and was told nothing yet: the picture stays, without the letters of the old one. */
  newClock() {
    this.backLive();
    this.fine.newWorker();
    this.log.forget();
    this.newestRow = 0;
    this.live.times = this.times = new ColumnTimes(ROWS);
    this.words = this.wordSpots = [];
    this.lettersAsked = '';
    this.askLetters(this.lettersOn);
    this.dirty = true;
  }

  /**
   * The words of the decoder (`PictureWord`s or `PictureLine`s of `cw_lang::wf_letters`); an answer that comes after they were turned off or for the other
   * direction of the picture is dropped, and so is an answer for a picture of another size or other tones (`number`).
   */
  setLetters(words, number = this.lettersNumber) {
    if (number !== this.lettersNumber) return;
    const { picture, lines } = this.lettersOn;
    const on = words.length === 0 ? picture ?? lines : 'words' in words[0] ? lines : picture;
    if (!on) return;
    this.words = words;
    this.wordsView = { lo: on.lo_hz, hi: on.hi_hz, size: on.height ?? on.width, zoomed: this.zoom !== null };
    this.dirty = true;
  }

  /** Whether the view is being moved: the letters are asked for again when it stands. */
  moving() {
    const on = performance.now() - this.movedAt < GESTURE_MS && this.words.length > 0 && (this.zoom !== null || this.wordsView?.zoomed);
    if (on) this.dirty = true;
    return on;
  }

  /** The words where their stations are in the view that is drawn, `size` CSS pixels along the frequency; the answer has them for the view of the question. */
  movedWords(loHz, hiHz, size) {
    const was = this.wordsView;
    if (!was || (was.lo === loHz && was.hi === hiHz)) return this.words;
    if (was.size !== size) return [];
    const by = (hz) => ((hz - loHz) / (hiHz - loHz) - (hz - was.lo) / (was.hi - was.lo)) * size;
    return this.words.map((w) => ('words' in w ? { ...w, x: w.x + by(w.words[0]?.hz ?? loHz) } : { ...w, y: w.y + by(w.hz) }));
  }

  /** The width of a letter on the picture, canvas pixels. */
  letterWidth(ctx, dpr) {
    const { font } = ctx; // of the labels
    ctx.font = letterFont(dpr);
    const { width } = ctx.measureText('0');
    ctx.font = font;
    return width;
  }

  /** The letters on the traces of the horizontal picture `box` (canvas pixels): asks for those of its size and draws the ones it has. */
  drawLetters(ctx, box, dpr) {
    const across = this.columnsAcross();
    const charW = this.letterWidth(ctx, dpr);
    const [top, bottom] = this.edges().map((f) => this.g.hz_at_left + f * this.g.hz_span);
    if (!this.moving()) this.askLetters({ picture: letterAsk({ w: box.w / dpr, h: box.h / dpr, loHz: top, hiHz: bottom, across, charW: charW / dpr, choices: this.lettersWanted() }), lines: null });
    this.wordSpots = [];
    if (this.words.length === 0) return;
    // the first column that the picture shows; a profile line of the ridge look stands where its column ends, a column of the others around its middle
    const first = ROWS - across - (this.style.kind === 'ridge' ? 0.5 : 0) + this.slideFrac();
    const place = (tS) => {
      const column = this.placeOf(tS);
      return column === null ? null : column - first;
    };
    this.spotsColumnPx = box.w / across; // the width of a column (read by tools/web/test-wf-back.mjs)
    this.wordSpots = letterSpots(this.movedWords(top, bottom, box.h / dpr), { box, across, place, charW, dpr });
    this.spotsDpr = dpr;
    this.letterPainter.paint(ctx, this.wordSpots, box, letterInks(document.documentElement.dataset.theme, this.style.light), dpr);
  }

  /**
   * The words beside the traces of the vertical picture `box` (canvas pixels; FUNC6.4), of which only `seen` is seen: asks for the lines of its size and
   * draws the ones it has. A line that would touch one of the boxes `taken` (`[left, top, right, bottom]`, canvas pixels: the labels, the marks at the
   * scale) is not drawn. The ridge look has none: its lines cover the picture.
   */
  drawLines(ctx, box, seen, taken, dpr) {
    const letterW = this.letterWidth(ctx, dpr) / dpr;
    const [loHz, hiHz] = this.edges().map((f) => this.g.hz_at_left + f * this.g.hz_span);
    const choices = this.style.kind === 'ridge' ? null : this.lettersWanted();
    if (!this.moving()) this.askLetters({ picture: null, lines: lineAsk({ w: box.w / dpr, h: box.h / dpr, loHz, hiHz, rows: ROWS, charW: letterW, choices }) });
    this.wordSpots = [];
    if (this.words.length === 0) return;
    const rowH = box.h / dpr / ROWS;
    const slid = this.slideFrac();
    const depth = (tS) => {
      const column = this.placeOf(tS);
      return column === null ? null : (ROWS - column + slid) * rowH;
    };
    const boxes = taken.map(([left, top, right, bottom]) => [left / dpr, (top - box.y) / dpr, right / dpr, (bottom - box.y) / dpr]);
    const words = this.movedWords(loHz, hiHz, box.w / dpr);
    const places = linePlaces(words, { letterW, rowH, height: (seen.y + seen.h - box.y) / dpr }, boxes, depth);
    this.wordSpots = lineSpots(words, places, { box, letterW, dpr });
    this.spotsDpr = dpr;
    this.letterPainter.paint(ctx, this.wordSpots, seen, letterInks(document.documentElement.dataset.theme, this.style.light), dpr);
  }

  /** How many columns (rows in the vertical view) the picture shows: all, or the newest ones that the ridge look draws. */
  columnsAcross() {
    return this.style.kind === 'ridge' ? RIDGE_ROWS - 4 : ROWS;
  }

  /** The places where the DX station found its last callers, Hz, newest first (FUNC3.4). */
  setPlaces(places, fresh = true) {
    if (places.join() === this.places.join() && fresh === this.placesFresh) return;
    this.places = places;
    this.placesFresh = fresh; // the newest is not old yet: an old one is dimmed as its value on the card is
    this.dirty = true;
  }

  /** The triangles of the places at a frequency axis `len` long, the older ones first, so that the newest lies on top: `{points, newest}` (`placeTriangle`; the program's `dx_places`). */
  placeTriangles(len, dpr) {
    if (this.past) return [];
    return this.places
      .map((hz, i) => ({ points: placeTriangle(this.viewFracOfHz(hz), len, i === 0, dpr), newest: i === 0 }))
      .filter((p) => p.points)
      .reverse();
  }

  /** Draws the triangles of the places at the frequency axis: the newest full, the older ones dimmed; the newest outside the picture points over its edge. */
  paintPlaces(ctx, box, horizontal, dpr, plate) {
    ctx.save();
    ctx.lineWidth = 1.5 * dpr;
    ctx.strokeStyle = plate[0];
    ctx.fillStyle = plate[1]; // the colours of the labels: they are seen on every look of the picture, in the light theme too
    for (const { points, newest } of this.placeTriangles(horizontal ? box.h : box.w, dpr)) {
      ctx.globalAlpha = newest && this.placesFresh ? 1 : 0.5;
      ctx.beginPath();
      points.forEach(([along, away], k) => {
        const [x, y] = horizontal ? [box.x + away, box.y + along] : [box.x + along, box.y + box.h - away];
        if (k === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      });
      ctx.closePath();
      ctx.fill();
      ctx.stroke();
    }
    ctx.restore();
  }

  /** Whether the band of the capture is drawn: in a zoomed view only when one of its edges is in it (it would only make all of the picture lighter). */
  bandSeen() {
    if (this.past && this.dialMoved()) return false; // nothing of the tuning of now has a place on that picture
    const seen = (hz) => this.viewFracOfHz(hz) >= 0 && this.viewFracOfHz(hz) <= 1;
    return this.shownSpan() !== null || seen(this.band.from) || seen(this.band.to);
  }

  setMarkers(markers, band) {
    this.markers = markers;
    this.band = band;
    this.dirty = true;
  }

  /**
   * The horizontal view (T39.2): time runs to the right, the newest at the right edge; frequency runs down. The axis is at
   * the left and the seconds are under the picture, every marker is a line across the picture at its tone, and its text (the callsign,
   * `CQ` when it runs; the RTTY mark and space) stands at the right edge, on a dark backing, at that height.
   */
  drawHorizontal(ctx, w, h, dpr, col) {
    const ph = Math.round(pictureHeight(h / dpr) * dpr); // the seconds are under it
    const axisW = (this.shownSpan() === null ? this.zoomTicks(ph / dpr).strip : HAXIS_W) * dpr;
    const gap = LABEL_GAP * dpr;
    const labelColor = col.label || '#fff';
    const plate = plateLook(labelColor, this.style.light, col.night);
    ctx.font = `${Math.round(12 * dpr)}px ui-monospace, Consolas, monospace`;
    ctx.textBaseline = 'middle';
    // the text of a marker: its callsign (`call`, null when unknown) or, for the RTTY tones, its label
    // a channel without a known callsign is labelled with its frequency, as the program does (T39.32)
    const textOf = (m) => {
      if (!this.showLabel(m)) return null;
      let text;
      if (m.call !== undefined) text = m.call ?? (m.channel !== undefined ? `${Math.round(m.hz)} Hz` : null);
      else text = m.label || null;
      return text && m.tag ? `${queueMark(m.tag)} ${text}` : text;
    };
    // the strip of the labels has a fixed width while the labels are on (T39.39, as the program)
    const labelsOn = this.anim.labels || this.markers.some((m) => Boolean(m.rtty));
    const labelW = labelStripWidth(labelsOn, ctx.measureText('0'.repeat(HLABEL_CHARS)).width, w, gap);
    const pl = axisW;
    const pr = w - labelW;
    const box = { x: pl, y: 0, w: pr - pl, h: ph };
    this.labelHits = []; // the labels of this view take no clicks: those of the vertical one must not stay behind
    this.signs = [];
    this.picBox = { l: pl / dpr, t: 0, r: pr / dpr, b: ph / dpr, deep: ph / dpr };
    const yOf = (hz) => this.viewFracOfHz(hz) * ph;
    // the picture: the visible part of the turned image (night: in amber, as the vertical view)
    let source = this.offH;
    if (col.night) {
      if (this.amberDirty) {
        const img = this.offH.getContext('2d').getImageData(0, 0, this.offH.width, this.offH.height);
        this.amberH.getContext('2d').putImageData(new ImageData(amberRgba(img.data), img.width, img.height), 0, 0);
        this.amberDirty = false;
      }
      source = this.amberH;
    } else {
      this.amberDirty = true;
    }
    let [edgeA, edgeB] = this.edges();
    if (this.fine.piece) {
      source = this.fine.canvas;
      [edgeA, edgeB] = this.fine.part(this.shownView());
    }
    this.paintPicture(ctx, box, { x: 0, y: edgeA * source.height, w: source.width, h: (edgeB - edgeA) * source.height }, source, true, col, dpr);
    if (this.brightness < 1) {
      ctx.fillStyle = `rgba(0,0,0,${1 - this.brightness})`;
      ctx.fillRect(pl, 0, pr - pl, ph);
    }
    this.paintRange(ctx, box, true, dpr, plate, 'dim');
    if (this.band && this.bandSeen()) {
      ctx.fillStyle = 'rgba(255,255,255,0.12)';
      const y1 = yOf(this.band.from);
      ctx.fillRect(pl, y1, pr - pl, yOf(this.band.to) - y1);
    }
    // the marks first, then the texts on their backing (no line crosses a text): a short mark at each edge of the picture,
    // the RTTY space tone a thin dashed line across (T39.12; the same as the program)
    const labels = [];
    for (const m of this.seenMarkers()) {
      const py = Math.round(yOf(m.hz)) + 0.5;
      ctx.strokeStyle = m.plain ? labelColor : m.tag ? QUEUE_COLOR : m.alarm ? col.alarm : col.error;
      ctx.beginPath();
      if (m.plain) {
        ctx.lineWidth = dpr;
        ctx.setLineDash([DASH * dpr, DASH * dpr]);
        ctx.moveTo(pl, py);
        ctx.lineTo(pr, py);
        ctx.stroke();
        ctx.setLineDash([]);
      } else {
        ctx.lineWidth = 2 * dpr;
        ctx.moveTo(pl, py);
        ctx.lineTo(pl + TONE_MARK * dpr, py);
        ctx.moveTo(pr - TONE_MARK * dpr, py);
        ctx.lineTo(pr, py);
        ctx.stroke();
      }
      const t = this.onlyArrow(m) || m.target ? null : textOf(m);
      // the callsigns (and the RTTY tones) are placed first; a frequency label only where it fits at its own tone (T39.32)
      if (t) labels.push({ y: py, tone: py, text: t, m, prio: m.call != null || Boolean(m.rtty) });
    }
    this.drawLetters(ctx, box, dpr);
    // the same rule as the program (`place_labels`): a label moves down within half a row of its tone, else it is left out
    const tol = HLABEL_ROW_H * dpr;
    let shown = [];
    let last = -Infinity;
    for (const l of labels.filter((x) => x.prio).sort((a, b) => a.y - b.y)) {
      const y = Math.max(l.y, last + tol);
      if (y - l.y <= tol / 2 + 1e-3) {
        l.y = y;
        shown.push(l);
        last = y;
      }
    }
    const freeAt = (y) => shown.every((s) => Math.abs(s.y - y) >= tol - 1e-3);
    for (const l of labels.filter((x) => !x.prio).sort((a, b) => a.y - b.y)) {
      if (freeAt(l.y)) shown.push(l);
    }
    // the chosen station is never left out: it takes the place of the labels that stand in its way
    const chosen = labels.find((l) => l.m.chosen);
    if (chosen && !shown.includes(chosen)) shown = [...shown.filter((s) => Math.abs(s.y - chosen.tone) >= tol - 1e-3), chosen];
    const leftOut = labels.length - shown.length;
    for (const l of shown) {
      const tw = ctx.measureText(l.text).width;
      const [back, ink] = labelLook(l.m, col, plate);
      ctx.fillStyle = back;
      ctx.fillRect(pr + gap - 2 * dpr, l.y - tol / 2, tw + 4 * dpr, tol);
      ctx.fillStyle = ink;
      ctx.textAlign = 'left';
      ctx.fillText(l.text, pr + gap, l.y);
    }
    if (leftOut > 0) {
      // the counter goes to the lowest row that no label takes, beside the seconds
      let at = null;
      for (let y = h - tol / 2; y >= 0; y -= tol) {
        if (freeAt(y)) {
          at = y;
          break;
        }
      }
      if (at !== null) {
        const text = `+${leftOut}`;
        const tw = ctx.measureText(text).width;
        ctx.fillStyle = plate[0];
        ctx.fillRect(pr + gap - 2 * dpr, at - tol / 2, tw + 4 * dpr, tol);
        ctx.fillStyle = plate[1];
        ctx.textAlign = 'left';
        ctx.fillText(text, pr + gap, at);
      }
    }
    if (ph < h) this.paintTimeScale(ctx, box, dpr, col);
    // the flash after the marks and their labels, so that nothing covers it (UX38-2)
    this.paintEdges(ctx, box, true, dpr, labelColor);
    this.setArrow(this.paintRange(ctx, box, true, dpr, plate, 'note', this.seenMarkers().filter((m) => this.onlyArrow(m)).map(textOf)), dpr);
    this.paintPlaces(ctx, box, true, dpr, plate);
    this.paintPastMark(ctx, box, dpr, col);
    const sign = this.hoverSign();
    // the cursor: a thin line across the picture and its frequency inside it; none over a sign at the edge, where a click tunes nothing
    const hover = this.pointer && !sign ? this.viewFracAt(this.pointer) : null;
    if (hover !== null) {
      const py = hover * ph;
      const hz = this.g.hz_at_left + this.toImageFrac(hover) * this.g.hz_span;
      ctx.strokeStyle = 'rgba(255,255,255,0.5)';
      ctx.lineWidth = dpr;
      ctx.beginPath();
      ctx.moveTo(pl, py + 0.5);
      ctx.lineTo(pr, py + 0.5);
      ctx.stroke();
      ctx.textAlign = 'left';
      ctx.textBaseline = 'middle';
      // above the line, on a backing, because the letters of a station can stand there (FUNC6.3)
      const text = this.hoverLabel(hz);
      const ty = Math.max(8 * dpr, py - 11 * dpr);
      ctx.fillStyle = plate[0];
      ctx.fillRect(pl + 2 * dpr, ty - 8 * dpr, ctx.measureText(text).width + 4 * dpr, 16 * dpr);
      ctx.fillStyle = plate[1];
      ctx.fillText(text, pl + 4 * dpr, ty);
    }
    // the frequency axis at the left: a tick, and a label where there is room for it
    ctx.fillStyle = col.dim;
    ctx.strokeStyle = col.dim;
    ctx.lineWidth = dpr;
    ctx.font = `${Math.round(11 * dpr)}px system-ui, sans-serif`;
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    // the labels at the ends stand whole inside the canvas (they were cut in half at its edge); their neighbours give way where there is no room
    const half = 5.5 * dpr;
    const ticks = this.ticks().map(({ hz, label }) => {
      const y = yOf(hz);
      const at = Math.min(h - half, Math.max(half, y));
      return { hz, label, y, at, left: at - half, right: at + half };
    });
    const labelled = pickAxisLabels(ticks, 0);
    this.axisDrawn = ticks
      .filter((_, i) => labelled[i])
      .map((t) => ({ label: t.label, left: (pl - 6 * dpr - ctx.measureText(t.label).width) / dpr, right: pl / dpr - 6, top: t.left / dpr, bottom: t.right / dpr })); // read by the tests
    ticks.forEach(({ label, y, at }, i) => {
      ctx.beginPath();
      ctx.moveTo(pl - 4 * dpr, Math.round(y) + 0.5);
      ctx.lineTo(pl, Math.round(y) + 0.5);
      ctx.stroke();
      if (labelled[i]) ctx.fillText(label, pl - 6 * dpr, at);
    });
    ctx.textBaseline = 'top';
  }

  /**
   * The time scale of the horizontal view (T39.16, as the program) in the strip under the picture `box`: a tick every step seconds back from the
   * newest column (UX38-3), with its number of seconds at its left; a tick whose text would run past the left edge of the picture is left out.
   */
  paintTimeScale(ctx, box, dpr, col) {
    // an axis as that of the frequency
    ctx.font = `${Math.round(11 * dpr)}px system-ui, sans-serif`;
    ctx.textBaseline = 'middle';
    ctx.textAlign = 'right';
    ctx.fillStyle = col.dim;
    ctx.strokeStyle = col.dim;
    ctx.lineWidth = dpr;
    const bottom = box.y + box.h;
    // the step: the finest that keeps the labels apart (UX38-3)
    const across = this.columnsAcross();
    // the scale of a stopped picture counts from now too, as its mark does (FUNC8.5)
    const age = Math.round(this.pastToldS());
    const step = timeStepS(across, this.columnS(), box.w, (secs) => ctx.measureText(`-${secs + age} s`).width, TIME_LABEL_GAP * dpr);
    for (const { secs, frac } of timeTicks(across, this.columnS(), step)) {
      const x = Math.round(box.x + (1 - frac) * box.w) + 0.5;
      const text = `-${secs + age} s`;
      const right = x - 3 * dpr;
      if (right - ctx.measureText(text).width < box.x) continue;
      ctx.beginPath();
      ctx.moveTo(x, bottom);
      ctx.lineTo(x, bottom + 6 * dpr);
      ctx.stroke();
      ctx.fillText(text, right, bottom + (SECONDS_H / 2) * dpr);
    }
    ctx.textBaseline = 'top';
  }

  /** Whether the text of a marker is shown: the RTTY marks always, the others when the labels setting is on (T39.22). */
  showLabel(m) {
    return this.anim.labels || Boolean(m.rtty);
  }

  /**
   * The picture in its place: the rows of the look (or the ridge lines), slid by the smooth scrolling, the glow over it when it
   * is on (T39.22). `dst` and `src` are `{x, y, w, h}` in canvas pixels of the destination and of the source canvas.
   */
  paintPicture(ctx, dst, src, source, horizontal, col, dpr) {
    if (this.style.kind === 'ridge') {
      this.drawRidges(ctx, dst, horizontal, col, dpr);
      return;
    }
    const frac = this.slideFrac();
    // one row (or column) of the picture is the step of the sliding
    const step = (horizontal ? dst.w : dst.h) / ROWS;
    const dx = horizontal ? -frac * step : 0;
    const dy = horizontal ? 0 : frac * step;
    ctx.imageSmoothingEnabled = this.anim.smoothImage;
    ctx.drawImage(source, src.x, src.y, src.w, src.h, dst.x + dx, dst.y + dy, dst.w, dst.h);
    if (this.anim.bloom && !this.style.light && 'filter' in ctx) {
      // the glow: the picture blurred and lifted, drawn over it with a little strength (the mockup's screen blend; the
      // browsers without a canvas filter, Safari, show no glow)
      // the finer picture has three times as many columns: a glow of every third is enough
      const [gw, gh] = this.fine.piece ? (horizontal ? [source.width, Math.ceil(source.height / 3)] : [Math.ceil(source.width / 3), source.height]) : [source.width, source.height];
      const [sx, sy] = [gw / source.width, gh / source.height];
      if (this.glowDirty || this.glow.width !== gw || this.glow.height !== gh) {
        this.glow.width = gw;
        this.glow.height = gh;
        const g = this.glow.getContext('2d');
        g.clearRect(0, 0, this.glow.width, this.glow.height);
        g.filter = 'blur(4px) brightness(1.25)';
        g.drawImage(source, 0, 0, gw, gh);
        g.filter = 'none';
        this.glowDirty = false;
      }
      const alpha = ctx.globalAlpha;
      ctx.globalAlpha = 0.35;
      ctx.drawImage(this.glow, src.x * sx, src.y * sy, src.w * sx, src.h * sy, dst.x + dx, dst.y + dy, dst.w, dst.h);
      ctx.globalAlpha = alpha;
    } else {
      this.glowDirty = true;
    }
    if (this.style.crt) this.paintCrt(ctx, dst, dpr);
  }

  /** The scanlines and the vignette of the two CRT looks, over the picture (T39.22; as the mockup's `overlay`). */
  paintCrt(ctx, dst, dpr) {
    crtOverlay(ctx, dst, dpr);
  }

  /**
   * The flash at the edge where a station keys (T39.22, UX38-2, D-1): a tone whose level in the newest decoder row is 0.3 and
   * more flashes as a block in the label colour of the palette (white, amber at night), outlined in the ground colour of the
   * look, at the top (vertical) or the right edge (horizontal), at its frequency. The level follows the keying at any speed.
   */
  /** The tones that flash: the markers (the channels, or the tuning of the field), and the tuned station of the single mode even
   * before the decoder has opened its channel (T38.18, as the program). */
  flashTones() {
    const hzs = this.markers.filter((m) => !m.plain && m.hz !== undefined).map((m) => m.hz);
    if (this.flashHz !== null && !hzs.some((hz) => Math.abs(hz - this.flashHz) < 5)) hzs.push(this.flashHz);
    return hzs;
  }

  /** Whether the flash of tone `hz` is lit now: inside the picture and at the level of the newest decoder row (UX38-2, D-1). */
  flashLit(hz) {
    const view = this.viewFracOfHz(hz);
    if (view < 0 || view > 1) return false;
    const full = this.toImageFrac(view);
    const col = Math.min(this.g.cols - 1, Math.floor(full * this.g.cols));
    return this.history.levelNow(col, this.range, this.auto) >= FLASH_LEVEL;
  }

  /** The lit flashes as a signature: it changes when a flash lights or goes out (UX38b-5, CR38b-7). */
  litSignature() {
    return this.flashTones().map((hz) => (this.flashLit(hz) ? '1' : '0')).join('');
  }

  paintEdges(ctx, dst, horizontal, dpr, ink) {
    if (!this.anim.edge || this.past) return;
    const [fw, fh] = horizontal ? FLASH_H : FLASH_V;
    for (const hz of this.flashTones()) {
      const view = this.viewFracOfHz(hz);
      if (view < 0 || view > 1) continue;
      if (!this.flashLit(hz)) continue;
      const x = horizontal ? dst.x + dst.w - (2 + fw) * dpr : dst.x + view * dst.w - (fw / 2) * dpr;
      // the vertical flash stands on the newest rows, away from the labels at the axis
      const y = horizontal ? dst.y + view * dst.h - (fh / 2) * dpr : dst.y + FLASH_V_TOP * dpr;
      const { fill, outline } = flashColours(this.style.light, ink, this.style.bg);
      ctx.save();
      ctx.fillStyle = fill;
      ctx.fillRect(x, y, fw * dpr, fh * dpr);
      ctx.strokeStyle = outline;
      ctx.lineWidth = dpr;
      ctx.strokeRect(x - dpr / 2, y - dpr / 2, (fw * dpr) + dpr, (fh * dpr) + dpr);
      ctx.restore();
    }
  }

  /**
   * The ridge look (T39.22, the mockup's "Grzbiety"): every row is a profile line that rises with the level, the newest at the
   * top (vertical) or at the right edge (horizontal); each row covers the ones behind it with the ground colour.
   */
  drawRidges(ctx, dst, horizontal, col, dpr) {
    const POINTS = 120;
    // the mockup's canvas is 270 units high: the row step and the padding are in those units
    const step = 1 / (RIDGE_ROWS - 4);
    // the horizontal view: the swing is smaller there, as in the program (T39.26, B5)
    const RIDGE_SWING_H = 0.6;
    const amp = step * (horizontal ? RIDGE_SWING_H : 3.2);
    const pad = 2 / 270;
    const style = this.style;
    const frac = this.slideFrac();
    const { x, y, w, h } = dst;
    const at = (along, across) => (horizontal ? [x + (1 - across) * w, y + along * h] : [x + along * w, y + across * h]);
    const finer = this.fine.piece ? this.fine : null;
    const [from, to] = finer ? finer.part(this.shownView()) : this.edges();
    ctx.save();
    ctx.beginPath();
    ctx.rect(x, y, w, h);
    ctx.clip();
    const line = col.night ? [0xb0, 0x78, 0x40] : [95, 170, 205];
    for (let a = 0; a < RIDGE_ROWS; a++) {
      const base = (a + frac) * step;
      const units = (finer ?? this.history).unitsRow(a, this.range, this.auto, POINTS, from, to);
      const top = [];
      for (let i = 0; i < POINTS; i++) top.push({ along: i / (POINTS - 1), v: units[i], y: base - units[i] ** 1.1 * amp });
      const fd = 1 - style.fade * Math.min(1, a / RIDGE_ROWS);
      // the ground under the profile
      ctx.beginPath();
      const p0 = at(0, base + pad);
      ctx.moveTo(p0[0], p0[1]);
      for (const p of top) {
        const q = at(p.along, p.y);
        ctx.lineTo(q[0], q[1]);
      }
      for (let i = POINTS - 1; i >= 0; i--) {
        const q = at(top[i].along, base + pad);
        ctx.lineTo(q[0], q[1]);
      }
      ctx.closePath();
      ctx.fillStyle = `rgb(${style.bg[0]},${style.bg[1]},${style.bg[2]})`;
      ctx.fill();
      // the profile line, and the loud parts in the colour of their level
      ctx.lineWidth = 1.2 * dpr;
      ctx.strokeStyle = `rgba(${line[0]},${line[1]},${line[2]},${0.55 * fd})`;
      ctx.beginPath();
      top.forEach((p, i) => {
        const q = at(p.along, p.y);
        if (i) ctx.lineTo(q[0], q[1]);
        else ctx.moveTo(q[0], q[1]);
      });
      ctx.stroke();
      ctx.lineWidth = 1.8 * dpr;
      for (let i = 1; i < POINTS; i++) {
        const vv = Math.max(top[i].v, top[i - 1].v);
        if (vv <= 0.4) continue;
        const k = Math.round(vv * 255) * 3;
        ctx.strokeStyle = `rgba(${style.lut[k]},${style.lut[k + 1]},${style.lut[k + 2]},${fd})`;
        const q0 = at(top[i - 1].along, top[i - 1].y);
        const q1 = at(top[i].along, top[i].y);
        ctx.beginPath();
        ctx.moveTo(q0[0], q0[1]);
        ctx.lineTo(q1[0], q1[1]);
        ctx.stroke();
      }
    }
    ctx.restore();
  }

  /** Draws when something changed. Call from requestAnimationFrame. */
  draw() {
    const c = this.canvas;
    const dpr = window.devicePixelRatio || 1;
    const w = Math.max(1, Math.round(c.clientWidth * dpr));
    const h = Math.max(1, Math.round(c.clientHeight * dpr));
    if (c.width !== w || c.height !== h) {
      c.width = w;
      c.height = h;
      this.dirty = true;
    }
    this.goWithStation();
    // the rows slide between the steps of the decoder: a frame each time, with the smooth scrolling only
    if (this.anim.smoothScroll && this.rowAt) this.dirty = true;
    if (!this.dirty && !this.fine.dirty) return;
    this.dirty = false;
    const colours = this.colors();
    Object.assign(this.fine, { range: this.range, auto: this.auto });
    this.fine.show(this.zoom && this.shownView());
    if (this.fine.ask) this.fine.askNow();
    if (this.fine.piece) {
      // (the night is in the colours of this picture, so nothing is read back)
      if (this.picDirty || this.fine.dirty || this.fineNight !== colours.night) {
        this.fineNight = colours.night;
        this.glowDirty = true;
        this.fine.paint(this.range, this.auto, this.style, this.horizontal, colours.night ? amberRgba : null);
      }
      this.fineShown = true;
      this.picDirty = false;
    } else if (this.picDirty || this.fineShown) {
      this.fine.dirty = this.fineShown = false;
      this.picDirty = false;
      this.amberDirty = true;
      this.glowDirty = true;
      if (this.horizontal) {
        const rgba = this.history.renderHorizontal(this.range, this.auto, this.style);
        this.offH.getContext('2d').putImageData(new ImageData(rgba, this.offH.width, this.offH.height), 0, 0);
      } else {
        const rgba = this.history.render(this.range, this.auto, this.style);
        this.offCtx.putImageData(new ImageData(rgba, this.off.width, this.off.height), 0, 0);
      }
    }
    const ctx = c.getContext('2d');
    const col = colours;
    const axis = AXIS_H * dpr;
    const imgH = h - axis;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = col.panel;
    ctx.fillRect(0, 0, w, h);
    if (this.horizontal) {
      this.drawHorizontal(ctx, w, h, dpr, col);
      this.paintSelection(ctx, dpr, col);
      this.paintNote(ctx, dpr);
      return;
    }
    // a banner over the top moves the picture down under itself: the newest rows are seen, the oldest are behind the axis as long as it is there (FUNC6.4)
    const top = Math.max(0, Math.min(imgH, this.covered * dpr));
    const pic = { x: 0, y: top, w, h: imgH };
    const seen = { x: 0, y: top, w, h: imgH - top }; // the part of the picture that is seen
    this.picBox = { l: 0, t: top / dpr, r: w / dpr, b: imgH / dpr, deep: imgH / dpr };
    ctx.imageSmoothingEnabled = true;
    let [edgeA, edgeB] = this.edges();
    let source = this.off;
    if (col.night) {
      if (this.amberDirty) {
        const img = this.offCtx.getImageData(0, 0, this.off.width, this.off.height);
        this.amberCtx.putImageData(new ImageData(amberRgba(img.data), img.width, img.height), 0, 0);
        this.amberDirty = false;
      }
      source = this.amber;
    } else {
      this.amberDirty = true;
    }
    if (this.fine.piece) {
      source = this.fine.canvas;
      [edgeA, edgeB] = this.fine.part(this.shownView());
    }
    ctx.save();
    ctx.beginPath();
    ctx.rect(seen.x, seen.y, seen.w, seen.h);
    ctx.clip();
    this.paintPicture(ctx, pic, { x: edgeA * source.width, y: 0, w: (edgeB - edgeA) * source.width, h: source.height }, source, false, col, dpr);
    ctx.restore();
    if (this.brightness < 1) {
      ctx.fillStyle = `rgba(0,0,0,${1 - this.brightness})`;
      ctx.fillRect(0, top, w, imgH - top);
    }
    const labelColor = col.label || '#fff';
    const plate = plateLook(labelColor, this.style.light, col.night);
    this.paintRange(ctx, seen, false, dpr, plate, 'dim');
    const x = (hz) => this.viewFracOfHz(hz) * w;
    if (this.band && this.bandSeen()) {
      ctx.fillStyle = 'rgba(255,255,255,0.12)';
      ctx.fillRect(x(this.band.from), top, x(this.band.to) - x(this.band.from), imgH - top);
    }
    ctx.font = `${Math.round(12 * dpr)}px ui-monospace, Consolas, monospace`;
    ctx.textBaseline = 'top';
    // the lines first, then the labels on a dark backing, so that no line crosses a label; the lines and labels are
    // drawn after the picture, without any filter, in the colours of the palette
    const labels = [];
    let arrowLabels = [];
    // under a banner a low picture (Ragchew) has no room for a label and a line of words: the words stay, the callsign that raised the alarm is one of them,
    // and the labels are back when the banner goes
    const low = top > 0 && imgH - top < (LABEL_FLOOR_H + LINE_H) * dpr;
    const bare = low && this.style.kind !== 'ridge' && this.lettersWanted() !== null;
    for (const m of this.seenMarkers()) {
      const px = Math.round(x(m.hz));
      if (m.plain) {
        // a thin line (the space tone of the RTTY pair), with a short label on the outer side of the pair
        ctx.strokeStyle = labelColor;
        ctx.lineWidth = dpr;
        ctx.beginPath();
        ctx.moveTo(px + 0.5, top);
        ctx.lineTo(px + 0.5, imgH);
        ctx.stroke();
        if (m.label && this.showLabel(m)) labels.push({ px, m, arrow: '' });
        continue;
      }
      // the colour of the group of a scored station, a dashed line outside the scoring (M66, T66.4); the alarm comes first, then the queue (as in the program)
      ctx.strokeStyle = m.dxFree ? col.ok || '#50c878' : m.alarm ? col.alarm : m.tag ? QUEUE_COLOR : m.group && col[`group_${m.group}`] ? col[`group_${m.group}`] : col.error;
      ctx.lineWidth = (m.tag || m.dxFree ? 3 : 1.5) * dpr; // the DX station that is free: the colour of "ok" and a heavier line (T66.7)
      const inside = px >= 0 && px <= w;
      if (inside) {
        if (m.group === 'outside' && !m.tag && !m.alarm) ctx.setLineDash([6 * dpr, 4 * dpr]);
        ctx.beginPath();
        ctx.moveTo(px, top);
        ctx.lineTo(px, imgH);
        ctx.stroke();
        ctx.setLineDash([]);
      }
      if (this.onlyArrow(m)) {
        if (this.showLabel(m)) arrowLabels = [m.label, m.short].filter(Boolean).map((l) => tagged(m, l));
        continue;
      }
      if (this.showLabel(m) && !bare && !m.target) labels.push({ px: Math.min(w, Math.max(0, px)), m, arrow: inside ? '' : px < 0 ? '\u25c0 ' : '\u25b6 ' });
    }
    // S-1: a label takes its full text where it stays clear of the labels placed before it and of the triangles of the listening places, else its short form
    // (the frequency), else it is left out and counted in "+N" at the right end (the program's `place_floors`)
    const place = (px, m, text) => {
      const tw = ctx.measureText(text).width;
      const gap = LABEL_GAP * dpr;
      const wantsLeft = m.side === 'left' && px >= tw + gap + 2 * dpr;
      const placeLeft = wantsLeft || px + gap + tw > w;
      const lx = placeLeft ? px - gap : px + gap;
      const span = placeLeft ? [lx - tw - 2 * dpr, lx + 2 * dpr] : [lx - 2 * dpr, lx + tw + 2 * dpr];
      return { text, tw, lx, placeLeft, span };
    };
    const items = labels.map(({ px, m, arrow }) => ({ m, full: place(px, m, `${arrow}${tagged(m, m.label)}`), short: m.short ? place(px, m, `${arrow}${tagged(m, m.short)}`) : null }));
    // what a line of words must not touch: the triangles, the labels, the note of a tuning outside the picture, as [left, top, right, bottom]
    const taken = this.placeTriangles(w, dpr).map(({ points }) => {
      const [along, away] = [points.map((p) => p[0]), points.map((p) => p[1])];
      return [Math.min(...along), imgH - Math.max(...away), Math.max(...along), imgH - Math.min(...away)];
    });
    const atAxis = taken.map(([left, , right]) => [left, right]);
    const floorH = LABEL_FLOOR_H * dpr;
    // on a low picture there are fewer floors: the newest rows, on which the flash stands, stay free
    const free = imgH - top - (FLASH_V_TOP + FLASH_V[1]) * dpr;
    const most = Math.min(MAX_FLOORS, Math.floor(free / floorH));
    const floors = () => placeFloors(items.map((it) => ({ full: it.full.span, short: it.short ? it.short.span : null })), atAxis, 4 * dpr, most);
    let plan = floors();
    // the chosen station is never one of the "+N": only when it has no place it goes first, so that the labels do not jump at every choice
    const at = items.findIndex((it) => it.m.chosen);
    if (at >= 0 && !plan[at]) {
      items.unshift(...items.splice(at, 1));
      plan = floors();
    }
    let hidden = 0;
    // the labels stand at the axis, floor 0 beside it, so that the newest rows are free (FUNC6.4)
    const draw = (p, floor, m = null) => {
      const [back, ink] = labelLook(m, col, plate);
      const y = imgH - (floor + 1) * floorH;
      ctx.fillStyle = back;
      ctx.fillRect(p.span[0], y, p.span[1] - p.span[0], floorH);
      ctx.fillStyle = ink;
      ctx.textAlign = p.placeLeft ? 'right' : 'left';
      ctx.fillText(p.text, p.lx, y + 2 * dpr);
      const box = [p.span[0], y, p.span[1], y + floorH];
      taken.push(box);
      return box;
    };
    // where the labels of the stations stand, in CSS pixels: a click on one chooses its station (M66, T66.4)
    this.labelHits = [];
    this.signs = [];
    items.forEach((it, i) => {
      const pl = plan[i];
      if (!pl) {
        hidden++;
        return;
      }
      const [x0, y0, x1, y1] = draw(pl.short ? it.short : it.full, pl.floor, it.m).map((v) => v / dpr);
      if (it.m.channel === undefined) return;
      this.labelHits.push({ x0, x1, y0, y1, channel: it.m.channel });
      const view = this.viewFracOfHz(it.m.hz);
      if (view < 0 || view > 1) this.signs.push({ box: [x0, y0, x1, y1], hz: it.m.hz, channel: it.m.channel });
    });
    if (hidden > 0) {
      const text = `+${hidden}`;
      const tw = ctx.measureText(text).width;
      draw({ text, tw, lx: w - LABEL_GAP * dpr, placeLeft: true, span: [w - LABEL_GAP * dpr - tw - 2 * dpr, w - LABEL_GAP * dpr + 2 * dpr] }, 0);
    }
    const note = this.paintRange(ctx, seen, false, dpr, plate, 'note', arrowLabels);
    this.setArrow(note, dpr);
    this.drawLines(ctx, pic, seen, note ? [...taken, note] : taken, dpr);
    // the flash at the top edge, over all (UX38-2)
    this.paintEdges(ctx, seen, false, dpr, labelColor);
    this.paintPlaces(ctx, seen, false, dpr, plate);
    this.paintPastMark(ctx, seen, dpr, col);
    const hover = this.pointer && !this.hoverSign() ? this.viewFracAt(this.pointer) : null;
    if (hover !== null) {
      const px = hover * w;
      const hz = this.g.hz_at_left + this.toImageFrac(hover) * this.g.hz_span;
      let label = this.hoverLabel(hz);
      let color = plate[1];
      const pair = this.preview ? this.preview(Math.round(hz)) : null;
      // the text stands left of the station that a click takes, whose words are on the right, else right of the cursor, where no words begin so near;
      // `tone`: the trace that it leaves free too, that of the station, or the other one of the pair in RTTY
      const station = pair ? pair.tones[1] : this.hoverStation(hz);
      const tone = station ?? hz;
      const trace = x(tone);
      const left = (station !== null || this.wordUnder(this.pointer, this.picBox) !== null) && !leftOfTrace(this.wordSpots, tone, trace);
      ctx.lineWidth = dpr;
      if (pair) {
        // the pair as a click here would set it: two lines at both tones (2 px: a 1 px line is lost on the noise), red when a
        // tone would fall out of band; a tone that lies outside the picture is shown by an arrow at the edge it is beyond
        ctx.lineWidth = 2 * dpr;
        ctx.strokeStyle = pair.ok ? 'rgba(255,255,255,0.8)' : col.error;
        if (pair.ok && col.night) ctx.strokeStyle = 'rgba(224,168,114,0.9)';
        for (const tone of pair.tones) {
          const tx = Math.round(x(tone));
          if (tx < 0 || tx > w) {
            ctx.fillStyle = pair.ok ? ctx.strokeStyle : col.error;
            ctx.textBaseline = 'middle';
            ctx.textAlign = tx < 0 ? 'left' : 'right';
            ctx.fillText(tx < 0 ? '◀' : '▶', tx < 0 ? 2 * dpr : w - 2 * dpr, (top + imgH) / 2);
            ctx.textBaseline = 'top';
            continue;
          }
          ctx.beginPath();
          ctx.moveTo(tx, top);
          ctx.lineTo(tx, imgH);
          ctx.stroke();
        }
        ctx.lineWidth = dpr;
        label = pair.label;
        if (!pair.ok) color = col.error;
      } else {
        ctx.strokeStyle = 'rgba(255,255,255,0.5)';
        ctx.beginPath();
        ctx.moveTo(px, top);
        ctx.lineTo(px, imgH);
        ctx.stroke();
      }
      // the text at the top, on a backing, because a trace or a word can stand there; a pointer there has it below, so that it does not cover the word it is on
      const tw = ctx.measureText(label).width;
      const lx = noteFrom(px, trace, left, tw, [0, w], dpr);
      const at = this.pointer.y * dpr;
      const ty = at < top + (CURSOR_TEXT_H + 2) * dpr ? at + CURSOR_TEXT_BELOW * dpr : top;
      ctx.fillStyle = plate[0];
      ctx.fillRect(lx - 2 * dpr, ty, tw + 4 * dpr, CURSOR_TEXT_H * dpr);
      ctx.fillStyle = color;
      ctx.textBaseline = 'middle';
      ctx.textAlign = 'left';
      ctx.fillText(label, lx, ty + (CURSOR_TEXT_H / 2) * dpr);
      ctx.textBaseline = 'top';
    }
    // the axis
    ctx.fillStyle = col.dim;
    ctx.strokeStyle = col.dim;
    ctx.lineWidth = dpr;
    ctx.font = `${Math.round(11 * dpr)}px system-ui, sans-serif`;
    const ticks = this.ticks();
    const positions = ticks.map((tick, i) => {
      const px = Math.round(this.viewFracOfHz(tick.hz) * (w - 1)) + 0.5;
      const width = ctx.measureText(tick.label).width;
      const last = i === ticks.length - 1;
      // the first stands at its tick; the others are centred on theirs, the last kept inside the canvas (U18: right-aligned to its
      // tick it covered the place of "3000"); where the last tick is the edge of the picture it ends at the edge
      const left = i === 0 ? px : last ? Math.min(px - width / 2, w - width) : px - width / 2;
      return { px, left, right: left + width, hz: tick.hz, label: tick.label };
    });
    ctx.textAlign = 'left';
    // U18: the labels that would collide are chosen by rank (the ends, the thousands, the rest), not left to chance
    const shown = pickAxisLabels(positions, 5 * dpr);
    this.axisDrawn = positions.filter((_, i) => shown[i]).map((t) => ({ label: t.label, left: t.left / dpr, right: t.right / dpr })); // read by the tests
    positions.forEach((t, i) => {
      ctx.beginPath();
      ctx.moveTo(t.px, imgH);
      ctx.lineTo(t.px, imgH + 4 * dpr);
      ctx.stroke();
      if (shown[i]) ctx.fillText(t.label, t.left, imgH + 5 * dpr);
    });
    this.paintSelection(ctx, dpr, col);
    this.paintNote(ctx, dpr, top);
  }
}
