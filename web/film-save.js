// "Replay of the DX" (FUNC5.2): records a drawn film with its sound into a video file, with what the browser has (MediaRecorder). Like
// web/film.js it runs on the page and inside the HTML file of the program: it imports nothing and sends nothing; the file stays in memory
// until the operator saves it. A recording takes as long as the film, and the page has to stay in view: a hidden page does not draw.

/** The formats in the order in which they are wanted: what messengers and phones open comes first. */
export const FILM_TYPES = [
  'video/mp4;codecs=avc1.640028,mp4a.40.2',
  'video/mp4;codecs=avc1.42E028,mp4a.40.2',
  'video/mp4;codecs=avc1,mp4a.40.2',
  'video/mp4;codecs=avc1.640028,opus',
  'video/mp4;codecs=avc1,opus',
  'video/mp4',
  'video/webm;codecs=vp9,opus',
  'video/webm;codecs=vp8,opus',
  'video/webm',
];
const BITS = 6e6;
const LEAD_S = 0.3; // the first frame stands still so long, while the encoder starts
const START_S = 5; // a recorder that has not started by then will not start
const TAIL_S = 0.15; // and the last one, so that the end of the film is in the file

/** The format this browser records, `{type, ext}`, or null when it records none. `supported` is MediaRecorder.isTypeSupported. */
export function filmFormat(supported = (t) => typeof MediaRecorder !== 'undefined' && MediaRecorder.isTypeSupported(t)) {
  const type = FILM_TYPES.find(supported);
  return type ? { type, ext: type.startsWith('video/mp4') ? 'mp4' : 'webm' } : null;
}

/**
 * Records a film: `draw(t)` draws the frame of the film time `t` on `canvas`, `samples` (at `rate` Hz) is the sound, `duration` seconds long at `fps`
 * frames a second. Has to be called from a click (a browser starts sound only then). `progress(t)` is told every frame; `signal` stops it.
 * Gives `{blob, type, ext, drawn}`: `type` is what the browser says it wrote, `drawn` the number of different frames drawn.
 * Fails with an Error whose `name` is `NoFormat`, `NoStart`, `Hidden` (the page went out of view), `AbortError` or that of the browser's own error.
 */
export async function recordFilm({ canvas, draw, samples, rate, duration, fps, progress, signal }) {
  const fail = (name, text = name) => Object.assign(new Error(text), { name });
  const format = filmFormat();
  if (!format || !canvas.captureStream) throw fail('NoFormat');
  if (document.hidden) throw fail('Hidden');
  const ctx = new AudioContext();
  let recorder;
  let tracks = [];
  const undo = [];
  try {
    await ctx.resume();
    const buffer = ctx.createBuffer(1, Math.max(1, samples.length), rate);
    buffer.copyToChannel(Float32Array.from(samples), 0);
    const source = ctx.createBufferSource();
    source.buffer = buffer;
    const out = ctx.createMediaStreamDestination();
    // a source that never ends: some browsers write no sound track while nothing plays
    const hum = ctx.createConstantSource();
    hum.offset.value = 0;
    hum.connect(out); hum.start();
    source.connect(out);
    draw(0);
    // without a rate of its own: every frame drawn is taken once. With `captureStream(fps)` a second clock ran beside the one below, and up to a
    // third of the frames was lost (docs/results/func5-zapis.md)
    tracks = [...canvas.captureStream().getVideoTracks(), ...out.stream.getAudioTracks()];
    recorder = new MediaRecorder(new MediaStream(tracks), { mimeType: format.type, videoBitsPerSecond: BITS, audioBitsPerSecond: 128000 });
    const parts = [];
    recorder.ondataavailable = (e) => { if (e.data.size) parts.push(e.data); };
    let drawn = 0;
    await new Promise((done, broken) => {
      const on = (target, name, fn) => { target.addEventListener(name, fn); undo.push(() => target.removeEventListener(name, fn)); };
      on(recorder, 'error', (e) => broken(e.error ?? fail('RecorderError')));
      on(recorder, 'stop', done);
      on(document, 'visibilitychange', () => { if (document.hidden) broken(fail('Hidden')); });
      if (signal) { if (signal.aborted) broken(fail('AbortError')); on(signal, 'abort', () => broken(fail('AbortError'))); }
      let handle = 0;
      undo.push(() => cancelAnimationFrame(handle));
      // the clock of the sound is the clock of the film; it runs from a little after the start of the recorder
      let from = Infinity;
      on(recorder, 'start', () => { from = ctx.currentTime + LEAD_S; source.start(from); });
      const late = ctx.currentTime + START_S;
      let last = -1;
      const frame = () => {
        try {
          const t = ctx.currentTime - from;
          if (from === Infinity && ctx.currentTime > late) throw fail('NoStart');
          const n = Math.min(Math.max(0, Math.floor(t * fps + 1e-6)), Math.ceil(duration * fps) - 1);
          // drawn again while it stands still at the start and the end: a canvas that does not change gives no frames, and a recorder of WebM
          // starts only with its first frame
          if (n !== last || t < 0 || t > duration) draw(n / fps);
          if (n !== last) { last = n; drawn++; progress?.(n / fps); }
          if (t >= duration + TAIL_S) recorder.stop();
          else handle = requestAnimationFrame(frame);
        } catch (e) { broken(e); }
      };
      recorder.start(1000);
      frame();
    });
    const type = recorder.mimeType || format.type;
    return { blob: new Blob(parts, { type: type.split(';')[0] }), type, ext: type.startsWith('video/mp4') ? 'mp4' : 'webm', drawn };
  } finally {
    undo.forEach((f) => f());
    if (recorder && recorder.state !== 'inactive') recorder.stop();
    tracks.forEach((t) => t.stop());
    await ctx.close().catch(() => {});
  }
}
