//! WAV reading for the engine's file input and the simulator's noise library (16-bit or 24-bit PCM, or 32-bit float). Here,
//! in the light DSP crate, since T34.21 (it was `cw_engine::wav`, which still gives it under that name), so that `cw-sim`
//! reads with the same rules instead of its own copy.
//!
//! The header rules are the same as the page's reader (`web/wav.js`; T55.3): a RIFF size of 0 or `0xFFFFFFFF` is a writer that
//! could not go back and fix the header, and the file goes on to its end; then a `data` size of `0xFFFFFFFF` or 0 runs to the
//! end of the file too (with a final RIFF size they are what they say: too large is a file cut short, 0 is no audio); a file that
//! is cut short (the sizes promise more than there is) is an error and is not read.

use cw_core::limits::MAX_WAV_SAMPLES_IN_MEMORY;
use hound::{SampleFormat, WavReader};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use thiserror::Error;

/// Errors from reading a WAV file.
#[derive(Debug, Error)]
pub enum WavError {
    /// The file could not be opened or decoded.
    #[error("wav error: {0}")]
    Wav(#[from] hound::Error),
    /// The sample format is not 16-bit PCM or 32-bit float.
    #[error("unsupported wav format: {0}")]
    Unsupported(String),
    /// The header is not usable (sample rate 0) or the file is longer than the in-memory limit.
    #[error("invalid wav file: {0}")]
    Invalid(String),
}

/// Which channel of a file with more than one is decoded (the "Input channel" setting; T55.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WavChannel {
    /// The first channel (the left one of a stereo file).
    #[default]
    Left,
    /// The second channel; a one-channel file gives its only channel.
    Right,
    /// The mean of all channels.
    Mix,
}

impl WavChannel {
    /// Reads the name stored in the settings (`left`, `right`, `mix`); anything else is `Left`.
    pub fn parse(s: &str) -> WavChannel {
        match s.trim() {
            "right" => WavChannel::Right,
            "mix" => WavChannel::Mix,
            _ => WavChannel::Left,
        }
    }
}

/// The most chunks of a header that are looked at before giving up (a hostile file cannot make the scan long).
const MAX_HEADER_CHUNKS: usize = 256;

/// A file whose size fields are put right on the way through (the overlay of [`header_patches`]); the reader (`hound`) sees a
/// header that is final and true.
struct PatchedFile {
    inner: BufReader<File>,
    pos: u64,
    patches: Vec<(u64, [u8; 4])>,
}

impl Read for PatchedFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        let (from, to) = (self.pos, self.pos + n as u64);
        for (at, bytes) in &self.patches {
            for (i, b) in bytes.iter().enumerate() {
                let x = at + i as u64;
                if x >= from && x < to {
                    buf[(x - from) as usize] = *b;
                }
            }
        }
        self.pos = to;
        Ok(n)
    }
}

impl Seek for PatchedFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.pos = self.inner.seek(to)?;
        Ok(self.pos)
    }
}

/// The size fields of the header that a writer left open, and the value they have to have: the RIFF size (0 or `0xFFFFFFFF`:
/// the file to its end) and, when it is open, the `data` size (0 or `0xFFFFFFFF`: the rest of the file, to a whole number of
/// frames). `(offset, new little-endian value)` pairs; empty for a header that is final.
fn header_patches(file: &mut File, len: u64) -> Vec<(u64, [u8; 4])> {
    let mut out = Vec::new();
    let mut at = |pos: u64, n: usize| -> Option<Vec<u8>> {
        let mut b = vec![0u8; n];
        file.seek(SeekFrom::Start(pos)).ok()?;
        file.read_exact(&mut b).ok()?;
        Some(b)
    };
    let Some(head) = at(0, 12) else {
        return out;
    };
    if &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return out;
    }
    let riff = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    let riff_open = riff == 0 || riff == u32::MAX;
    if riff_open {
        let to = u32::try_from(len.saturating_sub(8)).unwrap_or(u32::MAX - 1);
        out.push((4, to.to_le_bytes()));
    }
    let mut align = 0u64;
    let mut pos = 12u64;
    for _ in 0..MAX_HEADER_CHUNKS {
        if pos + 8 > len {
            break;
        }
        let Some(c) = at(pos, 8) else { break };
        let size = u64::from(u32::from_le_bytes([c[4], c[5], c[6], c[7]]));
        let begin = pos + 8;
        match &c[..4] {
            b"fmt " if size >= 16 => {
                if let Some(f) = at(begin, 16) {
                    align = u64::from(u16::from_le_bytes([f[12], f[13]]));
                }
            }
            b"data" => {
                if riff_open && (size == u64::from(u32::MAX) || size == 0) {
                    let mut rest = len.saturating_sub(begin);
                    if align > 0 {
                        rest -= rest % align;
                    }
                    let rest = u32::try_from(rest).unwrap_or(u32::MAX - 1);
                    out.push((pos + 4, rest.to_le_bytes()));
                }
                break;
            }
            _ => {}
        }
        pos = begin + size + (size & 1);
    }
    out
}

/// Opens a WAV file for `hound` with the open size fields of its header put right.
/// A pipe or FIFO (`decode /dev/stdin`, `decode <(...)`) cannot seek and has no length: it is read once, as it comes, with the
/// header as written.
fn open(path: &Path) -> Result<WavReader<PatchedFile>, WavError> {
    let mut file = File::open(path).map_err(hound::Error::IoError)?;
    let meta = file.metadata().map_err(hound::Error::IoError)?;
    let patches = if meta.is_file() {
        let patches = header_patches(&mut file, meta.len());
        file.seek(SeekFrom::Start(0))
            .map_err(hound::Error::IoError)?;
        patches
    } else {
        Vec::new()
    };
    Ok(WavReader::new(PatchedFile {
        inner: BufReader::new(file),
        pos: 0,
        patches,
    })?)
}

/// Rejects a header that cannot describe audio (sample rate 0).
fn check_spec(spec: &hound::WavSpec) -> Result<(), WavError> {
    if spec.sample_rate == 0 {
        return Err(WavError::Invalid("sample rate 0".into()));
    }
    Ok(())
}

/// Returns (mono samples, sample rate). Stereo input gives the left channel ([`read_wav_channel`] chooses).
/// Supports 16-bit and 24-bit PCM (scaled by 1/32768 and 1/8388608) and 32-bit float. A file of more than
/// [`MAX_WAV_SAMPLES_IN_MEMORY`] frames is an error (use [`for_each_block`] to stream it); the
/// buffer grows with the data that is really present, not with the length the header claims.
pub fn read_wav(path: &Path) -> Result<(Vec<f32>, u32), WavError> {
    read_wav_channel(path, WavChannel::Left)
}

/// [`read_wav`] with the channel of a file with several channels chosen (T55.1).
pub fn read_wav_channel(path: &Path, channel: WavChannel) -> Result<(Vec<f32>, u32), WavError> {
    Ok(read_wav_until(path, channel, &|| false)?.unwrap_or_default())
}

/// [`read_wav_channel`] that can be given up: `over` is asked before every 65536 frames, and once it says true the rest of the file is not read and
/// the answer is `None` (T44.42).
pub fn read_wav_until(
    path: &Path,
    channel: WavChannel,
    over: &dyn Fn() -> bool,
) -> Result<Option<(Vec<f32>, u32)>, WavError> {
    // one open only: a pipe or FIFO can be read once
    let r = open(path)?;
    check_spec(&r.spec())?;
    if u64::from(r.duration()) > MAX_WAV_SAMPLES_IN_MEMORY {
        return Err(WavError::Invalid(format!(
            "{} frames, more than the limit of {MAX_WAV_SAMPLES_IN_MEMORY}",
            r.duration()
        )));
    }
    let mut out = Vec::new();
    let mut given_up = false;
    let rate = stream_blocks(r, 0, u64::MAX, 1 << 16, channel, |b| {
        out.extend_from_slice(b);
        given_up = over();
        !given_up
    })?;
    Ok((!given_up).then_some((out, rate)))
}

/// Sample rate and length in frames (samples per channel) of a WAV file, without reading it.
pub fn wav_info(path: &Path) -> Result<(u32, u64), WavError> {
    let r = open(path)?;
    check_spec(&r.spec())?;
    Ok((r.spec().sample_rate, u64::from(r.duration())))
}

/// Reads frames `first .. first + count` (clipped to the file) of the left channel without
/// reading the rest of the file. Returns (samples, sample rate).
pub fn read_wav_frames(path: &Path, first: u64, count: u64) -> Result<(Vec<f32>, u32), WavError> {
    let mut out = Vec::new();
    let rate = for_each_block(path, first, count, 1 << 16, |b| out.extend_from_slice(b))?;
    Ok((out, rate))
}

/// Streams the left channel in blocks of at most `block` frames, starting at frame `first`,
/// for at most `count` frames (`u64::MAX` = to the end). Returns the sample rate. Memory use
/// does not grow with the file (for recordings of an hour or more).
pub fn for_each_block(
    path: &Path,
    first: u64,
    count: u64,
    block: usize,
    f: impl FnMut(&[f32]),
) -> Result<u32, WavError> {
    for_each_block_channel(path, first, count, block, WavChannel::Left, f)
}

/// [`for_each_block`] with the channel chosen: the left or the right one (a one-channel file gives its only channel), or the mean
/// of all channels.
pub fn for_each_block_channel(
    path: &Path,
    first: u64,
    count: u64,
    block: usize,
    channel: WavChannel,
    mut f: impl FnMut(&[f32]),
) -> Result<u32, WavError> {
    stream_blocks(open(path)?, first, count, block, channel, |b| {
        f(b);
        true
    })
}

/// The body of [`for_each_block_channel`] on a reader just opened (at frame 0); it ends early when `f` says false.
fn stream_blocks(
    mut r: WavReader<PatchedFile>,
    first: u64,
    count: u64,
    block: usize,
    channel: WavChannel,
    mut f: impl FnMut(&[f32]) -> bool,
) -> Result<u32, WavError> {
    let spec = r.spec();
    check_spec(&spec)?;
    let ch = usize::from(spec.channels.max(1));
    let total = u64::from(r.duration());
    let first = first.min(total);
    let count = count.min(total - first);
    // `seek` takes the frame index as u32 (hound 3.5); WAV files cannot be longer anyway. A fresh reader is at frame 0 already,
    // and a pipe cannot seek at all
    if first > 0 {
        r.seek(u32::try_from(first).unwrap_or(u32::MAX))
            .map_err(hound::Error::IoError)?;
    }
    let block = block.max(1);
    let mut buf: Vec<f32> = Vec::with_capacity(block);
    let mut left = count;
    let pick = match channel {
        WavChannel::Right if ch > 1 => 1,
        _ => 0,
    };
    let mix = channel == WavChannel::Mix && ch > 1;
    let mut k = 0usize; // sample index within a frame
    let mut chosen = 0.0f32;
    let mut sum = 0.0f32;
    macro_rules! stream {
        ($iter:expr, $conv:expr) => {
            for s in $iter {
                if left == 0 {
                    break;
                }
                let v = $conv(s?);
                if k == pick {
                    chosen = v;
                }
                sum += v;
                k += 1;
                if k == ch {
                    buf.push(if mix { sum / ch as f32 } else { chosen });
                    k = 0;
                    sum = 0.0;
                    left -= 1;
                    if buf.len() == block {
                        if !f(&buf) {
                            left = 0;
                        }
                        buf.clear();
                    }
                }
            }
        };
    }
    if count > 0 {
        match (spec.sample_format, spec.bits_per_sample) {
            (SampleFormat::Int, 16) => {
                stream!(r.samples::<i16>(), |v: i16| f32::from(v) / 32768.0)
            }
            (SampleFormat::Int, 24) => {
                stream!(r.samples::<i32>(), |v: i32| v as f32 / 8_388_608.0)
            }
            (SampleFormat::Float, 32) => stream!(r.samples::<f32>(), |v: f32| v),
            (fmt, b) => return Err(WavError::Unsupported(format!("{fmt:?} {b}-bit"))),
        }
    }
    if !buf.is_empty() {
        f(&buf);
    }
    Ok(spec.sample_rate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{WavSpec, WavWriter};

    fn tmp(name: &str) -> std::path::PathBuf {
        cw_testkit::temp_dir().join(format!("cw-dsp-wav-{}-{name}", std::process::id()))
    }

    fn write(path: &Path, channels: u16, bits: u16, format: SampleFormat, frames: usize) {
        let spec = WavSpec {
            channels,
            sample_rate: 12000,
            bits_per_sample: bits,
            sample_format: format,
        };
        let mut w = WavWriter::create(path, spec).unwrap();
        for i in 0..frames {
            for c in 0..channels {
                // left channel counts up, the other channels are silent
                let v = if c == 0 { i as i16 } else { 0 };
                match format {
                    SampleFormat::Int => w.write_sample(v).unwrap(),
                    SampleFormat::Float => w.write_sample(f32::from(v) / 100.0).unwrap(),
                }
            }
        }
        w.finalize().unwrap();
    }

    /// T44.42: a file that is given up is not read to its end.
    #[test]
    fn reading_ends_when_it_is_given_up() {
        let p = tmp("until.wav");
        write(&p, 2, 16, SampleFormat::Int, 5 << 16);
        let asked = std::cell::Cell::new(0);
        let over = |at: u32| {
            asked.set(asked.get() + 1);
            asked.get() == at
        };
        let whole = read_wav_until(&p, WavChannel::Left, &|| over(99)).unwrap();
        assert_eq!(whole, Some(read_wav(&p).unwrap()));
        assert_eq!(asked.replace(0), 5);
        let none = read_wav_until(&p, WavChannel::Left, &|| over(2)).unwrap();
        assert_eq!((none, asked.get()), (None, 2));
        std::fs::remove_file(&p).ok();
    }

    #[test]
    fn reads_i16_and_takes_the_left_channel() {
        let p = tmp("i16.wav");
        write(&p, 2, 16, SampleFormat::Int, 10);
        let (x, sr) = read_wav(&p).unwrap();
        std::fs::remove_file(&p).ok();
        assert_eq!(sr, 12000);
        assert_eq!(x.len(), 10);
        assert!((x[3] - 3.0 / 32768.0).abs() < 1e-9);
    }

    #[test]
    fn reads_f32() {
        let p = tmp("f32.wav");
        write(&p, 1, 32, SampleFormat::Float, 5);
        let (x, _) = read_wav(&p).unwrap();
        std::fs::remove_file(&p).ok();
        assert!((x[4] - 0.04).abs() < 1e-6);
    }

    #[test]
    fn blocks_and_ranges_match_the_whole_file() {
        for (ch, bits, fmt) in [
            (1, 16, SampleFormat::Int),
            (2, 16, SampleFormat::Int),
            (2, 32, SampleFormat::Float),
        ] {
            let p = tmp(&format!("blk-{ch}-{bits}.wav"));
            write(&p, ch, bits, fmt, 1000);
            let (all, sr) = read_wav(&p).unwrap();
            assert_eq!(wav_info(&p).unwrap(), (12000, 1000));
            let mut got = Vec::new();
            let mut sizes = Vec::new();
            let r = for_each_block(&p, 0, u64::MAX, 300, |b| {
                sizes.push(b.len());
                got.extend_from_slice(b);
            })
            .unwrap();
            assert_eq!((r, sizes), (sr, vec![300, 300, 300, 100]));
            assert_eq!(got, all, "{ch} {bits}");
            let (part, _) = read_wav_frames(&p, 250, 100).unwrap();
            assert_eq!(part, all[250..350].to_vec());
            // clipped to the end of the file, and past it empty
            assert_eq!(
                read_wav_frames(&p, 950, 100).unwrap().0,
                all[950..].to_vec()
            );
            assert!(read_wav_frames(&p, 2000, 10).unwrap().0.is_empty());
            std::fs::remove_file(&p).ok();
        }
        assert!(wav_info(&tmp("missing2.wav")).is_err());
    }

    #[test]
    fn unsupported_and_missing_files_are_errors() {
        let p = tmp("i8.wav");
        let spec = WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 8,
            sample_format: SampleFormat::Int,
        };
        let mut w = WavWriter::create(&p, spec).unwrap();
        w.write_sample(1i8).unwrap();
        w.finalize().unwrap();
        assert!(matches!(read_wav(&p), Err(WavError::Unsupported(_))));
        std::fs::remove_file(&p).ok();
        assert!(read_wav(&tmp("missing.wav")).is_err());
    }

    /// A WAV file of 16-bit PCM from the given frames (`channels` samples each), with the size fields as given.
    fn raw(
        channels: u16,
        bits: u16,
        frames: &[Vec<i32>],
        riff: u32,
        data: u32,
        cut: usize,
    ) -> Vec<u8> {
        let align = channels * bits / 8;
        let mut v = b"RIFF".to_vec();
        v.extend(riff.to_le_bytes());
        v.extend(b"WAVEfmt ");
        v.extend(16u32.to_le_bytes());
        v.extend(1u16.to_le_bytes());
        v.extend(channels.to_le_bytes());
        v.extend(8000u32.to_le_bytes());
        v.extend((8000 * u32::from(align)).to_le_bytes());
        v.extend(align.to_le_bytes());
        v.extend(bits.to_le_bytes());
        v.extend(b"data");
        v.extend(data.to_le_bytes());
        for f in frames {
            for &x in f {
                v.extend(&x.to_le_bytes()[..usize::from(bits / 8)]);
            }
        }
        let keep = v.len() - cut;
        v.truncate(keep);
        v
    }

    fn put(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = tmp(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn the_channel_is_chosen_and_24_bit_is_read() {
        let frames: Vec<Vec<i32>> = (0..10).map(|i| vec![i * 100, -i * 200]).collect();
        let n = frames.len() as u32;
        let p = put("ch24.wav", &raw(2, 24, &frames, 36 + n * 6, n * 6, 0));
        let left = read_wav(&p).unwrap().0;
        let right = read_wav_channel(&p, WavChannel::Right).unwrap().0;
        let mix = read_wav_channel(&p, WavChannel::Mix).unwrap().0;
        std::fs::remove_file(&p).ok();
        assert_eq!((left.len(), right.len(), mix.len()), (10, 10, 10));
        assert!((left[3] - 300.0 / 8_388_608.0).abs() < 1e-9);
        assert!((right[3] + 600.0 / 8_388_608.0).abs() < 1e-9);
        assert!((mix[3] + 150.0 / 8_388_608.0).abs() < 1e-9);
        // a one-channel file gives its only channel whatever is asked
        let mono: Vec<Vec<i32>> = (0..5).map(|i| vec![i * 1000]).collect();
        let p = put("mono.wav", &raw(1, 16, &mono, 36 + 10, 10, 0));
        let all = [WavChannel::Left, WavChannel::Right, WavChannel::Mix]
            .map(|c| read_wav_channel(&p, c).unwrap().0);
        std::fs::remove_file(&p).ok();
        assert_eq!(all[0], all[1]);
        assert_eq!(all[0], all[2]);
        assert_eq!(WavChannel::parse("right"), WavChannel::Right);
        assert_eq!(WavChannel::parse("mix"), WavChannel::Mix);
        assert_eq!(WavChannel::parse("x"), WavChannel::Left);
    }

    #[test]
    fn open_size_fields_play_to_the_end_and_a_cut_file_is_refused() {
        let frames: Vec<Vec<i32>> = (0..100).map(|i| vec![i * 10]).collect();
        let good = read_wav(&put("good.wav", &raw(1, 16, &frames, 36 + 200, 200, 0)))
            .unwrap()
            .0;
        assert_eq!(good.len(), 100);
        // RIFF = 0xFFFFFFFF, RIFF = 0 with data = 0, data = 0xFFFFFFFF: all the frames, as the page reads them
        for (name, riff, data) in [
            ("riff-max", u32::MAX, 200),
            ("open", 0, 0),
            ("both-max", u32::MAX, u32::MAX),
            ("riff-open-data-max", 0, u32::MAX),
        ] {
            let p = put(&format!("{name}.wav"), &raw(1, 16, &frames, riff, data, 0));
            let got = read_wav(&p).unwrap().0;
            assert_eq!(wav_info(&p).unwrap(), (8000, 100), "{name}");
            std::fs::remove_file(&p).ok();
            assert_eq!(got, good, "{name}");
        }
        // an odd byte at the end of an open data chunk is not a frame
        let p = put("odd.wav", &raw(1, 16, &frames, 0, 0, 0));
        let mut bytes = std::fs::read(&p).unwrap();
        bytes.push(7);
        std::fs::write(&p, &bytes).unwrap();
        assert_eq!(read_wav(&p).unwrap().0.len(), 100);
        std::fs::remove_file(&p).ok();
        // data = 0 with a final RIFF size is an empty file, not an open one
        let p = put("empty.wav", &raw(1, 16, &[], 36, 0, 0));
        assert!(read_wav(&p).unwrap().0.is_empty());
        std::fs::remove_file(&p).ok();
        // a final RIFF size makes the `data` size what it says: 0xFFFFFFFF is more than the file has
        let p = put("data-max.wav", &raw(1, 16, &frames, 236, u32::MAX, 0));
        assert!(read_wav(&p).is_err());
        std::fs::remove_file(&p).ok();
        // a file cut short (the sizes promise more than there is) is refused
        let p = put("cut.wav", &raw(1, 16, &frames, 236, 200, 80));
        assert!(read_wav(&p).is_err());
        std::fs::remove_file(&p).ok();
    }
}
