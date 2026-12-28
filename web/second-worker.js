// The worker of the second opinion (T67.27; docs/SPEC.md §35, "Osobny wątek roboczy strony"): the decoder worker leaves it the orders of the second readings and goes
// on with the sound, so the text and the waterfall do not wait for them. It holds the same reader as the session, built from the same files. Messages:
//   {type:'load', dir}                 load the wasm of that directory (the variant the decoder worker uses)
//   {type:'reader', config, files}     make the reader of a session with this configuration (JSON) and these files; answered by {type:'ready'}
//   {type:'foreign', json}             give the reader the language model of the conversations that are not in English; answered by {type:'foreign'}
//   {type:'order', order}              make a reading (ArrayBuffer); answered by {type:'answer', answer} (ArrayBuffer)
// Anything that goes wrong is told by {type:'error', message}: the decoder worker then ends this one and makes the readings itself.

let glue = null;
let reader = null;

async function load({ dir }) {
  glue = await import(`${dir}cw_web.js`);
  await glue.default({ module_or_path: new URL(`${dir}cw_web_bg.wasm`, self.location.href) });
}

function makeReader({ config, files }) {
  const assets = new glue.WebAssets();
  for (const [name, value] of Object.entries(files)) assets[`set_${name}`](value);
  const next = new glue.WebSecond(config, assets);
  assets.free();
  if (reader) reader.free();
  reader = next;
  self.postMessage({ type: 'ready' });
}

function read({ order }) {
  const answer = reader.read(new Uint8Array(order));
  self.postMessage({ type: 'answer', answer: answer.buffer }, [answer.buffer]);
}

function learnForeign({ json }) {
  try {
    reader.learn_foreign(json);
  } catch {
    // a damaged file: the reader is as it was, and the session refuses the file too
  }
  self.postMessage({ type: 'foreign' });
}

async function handle(m) {
  try {
    if (m.type === 'load') await load(m);
    else if (m.type === 'reader') makeReader(m);
    else if (m.type === 'foreign') learnForeign(m);
    else if (m.type === 'order') read(m);
  } catch (err) {
    self.postMessage({ type: 'error', message: String(err && err.message ? err.message : err) });
  }
}

// one after another: a reader is made when the wasm is there, and an order is read by the reader that was asked for before it
let queue = Promise.resolve();
self.onmessage = (e) => {
  queue = queue.then(() => handle(e.data));
};
