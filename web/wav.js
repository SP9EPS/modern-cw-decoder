// Local WAV I/O. Read just the header and the next batch of frames, so an hour-long
// recording uses the same working memory as a short one.
//
// The header rules are the program's (`cw_engine::wav`, T55.3): a RIFF size of 0 or 0xFFFFFFFF is a writer that could not go back and
// fix the header, and the file goes on to its end; then a `data` size of 0xFFFFFFFF or 0 runs to the end of the file, to a whole number of
// frames (with a final RIFF size they are what they say); a file that is cut short (the sizes promise more than there is) is refused.
const PCM = 1;
const FLOAT = 3;
const EXTENSIBLE = 0xfffe;
const SUBFORMAT_TAIL = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71];
const OPEN_SIZE = 0xffffffff;
const tag = (view, offset) => String.fromCharCode(...new Uint8Array(view.buffer, offset, 4));

/**
 * Opens a WAV file: `{rate, frames, channels, fill(start, samples)}`. `channel` is which channel of a file with several is read
 * (`left`, `right`, or `mix`, the mean of all; T55.1); a file with one channel gives its only channel.
 */
export async function openWav(file, channel = 'left') {
  const read = async (start, size) => new DataView(await file.slice(start, start + size).arrayBuffer());
  const header = await read(0, 12);
  if (header.byteLength !== 12 || tag(header, 0) !== 'RIFF' || tag(header, 8) !== 'WAVE') {
    throw new Error('RIFF/WAVE');
  }
  const riffSize = header.getUint32(4, true);
  const riffOpen = riffSize === 0 || riffSize === OPEN_SIZE;
  const end = riffOpen ? file.size : riffSize + 8;
  if (end > file.size) throw new Error('RIFF');
  let format;
  let data;
  for (let offset = 12; offset + 8 <= end && !(format && data);) {
    const chunk = await read(offset, 8);
    const size = chunk.getUint32(4, true);
    const begin = offset + 8;
    if (tag(chunk, 0) === 'data' && riffOpen && (size === OPEN_SIZE || size === 0)) {
      // the rest of the file (the chunks that follow cannot be told from samples)
      data = { begin, size: end - begin, open: true };
      break;
    }
    if (begin + size > end) throw new Error(tag(chunk, 0));
    if (tag(chunk, 0) === 'fmt ') {
      if (size < 16) throw new Error('fmt');
      const spec = await read(begin, Math.min(size, 40));
      let code = spec.getUint16(0, true);
      const channels = spec.getUint16(2, true);
      const rate = spec.getUint32(4, true);
      const stride = spec.getUint16(12, true);
      const bits = spec.getUint16(14, true);
      if (code === EXTENSIBLE && size >= 40 && spec.getUint16(16, true) >= 22 &&
          SUBFORMAT_TAIL.every((byte, i) => spec.getUint8(26 + i) === byte)) {
        code = spec.getUint16(24, true);
      }
      if (!((code === PCM && (bits === 16 || bits === 24)) || (code === FLOAT && bits === 32))) {
        throw new Error('PCM 16-bit, 24-bit / float 32-bit');
      }
      if (!rate || !channels || stride !== channels * bits / 8) throw new Error('fmt');
      format = { code, rate, stride, channels, bits };
    } else if (tag(chunk, 0) === 'data') {
      data = { begin, size };
    }
    offset = begin + size + (size % 2);
  }
  if (!format || !data) throw new Error('fmt / data');
  const { code, rate, stride, channels, bits } = format;
  if (data.open) data.size -= data.size % stride;
  if (!data.size || data.size % stride !== 0) throw new Error('fmt / data');
  const frames = data.size / stride;
  const width = bits / 8;
  const pick = channel === 'right' && channels > 1 ? 1 : 0;
  const mix = channel === 'mix' && channels > 1;
  const sample = (view, at) => {
    if (code === FLOAT) return view.getFloat32(at, true);
    if (bits === 16) return view.getInt16(at, true) / 32768;
    // 24-bit: three bytes, little-endian, signed
    return ((view.getUint8(at) | (view.getUint8(at + 1) << 8) | (view.getInt8(at + 2) << 16))) / 8388608;
  };
  return {
    rate,
    frames,
    channels,
    async fill(start, samples) {
      const view = await read(data.begin + start * stride, samples.length * stride);
      for (let i = 0; i < samples.length; i++) {
        let x;
        if (mix) {
          x = 0;
          for (let c = 0; c < channels; c++) x += sample(view, i * stride + c * width);
          x /= channels;
        } else {
          x = sample(view, i * stride + pick * width);
        }
        samples[i] = Number.isFinite(x) ? x : 0;
      }
    },
  };
}

// The capture worker supplies little-endian mono samples in blocks.
export function makeWav(chunks, bytes, rate) {
  const header = new DataView(new ArrayBuffer(44));
  const writeTag = (offset, name) => {
    for (let i = 0; i < name.length; i++) header.setUint8(offset + i, name.charCodeAt(i));
  };
  writeTag(0, 'RIFF');
  header.setUint32(4, bytes + 36, true);
  writeTag(8, 'WAVEfmt ');
  header.setUint32(16, 16, true);
  header.setUint16(20, PCM, true);
  header.setUint16(22, 1, true);
  header.setUint32(24, rate, true);
  header.setUint32(28, rate * 2, true);
  header.setUint16(32, 2, true);
  header.setUint16(34, 16, true);
  writeTag(36, 'data');
  header.setUint32(40, bytes, true);
  return new Blob([header.buffer, ...chunks], { type: 'audio/wav' });
}
