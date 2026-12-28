//! What the program and the page show about an IQ file they have opened (T43.2): the metadata of the header, the checks
//! that decide whether the file can be shown and decoded, and the texts of the numbers. Both editions use this module (the
//! page through `cw-web`), so the values of the two panels are the same strings; the labels, the remarks and the refusals
//! are translated by the editions from the codes given here.

use crate::ddc::check_decoding_rate;
use crate::iqfile::{IqMeta, IqNote, IqReader, SampleFormat, Source, MAX_NOTES, MAX_XATTR_BYTES};
use cw_core::limits::AUDIO_SAMPLE_RATES;
use cw_engine::utc::utc_iso;
use serde::Serialize;
use std::io::{Read, Seek, SeekFrom};

/// Lowest sample rate of a file that can be shown (the limit of [`crate::spectrum::WideSpectrum`]), Hz.
pub const VIEW_RATE_MIN: u32 = 1000;
/// Highest sample rate of a file that can be shown, Hz. Decoding takes less ([`check_decoding_rate`]).
pub const VIEW_RATE_MAX: u32 = 2_000_000;
/// How much of the start of a file the page reads to find out what the file is, bytes (`File.slice(0, HEADER_PROBE_BYTES)`):
/// the reader refuses a chunk of more than 1 MiB before the data, but it skips the other chunks by seeking, so a header
/// with chunks that add up to more than this is not seen whole by the page: the answer is then [`Probe::HeaderTooLong`]
/// (the program reads the whole file and takes such a header).
pub const HEADER_PROBE_BYTES: u64 = 1 << 20;
/// How much of a file the page works on at most, bytes (the limit measured in T43.1e: 256 MiB, which is 7.7 minutes of a
/// 24-bit file at 96 kHz). The program reads the whole file.
pub const PAGE_FRAGMENT_MAX_BYTES: u64 = 256 << 20;
/// Highest sample rate of a two-channel file that is still taken for audio, Hz (audio is not recorded faster).
pub const MAX_AUDIO_RATE: u32 = 48_000;
/// Lowest centre frequency that may be typed, kHz.
pub const CENTER_MIN_KHZ: f64 = 1.0;
/// Highest centre frequency that may be typed, kHz (6 GHz, the top of the SDR receivers).
pub const CENTER_MAX_KHZ: f64 = 6_000_000.0;
/// A typed frequency without a unit above this is asked about (HF ends at 30 MHz), kHz, unless it is in an amateur band.
pub const CENTER_HF_MAX_KHZ: f64 = 30_000.0;
/// A whole number typed without a unit that is at least this (kHz) and not in an amateur band is asked about: Hz meant?
pub const CENTER_MAYBE_HZ_KHZ: f64 = 100_000.0;
/// A typed frequency without a unit and with a decimal mark below this is asked about (MHz meant?), kHz.
pub const CENTER_MAYBE_MHZ_KHZ: f64 = 100.0;
/// Start times outside this range of Unix seconds are shown as unknown (the same range `iq skimmer-wav` accepts).
const START_MAX_S: f64 = 1e11;

/// Why a two-channel WAV file is taken for an IQ recording, or `None` for a plain audio file (T43.1d). A file is taken for
/// IQ when its sample rate is above 48 kHz (audio is not recorded faster), or it has a mark a recorder leaves: a
/// `<file>.xattr` dump next to it, or a file name of the form `YYYYMMDDTHHMMSSZ_<Hz>_<demod>.wav`. An `auxi` chunk alone is
/// not enough (HDSDR writes one in audio recordings too), and a stereo audio file is not taken for IQ for its channels alone:
/// it has always been decoded as its left channel.
pub fn iq_marks(meta: &IqMeta) -> Option<&'static str> {
    if meta.sample_rate > MAX_AUDIO_RATE {
        Some("a sample rate above 48 kHz")
    } else if !meta.xattr.is_empty() {
        Some("a `.xattr` file next to it")
    } else if meta.name_center_hz.is_some() {
        Some("a file name with the time and the centre frequency (`YYYYMMDDTHHMMSSZ_<Hz>_<mode>.wav`)")
    } else {
        None
    }
}

/// Whether the program and the page open a file with this header as an IQ recording (and not as audio): it has the marks of
/// [`iq_marks`], or it is a 24-bit stereo file (a 24-bit file is nearly always an IQ recording; the audio readers do take it, so "Open as audio" is offered, T55.2).
pub fn opens_as_iq(meta: &IqMeta) -> bool {
    iq_marks(meta).is_some() || meta.format == SampleFormat::S24
}

/// Why an IQ file is not opened. The editions translate it by its `code`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Refusal {
    /// The sample rate is outside [`VIEW_RATE_MIN`]..=[`VIEW_RATE_MAX`].
    RateRange {
        /// The sample rate of the file, Hz.
        rate: u32,
    },
    /// The file has no complete frame.
    NoFrames,
}

/// The part of a file the page works on when the file is larger than its limit (T43.1e): from the start.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fragment {
    /// First frame.
    pub start_frame: u64,
    /// Frames in the piece.
    pub frames: u64,
    /// Bytes of those frames.
    pub bytes: u64,
    /// Seconds of those frames.
    pub duration_s: f64,
    /// `bytes` as text (`256 MiB`).
    pub bytes_text: String,
    /// `duration_s` as text (`0:07:46`).
    pub duration_text: String,
}

/// One value inside a remark (the translated template has a `{}` for each).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum NoteArg {
    /// A number with its unit as text (`36 h`, `7 MHz`): the edition gives it the decimal mark of the language.
    N(String),
    /// A text taken from the file (an attribute line): shown as it is.
    T(String),
    /// The key of a translated text (`iq_src_name`).
    K(String),
}

/// A remark about the file, ready to translate: the template is the text of the edition under `key`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NoteView {
    /// Key of the template (`iq_note_trailing`).
    pub key: String,
    /// The values for its `{}`, in order.
    pub args: Vec<NoteArg>,
}

fn src_key(s: Source) -> NoteArg {
    NoteArg::K(
        match s {
            Source::Attributes => "iq_src_xattr",
            Source::FileName => "iq_src_name",
            Source::Header => "iq_src_header",
        }
        .to_string(),
    )
}

fn note_view(n: &IqNote) -> NoteView {
    let (key, args) = match n {
        IqNote::DataSizeWrapped => ("iq_note_wrapped", vec![]),
        IqNote::TrailingBytes(b) => ("iq_note_trailing", vec![NoteArg::N(b.to_string())]),
        IqNote::XattrUnquoted(k) => ("iq_note_unquoted", vec![NoteArg::T(k.clone())]),
        IqNote::XattrLine(l) => ("iq_note_line", vec![NoteArg::T(l.clone())]),
        IqNote::RateDiffers { header, attrs } => (
            "iq_note_rate",
            vec![
                NoteArg::N(rate_text(*header)),
                NoteArg::N(rate_text(*attrs)),
            ],
        ),
        IqNote::StartDiffers { seconds, a, b } => (
            "iq_note_start",
            vec![NoteArg::N(span_text(*seconds)), src_key(*a), src_key(*b)],
        ),
        IqNote::CenterDiffers { hz, a, b } => (
            "iq_note_center",
            vec![NoteArg::N(hz_span_text(*hz)), src_key(*a), src_key(*b)],
        ),
    };
    NoteView {
        key: key.to_string(),
        args,
    }
}

/// The remarks of the editions: the file's own (at most [`MAX_NOTES`]) and a last one that counts those that were left out.
fn note_views(notes: &[IqNote], more: usize) -> Vec<NoteView> {
    let mut v: Vec<NoteView> = notes.iter().take(MAX_NOTES).map(note_view).collect();
    let left_out = more + notes.len().saturating_sub(MAX_NOTES);
    if left_out > 0 {
        v.push(NoteView {
            key: "iq_note_more".to_string(),
            args: vec![NoteArg::N(left_out.to_string())],
        });
    }
    v
}

/// Why decoding is not possible at the sample rate of a file (the band can still be shown).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DecodeState {
    /// The rate is one the decoder takes.
    Ok,
    /// Below 16 kHz (a KiwiSDR gives 12 kHz).
    TooLow,
    /// Not a multiple of 4000 Hz, or above 384 kHz.
    Other,
}

/// What is shown about an opened IQ file. The `*_text` fields are the texts of the panel (the same in both editions; a
/// decimal point in them is the edition's to turn into the mark of the language).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct IqFileInfo {
    /// File name without the folder.
    pub name: String,
    /// Size of the file, bytes.
    pub size_bytes: u64,
    /// Frames per second.
    pub sample_rate: u32,
    /// Complete frames.
    pub frames: u64,
    /// Length of the recording, seconds.
    pub duration_s: f64,
    /// Centre frequency from the file (the attributes, the `auxi` chunk or the name), Hz; `None` when the file has none.
    pub center_hz: Option<f64>,
    /// UTC start of the first frame from the file, Unix seconds; `None` when unknown.
    pub start_unix: Option<f64>,
    /// The sample rate can be decoded ([`check_decoding_rate`]); the file can be shown also when it cannot.
    pub decodable: bool,
    /// Why not, when not.
    pub decode: DecodeState,
    /// The reader's remarks about the file (a header not finalised, times that disagree, ...), ready to translate.
    pub notes: Vec<NoteView>,
    /// The part of the file the page works on, when the file is larger than the limit given to [`describe`].
    pub fragment: Option<Fragment>,
    /// `173 MiB`.
    pub size_text: String,
    /// `0:05:00` or `1:23:45`.
    pub duration_text: String,
    /// `96 kHz`.
    pub rate_text: String,
    /// `24-bit PCM`, `16-bit PCM` or `32-bit float`.
    pub format_text: String,
    /// `7048 kHz (40 m)` (`14025.3 kHz (20 m)`; no band name outside the amateur bands), or `None`.
    pub center_text: Option<String>,
    /// `± 48 kHz → 7000–7096 kHz`: what the band covers, or `None` without a centre frequency.
    pub band_text: Option<String>,
    /// Where the centre frequency came from.
    pub center_source: Option<Source>,
    /// `2026-11-28 12:00:00 UTC – 12:37:16 UTC`, or `None`.
    pub start_text: Option<String>,
    /// Where the start time came from.
    pub start_source: Option<Source>,
    /// The panel offers "Open as audio": the audio readers can read the file ([`can_open_as_audio`]) and it is not an IQ
    /// recording beyond doubt ([`obviously_iq`]).
    pub audio_offer: bool,
    /// Why the file is shown as an IQ recording ([`IqWhy`]); `None` when [`describe`] is called on its own.
    pub why: Option<IqWhy>,
}

/// Why a file is opened as an IQ recording (one line of the panel says it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IqWhy {
    /// 24-bit stereo: the audio readers do not take it, it has no other use.
    Bits24,
    /// A sample rate above 48 kHz (audio is not recorded faster).
    Rate,
    /// A recorder left its marks: a `.xattr` dump or its file name.
    Marks,
    /// The person asked ("Open as IQ").
    Chosen,
}

/// Why the file the IQ reader took is shown as IQ ([`opens_as_iq`]), or [`IqWhy::Chosen`] when it is not one by itself.
pub fn iq_why(meta: &IqMeta) -> IqWhy {
    if meta.format == SampleFormat::S24 {
        IqWhy::Bits24
    } else if meta.sample_rate > MAX_AUDIO_RATE {
        IqWhy::Rate
    } else if iq_marks(meta).is_some() {
        IqWhy::Marks
    } else {
        IqWhy::Chosen
    }
}

/// Why a file that is neither an IQ recording nor readable audio cannot be opened: the reason the editions say, translated, in
/// the message about the file (the raw text of the reader goes only in brackets when none of these fits).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum WavProblem {
    /// The file has no bytes.
    Empty,
    /// It does not start as a WAV file (`RIFF` ... `WAVE`).
    NotWav,
    /// The header promises more bytes than the file has.
    Truncated,
    /// The samples are not 16-bit or 24-bit integers or 32-bit floats (8-bit, compressed).
    UnsupportedFormat,
    /// The `data` chunk holds no sample (a header alone, or a file that stops at it).
    NoAudio,
}

/// How many bytes of the start of a file [`wav_problem`] needs (it walks the chunks of the header; a header longer than this is
/// not judged).
pub const WAV_PROBLEM_BYTES: usize = 64 << 10;

/// Why a WAV file does not open as audio, judged by its first bytes (`head`, at most [`WAV_PROBLEM_BYTES`] of them) and its
/// size `len`; `None` when nothing is wrong that way (the raw error of the reader is then the only thing to say). The same
/// answer in both editions, so that the page and the program say the same words about the same file.
pub fn wav_problem(head: &[u8], len: u64) -> Option<WavProblem> {
    if len == 0 {
        return Some(WavProblem::Empty);
    }
    let u16_at = |at: usize| {
        head.get(at..at + 2)
            .map(|b| u64::from(u16::from_le_bytes([b[0], b[1]])))
    };
    let u32_at = |at: usize| {
        head.get(at..at + 4)
            .map(|b| u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
    };
    if head.len() < 12 {
        // a file cut inside the first twelve bytes: a start of `RIFF` is a cut file, anything else is not a WAV file
        let riff = b"RIFF";
        return Some(if riff.starts_with(head) || head.starts_with(riff) {
            WavProblem::Truncated
        } else {
            WavProblem::NotWav
        });
    }
    if &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return Some(WavProblem::NotWav);
    }
    // a RIFF size of 0 or `0xFFFFFFFF` is a writer that could not go back and fix it: the file goes on to its end (the same rule
    // as the audio readers, T55.3)
    let riff_size = u32_at(4).unwrap_or(0);
    let riff_open = riff_size == 0 || riff_size == u64::from(u32::MAX);
    let riff_end = if riff_open { len } else { riff_size + 8 };
    // the chunks of the header; a read past the bytes given (`None`) is a header cut short when these are the whole file
    let walk = || -> Option<Option<WavProblem>> {
        let mut pos = 12u64;
        while pos + 8 <= head.len() as u64 {
            let at = pos as usize;
            let size = u32_at(at + 4)?;
            let begin = pos + 8;
            match &head[at..at + 4] {
                b"fmt " if size >= 16 => {
                    let b = begin as usize;
                    let mut code = u16_at(b)?;
                    let bits = u16_at(b + 14)?;
                    // WAVE_FORMAT_EXTENSIBLE: the format is the first two bytes of the sub-format GUID
                    if code == 0xFFFE && size >= 40 && b + 40 <= head.len() {
                        code = u16_at(b + 24)?;
                    }
                    if !((code == 1 && (bits == 16 || bits == 24)) || (code == 3 && bits == 32)) {
                        return Some(Some(WavProblem::UnsupportedFormat));
                    }
                }
                b"data" => {
                    // after an open RIFF size a `data` size of `0xFFFFFFFF` or 0 runs to the end of the file
                    let open = riff_open && (size == u64::from(u32::MAX) || size == 0);
                    return Some(if open {
                        (len <= begin).then_some(WavProblem::NoAudio)
                    } else if begin + size > len || riff_end > len {
                        Some(WavProblem::Truncated)
                    } else {
                        (size == 0).then_some(WavProblem::NoAudio)
                    });
                }
                _ => {}
            }
            pos = begin + size + (size & 1);
            if pos > len {
                return Some(Some(WavProblem::Truncated));
            }
        }
        Some((riff_end > len).then_some(WavProblem::Truncated))
    };
    walk().unwrap_or_else(|| (head.len() as u64 >= len).then_some(WavProblem::Truncated))
}

/// Whether the audio readers take the header chunks of a WAV file whose first bytes are `head`, as the program's `hound` (3.5.1)
/// reads them, which is the stricter of the two readers (the page's `web/wav.js` takes more): the chunks before `fmt ` have no
/// pad byte (a chunk of odd size breaks the walk) and a `fact` chunk is 4 bytes; the `fmt ` chunk is 16 or 18 bytes, or 40 with
/// a plain PCM code (`cbSize` of any value: the layout `pcmrecord` writes) or with the code `WAVE_FORMAT_EXTENSIBLE`
/// (`cbSize` 22 and the PCM or the float sub-format), and a float with 18 bytes has `cbSize` 0 (a float with 40 bytes is refused).
pub fn audio_layout_ok(head: &[u8]) -> bool {
    const GUID_TAIL: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71];
    let u16_at = |at: usize| {
        head.get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let mut pos = 12usize;
    while pos + 8 <= head.len() {
        let size = head[pos + 4..pos + 8]
            .try_into()
            .map(u32::from_le_bytes)
            .map_or(0, |n| n as usize);
        let begin = pos + 8;
        match &head[pos..pos + 4] {
            b"fmt " => {
                let Some(tag) = u16_at(begin) else {
                    return false;
                };
                return match (tag, size) {
                    (1, 16 | 18 | 40) | (3, 16) => true,
                    (3, 18) => u16_at(begin + 16) == Some(0),
                    (0xFFFE, 40) => {
                        u16_at(begin + 16) == Some(22)
                            && matches!(u16_at(begin + 24), Some(1 | 3))
                            && head.get(begin + 26..begin + 40) == Some(&GUID_TAIL[..])
                    }
                    _ => false,
                };
            }
            b"data" => return false,
            b"fact" if size != 4 => return false,
            b"fact" => {}
            _ if size % 2 == 1 => return false,
            _ => {}
        }
        pos = begin.saturating_add(size);
    }
    false
}

/// How a file is to be opened: as the marks of the file say, or as an IQ recording whatever its marks (the person asked).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    /// IQ when [`opens_as_iq`], else audio.
    Auto,
    /// IQ whenever the IQ reader takes the file (two channels): "Open as IQ".
    AsIq,
}

/// The answer of [`probe_reader`]: what to do with a file the person chose.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Probe {
    /// An IQ recording to open: show its panel.
    Iq {
        /// What the panel shows.
        info: Box<IqFileInfo>,
    },
    /// An IQ recording that is refused, with the reason.
    Refused {
        /// Why.
        refusal: Refusal,
    },
    /// The header goes on past the part of the file that was read ([`HEADER_PROBE_BYTES`]): the page cannot tell what the
    /// file is.
    HeaderTooLong,
    /// Not an IQ recording (or a header the IQ reader does not take): the audio path judges it.
    Audio {
        /// What is wrong with the file as a WAV file, if the first bytes say ([`wav_problem`]); the audio path uses it only
        /// when it cannot read the file.
        #[serde(skip_serializing_if = "Option::is_none")]
        problem: Option<WavProblem>,
        /// The file has two channels and plays as audio (its left channel) but can also be opened as IQ ("Open as IQ").
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        iq_offer: bool,
    },
}

impl Probe {
    /// Audio with nothing to say about it.
    pub const PLAIN_AUDIO: Probe = Probe::Audio {
        problem: None,
        iq_offer: false,
    };
}

/// A number with at most `decimals` decimals and no trailing zeros (`48`, `44.1`, `14025.3`).
fn trimmed(x: f64, decimals: usize) -> String {
    let s = format!("{x:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// `173 MiB`, `1.2 GiB`, `512 B` (binary units, one decimal when it is not zero).
pub fn size_text(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KIB {
        format!("{bytes} B")
    } else if b < KIB * KIB {
        format!("{} KiB", trimmed(b / KIB, 1))
    } else if b < KIB * KIB * KIB {
        format!("{} MiB", trimmed(b / (KIB * KIB), 1))
    } else {
        format!("{} GiB", trimmed(b / (KIB * KIB * KIB), 1))
    }
}

/// `0:05:00` or `1:23:45` (hours, minutes, seconds) of a length in seconds, rounded down to the whole second.
pub fn duration_text(seconds: f64) -> String {
    let s = if seconds.is_finite() && seconds > 0.0 {
        seconds as u64
    } else {
        0
    };
    format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

/// A difference of times in the unit a person would say it in: `12 s`, `20 min`, `6 h 5 min`, `36 h`, `3 d` (the sign is dropped).
pub fn span_text(seconds: f64) -> String {
    let s = if seconds.is_finite() {
        seconds.abs()
    } else {
        0.0
    };
    if s < 60.0 {
        format!("{} s", trimmed(s, 1))
    } else if s < 3600.0 {
        format!("{} min", trimmed(s / 60.0, 1))
    } else if s < 172_800.0 {
        // whole hours and the minutes that are left (`6 h 5 min`), not a fraction of an hour
        let total_min = (s / 60.0).round() as u64;
        match total_min % 60 {
            0 => format!("{} h", total_min / 60),
            m => format!("{} h {m} min", total_min / 60),
        }
    } else {
        format!("{} d", trimmed(s / 86_400.0, 1))
    }
}

/// A difference of frequencies in the unit a person would say it in: `0.5 Hz`, `30 kHz`, `7 MHz` (the sign is dropped).
pub fn hz_span_text(hz: f64) -> String {
    let h = if hz.is_finite() { hz.abs() } else { 0.0 };
    if h < 1000.0 {
        format!("{} Hz", trimmed(h, 1))
    } else if h < 1e6 {
        format!("{} kHz", trimmed(h / 1e3, 2))
    } else {
        format!("{} MHz", trimmed(h / 1e6, 3))
    }
}

/// `96 kHz`, `44.1 kHz`, `2000 kHz`.
pub fn rate_text(rate: u32) -> String {
    format!("{} kHz", trimmed(f64::from(rate) / 1000.0, 3))
}

/// `7048 kHz`, `14025.3 kHz`: a frequency in Hz in kHz with up to 3 decimals.
pub fn khz_text(hz: f64) -> String {
    format!("{} kHz", trimmed(hz / 1000.0, 3))
}

/// The amateur bands from 2200 m to 23 cm: the name and the edges, Hz.
const BANDS: [(&str, f64, f64); 17] = [
    ("2200 m", 135.7e3, 137.8e3),
    ("630 m", 472.0e3, 479.0e3),
    ("160 m", 1.8e6, 2.0e6),
    ("80 m", 3.5e6, 4.0e6),
    ("60 m", 5.25e6, 5.45e6),
    ("40 m", 7.0e6, 7.3e6),
    ("30 m", 10.1e6, 10.15e6),
    ("20 m", 14.0e6, 14.35e6),
    ("17 m", 18.068e6, 18.168e6),
    ("15 m", 21.0e6, 21.45e6),
    ("12 m", 24.89e6, 24.99e6),
    ("10 m", 28.0e6, 29.7e6),
    ("6 m", 50.0e6, 54.0e6),
    ("4 m", 70.0e6, 70.5e6),
    ("2 m", 144.0e6, 148.0e6),
    ("70 cm", 430.0e6, 440.0e6),
    ("23 cm", 1240.0e6, 1300.0e6),
];

/// The amateur band a frequency is in, with its edges in Hz.
fn band_of(hz: f64) -> Option<&'static (&'static str, f64, f64)> {
    BANDS.iter().find(|(_, lo, hi)| (*lo..=*hi).contains(&hz))
}

/// The amateur band a frequency is in (`20 m`), or `None` outside the bands from 2200 m to 23 cm.
pub fn band_name(hz: f64) -> Option<&'static str> {
    band_of(hz).map(|b| b.0)
}

/// The edges (Hz) of the amateur band a frequency is in, or `None` outside the bands from 2200 m to 23 cm.
pub fn band_edges(hz: f64) -> Option<(f64, f64)> {
    band_of(hz).map(|b| (b.1, b.2))
}

/// `7048 kHz (40 m)`: a centre frequency with the band it is in, when it is in one.
pub fn center_text(hz: f64) -> String {
    match band_name(hz) {
        Some(b) => format!("{} ({b})", khz_text(hz)),
        None => khz_text(hz),
    }
}

/// `± 48 kHz → 7000–7096 kHz`: what a recording of `rate` frames per second centred on `hz` covers.
pub fn band_text(hz: f64, rate: u32) -> String {
    let half = f64::from(rate) / 2.0;
    let num = |x: f64| trimmed(x / 1000.0, 3);
    format!(
        "\u{b1} {} kHz \u{2192} {}\u{2013}{} kHz",
        num(half),
        num((hz - half).max(0.0)),
        num(hz + half)
    )
}

/// `= 14025 kHz (20 m) ± 48 kHz → 13977–14073 kHz`: how a typed centre frequency was read, for a recording of `rate`.
pub fn center_readout(hz: f64, rate: u32) -> String {
    format!("= {} {}", center_text(hz), band_text(hz, rate))
}

/// The line under the field of the frequency for a text that was read as `hz` with the question `hint`: [`center_readout`], but
/// for a number that may be MHz (`14,025`) only `= 14.025 kHz`, without the span of the band (it would start at 0 kHz): the
/// question comes first and the span is shown once it is answered.
pub fn center_line_for(hz: f64, rate: u32, hint: Option<CenterHint>) -> String {
    if hint == Some(CenterHint::MaybeMhz) {
        format!("= {}", center_text(hz))
    } else {
        center_readout(hz, rate)
    }
}

/// `2026-11-28 00:00:00 UTC` of Unix seconds, or `None` outside 0..1e11.
fn start_text(unix: f64) -> Option<String> {
    if !unix.is_finite() || !(0.0..START_MAX_S).contains(&unix) {
        return None;
    }
    let iso = utc_iso(unix as u64);
    Some(format!(
        "{} UTC",
        iso.trim_end_matches('Z').replace('T', " ")
    ))
}

/// `2026-11-28 12:00:00 UTC – 12:37:16 UTC` (the end has its date too when it is on another day), or `None`.
fn start_span_text(start: f64, duration_s: f64) -> Option<String> {
    let first = start_text(start)?;
    let Some(last) = start_text(start + duration_s) else {
        return Some(first);
    };
    // "2026-11-28 12:00:00 UTC": the date is the first ten characters
    let same_day = first.get(..10) == last.get(..10);
    let end = if same_day {
        last.get(11..).unwrap_or(&last)
    } else {
        &last
    };
    Some(format!("{first} \u{2013} {end}"))
}

fn format_text(format: SampleFormat) -> &'static str {
    match format {
        SampleFormat::S16 => "16-bit PCM",
        SampleFormat::S24 => "24-bit PCM",
        SampleFormat::F32 => "32-bit float",
    }
}

/// Something about a typed centre frequency that is allowed but worth a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CenterHint {
    /// No unit, a decimal mark and under 100 kHz: `7.048` is probably MHz.
    MaybeMhz,
    /// No unit, above 30 MHz and not in an amateur band (`50100` is 6 m, `144050` is 2 m: no question): is that kHz?
    Above30Mhz,
}

/// How a typed centre frequency was read ([`parse_center_input`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CenterInput {
    /// Nothing typed.
    Empty,
    /// Not a number (letters other than a unit, two decimal marks, ...).
    NotNumber,
    /// A number outside 1 kHz to 6 GHz.
    OutOfRange,
    /// A whole number without a unit that is 100000 or more and not in an amateur band when read as kHz (`3528000`, `14025000`):
    /// it is not taken, the person is asked whether Hz was meant.
    NeedsUnit {
        /// The number read as Hz, which is the frequency it would be if Hz was meant.
        hz: f64,
    },
    /// A frequency.
    Valid {
        /// Hz.
        hz: f64,
        /// A question about it, if any.
        hint: Option<CenterHint>,
    },
}

/// The characters taken off both ends of a typed text and used between the groups of digits (a space, a no-break space, a
/// narrow no-break space). The same list as `web/iq-info.js`; a byte order mark is not one of them (the page's `trim` and
/// the Rust one differ on it).
const SPACES: [char; 3] = [' ', '\u{a0}', '\u{202f}'];
const EDGE_SPACES: [char; 6] = [' ', '\u{a0}', '\u{202f}', '\t', '\n', '\r'];

/// Reads what the person typed for the centre frequency of a file that has none: a number in kHz, or with a unit (`MHz`,
/// `kHz`, `Hz`, any case), the comma or the point as the decimal mark, a space between groups of three digits (`14 025,3`).
pub fn parse_center_input(text: &str) -> CenterInput {
    let t = text.trim_matches(&EDGE_SPACES[..]);
    if t.is_empty() {
        return CenterInput::Empty;
    }
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',' || SPACES.contains(&c)))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let num = num.trim_matches(&EDGE_SPACES[..]);
    let unit = unit.trim_matches(&EDGE_SPACES[..]).to_ascii_lowercase();
    let factor = match unit.as_str() {
        "" | "khz" => 1.0,
        "mhz" => 1000.0,
        "hz" => 0.001,
        _ => return CenterInput::NotNumber,
    };
    let (int_part, frac_part) = match num.find(['.', ',']) {
        Some(i) => (&num[..i], Some(&num[i + 1..])),
        None => (num, None),
    };
    if frac_part.is_some_and(|f| !f.bytes().all(|b| b.is_ascii_digit())) {
        return CenterInput::NotNumber;
    }
    // the integer part: digits, or groups of three after a first group of one to three, separated by a space
    let groups: Vec<&str> = int_part.split(&SPACES[..]).collect();
    let plain = groups.len() == 1 && !groups[0].is_empty();
    let grouped = groups.len() > 1
        && (1..=3).contains(&groups[0].len())
        && groups.iter().skip(1).all(|g| g.len() == 3)
        && groups.iter().all(|g| g.bytes().all(|b| b.is_ascii_digit()));
    if !(plain && groups[0].bytes().all(|b| b.is_ascii_digit()) || grouped) {
        return CenterInput::NotNumber;
    }
    let digits: String = groups.concat();
    let value: f64 = format!("{digits}.{}", frac_part.unwrap_or("0"))
        .parse()
        .unwrap_or(f64::NAN);
    let khz = value * factor;
    let in_band = band_name(khz * 1000.0).is_some();
    // 3528000 or 14025000 without a unit: nobody types a frequency of gigahertz in kHz, it is Hz
    if unit.is_empty()
        && frac_part.is_none()
        && khz >= CENTER_MAYBE_HZ_KHZ
        && !in_band
        && khz / 1000.0 <= CENTER_MAX_KHZ
    {
        return CenterInput::NeedsUnit { hz: khz };
    }
    if !khz.is_finite() || !(CENTER_MIN_KHZ..=CENTER_MAX_KHZ).contains(&khz) {
        return CenterInput::OutOfRange;
    }
    let hint = if unit.is_empty() && frac_part.is_some() && khz < CENTER_MAYBE_MHZ_KHZ {
        Some(CenterHint::MaybeMhz)
    } else if unit.is_empty() && khz > CENTER_HF_MAX_KHZ && !in_band {
        Some(CenterHint::Above30Mhz)
    } else {
        None
    };
    CenterInput::Valid {
        hz: khz * 1000.0,
        hint,
    }
}

/// What Enter in the field of the centre frequency makes of the typed text: the number of kHz it was read as, with a point
/// (`7,048 MHz` -> `7048`), or `None` when the text stays as it is. A text is rewritten only when the number read back
/// gives the same frequency with the same question: `430 MHz` or `100 MHz` as `430000` / `100000` would be asked about as Hz.
pub fn confirm_center_text(text: &str) -> Option<String> {
    let CenterInput::Valid { hz, hint } = parse_center_input(text) else {
        return None;
    };
    let plain = khz_text(hz).trim_end_matches(" kHz").to_string();
    match parse_center_input(&plain) {
        CenterInput::Valid {
            hz: h2,
            hint: hint2,
        } if (h2 - hz).abs() < 1e-6 && hint2 == hint => Some(plain),
        _ => None,
    }
}

/// Whether the typed text carries a unit of its own (`7 MHz`, `14025 kHz`, `3528000 Hz`): then the `kHz` standing beside the field
/// does not apply to it. A letter after the number is enough (a text that is not a number is judged by [`parse_center_input`]).
pub fn center_has_unit(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_alphabetic())
}

/// Reads the centre frequency typed for a file that has none ([`parse_center_input`]): Hz, or `None` for anything that is
/// not a finite frequency in [`CENTER_MIN_KHZ`]..=[`CENTER_MAX_KHZ`].
pub fn parse_center_khz(text: &str) -> Option<f64> {
    match parse_center_input(text) {
        CenterInput::Valid { hz, .. } => Some(hz),
        _ => None,
    }
}

/// Describes a file by its header. `size_bytes` is the size of the file, `name` its name without the folder; `fragment_limit`
/// is the most bytes the edition works on (`None` for the program, which reads the whole file; the page gives
/// [`PAGE_FRAGMENT_MAX_BYTES`]). A file that cannot be shown is a [`Refusal`].
pub fn describe(
    meta: &IqMeta,
    size_bytes: u64,
    name: &str,
    fragment_limit: Option<u64>,
) -> Result<IqFileInfo, Refusal> {
    if !(VIEW_RATE_MIN..=VIEW_RATE_MAX).contains(&meta.sample_rate) {
        return Err(Refusal::RateRange {
            rate: meta.sample_rate,
        });
    }
    if meta.frames == 0 {
        return Err(Refusal::NoFrames);
    }
    let rate = f64::from(meta.sample_rate);
    let frame = meta.format.frame_bytes() as u64;
    let fragment = fragment_limit.and_then(|limit| {
        let max_frames = limit / frame;
        (meta.frames > max_frames).then(|| {
            let duration_s = max_frames as f64 / rate;
            Fragment {
                start_frame: 0,
                frames: max_frames,
                bytes: max_frames * frame,
                duration_s,
                bytes_text: size_text(max_frames * frame),
                duration_text: duration_text(duration_s),
            }
        })
    });
    let duration_s = meta.frames as f64 / rate;
    let center = meta
        .center_hz
        .filter(|c| c.is_finite() && *c > 0.0 && *c <= CENTER_MAX_KHZ * 1000.0);
    let start = meta.start_unix.filter(|s| start_text(*s).is_some());
    let decode = if check_decoding_rate(meta.sample_rate).is_ok() {
        DecodeState::Ok
    } else if meta.sample_rate < 16_000 {
        DecodeState::TooLow
    } else {
        DecodeState::Other
    };
    Ok(IqFileInfo {
        name: name.to_string(),
        size_bytes,
        sample_rate: meta.sample_rate,
        frames: meta.frames,
        duration_s,
        center_hz: center,
        start_unix: start,
        decodable: decode == DecodeState::Ok,
        decode,
        notes: note_views(&meta.notes, meta.notes_more),
        fragment,
        size_text: size_text(size_bytes),
        duration_text: duration_text(duration_s),
        rate_text: rate_text(meta.sample_rate),
        format_text: format_text(meta.format).to_string(),
        center_text: center.map(center_text),
        band_text: center.map(|c| band_text(c, meta.sample_rate)),
        center_source: center.and(meta.center_source),
        start_text: start.and_then(|s| start_span_text(s, duration_s)),
        start_source: start.and(meta.start_source),
        audio_offer: can_open_as_audio(meta) && !obviously_iq(meta),
        why: None,
    })
}

/// Whether a file the IQ reader took can be opened as audio (its left channel) by the audio readers: 16-bit or 24-bit integer or
/// 32-bit float samples, a sample rate of their list ([`AUDIO_SAMPLE_RATES`]), and a header that is final and
/// without remarks about the data (no size of 0 or `0xFFFFFFFF` or larger than the file, no wrapped size, no bytes after the
/// last frame): the audio readers refuse such a file or read it differently. [`audio_layout_ok`] checks the chunks.
pub fn can_open_as_audio(meta: &IqMeta) -> bool {
    matches!(
        meta.format,
        SampleFormat::S16 | SampleFormat::S24 | SampleFormat::F32
    ) && AUDIO_SAMPLE_RATES.contains(&meta.sample_rate)
        && !meta.unfinalized
        && !meta
            .notes
            .iter()
            .any(|n| matches!(n, IqNote::DataSizeWrapped | IqNote::TrailingBytes(_)))
}

/// Whether a file the IQ reader took can be opened as an IQ recording by choice ("Open as IQ"): it has frames and a sample rate
/// that can be shown. Every file with two channels the reader takes does, so the offer is made for audio files with two channels.
pub fn can_open_as_iq(meta: &IqMeta) -> bool {
    meta.frames > 0 && (VIEW_RATE_MIN..=VIEW_RATE_MAX).contains(&meta.sample_rate)
}

/// The file is an IQ recording beyond doubt: a recorder left its marks (a `.xattr` dump or its file name). The panel does not offer
/// "Open as audio" for such a file (it can still be asked for: [`can_open_as_audio`]). A sample rate above 48 kHz or an `auxi`
/// chunk alone are not beyond doubt (HDSDR writes `auxi` in audio, and a 96 kHz stereo file may be a recording of a sound card).
pub fn obviously_iq(meta: &IqMeta) -> bool {
    !meta.xattr.is_empty() || meta.name_center_hz.is_some()
}

/// What to do with a file whose header the reader has taken: open it as IQ, refuse it, or leave it to the audio path.
pub fn probe_meta(
    meta: &IqMeta,
    size_bytes: u64,
    name: &str,
    fragment_limit: Option<u64>,
) -> Probe {
    probe_meta_as(meta, size_bytes, name, fragment_limit, OpenMode::Auto)
}

/// [`probe_meta`] with the way the person asked to open the file.
pub fn probe_meta_as(
    meta: &IqMeta,
    size_bytes: u64,
    name: &str,
    fragment_limit: Option<u64>,
    mode: OpenMode,
) -> Probe {
    if mode == OpenMode::Auto && !opens_as_iq(meta) {
        return Probe::Audio {
            problem: None,
            iq_offer: can_open_as_iq(meta),
        };
    }
    match describe(meta, size_bytes, name, fragment_limit) {
        Ok(mut info) => {
            info.why = Some(iq_why(meta));
            Probe::Iq {
                info: Box::new(info),
            }
        }
        Err(refusal) => Probe::Refused { refusal },
    }
}

/// Why the text of a `.xattr` dump is not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XattrProblem {
    /// More than [`MAX_XATTR_BYTES`].
    TooLarge,
    /// Not UTF-8 text.
    NotUtf8,
}

/// The text of a `.xattr` dump from its bytes (the first [`MAX_XATTR_BYTES`] + 1 of the file are enough to tell): the same
/// rule in both editions, a dump that is too large or not UTF-8 is not used at all and a remark says so.
pub fn xattr_text(bytes: &[u8]) -> Result<&str, XattrProblem> {
    if bytes.len() as u64 > MAX_XATTR_BYTES {
        return Err(XattrProblem::TooLarge);
    }
    std::str::from_utf8(bytes).map_err(|_| XattrProblem::NotUtf8)
}

/// A reader that notes when the header reader asked for bytes the caller did not give (a read at the end of the part, or a
/// seek past it).
struct Watched<R> {
    inner: R,
    available: u64,
    ran_out: bool,
}

impl<R: Read> Read for Watched<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n == 0 && !buf.is_empty() {
            self.ran_out = true;
        }
        Ok(n)
    }
}

impl<R: Seek> Seek for Watched<R> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let p = self.inner.seek(pos)?;
        if p > self.available {
            self.ran_out = true;
        }
        Ok(p)
    }
}

/// [`probe_meta`] for bytes the caller has: `reader` holds the first `available` bytes of the file (the page gives
/// [`HEADER_PROBE_BYTES`] of it, or all of a shorter file), `len` is the size of the whole file. `xattr` is the content of the
/// file's `.xattr` dump if there is one ([`xattr_text`] decides whether it is used; when it is not, a remark says so). A header
/// the IQ reader does not take is [`Probe::Audio`] (the audio path then says what is wrong with the file), except when the
/// reader was still looking for the data when the bytes given ran out: that is [`Probe::HeaderTooLong`].
pub fn probe_reader<R: Read + Seek>(
    reader: R,
    available: u64,
    len: u64,
    name: &str,
    xattr: Option<&[u8]>,
    fragment_limit: Option<u64>,
) -> Probe {
    probe_reader_as(
        reader,
        available,
        len,
        name,
        xattr,
        fragment_limit,
        OpenMode::Auto,
    )
}

/// [`probe_reader`] with the way the person asked to open the file ([`OpenMode`]).
pub fn probe_reader_as<R: Read + Seek>(
    reader: R,
    available: u64,
    len: u64,
    name: &str,
    xattr: Option<&[u8]>,
    fragment_limit: Option<u64>,
    mode: OpenMode,
) -> Probe {
    let (text, problem) = match xattr.map(xattr_text) {
        Some(Ok(t)) => (Some(t), None),
        Some(Err(p)) => (None, Some(p)),
        None => (None, None),
    };
    let mut watched = Watched {
        inner: reader,
        available,
        ran_out: false,
    };
    let read = IqReader::from_reader(&mut watched, len, name, text)
        .map(|r| probe_meta_as(r.meta(), len, name, fragment_limit, mode));
    // the first bytes of the file: what is wrong with it as a WAV file (for the audio path to use if it cannot read the file
    // either), and whether the audio readers take its `fmt ` chunk
    let head_of = |watched: &mut Watched<R>| {
        let mut head = Vec::new();
        let want = available.min(WAV_PROBLEM_BYTES as u64);
        if watched.inner.seek(SeekFrom::Start(0)).is_ok() {
            let _ = (&mut watched.inner).take(want).read_to_end(&mut head);
        }
        head
    };
    let probe = match read {
        Ok(Probe::Audio { iq_offer, .. }) => Probe::Audio {
            problem: wav_problem(&head_of(&mut watched), len),
            iq_offer,
        },
        Ok(Probe::Iq { mut info }) => {
            info.audio_offer = info.audio_offer && audio_layout_ok(&head_of(&mut watched));
            Probe::Iq { info }
        }
        Ok(p) => p,
        Err(_) if watched.ran_out && available < len => return Probe::HeaderTooLong,
        Err(_) => {
            return Probe::Audio {
                problem: wav_problem(&head_of(&mut watched), len),
                iq_offer: false,
            }
        }
    };
    match (probe, problem) {
        (Probe::Iq { mut info }, Some(p)) => {
            let key = match p {
                XattrProblem::TooLarge => "iq_note_xattr_large",
                XattrProblem::NotUtf8 => "iq_note_xattr_utf8",
            };
            info.notes.insert(
                0,
                NoteView {
                    key: key.to_string(),
                    args: vec![],
                },
            );
            Probe::Iq { info }
        }
        (probe, _) => probe,
    }
}

/// [`probe_reader`] for a file on disk (the program): the header and the `<file>.xattr` are read, the data are not.
pub fn probe_path(path: &std::path::Path) -> Probe {
    probe_path_as(path, OpenMode::Auto)
}

/// [`probe_path`] with the way the person asked to open the file ([`OpenMode`]).
pub fn probe_path_as(path: &std::path::Path, mode: OpenMode) -> Probe {
    let Ok(file) = std::fs::File::open(path) else {
        return Probe::PLAIN_AUDIO;
    };
    let Ok(size) = file.metadata().map(|m| m.len()) else {
        return Probe::PLAIN_AUDIO;
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut xattr_path = path.as_os_str().to_owned();
    xattr_path.push(".xattr");
    let xattr = std::fs::File::open(&xattr_path).ok().and_then(|f| {
        let mut bytes = Vec::new();
        f.take(MAX_XATTR_BYTES + 1).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    });
    probe_reader_as(
        std::io::BufReader::new(file),
        size,
        size,
        &name,
        xattr.as_deref(),
        None,
        mode,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iqfile::{header_bytes, IqHeader};
    use std::io::Cursor;

    fn file(
        rate: u32,
        format: SampleFormat,
        frames: u64,
        center: Option<f64>,
        start: Option<f64>,
    ) -> Vec<u8> {
        let spec = IqHeader {
            sample_rate: rate,
            format,
            center_hz: center,
            start_unix: start,
        };
        let mut v = header_bytes(&spec, Some(frames)).to_vec();
        v.extend(std::iter::repeat_n(
            0u8,
            frames as usize * format.frame_bytes(),
        ));
        v
    }

    fn probe(bytes: &[u8], name: &str, limit: Option<u64>) -> Probe {
        probe_reader(
            Cursor::new(bytes.to_vec()),
            bytes.len() as u64,
            bytes.len() as u64,
            name,
            None,
            limit,
        )
    }

    #[test]
    fn the_edges_are_of_the_band_the_frequency_is_in() {
        let (lo, hi) = band_edges(14_025_000.0).unwrap();
        assert!((lo - 14.0e6).abs() < 1e-3 && (hi - 14.35e6).abs() < 1e-3);
        assert!(band_edges(13_999_000.0).is_none());
    }

    #[test]
    fn texts_of_the_numbers() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1536), "1.5 KiB");
        assert_eq!(size_text(181_403_648), "173 MiB");
        assert_eq!(size_text(256 << 20), "256 MiB");
        assert_eq!(size_text(1200 << 20), "1.2 GiB");
        assert_eq!(size_text(3 << 30), "3 GiB");
        assert_eq!(duration_text(300.0), "0:05:00");
        assert_eq!(duration_text(2236.0), "0:37:16");
        assert_eq!(duration_text(3725.9), "1:02:05");
        assert_eq!(duration_text(0.4), "0:00:00");
        assert_eq!(duration_text(f64::NAN), "0:00:00");
        assert_eq!(span_text(12.0), "12 s");
        assert_eq!(span_text(-1200.0), "20 min");
        assert_eq!(span_text(129_600.0), "36 h");
        assert_eq!(span_text(21_900.0), "6 h 5 min");
        assert_eq!(span_text(7_199.0), "2 h");
        assert_eq!(span_text(3_600.0), "1 h");
        assert_eq!(span_text(86_400.0 * 3.0), "3 d");
        assert_eq!(hz_span_text(0.5), "0.5 Hz");
        assert_eq!(hz_span_text(-30_000.0), "30 kHz");
        assert_eq!(hz_span_text(7_000_000.0), "7 MHz");
        assert_eq!(band_name(7_048_000.0), Some("40 m"));
        assert_eq!(band_name(7_400_000.0), None);
        assert_eq!(center_text(14_025_300.0), "14025.3 kHz (20 m)");
        assert_eq!(center_text(9_000_000.0), "9000 kHz");
        assert_eq!(
            band_text(7_028_000.0, 96_000),
            "\u{b1} 48 kHz \u{2192} 6980\u{2013}7076 kHz"
        );
        assert_eq!(
            band_text(10_000.0, 96_000),
            "\u{b1} 48 kHz \u{2192} 0\u{2013}58 kHz"
        );
        assert_eq!(
            center_readout(14_025_000.0, 96_000),
            "= 14025 kHz (20 m) \u{b1} 48 kHz \u{2192} 13977\u{2013}14073 kHz"
        );
        assert_eq!(
            start_span_text(1_795_824_000.0 + 12.0 * 3600.0, 2236.0).as_deref(),
            Some("2026-11-28 12:00:00 UTC \u{2013} 12:37:16 UTC")
        );
        assert_eq!(
            start_span_text(1_795_824_000.0 + 23.0 * 3600.0, 7200.0).as_deref(),
            Some("2026-11-28 23:00:00 UTC \u{2013} 2026-11-29 01:00:00 UTC")
        );
        assert_eq!(rate_text(96_000), "96 kHz");
        assert_eq!(rate_text(44_100), "44.1 kHz");
        assert_eq!(rate_text(2_000_000), "2000 kHz");
        assert_eq!(khz_text(7_048_000.0), "7048 kHz");
        assert_eq!(khz_text(14_025_300.0), "14025.3 kHz");
        assert_eq!(khz_text(14_025_300.4), "14025.3 kHz");
        assert_eq!(start_text(0.0).as_deref(), Some("1970-01-01 00:00:00 UTC"));
        assert_eq!(
            start_text(1_795_824_000.0).as_deref(),
            Some("2026-11-28 00:00:00 UTC")
        );
        assert_eq!(start_text(-1.0), None);
        assert_eq!(start_text(f64::NAN), None);
        assert_eq!(start_text(2e11), None);
    }

    #[test]
    fn a_typed_centre_frequency() {
        let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() < 1e-6);
        assert!(near(parse_center_khz("7048"), 7_048_000.0));
        assert!(near(parse_center_khz(" 14025,3 "), 14_025_300.0));
        assert!(near(parse_center_khz("14025.3"), 14_025_300.0));
        assert!(near(parse_center_khz("6000000 kHz"), 6e9));
        // a whole number of 100000 or more without a unit is not taken: Hz meant? (not in an amateur band: 144050 is 2 m)
        assert_eq!(parse_center_khz("6000000"), None);
        assert!(near(parse_center_khz("144050"), 144_050_000.0));
        // units, and a space between groups of three digits
        assert!(near(parse_center_khz("7 048"), 7_048_000.0));
        assert!(near(parse_center_khz("14 025,3 kHz"), 14_025_300.0));
        assert!(near(parse_center_khz("7,048 MHz"), 7_048_000.0));
        assert!(near(parse_center_khz("7048000 hz"), 7_048_000.0));
        for bad in [
            "", " ", "abc", "0", "0.5", "6000001", "-7000", "1e3", "7,0,0", "NaN", "inf", "7 04",
            "7 0480", "1 2 3", "7 GHz",
        ] {
            assert_eq!(parse_center_khz(bad), None, "{bad:?}");
        }
        assert_eq!(parse_center_input(""), CenterInput::Empty);
        assert_eq!(parse_center_input("seven"), CenterInput::NotNumber);
        assert_eq!(parse_center_input("1e3"), CenterInput::NotNumber);
        assert_eq!(parse_center_input("7,0,0"), CenterInput::NotNumber);
        assert_eq!(parse_center_input("0"), CenterInput::OutOfRange);
        assert_eq!(parse_center_input("7000000 MHz"), CenterInput::OutOfRange);
        // a byte order mark is not a space (the page's `trim` would have taken it off)
        assert_eq!(parse_center_input("\u{feff}7048"), CenterInput::NotNumber);
        assert!(matches!(
            parse_center_input("7.048"),
            CenterInput::Valid {
                hint: Some(CenterHint::MaybeMhz),
                ..
            }
        ));
        assert!(matches!(
            parse_center_input("7.048 MHz"),
            CenterInput::Valid { hint: None, .. }
        ));
        // 50313 is in 6 m: no question; 40000 is not in a band: asked
        assert!(matches!(
            parse_center_input("50313"),
            CenterInput::Valid { hint: None, .. }
        ));
        assert!(matches!(
            parse_center_input("40000"),
            CenterInput::Valid {
                hint: Some(CenterHint::Above30Mhz),
                ..
            }
        ));
        assert_eq!(
            parse_center_input("3528000"),
            CenterInput::NeedsUnit { hz: 3_528_000.0 }
        );
        assert_eq!(
            parse_center_input("3 528 000"),
            CenterInput::NeedsUnit { hz: 3_528_000.0 }
        );
        assert_eq!(parse_center_input("1000000000000"), CenterInput::OutOfRange);
        assert!(
            center_has_unit("7 MHz") && center_has_unit("3528000hz") && !center_has_unit("7048,5 ")
        );
        assert_eq!(band_name(137_000.0), Some("2200 m"));
        assert_eq!(band_name(475_000.0), Some("630 m"));
        for (hz, name) in [
            (70.0e6, "4 m"),
            (70.2e6, "4 m"),
            (70.5e6, "4 m"),
            (433.92e6, "70 cm"),
            (430.0e6, "70 cm"),
            (440.0e6, "70 cm"),
            (1296.0e6, "23 cm"),
            (1240.0e6, "23 cm"),
            (1300.0e6, "23 cm"),
        ] {
            assert_eq!(band_name(hz), Some(name), "{hz}");
        }
        for hz in [69.99e6, 70.51e6, 429.99e6, 440.01e6, 1239.9e6, 1300.1e6] {
            assert_eq!(band_name(hz), None, "{hz}");
        }
        assert_eq!(center_text(137_000.0), "137 kHz (2200 m)");
    }

    /// The vectors the page's `parseCenterKhz` is checked against too (`tools/web/test-iq-info.mjs`).
    #[test]
    fn the_typed_centre_frequency_follows_the_shared_vectors() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/ui/iq-center-vectors.json");
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let cases = v["cases"].as_array().unwrap();
        assert!(cases.len() > 15);
        for c in v["enter_cases"].as_array().unwrap() {
            let text = c["text"].as_str().unwrap();
            assert_eq!(
                confirm_center_text(text).as_deref(),
                c["enter"].as_str(),
                "{text:?}"
            );
            // what Enter makes of a text is read back as the same frequency with the same question
            let again = confirm_center_text(text).unwrap_or_else(|| text.to_string());
            assert_eq!(
                parse_center_input(&again),
                parse_center_input(text),
                "{text:?}"
            );
        }
        let rate = v["rate"].as_u64().unwrap() as u32;
        for c in cases {
            let text = c["text"].as_str().unwrap();
            let got = parse_center_input(text);
            match (c["state"].as_str().unwrap(), got) {
                ("needs_unit", CenterInput::NeedsUnit { hz }) => {
                    let want = c["hz"].as_f64().unwrap();
                    assert!((hz - want).abs() < 1e-6, "{text:?}: {hz} != {want}");
                }
                ("empty", CenterInput::Empty)
                | ("not_number", CenterInput::NotNumber)
                | ("out_of_range", CenterInput::OutOfRange) => {}
                ("valid", CenterInput::Valid { hz, hint }) => {
                    let want = c["hz"].as_f64().unwrap();
                    assert!((hz - want).abs() < 1e-6, "{text:?}: {hz} != {want}");
                    let want_hint = match c["hint"].as_str() {
                        None => None,
                        Some("maybe_mhz") => Some(CenterHint::MaybeMhz),
                        Some("above30_mhz") => Some(CenterHint::Above30Mhz),
                        Some(h) => panic!("{h}"),
                    };
                    assert_eq!(hint, want_hint, "{text:?}");
                    assert_eq!(
                        center_readout(hz, rate),
                        c["readout"].as_str().unwrap(),
                        "{text:?}"
                    );
                    assert_eq!(
                        center_line_for(hz, rate, hint),
                        c["line"].as_str().unwrap(),
                        "{text:?}"
                    );
                }
                (want, got) => panic!("{text:?}: {got:?} != {want}"),
            }
        }
    }

    #[test]
    fn an_iq_file_is_described_by_its_header() {
        let bytes = file(
            96_000,
            SampleFormat::S24,
            96_000 * 5,
            Some(7_048_000.0),
            Some(1_795_824_000.0),
        );
        let Probe::Iq { info } = probe(&bytes, "x.wav", None) else {
            panic!("not opened as IQ");
        };
        assert_eq!(info.name, "x.wav");
        assert_eq!(info.sample_rate, 96_000);
        assert_eq!(info.frames, 480_000);
        assert!((info.duration_s - 5.0).abs() < 1e-9);
        assert_eq!(info.center_text.as_deref(), Some("7048 kHz (40 m)"));
        assert_eq!(
            info.band_text.as_deref(),
            Some("\u{b1} 48 kHz \u{2192} 7000\u{2013}7096 kHz")
        );
        assert_eq!(
            info.start_text.as_deref(),
            Some("2026-11-28 00:00:00 UTC \u{2013} 00:00:05 UTC")
        );
        assert_eq!(info.rate_text, "96 kHz");
        assert_eq!(info.format_text, "24-bit PCM");
        assert_eq!(info.duration_text, "0:00:05");
        assert_eq!(info.decode, DecodeState::Ok);
        assert_eq!(info.size_bytes, bytes.len() as u64);
        assert!(info.decodable);
        assert!(info.fragment.is_none());
    }

    #[test]
    fn a_file_without_marks_is_audio_unless_it_is_24_bit() {
        // stereo 16-bit at 48 kHz without a time and a frequency: audio, as before
        let audio = file(48_000, SampleFormat::S16, 1000, None, None);
        assert_eq!(
            probe(&audio, "talk.wav", None),
            Probe::Audio {
                problem: None,
                iq_offer: true
            }
        );
        // above 48 kHz it is IQ
        let fast = file(96_000, SampleFormat::F32, 1000, None, None);
        assert!(matches!(probe(&fast, "talk.wav", None), Probe::Iq { .. }));
        // 24-bit stereo: the audio readers do not take it
        let s24 = file(48_000, SampleFormat::S24, 1000, None, None);
        assert!(matches!(probe(&s24, "talk.wav", None), Probe::Iq { .. }));
        // the name of a recorder is a mark
        let named = file(48_000, SampleFormat::S16, 1000, None, None);
        assert!(matches!(
            probe(&named, "20261128T000000Z_7048000_linear.wav", None),
            Probe::Iq { .. }
        ));
        // a sidecar dump is a mark
        let dump = |bytes: &[u8]| {
            probe_reader(
                Cursor::new(audio.clone()),
                audio.len() as u64,
                audio.len() as u64,
                "talk.wav",
                Some(bytes),
                None,
            )
        };
        let Probe::Iq { info } = dump(b"user.frequency=\"7048000\"\nuser.samprate=\"48000\"\n")
        else {
            panic!("a file with a dump is IQ");
        };
        assert_eq!(info.center_text.as_deref(), Some("7048 kHz (40 m)"));
        assert_eq!(info.center_source, Some(Source::Attributes));
        // a dump that is not text, or too large, is not used and a remark says so (the same for both editions)
        let stereo_audio = Probe::Audio {
            problem: None,
            iq_offer: true,
        };
        assert_eq!(dump(&[0xFF, 0xFE, 0x80]), stereo_audio);
        let big = vec![b'#'; MAX_XATTR_BYTES as usize + 1];
        assert_eq!(dump(&big), stereo_audio);
        let f32file = file(96_000, SampleFormat::F32, 1000, None, None);
        for (bytes, key) in [
            (vec![0xFFu8; 8], "iq_note_xattr_utf8"),
            (big.clone(), "iq_note_xattr_large"),
        ] {
            let p = probe_reader(
                Cursor::new(f32file.clone()),
                f32file.len() as u64,
                f32file.len() as u64,
                "x.wav",
                Some(&bytes),
                None,
            );
            let Probe::Iq { info } = p else { panic!("IQ") };
            assert_eq!(info.notes[0].key, key);
        }
    }

    #[test]
    fn missing_metadata_is_unknown() {
        let bytes = file(96_000, SampleFormat::F32, 960, None, None);
        let Probe::Iq { info } = probe(&bytes, "plain.wav", None) else {
            panic!("IQ");
        };
        assert_eq!(info.center_hz, None);
        assert_eq!(info.center_text, None);
        assert_eq!(info.start_text, None);
    }

    #[test]
    fn rates_the_decoder_cannot_take_are_shown_but_not_decodable() {
        for rate in [44_100, 88_200, 500_000, 2_000_000] {
            let bytes = file(rate, SampleFormat::S16, 100, Some(7e6), None);
            let Probe::Iq { info } = probe(&bytes, "20261128T000000Z_7000000_x.wav", None) else {
                panic!("rate {rate} is shown");
            };
            assert!(!info.decodable, "{rate}");
        }
        for rate in [16_000, 96_000, 384_000] {
            let bytes = file(rate, SampleFormat::S16, 100, Some(7e6), None);
            let Probe::Iq { info } = probe(&bytes, "20261128T000000Z_7000000_x.wav", None) else {
                panic!("rate {rate} is shown");
            };
            assert!(info.decodable, "{rate}");
        }
    }

    #[test]
    fn rates_outside_the_view_and_empty_files_are_refused() {
        let slow = file(500, SampleFormat::S24, 100, None, None);
        assert_eq!(
            probe(&slow, "a.wav", None),
            Probe::Refused {
                refusal: Refusal::RateRange { rate: 500 }
            }
        );
        let fast = file(2_000_001, SampleFormat::S24, 100, None, None);
        assert_eq!(
            probe(&fast, "a.wav", None),
            Probe::Refused {
                refusal: Refusal::RateRange { rate: 2_000_001 }
            }
        );
        let empty = file(96_000, SampleFormat::S24, 0, None, None);
        assert_eq!(
            probe(&empty, "a.wav", None),
            Probe::Refused {
                refusal: Refusal::NoFrames
            }
        );
    }

    #[test]
    fn the_page_gets_a_fragment_of_a_large_file_from_the_start() {
        // 1 MiB of 24-bit frames announced for a file of 600 MiB (the data are not needed: only the header is read)
        let frames = 600u64 * (1 << 20) / 6;
        let mut bytes = header_bytes(
            &IqHeader {
                sample_rate: 96_000,
                format: SampleFormat::S24,
                center_hz: Some(7e6),
                start_unix: None,
            },
            Some(frames),
        )
        .to_vec();
        bytes.extend(std::iter::repeat_n(0u8, 4096));
        let len = frames * 6 + bytes.len() as u64 - 4096;
        let p = probe_reader(
            Cursor::new(bytes.clone()),
            bytes.len() as u64,
            len,
            "big.wav",
            None,
            Some(PAGE_FRAGMENT_MAX_BYTES),
        );
        let Probe::Iq { info } = p else {
            panic!("IQ");
        };
        let f = info.fragment.expect("larger than the limit");
        assert_eq!(f.start_frame, 0);
        assert_eq!(f.frames, PAGE_FRAGMENT_MAX_BYTES / 6);
        assert_eq!(f.bytes, f.frames * 6);
        assert_eq!(f.bytes_text, "256 MiB");
        assert_eq!(f.duration_text, "0:07:46");
        // the program takes the whole file
        let p = probe_reader(
            Cursor::new(bytes.clone()),
            bytes.len() as u64,
            len,
            "big.wav",
            None,
            None,
        );
        assert!(matches!(p, Probe::Iq { info } if info.fragment.is_none()));
    }

    #[test]
    fn a_file_inside_the_limit_has_no_fragment() {
        let bytes = file(96_000, SampleFormat::S24, 96_000, Some(7e6), None);
        let Probe::Iq { info } = probe(&bytes, "s.wav", Some(PAGE_FRAGMENT_MAX_BYTES)) else {
            panic!("IQ");
        };
        assert!(info.fragment.is_none());
    }

    #[test]
    fn damaged_or_foreign_bytes_are_left_to_the_audio_path() {
        let bad = |problem| Probe::Audio {
            problem: Some(problem),
            iq_offer: false,
        };
        assert_eq!(probe(b"", "a.wav", None), bad(WavProblem::Empty));
        assert_eq!(probe(b"RIFF", "a.wav", None), bad(WavProblem::Truncated));
        assert_eq!(probe(&[0xAB; 4096], "a.wav", None), bad(WavProblem::NotWav));
        let mut cut = file(96_000, SampleFormat::S24, 1000, None, None);
        cut.truncate(30);
        assert_eq!(probe(&cut, "a.wav", None), bad(WavProblem::Truncated));
    }

    /// A plain WAV file: `code` 1 (integer) or 3 (float), `bits` per sample, `frames` of silence.
    fn plain_wav(code: u16, bits: u16, channels: u16, rate: u32, frames: usize) -> Vec<u8> {
        let stride = usize::from(channels) * usize::from(bits) / 8;
        let data = frames * stride;
        let mut v = Vec::new();
        v.extend(b"RIFF");
        v.extend(((36 + data) as u32).to_le_bytes());
        v.extend(b"WAVEfmt ");
        v.extend(16u32.to_le_bytes());
        v.extend(code.to_le_bytes());
        v.extend(channels.to_le_bytes());
        v.extend(rate.to_le_bytes());
        v.extend((rate * stride as u32).to_le_bytes());
        v.extend((stride as u16).to_le_bytes());
        v.extend(bits.to_le_bytes());
        v.extend(b"data");
        v.extend((data as u32).to_le_bytes());
        v.extend(vec![0u8; data]);
        v
    }

    #[test]
    fn a_wav_file_that_does_not_open_gets_one_reason_for_both_editions() {
        let p = |bytes: &[u8]| wav_problem(bytes, bytes.len() as u64);
        assert_eq!(p(b""), Some(WavProblem::Empty));
        assert_eq!(p(b"hello, this is text"), Some(WavProblem::NotWav));
        assert_eq!(p(b"RIFF\x10\0\0\0WAVX"), Some(WavProblem::NotWav));
        assert_eq!(p(b"RI"), Some(WavProblem::Truncated));
        // a good file has no problem, mono or stereo, 16-bit or float
        assert_eq!(p(&plain_wav(1, 16, 1, 12_000, 100)), None);
        assert_eq!(p(&plain_wav(3, 32, 2, 48_000, 100)), None);
        // 8-bit, 24-bit mono, a compressed format
        assert_eq!(
            p(&plain_wav(1, 8, 1, 8000, 100)),
            Some(WavProblem::UnsupportedFormat)
        );
        assert_eq!(
            p(&plain_wav(1, 32, 1, 48_000, 100)),
            Some(WavProblem::UnsupportedFormat)
        );
        // 24-bit is read as audio (T55.2), mono or stereo
        assert_eq!(p(&plain_wav(1, 24, 1, 48_000, 99)), None);
        assert_eq!(p(&plain_wav(1, 24, 2, 48_000, 96)), None);
        assert_eq!(
            p(&plain_wav(2, 4, 1, 8000, 100)),
            Some(WavProblem::UnsupportedFormat)
        );
        // cut anywhere: the header promises more than the file has
        let good = plain_wav(1, 16, 1, 12_000, 1000);
        for cut in [13usize, 30, 43, 44, 100, 1000, good.len() - 1] {
            assert_eq!(p(&good[..cut]), Some(WavProblem::Truncated), "cut at {cut}");
        }
        // a header a writer left open (RIFF size 0 or 0xFFFFFFFF, `data` size 0 or 0xFFFFFFFF) is not a cut file: it goes on to the
        // end (the audio readers read it so); one that stops at the `data` header has no audio (T55.3)
        let open = |riff: u32, data: u32, n: usize| {
            let mut v = plain_wav(1, 16, 1, 12_000, n);
            v[4..8].copy_from_slice(&riff.to_le_bytes());
            v[40..44].copy_from_slice(&data.to_le_bytes());
            v
        };
        for (riff, data) in [
            (u32::MAX, 1000),
            (0, 0),
            (0, u32::MAX),
            (u32::MAX, u32::MAX),
        ] {
            assert_eq!(p(&open(riff, data, 1000)), None, "{riff} {data}");
            if data == 0 || data == u32::MAX {
                assert_eq!(
                    p(&open(riff, data, 0)),
                    Some(WavProblem::NoAudio),
                    "{riff} {data}"
                );
            }
        }
        // a final header with an empty `data` chunk is no audio; a size larger than the file is a cut file as before
        assert_eq!(p(&open(36, 0, 0)), Some(WavProblem::NoAudio));
        assert_eq!(p(&open(1036, u32::MAX, 500)), Some(WavProblem::Truncated));
        assert_eq!(p(&open(1036, 1000, 100)), Some(WavProblem::Truncated));
        // only the start of a large file was read: not judged by what is missing
        assert_eq!(wav_problem(&good[..60], good.len() as u64), None);
        // the problem comes with the probe, for the audio path to use when it fails
        assert_eq!(
            probe(&plain_wav(1, 8, 1, 8000, 100), "a.wav", None),
            Probe::Audio {
                problem: Some(WavProblem::UnsupportedFormat),
                iq_offer: false
            }
        );
        assert_eq!(
            probe(&plain_wav(1, 16, 1, 12_000, 100), "a.wav", None),
            Probe::PLAIN_AUDIO
        );
        // hostile bytes never panic
        for n in 0..80usize {
            for fill in [0u8, 0xFF, b'R'] {
                let _ = wav_problem(&vec![fill; n], n as u64);
                let _ = wav_problem(&vec![fill; n], 1 << 40);
            }
        }
    }

    /// A WAV file with the chunks given before `fmt `, a `fmt ` body and `frames` frames of silence (stereo, 16-bit or 32-bit).
    fn layout_wav(
        before: &[(&[u8; 4], Vec<u8>)],
        fmt: Vec<u8>,
        float: bool,
        frames: usize,
    ) -> Vec<u8> {
        let stride = if float { 8usize } else { 4 };
        let data = frames * stride;
        let mut body = b"WAVE".to_vec();
        for (id, b) in before {
            body.extend(*id);
            body.extend((b.len() as u32).to_le_bytes());
            body.extend(b);
            if b.len() % 2 == 1 {
                body.push(0);
            }
        }
        body.extend(b"fmt ");
        body.extend((fmt.len() as u32).to_le_bytes());
        body.extend(fmt);
        body.extend(b"data");
        body.extend((data as u32).to_le_bytes());
        body.extend(vec![0u8; data]);
        let mut v = b"RIFF".to_vec();
        v.extend((body.len() as u32).to_le_bytes());
        v.extend(body);
        v
    }

    /// The body of a `fmt ` chunk (stereo, 48 kHz): `tag`, `size` bytes (16, 18, 40 or more), `cb` for the `cbSize` field and
    /// the sub-format code of an extensible one.
    fn layout_fmt(tag: u16, float: bool, size: usize, cb: u16, sub: u16) -> Vec<u8> {
        let (bits, stride) = if float { (32u16, 8u16) } else { (16, 4) };
        let mut f = Vec::new();
        f.extend(tag.to_le_bytes());
        f.extend(2u16.to_le_bytes());
        f.extend(48_000u32.to_le_bytes());
        f.extend((48_000 * u32::from(stride)).to_le_bytes());
        f.extend(stride.to_le_bytes());
        f.extend(bits.to_le_bytes());
        if size >= 18 {
            f.extend(cb.to_le_bytes());
        }
        if size >= 40 {
            f.extend(bits.to_le_bytes()); // valid bits
            f.extend(3u32.to_le_bytes()); // channel mask
            f.extend(sub.to_le_bytes());
            f.extend([0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
        }
        f.resize(size, 0);
        f
    }

    /// The reader of the program (`hound`) takes exactly the headers [`audio_layout_ok`] says it does (the layouts that
    /// matter: the `fmt ` chunk of 16, 18 and 40 bytes, a plain code or the extensible one, `cbSize`, a `fact` chunk, an
    /// odd chunk before `fmt `), and the page's reader (`web/wav.js`) takes them all (`tools/web/test-iq-info.mjs`).
    /// (An extensible chunk of more than 40 bytes is refused here though `hound` reads it when the rest looks like an empty chunk.)
    #[test]
    fn the_audio_layout_check_is_what_the_program_reader_takes() {
        let dir = cw_testkit::temp_dir().join(format!("cw-iq-layout-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fact = (b"fact", 4u32.to_le_bytes().to_vec());
        let even = (b"LIST", vec![1u8; 34]);
        let odd = (b"LIST", vec![1u8; 33]);
        let fact8 = (b"fact", vec![0u8; 8]);
        let cases: Vec<(&str, Vec<u8>, bool)> = vec![
            (
                "pcm 16",
                layout_wav(&[], layout_fmt(1, false, 16, 0, 0), false, 50),
                true,
            ),
            (
                "pcm 18 cb 0",
                layout_wav(&[], layout_fmt(1, false, 18, 0, 0), false, 50),
                true,
            ),
            (
                "pcm 40 (pcmrecord)",
                layout_wav(
                    &[(b"fact", vec![50, 0, 0, 0])],
                    layout_fmt(1, false, 40, 22, 0),
                    false,
                    50,
                ),
                true,
            ),
            (
                "pcm 40 with a cbSize",
                layout_wav(&[], layout_fmt(1, false, 40, 7, 0), false, 50),
                true,
            ),
            (
                "float 16",
                layout_wav(&[], layout_fmt(3, true, 16, 0, 0), true, 50),
                true,
            ),
            (
                "float 18 cb 0",
                layout_wav(&[], layout_fmt(3, true, 18, 0, 0), true, 50),
                true,
            ),
            (
                "float 18 cb 2",
                layout_wav(&[], layout_fmt(3, true, 18, 2, 0), true, 50),
                false,
            ),
            (
                "float 40",
                layout_wav(&[], layout_fmt(3, true, 40, 22, 0), true, 50),
                false,
            ),
            (
                "extensible pcm",
                layout_wav(&[], layout_fmt(0xFFFE, false, 40, 22, 1), false, 50),
                true,
            ),
            (
                "extensible float",
                layout_wav(&[], layout_fmt(0xFFFE, true, 40, 22, 3), true, 50),
                true,
            ),
            (
                "extensible with a cbSize of 8",
                layout_wav(&[], layout_fmt(0xFFFE, false, 40, 8, 1), false, 50),
                false,
            ),
            (
                "a fact chunk of 4",
                layout_wav(
                    std::slice::from_ref(&fact),
                    layout_fmt(1, false, 16, 0, 0),
                    false,
                    50,
                ),
                true,
            ),
            (
                "a fact chunk of 8",
                layout_wav(&[fact8], layout_fmt(1, false, 16, 0, 0), false, 50),
                false,
            ),
            (
                "an even LIST before fmt",
                layout_wav(&[even], layout_fmt(1, false, 16, 0, 0), false, 50),
                true,
            ),
            (
                "an odd LIST before fmt",
                layout_wav(&[odd], layout_fmt(1, false, 16, 0, 0), false, 50),
                false,
            ),
        ];
        for (name, bytes, want) in cases {
            let path = dir.join("t.wav");
            std::fs::write(&path, &bytes).unwrap();
            let hound = cw_engine::wav::read_wav(&path).is_ok();
            assert_eq!(hound, want, "{name}: the reader of the program");
            assert_eq!(audio_layout_ok(&bytes), want, "{name}: audio_layout_ok");
        }
        std::fs::remove_dir_all(&dir).ok();
        // the layout of a recorder: a plain code with 40 bytes, and for a float one the reader does not take it
        let rec = file(48_000, SampleFormat::S16, 10, None, None);
        assert!(audio_layout_ok(&rec));
        let rec = file(96_000, SampleFormat::F32, 10, None, None);
        assert!(!audio_layout_ok(&rec));
        // no `fmt ` chunk in the bytes given, or nothing
        assert!(!audio_layout_ok(b""));
        assert!(!audio_layout_ok(&[0xAB; 200]));
        assert!(!audio_layout_ok(&plain_wav(1, 16, 2, 48_000, 10)[..20]));
        assert!(audio_layout_ok(&plain_wav(1, 16, 2, 48_000, 10)));
        assert!(audio_layout_ok(&plain_wav(3, 32, 1, 8000, 10)));
    }

    #[test]
    fn audio_is_offered_only_for_a_file_the_audio_reader_takes() {
        let meta = |rate: u32, format: SampleFormat, frames: u64, tweak: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = file(rate, format, frames, None, None);
            tweak(&mut bytes);
            IqReader::from_reader(
                Cursor::new(bytes.clone()),
                bytes.len() as u64,
                "t.wav",
                None,
            )
            .map(|r| r.meta().clone())
        };
        let plain = |_: &mut Vec<u8>| {};
        let ok = meta(48_000, SampleFormat::S16, 100, &plain).unwrap();
        assert!(can_open_as_audio(&ok));
        // stereo above 48 kHz plays too (its rate is on the list), 16-bit and float
        assert!(can_open_as_audio(
            &meta(96_000, SampleFormat::S16, 100, &plain).unwrap()
        ));
        assert!(can_open_as_audio(
            &meta(192_000, SampleFormat::F32, 100, &plain).unwrap()
        ));
        // a rate that is not on the list of the audio readers: 32 kHz, 24 kHz, 384 kHz
        for rate in [32_000, 24_000, 384_000] {
            let m = meta(rate, SampleFormat::S16, 100, &plain).unwrap();
            assert!(!can_open_as_audio(&m), "{rate}");
        }
        // 24-bit plays since T55.2 (the audio readers take 24-bit PCM)
        assert!(can_open_as_audio(
            &meta(48_000, SampleFormat::S24, 100, &plain).unwrap()
        ));
        // a header that was not closed (sizes 0xFFFFFFFF), a size of 0, and bytes after the last frame
        let open = meta(48_000, SampleFormat::S16, 100, &|b| {
            b[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
            b[248..252].copy_from_slice(&u32::MAX.to_le_bytes());
        })
        .unwrap();
        assert!(open.unfinalized && !can_open_as_audio(&open));
        let zero = meta(48_000, SampleFormat::S16, 100, &|b| {
            b[248..252].copy_from_slice(&0u32.to_le_bytes());
        })
        .unwrap();
        assert!(!can_open_as_audio(&zero));
        let trailing = meta(48_000, SampleFormat::S16, 100, &|b| {
            b.extend([1u8, 2]);
            b[248..252].copy_from_slice(&(100u32 * 4 + 2).to_le_bytes());
        })
        .unwrap();
        assert!(!can_open_as_audio(&trailing), "{:?}", trailing.notes);
    }

    #[test]
    fn open_as_iq_and_open_as_audio_each_have_their_files() {
        let open = |bytes: &[u8], name: &str, mode| {
            probe_reader_as(
                Cursor::new(bytes.to_vec()),
                bytes.len() as u64,
                bytes.len() as u64,
                name,
                None,
                None,
                mode,
            )
        };
        // stereo 16-bit at 48 kHz without marks (CW Skimmer, HDSDR): audio, with the offer to open it as IQ
        let skimmer = plain_wav(1, 16, 2, 48_000, 4800);
        assert_eq!(
            open(&skimmer, "CWSkimmer.wav", OpenMode::Auto),
            Probe::Audio {
                problem: None,
                iq_offer: true
            }
        );
        // asked for IQ: the panel opens, with the centre frequency to be typed, and offers audio back
        let Probe::Iq { info } = open(&skimmer, "CWSkimmer.wav", OpenMode::AsIq) else {
            panic!("IQ by choice");
        };
        assert_eq!(info.center_hz, None);
        assert_eq!(info.sample_rate, 48_000);
        assert!(info.audio_offer);
        // a mono file has nothing to offer either way
        let mono = plain_wav(1, 16, 1, 12_000, 1000);
        assert_eq!(open(&mono, "m.wav", OpenMode::Auto), Probe::PLAIN_AUDIO);
        assert!(matches!(
            open(&mono, "m.wav", OpenMode::AsIq),
            Probe::Audio {
                iq_offer: false,
                ..
            }
        ));
        // 96 kHz stereo 16-bit and float without marks is IQ by its rate, and can be read as audio
        for (code, bits) in [(1u16, 16u16), (3, 32)] {
            let fast = plain_wav(code, bits, 2, 96_000, 1000);
            let Probe::Iq { info } = open(&fast, "x.wav", OpenMode::Auto) else {
                panic!("IQ by the rate");
            };
            assert!(info.audio_offer, "{code} {bits}");
        }
        // the layout of a recorder (a `fmt ` chunk of 40 bytes with a plain format code) is read by the IQ reader and not by the
        // audio readers: nothing to offer, even without the marks
        let layout = file(96_000, SampleFormat::F32, 1000, None, None);
        let Probe::Iq { info } = open(&layout, "x.wav", OpenMode::Auto) else {
            panic!("IQ by the rate");
        };
        assert!(!info.audio_offer);
        // 24-bit stereo opens as IQ and can be read as audio (T55.2: "Open as audio" is offered)
        let s24 = file(96_000, SampleFormat::S24, 1000, Some(7_048_000.0), None);
        let Probe::Iq { info } = open(&s24, "x.wav", OpenMode::Auto) else {
            panic!("IQ");
        };
        assert!(info.audio_offer);
        // a recorder's file name is IQ beyond doubt: no offer in the panel
        let named = file(96_000, SampleFormat::F32, 1000, None, None);
        let Probe::Iq { info } = open(
            &named,
            "20261128T000000Z_7048000_linear.wav",
            OpenMode::Auto,
        ) else {
            panic!("IQ by the name");
        };
        assert!(!info.audio_offer);
        // so is a `.xattr` dump
        let Probe::Iq { info } = probe_reader(
            Cursor::new(named.clone()),
            named.len() as u64,
            named.len() as u64,
            "x.wav",
            Some(b"user.frequency=\"7048000\"\n"),
            None,
        ) else {
            panic!("IQ by the dump");
        };
        assert!(!info.audio_offer);
        // the rules in one place
        let Ok(r) = IqReader::from_reader(
            Cursor::new(named.clone()),
            named.len() as u64,
            "x.wav",
            None,
        ) else {
            panic!("reader");
        };
        assert!(can_open_as_audio(r.meta()) && can_open_as_iq(r.meta()) && !obviously_iq(r.meta()));
        // a file that cannot be shown is refused also when asked for
        let slow = file(500, SampleFormat::S16, 100, None, None);
        assert!(matches!(
            open(&slow, "s.wav", OpenMode::AsIq),
            Probe::Refused { .. }
        ));
        assert_eq!(
            open(&slow, "s.wav", OpenMode::Auto),
            Probe::Audio {
                problem: None,
                iq_offer: false
            }
        );
    }

    #[test]
    fn the_json_names_the_kind_and_the_refusal_code() {
        let slow = file(500, SampleFormat::S24, 100, None, None);
        let json = serde_json::to_string(&probe(&slow, "a.wav", None)).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"refused","refusal":{"code":"rate_range","rate":500}}"#
        );
        assert_eq!(
            serde_json::to_string(&Probe::PLAIN_AUDIO).unwrap(),
            r#"{"kind":"audio"}"#
        );
        assert_eq!(
            serde_json::to_string(&Probe::Audio {
                problem: Some(WavProblem::Empty),
                iq_offer: true
            })
            .unwrap(),
            r#"{"kind":"audio","problem":{"code":"empty"},"iq_offer":true}"#
        );
    }

    /// A 24-bit stereo WAV at 96 kHz with a `LIST` chunk of `list` bytes between `fmt ` and `data`, and 960 frames of silence.
    fn wav_with_list(list: usize) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend(b"RIFF\0\0\0\0WAVEfmt ");
        v.extend(16u32.to_le_bytes());
        v.extend(1u16.to_le_bytes()); // PCM
        v.extend(2u16.to_le_bytes());
        v.extend(96_000u32.to_le_bytes());
        v.extend((96_000u32 * 6).to_le_bytes());
        v.extend(6u16.to_le_bytes());
        v.extend(24u16.to_le_bytes());
        v.extend(b"LIST");
        v.extend((list as u32).to_le_bytes());
        v.extend(vec![0u8; list]);
        v.extend(b"data");
        v.extend((960u32 * 6).to_le_bytes());
        v.extend(vec![0u8; 960 * 6]);
        v
    }

    #[test]
    fn a_header_longer_than_the_part_the_page_reads_is_said_so() {
        let bytes = wav_with_list(HEADER_PROBE_BYTES as usize + 4096);
        let len = bytes.len() as u64;
        // the program (whole file): IQ (24-bit stereo)
        assert!(matches!(
            probe_reader(Cursor::new(bytes.clone()), len, len, "a.wav", None, None),
            Probe::Iq { .. }
        ));
        // the page (the first 1 MiB of it): the data are not in the part it has
        let head = bytes[..HEADER_PROBE_BYTES as usize].to_vec();
        assert_eq!(
            probe_reader(
                Cursor::new(head.clone()),
                head.len() as u64,
                len,
                "a.wav",
                None,
                Some(PAGE_FRAGMENT_MAX_BYTES)
            ),
            Probe::HeaderTooLong
        );
        assert_eq!(
            serde_json::to_string(&Probe::HeaderTooLong).unwrap(),
            r#"{"kind":"header_too_long"}"#
        );
        // a short header with the same cut is not "too long": the data are in the part
        let short = wav_with_list(100);
        let l = short.len() as u64;
        let head = short[..HEADER_PROBE_BYTES.min(l) as usize].to_vec();
        assert!(matches!(
            probe_reader(
                Cursor::new(head.clone()),
                head.len() as u64,
                l,
                "a.wav",
                None,
                None
            ),
            Probe::Iq { .. }
        ));
        // a big file that is not a WAV at all is audio's to judge, not "too long"
        let junk = vec![7u8; HEADER_PROBE_BYTES as usize];
        assert_eq!(
            probe_reader(
                Cursor::new(junk),
                HEADER_PROBE_BYTES,
                5 << 20,
                "a.wav",
                None,
                None
            ),
            Probe::Audio {
                problem: Some(WavProblem::NotWav),
                iq_offer: false
            }
        );
    }

    #[test]
    fn a_dump_of_a_million_bad_lines_gives_a_short_list_of_remarks_quickly() {
        // 1 MiB of lines `user.a=1` (not quoted) and one very long line that is not understood
        let mut dump = format!("user.{}\n", "x".repeat(1500));
        while dump.len() < (1 << 20) - 20 {
            dump.push_str("user.a=1\n");
        }
        assert!(dump.len() <= MAX_XATTR_BYTES as usize);
        let f = file(96_000, SampleFormat::F32, 1000, None, None);
        let t0 = std::time::Instant::now();
        let p = probe_reader(
            Cursor::new(f.clone()),
            f.len() as u64,
            f.len() as u64,
            "x.wav",
            Some(dump.as_bytes()),
            None,
        );
        let Probe::Iq { info } = p else { panic!("IQ") };
        // the panel is built from the answer: its text is small and it came fast
        let json = serde_json::to_string(&Probe::Iq { info: info.clone() }).unwrap();
        assert!(t0.elapsed().as_millis() < 2000, "{:?}", t0.elapsed());
        assert!(json.len() < 8000, "{} bytes", json.len());
        assert_eq!(info.notes.len(), MAX_NOTES + 1);
        let more = info.notes.last().unwrap();
        assert_eq!(more.key, "iq_note_more");
        let NoteArg::N(n) = &more.args[0] else {
            panic!()
        };
        assert!(n.parse::<usize>().unwrap() > 1000, "{n}");
        // the text taken from the file is cut
        let long = info
            .notes
            .iter()
            .find(|n| n.key == "iq_note_line")
            .expect("the long line");
        let NoteArg::T(t) = &long.args[0] else {
            panic!()
        };
        assert_eq!(t.chars().count(), crate::iqfile::MAX_NOTE_CHARS);
    }

    #[test]
    fn a_dump_on_disk_is_read_with_the_same_rules() {
        let d = cw_testkit::temp_dir().join(format!("cw-iq-probe-path-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let wav = d.join("band.wav");
        std::fs::write(&wav, file(96_000, SampleFormat::F32, 1000, None, None)).unwrap();
        let mut x = wav.as_os_str().to_owned();
        x.push(".xattr");
        let x = std::path::PathBuf::from(x);
        std::fs::write(&x, "user.frequency=\"14025000\"\n").unwrap();
        let Probe::Iq { info } = probe_path(&wav) else {
            panic!("IQ")
        };
        assert_eq!(info.center_text.as_deref(), Some("14025 kHz (20 m)"));
        // not UTF-8: not used, with a remark (the page does the same)
        std::fs::write(&x, [0xFFu8, 0xFE, 0x41]).unwrap();
        let Probe::Iq { info } = probe_path(&wav) else {
            panic!("IQ")
        };
        assert_eq!(info.center_text, None);
        assert_eq!(info.notes[0].key, "iq_note_xattr_utf8");
        // too large
        std::fs::write(&x, vec![b'#'; MAX_XATTR_BYTES as usize + 10]).unwrap();
        let Probe::Iq { info } = probe_path(&wav) else {
            panic!("IQ")
        };
        assert_eq!(info.notes[0].key, "iq_note_xattr_large");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_remarks_are_data_with_numbers_in_human_units() {
        let f = file(96_000, SampleFormat::F32, 1000, None, None);
        let dump = "user.unixstarttime=\"1795824000\"\nuser.frequency=\"7048000\"\nuser.samprate=\"192000\"\n";
        // the name gives another time (36 h later) and another frequency (7 MHz up)
        let p = probe_reader(
            Cursor::new(f.clone()),
            f.len() as u64,
            f.len() as u64,
            "20261129T120000Z_14048000_linear.wav",
            Some(dump.as_bytes()),
            None,
        );
        let Probe::Iq { info } = p else { panic!("IQ") };
        let keys: Vec<&str> = info.notes.iter().map(|n| n.key.as_str()).collect();
        assert_eq!(keys, ["iq_note_rate", "iq_note_start", "iq_note_center"]);
        assert_eq!(
            info.notes[0].args,
            [NoteArg::N("96 kHz".into()), NoteArg::N("192 kHz".into())]
        );
        assert_eq!(
            info.notes[1].args,
            [
                NoteArg::N("36 h".into()),
                NoteArg::K("iq_src_xattr".into()),
                NoteArg::K("iq_src_name".into())
            ]
        );
        assert_eq!(
            info.notes[2].args,
            [
                NoteArg::N("7 MHz".into()),
                NoteArg::K("iq_src_xattr".into()),
                NoteArg::K("iq_src_name".into())
            ]
        );
        assert_eq!(info.start_source, Some(Source::Attributes));
    }
}
