//! Reader and writer of the IQ WAV files written by `pcmrecord` (ka9q-radio), SPEC §12.7.
//!
//! The reader walks the RIFF chunks instead of trusting fixed offsets, so it also reads plain
//! stereo WAV files and files that were never closed (`*.wav.tmp`, sizes `0xFFFFFFFF`). Own code
//! instead of `hound`: `hound` cannot read the float variant of this file and ignores `auxi`.

use crate::error::IqError;
use cw_engine::utc::{civil_from_unix, unix_from_civil, Civil};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Length of the header written by `pcmrecord` (and by [`IqWriter`]), bytes.
pub const HEADER_LEN: usize = 252;
/// Largest number of frames converted in one internal step of [`IqReader::read`].
const READ_CHUNK_FRAMES: usize = 65_536;
/// Largest number of frames that [`IqReader::read`] reserves in the output vector before the data arrives.
const MAX_RESERVE_FRAMES: usize = 1 << 20;

/// Largest `<file>.xattr` dump that is read: 1 MiB. A real dump has a dozen short lines; a larger
/// file is ignored (the metadata then comes from the header and the name). A proposal awaiting
/// the confirmation (`docs/security.md`).
pub const MAX_XATTR_BYTES: u64 = 1 << 20;
/// Most remarks about a file that are kept (the rest are only counted, [`IqMeta::notes_more`]): a dump of a million bad lines
/// must not give a million remarks (T43.2, review).
pub const MAX_NOTES: usize = 20;
/// Longest piece of the file's own text (an attribute line, a key) that a remark carries, characters.
pub const MAX_NOTE_CHARS: usize = 200;
/// Most distinct attributes kept from a `.xattr` dump (a real one has a dozen); lines after that are counted as ignored.
pub const MAX_XATTR_KEYS: usize = 4096;
/// A time disagreement between sources above this value (seconds) is reported.
pub const TIME_MISMATCH_S: f64 = 1.5;
/// A frequency disagreement between sources above this value (Hz) is reported.
pub const FREQ_MISMATCH_HZ: f64 = 1.0;

/// Sample encoding of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleFormat {
    /// 16-bit signed integers (scaled by 1/32768 on reading).
    S16,
    /// 24-bit signed integers, 3 bytes little-endian (scaled by 1/8388608 on reading; exact in `f32`; T43.1c).
    S24,
    /// 32-bit IEEE floats (read as they are).
    F32,
}

impl SampleFormat {
    /// Bytes of one (I, Q) frame.
    pub fn frame_bytes(self) -> usize {
        match self {
            SampleFormat::S16 => 4,
            SampleFormat::S24 => 6,
            SampleFormat::F32 => 8,
        }
    }

    /// The `encoding` name used by `pcmrecord` (`s16le`, `f32le`; `s24le` by analogy).
    pub fn name(self) -> &'static str {
        match self {
            SampleFormat::S16 => "s16le",
            SampleFormat::S24 => "s24le",
            SampleFormat::F32 => "f32le",
        }
    }
}

/// Where a value of the file's metadata came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The `<file>.xattr` dump.
    Attributes,
    /// The file name.
    FileName,
    /// The header (the `auxi` chunk).
    Header,
}

impl Source {
    /// The name used in the English remarks.
    pub fn english(self) -> &'static str {
        match self {
            Source::Attributes => "attributes",
            Source::FileName => "file name",
            Source::Header => "auxi chunk",
        }
    }
}

/// Something that looks wrong about a file but did not stop reading. The editions translate it by its variant;
/// [`IqNote::english`] is the text of `cw-cli` and the logs.
#[derive(Clone, Debug, PartialEq)]
pub enum IqNote {
    /// The data size of the header wrapped around (a file above 4 GiB); the file length is used.
    DataSizeWrapped,
    /// Bytes after the last complete frame were ignored.
    TrailingBytes(u64),
    /// An attribute value of the dump is not in quotes (the key, cut to [`MAX_NOTE_CHARS`]).
    XattrUnquoted(String),
    /// A line of the dump was not understood (the line, cut to [`MAX_NOTE_CHARS`]).
    XattrLine(String),
    /// The sample rate of the dump differs from the header's.
    RateDiffers {
        /// Rate of the header, Hz.
        header: u32,
        /// Rate of the dump, Hz.
        attrs: u32,
    },
    /// Two sources give start times that differ.
    StartDiffers {
        /// `a - b`, seconds.
        seconds: f64,
        /// First source.
        a: Source,
        /// Second source.
        b: Source,
    },
    /// Two sources give centre frequencies that differ.
    CenterDiffers {
        /// `a - b`, Hz.
        hz: f64,
        /// First source.
        a: Source,
        /// Second source.
        b: Source,
    },
}

impl IqNote {
    /// The remark in English.
    pub fn english(&self) -> String {
        match self {
            IqNote::DataSizeWrapped => {
                "data size in the header wrapped around (file above 4 GiB); using the file length"
                    .to_string()
            }
            IqNote::TrailingBytes(n) => {
                format!("{n} trailing byte(s) after the last complete frame ignored")
            }
            IqNote::XattrUnquoted(k) => format!("xattr value of `{k}` is not quoted"),
            IqNote::XattrLine(l) => format!("xattr line not understood: {l}"),
            IqNote::RateDiffers { header, attrs } => {
                format!("sample rate {header} in the header, {attrs} in the attributes")
            }
            IqNote::StartDiffers { seconds, a, b } => format!(
                "start time differs by {seconds:.1} s between {} and {}",
                a.english(),
                b.english()
            ),
            IqNote::CenterDiffers { hz, a, b } => format!(
                "centre frequency differs by {hz:.1} Hz between {} and {}",
                a.english(),
                b.english()
            ),
        }
    }
}

/// Cuts a text from the file to [`MAX_NOTE_CHARS`] characters.
fn cut_note_text(t: &str) -> String {
    t.chars().take(MAX_NOTE_CHARS).collect()
}

/// What is known about a file: header, extended attributes and the file name.
#[derive(Clone, Debug, PartialEq)]
pub struct IqMeta {
    /// Frames per second.
    pub sample_rate: u32,
    /// Sample encoding.
    pub format: SampleFormat,
    /// Number of complete frames of data.
    pub frames: u64,
    /// Byte offset of the first frame.
    pub data_offset: u64,
    /// The sizes in the header were not final (file still open, or copied before closing).
    pub unfinalized: bool,
    /// Centre frequency in Hz after resolving the sources (`frequency` > `auxi` > name).
    pub center_hz: Option<f64>,
    /// UTC start of the first frame, Unix seconds, after resolving (`unixstarttime` > name > `auxi`).
    pub start_unix: Option<f64>,
    /// Centre frequency from the `auxi` chunk.
    pub auxi_center_hz: Option<f64>,
    /// Start time from the `auxi` chunk (whole seconds).
    pub auxi_start_unix: Option<f64>,
    /// Centre frequency from the file name.
    pub name_center_hz: Option<f64>,
    /// Start time from the file name.
    pub name_start_unix: Option<f64>,
    /// Extended attributes from the `<file>.xattr` dump, keys without the `user.` prefix.
    pub xattr: BTreeMap<String, String>,
    /// Things that look wrong but did not stop reading, in English: at most [`MAX_NOTES`] ([`IqNote::english`]) and, when
    /// there were more, a last line that says how many.
    pub warnings: Vec<String>,
    /// The same remarks as data (at most [`MAX_NOTES`]), for the editions to translate.
    pub notes: Vec<IqNote>,
    /// How many remarks came after the first [`MAX_NOTES`] and were not kept.
    pub notes_more: usize,
    /// Which source gave [`IqMeta::center_hz`].
    pub center_source: Option<Source>,
    /// Which source gave [`IqMeta::start_unix`].
    pub start_source: Option<Source>,
}

/// Time and frequency recognised in a file name.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NameInfo {
    /// Start, Unix seconds.
    pub start_unix: Option<f64>,
    /// Centre frequency in Hz (only the `--jt` form has it).
    pub center_hz: Option<f64>,
}

fn all_digits(b: &[u8]) -> bool {
    !b.is_empty() && b.iter().all(u8::is_ascii_digit)
}

fn num(b: &[u8]) -> f64 {
    b.iter().fold(0.0, |a, &d| a * 10.0 + f64::from(d - b'0'))
}

fn civil_to_unix(y: f64, mo: f64, d: f64, h: f64, mi: f64, s: f64) -> Option<f64> {
    unix_from_civil(Civil {
        year: y as i64,
        month: mo as u32,
        day: d as u32,
        hour: h as u32,
        minute: mi as u32,
        second: s as u32,
    })
    .map(|u| u as f64)
}

/// `YYYYMMDDTHHMMSSZ_<Hz>_<demod>` at the end of `stem`.
fn name_jt(stem: &str) -> Option<NameInfo> {
    let mut it = stem.rsplitn(3, '_');
    let demod = it.next()?;
    let freq = it.next()?;
    let head = it.next()?.as_bytes();
    if demod.is_empty() || !demod.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    if !all_digits(freq.as_bytes()) || head.len() < 16 {
        return None;
    }
    let h = &head[head.len() - 16..];
    if h[8] != b'T' || h[15] != b'Z' || !all_digits(&h[..8]) || !all_digits(&h[9..15]) {
        return None;
    }
    let start = civil_to_unix(
        num(&h[0..4]),
        num(&h[4..6]),
        num(&h[6..8]),
        num(&h[9..11]),
        num(&h[11..13]),
        num(&h[13..15]),
    )?;
    Some(NameInfo {
        start_unix: Some(start),
        center_hz: Some(freq.parse::<f64>().ok()?),
    })
}

/// `<ssrc>k<YYYY>-<MM>-<DD>T<HH>:<MM>:<SS>.<d>Z` at the end of `stem`.
fn name_plain(stem: &str) -> Option<NameInfo> {
    let b = stem.as_bytes();
    if b.len() < 24 {
        return None;
    }
    let t = &b[b.len() - 22..];
    let seps = [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'.'),
        (21, b'Z'),
    ];
    if seps.iter().any(|&(i, c)| t[i] != c) {
        return None;
    }
    let digit_runs = [
        (0, 4),
        (5, 7),
        (8, 10),
        (11, 13),
        (14, 16),
        (17, 19),
        (20, 21),
    ];
    if digit_runs.iter().any(|&(a, z)| !all_digits(&t[a..z])) {
        return None;
    }
    let before = &b[..b.len() - 22];
    if before.len() < 2
        || before[before.len() - 1] != b'k'
        || !before[before.len() - 2].is_ascii_digit()
    {
        return None;
    }
    let start = civil_to_unix(
        num(&t[0..4]),
        num(&t[5..7]),
        num(&t[8..10]),
        num(&t[11..13]),
        num(&t[14..16]),
        num(&t[17..19]),
    )? + num(&t[20..21]) / 10.0;
    Some(NameInfo {
        start_unix: Some(start),
        center_hz: None,
    })
}

/// Time and frequency from a `pcmrecord` file name (with or without `--jt`; any prefix, one
/// optional collision digit before `.wav`, optional `.tmp`). An unknown name gives empty info.
pub fn parse_file_name(name: &str) -> NameInfo {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let base = base.strip_suffix(".tmp").unwrap_or(base);
    let stem = base
        .strip_suffix(".wav")
        .or_else(|| base.strip_suffix(".WAV"))
        .unwrap_or(base);
    let mut candidates = vec![stem];
    if stem.ends_with(|c: char| c.is_ascii_digit()) {
        candidates.push(&stem[..stem.len() - 1]);
    }
    for c in candidates {
        if let Some(i) = name_jt(c).or_else(|| name_plain(c)) {
            return i;
        }
    }
    NameInfo::default()
}

/// What [`parse_xattr_capped`] found in a dump.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct XattrParse {
    /// The attributes (keys without `user.`), at most [`MAX_XATTR_KEYS`].
    pub map: BTreeMap<String, String>,
    /// The first [`MAX_NOTES`] remarks.
    pub notes: Vec<IqNote>,
    /// How many remarks (and lines over the key limit) were not kept.
    pub more: usize,
}

/// Parses a `getfattr -d` dump (`user.KEY="VALUE"` lines) with a bound on what it can produce: at most [`MAX_XATTR_KEYS`]
/// attributes and [`MAX_NOTES`] remarks, the texts of the remarks cut to [`MAX_NOTE_CHARS`] characters (a dump of a million
/// bad lines is a short list and a count).
pub fn parse_xattr_capped(text: &str) -> XattrParse {
    let mut out = XattrParse::default();
    let note = |out: &mut XattrParse, n: IqNote| {
        if out.notes.len() < MAX_NOTES {
            out.notes.push(n);
        } else {
            out.more += 1;
        }
    };
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(rest) = line.strip_prefix("user.") else {
            continue;
        };
        if let Some((key, val)) = rest.split_once("=\"") {
            let val = val.strip_suffix('"').unwrap_or(val);
            if out.map.len() < MAX_XATTR_KEYS || out.map.contains_key(key) {
                out.map.insert(key.to_string(), val.replace("\\\"", "\""));
            } else {
                out.more += 1;
            }
        } else if let Some((key, val)) = rest.split_once('=') {
            note(&mut out, IqNote::XattrUnquoted(cut_note_text(key)));
            if out.map.len() < MAX_XATTR_KEYS || out.map.contains_key(key) {
                out.map.insert(key.to_string(), val.to_string());
            }
        } else {
            note(&mut out, IqNote::XattrLine(cut_note_text(line)));
        }
    }
    out
}

/// Parses a `getfattr -d` dump: `user.KEY="VALUE"` lines. Returns the attributes (keys without
/// `user.`) and the English remarks about lines that cannot be understood (bounded as in [`parse_xattr_capped`]).
pub fn parse_xattr(text: &str) -> (BTreeMap<String, String>, Vec<String>) {
    let p = parse_xattr_capped(text);
    let mut w: Vec<String> = p.notes.iter().map(IqNote::english).collect();
    if p.more > 0 {
        w.push(format!("... and {} more", p.more));
    }
    (p.map, w)
}

fn rd_u16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn rd_u32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Reader of IQ WAV files over any `Read + Seek` source: a file ([`IqReader::open`]) or bytes in memory
/// ([`IqReader::from_reader`], e.g. `Cursor<Vec<u8>>`, T43.1b). Without a type argument it is the reader of a file.
pub struct IqReader<R: Read + Seek = File> {
    file: R,
    path: PathBuf,
    meta: IqMeta,
    pos: u64,
    scratch: Vec<u8>,
}

struct Fmt {
    rate: u32,
    format: SampleFormat,
}

/// The first 14 bytes of the GUID after the 2-byte format code in `WAVE_FORMAT_EXTENSIBLE` (`KSDATAFORMAT_SUBTYPE_PCM` and
/// `..._IEEE_FLOAT` are `{0000000N-0000-0010-8000-00aa00389b71}`).
const EXTENSIBLE_GUID_TAIL: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71];

fn parse_fmt(body: &[u8]) -> Result<Fmt, IqError> {
    if !matches!(body.len(), 16 | 18 | 40) {
        return Err(IqError::Unsupported(format!(
            "`fmt ` chunk of {} bytes (16, 18 or 40 expected)",
            body.len()
        )));
    }
    let mut tag = rd_u16(body, 0);
    let channels = rd_u16(body, 2);
    let rate = rd_u32(body, 4);
    let bits = rd_u16(body, 14);
    if tag == 0xFFFE {
        // WAVE_FORMAT_EXTENSIBLE (T43.1c): the real format is the first 2 bytes of the sub-format GUID
        if body.len() != 40 || rd_u16(body, 16) < 22 {
            return Err(IqError::Format(
                "WAVE_FORMAT_EXTENSIBLE with a `fmt ` chunk that is not 40 bytes with 22 extra bytes".into(),
            ));
        }
        let valid = rd_u16(body, 18);
        if valid == 0 {
            return Err(IqError::Format(
                "WAVE_FORMAT_EXTENSIBLE: 0 valid bits".into(),
            ));
        }
        if valid > bits {
            return Err(IqError::Format(format!(
                "WAVE_FORMAT_EXTENSIBLE: {valid} valid bits in a {bits}-bit sample"
            )));
        }
        if body[26..40] != EXTENSIBLE_GUID_TAIL {
            return Err(IqError::Unsupported(
                "WAVE_FORMAT_EXTENSIBLE with a sub-format that is not PCM or IEEE float".into(),
            ));
        }
        tag = rd_u16(body, 24);
    }
    let format = match (tag, bits) {
        (1, 16) => SampleFormat::S16,
        (1, 24) => SampleFormat::S24,
        (3, 32) => SampleFormat::F32,
        (1 | 3, b) => {
            return Err(IqError::Unsupported(format!(
                "{b} bits per sample in format {tag} (16-bit or 24-bit integer or 32-bit float expected)"
            )))
        }
        (t, _) => {
            return Err(IqError::Unsupported(format!(
                "WAV format tag {t} (1 = integer or 3 = float expected)"
            )))
        }
    };
    if channels != 2 {
        return Err(IqError::Unsupported(format!(
            "{channels} channel(s); IQ files have 2 (I and Q)"
        )));
    }
    // the frame the header announces must be the frame the data are read in (a mismatch is a damaged or foreign file)
    let block_align = rd_u16(body, 12);
    let frame = format.frame_bytes();
    if usize::from(block_align) != frame {
        return Err(IqError::Format(format!(
            "block align {block_align} does not match the frame of {frame} bytes (2 channels of {bits} bits)"
        )));
    }
    if rate == 0 {
        return Err(IqError::Format("sample rate 0".into()));
    }
    Ok(Fmt { rate, format })
}

fn auxi_values(body: &[u8]) -> (Option<f64>, Option<f64>) {
    if body.len() < 36 {
        return (None, None);
    }
    let year = i16::from_le_bytes([body[0], body[1]]);
    let field = |i: usize| i64::from(rd_u16(body, 2 * i));
    let start = if year > 0 {
        unix_from_civil(Civil {
            year: i64::from(year),
            month: field(1) as u32,
            day: field(3) as u32,
            hour: field(4) as u32,
            minute: field(5) as u32,
            second: field(6) as u32,
        })
        .map(|u| u as f64)
    } else {
        None
    };
    let center = i32::from_le_bytes([body[32], body[33], body[34], body[35]]);
    ((center > 0).then(|| f64::from(center)), start)
}

impl IqReader<File> {
    /// Opens a file, reads the header, the `<file>.xattr` dump (if present) and the name.
    pub fn open(path: &Path) -> Result<Self, IqError> {
        let ctx = |what: &str| format!("{what} {}", path.display());
        let file = File::open(path).map_err(|e| IqError::io(ctx("opening"), e))?;
        let file_len = file
            .metadata()
            .map_err(|e| IqError::io(ctx("reading size of"), e))?
            .len();
        let mut xattr_path = path.as_os_str().to_owned();
        xattr_path.push(".xattr");
        let xattr_text =
            cw_core::limits::read_text_capped(Path::new(&xattr_path), MAX_XATTR_BYTES).ok();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self::from_parts(
            file,
            file_len,
            path.to_path_buf(),
            &name,
            xattr_text.as_deref(),
        )
    }
}

impl<R: Read + Seek> IqReader<R> {
    /// Reads the header of an IQ WAV from `reader` of `len` bytes (a file, `Cursor<Vec<u8>>`, a slice of a larger
    /// file, ...). `name` is the file name (it carries the start time and the frequency, SPEC §12.7, and goes into the
    /// error messages and [`IqReader::path`]); `xattr_text` is the text of the `<file>.xattr` dump if the caller has
    /// it (the reader does not look for files itself). The same file read through [`IqReader::open`] and through this
    /// function (with the same `name` and dump) gives the same [`IqMeta`] and the same frames.
    pub fn from_reader(
        reader: R,
        len: u64,
        name: &str,
        xattr_text: Option<&str>,
    ) -> Result<Self, IqError> {
        let file_name = Path::new(name)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self::from_parts(reader, len, PathBuf::from(name), &file_name, xattr_text)
    }

    fn from_parts(
        mut file: R,
        file_len: u64,
        path: PathBuf,
        name: &str,
        xattr_text: Option<&str>,
    ) -> Result<Self, IqError> {
        let ctx = |what: &str| format!("{what} {}", path.display());
        let mut riff = [0u8; 12];
        file.read_exact(&mut riff).map_err(|_| {
            IqError::Format(format!("{}: shorter than a RIFF header", path.display()))
        })?;
        if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
            return Err(IqError::Format(format!(
                "{}: not a RIFF/WAVE file",
                path.display()
            )));
        }
        let mut pos = 12u64;
        let mut fmt: Option<Fmt> = None;
        let mut auxi = (None, None);
        let mut notes: Vec<IqNote> = Vec::new();
        let (data_offset, data_size) = loop {
            let mut h = [0u8; 8];
            file.read_exact(&mut h)
                .map_err(|_| IqError::Format(format!("{}: no `data` chunk", path.display())))?;
            let id = [h[0], h[1], h[2], h[3]];
            let size = u64::from(rd_u32(&h, 4));
            pos += 8;
            if &id == b"data" {
                break (pos, size);
            }
            let wants_body = &id == b"fmt " || &id == b"auxi";
            if wants_body {
                if size > 1 << 20 {
                    return Err(IqError::Format(format!(
                        "{}: chunk of {size} bytes before the data",
                        path.display()
                    )));
                }
                let mut body = vec![0u8; size as usize];
                file.read_exact(&mut body).map_err(|_| {
                    IqError::Format(format!("{}: file ends inside a chunk", path.display()))
                })?;
                if &id == b"fmt " {
                    fmt = Some(parse_fmt(&body)?);
                } else {
                    auxi = auxi_values(&body);
                }
                if size % 2 == 1 {
                    file.seek(SeekFrom::Current(1))
                        .map_err(|e| IqError::io(ctx("seeking in"), e))?;
                }
            } else {
                file.seek(SeekFrom::Current((size + size % 2) as i64))
                    .map_err(|e| IqError::io(ctx("seeking in"), e))?;
            }
            pos += size + size % 2;
            if pos > file_len {
                return Err(IqError::Format(format!(
                    "{}: no `data` chunk",
                    path.display()
                )));
            }
        };
        let fmt = fmt.ok_or_else(|| {
            IqError::Format(format!(
                "{}: no `fmt ` chunk before the data",
                path.display()
            ))
        })?;
        let remaining = file_len.saturating_sub(data_offset);
        let mut unfinalized = false;
        let mut data_len = data_size;
        if data_size == 0xFFFF_FFFF || data_size == 0 || data_size > remaining {
            data_len = remaining;
            unfinalized = true;
        } else if remaining > 0xFFFF_FFFF && data_size != remaining {
            // The 32-bit size field wrapped (file above 4 GiB): trust the file length.
            data_len = remaining;
            notes.push(IqNote::DataSizeWrapped);
        }
        let fb = fmt.format.frame_bytes() as u64;
        let frames = data_len / fb;
        if data_len % fb != 0 {
            notes.push(IqNote::TrailingBytes(data_len % fb));
        }
        // Metadata from the side file and from the name.
        let parsed = xattr_text.map(parse_xattr_capped).unwrap_or_default();
        let (xattr, mut notes_more) = (parsed.map, parsed.more);
        notes.extend(parsed.notes);
        let ni = parse_file_name(name);
        let x_start = xattr
            .get("unixstarttime")
            .and_then(|v| v.trim().parse::<f64>().ok());
        let x_freq = xattr
            .get("frequency")
            .and_then(|v| v.trim().parse::<f64>().ok());
        if let Some(sr) = xattr
            .get("samprate")
            .and_then(|v| v.trim().parse::<u32>().ok())
        {
            if sr != fmt.rate {
                notes.push(IqNote::RateDiffers {
                    header: fmt.rate,
                    attrs: sr,
                });
            }
        }
        let times: Vec<(Source, f64)> = [
            (Source::Attributes, x_start),
            (Source::FileName, ni.start_unix),
            (Source::Header, auxi.1),
        ]
        .into_iter()
        .filter_map(|(n, v)| v.map(|v| (n, v)))
        .collect();
        for (i, (na, a)) in times.iter().enumerate() {
            for (nb, b) in &times[i + 1..] {
                // The `auxi` time has whole seconds and the name 0.1 s or 1 s resolution.
                if (a - b).abs() > TIME_MISMATCH_S {
                    notes.push(IqNote::StartDiffers {
                        seconds: a - b,
                        a: *na,
                        b: *nb,
                    });
                }
            }
        }
        let freqs: Vec<(Source, f64)> = [
            (Source::Attributes, x_freq),
            (Source::Header, auxi.0),
            (Source::FileName, ni.center_hz),
        ]
        .into_iter()
        .filter_map(|(n, v)| v.map(|v| (n, v)))
        .collect();
        for (i, (na, a)) in freqs.iter().enumerate() {
            for (nb, b) in &freqs[i + 1..] {
                if (a - b).abs() > FREQ_MISMATCH_HZ {
                    notes.push(IqNote::CenterDiffers {
                        hz: a - b,
                        a: *na,
                        b: *nb,
                    });
                }
            }
        }
        if notes.len() > MAX_NOTES {
            notes_more += notes.len() - MAX_NOTES;
            notes.truncate(MAX_NOTES);
        }
        let mut warnings: Vec<String> = notes.iter().map(IqNote::english).collect();
        if notes_more > 0 {
            warnings.push(format!("... and {notes_more} more"));
        }
        let meta = IqMeta {
            sample_rate: fmt.rate,
            format: fmt.format,
            frames,
            data_offset,
            unfinalized,
            center_hz: freqs.first().map(|&(_, v)| v),
            start_unix: times.first().map(|&(_, v)| v),
            auxi_center_hz: auxi.0,
            auxi_start_unix: auxi.1,
            name_center_hz: ni.center_hz,
            name_start_unix: ni.start_unix,
            xattr,
            warnings,
            notes,
            notes_more,
            center_source: freqs.first().map(|&(n, _)| n),
            start_source: times.first().map(|&(n, _)| n),
        };
        file.seek(SeekFrom::Start(data_offset))
            .map_err(|e| IqError::io(ctx("seeking in"), e))?;
        Ok(IqReader {
            file,
            path,
            meta,
            pos: 0,
            scratch: Vec::new(),
        })
    }

    /// Metadata of the file.
    pub fn meta(&self) -> &IqMeta {
        &self.meta
    }

    /// Path the reader was opened with.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Moves the read position to `frame` (0 ..= `frames`).
    pub fn seek(&mut self, frame: u64) -> Result<(), IqError> {
        if frame > self.meta.frames {
            return Err(IqError::Invalid(format!(
                "seek to frame {frame}, the file has {}",
                self.meta.frames
            )));
        }
        let off = self.meta.data_offset + frame * self.meta.format.frame_bytes() as u64;
        self.file
            .seek(SeekFrom::Start(off))
            .map_err(|e| IqError::io(format!("seeking in {}", self.path.display()), e))?;
        self.pos = frame;
        Ok(())
    }

    /// Appends at most `max` frames (I, Q) to `out`; returns how many (0 at the end of the file).
    pub fn read(&mut self, out: &mut Vec<(f32, f32)>, max: usize) -> Result<usize, IqError> {
        let left = self.meta.frames - self.pos;
        let want = (max as u64).min(left) as usize;
        let fb = self.meta.format.frame_bytes();
        let mut done = 0usize;
        // not `want` itself: it can be huge for a source whose length is wrong; the vector grows as the data arrives
        out.reserve(want.min(MAX_RESERVE_FRAMES));
        while done < want {
            let n = (want - done).min(READ_CHUNK_FRAMES);
            self.scratch.resize(n * fb, 0);
            self.file
                .read_exact(&mut self.scratch)
                .map_err(|e| IqError::io(format!("reading {}", self.path.display()), e))?;
            match self.meta.format {
                SampleFormat::S16 => out.extend(self.scratch.as_chunks::<4>().0.iter().map(|c| {
                    (
                        f32::from(i16::from_le_bytes([c[0], c[1]])) / 32768.0,
                        f32::from(i16::from_le_bytes([c[2], c[3]])) / 32768.0,
                    )
                })),
                SampleFormat::S24 => out.extend(self.scratch.as_chunks::<6>().0.iter().map(|c| {
                    // the 3 bytes become the top of an i32 and are shifted back: the sign extends
                    (
                        (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.0,
                        (i32::from_le_bytes([0, c[3], c[4], c[5]]) >> 8) as f32 / 8_388_608.0,
                    )
                })),
                SampleFormat::F32 => out.extend(self.scratch.as_chunks::<8>().0.iter().map(|c| {
                    (
                        f32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                        f32::from_le_bytes([c[4], c[5], c[6], c[7]]),
                    )
                })),
            }
            done += n;
        }
        self.pos += done as u64;
        Ok(done)
    }
}

/// What the writer needs to know to write a header.
#[derive(Clone, Debug, PartialEq)]
pub struct IqHeader {
    /// Frames per second.
    pub sample_rate: u32,
    /// Sample encoding.
    pub format: SampleFormat,
    /// Centre frequency in Hz (written truncated to a whole number into `auxi`).
    pub center_hz: Option<f64>,
    /// UTC of the first frame, Unix seconds.
    pub start_unix: Option<f64>,
}

fn put_u16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_time(b: &mut [u8], o: usize, unix_s: f64) {
    let whole = unix_s.max(0.0).floor();
    let c = civil_from_unix(whole as u64);
    let dow = ((whole as u64 / 86_400) + 4) % 7;
    let ms = ((unix_s - whole) * 1000.0).floor() as u16;
    let f = [
        c.year as u16,
        c.month as u16,
        dow as u16,
        c.day as u16,
        c.hour as u16,
        c.minute as u16,
        c.second as u16,
        ms,
    ];
    for (i, v) in f.iter().enumerate() {
        put_u16(b, o + 2 * i, *v);
    }
}

/// The 252-byte `pcmrecord` header. `frames = None` writes an unfinalized header (all sizes
/// `0xFFFFFFFF`, no end time), as a file that is still being recorded has.
pub fn header_bytes(spec: &IqHeader, frames: Option<u64>) -> [u8; HEADER_LEN] {
    let mut b = [0u8; HEADER_LEN];
    let fb = spec.format.frame_bytes() as u32;
    b[0..4].copy_from_slice(b"RIFF");
    b[8..12].copy_from_slice(b"WAVE");
    b[12..16].copy_from_slice(b"fmt ");
    put_u32(&mut b, 16, 40);
    put_u16(
        &mut b,
        20,
        if spec.format == SampleFormat::F32 {
            3
        } else {
            1
        },
    );
    put_u16(&mut b, 22, 2);
    put_u32(&mut b, 24, spec.sample_rate);
    put_u32(&mut b, 28, spec.sample_rate.wrapping_mul(fb));
    put_u16(&mut b, 32, fb as u16);
    put_u16(
        &mut b,
        34,
        match spec.format {
            SampleFormat::S16 => 16,
            SampleFormat::S24 => 24,
            SampleFormat::F32 => 32,
        },
    );
    put_u16(&mut b, 36, 22);
    b[60..64].copy_from_slice(b"fact");
    put_u32(&mut b, 64, 4);
    b[72..76].copy_from_slice(b"auxi");
    put_u32(&mut b, 76, 164);
    if let Some(t) = spec.start_unix {
        put_time(&mut b, 80, t);
    }
    if let (Some(t), Some(n)) = (spec.start_unix, frames) {
        put_time(&mut b, 96, t + n as f64 / f64::from(spec.sample_rate));
    }
    if let Some(c) = spec.center_hz {
        b[112..116].copy_from_slice(&(c as i32).to_le_bytes());
    }
    b[244..248].copy_from_slice(b"data");
    match frames {
        Some(n) => {
            let data = n * u64::from(fb);
            put_u32(&mut b, 4, (data + HEADER_LEN as u64 - 8) as u32);
            put_u32(&mut b, 68, n as u32);
            put_u32(&mut b, 248, data as u32);
        }
        None => {
            put_u32(&mut b, 4, 0xFFFF_FFFF);
            put_u32(&mut b, 68, 0xFFFF_FFFF);
            put_u32(&mut b, 248, 0xFFFF_FFFF);
        }
    }
    b
}

/// Writer of IQ files in the `pcmrecord` layout. Without [`IqWriter::finish`] the file stays
/// unfinalized, like a `*.wav.tmp`.
pub struct IqWriter {
    out: BufWriter<File>,
    path: PathBuf,
    spec: IqHeader,
    frames: u64,
    xattr: BTreeMap<String, String>,
}

fn quantize(v: f32) -> i16 {
    (v * 32768.0).round().clamp(-32768.0, 32767.0) as i16
}

/// 24-bit quantization of the writer: `round(v * 2^23)` clamped to `-2^23..=2^23 - 1`.
fn quantize24(v: f32) -> i32 {
    (f64::from(v) * 8_388_608.0)
        .round()
        .clamp(-8_388_608.0, 8_388_607.0) as i32
}

impl IqWriter {
    /// Creates the file and writes the unfinalized header. `xattr` (keys without `user.`) is
    /// written to `<path>.xattr` in `getfattr -d` format by [`IqWriter::finish`] when not empty.
    pub fn create(
        path: &Path,
        spec: &IqHeader,
        xattr: BTreeMap<String, String>,
    ) -> Result<Self, IqError> {
        let ctx = format!("creating {}", path.display());
        let f = File::create(path).map_err(|e| IqError::io(ctx.clone(), e))?;
        let mut out = BufWriter::with_capacity(1 << 20, f);
        out.write_all(&header_bytes(spec, None))
            .map_err(|e| IqError::io(ctx, e))?;
        Ok(IqWriter {
            out,
            path: path.to_path_buf(),
            spec: spec.clone(),
            frames: 0,
            xattr,
        })
    }

    /// Appends frames; values outside -1..1 are clamped for `S16` and `S24`.
    pub fn write(&mut self, frames: &[(f32, f32)]) -> Result<(), IqError> {
        let mut buf: Vec<u8> = Vec::with_capacity(frames.len().min(65_536) * 8);
        for chunk in frames.chunks(65_536) {
            buf.clear();
            for &(i, q) in chunk {
                match self.spec.format {
                    SampleFormat::S16 => {
                        buf.extend_from_slice(&quantize(i).to_le_bytes());
                        buf.extend_from_slice(&quantize(q).to_le_bytes());
                    }
                    SampleFormat::S24 => {
                        buf.extend_from_slice(&quantize24(i).to_le_bytes()[..3]);
                        buf.extend_from_slice(&quantize24(q).to_le_bytes()[..3]);
                    }
                    SampleFormat::F32 => {
                        buf.extend_from_slice(&i.to_le_bytes());
                        buf.extend_from_slice(&q.to_le_bytes());
                    }
                }
            }
            self.out
                .write_all(&buf)
                .map_err(|e| IqError::io(format!("writing {}", self.path.display()), e))?;
        }
        self.frames += frames.len() as u64;
        Ok(())
    }

    /// Fills in the sizes and the end time, writes the `.xattr` file; returns the frame count.
    pub fn finish(mut self) -> Result<u64, IqError> {
        let ctx = format!("finishing {}", self.path.display());
        self.out.flush().map_err(|e| IqError::io(ctx.clone(), e))?;
        let mut file = self
            .out
            .into_inner()
            .map_err(|e| IqError::io(ctx.clone(), e.into_error()))?;
        file.seek(SeekFrom::Start(0))
            .and_then(|_| file.write_all(&header_bytes(&self.spec, Some(self.frames))))
            .map_err(|e| IqError::io(ctx.clone(), e))?;
        if !self.xattr.is_empty() {
            let mut p = self.path.as_os_str().to_owned();
            p.push(".xattr");
            let name = self
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut text = format!("# file: {name}\n");
            for (k, v) in &self.xattr {
                text.push_str(&format!("user.{k}=\"{}\"\n", v.replace('"', "\\\"")));
            }
            text.push('\n');
            std::fs::write(&p, text)
                .map_err(|e| IqError::io(format!("writing {}", Path::new(&p).display()), e))?;
        }
        Ok(self.frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::rng::Rng;

    fn tmpdir(name: &str) -> PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-wide-test-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn spec(format: SampleFormat) -> IqHeader {
        IqHeader {
            sample_rate: 100_000,
            format,
            center_hz: Some(7_048_000.0),
            start_unix: Some(1_795_824_000.0), // 2026-11-28T00:00:00Z
        }
    }

    fn frames(n: usize, seed: u64) -> Vec<(f32, f32)> {
        let mut r = Rng::from_seed(seed);
        (0..n)
            .map(|_| (r.range(-0.5, 0.5) as f32, r.range(-0.5, 0.5) as f32))
            .collect()
    }

    fn read_all(p: &Path) -> Vec<(f32, f32)> {
        let mut r = IqReader::open(p).unwrap();
        let mut v = Vec::new();
        while r.read(&mut v, 1000).unwrap() > 0 {}
        v
    }

    /// The 24-bit values of the corners: every one must come back from the file as `n / 2^23` exactly.
    const S24_CORNERS: [i32; 9] = [
        -8_388_608, -8_388_607, -256, -1, 0, 1, 255, 8_388_606, 8_388_607,
    ];

    #[test]
    fn s24_values_at_the_corners_are_exact_through_file_and_memory() {
        let d = tmpdir("s24");
        let p = d.join("a.wav");
        // I runs over the corners, Q over the same values reversed
        let data: Vec<(f32, f32)> = (0..S24_CORNERS.len())
            .map(|k| {
                (
                    S24_CORNERS[k] as f32 / 8_388_608.0,
                    S24_CORNERS[S24_CORNERS.len() - 1 - k] as f32 / 8_388_608.0,
                )
            })
            .collect();
        let mut w = IqWriter::create(&p, &spec(SampleFormat::S24), BTreeMap::new()).unwrap();
        w.write(&data).unwrap();
        assert_eq!(w.finish().unwrap(), 9);
        let bytes = std::fs::read(&p).unwrap();
        assert_eq!(bytes.len(), 252 + 9 * 6);
        assert_eq!(rd_u16(&bytes, 20), 1);
        assert_eq!(rd_u16(&bytes, 32), 6);
        assert_eq!(rd_u16(&bytes, 34), 24);
        assert_eq!(rd_u32(&bytes, 248), 54);
        // the first frame in the file: -2^23 is 00 00 80, 8388607 is FF FF 7F
        assert_eq!(&bytes[252..258], &[0x00, 0x00, 0x80, 0xFF, 0xFF, 0x7F]);
        let mut r = IqReader::open(&p).unwrap();
        assert_eq!(r.meta().format, SampleFormat::S24);
        assert_eq!(r.meta().frames, 9);
        let mut got = Vec::new();
        r.read(&mut got, 100).unwrap();
        assert_eq!(got.len(), 9);
        for (k, g) in got.iter().enumerate() {
            let want = (
                S24_CORNERS[k] as f32 / 8_388_608.0,
                S24_CORNERS[8 - k] as f32 / 8_388_608.0,
            );
            // bit for bit, not within a tolerance
            assert_eq!(
                (g.0.to_bits(), g.1.to_bits()),
                (want.0.to_bits(), want.1.to_bits()),
                "frame {k}"
            );
        }
        assert_eq!(got[0], (-1.0, 8_388_607.0 / 8_388_608.0));
        // through a cursor: the same
        let mut m = IqReader::from_reader(
            std::io::Cursor::new(bytes.clone()),
            bytes.len() as u64,
            "a.wav",
            None,
        )
        .unwrap();
        let mut got2 = Vec::new();
        m.read(&mut got2, 100).unwrap();
        assert_eq!(got, got2);
        // out-of-range values are clamped by the writer
        let mut w = IqWriter::create(&p, &spec(SampleFormat::S24), BTreeMap::new()).unwrap();
        w.write(&[(2.0, -2.0), (1.0, -1.0), (f32::NAN, 0.5)])
            .unwrap();
        w.finish().unwrap();
        let mut c = Vec::new();
        IqReader::open(&p).unwrap().read(&mut c, 10).unwrap();
        assert_eq!(c[0], (8_388_607.0 / 8_388_608.0, -1.0));
        assert_eq!(c[1], c[0]);
        assert_eq!(c[2], (0.0, 0.5));
        std::fs::remove_dir_all(&d).ok();
    }

    /// A file with a `fmt ` chunk of 40 bytes made by hand, with the format code `tag`.
    fn raw_wav(fmt: &[u8], data: &[u8]) -> Vec<u8> {
        let mut v = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        v.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
        v.extend_from_slice(fmt);
        v.extend_from_slice(b"data");
        v.extend_from_slice(&(data.len() as u32).to_le_bytes());
        v.extend_from_slice(data);
        v
    }

    /// The 40 bytes of a `fmt ` chunk with the code 0xFFFE: sub-format `sub`, container `bits`, `valid` valid bits.
    fn extensible_fmt(sub: u16, bits: u16, valid: u16, cb: u16) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&0xFFFEu16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&48_000u32.to_le_bytes());
        b.extend_from_slice(&(48_000 * u32::from(bits) / 4).to_le_bytes());
        b.extend_from_slice(&(bits / 4).to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        b.extend_from_slice(&cb.to_le_bytes());
        b.extend_from_slice(&valid.to_le_bytes());
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&sub.to_le_bytes());
        b.extend_from_slice(&EXTENSIBLE_GUID_TAIL);
        b
    }

    fn open_bytes(bytes: Vec<u8>) -> Result<IqReader<std::io::Cursor<Vec<u8>>>, IqError> {
        let n = bytes.len() as u64;
        IqReader::from_reader(std::io::Cursor::new(bytes), n, "x.wav", None)
    }

    #[test]
    fn extensible_headers_read_as_the_plain_formats() {
        // 16 bit: 0x7FFF, 0x8000; 24 bit: 0x7FFFFF, 0x800000; float 1.0, -0.5
        let s16 = [0xFF, 0x7F, 0x00, 0x80];
        let s24 = [0xFF, 0xFF, 0x7F, 0x00, 0x00, 0x80];
        let f32b: Vec<u8> = [1.0f32, -0.5]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        type Case<'a> = (u16, u16, &'a [u8], SampleFormat, (f32, f32));
        let cases: [Case; 3] = [
            (1, 16, &s16, SampleFormat::S16, (32767.0 / 32768.0, -1.0)),
            (
                1,
                24,
                &s24,
                SampleFormat::S24,
                (8_388_607.0 / 8_388_608.0, -1.0),
            ),
            (3, 32, &f32b, SampleFormat::F32, (1.0, -0.5)),
        ];
        for (sub, bits, data, format, want) in cases {
            let mut r = open_bytes(raw_wav(&extensible_fmt(sub, bits, bits, 22), data)).unwrap();
            assert_eq!(r.meta().format, format);
            assert_eq!((r.meta().sample_rate, r.meta().frames), (48_000, 1));
            let mut v = Vec::new();
            r.read(&mut v, 10).unwrap();
            assert_eq!(v, vec![want]);
            // fewer valid bits than the container (20 of 24): the data are left-justified, read as the container
            let r = open_bytes(raw_wav(&extensible_fmt(sub, bits, bits - 4, 22), data));
            assert!(r.is_ok());
        }
        // what is refused, with the right kind of error
        let refused = |fmt: Vec<u8>| open_bytes(raw_wav(&fmt, &[0; 12])).err().unwrap();
        // more valid bits than the container
        assert!(matches!(
            refused(extensible_fmt(1, 24, 32, 22)),
            IqError::Format(_)
        ));
        // no valid bits at all
        assert!(matches!(
            refused(extensible_fmt(1, 24, 0, 22)),
            IqError::Format(_)
        ));
        // extension shorter than 22 bytes
        assert!(matches!(
            refused(extensible_fmt(1, 24, 24, 4)),
            IqError::Format(_)
        ));
        // 18-byte `fmt ` with the extensible code
        let mut short = extensible_fmt(1, 24, 24, 22);
        short.truncate(18);
        assert!(matches!(refused(short), IqError::Format(_)));
        // a sub-format that is neither PCM nor float, and a GUID that is not the standard one
        assert!(matches!(
            refused(extensible_fmt(6, 24, 24, 22)),
            IqError::Unsupported(_)
        ));
        let mut guid = extensible_fmt(1, 24, 24, 22);
        guid[30] ^= 1;
        assert!(matches!(refused(guid), IqError::Unsupported(_)));
        // 32-bit integers and 8-bit samples stay unsupported, in plain and extensible form
        assert!(matches!(
            refused(extensible_fmt(1, 32, 32, 22)),
            IqError::Unsupported(_)
        ));
        let e = refused(extensible_fmt(1, 8, 8, 22)).to_string();
        assert!(e.contains("8 bits per sample"), "{e}");
    }

    /// A plain 16-byte `fmt ` chunk of an IQ file with the given format code, bits and block align.
    fn plain_fmt(tag: u16, bits: u16, block_align: u16) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&tag.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&96_000u32.to_le_bytes());
        b.extend_from_slice(&(96_000 * u32::from(block_align)).to_le_bytes());
        b.extend_from_slice(&block_align.to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        b
    }

    #[test]
    fn the_block_align_must_be_the_frame_of_the_format() {
        // right for S16 (4), S24 (6) and F32 (8), in the plain and the extensible header
        for (tag, bits, frame) in [(1u16, 16u16, 4u16), (1, 24, 6), (3, 32, 8)] {
            let data = vec![0u8; usize::from(frame) * 2];
            let r = open_bytes(raw_wav(&plain_fmt(tag, bits, frame), &data)).unwrap();
            assert_eq!(r.meta().frames, 2);
            // a wrong one (also: mono-sized, doubled) is a damaged or foreign file
            for wrong in [frame / 2, frame * 2, frame + 1, 0] {
                let e = open_bytes(raw_wav(&plain_fmt(tag, bits, wrong), &data))
                    .err()
                    .unwrap();
                assert!(matches!(e, IqError::Format(_)), "{tag} {bits} {wrong}: {e}");
                assert!(e.to_string().contains("block align"), "{e}");
            }
            let mut ext = extensible_fmt(tag, bits, bits, 22);
            assert!(open_bytes(raw_wav(&ext, &data)).is_ok());
            ext[12] ^= 1;
            assert!(open_bytes(raw_wav(&ext, &data)).is_err());
        }
    }

    #[test]
    fn a_plain_s24_header_is_read_without_the_pcmrecord_layout() {
        // 16-byte `fmt `, format 1, 24 bits, then a data chunk: frames of 6 bytes
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&1u16.to_le_bytes());
        fmt.extend_from_slice(&2u16.to_le_bytes());
        fmt.extend_from_slice(&96_000u32.to_le_bytes());
        fmt.extend_from_slice(&(96_000u32 * 6).to_le_bytes());
        fmt.extend_from_slice(&6u16.to_le_bytes());
        fmt.extend_from_slice(&24u16.to_le_bytes());
        let mut r = open_bytes(raw_wav(&fmt, &[1, 0, 0, 0xFF, 0xFF, 0xFF, 7, 7])).unwrap();
        // two whole bytes of a third frame are left over: ignored with a warning
        assert_eq!(r.meta().frames, 1);
        assert!(!r.meta().warnings.is_empty());
        let mut v = Vec::new();
        r.read(&mut v, 4).unwrap();
        assert_eq!(v, vec![(1.0 / 8_388_608.0, -1.0 / 8_388_608.0)]);
    }

    #[test]
    fn a_reader_over_memory_equals_the_reader_of_the_file() {
        let d = tmpdir("mem");
        // the name carries a time that disagrees with the header, so there is a warning to compare; the dump has a frequency
        let p = d.join("20261128T000100Z_7048000_usb.wav");
        let data = frames(3000, 9);
        for format in [SampleFormat::S16, SampleFormat::S24, SampleFormat::F32] {
            let mut w = IqWriter::create(&p, &spec(format), BTreeMap::new()).unwrap();
            w.write(&data).unwrap();
            w.finish().unwrap();
            let dump = "user.frequency=\"7048000\"\nuser.samprate=\"100000\"\nuser.filter=\"-49000,+49000\"\n";
            let mut xp = p.as_os_str().to_owned();
            xp.push(".xattr");
            std::fs::write(&xp, dump).unwrap();
            let bytes = std::fs::read(&p).unwrap();
            let mut a = IqReader::open(&p).unwrap();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let mut b = IqReader::from_reader(
                std::io::Cursor::new(bytes.clone()),
                bytes.len() as u64,
                &name,
                Some(dump),
            )
            .unwrap();
            assert!(!a.meta().warnings.is_empty());
            assert_eq!(a.meta().warnings.len(), b.meta().warnings.len());
            assert_eq!(a.meta().xattr, b.meta().xattr);
            assert_eq!(a.meta().frames, b.meta().frames);
            assert_eq!(a.meta().start_unix, b.meta().start_unix);
            assert_eq!(a.meta().center_hz, b.meta().center_hz);
            let (mut va, mut vb) = (Vec::new(), Vec::new());
            while a.read(&mut va, 777).unwrap() > 0 {}
            b.seek(0).unwrap();
            while b.read(&mut vb, 500).unwrap() > 0 {}
            assert_eq!(va, vb);
            b.seek(1234).unwrap();
            let mut tail = Vec::new();
            b.read(&mut tail, usize::MAX).unwrap();
            assert_eq!(tail, va[1234..]);
            // without the dump the metadata still comes from the header and the name
            let c = IqReader::from_reader(
                std::io::Cursor::new(bytes.clone()),
                bytes.len() as u64,
                &name,
                None,
            )
            .unwrap();
            assert!(c.meta().xattr.is_empty());
            // a length that is too short cuts the data, as a shorter file does
            let short = IqReader::from_reader(
                std::io::Cursor::new(bytes.clone()),
                252 + 4 * format.frame_bytes() as u64,
                &name,
                None,
            )
            .unwrap();
            assert_eq!(short.meta().frames, 4);
        }
        // not a WAV: the error names the label that was given
        let e = IqReader::from_reader(std::io::Cursor::new(vec![0u8; 64]), 64, "x/mem.wav", None)
            .err()
            .unwrap();
        assert!(e.to_string().contains("x/mem.wav"), "{e}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn write_then_read_f32_roundtrip_and_header_offsets() {
        let d = tmpdir("rt");
        let p = d.join("a.wav");
        let data = frames(5000, 1);
        let mut w = IqWriter::create(&p, &spec(SampleFormat::F32), BTreeMap::new()).unwrap();
        w.write(&data).unwrap();
        assert_eq!(w.finish().unwrap(), 5000);
        let r = IqReader::open(&p).unwrap();
        let m = r.meta();
        assert_eq!(
            (m.sample_rate, m.format, m.frames),
            (100_000, SampleFormat::F32, 5000)
        );
        assert_eq!(m.data_offset, 252);
        assert!(!m.unfinalized && m.warnings.is_empty());
        assert_eq!(m.center_hz, Some(7_048_000.0));
        assert_eq!(m.start_unix, Some(1_795_824_000.0));
        assert_eq!(read_all(&p), data);
        // Offsets of SPEC §12.7.
        let b = std::fs::read(&p).unwrap();
        assert_eq!(b.len(), 252 + 5000 * 8);
        assert_eq!(&b[0..4], b"RIFF");
        assert_eq!(rd_u32(&b, 4) as usize, b.len() - 8);
        assert_eq!(rd_u32(&b, 16), 40);
        assert_eq!(rd_u16(&b, 20), 3);
        assert_eq!(rd_u16(&b, 22), 2);
        assert_eq!(rd_u32(&b, 24), 100_000);
        assert_eq!(rd_u32(&b, 28), 800_000);
        assert_eq!(rd_u16(&b, 32), 8);
        assert_eq!(rd_u16(&b, 34), 32);
        assert_eq!(rd_u16(&b, 36), 22);
        assert_eq!(&b[60..64], b"fact");
        assert_eq!(rd_u32(&b, 64), 4);
        assert_eq!(rd_u32(&b, 68), 5000);
        assert_eq!(&b[72..76], b"auxi");
        assert_eq!(rd_u32(&b, 76), 164);
        // 2026-11-28 is a Saturday (6), start 00:00:00, end 00:00:00 + 0.05 s.
        assert_eq!(
            [
                rd_u16(&b, 80),
                rd_u16(&b, 82),
                rd_u16(&b, 84),
                rd_u16(&b, 86)
            ],
            [2026, 11, 6, 28]
        );
        assert_eq!(rd_u32(&b, 112), 7_048_000);
        assert_eq!(&b[244..248], b"data");
        assert_eq!(rd_u32(&b, 248), 40_000);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn s16_roundtrip_clamps_and_scales() {
        let d = tmpdir("s16");
        let p = d.join("a.wav");
        let data = vec![
            (-1.0f32, 1.0f32),
            (-2.0, 2.0),
            (0.5, -0.25),
            (32767.0 / 32768.0, 0.0),
        ];
        let mut w = IqWriter::create(&p, &spec(SampleFormat::S16), BTreeMap::new()).unwrap();
        w.write(&data).unwrap();
        w.finish().unwrap();
        let got = read_all(&p);
        assert_eq!(got[0], (-1.0, 32767.0 / 32768.0));
        assert_eq!(got[1], (-1.0, 32767.0 / 32768.0));
        assert_eq!(got[2], (0.5, -0.25));
        assert_eq!(got[3].0, 32767.0 / 32768.0);
        assert_eq!(std::fs::metadata(&p).unwrap().len(), 252 + 16);
        std::fs::remove_dir_all(&d).ok();
    }

    fn plain_wav(
        fmt_len: u32,
        tag: u16,
        ch: u16,
        bits: u16,
        data: &[u8],
        data_size: u32,
    ) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(b"WAVE");
        b.extend_from_slice(b"fmt ");
        b.extend_from_slice(&fmt_len.to_le_bytes());
        b.extend_from_slice(&tag.to_le_bytes());
        b.extend_from_slice(&ch.to_le_bytes());
        b.extend_from_slice(&48_000u32.to_le_bytes());
        b.extend_from_slice(&(48_000 * u32::from(ch) * u32::from(bits) / 8).to_le_bytes());
        b.extend_from_slice(&(ch * bits / 8).to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        b.extend(std::iter::repeat_n(0u8, (fmt_len - 16) as usize));
        b.extend_from_slice(b"LIST");
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&[1, 2, 3, 0]); // odd length padded to even
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_size.to_le_bytes());
        b.extend_from_slice(data);
        b
    }

    #[test]
    fn plain_stereo_wav_without_auxi_reads() {
        let d = tmpdir("plain");
        let p = d.join("x.wav");
        let data: Vec<u8> = [100i16, -100, 200, -200]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        std::fs::write(&p, plain_wav(16, 1, 2, 16, &data, 8)).unwrap();
        let r = IqReader::open(&p).unwrap();
        assert_eq!(r.meta().frames, 2);
        assert_eq!(r.meta().center_hz, None);
        assert_eq!(r.meta().start_unix, None);
        assert!(!r.meta().unfinalized);
        assert_eq!(read_all(&p)[1], (200.0 / 32768.0, -200.0 / 32768.0));
        // float with `fmt ` of 40 bytes
        let f: Vec<u8> = [0.25f32, -0.5]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        std::fs::write(&p, plain_wav(40, 3, 2, 32, &f, 8)).unwrap();
        assert_eq!(read_all(&p), vec![(0.25, -0.5)]);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn unfinalized_file_uses_the_file_length() {
        let d = tmpdir("unfin");
        let p = d.join("a.wav.tmp");
        let data = frames(777, 3);
        let mut w = IqWriter::create(&p, &spec(SampleFormat::F32), BTreeMap::new()).unwrap();
        w.write(&data).unwrap();
        drop(w); // never finished
        let r = IqReader::open(&p).unwrap();
        assert!(r.meta().unfinalized);
        assert_eq!(r.meta().frames, 777);
        assert_eq!(read_all(&p), data);
        // size 0 and a size larger than the file are also unfinalized
        let mut b = std::fs::read(&p).unwrap();
        for v in [0u32, 1_000_000_000] {
            b[248..252].copy_from_slice(&v.to_le_bytes());
            std::fs::write(&p, &b).unwrap();
            let r = IqReader::open(&p).unwrap();
            assert!(r.meta().unfinalized && r.meta().frames == 777);
        }
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn unsupported_layouts_are_errors_not_panics() {
        let d = tmpdir("unsup");
        let p = d.join("x.wav");
        let cases: Vec<(Vec<u8>, &str)> = vec![
            (plain_wav(16, 1, 1, 16, &[0; 8], 8), "channel"),
            (plain_wav(16, 1, 2, 8, &[0; 8], 8), "bits"),
            (plain_wav(16, 6, 2, 16, &[0; 8], 8), "format tag 6"),
            (plain_wav(16, 7, 2, 16, &[0; 8], 8), "format tag 7"),
            (plain_wav(20, 1, 2, 16, &[0; 8], 8), "20 bytes"),
        ];
        for (bytes, want) in cases {
            std::fs::write(&p, bytes).unwrap();
            match IqReader::open(&p) {
                Err(IqError::Unsupported(m)) => assert!(m.contains(want), "{m}"),
                Err(e) => panic!("wrong error {e}"),
                Ok(_) => panic!("accepted {want}"),
            }
        }
        std::fs::write(&p, b"not a wav file at all").unwrap();
        assert!(matches!(IqReader::open(&p), Err(IqError::Format(_))));
        assert!(matches!(
            IqReader::open(&d.join("missing.wav")),
            Err(IqError::Io { .. })
        ));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn truncated_frame_gives_a_warning() {
        let d = tmpdir("trunc");
        let p = d.join("a.wav");
        let data = frames(100, 4);
        let mut w = IqWriter::create(&p, &spec(SampleFormat::F32), BTreeMap::new()).unwrap();
        w.write(&data).unwrap();
        w.finish().unwrap();
        let mut b = std::fs::read(&p).unwrap();
        b.truncate(b.len() - 3);
        std::fs::write(&p, &b).unwrap();
        let r = IqReader::open(&p).unwrap();
        assert_eq!(r.meta().frames, 99);
        assert!(r.meta().warnings.iter().any(|w| w.contains("trailing")));
        assert_eq!(read_all(&p), data[..99].to_vec());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn seek_and_random_blocks_equal_one_read() {
        let d = tmpdir("seek");
        let p = d.join("a.wav");
        let data = frames(200_000, 5);
        let mut w = IqWriter::create(&p, &spec(SampleFormat::S16), BTreeMap::new()).unwrap();
        w.write(&data).unwrap();
        w.finish().unwrap();
        let mut r = IqReader::open(&p).unwrap();
        let mut whole = Vec::new();
        r.read(&mut whole, usize::MAX).unwrap();
        assert_eq!(whole.len(), 200_000);
        r.seek(0).unwrap();
        let mut rng = Rng::from_seed(9);
        let mut got = Vec::new();
        while r.read(&mut got, rng.int_range(1, 90_000) as usize).unwrap() > 0 {}
        assert!(got
            .iter()
            .zip(&whole)
            .all(|(a, b)| a.0.to_bits() == b.0.to_bits() && a.1.to_bits() == b.1.to_bits()));
        assert_eq!(got.len(), whole.len());
        r.seek(123_456).unwrap();
        let mut tail = Vec::new();
        r.read(&mut tail, 10).unwrap();
        assert_eq!(tail, whole[123_456..123_466].to_vec());
        r.seek(200_000).unwrap();
        assert_eq!(r.read(&mut tail, 10).unwrap(), 0);
        assert!(r.seek(200_001).is_err());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn size_field_wrapped_above_4_gib_uses_file_length() {
        let d = tmpdir("big");
        let p = d.join("a.wav");
        let mut w = IqWriter::create(&p, &spec(SampleFormat::F32), BTreeMap::new()).unwrap();
        w.write(&frames(10, 6)).unwrap();
        w.finish().unwrap();
        // Make the file sparse-large: 4.5 GB of data, header still says 80 bytes.
        let f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
        let len = 252 + 4_500_000_000u64;
        f.set_len(len).unwrap();
        drop(f);
        let r = IqReader::open(&p).unwrap();
        assert_eq!(r.meta().frames, 4_500_000_000 / 8);
        assert!(r.meta().warnings.iter().any(|w| w.contains("wrapped")));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn xattr_dump_is_parsed() {
        let t = "# file: x.wav\nuser.encoding=\"f32le\"\nuser.starting offset=\"1234\"\nuser.unixstarttime=\"1795910400.250000000\"\nuser.bad=5\nuser.description=\"say \\\"hi\\\"\"\nsecurity.x=\"1\"\n\n";
        let (m, w) = parse_xattr(t);
        assert_eq!(m["encoding"], "f32le");
        assert_eq!(m["starting offset"], "1234");
        assert_eq!(m["unixstarttime"], "1795910400.250000000");
        assert_eq!(m["description"], "say \"hi\"");
        assert_eq!(m["bad"], "5");
        assert!(!m.contains_key("x"));
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn priorities_and_mismatch_warnings() {
        let d = tmpdir("prio");
        let p = d.join("20261128T000005Z_7048000_linear.wav");
        let mut w = IqWriter::create(&p, &spec(SampleFormat::F32), BTreeMap::new()).unwrap();
        w.write(&frames(10, 7)).unwrap();
        w.finish().unwrap();
        // No xattr: the name (00:00:05) beats auxi (00:00:00): differs by 5 s -> warning.
        let r = IqReader::open(&p).unwrap();
        assert_eq!(r.meta().start_unix, Some(1_795_824_005.0));
        assert!(r
            .meta()
            .warnings
            .iter()
            .any(|w| w.contains("start time differs")));
        // xattr wins over both; frequency from xattr.
        std::fs::write(
            format!("{}.xattr", p.display()),
            "user.unixstarttime=\"1795824000.500000000\"\nuser.frequency=\"7048000.500\"\nuser.samprate=\"96000\"\n",
        )
        .unwrap();
        let r = IqReader::open(&p).unwrap();
        let m = r.meta();
        assert_eq!(m.start_unix, Some(1_795_824_000.5));
        assert_eq!(m.center_hz, Some(7_048_000.5));
        assert_eq!(m.name_center_hz, Some(7_048_000.0));
        assert_eq!(m.auxi_center_hz, Some(7_048_000.0));
        assert!(m.warnings.iter().any(|w| w.contains("sample rate")));
        assert!(!m.warnings.iter().any(|w| w.contains("centre frequency")));
        // A frequency 5 Hz away is reported.
        std::fs::write(
            format!("{}.xattr", p.display()),
            "user.frequency=\"7048005.000\"\n",
        )
        .unwrap();
        let r = IqReader::open(&p).unwrap();
        assert_eq!(r.meta().center_hz, Some(7_048_005.0));
        assert!(r
            .meta()
            .warnings
            .iter()
            .any(|w| w.contains("centre frequency differs")));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn xattr_values_written_by_the_writer_are_read_back() {
        let d = tmpdir("xw");
        let p = d.join("a.wav");
        let mut x = BTreeMap::new();
        x.insert("starting offset".to_string(), "42".to_string());
        x.insert("filter".to_string(), "-49000,+49000".to_string());
        let mut w = IqWriter::create(&p, &spec(SampleFormat::F32), x).unwrap();
        w.write(&frames(4, 8)).unwrap();
        w.finish().unwrap();
        let r = IqReader::open(&p).unwrap();
        assert_eq!(r.meta().xattr["starting offset"], "42");
        assert_eq!(r.meta().xattr["filter"], "-49000,+49000");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn file_names() {
        let jt = parse_file_name("20261128T000000Z_7048000_linear.wav");
        assert_eq!(jt.center_hz, Some(7_048_000.0));
        assert_eq!(jt.start_unix, Some(1_795_824_000.0));
        // prefix, collision digit, .tmp
        let jt = parse_file_name("/data/x/run-1/20261128T010203Z_14048000_linear1.wav.tmp");
        assert_eq!(jt.center_hz, Some(14_048_000.0));
        assert_eq!(jt.start_unix, Some(1_795_824_000.0 + 3723.0));
        let pl = parse_file_name("7048k2026-11-28T00:00:01.5Z.wav");
        assert_eq!(pl.center_hz, None);
        assert_eq!(pl.start_unix, Some(1_795_824_001.5));
        let pl = parse_file_name("pre-7048k2026-11-28T00:00:01.5Z2.wav.tmp");
        assert_eq!(pl.start_unix, Some(1_795_824_001.5));
        for bad in [
            "recording.wav",
            "20261128T000000Z_7048000.wav",
            "x_linear.wav",
            "20261328T000000Z_7048000_linear.wav",
            "",
        ] {
            assert_eq!(parse_file_name(bad), NameInfo::default(), "{bad}");
        }
    }
}
