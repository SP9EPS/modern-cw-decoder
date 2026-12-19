// T43.2: the rules of the page for an IQ recording that need no browser: the typed centre frequency (the same vectors as
// `cw_iq::info::parse_center_khz`) and the choice of the recording among the files chosen together with its `.xattr` dump.
// usage: node tools/web/test-iq-info.mjs
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { centerLineFor, confirmCenterText, parseCenterInput, parseCenterKhz, centerReadout, splitChosen, onlyDumpName, refusalText, noteText, shortName, wavReason, centerHasUnit, HEADER_PROBE_BYTES, MAX_XATTR_BYTES } from '../../web/iq-info.js';
import { openWav } from '../../web/wav.js';

let failed = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failed++;
};

const vectors = JSON.parse(fs.readFileSync(fileURLToPath(new URL('../../testdata/ui/iq-center-vectors.json', import.meta.url)), 'utf8'));
for (const c of vectors.cases) {
  const got = parseCenterInput(c.text);
  const sameHz = c.hz === null ? got.hz === null : got.hz !== null && Math.abs(got.hz - c.hz) < 1e-6;
  check(`centre ${JSON.stringify(c.text)}`, got.state === c.state && sameHz && got.hint === c.hint, `got ${JSON.stringify(got)}, want ${c.state} ${c.hz} ${c.hint}`);
  if (c.state === 'valid') check(`readout ${JSON.stringify(c.text)}`, centerReadout(got.hz, vectors.rate) === c.readout, `${centerReadout(got.hz, vectors.rate)} != ${c.readout}`);
  if (c.state === 'valid') check(`line ${JSON.stringify(c.text)}`, centerLineFor(got.hz, vectors.rate, got.hint) === c.line, `${centerLineFor(got.hz, vectors.rate, got.hint)} != ${c.line}`);
  const khz = parseCenterKhz(c.text);
  // a number that needs its unit (`needs_unit`) is not taken as a frequency
  check(`khz ${JSON.stringify(c.text)}`, c.state !== 'valid' ? khz === null : Math.abs(khz - c.hz) < 1e-6);
}

for (const c of vectors.enter_cases) {
  const got = confirmCenterText(c.text);
  check(`Enter ${JSON.stringify(c.text)}`, got === c.enter, `${got} != ${c.enter}`);
  const again = parseCenterInput(got ?? c.text);
  const first = parseCenterInput(c.text);
  check(`Enter reads back ${JSON.stringify(c.text)}`, again.state === first.state && again.hz === first.hz && again.hint === first.hint);
}

const f = (name) => ({ name });
const names = (r) => (r ? [r.file.name, r.xattr && r.xattr.name] : null);
check('one file', JSON.stringify(names(splitChosen([f('a.wav')]))) === '["a.wav",null]');
check('the file and its dump', JSON.stringify(names(splitChosen([f('a.wav.xattr'), f('a.wav')]))) === '["a.wav","a.wav.xattr"]');
check('a dump of another file is not taken', JSON.stringify(names(splitChosen([f('a.wav'), f('b.wav.xattr')]))) === '["a.wav",null]');
check('only dumps: nothing', splitChosen([f('a.wav.xattr')]) === null);
check('only a dump chosen is named', onlyDumpName([f('a.wav.xattr')]) === 'a.wav.xattr' && onlyDumpName([f('a.wav')]) === null && onlyDumpName([]) === null);
check('no files: nothing', splitChosen([]) === null && splitChosen(null) === null && splitChosen(undefined) === null);
check('the first recording when two are chosen', names(splitChosen([f('b.wav'), f('a.wav')]))[0] === 'b.wav');
check('uppercase extension of the dump', names(splitChosen([f('A.WAV'), f('A.WAV.xattr')]))[1] === 'A.WAV.xattr');

const tr = (key, ...args) => `${key}:${args.join(',')}`;
check('refusal of a rate', refusalText({ code: 'rate_range', rate: 500 }, tr) === 'iq_rate_range:500');
const loc = (x) => x.replace('.', ',');
check('a remark: numbers localised, text as it is, keys translated', noteText({ key: 'iq_note_start', args: [{ N: '1.5 h' }, { K: 'iq_src_name' }, { T: 'a.b' }] }, tr, loc) === 'iq_note_start:1,5 h,iq_src_name:,a.b');
check('a name for the compact bar: the start and the end', shortName('abc') === 'abc' && shortName('abcdefghijklmnopqrst') === 'abcdefg…opqrst' && [...shortName('ż'.repeat(20))].length === 14);
check('the unit beside the field applies to a plain number only', centerHasUnit('7 MHz') && centerHasUnit('3528000hz') && !centerHasUnit('7048,5 ') && !centerHasUnit(''));
const trw = (key, ...args) => `${key}(${args.join(',')})`;
check('why a WAV file does not open: the code, else the raw text in brackets', wavReason({ code: 'empty' }, 'x', trw) === 'wav_why_empty()' && wavReason({ code: 'not_wav' }, 'x', trw) === 'wav_why_not_wav()' && wavReason({ code: 'truncated' }, 'x', trw) === 'wav_why_truncated()' && wavReason({ code: 'unsupported_format' }, 'x', trw) === 'wav_why_format()' && wavReason(null, 'Failed to read enough bytes.', trw) === 'wav_why_other(Failed to read enough bytes)' && wavReason(undefined, undefined, trw) === 'wav_why_other()');
check('refusal of an empty file', refusalText({ code: 'no_frames' }, tr) === 'iq_empty:');
check('limits of the page match the layer', HEADER_PROBE_BYTES === 1 << 20 && MAX_XATTR_BYTES === 1 << 20);

// the page's WAV reader takes the layout `pcmrecord` writes (a `fmt ` of 40 bytes with a plain code, `fact`, `auxi`), 16-bit and float
// (the program's reader takes the 16-bit one: "Open as audio" is offered for it, `audio_layout_ok`)
function recorderWav(float, frames) {
  const stride = float ? 8 : 4;
  const h = Buffer.alloc(252);
  h.write('RIFF', 0); h.writeUInt32LE(frames * stride + 244, 4); h.write('WAVE', 8);
  h.write('fmt ', 12); h.writeUInt32LE(40, 16); h.writeUInt16LE(float ? 3 : 1, 20); h.writeUInt16LE(2, 22);
  h.writeUInt32LE(48000, 24); h.writeUInt32LE(48000 * stride, 28); h.writeUInt16LE(stride, 32); h.writeUInt16LE(float ? 32 : 16, 34); h.writeUInt16LE(22, 36);
  h.write('fact', 60); h.writeUInt32LE(4, 64); h.writeUInt32LE(frames, 68);
  h.write('auxi', 72); h.writeUInt32LE(164, 76);
  h.write('data', 244); h.writeUInt32LE(frames * stride, 248);
  return new Blob([h, Buffer.alloc(frames * stride)]);
}
for (const float of [false, true]) {
  const wav = await openWav(recorderWav(float, 480)).catch((e) => e);
  check(`the page reads the layout of a recorder (${float ? 'float' : '16-bit'}, fmt of 40 bytes)`, wav.rate === 48000 && wav.frames === 480, String(wav));
}
const plain40 = await openWav(recorderWav(false, 10)).catch(() => null);
check('and plays it as its left channel', plain40 !== null && plain40.frames === 10);

if (failed) {
  console.log(`${failed} FAILED`);
  process.exit(1);
}
console.log('all passed');
