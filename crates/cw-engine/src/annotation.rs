//! Annotation of real recordings (T7.3, SPEC §16): the `.ann.json` format and the automatic
//! draft (the data command `annotate`) that a human then verifies.

use crate::engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use crate::error::EngineError;
use cw_core::decoder::DecodedChar;
use cw_core::morse::{dit_seconds, pattern};
use cw_core::token::{decode, encode, SPACE};
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

/// A transmission ends after a pause in its characters longer than this (seconds).
pub const ANN_GAP_S: f64 = 2.0;
/// Transmissions with fewer characters (spaces not counted) are left out.
pub const ANN_MIN_CHARS: usize = 3;
/// Margin added before the first and after the last character (seconds).
pub const ANN_MARGIN_S: f64 = 0.5;
/// Feature index whose mean level is the segment's `level` (SPEC §8, FeatV1 idx 6). "Level" is
/// `4 · feat` (SPEC §8.4: the natural log of the power ratio).
pub const ANN_LEVEL_FEATURE: usize = 6;
/// Statuses of a segment.
pub const STATUSES: [&str; 3] = ["auto", "verified", "rejected"];

/// Errors of reading or writing an annotation file.
#[derive(Debug, Error)]
pub enum AnnError {
    /// The file could not be read or written.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The file is not a valid annotation.
    #[error("invalid annotation: {0}")]
    Json(#[from] serde_json::Error),
    /// The `file` field is not a plain file name in the annotation's directory (S9).
    #[error("invalid annotation: `file`: {0}")]
    File(#[from] cw_core::safe_name::UnsafeName),
}

/// One transmission of a recording.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    /// Start in seconds from the start of the file.
    pub t_start: f64,
    /// End in seconds from the start of the file.
    pub t_end: f64,
    /// Audio frequency of the station.
    pub freq_hz: f64,
    /// The text: the automatic one in a draft, the human's after verification.
    pub text: String,
    /// What the decoder wrote (kept unchanged).
    pub auto_text: String,
    /// `auto`, `verified` or `rejected`.
    pub status: String,
    /// Speed estimate of the decoder, if any.
    pub wpm: Option<f64>,
    /// Mean level (`4 · feat`, SPEC §8.4) of feature idx 6 from the first to the last character,
    /// key-up gaps included (signal strength), if measured.
    pub level: Option<f64>,
}

/// The `.ann.json` file of one recording.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    /// The WAV file, relative to the directory of the annotation file.
    pub file: String,
    /// Transmissions in order of start.
    pub segments: Vec<Segment>,
}

impl Annotation {
    /// Reads an annotation file.
    pub fn load(path: &Path) -> Result<Self, AnnError> {
        let ann: Annotation = serde_json::from_str(&cw_core::limits::read_text_capped(
            path,
            cw_core::limits::MAX_TEXT_FILE_BYTES,
        )?)?;
        cw_core::safe_name::plain_file_name(&ann.file)?;
        Ok(ann)
    }

    /// Writes the file (pretty JSON).
    pub fn save(&self, path: &Path) -> Result<(), AnnError> {
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    /// Problems of the annotation for a recording of `duration_s` seconds (empty = valid):
    /// time order, range, parseable text, known status, sensible frequency.
    pub fn check(&self, duration_s: f64) -> Vec<String> {
        let mut out = Vec::new();
        let mut prev_start = f64::NEG_INFINITY;
        for (i, s) in self.segments.iter().enumerate() {
            let at = |m: String| format!("segment {i} ({:.1}–{:.1} s): {m}", s.t_start, s.t_end);
            if !(s.t_start.is_finite() && s.t_end.is_finite()) || s.t_start >= s.t_end {
                out.push(at("t_start must be before t_end".into()));
            }
            if s.t_start < 0.0 || s.t_end > duration_s + 1e-6 {
                out.push(at(format!("outside the file (0–{duration_s:.1} s)")));
            }
            if s.t_start < prev_start {
                out.push(at("segments not in order of t_start".into()));
            }
            prev_start = s.t_start;
            if let Err(e) = encode(&s.text) {
                out.push(at(format!("text does not parse: {e}")));
            }
            if !STATUSES.contains(&s.status.as_str()) {
                out.push(at(format!(
                    "unknown status '{}' (auto, verified, rejected)",
                    s.status
                )));
            }
            if !(s.freq_hz.is_finite() && (0.0..=4000.0).contains(&s.freq_hz)) {
                out.push(at(format!("freq_hz {} outside 0–4000 Hz", s.freq_hz)));
            }
        }
        out
    }

    /// Number of segments with each status of [`STATUSES`], and of the others.
    pub fn counts(&self) -> ([usize; 3], usize) {
        let mut c = [0usize; 3];
        let mut other = 0;
        for s in &self.segments {
            match STATUSES.iter().position(|&x| x == s.status) {
                Some(k) => c[k] += 1,
                None => other += 1,
            }
        }
        (c, other)
    }
}

/// What the annotator remembers about one channel.
#[derive(Default)]
struct ChanLog {
    /// The decoder stamps a character at its end (neural), not at its start (classic); see
    /// [`transmission_start`].
    stamp_at_end: bool,
    id: u32,
    open_s: f64,
    frames: u64,
    /// (character, speed of the channel when it came)
    chars: Vec<(DecodedChar, Option<f32>)>,
    /// (stream time, frequency) after every block
    freq: Vec<(f64, f64)>,
    /// (frame time, level of feature idx 6 = 4 · feat)
    level: Vec<(f64, f32)>,
}

/// Settings of [`Annotator`].
#[derive(Clone, Debug)]
pub struct AnnotateConfig {
    /// Input sample rate (SPEC §6).
    pub sample_rate: u32,
    /// Decoder of every channel.
    pub decoder: DecoderKind,
    /// Most channels at a time (`Multi` mode).
    pub max_channels: usize,
}

/// Decodes a recording in `Multi` mode and turns every channel's characters into segments.
pub struct Annotator {
    engine: Engine,
    events: Vec<EngineEvent>,
    logs: Vec<ChanLog>,
    samples: u64,
    rate: u32,
    stamp_at_end: bool,
}

impl Annotator {
    /// A new annotator (loads the model, if any).
    pub fn new(cfg: &AnnotateConfig) -> Result<Self, EngineError> {
        let engine = Engine::new(EngineConfig {
            rtty: None,
            sample_rate: cfg.sample_rate,
            mode: Mode::Multi {
                max_channels: cfg.max_channels,
            },
            decoder: cfg.decoder.clone(),
            afc: true,
            emit_spectrum: false,
            capture_features: true,
            context: None,
        })?;
        Ok(Annotator {
            engine,
            events: Vec::new(),
            logs: Vec::new(),
            samples: 0,
            rate: cfg.sample_rate,
            stamp_at_end: stamps_at_end(&cfg.decoder),
        })
    }

    /// Feeds a block of input samples.
    pub fn push(&mut self, samples: &[f32]) {
        self.samples += samples.len() as u64;
        self.engine.push_audio(samples, &mut self.events);
        self.take_events();
        let now = self.engine.stream_time_s();
        for c in self.engine.channels() {
            if let Some(l) = self.logs.iter_mut().find(|l| l.id == c.channel) {
                l.freq.push((now, c.freq_hz));
            }
        }
    }

    /// Ends the stream and returns the segments of all channels, ordered by start.
    pub fn finish(mut self) -> Vec<Segment> {
        self.engine.finish(&mut self.events);
        self.take_events();
        let duration_s = self.samples as f64 / f64::from(self.rate.max(1));
        let mut out: Vec<Segment> = self
            .logs
            .iter()
            .flat_map(|l| segments_of(l, duration_s))
            .collect();
        out.sort_by(|a, b| {
            a.t_start
                .total_cmp(&b.t_start)
                .then(a.freq_hz.total_cmp(&b.freq_hz))
        });
        out
    }

    fn take_events(&mut self) {
        let speeds: Vec<(u32, Option<f32>)> = self
            .engine
            .channels()
            .iter()
            .map(|c| (c.channel, c.wpm))
            .collect();
        for e in self.events.drain(..) {
            match e {
                EngineEvent::ChannelOpened {
                    channel, time_s, ..
                } => self.logs.push(ChanLog {
                    id: channel,
                    open_s: time_s,
                    stamp_at_end: self.stamp_at_end,
                    ..ChanLog::default()
                }),
                EngineEvent::Char { channel, ch } => {
                    if let Some(l) = self.logs.iter_mut().find(|l| l.id == channel) {
                        let wpm = speeds.iter().find(|s| s.0 == channel).and_then(|s| s.1);
                        l.chars.push((ch, wpm));
                    }
                }
                EngineEvent::Features { channel, frames } => {
                    if let Some(l) = self.logs.iter_mut().find(|l| l.id == channel) {
                        for f in &frames {
                            // 4 ms frames (SPEC §9); was `frames * 0.032`, 8x too slow (T14.2)
                            let t = l.open_s + cw_core::timing::frame_time(l.frames);
                            l.level
                                .push((t, cw_core::consts::FEAT_SCALE * f[ANN_LEVEL_FEATURE]));
                            l.frames += 1;
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// Second pass (T7.3a) starts this long before a segment (seconds), but not before the end of
/// the previous segment of the same station.
pub const REFINE_PREROLL_S: f64 = 3.0;
/// Segments whose frequencies differ by at most this (Hz) count as the same station.
pub const REFINE_SAME_HZ: f64 = 20.0;

/// The second pass of the draft (T7.3a): every segment decoded again in `Fixed` mode at its
/// frequency, from a little earlier, so the start of the transmission (which `Multi` loses while
/// it detects the station) is in the text and in `t_start`. One engine (one loaded model) serves
/// all segments.
pub struct Refiner {
    engine: Engine,
    events: Vec<EngineEvent>,
    rate: u32,
    stamp_at_end: bool,
}

impl Refiner {
    /// A refiner for input at `sample_rate` with `decoder` (loads the model, if any).
    pub fn new(sample_rate: u32, decoder: DecoderKind) -> Result<Self, EngineError> {
        let stamp_at_end = stamps_at_end(&decoder);
        let engine = Engine::new(EngineConfig {
            rtty: None,
            sample_rate,
            mode: Mode::Fixed { freq_hz: 600.0 },
            decoder,
            afc: true,
            emit_spectrum: false,
            capture_features: false,
            context: None,
        })?;
        Ok(Refiner {
            engine,
            events: Vec::new(),
            rate: sample_rate,
            stamp_at_end,
        })
    }

    /// Where the second pass of `segs[i]` starts (file seconds): `REFINE_PREROLL_S` before it,
    /// not before 0 and not before the end of an earlier segment of the same station.
    pub fn preroll_start(segs: &[Segment], i: usize) -> f64 {
        let s = &segs[i];
        let mut t = (s.t_start - REFINE_PREROLL_S).max(0.0);
        for (j, o) in segs.iter().enumerate() {
            if j != i
                && o.t_start < s.t_start
                && (o.freq_hz - s.freq_hz).abs() <= REFINE_SAME_HZ
                && o.t_end <= s.t_start
            {
                t = t.max(o.t_end);
            }
        }
        t
    }

    /// Decodes `audio` (input samples starting at file time `audio_start_s`) at the segment's
    /// frequency and returns the segment with `auto_text`, `text`, `t_start`, `t_end` and `wpm`
    /// from this pass (the transmissions that overlap the segment, joined); `level` and `freq_hz`
    /// are kept. A pass without characters there returns the segment unchanged.
    pub fn refine(&mut self, seg: &Segment, audio: &[f32], audio_start_s: f64) -> Segment {
        self.events.clear();
        self.engine.set_mode(
            Mode::Fixed {
                freq_hz: seg.freq_hz,
            },
            &mut self.events,
        );
        self.events.clear();
        let t0 = self.engine.stream_time_s();
        let mut log = ChanLog {
            stamp_at_end: self.stamp_at_end,
            ..ChanLog::default()
        };
        let to_file = |t: f64| audio_start_s + (t - t0);
        for block in audio.chunks(4096) {
            self.engine.push_audio(block, &mut self.events);
            let wpm = self.engine.channels().first().and_then(|c| c.wpm);
            for e in self.events.drain(..) {
                if let EngineEvent::Char { ch, .. } = e {
                    let ch = DecodedChar {
                        time_s: to_file(ch.time_s),
                        ..ch
                    };
                    log.chars.push((ch, wpm));
                }
            }
        }
        // the channel's last characters come with the flush of a mode change
        let wpm = self.engine.channels().first().and_then(|c| c.wpm);
        self.engine.set_mode(
            Mode::Fixed {
                freq_hz: seg.freq_hz,
            },
            &mut self.events,
        );
        for e in self.events.drain(..) {
            if let EngineEvent::Char { ch, .. } = e {
                let ch = DecodedChar {
                    time_s: to_file(ch.time_s),
                    ..ch
                };
                log.chars.push((ch, wpm));
            }
        }
        log.freq.push((audio_start_s, seg.freq_hz));
        let end_s = audio_start_s + audio.len() as f64 / f64::from(self.rate.max(1));
        let parts: Vec<Segment> = segments_of(&log, end_s)
            .into_iter()
            .filter(|p| p.t_start < seg.t_end && p.t_end > seg.t_start)
            .collect();
        let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
            return seg.clone();
        };
        let text = parts
            .iter()
            .map(|p| p.auto_text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let wpm = mean(parts.iter().filter_map(|p| p.wpm));
        Segment {
            t_start: first.t_start,
            t_end: last.t_end.max(first.t_start + 1e-3),
            freq_hz: seg.freq_hz,
            text: text.clone(),
            auto_text: text,
            status: seg.status.clone(),
            wpm: wpm.or(seg.wpm),
            level: seg.level,
        }
    }
}

/// Duration of a character (its elements and the gaps between them) at `wpm`, seconds.
pub fn char_seconds(token: u8, wpm: f64) -> f64 {
    let units: usize = pattern(token).map_or(0, |p| {
        p.chars()
            .map(|e| if e == '-' { 3 } else { 1 })
            .sum::<usize>()
            + p.len().saturating_sub(1)
    });
    units as f64 * dit_seconds(wpm)
}

/// True for the decoders that stamp a character when it is complete (the neural one: about its
/// end plus 0.1 s); the classic decoder stamps its start. Measured on synthetic scenes (T21.0).
pub fn stamps_at_end(decoder: &DecoderKind) -> bool {
    matches!(decoder, DecoderKind::Neural { .. })
}

/// Start of a transmission with the margin of `annotate` (T21.0), for a decoder that stamps a
/// character when it is complete (about its end plus 0.1 s, [`stamps_at_end`]), so the start of the first character is its
/// time minus its duration at `wpm`; [`ANN_MARGIN_S`] goes before that. Without a speed only the
/// margin is subtracted; never before the start of the file. Measured on synthetic scenes
/// (T20.7): the first character of a transmission came 0.48-0.81 s after the key went down.
pub fn transmission_start(first_char_time: f64, first_token: u8, wpm: Option<f64>) -> f64 {
    let len = wpm
        .filter(|w| *w > 0.0)
        .map_or(0.0, |w| char_seconds(first_token, w));
    (first_char_time - len - ANN_MARGIN_S).max(0.0)
}

fn mean(v: impl Iterator<Item = f64>) -> Option<f64> {
    let (s, n) = v.fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
    (n > 0).then_some(s / n as f64)
}

/// The transmissions of one decoded track, by the rules of `annotate` (`ANN_GAP_S`, `ANN_MIN_CHARS`,
/// `ANN_MARGIN_S`): `chars` with the speed of the channel when each came, `freq` pairs of
/// (time, channel frequency), `level` pairs of (frame time, `4 · feature 6`), all in the same
/// time base as the result; `duration_s` is the end of the recording (the last segment is clipped
/// to it). Used by the wideband tools, which decode every track in `Fixed` mode.
pub fn transmissions_of(
    chars: &[(DecodedChar, Option<f32>)],
    freq: &[(f64, f64)],
    level: &[(f64, f32)],
    duration_s: f64,
    stamp_at_end: bool,
) -> Vec<Segment> {
    let log = ChanLog {
        stamp_at_end,
        chars: chars.to_vec(),
        freq: freq.to_vec(),
        level: level.to_vec(),
        ..ChanLog::default()
    };
    segments_of(&log, duration_s)
}

/// Splits one channel's characters into transmissions (ANN_GAP_S, ANN_MIN_CHARS, ANN_MARGIN_S).
fn segments_of(l: &ChanLog, duration_s: f64) -> Vec<Segment> {
    let mut groups: Vec<Vec<&(DecodedChar, Option<f32>)>> = Vec::new();
    let mut last_t = f64::NEG_INFINITY;
    for c in &l.chars {
        if c.0.token == SPACE {
            if let Some(g) = groups.last_mut() {
                g.push(c);
            }
            continue;
        }
        if groups.is_empty() || c.0.time_s - last_t > ANN_GAP_S {
            groups.push(Vec::new());
        }
        if let Some(g) = groups.last_mut() {
            g.push(c);
        }
        last_t = c.0.time_s;
    }
    let mut out = Vec::new();
    for g in groups {
        let marks: Vec<&(DecodedChar, Option<f32>)> =
            g.iter().copied().filter(|c| c.0.token != SPACE).collect();
        let (Some(first), Some(last)) = (marks.first(), marks.last()) else {
            continue;
        };
        if marks.len() < ANN_MIN_CHARS {
            continue;
        }
        let (t0, t1) = (first.0.time_s, last.0.time_s);
        let wpm = mean(marks.iter().filter_map(|c| c.1.map(f64::from)));
        let last_len = wpm.map_or(0.0, |w| char_seconds(last.0.token, w));
        let t_start = if l.stamp_at_end {
            transmission_start(t0, first.0.token, wpm)
        } else {
            (t0 - ANN_MARGIN_S).max(0.0)
        };
        let t_end = (t1 + last_len + ANN_MARGIN_S).min(duration_s);
        let freq = mean(
            l.freq
                .iter()
                .filter(|f| f.0 >= t0 && f.0 <= t1 + 1.0)
                .map(|f| f.1),
        )
        // no sample inside: the frequency in effect then, i.e. the last one before
        .or_else(|| l.freq.iter().rev().find(|f| f.0 <= t1).map(|f| f.1))
        .or_else(|| l.freq.first().map(|f| f.1))
        .unwrap_or(0.0);
        let level = mean(
            l.level
                .iter()
                .filter(|x| x.0 >= t0 && x.0 <= t1 + last_len)
                .map(|x| f64::from(x.1)),
        );
        let tokens: Vec<u8> = g.iter().map(|c| c.0.token).collect();
        let text = decode(&tokens).trim().to_string();
        out.push(Segment {
            t_start,
            t_end,
            freq_hz: freq,
            text: text.clone(),
            auto_text: text,
            status: "auto".into(),
            wpm,
            level,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn seg(t0: f64, t1: f64, text: &str, status: &str) -> Segment {
        Segment {
            t_start: t0,
            t_end: t1,
            freq_hz: 600.0,
            text: text.into(),
            auto_text: text.into(),
            status: status.into(),
            wpm: Some(25.0),
            level: Some(6.0),
        }
    }

    #[test]
    fn check_finds_bad_times_text_and_status() {
        let good = Annotation {
            file: "a.wav".into(),
            segments: vec![
                seg(1.0, 3.0, "CQ TEST", "auto"),
                seg(2.0, 5.0, "5NN", "verified"),
            ],
        };
        assert!(good.check(10.0).is_empty(), "{:?}", good.check(10.0));
        assert_eq!(good.counts(), ([1, 1, 0], 0));
        let mut bad = good.clone();
        bad.segments[0].t_end = 0.5; // end before start
        bad.segments[1].t_end = 12.0; // past the file
        let p = bad.check(10.0);
        assert!(p.iter().any(|m| m.contains("before t_end")), "{p:?}");
        assert!(p.iter().any(|m| m.contains("outside the file")), "{p:?}");
        let mut bad = good.clone();
        bad.segments[1].t_start = 0.5;
        assert!(bad.check(10.0).iter().any(|m| m.contains("not in order")));
        let mut bad = good.clone();
        bad.segments[0].text = "CQ ~TEST".into();
        assert!(bad.check(10.0).iter().any(|m| m.contains("does not parse")));
        let mut bad = good.clone();
        bad.segments[0].status = "done".into();
        assert!(bad.check(10.0).iter().any(|m| m.contains("unknown status")));
        assert_eq!(bad.counts(), ([0, 1, 0], 1));
        let mut bad = good;
        bad.segments[0].freq_hz = 9000.0;
        assert!(bad.check(10.0).iter().any(|m| m.contains("freq_hz")));
    }

    #[test]
    fn a_file_name_outside_the_directory_is_refused_on_load() {
        let d = cw_testkit::temp_dir().join(format!("cw-ann-file-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("x.ann.json");
        for bad in [
            "/etc/passwd",
            "../x.wav",
            "a/../../x.wav",
            r"..\x.wav",
            r"C:\x.wav",
            r"\\srv\share\x.wav",
            "sub/x.wav",
            "",
        ] {
            let a = Annotation {
                file: bad.into(),
                segments: Vec::new(),
            };
            a.save(&p).unwrap();
            let e = Annotation::load(&p).unwrap_err();
            assert!(matches!(e, AnnError::File(_)), "{bad:?}: {e}");
            assert!(e.to_string().contains("`file`"), "{e}");
        }
        let a = Annotation {
            file: "2026-11-29_1405Z_20m.wav".into(),
            segments: Vec::new(),
        };
        a.save(&p).unwrap();
        assert_eq!(Annotation::load(&p).unwrap(), a);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn save_and_load_round_trip() {
        let a = Annotation {
            file: "x.wav".into(),
            segments: vec![seg(1.0, 2.0, "SP9ABC", "rejected")],
        };
        let p = cw_testkit::temp_dir().join(format!("cw-ann-{}.ann.json", std::process::id()));
        a.save(&p).unwrap();
        assert_eq!(Annotation::load(&p).unwrap(), a);
        std::fs::write(&p, "{").unwrap();
        assert!(Annotation::load(&p).is_err());
        std::fs::remove_file(&p).ok();
    }

    fn ch(c: &str, t: f64) -> (DecodedChar, Option<f32>) {
        let token = if c == " " {
            SPACE
        } else {
            encode(c).unwrap()[0]
        };
        (DecodedChar::new(token, t, 1.0), Some(20.0))
    }

    #[test]
    fn characters_split_into_transmissions() {
        // "CQ K" at 1 s, a 3 s pause, "TEST" at 7 s, then "E" alone (too short) at 15 s
        let mut l = ChanLog {
            freq: vec![(0.0, 610.0), (5.0, 612.0), (9.0, 612.0)],
            level: vec![(1.0, 5.0), (2.0, 7.0), (30.0, 1.0)],
            ..ChanLog::default()
        };
        for (c, t) in [("C", 1.0), ("Q", 1.4), (" ", 1.7), ("K", 1.9)] {
            l.chars.push(ch(c, t));
        }
        for (k, c) in ["T", "E", "S", "T"].iter().enumerate() {
            l.chars.push(ch(c, 7.0 + 0.3 * k as f64));
        }
        l.chars.push(ch("E", 15.0));
        let s = segments_of(&l, 20.0);
        assert_eq!(s.len(), 2, "{s:?}");
        assert_eq!((s[0].text.as_str(), s[1].text.as_str()), ("CQ K", "TEST"));
        assert!((s[0].t_start - 0.5).abs() < 1e-9);
        // K at 20 WPM: -.- = 9 units of 60 ms = 0.54 s, plus the margin
        assert!(
            (s[0].t_end - (1.9 + 0.54 + 0.5)).abs() < 1e-9,
            "{}",
            s[0].t_end
        );
        assert!((s[0].freq_hz - 610.0).abs() < 1e-9);
        assert!((s[0].level.unwrap() - 6.0).abs() < 1e-9);
        assert!((s[1].freq_hz - 612.0).abs() < 1e-9);
        assert_eq!(s[1].status, "auto");
        assert_eq!(s[1].text, s[1].auto_text);
        assert!(s[1].level.is_none(), "no frames in that time");
        assert!((s[1].wpm.unwrap() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn only_the_neural_decoder_stamps_at_the_end() {
        assert!(!stamps_at_end(&DecoderKind::Classic));
        assert!(stamps_at_end(&DecoderKind::Neural {
            model_dir: "m".into()
        }));
    }

    #[test]
    fn transmission_start_backs_up_by_the_first_character() {
        let c = encode("C").unwrap()[0]; // -.-. = 11 units
                                         // 24 WPM: unit 0.05 s, C = 0.55 s; stamped at 10.7 s -> keyed from 10.15 s, margin 0.5 s.
        assert!((transmission_start(10.7, c, Some(24.0)) - 9.65).abs() < 1e-9);
        assert!((char_seconds(c, 24.0) - 0.55).abs() < 1e-9);
        // Without a speed (or with a nonsensical one) only the margin is subtracted; the old
        // rule of `annotate`, so drafts without a speed are unchanged.
        assert!((transmission_start(10.7, c, None) - 10.2).abs() < 1e-9);
        assert!((transmission_start(10.7, c, Some(0.0)) - 10.2).abs() < 1e-9);
        // Never before the start of the file.
        assert_eq!(transmission_start(0.2, c, Some(24.0)), 0.0);
    }

    #[test]
    fn segment_starts_where_the_key_went_down() {
        // A transmission keyed from 30.0 s at 24 WPM: "CQ TE", `C` (0.55 s) is stamped at its
        // end plus 0.1 s = 30.65 s. The draft must start 0.5 s before the key plus the 0.1 s of
        // stamp latency: 29.6 s +- 1 ms (without the correction it would be 30.15 s).
        let key_down = 30.0;
        let mut chars = Vec::new();
        for (c, t) in [
            ("C", 30.65),
            ("Q", 31.6),
            (" ", 31.9),
            ("T", 32.1),
            ("E", 32.4),
        ] {
            let (mut d, _) = ch(c, t);
            d.time_s = t;
            chars.push((d, Some(24.0f32)));
        }
        let s = transmissions_of(&chars, &[(0.0, 600.0)], &[], 60.0, true);
        assert_eq!(s.len(), 1);
        assert!((s[0].t_start - 29.6).abs() < 1e-3, "{}", s[0].t_start);
        assert!((s[0].t_start - (key_down - ANN_MARGIN_S)).abs() < 0.15);
        // a decoder that stamps the start of a character (classic): unchanged, first stamp - margin
        let s = transmissions_of(&chars, &[(0.0, 600.0)], &[], 60.0, false);
        assert!((s[0].t_start - (30.65 - ANN_MARGIN_S)).abs() < 1e-9);
        // the same characters with no speed: the old rule (first stamp minus the margin)
        let no_wpm: Vec<_> = chars.iter().map(|(c, _)| (c.clone(), None)).collect();
        let s = transmissions_of(&no_wpm, &[(0.0, 600.0)], &[], 60.0, true);
        assert!((s[0].t_start - (30.65 - ANN_MARGIN_S)).abs() < 1e-9);
    }

    #[test]
    fn transmissions_of_is_the_annotator_rule_on_given_data() {
        let chars: Vec<(DecodedChar, Option<f32>)> =
            [("C", 1.0), ("Q", 1.4), (" ", 1.7), ("K", 1.9)]
                .iter()
                .map(|&(c, t)| ch(c, t))
                .collect();
        let s = transmissions_of(
            &chars,
            &[(0.0, 610.0)],
            &[(1.0, 5.0), (2.0, 7.0)],
            20.0,
            false,
        );
        let l = ChanLog {
            chars: chars.clone(),
            freq: vec![(0.0, 610.0)],
            level: vec![(1.0, 5.0), (2.0, 7.0)],
            ..ChanLog::default()
        };
        assert_eq!(s, segments_of(&l, 20.0));
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].text, "CQ K");
        assert!(transmissions_of(&[], &[], &[], 5.0, false).is_empty());
    }
}
