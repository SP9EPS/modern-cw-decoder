// The IQ recording that is open (T43.2): the rules the page applies before the wasm is asked (which of the chosen files is the
// recording and which its `.xattr`, the centre frequency typed for a file that has none). What the header says, and the texts
// of the numbers, come from the wasm (`iq_probe`, the same code the program uses).

/** How much of the start of a file the wasm is given to read the header (`cw_iq::info::HEADER_PROBE_BYTES`). */
export const HEADER_PROBE_BYTES = 1 << 20;
/** The most bytes read from a `.xattr` file (`cw_iq::iqfile::MAX_XATTR_BYTES`). */
export const MAX_XATTR_BYTES = 1 << 20;
/** Lowest and highest centre frequency that may be typed, kHz (`cw_iq::info::CENTER_MIN_KHZ`, `CENTER_MAX_KHZ`). */
export const CENTER_MIN_KHZ = 1;
export const CENTER_MAX_KHZ = 6_000_000;

/** A typed frequency without a unit above this is asked about, kHz (`cw_iq::info::CENTER_HF_MAX_KHZ`). */
export const CENTER_HF_MAX_KHZ = 30_000;
/** A typed frequency without a unit and with a decimal mark below this is asked about, kHz (`CENTER_MAYBE_MHZ_KHZ`). */
export const CENTER_MAYBE_MHZ_KHZ = 100;
/** A whole number typed without a unit that is at least this (kHz) and not in an amateur band is asked about: Hz meant? (`CENTER_MAYBE_HZ_KHZ`). */
export const CENTER_MAYBE_HZ_KHZ = 100_000;

// What is taken off the ends of a typed text and what stands between the groups of digits: the same lists as the Rust ones
// (`cw_iq::info`, EDGE_SPACES and SPACES). `String.trim` is not used: it takes a byte order mark off, the Rust `trim` does not.
const SPACES = [' ', '\u00a0', '\u202f'];
const EDGE_SPACES = [...SPACES, '\t', '\n', '\r'];

function trimEdges(text) {
  let a = 0;
  let b = text.length;
  while (a < b && EDGE_SPACES.includes(text[a])) a++;
  while (b > a && EDGE_SPACES.includes(text[b - 1])) b--;
  return text.slice(a, b);
}

/** Lower case for ASCII letters only (`toLowerCase` also turns the Kelvin sign into a `k`; the Rust rule does not). */
const asciiLower = (s) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());

/**
 * How the text typed for the centre frequency of a file that has none is read: `{state, hz, hint}` with `state` one of `empty`,
 * `not_number`, `out_of_range`, `needs_unit` (a whole number of 100000 or more without a unit, not in an amateur band: `hz` is the
 * number read as Hz, Hz meant?), `valid`, and for a valid one the frequency in Hz and `hint` (`maybe_mhz`, `above30_mhz` or
 * null). The same rule as `cw_iq::info::parse_center_input` (the vectors of `testdata/ui/iq-center-vectors.json` check both): a
 * number in kHz, or with a unit (MHz, kHz, Hz in any case), the comma or the point as the decimal mark, a space between
 * groups of three digits (`14 025,3`).
 */
export function parseCenterInput(text) {
  const t = trimEdges(String(text));
  if (t === '') return { state: 'empty', hz: null, hint: null };
  const bad = { state: 'not_number', hz: null, hint: null };
  const cut = t.search(/[^0-9.,\u0020\u00a0\u202f]/);
  const num = trimEdges(cut < 0 ? t : t.slice(0, cut));
  const unit = asciiLower(trimEdges(cut < 0 ? '' : t.slice(cut)));
  const factor = { '': 1, khz: 1, mhz: 1000, hz: 0.001 }[unit];
  if (factor === undefined) return bad;
  const mark = num.search(/[.,]/);
  const intPart = mark < 0 ? num : num.slice(0, mark);
  const frac = mark < 0 ? null : num.slice(mark + 1);
  if (frac !== null && !/^[0-9]*$/.test(frac)) return bad;
  const groups = intPart.split(/[ \u00a0\u202f]/);
  const allDigits = groups.every((g) => /^[0-9]+$/.test(g));
  const plain = groups.length === 1 && groups[0] !== '' && allDigits;
  const grouped = groups.length > 1 && allDigits && groups[0].length >= 1 && groups[0].length <= 3 && groups.slice(1).every((g) => g.length === 3);
  if (!(plain || grouped)) return bad;
  const khz = Number(`${groups.join('')}.${frac || '0'}`) * factor;
  const inBand = bandOf(khz * 1000) !== undefined;
  // 3528000 or 14025000 without a unit: nobody types a frequency of gigahertz in kHz, it is Hz
  if (unit === '' && frac === null && khz >= CENTER_MAYBE_HZ_KHZ && !inBand && khz / 1000 <= CENTER_MAX_KHZ) {
    return { state: 'needs_unit', hz: khz, hint: null };
  }
  if (!Number.isFinite(khz) || khz < CENTER_MIN_KHZ || khz > CENTER_MAX_KHZ) return { state: 'out_of_range', hz: null, hint: null };
  let hint = null;
  if (unit === '' && frac !== null && khz < CENTER_MAYBE_MHZ_KHZ) hint = 'maybe_mhz';
  else if (unit === '' && khz > CENTER_HF_MAX_KHZ && !inBand) hint = 'above30_mhz';
  return { state: 'valid', hz: khz * 1000, hint };
}

/** The centre frequency in Hz of the text typed in kHz, or null when it is not a frequency in range. */
export function parseCenterKhz(text) {
  const r = parseCenterInput(text);
  return r.state === 'valid' ? r.hz : null;
}

/**
 * What Enter in the field of the centre frequency makes of the typed text (`cw_iq::info::confirm_center_text`): the number of kHz
 * it was read as, with a point (`7,048 MHz` -> `7048`), or null when the text stays as it is (`430 MHz` as `430000` would be asked
 * about as Hz).
 */
export function confirmCenterText(text) {
  const r = parseCenterInput(text);
  if (r.state !== 'valid') return null;
  const plain = trimmed(r.hz / 1000, 3);
  const again = parseCenterInput(plain);
  return again.state === 'valid' && Math.abs(again.hz - r.hz) < 1e-6 && again.hint === r.hint ? plain : null;
}

/** A number with at most `decimals` decimals and no trailing zeros (`48`, `44.1`, `14025.3`). */
function trimmed(x, decimals) {
  const s = x.toFixed(decimals);
  return s.includes('.') ? s.replace(/0+$/, '').replace(/\.$/, '') : s;
}

const BANDS = [
  ['2200 m', 135.7e3, 137.8e3], ['630 m', 472.0e3, 479.0e3], ['160 m', 1.8e6, 2.0e6], ['80 m', 3.5e6, 4.0e6], ['60 m', 5.25e6, 5.45e6], ['40 m', 7.0e6, 7.3e6], ['30 m', 10.1e6, 10.15e6],
  ['20 m', 14.0e6, 14.35e6], ['17 m', 18.068e6, 18.168e6], ['15 m', 21.0e6, 21.45e6], ['12 m', 24.89e6, 24.99e6],
  ['10 m', 28.0e6, 29.7e6], ['6 m', 50.0e6, 54.0e6], ['4 m', 70.0e6, 70.5e6], ['2 m', 144.0e6, 148.0e6], ['70 cm', 430.0e6, 440.0e6], ['23 cm', 1240.0e6, 1300.0e6],
];

/** The amateur band (`[name, low, high]`) a frequency in Hz is in, or undefined. */
function bandOf(hz) {
  return BANDS.find(([, lo, hi]) => hz >= lo && hz <= hi);
}

/** The name of the amateur band a frequency in Hz is in (`20 m`), or an empty text. */
export function bandName(hz) {
  return bandOf(hz)?.[0] ?? '';
}

/** Whether the typed text has a unit of its own (`7 MHz`, `3528000 Hz`): the `kHz` beside the field does not apply (`cw_iq::info::center_has_unit`). */
export function centerHasUnit(text) {
  return /[A-Za-z]/.test(String(text));
}

/** `14025.3 kHz` (`cw_iq::info::khz_text`): a frequency in Hz in kHz with up to 3 decimals. */
export function khzText(hz) {
  return `${trimmed(hz / 1000, 3)} kHz`;
}

/** `7048 kHz (40 m)` (`cw_iq::info::center_text`): a frequency in Hz in kHz with the amateur band it is in. */
export function centerText(hz) {
  const band = bandOf(hz);
  return `${khzText(hz)}${band ? ` (${band[0]})` : ''}`;
}

/** `± 48 kHz → 7000–7096 kHz` (`cw_iq::info::band_text`): what a recording of `rate` frames per second centred on `hz` covers. */
export function bandText(hz, rate) {
  const half = rate / 2;
  const num = (x) => trimmed(x / 1000, 3);
  return `\u00b1 ${num(half)} kHz \u2192 ${num(Math.max(hz - half, 0))}\u2013${num(hz + half)} kHz`;
}

/** `= 14025 kHz (20 m) ± 48 kHz → 13977–14073 kHz` (`cw_iq::info::center_readout`): how a typed frequency was read. */
export function centerReadout(hz, rate) {
  return `= ${centerText(hz)} ${bandText(hz, rate)}`;
}

/** The line under the field for a text read as `hz` with the question `hint` (`cw_iq::info::center_line_for`): the readout, but for a number that may be MHz (`14,025`) without the span of the band. */
export function centerLineFor(hz, rate, hint) {
  return hint === 'maybe_mhz' ? `= ${centerText(hz)}` : centerReadout(hz, rate);
}

/**
 * Which of the chosen files is the recording, and which is its `<name>.xattr` dump (chosen with it, or dropped with it: a
 * page cannot look for a neighbouring file itself). The recording is the first file that is not a dump; the dump is the one
 * named after it. Returns `{ file, xattr }` (`xattr` may be null), or null when nothing but dumps was chosen.
 */
export function splitChosen(files) {
  const list = [...(files || [])];
  const isDump = (f) => f.name.toLowerCase().endsWith('.xattr');
  const file = list.find((f) => !isDump(f));
  if (!file) return null;
  const xattr = list.find((f) => isDump(f) && f.name === `${file.name}.xattr`) || null;
  return { file, xattr };
}

/** How many of the chosen files are not opened: all but the recording and its own `.xattr` dump (T55.5; one file plays at a time). */
export function skippedFiles(files, chosen) {
  const list = [...(files || [])];
  return list.filter((f) => f !== chosen.file && f !== chosen.xattr).length;
}

/** The name of the file when only `.xattr` dumps were chosen (nothing to open), else null. */
export function onlyDumpName(files) {
  const list = [...(files || [])];
  return list.length > 0 && splitChosen(list) === null ? list[0].name : null;
}

/**
 * The text of a remark of the reader (`info.notes` of `iq_probe`): its template under `key`, the values for its `{}` in order:
 * `{N}` a number with its unit (the decimal mark of the language, `local`), `{T}` text from the file as it is, `{K}` the key of
 * a translated text. `t` is the translator of the page.
 */
export function noteText(note, t, local) {
  const args = note.args.map((a) => ('N' in a ? local(a.N) : 'T' in a ? a.T : t(a.K)));
  return t(note.key, ...args);
}

/**
 * The first bytes of a `.xattr` file for the wasm, which decides whether the dump is used (at most 1 MiB, valid UTF-8): the
 * file is cut at one byte over the limit so that the wasm can tell it is too large.
 */
export async function readXattrBytes(xattrFile) {
  return new Uint8Array(await xattrFile.slice(0, MAX_XATTR_BYTES + 1).arrayBuffer());
}

/** The error text for a refused file: `refusal` is the object `iq_probe` returns, `t` the translator of the page. */
export function refusalText(refusal, t) {
  if (refusal && refusal.code === 'rate_range') return t('iq_rate_range', refusal.rate);
  return t('iq_empty');
}

/**
 * A file name for the compact bar (`cw_app::iq_file::short_name`): at most `max` characters, the start and the end of the name with
 * `…` between them (the names of recorders begin with the same date; their end tells the files apart).
 */
export function shortName(name, max = 14) {
  const chars = [...name];
  if (chars.length <= max || max < 3) return name;
  const head = Math.floor(max / 2);
  const tail = max - 1 - head;
  return `${chars.slice(0, head).join('')}…${chars.slice(chars.length - tail).join('')}`;
}

/**
 * Why a file does not open as a WAV file, translated: `problem` is what the wasm said of its first bytes (`{code}`, or null) and
 * `raw` the text of the page's own reader, which goes in brackets when no code fits (the same words as the program's `wav_reason`).
 */
export function wavReason(problem, raw, t) {
  const key = { empty: 'wav_why_empty', not_wav: 'wav_why_not_wav', truncated: 'wav_why_truncated', unsupported_format: 'wav_why_format', no_audio: 'wav_why_no_audio' }[problem?.code];
  return key ? t(key) : t('wav_why_other', String(raw ?? '').trim().replace(/\.$/, ''));
}
