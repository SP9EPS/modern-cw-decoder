//! Recording in segments of a fixed length with the UTC start in each file name (T14.6).
//!
//! For recordings of many hours (a contest weekend): one WAV file per segment, so a full disk or
//! a broken file costs one segment, and `segments.jsonl` lists the files with their UTC start.
//! The library never reads the clock: the caller passes the UTC time to [`SegmentedRecorder::write`].

use crate::error::EngineError;
use crate::recorder::Recorder;
use crate::utc::{utc_iso, utc_stamp};
use cw_dsp::resample::Resampler;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Name of the segment list in the output directory.
pub const SEGMENTS_FILE: &str = "segments.jsonl";
/// Sample rate of the files unless `native` is asked for (the decoder's rate, SPEC §6).
const FILE_RATE: u32 = 8000;

/// One line of `segments.jsonl`, written when the segment is opened. The fields keep this order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SegmentRecord {
    /// File name inside the output directory.
    pub file: String,
    /// UTC of the segment's first sample as the caller told it (Unix seconds).
    pub start_unix_s: f64,
    /// The same, whole seconds, ISO 8601.
    pub utc: String,
    /// Sample rate of the file.
    pub sample_rate: u32,
    /// Nominal samples per segment; the last segment is shorter (its WAV header says by how much).
    pub segment_samples: u64,
}

fn rec_err<E: std::fmt::Display>(e: E) -> EngineError {
    EngineError::Recording(e.to_string())
}

/// Writes the input to consecutive WAV files of `segment_s` seconds each.
pub struct SegmentedRecorder {
    dir: PathBuf,
    prefix: String,
    file_rate: u32,
    segment_samples: u64,
    resampler: Option<Resampler>,
    scratch: Vec<f32>,
    current: Option<Recorder>,
    in_segment: u64,
    since_flush: u64,
    list: File,
    records: Vec<SegmentRecord>,
}

impl SegmentedRecorder {
    /// Prepares recording into `dir` (created if missing) as `{prefix}-{UTC}.wav`.
    /// `native` keeps the input rate; otherwise the files are 8 kHz (the decoder's own
    /// resampler, as in [`Recorder::create_8k`]). A segment holds `round(segment_s · file rate)`
    /// samples, counted after resampling, so the split does not depend on any clock. `prefix`
    /// must be non-empty and made of letters, digits, `_` and `-`.
    pub fn new(
        dir: &Path,
        prefix: &str,
        input_rate: u32,
        native: bool,
        segment_s: f64,
    ) -> Result<Self, EngineError> {
        if prefix.is_empty()
            || !prefix
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(EngineError::Recording(format!(
                "prefix '{prefix}' must be non-empty letters, digits, '_' or '-'"
            )));
        }
        let file_rate = if native { input_rate } else { FILE_RATE };
        let segment_samples = (segment_s * f64::from(file_rate)).round();
        if !(segment_s.is_finite() && segment_samples >= 1.0) {
            return Err(EngineError::Recording(format!(
                "segment length {segment_s} s is too short"
            )));
        }
        let resampler = if native || input_rate == FILE_RATE {
            None
        } else {
            Some(Resampler::new(input_rate).map_err(rec_err)?)
        };
        std::fs::create_dir_all(dir).map_err(rec_err)?;
        let list = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(SEGMENTS_FILE))
            .map_err(rec_err)?;
        Ok(SegmentedRecorder {
            dir: dir.to_path_buf(),
            prefix: prefix.to_string(),
            file_rate,
            segment_samples: segment_samples as u64,
            resampler,
            scratch: Vec::new(),
            current: None,
            in_segment: 0,
            since_flush: 0,
            list,
            records: Vec::new(),
        })
    }

    /// Sample rate of the files.
    pub fn file_rate(&self) -> u32 {
        self.file_rate
    }

    /// The segments opened so far.
    pub fn segments(&self) -> &[SegmentRecord] {
        &self.records
    }

    /// Appends samples. `now_unix_s` is the UTC time of this call; it names and dates a segment
    /// only when this call opens one (the first samples of a segment are the ones in `samples`).
    pub fn write(&mut self, samples: &[f32], now_unix_s: f64) -> Result<(), EngineError> {
        if let Some(rs) = &mut self.resampler {
            self.scratch.clear();
            rs.process(samples, &mut self.scratch);
            let data = std::mem::take(&mut self.scratch);
            let r = self.feed(&data, now_unix_s);
            self.scratch = data;
            return r;
        }
        self.feed(samples, now_unix_s)
    }

    fn feed(&mut self, mut data: &[f32], now_unix_s: f64) -> Result<(), EngineError> {
        while !data.is_empty() {
            if self.current.is_none() {
                self.open(now_unix_s)?;
            }
            let room = (self.segment_samples - self.in_segment) as usize;
            let n = room.min(data.len());
            if let Some(rec) = self.current.as_mut() {
                rec.write(&data[..n])?;
                self.since_flush += n as u64;
                if self.since_flush >= u64::from(self.file_rate) {
                    rec.flush()?; // header up to date: a killed process loses at most a second
                    self.since_flush = 0;
                }
            }
            self.in_segment += n as u64;
            data = &data[n..];
            if self.in_segment >= self.segment_samples {
                if let Some(rec) = self.current.take() {
                    rec.finish()?;
                }
            }
        }
        Ok(())
    }

    fn open(&mut self, now_unix_s: f64) -> Result<(), EngineError> {
        if !now_unix_s.is_finite() || now_unix_s < 0.0 {
            return Err(EngineError::Recording(format!(
                "invalid UTC time {now_unix_s}"
            )));
        }
        let stamp = utc_stamp(now_unix_s.floor() as u64);
        let mut name = format!("{}-{stamp}.wav", self.prefix);
        let mut n = 2;
        while self.dir.join(&name).exists() {
            if n > 1000 {
                return Err(EngineError::Recording(format!(
                    "too many files named {}-{stamp}",
                    self.prefix
                )));
            }
            name = format!("{}-{stamp}-{n}.wav", self.prefix);
            n += 1;
        }
        let rec = Recorder::create(&self.dir.join(&name), self.file_rate)?;
        let record = SegmentRecord {
            file: name,
            start_unix_s: now_unix_s,
            utc: utc_iso(now_unix_s.floor() as u64),
            sample_rate: self.file_rate,
            segment_samples: self.segment_samples,
        };
        let mut line = serde_json::to_string(&record).map_err(rec_err)?;
        line.push('\n');
        self.list.write_all(line.as_bytes()).map_err(rec_err)?;
        self.list.flush().map_err(rec_err)?;
        self.records.push(record);
        self.current = Some(rec);
        self.in_segment = 0;
        self.since_flush = 0;
        Ok(())
    }

    /// Finalises the open segment (if any) and returns the segments written. The part of the
    /// input still held back by the resampler (a few milliseconds) is not written, as in
    /// [`Recorder`].
    pub fn finish(mut self) -> Result<Vec<SegmentRecord>, EngineError> {
        if let Some(rec) = self.current.take() {
            rec.finish()?;
        }
        Ok(std::mem::take(&mut self.records))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::read_wav;

    fn tmpdir(name: &str) -> PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-engine-seg-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        d
    }

    fn tone(rate: u32, seconds: f64) -> Vec<f32> {
        (0..(seconds * f64::from(rate)) as usize)
            .map(|i| {
                (0.7 * (2.0 * std::f64::consts::PI * 700.0 * i as f64 / f64::from(rate)).sin())
                    as f32
            })
            .collect()
    }

    fn feed_blocks(r: &mut SegmentedRecorder, x: &[f32], block: usize, t0: f64, rate: u32) {
        for (i, b) in x.chunks(block).enumerate() {
            let now = t0 + (i * block) as f64 / f64::from(rate);
            r.write(b, now).unwrap();
        }
    }

    #[test]
    fn segments_joined_equal_one_recording_and_have_the_nominal_length() {
        let rate = 48_000;
        let x = tone(rate, 7.3);
        // one file, as `record` made before segments
        let whole = tmpdir("whole").with_extension("wav");
        let mut r = Recorder::create_8k(&whole, rate).unwrap();
        for b in x.chunks(1000) {
            r.write(b).unwrap();
        }
        r.finish().unwrap();
        let (want, _) = read_wav(&whole).unwrap();
        std::fs::remove_file(&whole).ok();
        // segments of 2 s, whatever the block size
        for block in [1000, 4096, 777] {
            let d = tmpdir(&format!("join{block}"));
            let mut s = SegmentedRecorder::new(&d, "rec", rate, false, 2.0).unwrap();
            feed_blocks(&mut s, &x, block, 1_795_824_000.0, rate);
            let segs = s.finish().unwrap();
            let mut got = Vec::new();
            for (i, seg) in segs.iter().enumerate() {
                let (y, sr) = read_wav(&d.join(&seg.file)).unwrap();
                assert_eq!(sr, 8000);
                if i + 1 < segs.len() {
                    assert_eq!(y.len(), 16_000, "segment {i} has the nominal length");
                }
                got.extend(y);
            }
            assert!(segs.len() >= 3 && segs.len() <= 4, "{}", segs.len());
            assert_eq!(got.len(), want.len(), "block {block}");
            assert_eq!(got, want, "block {block}: bit for bit");
            std::fs::remove_dir_all(&d).ok();
        }
    }

    #[test]
    fn native_rate_keeps_the_input_within_quantisation() {
        let rate = 12_000;
        let x = tone(rate, 3.0);
        let d = tmpdir("native");
        let mut s = SegmentedRecorder::new(&d, "n", rate, true, 1.0).unwrap();
        assert_eq!(s.file_rate(), rate);
        feed_blocks(&mut s, &x, 500, 100.0, rate);
        let segs = s.finish().unwrap();
        assert_eq!(segs.len(), 3);
        let mut got = Vec::new();
        for seg in &segs {
            let (y, sr) = read_wav(&d.join(&seg.file)).unwrap();
            assert_eq!(sr, rate);
            assert_eq!(y.len(), 12_000);
            got.extend(y);
        }
        for (a, b) in x.iter().zip(&got) {
            assert!((a - b).abs() <= 1.5 / 32767.0, "{a} vs {b}");
        }
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn names_carry_the_utc_start_and_clash_gets_a_suffix() {
        let d = tmpdir("names");
        let mut s = SegmentedRecorder::new(&d, "cqww", 8000, false, 1.0).unwrap();
        // 29 February 2024 23:59:59.4 UTC; the second segment opens a second later
        let x = tone(8000, 2.0);
        s.write(&x[..8000], 1_709_251_199.4).unwrap();
        s.write(&x[8000..], 1_709_251_200.4).unwrap();
        // the same second again: a clash
        s.write(&x[..8000], 1_709_251_200.9).unwrap();
        let segs = s.finish().unwrap();
        let names: Vec<_> = segs.iter().map(|s| s.file.as_str()).collect();
        assert_eq!(
            names,
            [
                "cqww-20240229-235959.wav",
                "cqww-20240301-000000.wav",
                "cqww-20240301-000000-2.wav"
            ]
        );
        assert_eq!(segs[0].utc, "2024-02-29T23:59:59Z");
        assert!((segs[0].start_unix_s - 1_709_251_199.4).abs() < 1e-9);
        for n in names {
            assert!(d.join(n).exists(), "{n}");
        }
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn bad_arguments_are_errors() {
        let d = tmpdir("bad");
        for prefix in ["", "a/b", "a b", "..", "ü"] {
            assert!(
                SegmentedRecorder::new(&d, prefix, 8000, false, 1.0).is_err(),
                "{prefix}"
            );
        }
        for len in [0.0, -1.0, f64::NAN, 0.00001] {
            assert!(
                SegmentedRecorder::new(&d, "r", 8000, false, len).is_err(),
                "{len}"
            );
        }
        assert!(SegmentedRecorder::new(&d, "r", 7777, false, 1.0).is_err()); // rate the decoder rejects
        let mut s = SegmentedRecorder::new(&d, "r", 8000, false, 1.0).unwrap();
        assert!(s.write(&[0.0; 10], f64::NAN).is_err());
        assert!(s.write(&[0.0; 10], -5.0).is_err());
        s.write(&[], f64::NAN).unwrap(); // nothing to write needs no time
                                         // a directory that cannot be created (a file is in the way)
        let f = d.join("file");
        std::fs::write(&f, "x").unwrap();
        assert!(SegmentedRecorder::new(&f.join("sub"), "r", 8000, false, 1.0).is_err());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_list_is_written_when_a_segment_opens_with_a_fixed_field_order() {
        let d = tmpdir("list");
        let mut s = SegmentedRecorder::new(&d, "r", 8000, false, 1.0).unwrap();
        s.write(&tone(8000, 1.5), 1_795_824_000.0).unwrap();
        // before finish: the open segment is already listed
        let text = std::fs::read_to_string(d.join(SEGMENTS_FILE)).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0],
            r#"{"file":"r-20261128-000000.wav","start_unix_s":1795824000.0,"utc":"2026-11-28T00:00:00Z","sample_rate":8000,"segment_samples":8000}"#
        );
        let parsed: Vec<SegmentRecord> = lines
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(parsed.as_slice(), s.segments());
        s.finish().unwrap();
        // a second run in the same directory appends
        let mut s2 = SegmentedRecorder::new(&d, "r", 8000, false, 1.0).unwrap();
        s2.write(&tone(8000, 0.5), 1_795_824_100.0).unwrap();
        s2.finish().unwrap();
        let text = std::fs::read_to_string(d.join(SEGMENTS_FILE)).unwrap();
        assert_eq!(text.lines().count(), 3);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_killed_recording_keeps_all_but_the_last_second() {
        let d = tmpdir("kill");
        let mut s = SegmentedRecorder::new(&d, "k", 8000, false, 3600.0).unwrap();
        let x = tone(8000, 5.3);
        for b in x.chunks(800) {
            s.write(b, 1_795_824_000.0).unwrap();
        }
        let file = d.join(&s.segments()[0].file);
        std::mem::forget(s); // the process is killed: no finish, no drop
        let (y, sr) = read_wav(&file).unwrap();
        assert_eq!(sr, 8000);
        assert!(y.len() >= 4 * 8000 && y.len() <= x.len(), "{}", y.len());
        std::fs::remove_dir_all(&d).ok();
    }
}
