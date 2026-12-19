// Helpers shared by the Node tests of the web app: a keyed-tone test signal and WAV files.

const MORSE = { C: '-.-.', Q: '--.-', T: '-', E: '.', S: '...' };

/**
 * Keyed tone for `words` (letters C, Q, T, E, S only) at 20 WPM: `leadS` seconds of silence first,
 * `tailS` seconds after, soft edges (about 0.4 ms), amplitude 0.5. Returns a Float32Array.
 */
export function keyedTone(words = ['CQ', 'TEST'], { rate = 48000, freq = 600, leadS = 1, tailS = 2, dit = 0.06 } = {}) {
  const keyed = [];
  const run = (secs, on) => {
    for (let i = 0, n = Math.round(secs * rate); i < n; i++) keyed.push(on);
  };
  run(leadS, false);
  for (const word of words) {
    for (const ch of word) {
      for (const sym of MORSE[ch]) {
        run(sym === '.' ? dit : 3 * dit, true);
        run(dit, false);
      }
      run(2 * dit, false);
    }
    run(4 * dit, false);
  }
  run(tailS, false);
  const audio = new Float32Array(keyed.length);
  for (let i = 0, y = 0; i < audio.length; i++) {
    y += ((keyed[i] ? 1 : 0) - y) * 0.05;
    audio[i] = 0.5 * y * Math.sin((2 * Math.PI * freq * i) / rate);
  }
  return audio;
}

/** A mono 16-bit PCM WAV file (as a Buffer) of float samples in -1..1. */
export function wavBuffer(samples, rate) {
  const n = samples.length;
  const buf = Buffer.alloc(44 + n * 2);
  buf.write('RIFF', 0);
  buf.writeUInt32LE(36 + n * 2, 4);
  buf.write('WAVEfmt ', 8);
  buf.writeUInt32LE(16, 16);
  buf.writeUInt16LE(1, 20);
  buf.writeUInt16LE(1, 22);
  buf.writeUInt32LE(rate, 24);
  buf.writeUInt32LE(rate * 2, 28);
  buf.writeUInt16LE(2, 32);
  buf.writeUInt16LE(16, 34);
  buf.write('data', 36);
  buf.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) buf.writeInt16LE(Math.round(Math.max(-1, Math.min(1, samples[i])) * 32767), 44 + i * 2);
  return buf;
}

/** Reads a mono 16-bit PCM WAV (the files `cw-cli gen` writes): {rate, samples: Float32Array}. */
export function readWav(buf) {
  if (buf.toString('latin1', 0, 4) !== 'RIFF' || buf.toString('latin1', 8, 12) !== 'WAVE') throw new Error('not a WAV file');
  let pos = 12;
  let rate = 0;
  while (pos + 8 <= buf.length) {
    const id = buf.toString('latin1', pos, pos + 4);
    const size = buf.readUInt32LE(pos + 4);
    if (id === 'fmt ') {
      if (buf.readUInt16LE(pos + 8) !== 1 || buf.readUInt16LE(pos + 10) !== 1 || buf.readUInt16LE(pos + 22) !== 16) throw new Error('only mono 16-bit PCM is supported');
      rate = buf.readUInt32LE(pos + 12);
    } else if (id === 'data') {
      const n = Math.floor(Math.min(size, buf.length - pos - 8) / 2);
      const samples = new Float32Array(n);
      for (let i = 0; i < n; i++) samples[i] = buf.readInt16LE(pos + 8 + i * 2) / 32768;
      return { rate, samples };
    }
    pos += 8 + size + (size % 2);
  }
  throw new Error('no data chunk');
}

/** Linear-interpolation resampling to a higher rate (the engine's own filter removes the images). */
export function upsample(samples, from, to) {
  const n = Math.floor((samples.length * to) / from);
  const out = new Float32Array(n);
  const step = from / to;
  for (let i = 0; i < n; i++) {
    const x = i * step;
    const k = Math.floor(x);
    const a = samples[k];
    const b = k + 1 < samples.length ? samples[k + 1] : a;
    out[i] = a + (b - a) * (x - k);
  }
  return out;
}
