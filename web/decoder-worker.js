// Decoder worker: owns the wasm decoder; receives audio blocks over a MessagePort and sends back
// events, text for the serial port, levels and statistics. Messages from the page:
//   {type:'init', base, simd?, place?}       load the wasm (SIMD variant when supported and not refused) and the model; `place` false: the readings of the second
//                                            opinion are never made by a worker of their own (second-worker.js, T67.27)
//   {type:'context', scp?}                   load the language model (and a callsign book, text) for decoding with context
//   {type:'book', scp?}                      load the callsign book alone (RTTY: the marks √ ≈ of the callsign chips, T52.4); answered by `bookLoaded`
//   {type:'start', config, port, place?, answerMs?}   create a session; `port` carries the audio blocks; `place` false: as for `init`, for this session;
//                                            `answerMs`: how long the worker of the second opinion may take for a reading (the tests shorten it)
//   {type:'mode', config}                    change mode or frequency while running
//   {type:'setcontext', config}              change the decoding context (the profile) of the running session; the session, its text and its cards go on
//   {type:'stop', keepRecording?, played?}            finish the session (a recording goes on when `keepRecording`: the receiver is being replaced; the commands for a running
//                                            session that arrive until the next `start` are held and run on the new session)
//   {type:'alert', call, near, partial}      change the own callsign of the alarm while running
//   {type:'watch', calls, quiet}             change the watched callsigns of the alarm while running (`quiet`: the DX callsign, one alarm)
//   {type:'afc', on}                         switch the automatic tuning on or off while running (no channel is closed)
//   {type:'checkcall', id, call}             is it a callsign (the rule of the alarm)? answered by `callchecked`
//   {type:'scprelease', seq, scp?}              the callsign book the decoding would use and its release, for the About tab, with what the settings say about the callsigns of ordinary traffic; answered by `scprelease`
//   {type:'view', view}                      the cards' work area, exchange and DX callsign
//   {type:'note', field, text} / {type:'newqso'} / {type:'clearcards'} / {type:'undoclear'}   the notes card (the last clear can be taken back)
//   {type:'learn', learn}                   the settings of the Learn area (M49): {on, unit, lag, channel, clear?}; `{type:'learnshow'}` reveals all text
//   {type:'away', s}                         the receiver of the bridge has been away for `s` seconds (0: it is there): the ages of the cards and the Radar count it
//   {type:'past', id, columns}                       the columns of the stopped waterfall that are to be made (FUNC8.5); they come as {type:'pasts', id, columns, db}
//   {type:'letters', ask, number}                   the speed of the picture and what the letters of the waterfall stand on (FUNC6.2: `Session::set_letters`: {columns_per_s, picture}, a `picture` of null for none); the words come as {type:'letters', json, number}
//   {type:'learnat', t} / {type:'learnword', upto}   the text at the stream time of a replay (null = live) / the start of the newest word (answer: {type:'learnword', start})
//   {type:'forecast', on}                   the forecast of the end of a QSO on the Radar card (M50, T50.5; off by default)
//   {type:'sap', sap}                       Smart S&P (M50): {own_wpm, strategy}; {type:'sapaction', action, id}: an action on the queue "Next Best Station" (answer: {type:'sapresult', id, result})
//   {type:'quizanswer', i} / {type:'quizdismiss'}   the quiz after an exchange (T49.12): the answer 0 to 3 / close the question; the question comes as {type:'quiz', json} (`null` = none)
//   {type:'swaproles', channel}              the roles of the exchange on the card swap (X or the button); `channel` is the picked card or none
//   {type:'catalogue', id}                   load the contest catalogue, answered by `catalogue`
//   {type:'mark', kind, text, t?}            the operator marks the present moment (Ctrl+B), or the stream time `t` (Ctrl+Shift+B: the time the window was opened)
//   {type:'journal', id}                     the session journal (event log) so far or of the last session, answered by `journal`
//   {type:'contrast', db}                    dynamic range of the waterfall colours
//   {type:'tune', id, kind, ...}             tuning arithmetic of the waterfall (click, wheel), answered by `tuned`
// Messages to the page: journal, journalfull, loaded, contextLoaded, bookLoaded, started, events, spectrum, letters, cards, catalogue, tnc, level, channels, tuned, stopped, error,
// second ({on, why}: whether a worker of its own makes the readings of the second opinion, and why not any more).

// a module with one v128 instruction: valid only where WebAssembly SIMD is supported
const SIMD_PROBE = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11,
]);
const HEADER = 2; // see capture-processor.js
const LEVEL_EVERY_MS = 100;
const CHANNELS_EVERY_MS = 500;
const LETTERS_EVERY_MS = 100;

let glue = null;
let assets = null;
let model = null;
let modelReady = null;
let session = null;
// the text of the Learn area of the last session, all revealed (T49.19): "Show all" after Stop posts it once
let stoppedReveal = null;
let learnJson = null; // the settings of the Learn area (M49); a new session gets the last ones
let port = null;
let simd = false;
let stats = null;
let contrastDb = 45;
const RECORDING_LIMIT = 64 * 1024 * 1024;
let recordingBytes = null;
let lastJournal = null; // {parts, full, size} of the last finished session
// While the receiver is replaced (from `stop` with `keepRecording` until the next `start` ends) the commands for a
// running session wait here and run on the new session: none of them is lost or answered with "no session".
let holding = false;
let held = [];
const HOLDABLE = new Set(['mode', 'setcontext', 'record', 'alert', 'watch', 'afc', 'view', 'mark', 'note', 'newqso', 'clearcards', 'undoclear', 'swaproles', 'learn', 'learnshow']);

const post = (message, transfer) => self.postMessage(message, transfer || []);

// The time stretch of the slow replay of the Learn area (T49.5): the monitor worklet sends pieces of the sound over a port of its own and gets the
// stretched sound back. The stretcher is `cw_stretch::Stretcher`, the code the program runs.
//
// Farnsworth (T49.20) goes before the stretcher: `cw_stretch::Farnsworth` lengthens the gaps of the plan the session makes from the key stretches
// (`WebSession.farnsworth_plan`) and the stretcher, if the speed is below 1, slows what it gives. The answer then says where the output is in the
// source by `marks` (`[output sample, source sample, source per output sample, ...]`) instead of the one `src0` and `r`.
let stretcher = null;
let farnsworth = null;
let stretchGen = -1;
let farnsVersion = -1;
function onStretchPort(port) {
  port.onmessage = (e) => {
    const m = e.data;
    if (!glue || !glue.WebStretcher || (m.farns && !glue.WebFarnsworth)) {
      port.postMessage({ gen: m.gen, failed: true });
      return;
    }
    const fresh = m.start >= 0 || stretchGen !== m.gen;
    if (fresh || (m.r < 0.999) !== !!stretcher) {
      if (stretcher) stretcher.free();
      stretcher = m.r < 0.999 ? new glue.WebStretcher(m.r, m.farns ? 0 : m.start >= 0 ? m.start : 0) : null;
    }
    if (fresh || !!m.farns !== !!farnsworth) {
      if (farnsworth) farnsworth.free();
      farnsworth = m.farns ? new glue.WebFarnsworth() : null;
      farnsVersion = -1;
    }
    stretchGen = m.gen;
    if (farnsworth && session && session.farnsworth_version() !== farnsVersion) {
      farnsVersion = session.farnsworth_version();
      farnsworth.set_plan(session.farnsworth_plan());
    }
    if (!farnsworth) {
      const src0 = stretcher.source_pos();
      const out = stretcher.push(m.samples);
      port.postMessage({ gen: m.gen, out, src0, r: m.r }, [out.buffer]);
      return;
    }
    const mid = farnsworth.push_at(m.src, m.samples);
    const r = stretcher ? m.r : 1;
    const fo0 = stretcher ? stretcher.source_pos() : farnsworth.out_len() - mid.length;
    const out = stretcher ? stretcher.push(mid) : mid;
    // output sample k is at about fo0 + k * r of the output of Farnsworth; its marks map that to the source
    const fm = out.length > 0 ? farnsworth.marks(fo0, fo0 + out.length * r) : [];
    const marks = new Float64Array((fm.length / 3) * 3);
    for (let i = 0; i < fm.length; i += 3) {
      marks[i] = (fm[i] - fo0) / r;
      marks[i + 1] = fm[i + 1];
      marks[i + 2] = fm[i + 2] ? 0 : r;
    }
    port.postMessage({ gen: m.gen, out, marks, r }, [out.buffer]);
  };
}

let assetBase = './dist/';
let wasmDir = '';

async function init({ base, simd: allowSimd, place }) {
  placeAllowed = place !== false;
  const t0 = performance.now();
  assetBase = base;
  simd = allowSimd !== false && WebAssembly.validate(SIMD_PROBE);
  const dir = `${base}${simd ? 'pkg-simd' : 'pkg'}/`;
  wasmDir = dir;
  glue = await import(`${dir}cw_web.js`);
  await glue.default({ module_or_path: new URL(`${dir}cw_web_bg.wasm`, self.location.href) });
  // the default model is named once, in tools/web/build.sh, which writes it into build-id.js
  await import(`${base}build-id.js`);
  model = self.CW_MODEL || null;
  assets = new glue.WebAssets();
  const cty = await fetchOptional(`${base}data/cty.dat`, 'text');
  if (cty) assets.set_cty(cty);
  ctySet = Boolean(cty);
  if (zoomAsk.piece) setZoom({ ...zoomAsk, columns: [] });
  post({ type: 'loaded', ms: Math.round(performance.now() - t0), simd, model, version: glue.version(), geometry: JSON.parse(glue.waterfall_geometry()) });
  // the model is read when the page starts (2 MB, the same file Start needs): a missing file is the state of the page
  // ("Loading failed", Start off; T39.44), not a surprise at Start. The page's Start waits for the same read.
  loadModel().catch((err) => post({ type: 'error', where: 'model', message: String(err && err.message ? err.message : err) }));
}

function loadModel() {
  if (!modelReady) {
    modelReady = fetchModel().catch((err) => {
      modelReady = null;
      throw err;
    });
  }
  return modelReady;
}

async function fetchModel() {
  if (!model) throw new Error('dist/build-id.js names no model: run tools/web/build.sh');
  const modelDir = `${assetBase}models/${model}/`;
  const [meta, onnx] = await Promise.all([
    fetch(`${modelDir}model.json`).then((r) => {
      if (!r.ok) throw new Error(`model.json: HTTP ${r.status}`);
      return r.text();
    }),
    fetch(`${modelDir}model-stream.onnx`).then((r) => {
      if (!r.ok) throw new Error(`model-stream.onnx: HTTP ${r.status}`);
      return r.arrayBuffer();
    }),
  ]);
  assets.set_model(meta, new Uint8Array(onnx));
}

// The second opinion in a worker of its own (T67.27; docs/SPEC.md §35, "Osobny wątek roboczy strony"). A reading takes up to 0.6 s; made here it holds up the text and
// the waterfall. The sessions leave the orders of the readings at the desk of `assets` while that is open, second-worker.js makes them, one after another, and the
// answers go back to the desk. The desk is open from the start of that worker on, as long as it answers: on a slow computer it
// takes seconds to load, and the orders wait. Without it every reading is made here, also one that was ordered.
// A reading that comes late is left out and holds up nothing (T67.33e), so that worker may be slow: only a long silence ends it.
const ANSWER_MS = 60000;
let placeAllowed = true; // false: the page does not want it (the URL parameter `noplace`)
let place = null; // {worker, key, ready, timer}: `key` = what its reader was made of, `timer` = runs until it is ready and while an order is out
let answerMs = ANSWER_MS;
const readerFiles = {}; // what the reader is made of, as it is in the assets
let readerFilesVersion = 0;
let sessionPlace = true; // what the start of the session said

function giveFile(name, value) {
  assets[`set_${name}`](value);
  readerFiles[name] = value;
  readerFilesVersion += 1;
}

/** The session has this configuration now (`on` false: its readings are made here): the other worker gets the same reader, or ends. */
function placeFor(config, on = true) {
  if (!placeAllowed || !on || config.decoder !== 'neural' || !(config.context && config.context.second === true)) {
    placeEnd('');
    return;
  }
  // (the callsigns of ordinary traffic may be for one station only: then the mode makes another reader too, T67.68)
  const key = `${readerFilesVersion} ${glue.active_calls_for(config.mode === 'multi')} ${JSON.stringify(config.context)}`;
  if (place && place.key === key) {
    if (place.ready) post({ type: 'second', on: true, why: '' });
    return;
  }
  try {
    if (!place) placeStart();
    place.key = key;
    // (an order of the new session comes after this message, so it finds the new reader)
    place.taught = false;
    place.worker.postMessage({ type: 'reader', config: JSON.stringify(config), files: readerFiles });
  } catch (err) {
    placeEnd(String(err && err.message ? err.message : err)); // a browser without workers in a worker
  }
}

function placeStart() {
  const worker = new Worker(new URL('./second-worker.js', import.meta.url), { type: 'module' });
  const mine = { worker, key: '', ready: false, timer: null };
  place = mine;
  worker.onmessage = ({ data: m }) => {
    if (place !== mine) return;
    if (m.type === 'error') {
      placeEnd(m.message);
    } else if (m.type === 'ready') {
      if (!mine.ready) {
        clearTimeout(mine.timer);
        mine.timer = null;
      }
      mine.ready = true;
      post({ type: 'second', on: true, why: '' });
      if (!mine.taught) foreignTeach(); // a model that came before this worker was ready
    } else if (m.type === 'foreign') {
      // the reader may be another one meanwhile (a new session, another context), without the model
      if (mine.taught) foreignLearn();
      else foreignTeach();
    } else if (m.type === 'answer') {
      clearTimeout(mine.timer);
      mine.timer = null;
      if (assets.answer_order(new Uint8Array(m.answer)) && stats) stats.elsewhere++;
      placeSend();
    }
  };
  worker.onerror = (e) => {
    e.preventDefault(); // the page would take it for an error of this worker
    if (place === mine) placeEnd(e.message || 'second-worker.js');
  };
  mine.timer = setTimeout(() => placeEnd('no start'), ANSWER_MS);
  worker.postMessage({ type: 'load', dir: wasmDir });
  assets.read_elsewhere(true);
}

/** Sends the next order when none is out: one that is given up meanwhile is never sent. */
function placeSend() {
  if (!place || !place.ready || place.timer !== null) return;
  const order = assets.take_order();
  if (!order) return;
  place.timer = setTimeout(() => placeEnd('no answer'), answerMs);
  place.worker.postMessage({ type: 'order', order: order.buffer }, [order.buffer]);
}

/** The readings are made here from now on, until a session starts or its context changes. */
function placeEnd(why) {
  if (assets) assets.read_elsewhere(false);
  if (place) {
    clearTimeout(place.timer);
    place.worker.terminate();
    place = null;
  }
  foreignLearn(); // a model that waited for that worker
  post({ type: 'second', on: false, why });
}

// The language model of the conversations that are not in English (T74.5; docs/SPEC.md §35, "Język rozmowy"; about 2 MB compressed): it is fetched when a station
// speaks such a language for the first time, never before. The text goes on meanwhile, read as an English one, and so it does when the file does not come;
// it is asked for again after a minute, never while a request is out. The other worker gets the model first, because the session orders readings with it from
// then on; while that worker starts, the model waits for it.
const FOREIGN_AGAIN_MS = 60000;
let foreignAgainMs = FOREIGN_AGAIN_MS;
let foreignLm = null; // its text, until the next sessions get it from the assets
let foreignAsked = -Infinity;
let foreignComing = false; // a request is out
async function foreignCheck() {
  if (!session || !session.wants_foreign() || foreignComing || foreignLm !== null || performance.now() - foreignAsked < foreignAgainMs) return;
  foreignAsked = performance.now();
  foreignComing = true;
  try {
    foreignLm = await fetchOptional(`${assetBase}models/lm-ragchew-foreign-v2.json`, 'text');
  } finally {
    foreignComing = false;
  }
  foreignTeach();
}

function foreignTeach() {
  if (foreignLm === null) return;
  if (!place) {
    foreignLearn();
    return;
  }
  if (!place.ready) return;
  place.taught = true;
  place.worker.postMessage({ type: 'foreign', json: foreignLm });
}

function foreignLearn() {
  if (foreignLm === null) return;
  const t0 = performance.now();
  try {
    if (session) session.learn_foreign(foreignLm);
    giveFile('foreign_lm', foreignLm);
    post({ type: 'foreign', ms: Math.round(performance.now() - t0) });
  } catch (err) {
    console.warn('lm-ragchew-foreign-v2.json', err); // a damaged file: the page goes on without it
  }
  foreignLm = null;
}

let contextLoaded = null; // what was loaded: {userScp: boolean, rolling: boolean, second: boolean}
let lmTexts = { standard: null, ragchew: null }; // the language models once read (the assets hold the one in use)
let bundledScp = false; // the callsign book in the assets is the bundled one (not a file of the person)
let activeSet; // the callsigns of ordinary traffic (T67.68): undefined = not asked for yet, else {bytes, bad} or null (the page has no such file)
let secondSet = false; // the character model of the second opinion is in the assets (T67.7)
let wordsSet = false; // the word lists of the "revise as it goes" configuration are in the assets (T48.10)
let abbrevSet = false; // the abbreviations too
let ctySet = false; // the country file is in the assets
let lmGiven = null; // the language model in the assets (one of `lmTexts`)
let lost = new Set(); // the files the network did not give (offline and not stored, or the server failed): not the same as a file the page does not have
// Fetches a file of the context data; a missing optional file gives null.
async function fetchOptional(url, as) {
  lost.delete(url);
  try {
    const r = await fetch(url);
    if (r.status >= 500) lost.add(url);
    if (!r.ok) return null;
    return as === 'text' ? await r.text() : await r.arrayBuffer();
  } catch {
    lost.add(url);
    return null; // not there (offline, not cached): the feature works without it
  }
}

// The callsigns of ordinary traffic with their weights (`active-calls.txt`, T67.68), beside the callsign book: once read they stay. Which decoder uses
// them is decided by the library. A page without the file works as before, and so does one with a file that is no such list. The answer is what
// the settings say: {calls, days}, {bad: true} or null.
async function loadActive() {
  const url = `${assetBase}data/active-calls.txt`;
  if (activeSet === undefined) {
    const bytes = await fetchOptional(url, 'bytes');
    if (!bytes) {
      if (!lost.has(url)) activeSet = null;
      return null;
    }
    if (activeSet !== undefined) return activeSet; // read meanwhile
    giveFile('active', new Uint8Array(bytes));
    activeSet = JSON.parse(assets.active_json()) ?? { bad: true };
  }
  return activeSet;
}

// The language model and the word lists of the "revise as it goes" configuration (T48.10), when `rolling` is wanted: the ragchew model
// (2.2 MB) in place of `lm-v1`, and `scowl-60.txt` (0.76 MB) with `cw-abbrev.txt`. A missing file is not an error: without the model the
// page keeps `lm-v1` (and the segments), without the word list the configuration has no word bonus; the page is told what is missing.
// With `second` the character model of the second opinion (`lm-v1.json`, T67.7) goes to the assets too, whatever model the context has; the answer says
// whether it was there (`second`: true or false; absent when it was not asked for). Its text is read once (`lmTexts.standard`).
async function loadContext({ scp, rolling, second }) {
  const again = lost.size > 0; // T67.39: what the network did not give the last time is asked for once more
  lost = new Set();
  if (!assets) throw new Error('the decoder is not loaded');
  const userScp = typeof scp === 'string' && scp.length > 0;
  const wantRolling = rolling === true;
  const wantSecond = second === true;
  // a file that was missing is tried again at the next start (as the word lists are): the cache answers only when everything asked for is there
  const complete = (!wantSecond || secondSet) && (!wantRolling || (contextLoaded?.files?.lm === true && contextLoaded.files.words === true));
  if (contextLoaded && complete && !again && contextLoaded.userScp === userScp && !userScp && contextLoaded.rolling === wantRolling && contextLoaded.second === wantSecond) {
    post({ type: 'contextLoaded', ms: 0, lmBytes: 0, cached: true, lost: 0, rolling: contextLoaded.files, ...(wantSecond ? { second: secondSet } : {}) });
    return;
  }
  const t0 = performance.now();
  let files = null; // {lm: boolean, words: boolean} with `rolling`
  if (wantRolling) {
    if (lmTexts.ragchew === null) lmTexts.ragchew = await fetchOptional(`${assetBase}models/lm-ragchew-open-v2.json`, 'text');
    // the lists stay in the assets once read (there is no way to take them out), so they are fetched only until they are there: a
    // later failed fetch must not report them missing while the library still uses them
    if (!wordsSet) {
      const words = await fetchOptional(`${assetBase}data/scowl-60.txt`, 'text');
      if (words) {
        giveFile('words', words);
        wordsSet = true;
      }
    }
    if (wordsSet && !abbrevSet) {
      const abbrev = await fetchOptional(`${assetBase}data/cw-abbrev.txt`, 'text');
      if (abbrev) giveFile('abbrev', abbrev);
      abbrevSet = Boolean(abbrev);
    }
    files = { lm: lmTexts.ragchew !== null, words: wordsSet };
  }
  if (!files || !files.lm) {
    if (lmTexts.standard === null) {
      const lmResponse = await fetch(`${assetBase}models/lm-v1.json`).catch((err) => {
        throw new Error(`models/lm-v1.json: ${err.message}`);
      });
      if (!lmResponse.ok) throw new Error(`models/lm-v1.json: HTTP ${lmResponse.status}`);
      lmTexts.standard = await lmResponse.text();
    }
  }
  const lm = files && files.lm ? lmTexts.ragchew : lmTexts.standard;
  if (lm !== lmGiven) giveFile('lm', lm);
  lmGiven = lm;
  const tSecond = performance.now();
  if (wantSecond && !secondSet) {
    if (lmTexts.standard === null) lmTexts.standard = await fetchOptional(`${assetBase}models/lm-v1.json`, 'text');
    if (lmTexts.standard !== null) {
      giveFile('second_lm', lmTexts.standard);
      secondSet = true;
    }
  }
  const secondMs = Math.round(performance.now() - tSecond); // the fetch of its character model and `set_second_lm` (0 when it was there already)
  let book = 'none';
  if (userScp) {
    giveFile('scp', new TextEncoder().encode(scp));
    bundledScp = false;
    book = 'file';
  } else if (bundledScp) {
    book = 'bundled'; // read before and still in the assets
  } else {
    const bundled = await fetchOptional(`${assetBase}data/MASTER.SCP`, 'bytes');
    if (bundled) {
      giveFile('scp', new Uint8Array(bundled));
      bundledScp = true;
      book = 'bundled';
    }
  }
  if (book !== 'none') await loadActive();
  if (!ctySet) {
    const cty = await fetchOptional(`${assetBase}data/cty.dat`, 'text');
    if (cty) assets.set_cty(cty);
    ctySet = Boolean(cty);
  }
  contextLoaded = { userScp, rolling: wantRolling, second: wantSecond, files };
  post({ type: 'contextLoaded', ms: Math.round(performance.now() - t0), lmBytes: lm.length, book, cty: ctySet, lost: lost.size, rolling: files, ...(wantSecond ? { second: secondSet, secondMs } : {}) });
}

// RTTY without its context (T69.2) has no language model and no revisions, but the callsign book gives its callsign chips the marks √ ≈ (T52.4): the book alone
// is read here, a callsign book of the person or the bundled one, as `loadContext` does, and neither the language model nor `cty.dat`. A missing
// bundled file is not an error: the chips have no marks.
async function loadBook({ scp }) {
  if (!assets) throw new Error('the decoder is not loaded');
  const userScp = typeof scp === 'string' && scp.length > 0;
  let book = 'none';
  if (userScp) {
    giveFile('scp', new TextEncoder().encode(scp));
    bundledScp = false;
    contextLoaded = null; // the book of a later `loadContext` may not be the one that is cached
    book = 'file';
  } else if (bundledScp) {
    book = 'bundled'; // read before, by this function or by `loadContext`: not fetched again
  } else {
    const bundled = await fetchOptional(`${assetBase}data/MASTER.SCP`, 'bytes');
    if (bundled) {
      giveFile('scp', new Uint8Array(bundled));
      bundledScp = true;
      book = 'bundled';
    }
  }
  post({ type: 'bookLoaded', book });
}

// Spots for the logger (M41, T41.7d): the page says which callsign the spots are for and what the radio says; they are kept here so that a
// session that starts later gets them, and the spots the session makes go to the page (which hands them to the bridge).
let spotsNode = null;
let spotsRadioJson = 'null';
let sessionAnchor = null;

function applySpots(withNode) {
  if (!session) return;
  if (withNode) session.set_spots(spotsNode ? JSON.stringify({ node: spotsNode, start_unix: sessionAnchor ?? Date.now() / 1000 }) : 'null');
  session.set_spots_radio(spotsRadioJson);
}

function spotsMessage(m) {
  if (m.type === 'spots') {
    spotsNode = m.node || null;
    applySpots(true);
  } else {
    spotsRadioJson = m.radio || 'null';
    applySpots(false);
  }
}

// The letters on the waterfall (FUNC6.2). The picture stays on the screen when a session ends and goes on with the next one: between two sessions
// its letters wait here, and a picture of another size still gets its own list.
let lettersJson = 'null';
let lettersNumber; // of the question, sent back with the words: an answer to an older one is dropped by the page (T67.46b)
let oldLetters = null;
let lettersAt = 0;
function postLetters(from) {
  const json = from.take_letters();
  if (!json) return;
  lettersAt = performance.now();
  post({ type: 'letters', json, number: lettersNumber });
}
function lettersSettings({ ask, number }) {
  lettersNumber = number;
  lettersJson = JSON.stringify(ask ?? null);
  const from = session || oldLetters;
  if (!from) return;
  from.set_letters(lettersJson);
  postLetters(from);
}

/** Sends the films of the contacts that are over (FUNC5.4). */
function postFilms(from) {
  for (let film = from.take_film(); film; film = from.take_film()) postFilm({ type: 'film' }, film);
}
function postFilm(message, film) {
  const sound = film.sound();
  post({ ...message, json: film.json(), sound }, [sound.buffer]);
  film.free();
}
/** The film of the contact going on, or null. */
function filmNow() {
  const film = session?.film_now();
  if (film) postFilm({ type: 'filmnow' }, film);
  else post({ type: 'filmnow', json: null });
}

let quietTone = null; // the tone the panel "A place for CQ" asks about (FUNC4.3), null while it is closed
let quietAt = 0;

/** Twice a second: how long nothing has been heard at that tone. */
function postQuiet() {
  if (quietTone === null || performance.now() - quietAt < 500) return;
  quietAt = performance.now();
  const json = session.quiet_here(quietTone);
  post({ type: 'quiet', json: json || null });
}

function quietSettings({ hz, reset }) {
  quietTone = Number.isFinite(hz) ? hz : null;
  quietAt = 0;
  if (reset && session) session.quiet_reset();
}

let otherAsked = null; // where the decoder listens, while the page waits for a first letter: is there a signal somewhere else (T67.38a)
let otherAt = 0;

let lastTracks = ''; // the last list of tracks sent to the page (T39.67)

// The zoomed waterfall (FUNC8): the sound of the picture and its finer spectrum. It lives as long as the picture, over the sessions.
let zoomer = null; // `WebZoom`
let zoomAsk = { id: 0, piece: null, columns: [] };
const ZOOM_SLICE_MS = 8;

function setZoom({ id, piece, columns }) {
  if (!glue) {
    zoomAsk = { id, piece, columns }; // `init` comes back to it
    return;
  }
  zoomer ??= new glue.WebZoom();
  zoomer.set(piece?.thin ?? 0, piece?.first ?? 0, piece?.cols ?? 0);
  const waits = zoomAsk.columns.length > 0;
  zoomAsk = { id, piece, columns: piece ? columns : [] };
  if (!waits) makeColumns();
}

/** Makes the columns that the page asked for, a few at a time: between two slices the sound that has come is decoded. */
function makeColumns() {
  const { id, piece, columns } = zoomAsk;
  if (!piece || columns.length === 0) return;
  const end = performance.now() + ZOOM_SLICE_MS;
  const done = [];
  const made = [];
  while (columns.length > 0 && performance.now() < end) {
    const [no, rows] = columns.splice(0, 2);
    const db = zoomer.column(no, rows);
    if (db.length === 0) continue; // its sound is gone
    done.push(no, rows);
    made.push(db);
  }
  if (made.length > 0) {
    const db = new Float32Array(made.length * piece.cols);
    made.forEach((m, i) => db.set(m, i * piece.cols));
    post({ type: 'zoomed', id, columns: done, db }, [db.buffer]);
  }
  if (columns.length > 0) setTimeout(makeColumns, 0);
}

// the stopped picture of the waterfall (FUNC8.5): its columns that are to be made, those of the newest question only
let pastAsk = { id: 0, columns: [] };

function setPast({ id, columns }) {
  if (!glue) return; // without the engine there is no sound either
  zoomer ??= new glue.WebZoom();
  const waits = pastAsk.columns.length > 0;
  pastAsk = { id, columns };
  if (!waits) makePast();
}

/** As `makeColumns`, the columns of today's bins. */
function makePast() {
  const { id, columns } = pastAsk;
  if (columns.length === 0) return;
  const end = performance.now() + ZOOM_SLICE_MS;
  const done = [];
  const made = [];
  while (columns.length > 0 && performance.now() < end) {
    const [no, rows] = columns.splice(0, 2);
    const db = zoomer.plain(no, rows);
    if (db.length === 0) continue; // its sound is gone
    done.push(no, rows);
    made.push(db);
  }
  if (made.length > 0) {
    const db = new Float32Array(made.length * made[0].length);
    made.forEach((m, i) => db.set(m, i * m.length));
    post({ type: 'pasts', id, columns: done, db }, [db.buffer]);
  }
  if (columns.length > 0) setTimeout(makePast, 0);
}

/** The rows of the picture that `from` has made since the last call: `{db, times, numbers, zoom}`, or null. The zoomed picture takes their sound here. */
function takeSpectrum(from) {
  const db = from.take_spectrum_db();
  const times = from.take_spectrum_times();
  zoomer ??= new glue.WebZoom();
  zoomer.feed(from);
  const numbers = zoomer.take_numbers();
  const rows = zoomer.take_rows();
  return db.length > 0 ? { db, times, numbers, zoom: rows.length > 0 ? { id: zoomAsk.id, rows } : null } : null;
}

function emit(json, bytes, picture) {
  if (session) {
    // a channel opened or closed: its list goes with the cards, or the label at its tone would have no callsign until the next list (T39.36)
    if (json && /"type":"(opened|closed)"/.test(json)) postChannels();
    const cards = session.take_cards();
    if (cards) post({ type: 'cards', json: cards });
    const spots = session.take_spots();
    if (spots) post({ type: 'spots', json: spots });
    const learn = session.take_learn();
    if (learn) post({ type: 'learn', json: learn });
    postQuiz();
    const keyruns = session.take_keyruns();
    if (keyruns) post({ type: 'keyruns', json: keyruns });
    const stations = session.take_stations();
    if (stations) post({ type: 'stations', json: stations });
    const radar = session.take_radar();
    if (radar) post({ type: 'radar', json: radar });
    postTrace();
    postHand();
    postFilms(session);
    if (performance.now() - lettersAt >= LETTERS_EVERY_MS) postLetters(session);
    postQuiet();
  }
  if (json && json !== '[]') post({ type: 'events', json });
  const drawn = Boolean(picture);
  if (drawn) post({ type: 'spectrum', ...picture }, [picture.db.buffer, picture.times.buffer, ...(picture.zoom ? [picture.zoom.rows.buffer] : [])]);
  if (session && drawn) {
    // the confirmed tracks, for the click that snaps to one (T39.67): sent when the list changed
    // the exact frequencies (the program decides the 30 Hz limit with the same numbers); the list is sent when one moved by 0.1 Hz
    const hz = Array.from(session.track_freqs());
    const key = hz.map((x) => x.toFixed(1)).join(',');
    if (key !== lastTracks) {
      lastTracks = key;
      post({ type: 'tracks', hz });
    }
  }
  if (bytes && bytes.length > 0) post({ type: 'tnc', bytes }, [bytes.buffer]);
}

async function start({ config, port: p, place: elsewhere, answerMs: ms, foreignAgainMs: again }) {
  if (!glue || !assets) throw new Error('the decoder is not loaded');
  if (session) throw new Error('a session is already running');
  try {
    if (!config.decoder || config.decoder === 'neural') await loadModel();
    session = new glue.WebSession(JSON.stringify(config), assets);
    answerMs = ms > 0 ? ms : ANSWER_MS;
    foreignAgainMs = again > 0 ? again : FOREIGN_AGAIN_MS;
    sessionPlace = elsewhere !== false;
    placeFor(config, sessionPlace);
    stoppedReveal = null;
    if (learnJson) session.set_learn(learnJson);
    if (sapJson) session.set_sap(sapJson);
    if (forecastOn) session.set_forecast(true);
    if (oldLetters) session.adopt_letters(oldLetters);
    oldLetters = null;
    session.set_letters(lettersJson);
    sessionAnchor = config.anchor_unix_s ?? null;
  } catch (err) {
    p.close();
    holding = false;
    held = [];
    throw err;
  }
  lastJournal = null;
  // spots must never break the start of a session: a refusal is reported and the session goes on without them
  try {
    applySpots(true);
  } catch (err) {
    post({ type: 'error', where: 'spots', message: String(err && err.message ? err.message : err) });
  }
  session.set_contrast_db(contrastDb);
  stats = { elsewhere: 0, leftBefore: assets.orders_left_out(), fullSent: false, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0, lastLevel: 0, lastChannels: 0, level: -120, dropped: 0, rate: config.sample_rate };
  port = p;
  port.onmessage = onAudio;
  post({ type: 'started' });
  // what was asked while the receiver was replaced goes to the new session, in the order it was asked
  holding = false;
  const waiting = held;
  held = [];
  for (const m of waiting) await handle(m);
}

function onAudio(e) {
  const buffer = e.data;
  if (buffer.clock && session) {
    // the receiver of the bridge came back after an outage: the hours count from here on anew (T44.41). The place is that of the sound, not of
    // the decoder, which reads behind it.
    for (const { offset, unix, late } of buffer.clock) {
      const at = stats.audioS + offset / stats.rate;
      session.set_clock_point(at, unix);
      post({ type: 'clock', t: at, unix, late });
    }
    return;
  }
  if (buffer.receiver && session) {
    session.set_receiver(true);
    return;
  }
  if (buffer.holes && session) {
    // sound is missing in the block that comes next: a word that is open there is cut (T44.43)
    for (const { offset, filled } of buffer.holes) session.sound_hole(offset, filled);
    return;
  }
  if (!(buffer instanceof ArrayBuffer) || !session) return;
  const block = new Float32Array(buffer);
  const samples = block.subarray(HEADER);
  if (recordingBytes !== null) recordAudio(samples);
  const t0 = performance.now();
  let json;
  try {
    json = session.push_audio(samples);
  } catch (err) {
    post({ type: 'error', where: 'audio', message: String(err && err.message ? err.message : err) });
    port.postMessage(buffer, [buffer]);
    return;
  }
  const spent = performance.now() - t0;
  stats.busyMs += spent;
  stats.calls++;
  stats.maxCallMs = Math.max(stats.maxCallMs, spent);
  stats.audioS += (block.length - HEADER) / stats.rate;
  stats.dropped = block[0];
  stats.level = Math.max(stats.level, session.level_dbfs());
  placeSend();
  foreignCheck();
  emit(json, session.take_tnc_bytes(), takeSpectrum(session));
  postLevels(block[0]);
  // the buffer goes back to the pool of the worklet
  port.postMessage(buffer, [buffer]);
}

/** The level and the channel list for the page, at their own pace (the audio path and the playback of an IQ run share it). */
function postLevels(dropped) {
  const now = performance.now();
  if (now - stats.lastLevel >= LEVEL_EVERY_MS) {
    stats.lastLevel = now;
    post({
      type: 'level',
      db: stats.level,
      dropped,
      streamTime: session.stream_time_s(),
      busyMs: stats.busyMs,
      audioS: stats.audioS,
      calls: stats.calls,
      maxCallMs: stats.maxCallMs,
      elsewhere: stats.elsewhere,
      leftOut: assets.orders_left_out() - stats.leftBefore,
    });
    stats.level = -120;
    if (!stats.fullSent && session.journal_full()) {
      stats.fullSent = true;
      post({ type: 'journalfull', size: session.journal_size() });
    }
  }
  if (now - stats.lastChannels >= CHANNELS_EVERY_MS) postChannels();
  if (otherAsked && now - otherAt >= 1000) {
    otherAt = now;
    post({ type: 'othertone', ask: otherAsked, hz: session.elsewhere(otherAsked.hz, otherAsked.reach, ...otherAsked.shown) ?? null });
  }
}

function postChannels() {
  stats.lastChannels = performance.now();
  post({ type: 'channels', json: session.channels_json() });
}

function recordAudio(samples) {
  const pcm = new DataView(new ArrayBuffer(samples.length * 2));
  for (let i = 0; i < samples.length; i++) {
    pcm.setInt16(i * 2, Math.round(Math.max(-32768, Math.min(32767, samples[i] * 32768))), true);
  }
  recordingBytes += pcm.byteLength;
  post({ type: 'recordedAudio', bytes: pcm.buffer }, [pcm.buffer]);
  if (recordingBytes >= RECORDING_LIMIT) endRecording(true);
}

function endRecording(full = false) {
  recordingBytes = null;
  post({ type: 'recordingEnded', full });
}

function mode({ config }) {
  if (!session) throw new Error('no session');
  emit(session.set_mode(JSON.stringify(config)), session.take_tnc_bytes(), takeSpectrum(session));
}

function contextSettings({ config }) {
  if (!session) throw new Error('no session');
  const json = session.set_context(JSON.stringify(config), assets);
  placeFor(config, sessionPlace);
  emit(json, session.take_tnc_bytes(), takeSpectrum(session));
}

function viewSettings({ view }) {
  if (!session) return;
  session.set_view(JSON.stringify(view));
}

// Smart S&P (M50, T50.3): the own speed and the strategy; kept for the next session. The queue "Next Best Station" (T50.4): an action carries the
// key of the moment it was pressed; the answer is {type:'sapresult', id, result}. Nothing of it is sent to a radio.
let sapJson = null;
let forecastOn = false;
function postRadar() {
  if (!session) return;
  const radar = session.take_radar();
  if (radar) post({ type: 'radar', json: radar });
}
// no sound comes while the receiver of the bridge is away, so the lists with ages are asked for here
function receiverAway({ s }) {
  if (!session) return;
  session.set_away(s);
  const cards = session.take_cards();
  if (cards) post({ type: 'cards', json: cards });
  postRadar();
}
function forecastSetting({ on }) {
  forecastOn = !!on;
  if (!session) return;
  session.set_forecast(forecastOn);
  postRadar();
}
function sapSettings({ sap }) {
  sapJson = JSON.stringify(sap);
  if (!session) return;
  session.set_sap(sapJson);
  postRadar();
}
function sapAction({ action, id }) {
  if (!session) {
    post({ type: 'sapresult', id, result: { outcome: 'cancelled' } });
    return;
  }
  const result = JSON.parse(session.sap_action(JSON.stringify(action)));
  post({ type: 'sapresult', id, result });
  postRadar();
}

// the Learn area (M49): the delay, the unit, the mask; "show all"
function learnSettings({ learn }) {
  if (learn && learn.clear) stoppedReveal = null; // the text was cleared: nothing of the last session is shown again
  learnJson = JSON.stringify(learn);
  if (session) session.set_learn(learnJson);
  postQuiz();
  postHand();
}
// the question of the quiz after an exchange (T49.12) when it changed; `null` in the JSON takes it off the screen
// the class of the hand of the operator under the last row (T49.17) when it changed; `null` in the JSON takes it away
function postHand() {
  if (!session) return;
  const hand = session.take_hand();
  if (hand) post({ type: 'hand', json: hand });
}
function postTrace() {
  if (!session) return;
  const trace = session.take_trace();
  if (trace) post({ type: 'trace', json: trace });
}
function postQuiz() {
  if (!session) return;
  const quiz = session.take_quiz();
  if (quiz) post({ type: 'quiz', json: quiz });
}
function quizAnswer({ i }) {
  if (session) session.quiz_answer(i);
  postQuiz();
}
function quizDismiss() {
  if (session) session.quiz_dismiss();
  postQuiz();
}
function learnShow() {
  if (session) session.learn_show_all();
  else if (stoppedReveal) {
    post({ type: 'learn', json: stoppedReveal });
    stoppedReveal = null;
  }
}
// the sound of the Learn area is a replay or a pause at stream time `t` (T49.4): the text shows what the sound has reached; null = live
function learnAt({ t }) {
  if (!session) return;
  session.set_learn_time(typeof t === 'number' ? t : NaN);
  const learn = session.take_learn();
  if (learn) post({ type: 'learn', json: learn });
  postQuiz();
  postTrace();
  postHand();
}
// "from the last word": the stream time of the first letter of the newest word that began by `upto` (null = now), null when there is none
function learnWord({ upto }) {
  const start = session ? session.learn_word_start(typeof upto === 'number' ? upto : NaN) : NaN;
  post({ type: 'learnword', start: Number.isFinite(start) ? start : null });
}

/**
 * The journal of a session, in its parts of about 1 MB (up to 60 MB together). When the browser has no memory for all of them, the parts so far
 * are the answer, marked as not whole: the rest of the page must go on.
 */
function readJournal(s) {
  const parts = [];
  let full = s.journal_full();
  let size = s.journal_size();
  try {
    for (let i = 0; ; i++) {
      const part = s.journal_part(i);
      if (!part) break;
      parts.push(part);
    }
  } catch {
    full = true;
    size = parts.reduce((n, p) => n + p.length, 0);
  }
  return { parts, full, size };
}

function journalRequest({ id }) {
  const j = session ? readJournal(session) : lastJournal;
  post(j ? { type: 'journal', id, ...j } : { type: 'journal', id, parts: null, full: false });
}

function markSettings({ kind, text, t }) {
  if (!session) return;
  if (typeof t === 'number' && Number.isFinite(t)) session.mark_at(kind, text || '', t);
  else session.mark(kind, text || '');
}

// the roles of the exchange on the card swap (T38.19): the cards go out at once, not with the next block of audio
function swapSettings({ channel }) {
  if (!session) return;
  session.swap_exchange_roles(channel ?? undefined);
  const cards = session.take_cards();
  if (cards) post({ type: 'cards', json: cards });
}

function noteSettings(m) {
  if (!session) return;
  if (m.type === 'note') session.edit_note(m.field, m.text);
  else if (m.type === 'newqso') session.new_qso();
  else if (m.type === 'undoclear') session.undo_clear_cards();
  else session.clear_cards();
}

// the contest catalogue and the list files it names, made into entries by the decoder
async function loadCatalogue({ id }) {
  if (!glue) throw new Error('the decoder is not loaded');
  const r = await fetch(`${assetBase}contests/contests.json`);
  if (!r.ok) throw new Error(`contests.json: HTTP ${r.status}`);
  const text = await r.text();
  const lists = {};
  for (const name of JSON.parse(glue.contest_list_names(text))) {
    const l = await fetch(`${assetBase}contests/${name}`);
    if (l.ok) lists[name] = await l.text();
  }
  post({ type: 'catalogue', id, json: glue.contest_catalogue(text, JSON.stringify(lists)) });
}

function alertSettings({ call, near, partial }) {
  if (session) session.set_alert(call, near, partial);
}

function afcSettings({ on }) {
  if (session) session.set_afc(on === true);
}

/** The radio was retuned (T40.11): every tone moved by `delta` Hz; the channels follow, nothing is closed. */
function shiftTracks({ delta }) {
  if (session && Number.isFinite(delta)) session.shift_tracks(delta);
}

/** A new reading of the radio the sound comes from, taken at `at` seconds of the page's clock (T39.36): the channels and the callsigns follow a
 * dial turned by hand; 'null' = none. */
function readDial({ radio, at }) {
  if (session) emit(session.read_dial(radio, at), session.take_tnc_bytes(), takeSpectrum(session));
}

/** The radio's PTT (T40.9): the operator transmits (true) or does not; what is decoded in between is the own transmission. */
function transmitting({ on }) {
  if (session) session.set_transmitting(Boolean(on));
}

function watchSettings({ calls, quiet }) {
  if (session) session.set_watch(JSON.stringify({ calls, quiet: quiet || [] }));
}

// The About tab's question on the callsign book (T-R10): the file the user chose, else the copy that comes with the page.
// Touches no session; the release is read by the same wasm code that reads the book.
async function scpRelease({ seq, scp }) {
  if (!glue) throw new Error('the decoder is not loaded');
  let bytes = null;
  let source = 'none';
  if (typeof scp === 'string' && scp.length > 0) {
    bytes = new TextEncoder().encode(scp);
    source = 'file';
  } else {
    const bundled = await fetchOptional(`${assetBase}data/MASTER.SCP`, 'bytes');
    if (bundled) {
      bytes = new Uint8Array(bundled);
      source = 'bundled';
    }
  }
  let release = null;
  if (bytes) {
    const book = new glue.WebAssets();
    book.set_scp(bytes);
    release = book.scp_release() ?? null;
    book.free();
  }
  // the callsigns of ordinary traffic belong to a book: without one they are not used
  const active = bytes && assets ? await loadActive() : null;
  post({ type: 'scprelease', seq, loaded: bytes !== null, source, release, active });
}

function checkCall({ id, call }) {
  if (!glue) throw new Error('the decoder is not loaded');
  try {
    post({ type: 'callchecked', id, ok: true, call: glue.check_my_call(call) });
  } catch {
    post({ type: 'callchecked', id, ok: false, call: '' });
  }
}

function contrast({ db }) {
  contrastDb = db;
  if (session) session.set_contrast_db(db);
}

// The arithmetic of the waterfall (the code of the desktop window), answered to the page.
function tune(m) {
  if (!glue) throw new Error('the decoder is not loaded');
  const hz = m.kind === 'click' ? glue.waterfall_click_freq(m.frac) : (m.step ? glue.waterfall_wheel_freq_by(m.freq, m.delta, m.step) : glue.waterfall_wheel_freq(m.freq, m.delta, !!m.shift));
  post({ type: 'tuned', id: m.id, hz });
}

/**
 * Ends the session; a recording goes on into the next session when `keepRecording` (a swap of the receiver). `played`: the sound came to its end by
 * itself (a file); any other end can cut a word in the middle, which is then no callsign (`Session::stop`).
 */
function stop(keepRecording = false, played = false) {
  if (!keepRecording) {
    // a plain stop also ends the wait of a swap that failed: nothing is held for a session that will not come
    holding = false;
    held = [];
  }
  if (!session) {
    // a recording that outlived a failed swap ends here and is saved by the page
    if (recordingBytes !== null && !keepRecording) endRecording();
    post({ type: 'stopped' });
    return;
  }
  const s = session;
  session = null;
  if (recordingBytes !== null && !keepRecording) endRecording();
  const heard = port !== null; // a session of an IQ run has no port: it draws no rows on the picture
  if (port) {
    port.onmessage = null;
    port.close();
    port = null;
  }
  emit(played ? s.finish() : s.stop(), s.take_tnc_bytes(), takeSpectrum(s));
  if (heard) {
    oldLetters = s.release_letters();
    postLetters(oldLetters);
  }
  postFilms(s);
  lastTracks = '';
  post({ type: 'tracks', hz: [] });
  post({
    type: 'level',
    db: -120,
    dropped: stats.dropped,
    streamTime: s.stream_time_s(),
    busyMs: stats.busyMs,
    audioS: stats.audioS,
    calls: stats.calls,
    maxCallMs: stats.maxCallMs,
    elsewhere: stats.elsewhere,
    leftOut: assets.orders_left_out() - stats.leftBefore,
  });
  lastJournal = readJournal(s);
  const lastCards = s.take_cards();
  if (lastCards) post({ type: 'cards', json: lastCards });
  // the readings that `finish` closed (`emit` ran with no session, so it did not take their spots)
  const lastSpots = s.take_spots();
  if (lastSpots) post({ type: 'spots', json: lastSpots });
  // the learning view with its tail revealed by `finish` (M49)
  const lastLearn = s.take_learn();
  if (lastLearn) post({ type: 'learn', json: lastLearn });
  // the text of the Learn area all revealed, kept here (not on the page) for "Show all" after Stop (T49.19: the program can show it too)
  s.set_learn_time(NaN);
  s.learn_show_all();
  stoppedReveal = s.take_learn() || null;
  const lastQuiz = s.take_quiz();
  if (lastQuiz) post({ type: 'quiz', json: lastQuiz });
  const empty = s.emptied_cards(); // for a Clear after this: there is no session to ask then (T67.38a)
  s.free();
  post({ type: 'stopped', empty });
}

// The commands run one after another: `start` awaits the model, and a `stop` or `mode` that arrives
// meanwhile must see the session that `start` made, and `checkcall` must wait for `init` (see PROMPT below).
let queue = Promise.resolve();

async function handle(m) {
  if (holding && HOLDABLE.has(m.type)) {
    held.push(m);
    return;
  }
  try {
    if (m.type === 'init') await init(m);
    else if (m.type === 'stretchport') onStretchPort(m.port);
    else if (m.type === 'context') await loadContext(m);
    else if (m.type === 'book') await loadBook(m);
    else if (m.type === 'start') await start(m);
    else if (m.type === 'mode') mode(m);
    else if (m.type === 'setcontext') contextSettings(m);
    else if (m.type === 'stop') {
      if (m.keepRecording === true) holding = true;
      stop(m.keepRecording === true, m.played === true);
    }
    else if (m.type === 'record') {
      if (!m.enabled) endRecording();
      else if (session) recordingBytes = 0;
    }
    else if (m.type === 'contrast') contrast(m);
    else if (m.type === 'alert') alertSettings(m);
    else if (m.type === 'watch') watchSettings(m);
    else if (m.type === 'afc') afcSettings(m);
    else if (m.type === 'shift') shiftTracks(m);
    else if (m.type === 'dial') readDial(m);
    else if (m.type === 'tx') transmitting(m);
    else if (m.type === 'quiet') quietSettings(m);
    else if (m.type === 'othertone') { otherAsked = m.ask; otherAt = 0; }
    else if (m.type === 'spots' || m.type === 'spotsradio') spotsMessage(m);
    else if (m.type === 'view') viewSettings(m);
    else if (m.type === 'mark') markSettings(m);
    else if (m.type === 'swaproles') swapSettings(m);
    else if (m.type === 'learn') learnSettings(m);
    else if (m.type === 'forecast') forecastSetting(m);
    else if (m.type === 'sap') sapSettings(m);
    else if (m.type === 'away') receiverAway(m);
    else if (m.type === 'sapaction') sapAction(m);
    else if (m.type === 'learnshow') learnShow();
    else if (m.type === 'letters') lettersSettings(m);
    else if (m.type === 'zoom') setZoom(m);
    else if (m.type === 'past') setPast(m);
    else if (m.type === 'learnat') learnAt(m);
    else if (m.type === 'learnword') learnWord(m);
    else if (m.type === 'quizanswer') quizAnswer(m);
    else if (m.type === 'quizdismiss') quizDismiss();
    else if (m.type === 'filmnow') filmNow(m);
    else if (m.type === 'journal') journalRequest(m);
    else if (m.type === 'note' || m.type === 'newqso' || m.type === 'clearcards' || m.type === 'undoclear') noteSettings(m);
    else if (m.type === 'catalogue') await loadCatalogue(m);
    else if (m.type === 'checkcall') checkCall(m);
    else if (m.type === 'scprelease') await scpRelease(m);
    else if (m.type === 'tune') tune(m);
    else if (m.type === 'iqprobe') iqProbe(m);
    else if (m.type === 'magnify') await magnifyJob(m);
    else if (m.type.startsWith('iqlisten')) iqListenMessage(m);
    else if (m.type.startsWith('iqrun')) iqRunMessage(m);
    else if (m.type.startsWith('wide')) wideMessage(m);
  } catch (err) {
    post({ type: 'error', where: m.type, message: String(err && err.message ? err.message : err) });
  }
}


// The wide-band view of an IQ file (T43.3d): the index of the file is kept here (`WebWideIndex`, in memory) and built in slices so
// that the page stays answerable. Messages from the page: `wideopen {bytes, name, xattr}`, `widecancel` (the build stops, what is ready
// stays), `wideclose`, `widerender {id, tag?, t0, t1, f0, f1, pxT, pxF, plane}` (the picture of a view; a short view that the stored
// levels do not draw finely enough gets its detail step by step, `widedetail`, and a second `widegrid`), `widecall {id, request}`
// (the rules of the view, `wide_call`). Messages to the page: `wideprogress {extent, done}`, `wideerror {message}`, `widegrid`,
// `widedetail {id, done, total}`, `widecalled {id, answer}`. `wideopen` carries the number of the file (`epoch`); every message about the
// file carries it back, so that the page drops what a file that closed still sends.
let wide = null; // {idx, epoch, building, detail, pendingMap}
let wideGen = 0;
const WIDE_SLICE_MS = 40;

function wideDrop() {
  wideGen += 1;
  iqRunEnd();
  if (wide) {
    try {
      wide.idx.free();
    } catch (_) {
      // already freed
    }
    wide = null;
  }
}

function widePostGrid(idx, id, tag, detail) {
  const epoch = wide ? wide.epoch : undefined;
  const ok = idx.grid_w() > 0;
  const codes = ok ? idx.grid_codes() : new Uint8Array(0);
  const floor = ok ? idx.grid_floor() : new Float32Array(0);
  const peak = ok ? idx.grid_peak() : new Float32Array(0);
  const occ = ok && tag === 'map' ? idx.grid_occupancy() : null; // the map is a strip of time: how busy every row is
  post({ type: 'widegrid', epoch, id, tag, ok, w: idx.grid_w(), h: idx.grid_h(), exact: idx.grid_exact(), detail: !!detail, codes, floor, peak, occ }, occ ? [codes.buffer, floor.buffer, peak.buffer, occ.buffer] : [codes.buffer, floor.buffer, peak.buffer]);
}

function wideMessage(m) {
  try {
    wideHandle(m);
  } catch (err) {
    post({ type: 'wideerror', epoch: m.epoch ?? (wide ? wide.epoch : undefined), message: String(err && err.message ? err.message : err) });
  }
}

function wideHandle(m) {
  if (m.type === 'wideclose') {
    iqListenStop();
    return wideDrop();
  }
  if (m.type === 'widecall') return post({ type: 'widecalled', id: m.id, answer: glue.wide_call(m.request) });
  if (m.type === 'wideopen') return wideOpen(m);
  if (m.type === 'widecancel') {
    if (wide) wide.building = false;
    if (wide) post({ type: 'wideprogress', epoch: wide.epoch, extent: wide.idx.extent(), done: false });
    return undefined;
  }
  if (m.type === 'widerender' && wide) return wideRender(m);
  return undefined;
}

function wideOpen(m) {
  wideDrop();
  const gen = wideGen;
  let idx;
  try {
    idx = new glue.WebWideIndex(new Uint8Array(m.bytes), m.name, m.xattr ? new Uint8Array(m.xattr) : undefined, NaN);
  } catch (err) {
    post({ type: 'wideerror', epoch: m.epoch, message: String(err && err.message ? err.message : err) });
    return;
  }
  const epoch = m.epoch;
  wide = { idx, epoch, building: true, detail: 0, pendingMap: null };
  const tick = () => {
    if (gen !== wideGen || !wide || !wide.building) return;
    const t0 = performance.now();
    let done = false;
    while (!done && performance.now() - t0 < WIDE_SLICE_MS) {
      done = idx.step(1 << 17);
      if (idx.error()) break;
    }
    const err = idx.error();
    if (err) {
      post({ type: 'wideerror', epoch, message: err });
      return;
    }
    post({ type: 'wideprogress', epoch, extent: idx.extent(), done });
    if (done) wide.building = false;
    else setTimeout(tick, 0);
  };
  tick();
}

function wideFlushMap() {
  if (!wide || !wide.pendingMap) return;
  const pm = wide.pendingMap;
  wide.pendingMap = null;
  wideRender(pm);
}

function wideRender(m) {
  const idx = wide.idx;
  if (m.tag === 'map' && wide.detail > 0) {
    wide.pendingMap = m; // a render would drop the detail that is being computed: the map waits for it
    return;
  }
  wide.detail += 1;
  const mine = wide.detail;
  const ok = idx.render(m.t0, m.t1, m.f0, m.f1, m.pxT, m.pxF, m.plane);
  widePostGrid(idx, m.id, m.tag, false);
  if (m.tag === 'map') {
    wide.detail -= 1;
    return;
  }
  if (!ok || idx.grid_exact() || !idx.detail_begin(m.t0, m.t1, m.f0, m.f1, m.pxT, m.pxF, m.plane)) {
    wide.detail = 0;
    wideFlushMap();
    return;
  }
  const gen = wideGen;
  const step = () => {
    if (gen !== wideGen || !wide || wide.detail !== mine) return;
    const t0 = performance.now();
    let done = false;
    while (!done && performance.now() - t0 < WIDE_SLICE_MS) done = idx.detail_step(64);
    if (idx.error()) {
      // the detail failed: the map that waited for it is drawn now (it must not wait for ever)
      wide.detail = 0;
      wideFlushMap();
      return;
    }
    if (done) {
      widePostGrid(idx, m.id, m.tag, true);
      wide.detail = 0;
      wideFlushMap();
      return;
    }
    const [d, t] = idx.detail_progress();
    post({ type: 'widedetail', epoch: wide.epoch, id: m.id, done: d, total: t });
    setTimeout(step, 0);
  };
  step();
}

// ---------- the decoding of an IQ file for the page (T43.5) ----------
// The job (`WebIqJob`: scan, then decode of the tracks) works in slices on the index that `wideopen` built; its events go, in the order of
// the file's time, through a session that has no audio of its own, as the program plays them (`cw-app/src/iqrun.rs`). Messages from
// the page: `iqrunstart {config, from, to, bandLo, bandHi, at?, playing?}` (NaN = unlimited), `iqrunplay {on, speed}`, `iqrunseek {t}`, `iqruncenter {hz}` (NaN = not known), `iqrunstop`.
// To the page: `started` (the session), `iqrunstate {state}` (the job's), `iqruntracks {tracks}`, `iqrunpos {t, start, end, until, playing,
// finished}`, `iqrunreset` (the session was made anew: a jump back), then the usual `events`, `cards`, `level`, `channels`, `stopped`.
const IQ_SLICE_MS = 30;
const IQ_REPLAN_S = 2;
let iqrun = null; // {job, config, gen, timer, state, last, t, playing, speed, planAt, tracksSent, doneSent, span}
let iqGen = 0;

// Listening to a track (T43.8): `iqlisten {bb, t, pitch, width}` makes a `WebListener` (a new one each time: a jump or a new setting),
// `iqlistenread {n}` is answered with `iqlistenaudio {samples (Float32Array), t (file time of the first sample), finished}`, `iqlistenstop`.
let listener = null;

function iqListenStop() {
  const l = listener;
  listener = null;
  if (l) {
    try {
      l.free();
    } catch (_) {
      // already freed
    }
  }
}

function iqListenMessage(m) {
  if (m.type === 'iqlistenstop') return iqListenStop();
  if (m.type === 'iqlisten') {
    iqListenStop();
    if (!wide || wide.building) throw new Error('the index of the file is not ready');
    listener = new glue.WebListener(wide.idx, m.bb, m.t, m.pitch, m.width);
    return undefined;
  }
  if (m.type === 'iqlistenread') {
    if (!listener) return undefined;
    const t = listener.position_s();
    const samples = listener.read(Math.max(1, Math.min(m.n | 0, 16000)));
    post({ type: 'iqlistenaudio', samples, t, finished: listener.finished(), gen: m.gen }, [samples.buffer]);
  }
  return undefined;
}

function iqRunMessage(m) {
  if (m.type === 'iqrunstart') return iqRunStart(m);
  if (m.type === 'iqrunstop') return iqRunStop();
  if (!iqrun) return undefined;
  if (m.type === 'iqrunplay') {
    iqrun.playing = m.on !== false;
    if (Number.isFinite(m.speed) && m.speed > 0) iqrun.speed = m.speed;
    iqrun.last = performance.now();
    iqRunTick();
  }
  if (m.type === 'iqrunseek') iqRunSeek(m.t);
  if (m.type === 'iqruncenter') iqRunCenter(m.hz);
  return undefined;
}

// "Magic selection" (T50.7): the sound of a selection is made (`cw_stretch::magnify`, the code of the program) and the selection is read again by a session of
// its own. The session works on slices of one second and lets the worker take its other messages between them, so the live audio of the main decoder is not
// held up; it never touches `session`. A newer request ends an older one (the answer of the older one is dropped by the page as well, by its number).
let magnifyNo = 0;
async function magnifyJob(m) {
  // only a new reading ends an older one: a request for the sound alone (a new speed or tone) leaves the reading that runs alone
  const mine = m.config ? ++magnifyNo : magnifyNo;
  const rate = 8000;
  try {
    if (!glue || !assets || !glue.magnify_render) throw new Error('the decoder is not loaded');
    if (m.play) {
      const audio = glue.magnify_render(m.samples, m.lead, m.len, m.fLo, m.fHi, m.tone ?? NaN, m.speed);
      post({ type: 'magnified', id: m.id, audio }, [audio.buffer]);
    }
    if (!m.config) return;
    if (!m.config.decoder || m.config.decoder === 'neural') await loadModel();
    const sess = new glue.WebSession(JSON.stringify(m.config), assets);
    try {
      const a = m.lead / rate - 0.05;
      const b = (m.lead + m.len) / rate + 0.05;
      let text = '';
      const take = (json) => {
        for (const e of JSON.parse(json)) if (e.type === 'char' && e.time_s >= a && e.time_s <= b) text += e.text;
      };
      for (let at = 0; at < m.samples.length; at += rate) {
        if (mine !== magnifyNo) return;
        take(sess.push_audio(m.samples.subarray(at, Math.min(m.samples.length, at + rate))));
        await new Promise((r) => setTimeout(r, 0));
      }
      take(sess.finish());
      post({ type: 'magnified', id: m.id, text: text.split(/\s+/).filter(Boolean).join(' ') });
    } finally {
      sess.free();
    }
  } catch (err) {
    post({ type: 'magnified', id: m.id, error: String(err && err.message ? err.message : err) });
  }
}

function iqRunSession(config) {
  session = new glue.WebSession(JSON.stringify(config), assets);
  session.set_contrast_db(contrastDb);
  stats = { elsewhere: 0, leftBefore: assets.orders_left_out(), fullSent: false, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0, lastLevel: 0, lastChannels: 0, level: -120, dropped: 0, rate: config.sample_rate };
  lastTracks = '';
}

async function iqRunStart(m) {
  if (!glue || !assets) throw new Error('the decoder is not loaded');
  if (session || iqrun) throw new Error('a session is already running');
  if (!wide || wide.building) throw new Error('the index of the file is not ready');
  const config = m.config;
  if (!config.decoder || config.decoder === 'neural') await loadModel();
  const job = new glue.WebIqJob(wide.idx, assets, JSON.stringify(config), m.from, m.to, m.bandLo, m.bandHi);
  job.set_center(m.center);
  iqRunSession(config);
  lastJournal = null;
  iqGen += 1;
  iqrun = {
    job, config, gen: iqGen, timer: 0, state: null, last: performance.now(), t: Number.isFinite(m.at) ? m.at : NaN, playing: m.playing === true, speed: 1,
    planAt: -Infinity, tracksSent: false, finishedSent: false, span: null, jobDone: false,
  };
  post({ type: 'started' });
  iqRunTick();
}

function iqRunTick() {
  const r = iqrun;
  if (!r || r.gen !== iqGen) return;
  clearTimeout(r.timer);
  r.timer = 0;
  try {
    iqRunWork(r);
  } catch (err) {
    post({ type: 'error', where: 'iqrun', message: String(err && err.message ? err.message : err) });
    iqRunEnd();
    return;
  }
  if (iqrun === r && !(r.jobDone && (!r.playing || r.finishedSent))) r.timer = setTimeout(iqRunTick, r.jobDone ? 40 : 0);
}

function iqRunWork(r) {
  const t0 = performance.now();
  if (!r.jobDone) {
    do {
      r.state = JSON.parse(r.job.step(1 << 17));
    } while ((r.state.phase === 'scan' || r.state.phase === 'decode') && performance.now() - t0 < IQ_SLICE_MS);
    r.jobDone = r.state.phase === 'done' || r.state.phase === 'failed';
    post({ type: 'iqrunstate', state: r.state });
    if (!r.tracksSent && r.state.decoding > 0) {
      r.tracksSent = true;
      post({ type: 'iqruntracks', tracks: JSON.parse(r.job.tracks()) });
    }
    if (r.jobDone && r.state.phase === 'done' && r.state.decoding > 0 && r.tracksSent) post({ type: 'iqruntracks', tracks: JSON.parse(r.job.tracks()) });
  }
  const now = performance.now();
  const dt = Math.max(0, (now - r.last) / 1000);
  r.last = now;
  if (now - r.planAt >= IQ_REPLAN_S * 1000 || (r.jobDone && !r.planned)) {
    r.planAt = now;
    if (r.job.replan(r.config.max_channels || 16)) {
      r.span = JSON.parse(r.job.plan_span());
      // a revision that came late has a time the playback has passed: the session starts anew and the plan plays up to the point again
      if (r.job.take_stale()) iqRunResetSession(r);
    }
    if (r.jobDone) r.planned = true;
  }
  let finished = false;
  if (r.span) {
    if (!Number.isFinite(r.t)) r.t = r.span[0];
    const until = Math.min(r.job.playable_until(), r.span[1]);
    if (r.playing) r.t = Math.max(r.t, Math.min(r.t + dt * r.speed, until));
    r.until = until;
    const tt = Math.min(r.t, until);
    const t1 = performance.now();
    const json = r.job.play_into(session, tt);
    stats.busyMs += performance.now() - t1;
    stats.calls++;
    stats.audioS = Math.max(0, tt - r.span[0]);
    stats.level = -120;
    emit(json, session.take_tnc_bytes(), null);
    postLevels(0);
    finished = r.jobDone && r.job.finished();
    if (finished && r.playing) r.playing = false;
  }
  if (r.span || r.jobDone) {
    post({ type: 'iqrunpos', t: Number.isFinite(r.t) ? r.t : null, start: r.span ? r.span[0] : null, end: r.span ? r.span[1] : null, until: r.until ?? null, playing: r.playing, finished });
    if (finished) r.finishedSent = true;
  }
}

function iqRunResetSession(r) {
  const old = session;
  session = null;
  try {
    old.finish();
  } finally {
    old.free();
  }
  iqRunSession(r.config);
  r.job.rewind();
  r.finishedSent = false;
  post({ type: 'iqrunreset' });
}

function iqRunSeek(t) {
  const r = iqrun;
  if (!r || !Number.isFinite(t)) return;
  // a jump back: the session starts anew and the plan plays up to the point again
  if (r.span && Number.isFinite(r.t) && t < r.t) iqRunResetSession(r);
  r.t = t;
  r.last = performance.now();
  iqRunTick();
}

/** The centre frequency was typed while the run is there: a new plan has it, and what was played is played again with the radio frequencies. */
function iqRunCenter(hz) {
  const r = iqrun;
  if (!r) return;
  r.job.set_center(hz);
  r.planAt = -Infinity;
  r.planned = false;
  if (r.tracksSent) post({ type: 'iqruntracks', tracks: JSON.parse(r.job.tracks()) });
  iqRunTick();
}

/** Ends the run: the job stops, nothing more is posted; the session is the caller's (`iqRunStop`). */
function iqRunEnd() {
  const r = iqrun;
  iqrun = null;
  iqGen += 1;
  if (!r) return;
  clearTimeout(r.timer);
  try {
    r.job.abort();
  } catch (_) {
    // ended
  }
  try {
    r.job.free();
  } catch (_) {
    // already freed
  }
}

function iqRunStop() {
  iqListenStop();
  const had = !!iqrun;
  iqRunEnd();
  if (had || session) stop(false);
}

// What a file is, by its header (T43.2): `header` is the start of the file, `size` its length, `xattr` the text of its dump or null.
// The answer is JSON (`cw_iq::info::Probe`): an IQ recording to open, a refusal, or "audio" (the page's WAV reader judges it; the
// answer may say what is wrong with the WAV file and whether it can be opened as IQ). `asIq`: "Open as IQ".
function iqProbe(m) {
  const json = glue.iq_probe(new Uint8Array(m.header), m.size, m.name, m.xattr ?? undefined, m.asIq === true);
  post({ type: 'iqprobe', json });
}

// The answers that need only the loaded wasm (the tuning arithmetic, the callsign rule) do not wait behind a slow
// load of the language model or the catalogue: they touch no session, so they cannot race with `start` or `stop`.
const PROMPT = new Set(['magnify', 'iqlisten', 'iqlistenread', 'iqlistenstop', 'iqrunplay', 'iqrunseek', 'iqrunstop', 'tune', 'checkcall', 'scprelease', 'iqprobe', 'wideopen', 'wideclose', 'widecancel', 'widerender', 'widecall']);

self.onmessage = (e) => {
  const m = e.data;
  if (PROMPT.has(m.type) && glue) {
    void handle(m);
    return;
  }
  queue = queue.then(() => handle(m));
};
