//! Statistics of a whole IQ file in one streaming pass: runs of zeros (padding and gaps),
//! clipping and level (T20.2).

use crate::error::IqError;
use crate::iqfile::{IqReader, SampleFormat};
use crate::progress::{no_progress, Flow, Phase, Progress};
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek};

/// A run of exact zero frames at least this long is padding or a gap, not signal.
pub const ZERO_RUN_MIN: u64 = 64;
/// At most this many gaps are listed (the totals count all of them).
pub const MAX_GAPS_LISTED: usize = 1000;
/// Frames read per block.
const BLOCK: usize = 1 << 18;
/// Largest `|I/Q imbalance|` (dB) that is not reported.
pub const BALANCE_WARN_DB: f64 = 1.0;
/// Largest `|correlation of I and Q|` that is not reported.
pub const CORR_WARN: f64 = 0.1;

/// A stretch of zero frames in the middle of the file (lost packets).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gap {
    /// First zero frame.
    pub frame: u64,
    /// Number of zero frames.
    pub frames: u64,
    /// Time of the first zero frame from the start of the file, seconds.
    pub t_s: f64,
}

/// Result of [`file_stats`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileStats {
    /// Zero frames at the start of the file (padding of the first file of a recording).
    pub lead_pad_frames: u64,
    /// Zero frames reaching the end of the file.
    pub trail_pad_frames: u64,
    /// Gaps in the middle (first [`MAX_GAPS_LISTED`]).
    pub gaps: Vec<Gap>,
    /// Number of all gaps.
    pub gap_count: u64,
    /// Frames in all gaps.
    pub gap_frames: u64,
    /// Clipped samples (`S16`: raw value -32768 or 32767; `F32`: |v| >= 1).
    pub clip_samples: u64,
    /// `clip_samples` over all samples.
    pub clip_fraction: f64,
    /// Longest run of consecutive clipped samples (I and Q alternate).
    pub clip_longest_run: u64,
    /// Mean power `10 log10(mean(I² + Q²))` of the frames outside zero runs, dBFS.
    pub rms_dbfs: f64,
    /// `20 log10(max(|I|, |Q|))`, dBFS.
    pub peak_dbfs: f64,
    /// Smallest RMS in 1 s windows, dBFS.
    pub rms_1s_min_dbfs: f64,
    /// Median RMS in 1 s windows, dBFS.
    pub rms_1s_median_dbfs: f64,
    /// Largest RMS in 1 s windows, dBFS.
    pub rms_1s_max_dbfs: f64,
    /// DC component of I (full scale = 1).
    pub dc_i: f64,
    /// DC component of Q.
    pub dc_q: f64,
    /// `10 log10(mean(I²) / mean(Q²))`.
    pub iq_balance_db: f64,
    /// Correlation coefficient of I and Q.
    pub iq_corr: f64,
    /// Things that look wrong.
    pub warnings: Vec<String>,
}

fn db(x: f64) -> f64 {
    if x > 0.0 {
        10.0 * x.log10()
    } else {
        f64::NEG_INFINITY
    }
}

/// Median by selection (not a full sort).
pub fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mid = v.len() / 2;
    let (_, m, _) = v.select_nth_unstable_by(mid, f64::total_cmp);
    *m
}

/// The frame intervals `[start, end)` of leading padding, gaps and trailing padding, sorted.
pub fn zero_intervals(s: &FileStats, frames: u64) -> Vec<(u64, u64)> {
    let mut v = Vec::new();
    if s.lead_pad_frames > 0 {
        v.push((0, s.lead_pad_frames));
    }
    v.extend(s.gaps.iter().map(|g| (g.frame, g.frame + g.frames)));
    if s.trail_pad_frames > 0 {
        v.push((frames - s.trail_pad_frames, frames));
    }
    v
}

/// The gaps (in the middle of the file, as listed in [`FileStats::gaps`]) that overlap the time
/// stretch `[from_s, to_s]` (seconds from the first frame): their number and their total length in
/// seconds (whole gaps, not only the part inside the stretch). T20.18, SPEC §12.9.
pub fn gaps_overlapping(gaps: &[Gap], sample_rate: u32, from_s: f64, to_s: f64) -> (u32, f64) {
    let fs = f64::from(sample_rate);
    let (mut n, mut total) = (0u32, 0.0);
    for g in gaps {
        let (a, b) = (g.frame as f64 / fs, (g.frame + g.frames) as f64 / fs);
        if a < to_s && b > from_s {
            n += 1;
            total += g.frames as f64 / fs;
        }
    }
    (n, total)
}

/// True when `[a, b)` overlaps one of the sorted, disjoint `intervals`.
pub fn overlaps(intervals: &[(u64, u64)], a: u64, b: u64) -> bool {
    let i = intervals.partition_point(|&(_, e)| e <= a);
    intervals.get(i).is_some_and(|&(s, _)| s < b)
}

/// The first seconds of a file are used to set the gain of the conversion (T20.3).
pub const NORMALIZE_SECONDS: f64 = 60.0;
/// The conversion scales the audio so that the file's mean power would be this level (dBFS).
pub const NORMALIZE_TARGET_DBFS: f64 = -20.0;

/// Linear gain of the conversion for a file whose normalisation level is `level_dbfs`:
/// `10^((-20 - L) / 20)`.
pub fn normalization_gain(level_dbfs: f64) -> f64 {
    10f64.powf((NORMALIZE_TARGET_DBFS - level_dbfs) / 20.0)
}

/// A file whose leading padding is followed by less data than this (seconds, frames outside zero
/// runs inside the normalisation stretch) is refused: the level of a few hundred milliseconds of
/// noise is not a gain worth trusting (T20.20, SPEC §12). Files without leading padding keep the
/// older rule (any non-zero frame in the first [`NORMALIZE_SECONDS`] is enough).
pub const NORMALIZE_MIN_SECONDS: f64 = 1.0;

/// Mean power `10 log10(mean(I² + Q²))` (dBFS) of the first `seconds` of the file without the
/// runs of zero frames of [`ZERO_RUN_MIN`] or more ("file normalisation"); `None` when nothing
/// is left. Reads only that stretch. It starts at the first frame of the file, so leading
/// padding counts as a stretch (use [`normalization_level`] to skip it).
pub fn level_of_first<R: Read + Seek>(
    reader: &mut IqReader<R>,
    seconds: f64,
) -> Result<Option<f64>, IqError> {
    let fs = f64::from(reader.meta().sample_rate);
    let last = ((seconds * fs).round().max(0.0) as u64).min(reader.meta().frames);
    Ok(level_between(reader, 0, last)?.0)
}

/// Level (as [`level_of_first`]) of the frames `[start, last)` and the number of frames that
/// were counted (outside runs of [`ZERO_RUN_MIN`] zero frames or more).
fn level_between<R: Read + Seek>(
    reader: &mut IqReader<R>,
    start: u64,
    last: u64,
) -> Result<(Option<f64>, u64), IqError> {
    reader.seek(start)?;
    let mut buf: Vec<(f32, f32)> = Vec::with_capacity(BLOCK);
    let (mut sum, mut n, mut frame, mut run) = (0f64, 0u64, start, 0u64);
    let close = |run: &mut u64, n: &mut u64| {
        if *run < ZERO_RUN_MIN {
            *n += *run;
        }
        *run = 0;
    };
    while frame < last {
        buf.clear();
        let want = ((last - frame) as usize).min(BLOCK);
        if reader.read(&mut buf, want)? == 0 {
            break;
        }
        for &(i, q) in &buf {
            if i == 0.0 && q == 0.0 {
                run += 1;
            } else {
                close(&mut run, &mut n);
                sum += f64::from(i).powi(2) + f64::from(q).powi(2);
                n += 1;
            }
            frame += 1;
        }
    }
    close(&mut run, &mut n);
    Ok(((n > 0).then(|| db(sum / n as f64)), n))
}

/// Frames of leading padding: the run of exact zero frames at the start of the file when it has
/// [`ZERO_RUN_MIN`] frames or more, else 0. The same definition as
/// [`FileStats::lead_pad_frames`], but it stops at the first non-zero frame instead of reading
/// the whole file.
pub fn leading_pad_frames<R: Read + Seek>(reader: &mut IqReader<R>) -> Result<u64, IqError> {
    reader.seek(0)?;
    let mut buf: Vec<(f32, f32)> = Vec::with_capacity(BLOCK);
    let mut zeros = 0u64;
    loop {
        buf.clear();
        if reader.read(&mut buf, BLOCK)? == 0 {
            break;
        }
        match buf.iter().position(|&(i, q)| i != 0.0 || q != 0.0) {
            Some(k) => {
                zeros += k as u64;
                break;
            }
            None => zeros += buf.len() as u64,
        }
    }
    Ok(if zeros >= ZERO_RUN_MIN { zeros } else { 0 })
}

/// The level (dBFS) that sets the gain of the conversion (T20.3, T20.20): the mean power of the
/// first [`NORMALIZE_SECONDS`] of data, counted from the end of the leading padding (if any), without
/// the runs of [`ZERO_RUN_MIN`] zero frames or more. With less data than that after the padding the
/// level of what there is is used, provided it is at least [`NORMALIZE_MIN_SECONDS`] (when there
/// is leading padding); otherwise the error says what is wrong. Files without leading padding
/// give the same level as [`level_of_first`] always did.
pub fn normalization_level<R: Read + Seek>(reader: &mut IqReader<R>) -> Result<f64, IqError> {
    let meta = reader.meta().clone();
    let fs = f64::from(meta.sample_rate);
    let pad = leading_pad_frames(reader)?;
    let last = (pad + (NORMALIZE_SECONDS * fs).round().max(0.0) as u64).min(meta.frames);
    let (level, n) = level_between(reader, pad, last)?;
    let Some(level) = level else {
        return Err(IqError::Invalid(if pad >= meta.frames {
            "no signal in the file: all frames are zero".into()
        } else if pad > 0 {
            format!(
                "no signal after the leading padding of {:.1} s (only zeros)",
                pad as f64 / fs
            )
        } else {
            "no signal in the first minute of the file".into()
        }));
    };
    if pad > 0 && (n as f64) < NORMALIZE_MIN_SECONDS * fs {
        return Err(IqError::Invalid(format!(
            "only {:.2} s of signal after the leading padding of {:.1} s; at least {} s are needed to set the gain",
            n as f64 / fs,
            pad as f64 / fs,
            NORMALIZE_MIN_SECONDS
        )));
    }
    Ok(level)
}

#[derive(Clone)]
struct Windows {
    power: Vec<f64>,
    frames: Vec<i64>,
}

/// Reads the whole file once and returns [`FileStats`].
pub fn file_stats<R: Read + Seek>(reader: &mut IqReader<R>) -> Result<FileStats, IqError> {
    file_stats_progress(reader, &mut no_progress)
}

/// As [`file_stats`], reporting [`Phase::Stats`] after every block; [`Flow::Cancel`] ends the pass with
/// [`IqError::Cancelled`].
pub fn file_stats_progress<R: Read + Seek>(
    reader: &mut IqReader<R>,
    progress: &mut dyn FnMut(Progress) -> Flow,
) -> Result<FileStats, IqError> {
    let meta = reader.meta().clone();
    reader.seek(0)?;
    let mut acc = StatsAccum::new(meta.sample_rate, meta.format);
    let mut buf: Vec<(f32, f32)> = Vec::with_capacity(BLOCK);
    loop {
        buf.clear();
        if reader.read(&mut buf, BLOCK)? == 0 {
            break;
        }
        acc.push(&buf);
        if progress(Progress {
            phase: Phase::Stats,
            done: acc.frames(),
            total: meta.frames,
        }) == Flow::Cancel
        {
            return Err(IqError::Cancelled);
        }
    }
    Ok(acc.finish())
}

/// The streaming form of [`file_stats`]: frames are pushed in order, in pieces of any size, and the result does not
/// depend on the pieces (T43.3b: the pyramid builds its rows and these statistics in one pass over the file).
#[derive(Clone)]
pub struct StatsAccum {
    fs: u64,
    clip_level: f32,
    win: Windows,
    runs: Vec<(u64, u64)>,
    run_start: u64,
    run_len: u64,
    frame: u64,
    sums: [f64; 5],
    peak: f32,
    clip: u64,
    clip_run: u64,
    clip_longest: u64,
}

impl StatsAccum {
    /// Starts the statistics of a file of this sample rate and format.
    pub fn new(sample_rate: u32, format: SampleFormat) -> Self {
        StatsAccum {
            fs: u64::from(sample_rate).max(1),
            clip_level: match format {
                SampleFormat::S16 => 32767.0f32 / 32768.0,
                SampleFormat::S24 => 8_388_607.0f32 / 8_388_608.0,
                SampleFormat::F32 => 1.0,
            },
            win: Windows {
                power: Vec::new(),
                frames: Vec::new(),
            },
            runs: Vec::new(),
            run_start: 0,
            run_len: 0,
            frame: 0,
            sums: [0.0; 5],
            peak: 0.0,
            clip: 0,
            clip_run: 0,
            clip_longest: 0,
        }
    }

    /// Frames pushed so far.
    pub fn frames(&self) -> u64 {
        self.frame
    }

    fn close_run(&mut self) {
        let (start, len) = (self.run_start, self.run_len);
        if len >= ZERO_RUN_MIN {
            self.runs.push((start, len));
            // Frames of the run do not count in the windows they fall in.
            let (mut f, end) = (start, start + len);
            while f < end {
                let w = (f / self.fs) as usize;
                let wend = ((w as u64 + 1) * self.fs).min(end);
                if let Some(c) = self.win.frames.get_mut(w) {
                    *c -= (wend - f) as i64;
                }
                f = wend;
            }
        }
        self.run_len = 0;
    }

    /// Takes the next frames of the file.
    pub fn push(&mut self, frames: &[(f32, f32)]) {
        for &(i, q) in frames {
            let w = (self.frame / self.fs) as usize;
            if w >= self.win.power.len() {
                self.win.power.push(0.0);
                self.win.frames.push(0);
            }
            let (id, qd) = (f64::from(i), f64::from(q));
            let p = id * id + qd * qd;
            self.win.power[w] += p;
            self.win.frames[w] += 1;
            self.sums[0] += id;
            self.sums[1] += qd;
            self.sums[2] += id * id;
            self.sums[3] += qd * qd;
            self.sums[4] += id * qd;
            let (ai, aq) = (i.abs(), q.abs());
            self.peak = self.peak.max(ai).max(aq);
            for a in [ai, aq] {
                if a >= self.clip_level {
                    self.clip += 1;
                    self.clip_run += 1;
                    self.clip_longest = self.clip_longest.max(self.clip_run);
                } else {
                    self.clip_run = 0;
                }
            }
            if i == 0.0 && q == 0.0 {
                if self.run_len == 0 {
                    self.run_start = self.frame;
                }
                self.run_len += 1;
            } else if self.run_len > 0 {
                self.close_run();
            }
            self.frame += 1;
        }
    }

    /// Ends the file and returns its statistics.
    pub fn finish(mut self) -> FileStats {
        if self.run_len > 0 {
            self.close_run();
        }
        let fs = self.fs;
        let [sum_i, sum_q, sum_ii, sum_qq, sum_iq] = self.sums;
        let (peak, clip, clip_longest) = (self.peak, self.clip, self.clip_longest);
        let (win, runs) = (self.win, self.runs);
        let total = self.frame;
        let mut lead = 0;
        let mut trail = 0;
        let mut gaps = Vec::new();
        let (mut gap_count, mut gap_frames) = (0u64, 0u64);
        let mut excluded = 0u64;
        for &(start, len) in &runs {
            excluded += len;
            if start == 0 {
                lead = len;
            } else if start + len == total {
                trail = len;
            } else {
                gap_count += 1;
                gap_frames += len;
                if gaps.len() < MAX_GAPS_LISTED {
                    gaps.push(Gap {
                        frame: start,
                        frames: len,
                        t_s: start as f64 / fs as f64,
                    });
                }
            }
        }
        let eff = (total - excluded) as f64;
        let mean = |s: f64| if eff > 0.0 { s / eff } else { 0.0 };
        let (mi, mq) = (mean(sum_i), mean(sum_q));
        let (pi, pq) = (mean(sum_ii), mean(sum_qq));
        let cov = mean(sum_iq) - mi * mq;
        let (vi, vq) = (pi - mi * mi, pq - mq * mq);
        let corr = if vi > 0.0 && vq > 0.0 {
            cov / (vi * vq).sqrt()
        } else {
            0.0
        };
        let mut wr: Vec<f64> = win
            .power
            .iter()
            .zip(&win.frames)
            .filter(|&(_, &n)| n > 0)
            .map(|(&p, &n)| db(p / n as f64))
            .collect();
        let (wmin, wmax) = wr.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, &v| {
            (a.0.min(v), a.1.max(v))
        });
        let wmed = median(&mut wr);
        let balance = db(pi / pq);
        let peak_db = 20.0 * f64::from(peak).log10();
        let mut warnings = Vec::new();
        if balance.abs() > BALANCE_WARN_DB {
            warnings.push(format!(
                "I and Q levels differ by {balance:.2} dB (more than {BALANCE_WARN_DB} dB)"
            ));
        }
        if corr.abs() > CORR_WARN {
            warnings.push(format!(
                "I and Q are correlated (rho = {corr:.3}); swapped or mirrored channels?"
            ));
        }
        if clip > 0 {
            warnings.push(format!(
                "{clip} clipped sample(s), longest run {clip_longest}"
            ));
        }
        if gap_count > 0 {
            warnings.push(format!(
                "{gap_count} gap(s) of zeros, {gap_frames} frames in all"
            ));
        }
        FileStats {
            lead_pad_frames: lead,
            trail_pad_frames: trail,
            gaps,
            gap_count,
            gap_frames,
            clip_samples: clip,
            clip_fraction: if total > 0 {
                clip as f64 / (2 * total) as f64
            } else {
                0.0
            },
            clip_longest_run: clip_longest,
            rms_dbfs: db(pi + pq),
            peak_dbfs: peak_db,
            rms_1s_min_dbfs: wmin,
            rms_1s_median_dbfs: wmed,
            rms_1s_max_dbfs: wmax,
            dc_i: mi,
            dc_q: mq,
            iq_balance_db: balance,
            iq_corr: corr,
            warnings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iqfile::{IqHeader, IqWriter};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    pub(crate) fn tmpdir(name: &str) -> PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-wide-stats-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    pub(crate) fn write(path: &std::path::Path, fs: u32, format: SampleFormat, x: &[(f32, f32)]) {
        let spec = IqHeader {
            sample_rate: fs,
            format,
            center_hz: Some(7_048_000.0),
            start_unix: Some(1_795_824_000.0),
        };
        let mut w = IqWriter::create(path, &spec, BTreeMap::new()).unwrap();
        w.write(x).unwrap();
        w.finish().unwrap();
    }

    fn noise(n: usize, sigma: f64, seed: u64) -> Vec<(f32, f32)> {
        let mut r = cw_core::rng::Rng::from_seed(seed);
        (0..n)
            .map(|_| ((sigma * r.normal()) as f32, (sigma * r.normal()) as f32))
            .collect()
    }

    #[test]
    fn gap_and_padding_are_found_and_excluded_from_level() {
        let d = tmpdir("gap");
        let p = d.join("a.wav");
        let sigma = 0.01;
        let mut x = noise(1_000_000, sigma, 1);
        for f in x.iter_mut().skip(500_000).take(360) {
            *f = (0.0, 0.0);
        }
        for f in x.iter_mut().take(30_000) {
            *f = (0.0, 0.0);
        }
        for f in x.iter_mut().skip(990_000) {
            *f = (0.0, 0.0);
        }
        write(&p, 100_000, SampleFormat::F32, &x);
        let s = file_stats(&mut IqReader::open(&p).unwrap()).unwrap();
        assert_eq!(s.lead_pad_frames, 30_000);
        assert_eq!(s.trail_pad_frames, 10_000);
        assert_eq!(s.gap_count, 1);
        assert_eq!(s.gaps[0].frame, 500_000);
        assert_eq!(s.gaps[0].frames, 360);
        assert!((s.gaps[0].t_s - 5.0).abs() < 1e-9);
        let want = 10.0 * (2.0 * sigma * sigma).log10();
        assert!((s.rms_dbfs - want).abs() < 0.1, "{} vs {want}", s.rms_dbfs);
        let iv = zero_intervals(&s, 1_000_000);
        assert_eq!(iv.len(), 3);
        assert!(overlaps(&iv, 499_000, 500_001));
        assert!(!overlaps(&iv, 100_000, 400_000));
        assert!(overlaps(&iv, 29_999, 30_100));
        assert!(!overlaps(&iv, 30_000, 31_000));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn short_zero_runs_are_signal() {
        let d = tmpdir("short");
        let p = d.join("a.wav");
        let mut x = noise(10_000, 0.01, 2);
        for f in x.iter_mut().skip(5000).take(63) {
            *f = (0.0, 0.0);
        }
        write(&p, 20_000, SampleFormat::F32, &x);
        let s = file_stats(&mut IqReader::open(&p).unwrap()).unwrap();
        assert_eq!(s.gap_count, 0);
        assert_eq!(s.lead_pad_frames + s.trail_pad_frames, 0);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn clipping_is_counted_for_s16() {
        let d = tmpdir("clip");
        let p = d.join("a.wav");
        let mut x = noise(50_000, 0.01, 3);
        for (k, f) in x.iter_mut().enumerate().take(500) {
            // 1000 clipped samples: I and Q of 500 frames, alternating signs
            let v = if k % 2 == 0 { 32767.0 / 32768.0 } else { -1.0 };
            *f = (v, v);
        }
        write(&p, 20_000, SampleFormat::S16, &x);
        let s = file_stats(&mut IqReader::open(&p).unwrap()).unwrap();
        assert_eq!(s.clip_samples, 1000);
        assert_eq!(s.clip_longest_run, 1000);
        assert!((s.clip_fraction - 1000.0 / 100_000.0).abs() < 1e-12);
        assert!(s.peak_dbfs > -0.01 && s.peak_dbfs <= 0.0);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn clipping_is_counted_for_s24_at_its_own_full_scale() {
        let d = tmpdir("clip24");
        let p = d.join("a.wav");
        let mut x = noise(50_000, 0.01, 3);
        for (k, f) in x.iter_mut().enumerate().take(500) {
            // the largest and the smallest 24-bit value, both clip; a value one step lower does not
            let v = if k % 2 == 0 {
                8_388_607.0 / 8_388_608.0
            } else {
                -1.0
            };
            *f = (v, 8_388_606.0 / 8_388_608.0);
        }
        write(&p, 20_000, SampleFormat::S24, &x);
        let s = file_stats(&mut IqReader::open(&p).unwrap()).unwrap();
        assert_eq!(s.clip_samples, 500);
        assert_eq!(s.clip_longest_run, 1);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn level_balance_and_correlation() {
        let d = tmpdir("level");
        let p = d.join("a.wav");
        let mut x = noise(40_000, 0.02, 4);
        for f in x.iter_mut() {
            f.0 = f.0 * 1.5 + 0.05; // louder I with a DC offset
        }
        write(&p, 20_000, SampleFormat::F32, &x);
        let s = file_stats(&mut IqReader::open(&p).unwrap()).unwrap();
        assert!((s.dc_i - 0.05).abs() < 1e-3 && s.dc_q.abs() < 1e-3);
        assert!(s.iq_balance_db > 3.0, "{}", s.iq_balance_db);
        assert!(s.warnings.iter().any(|w| w.contains("differ")));
        // Q = I: correlated.
        let y: Vec<(f32, f32)> = x.iter().map(|&(i, _)| (i, i)).collect();
        write(&p, 20_000, SampleFormat::F32, &y);
        let s = file_stats(&mut IqReader::open(&p).unwrap()).unwrap();
        assert!(s.iq_corr > 0.99);
        assert!(s.warnings.iter().any(|w| w.contains("correlated")));
        assert!(
            s.rms_1s_min_dbfs <= s.rms_1s_median_dbfs && s.rms_1s_median_dbfs <= s.rms_1s_max_dbfs
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn normalisation_level_skips_padding_and_gain_follows_the_formula() {
        let d = tmpdir("norm");
        let p = d.join("a.wav");
        let mut x = noise(60_000, 0.01, 6);
        for f in x.iter_mut().take(10_000) {
            *f = (0.0, 0.0);
        }
        write(&p, 20_000, SampleFormat::F32, &x);
        let mut r = IqReader::open(&p).unwrap();
        let l = level_of_first(&mut r, 60.0).unwrap().unwrap();
        let want = 10.0 * (2.0f64 * 0.01 * 0.01).log10();
        assert!((l - want).abs() < 0.1, "{l} vs {want}");
        // only the first 1 s (20 000 frames, half of it padding)
        let l1 = level_of_first(&mut r, 1.0).unwrap().unwrap();
        assert!((l1 - want).abs() < 0.2);
        assert!((20.0 * normalization_gain(-40.0).log10() - 20.0).abs() < 1e-9);
        assert!((normalization_gain(-20.0) - 1.0).abs() < 1e-12);
        let z = vec![(0.0f32, 0.0f32); 100];
        write(&p, 20_000, SampleFormat::F32, &z);
        let mut r = IqReader::open(&p).unwrap();
        assert!(level_of_first(&mut r, 1.0).unwrap().is_none());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn leading_padding_is_skipped_by_the_normalisation_level() {
        // T20.20: a 954 s padding at a low rate, then 80 s of noise
        // that is quiet in its first 70 s and loud after, then 5 s of zeros (trailing padding).
        let d = tmpdir("leadpad");
        let p = d.join("a.wav");
        let fs = 1000u32;
        let mut x = vec![(0.0f32, 0.0f32); 954 * fs as usize];
        x.extend(noise(70 * fs as usize, 0.01, 1));
        x.extend(noise(10 * fs as usize, 0.1, 2));
        x.extend(vec![(0.0f32, 0.0f32); 5 * fs as usize]);
        write(&p, fs, SampleFormat::F32, &x);
        let mut r = IqReader::open(&p).unwrap();
        assert_eq!(leading_pad_frames(&mut r).unwrap(), 954 * u64::from(fs));
        // the definition of `file_stats`
        assert_eq!(
            file_stats(&mut r).unwrap().lead_pad_frames,
            954 * u64::from(fs)
        );
        // the old function sees only the padding
        assert!(level_of_first(&mut r, 60.0).unwrap().is_none());
        // the new one takes the first 60 s of data: the quiet part only
        let l = normalization_level(&mut r).unwrap();
        let want = 10.0 * (2.0f64 * 0.01 * 0.01).log10();
        assert!((l - want).abs() < 0.1, "{l} vs {want}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn normalisation_level_of_a_file_without_padding_is_the_old_one() {
        let d = tmpdir("nopad");
        let p = d.join("a.wav");
        let mut x = noise(30_000, 0.02, 3);
        // a short run (< ZERO_RUN_MIN) and a gap inside the stretch change nothing
        for f in x.iter_mut().skip(100).take(10) {
            *f = (0.0, 0.0);
        }
        for f in x.iter_mut().skip(5_000).take(2_000) {
            *f = (0.0, 0.0);
        }
        write(&p, 20_000, SampleFormat::F32, &x);
        let mut r = IqReader::open(&p).unwrap();
        assert_eq!(leading_pad_frames(&mut r).unwrap(), 0);
        let old = level_of_first(&mut r, NORMALIZE_SECONDS).unwrap().unwrap();
        let new = normalization_level(&mut r).unwrap();
        assert_eq!(old.to_bits(), new.to_bits());
        // a run shorter than ZERO_RUN_MIN at the start is not padding
        let mut y = noise(30_000, 0.02, 3);
        for f in y.iter_mut().take(ZERO_RUN_MIN as usize - 1) {
            *f = (0.0, 0.0);
        }
        write(&p, 20_000, SampleFormat::F32, &y);
        let mut r = IqReader::open(&p).unwrap();
        assert_eq!(leading_pad_frames(&mut r).unwrap(), 0);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn less_than_a_minute_of_data_after_the_padding_uses_what_there_is() {
        let d = tmpdir("shortdata");
        let p = d.join("a.wav");
        let fs = 1000u32;
        // 10 s of padding, then exactly the minimum of data, with a gap in the middle that does not count
        let n = (NORMALIZE_MIN_SECONDS * f64::from(fs)) as usize;
        let mut x = vec![(0.0f32, 0.0f32); 10 * fs as usize];
        x.extend(noise(n + 200, 0.01, 4));
        let len = x.len();
        for f in x[len - 100 - 100..len - 100].iter_mut() {
            *f = (0.0, 0.0);
        }
        write(&p, fs, SampleFormat::F32, &x);
        let mut r = IqReader::open(&p).unwrap();
        let l = normalization_level(&mut r).unwrap();
        let want = 10.0 * (2.0f64 * 0.01 * 0.01).log10();
        assert!((l - want).abs() < 0.3, "{l} vs {want}");
        // one frame less than the minimum is refused, with a message that says why
        let mut y = vec![(0.0f32, 0.0f32); 10 * fs as usize];
        y.extend(noise(n - 1, 0.01, 4));
        write(&p, fs, SampleFormat::F32, &y);
        let mut r = IqReader::open(&p).unwrap();
        let e = normalization_level(&mut r).unwrap_err().to_string();
        assert!(
            e.contains("leading padding") && e.contains("at least"),
            "{e}"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_file_of_zeros_is_a_readable_error() {
        let d = tmpdir("allzeros");
        let p = d.join("a.wav");
        write(&p, 1000, SampleFormat::F32, &vec![(0.0f32, 0.0f32); 90_000]);
        let mut r = IqReader::open(&p).unwrap();
        let e = normalization_level(&mut r).unwrap_err().to_string();
        assert!(e.contains("all frames are zero"), "{e}");
        // padding followed by zeros that are a gap/trailing padding, not data
        let mut x = vec![(0.0f32, 0.0f32); 100];
        x.extend(noise(3, 0.01, 5)); // three frames of signal: far below the minimum
        x.extend(vec![(0.0f32, 0.0f32); 1000]);
        write(&p, 1000, SampleFormat::F32, &x);
        let mut r = IqReader::open(&p).unwrap();
        let e = normalization_level(&mut r).unwrap_err().to_string();
        assert!(e.contains("only 0.00 s of signal"), "{e}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn median_of_values() {
        assert_eq!(median(&mut [3.0, 1.0, 2.0]), 2.0);
        assert!(median(&mut []).is_nan());
    }
}
