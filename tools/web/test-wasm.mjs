// T13.7: checks the built wasm in Node: features (SPEC 9.5), model parity, and a session.
// usage: node tools/web/test-wasm.mjs [web/dist/pkg | web/dist/pkg-simd] [more model directories ...]
// A model directory given after the pkg directory (absolute, or relative to the repository root) gets the same
// parity check as the models of the repository (M19: a model that is not in the repository).
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { keyedTone } from './lib.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const pkg = path.resolve(process.argv[2] ?? path.join(root, 'web/dist/pkg'));
const glue = await import(pathToFileURL(path.join(pkg, 'cw_web.js')).href);
glue.initSync({ module: fs.readFileSync(path.join(pkg, 'cw_web_bg.wasm')) });

let failures = 0;
function check(name, ok, detail = '') {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
}
const f32 = (p) => {
  const b = fs.readFileSync(path.resolve(root, p));
  return new Float32Array(b.buffer, b.byteOffset, b.byteLength / 4).slice();
};
const maxdiff = (a, b) => {
  if (a.length !== b.length) return Infinity;
  let m = 0;
  for (let i = 0; i < a.length; i++) m = Math.max(m, Math.abs(a[i] - b[i]));
  return m;
};

console.log(`build ${glue.version()}, simd128: ${glue.simd_enabled()}`);

// features against the golden vectors (SPEC 9.5: <= 2e-3)
{
  const got = glue.diag_features(f32('testdata/golden/chan_input_8k.f32'), 605.0);
  const want = f32('testdata/golden/feat_v1_expected.f32');
  const d = maxdiff(got, want);
  check('features f0=605 vs feat_v1_expected', got.length === 735 * 23 && d <= 2e-3, `frames ${got.length / 23}, max diff ${d.toExponential(2)}`);
}

// model outputs against the PyTorch reference (<= 1e-4)
// `testdata/model-tiny`, `models/cw-v1-s-v7` and `models/cw-v1-s-v6` are mandatory; the models of earlier versions exist
// only in the private repository and are checked when present.
const parityDirs = ['testdata/model-tiny', 'models/cw-v1-s-v7', 'models/cw-v1-s-v6'];
for (const dir of parityDirs) {
  if (!fs.existsSync(path.resolve(root, dir, 'model-stream.onnx'))) {
    check(`model present ${dir}`, false, 'missing: run `python3 tools/models/unpack.py`');
  }
}
for (const old of ['cw-v1-s', 'cw-v1-s-v3', 'cw-v1-s-v4', 'cw-v1-s-v5']) {
  if (fs.existsSync(path.resolve(root, 'models', old, 'model-stream.onnx'))) parityDirs.push(`models/${old}`);
  else console.log(`skipped (not present): models/${old}`);
}
for (const dir of [...parityDirs, ...process.argv.slice(3)]) {
  if (!fs.existsSync(path.resolve(root, dir, 'model-stream.onnx'))) continue;
  const meta = fs.readFileSync(path.resolve(root, dir, 'model.json'), 'utf8');
  const onnx = new Uint8Array(fs.readFileSync(path.resolve(root, dir, 'model-stream.onnx')));
  const t0 = performance.now();
  const d = glue.diag_model_parity(meta, onnx, f32(`${dir}/parity_feats.f32`), f32(`${dir}/parity_logits.f32`), f32(`${dir}/parity_key.f32`));
  check(`model parity ${dir}`, d <= 1e-4, `max diff ${d.toExponential(2)}, ${(performance.now() - t0).toFixed(0)} ms`);
  let threw = false;
  try { glue.diag_model_parity(meta, onnx.slice(0, 100), new Float32Array(23), new Float32Array(49), new Float32Array(4)); } catch { threw = true; }
  check(`damaged onnx throws ${dir}`, threw);
}

// configuration errors reach JS as exceptions with a reason
for (const bad of ['{', '{"sample_rate":12345}', '{"freq_hz":5}', '[]']) {
  let msg = null;
  try { glue.check_config(bad); } catch (e) { msg = String(e.message ?? e); }
  check(`check_config rejects ${bad}`, msg !== null && msg.includes('invalid configuration'), msg ?? '');
}
check('check_config accepts defaults', (() => { try { glue.check_config('{}'); return true; } catch { return false; } })());
check('peak_dbfs(0.5)', Math.abs(glue.peak_dbfs(new Float32Array([0.5])) + 6.0206) < 1e-3);

// runs a session over `audio` in blocks of 2048 and collects what it returns
function runSession(config, assets, audio) {
  const session = new glue.WebSession(JSON.stringify(config), assets);
  const r = { text: '', tnc: [], opened: 0, closed: 0, maxLevel: -120 };
  const take = (json) => {
    for (const e of JSON.parse(json)) {
      if (e.type === 'char') r.text += e.text;
      if (e.type === 'opened') r.opened++;
      if (e.type === 'closed') r.closed++;
    }
  };
  for (let i = 0; i < audio.length; i += 2048) {
    take(session.push_audio(audio.subarray(i, i + 2048)));
    r.tnc.push(...session.take_tnc_bytes());
    r.maxLevel = Math.max(r.maxLevel, session.level_dbfs());
  }
  take(session.finish());
  r.tnc.push(...session.take_tnc_bytes());
  r.line = new TextDecoder().decode(new Uint8Array(r.tnc));
  r.time = session.stream_time_s();
  session.free();
  return r;
}

const audio = keyedTone(['CQ', 'TEST']);
{
  // the classic decoder reads this clip as "CQY" natively as well: only the plumbing is checked
  const assets = new glue.WebAssets();
  const r = runSession({ sample_rate: 48000, decoder: 'classic', mode: 'fixed', freq_hz: 600 }, assets, audio);
  check('classic session: text, TNC bytes, channel events', r.text.startsWith('CQ') && r.line === r.text.trim() + '\r\n' && r.opened === 1 && r.closed === 1, JSON.stringify(r.text));
  check('session level and time', r.maxLevel > -8 && r.maxLevel < -4 && Math.abs(r.time - audio.length / 48000) < 0.1, `max level ${r.maxLevel.toFixed(2)} dBFS, ${r.time.toFixed(2)} s`);
  assets.free();
}

// the alarm of a running session: own callsign and watched callsigns (set_alert, set_watch)
{
  const assets = new glue.WebAssets();
  const session = new glue.WebSession(JSON.stringify({ sample_rate: 48000, decoder: 'classic', mode: 'fixed', freq_hz: 600 }), assets);
  const throws = (fn) => {
    try {
      fn();
      return false;
    } catch {
      return true;
    }
  };
  check('set_alert takes a callsign and refuses a word', !throws(() => session.set_alert('SP9XYZ', true, true)) && throws(() => session.set_alert('HELLO', true, true)));
  check('set_watch takes a JSON list', !throws(() => session.set_watch('["3Y0J","ZL7DX"]')) && !throws(() => session.set_watch('[]')));
  check('set_watch refuses bad JSON and a list over the limit (the 40 of the list and the DX callsign)', throws(() => session.set_watch('nope')) && throws(() => session.set_watch(JSON.stringify(Array.from({ length: 42 }, (_, i) => `K${i}ABC`)))));
  check('set_afc switches the automatic tuning of a running session (twice, on and off)', !throws(() => session.set_afc(false)) && !throws(() => session.set_afc(true)) && !throws(() => session.set_afc(true)));
  session.free();
  assets.free();
}

// the letters of the waterfall (FUNC6.2): words with places, a time for each row of the picture, and a second session that goes on with them
function lettersOfTheWaterfall(assets) {
  const picture = { letter_cols: 2.4, height: 111, lo_hz: 300, hi_hz: 1200, letter_h: 13.2, row_h: 10.5, uncertain_below: 0.6, unreadable_below: 0.3, revised: true, front: [] };
  const play = (session) => {
    const r = { rows: 0, times: [], words: [], lists: 0 };
    const take = () => {
      r.rows += session.take_spectrum_db().length / 4 / 486;
      r.times.push(...session.take_spectrum_times());
      const json = session.take_letters();
      if (json) [r.words, r.lists] = [JSON.parse(json), r.lists + 1];
    };
    for (let i = 0; i < audio.length; i += 2048) {
      session.push_audio(audio.subarray(i, i + 2048));
      take();
    }
    session.finish();
    take();
    return r;
  };
  const session = () => new glue.WebSession(JSON.stringify({ sample_rate: 48000, mode: 'fixed', freq_hz: 600 }), assets);
  const texts = (r) => r.words.map((w) => w.letters.map((l) => l.text).join('')).join(' ');
  const first = session();
  let refused = false;
  try { first.set_letters('{"picture":null}'); } catch (e) { refused = String(e.message ?? e).includes('letters'); }
  check('letters: a damaged request is refused', refused);
  first.set_letters(JSON.stringify({ columns_per_s: 8, picture }));
  const a = play(first);
  check('letters: the words of the text, sent again only when they change', texts(a) === 'CQ TEST' && a.lists <= 14, `${texts(a)}, ${a.lists} lists`);
  // a row is 1024 samples at 8 kHz: the middle of the first one is at 64 ms
  const step = a.times.every((t, i) => i === 0 || Math.abs(t - a.times[i - 1] - 0.032) < 1e-9);
  check('letters: every row of the picture has its time', a.rows > 50 && a.rows === a.times.length && Math.abs(a.times[0] - 0.064) < 1e-9 && step, `${a.rows} rows, ${a.times.length} times`);
  const letters = first.release_letters();
  first.free();
  const second = session();
  second.adopt_letters(letters);
  const b = play(second);
  const [old, now] = [b.words[0], b.words[2]];
  check('letters: the next session goes on with them on the same clock', texts(b) === 'CQ TEST CQ TEST' && Math.abs(now.at_s - old.at_s - (b.times[0] - a.times[0])) < 1e-6 && old.at_s < a.times.at(-1) && now.at_s > b.times[0], JSON.stringify([texts(b), old?.at_s, now?.at_s, b.times[0]]));
  second.set_letters('{"columns_per_s":16,"picture":null}');
  check('letters: none when the page wants none', second.take_letters() === '[]' && second.take_letters() === '');
  second.free();
}

// the neural session: the model comes from the assets
{
  const dir = 'models/cw-v1-s-v7';
  const assets = new glue.WebAssets();
  assets.set_model(fs.readFileSync(path.join(root, dir, 'model.json'), 'utf8'), new Uint8Array(fs.readFileSync(path.join(root, dir, 'model-stream.onnx'))));
  const t0 = performance.now();
  const probe = new glue.WebSession('{"sample_rate":48000}', assets);
  const startMs = performance.now() - t0;
  probe.free();
  const t1 = performance.now();
  const r = runSession({ sample_rate: 48000, mode: 'fixed', freq_hz: 600 }, assets, audio);
  const runMs = performance.now() - t1;
  check('neural session decodes CQ TEST', r.text.replace(/\s+/g, ' ').trim() === 'CQ TEST', JSON.stringify(r.text));
  check('neural session TNC bytes', r.line === 'CQ TEST\r\n', JSON.stringify(r.line));
  console.log(`INFO session start ${startMs.toFixed(0)} ms; ${(audio.length / 48000).toFixed(2)} s of audio in ${runMs.toFixed(0)} ms (RTF ${(audio.length / 48000 / (runMs / 1000)).toFixed(0)})`);
  lettersOfTheWaterfall(assets);
  assets.free();
  let threw = false;
  try { new glue.WebSession('{}', new glue.WebAssets()); } catch (e) { threw = String(e.message ?? e).includes('model'); }
  check('neural session without model throws', threw);
}

console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
