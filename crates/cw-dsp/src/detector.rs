//! Signal detector and track manager (T2.5).

use crate::spectrum::{SPEC_BINS, SPEC_BIN_HZ, SPEC_HOP};

const WARMUP_ROWS: u64 = 96;
/// The rows before the first update after [`Detector::forget`]: the average of about half a second. The noise alone then seldom has a peak three
/// updates in a row, and the operator who changed the band does not wait three seconds.
const FORGET_WARMUP_ROWS: u64 = 16;
const SIMPLE_AVG_ROWS: u64 = 66;
const EXP_ALPHA: f64 = 0.015;
const UPDATE_EVERY: u64 = 4;
const FLOOR_HALF: usize = 32;
const PEAK_HALF: usize = 3;

/// Detector settings.
#[derive(Clone, Debug)]
pub struct DetectorConfig {
    /// Lowest detected frequency.
    pub min_hz: f64,
    /// Highest detected frequency.
    pub max_hz: f64,
    /// Peak-to-floor threshold in dB (tunable, 4..=6).
    pub threshold_db: f64,
    /// Minimum separation of candidates in Hz.
    pub min_separation_hz: f64,
    /// Maximum distance for matching a candidate to a track.
    pub match_hz: f64,
    /// Hits needed to confirm a track.
    pub confirm_hits: u32,
    /// Updates within which confirmation must happen.
    pub confirm_window: u32,
    /// Confirmed tracks not seen for this long are dropped.
    pub drop_after_s: f64,
    /// Maximum number of confirmed tracks.
    pub max_tracks: usize,
}

impl Default for DetectorConfig {
    fn default() -> Self {
        DetectorConfig {
            min_hz: 200.0,
            max_hz: 3500.0,
            threshold_db: 4.5,
            min_separation_hz: 25.0,
            match_hz: 20.0,
            confirm_hits: 3,
            confirm_window: 8,
            drop_after_s: 15.0,
            max_tracks: 16,
        }
    }
}

/// A detected signal.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// Unique, increasing id; never reused.
    pub id: u32,
    /// Frequency in Hz.
    pub freq_hz: f64,
    /// Averaged-power-to-floor ratio in dB at the last detection.
    pub snr_db: f32,
    /// Whether the track is confirmed.
    pub confirmed: bool,
    /// Time of the last detection in seconds.
    pub last_seen_s: f64,
}

#[derive(Clone)]
struct Internal {
    track: Track,
    /// When it was found, s.
    born_s: f64,
    hits: u32,
    age: u32,
}

/// Detector over the stream of spectrum rows.
#[derive(Clone)]
pub struct Detector {
    cfg: DetectorConfig,
    avg: Vec<f64>,
    /// The rows in the average, and how many of them the first update waits for.
    n: u64,
    warmup_rows: u64,
    tracks: Vec<Internal>,
    confirmed_view: Vec<Track>,
    next_id: u32,
    scratch: Vec<f64>,
    floor: Vec<f64>,
    /// How far below its true place the averaged spectrum lies, Hz: a shift moves it by whole bins only.
    behind_hz: f64,
}

struct Candidate {
    freq: f64,
    snr_db: f64,
}

impl Detector {
    /// Create a detector.
    pub fn new(cfg: DetectorConfig) -> Self {
        Detector {
            cfg,
            avg: vec![0.0; SPEC_BINS],
            n: 0,
            warmup_rows: WARMUP_ROWS,
            tracks: Vec::new(),
            confirmed_view: Vec::new(),
            next_id: 1,
            scratch: Vec::with_capacity(2 * FLOOR_HALF + 1),
            floor: vec![0.0; SPEC_BINS],
            behind_hz: 0.0,
        }
    }

    /// Feed one spectrum row. Returns true when the track list was updated (every 4th row).
    pub fn push_row(&mut self, row_index: u64, power: &[f32]) -> bool {
        self.n += 1;
        let n = self.n;
        for (a, &p) in self.avg.iter_mut().zip(power) {
            let p = f64::from(p);
            if n <= SIMPLE_AVG_ROWS {
                *a += (p - *a) / n as f64;
            } else {
                *a += EXP_ALPHA * (p - *a);
            }
        }
        // the new row lies where it should
        self.behind_hz *= 1.0 - EXP_ALPHA;
        if n <= self.warmup_rows || !n.is_multiple_of(UPDATE_EVERY) {
            return false;
        }
        let now = (SPEC_HOP as u64 * row_index + 512) as f64 / 8000.0;
        self.update(now);
        true
    }

    /// Capacity (bytes) of the internal buffers, including the track lists.
    pub fn debug_buffer_bytes(&self) -> usize {
        (self.avg.capacity() + self.floor.capacity() + self.scratch.capacity()) * 8
            + self.tracks.capacity() * std::mem::size_of::<Internal>()
            + self.confirmed_view.capacity() * std::mem::size_of::<Track>()
    }

    /// Sets the limit of confirmed tracks (T26.1). Takes effect at the next track update: if more
    /// tracks are confirmed than the new limit, the weakest are dropped then.
    pub fn set_max_tracks(&mut self, max_tracks: usize) {
        self.cfg.max_tracks = max_tracks;
    }

    /// Current limit of confirmed tracks.
    pub fn max_tracks(&self) -> usize {
        self.cfg.max_tracks
    }

    /// Shifts everything the detector knows by `delta_hz` (the whole spectrum was shifted, e.g. the radio was retuned): the tracks keep
    /// their ids and move, the averaged spectrum moves by the nearest whole number of bins (the vacated bins take the mean of the
    /// rest), and a track that leaves `min_hz..=max_hz` is dropped. The floor is computed afresh at the next update. What the bins leave
    /// over goes with the next shift: the many small ones of a dial that is turned would otherwise carry the spectrum away from the tracks.
    pub fn shift(&mut self, delta_hz: f64) {
        let bins = ((delta_hz + self.behind_hz) / SPEC_BIN_HZ).round() as i64;
        self.behind_hz += delta_hz - bins as f64 * SPEC_BIN_HZ;
        if bins != 0 {
            let n = self.avg.len() as i64;
            let mean = self.avg.iter().sum::<f64>() / self.avg.len().max(1) as f64;
            let old = self.avg.clone();
            for (k, a) in self.avg.iter_mut().enumerate() {
                let from = k as i64 - bins;
                *a = if (0..n).contains(&from) {
                    old[from as usize]
                } else {
                    mean
                };
            }
        }
        let (lo, hi) = (self.cfg.min_hz, self.cfg.max_hz);
        for t in &mut self.tracks {
            t.track.freq_hz += delta_hz;
        }
        self.tracks.retain(|t| (lo..=hi).contains(&t.track.freq_hz));
        for t in &mut self.confirmed_view {
            t.freq_hz += delta_hz;
        }
        self.confirmed_view
            .retain(|t| (lo..=hi).contains(&t.freq_hz));
    }

    /// Forgets every signal and the averaged spectrum: the radio is somewhere else (another band), and nothing heard so far is there. The ids go on,
    /// and the signals of the new place are confirmed in about a second, not in the three and a half a new detector takes.
    pub fn forget(&mut self) {
        self.avg.fill(0.0);
        (self.n, self.warmup_rows) = (0, FORGET_WARMUP_ROWS);
        self.behind_hz = 0.0;
        self.tracks.clear();
        self.confirmed_view.clear();
    }

    /// The dial of the radio is turned faster than a track can follow: the averaged spectrum begins anew, for in it the signals would stay at the
    /// tones they passed. The tracks stay but those found at `young_s` or later, which can be such a passing signal; new ones are confirmed in about
    /// a second.
    pub fn restart(&mut self, young_s: f64) {
        self.avg.fill(0.0);
        (self.n, self.warmup_rows) = (0, FORGET_WARMUP_ROWS);
        self.behind_hz = 0.0;
        self.tracks.retain(|t| t.born_s < young_s);
        let ids: Vec<u32> = self.tracks.iter().map(|t| t.track.id).collect();
        self.confirmed_view.retain(|t| ids.contains(&t.id));
    }

    /// Confirmed tracks, sorted by frequency.
    pub fn tracks(&self) -> &[Track] {
        &self.confirmed_view
    }

    /// Lower median of `avg` over `k ± FLOOR_HALF` (clipped to `1..=SPEC_BINS - 2`) for every
    /// bin. The window is kept sorted by `f64::total_cmp` and moved one bin at a time, so the
    /// value taken is the same order statistic a selection over a copy of the window gives
    /// (values equal under `total_cmp` have the same bits).
    fn compute_floor(&mut self) {
        let last = SPEC_BINS - 2;
        let (mut lo, mut hi) = (1, (1 + FLOOR_HALF).min(last));
        self.scratch.clear();
        self.scratch.extend_from_slice(&self.avg[lo..=hi]);
        self.scratch.sort_unstable_by(f64::total_cmp);
        for k in 1..=last {
            let new_hi = (k + FLOOR_HALF).min(last);
            while hi < new_hi {
                hi += 1;
                let v = self.avg[hi];
                let at = self.scratch.partition_point(|x| x.total_cmp(&v).is_lt());
                self.scratch.insert(at, v);
            }
            let new_lo = k.saturating_sub(FLOOR_HALF).max(1);
            while lo < new_lo {
                let v = self.avg[lo];
                let at = self.scratch.partition_point(|x| x.total_cmp(&v).is_lt());
                if at < self.scratch.len() {
                    self.scratch.remove(at);
                }
                lo += 1;
            }
            let idx = (self.scratch.len() - 1) / 2; // lower median
            self.floor[k] = self.scratch[idx];
        }
    }

    fn candidates(&mut self) -> Vec<Candidate> {
        self.compute_floor();
        let ratio = 10f64.powf(self.cfg.threshold_db / 10.0);
        let mut cands = Vec::new();
        for k in 2..SPEC_BINS - 2 {
            let hz = k as f64 * SPEC_BIN_HZ;
            if hz < self.cfg.min_hz || hz > self.cfg.max_hz {
                continue;
            }
            let v = self.avg[k];
            if v <= self.floor[k] * ratio || v <= 0.0 {
                continue;
            }
            let lo = k.saturating_sub(PEAK_HALF).max(1);
            let hi = (k + PEAK_HALF).min(SPEC_BINS - 2);
            let is_peak = (lo..=hi).all(|j| {
                if j < k {
                    v > self.avg[j]
                } else {
                    v >= self.avg[j]
                }
            });
            if !is_peak {
                continue;
            }
            let (a, b, c) = (
                self.avg[k - 1].max(1e-30).ln(),
                v.ln(),
                self.avg[k + 1].max(1e-30).ln(),
            );
            let den = a - 2.0 * b + c;
            let delta = if den == 0.0 {
                0.0
            } else {
                (0.5 * (a - c) / den).clamp(-0.5, 0.5)
            };
            cands.push(Candidate {
                freq: (k as f64 + delta) * SPEC_BIN_HZ,
                snr_db: 10.0 * (v / self.floor[k]).log10(),
            });
        }
        cands.sort_by(|x, y| y.snr_db.total_cmp(&x.snr_db));
        let mut accepted: Vec<Candidate> = Vec::new();
        for c in cands {
            if accepted
                .iter()
                .all(|a| (a.freq - c.freq).abs() >= self.cfg.min_separation_hz)
            {
                accepted.push(c);
            }
        }
        accepted
    }

    fn update(&mut self, now: f64) {
        let cands = self.candidates();
        for t in &mut self.tracks {
            if !t.track.confirmed {
                t.age += 1;
            }
        }
        let mut matched = vec![false; self.tracks.len()];
        let mut new_tracks = Vec::new();
        for c in &cands {
            let best = self
                .tracks
                .iter()
                .enumerate()
                .filter(|(i, t)| {
                    !matched[*i] && (t.track.freq_hz - c.freq).abs() <= self.cfg.match_hz
                })
                .min_by(|a, b| {
                    (a.1.track.freq_hz - c.freq)
                        .abs()
                        .total_cmp(&(b.1.track.freq_hz - c.freq).abs())
                })
                .map(|(i, _)| i);
            match best {
                Some(i) => {
                    matched[i] = true;
                    let t = &mut self.tracks[i];
                    t.track.freq_hz += 0.3 * (c.freq - t.track.freq_hz);
                    t.track.snr_db = c.snr_db as f32;
                    t.track.last_seen_s = now;
                    t.hits += 1;
                }
                None if self.next_id == u32::MAX => {} // ids exhausted: no new tracks
                None => {
                    new_tracks.push(Internal {
                        track: Track {
                            id: self.next_id,
                            freq_hz: c.freq,
                            snr_db: c.snr_db as f32,
                            confirmed: false,
                            last_seen_s: now,
                        },
                        born_s: now,
                        hits: 1,
                        age: 0,
                    });
                    self.next_id += 1;
                }
            }
        }
        self.tracks.extend(new_tracks);
        let cfg = &self.cfg;
        for t in &mut self.tracks {
            if !t.track.confirmed && t.hits >= cfg.confirm_hits {
                t.track.confirmed = true;
            }
        }
        self.tracks.retain(|t| {
            if t.track.confirmed {
                now - t.track.last_seen_s <= cfg.drop_after_s
            } else {
                t.age < cfg.confirm_window
            }
        });
        // keep the strongest confirmed tracks
        let mut conf: Vec<(usize, f32)> = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.track.confirmed)
            .map(|(i, t)| (i, t.track.snr_db))
            .collect();
        if conf.len() > self.cfg.max_tracks {
            conf.sort_by(|a, b| b.1.total_cmp(&a.1));
            let drop: Vec<usize> = conf[self.cfg.max_tracks..].iter().map(|c| c.0).collect();
            let mut i = 0;
            self.tracks.retain(|_| {
                let keep = !drop.contains(&i);
                i += 1;
                keep
            });
        }
        self.confirmed_view = self
            .tracks
            .iter()
            .filter(|t| t.track.confirmed)
            .map(|t| t.track.clone())
            .collect();
        self.confirmed_view
            .sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spectrum::SpectrumAnalyzer;
    use cw_core::rng::Rng;
    use std::f64::consts::PI;

    /// Keyed tone parts for the test signals.
    struct Part {
        freq: f64,
        snr_db: f64,
        on_s: f64,
        off_s: f64,
        from_s: f64,
        to_s: f64,
    }

    fn sigma_for(a: f64, snr_db: f64) -> f64 {
        (a * a / 2.0 * 4000.0 / (2500.0 * 10f64.powf(snr_db / 10.0))).sqrt()
    }

    /// Noise with unit-SNR reference amplitude 1.0 -> sigma from the first part's SNR.
    fn gen(parts: &[Part], noise_sigma: f64, secs: f64, seed: u64) -> Vec<f32> {
        let mut rng = Rng::from_seed(seed);
        (0..(secs * 8000.0) as usize)
            .map(|n| {
                let t = n as f64 / 8000.0;
                let mut v = noise_sigma * rng.normal();
                for p in parts {
                    let period = p.on_s + p.off_s;
                    if t >= p.from_s && t < p.to_s && (t - p.from_s) % period < p.on_s {
                        let a = noise_amp(p.snr_db, noise_sigma);
                        v += a * (2.0 * PI * p.freq * t).sin();
                    }
                }
                v as f32
            })
            .collect()
    }

    /// Carrier amplitude for a given SNR and noise sigma (SPEC §5 inverted).
    fn noise_amp(snr_db: f64, sigma: f64) -> f64 {
        let ref_sigma = sigma_for(1.0, snr_db);
        sigma / ref_sigma
    }

    fn keyed(freq: f64, snr_db: f64, secs: f64) -> Vec<f32> {
        gen(
            &[Part {
                freq,
                snr_db,
                on_s: 0.06,
                off_s: 0.06,
                from_s: 0.0,
                to_s: secs,
            }],
            0.1,
            secs,
            1,
        )
    }

    /// Runs audio through analyzer and detector; calls `visit(time_s, tracks)` per update.
    fn run(x: &[f32], mut visit: impl FnMut(f64, &[Track])) {
        let mut sa = SpectrumAnalyzer::new();
        let mut det = Detector::new(DetectorConfig::default());
        sa.process(x, &mut |r, p| {
            if det.push_row(r, p) {
                visit((256 * r + 512) as f64 / 8000.0, det.tracks());
            }
        });
    }

    /// The floor by selection over a copy of every window (the definition).
    fn floor_by_selection(avg: &[f64]) -> Vec<f64> {
        let mut floor = vec![0.0; SPEC_BINS];
        for (k, f) in floor.iter_mut().enumerate().take(SPEC_BINS - 1).skip(1) {
            let lo = k.saturating_sub(FLOOR_HALF).max(1);
            let hi = (k + FLOOR_HALF).min(SPEC_BINS - 2);
            let mut w = avg[lo..=hi].to_vec();
            let idx = (w.len() - 1) / 2;
            *f = *w.select_nth_unstable_by(idx, f64::total_cmp).1;
        }
        floor
    }

    #[test]
    fn sliding_floor_is_the_median_by_selection_bit_for_bit() {
        let mut rng = Rng::from_seed(77);
        for case in 0..40 {
            let mut det = Detector::new(DetectorConfig::default());
            for a in det.avg.iter_mut() {
                *a = match case % 4 {
                    // many equal values and both zeros
                    0 => [0.0, -0.0, 1.0, 2.5][rng.int_range(0, 3) as usize],
                    1 => rng.normal().abs() * 1e-9,
                    2 => (rng.f64() * 8.0).floor(),
                    _ => 10f64.powf(rng.range(-12.0, 3.0)),
                };
            }
            if case % 8 == 7 {
                det.avg[100] = f64::NAN;
                det.avg[101] = f64::INFINITY;
            }
            det.compute_floor();
            let want = floor_by_selection(&det.avg);
            for (k, (got, want)) in det.floor.iter().zip(&want).enumerate() {
                assert_eq!(got.to_bits(), want.to_bits(), "case {case} bin {k}");
            }
        }
    }

    #[test]
    fn single_tone_found_at_700() {
        let x = keyed(700.0, 10.0, 5.0);
        let mut last = Vec::new();
        run(&x, |_, t| last = t.to_vec());
        assert_eq!(last.len(), 1, "{last:?}");
        assert!(
            (last[0].freq_hz - 700.0).abs() <= 4.0,
            "{}",
            last[0].freq_hz
        );
        assert!(last[0].confirmed);
    }

    #[test]
    fn noise_only_never_confirms() {
        for seed in 1..=3 {
            let x = gen(&[], 0.1, 60.0, seed);
            run(&x, |t, tracks| {
                assert!(tracks.is_empty(), "seed {seed} t={t}: {tracks:?}")
            });
        }
    }

    #[test]
    fn warmup_has_no_tracks() {
        let x = keyed(700.0, 20.0, 5.0);
        let mut sa = SpectrumAnalyzer::new();
        let mut det = Detector::new(DetectorConfig::default());
        sa.process(&x, &mut |r, p| {
            let updated = det.push_row(r, p);
            if r < 96 {
                assert!(!updated && det.tracks().is_empty(), "row {r}");
            }
        });
    }

    fn two(f1: f64, f2: f64) -> Vec<f32> {
        let p = |f| Part {
            freq: f,
            snr_db: 10.0,
            on_s: 0.06,
            off_s: 0.06,
            from_s: 0.0,
            to_s: 8.0,
        };
        gen(&[p(f1), p(f2)], 0.1, 8.0, 3)
    }

    #[test]
    fn two_tones_two_tracks() {
        let mut last = Vec::new();
        run(&two(600.0, 680.0), |_, t| last = t.to_vec());
        assert_eq!(last.len(), 2, "{last:?}");
        assert!((last[0].freq_hz - 600.0).abs() <= 4.0 && (last[1].freq_hz - 680.0).abs() <= 4.0);
    }

    #[test]
    fn close_tones_merge() {
        let mut max_tracks = 0;
        run(&two(600.0, 615.0), |_, t| {
            max_tracks = max_tracks.max(t.len())
        });
        assert_eq!(max_tracks, 1);
    }

    #[test]
    fn track_expires_and_ids_increase() {
        let x = gen(
            &[Part {
                freq: 700.0,
                snr_db: 10.0,
                on_s: 0.06,
                off_s: 0.06,
                from_s: 0.0,
                to_s: 5.0,
            }],
            0.1,
            50.0,
            4,
        );
        let mut last_seen = None;
        let mut first_id = None;
        let mut present_at = Vec::new();
        run(&x, |t, tracks| {
            if let Some(tr) = tracks.first() {
                last_seen = Some(tr.last_seen_s);
                first_id.get_or_insert(tr.id);
                assert_eq!(Some(tr.id), first_id, "id changed");
            }
            present_at.push((t, !tracks.is_empty()));
        });
        let t_last = last_seen.unwrap();
        let at = |time: f64| {
            present_at
                .iter()
                .rfind(|p| p.0 <= time)
                .map(|p| p.1)
                .unwrap()
        };
        assert!(at(t_last + 14.0), "gone too early");
        assert!(!at(t_last + 16.0), "still present");
    }

    #[test]
    fn new_signal_gets_larger_id() {
        let mut parts = vec![Part {
            freq: 700.0,
            snr_db: 10.0,
            on_s: 0.06,
            off_s: 0.06,
            from_s: 0.0,
            to_s: 4.0,
        }];
        parts.push(Part {
            freq: 1500.0,
            snr_db: 10.0,
            on_s: 0.06,
            off_s: 0.06,
            from_s: 30.0,
            to_s: 40.0,
        });
        let x = gen(&parts, 0.1, 40.0, 5);
        let mut ids = std::collections::BTreeMap::new();
        run(&x, |_, tracks| {
            for t in tracks {
                ids.entry((t.freq_hz / 100.0).round() as i64)
                    .or_insert(t.id);
            }
        });
        assert!(ids[&15] > ids[&7], "{ids:?}");
    }

    fn first_detection(snr_db: f64, secs: f64) -> Option<f64> {
        let x = keyed(700.0, snr_db, secs);
        let mut found = None;
        run(&x, |t, tracks| {
            if found.is_none() && tracks.iter().any(|tr| (tr.freq_hz - 700.0).abs() < 6.0) {
                found = Some(t);
            }
        });
        found
    }

    #[test]
    fn weak_signals_are_found() {
        let t = first_detection(-3.0, 12.0).expect("-3 dB not found");
        assert!(t <= 6.0, "{t}");
        let t = first_detection(-12.0, 20.0).expect("-12 dB not found");
        assert!(t <= 10.0, "{t}");
    }

    #[test]
    fn max_tracks_keeps_strongest() {
        let p = |f: f64, snr: f64| Part {
            freq: f,
            snr_db: snr,
            on_s: 0.06,
            off_s: 0.06,
            from_s: 0.0,
            to_s: 10.0,
        };
        let x = gen(
            &[
                p(500.0, 20.0),
                p(800.0, 14.0),
                p(1100.0, 8.0),
                p(1400.0, 4.0),
            ],
            0.1,
            10.0,
            6,
        );
        let mut sa = SpectrumAnalyzer::new();
        let cfg = DetectorConfig {
            max_tracks: 2,
            ..DetectorConfig::default()
        };
        let mut det = Detector::new(cfg);
        let mut max_seen = 0;
        sa.process(&x, &mut |r, row| {
            det.push_row(r, row);
            max_seen = max_seen.max(det.tracks().len());
        });
        assert_eq!(max_seen, 2);
        let f: Vec<f64> = det.tracks().iter().map(|t| t.freq_hz).collect();
        assert!(
            (f[0] - 500.0).abs() < 6.0 && (f[1] - 800.0).abs() < 6.0,
            "{f:?}"
        );
    }

    #[test]
    fn max_tracks_can_be_changed_at_run_time() {
        let mut det = Detector::new(DetectorConfig::default());
        assert_eq!(det.max_tracks(), 16);
        det.set_max_tracks(32);
        assert_eq!(det.max_tracks(), 32);
        // 4 signals, limit lowered after the tracks were found: the weakest are dropped
        let p = |f: f64, snr: f64| Part {
            freq: f,
            snr_db: snr,
            on_s: 0.06,
            off_s: 0.06,
            from_s: 0.0,
            to_s: 10.0,
        };
        let x = gen(
            &[p(500.0, 20.0), p(800.0, 14.0), p(1100.0, 8.0)],
            0.1,
            10.0,
            6,
        );
        let mut sa = SpectrumAnalyzer::new();
        let mut n_before = 0;
        sa.process(&x[..x.len() / 2], &mut |r, row| {
            det.push_row(r, row);
            n_before = n_before.max(det.tracks().len());
        });
        assert_eq!(n_before, 3);
        det.set_max_tracks(1);
        sa.process(&x[x.len() / 2..], &mut |r, row| {
            det.push_row(r, row);
        });
        assert_eq!(det.tracks().len(), 1);
    }

    #[test]
    fn track_ids_saturate_instead_of_wrapping() {
        let x = keyed(700.0, 20.0, 6.0);
        let mut sa = SpectrumAnalyzer::new();
        let mut det = Detector::new(DetectorConfig::default());
        det.next_id = u32::MAX; // exhausted: no track may be created or wrapped around
        sa.process(&x, &mut |r, p| {
            det.push_row(r, p);
        });
        assert!(det.tracks().is_empty());
        assert_eq!(det.next_id, u32::MAX);
    }

    #[test]
    fn out_of_range_tone_ignored() {
        let x = keyed(100.0, 20.0, 10.0);
        run(&x, |_, t| assert!(t.is_empty()));
    }

    #[test]
    fn shift_moves_tracks_and_spectrum_and_keeps_the_ids() {
        // a tone at 700 Hz is confirmed; after a shift of +200 Hz the track is at 900 Hz with the same id, the averaged spectrum has
        // its peak 26 bins higher, and a shift out of the band drops the track
        let x = keyed(700.0, 20.0, 12.0);
        let mut sa = SpectrumAnalyzer::new();
        let mut det = Detector::new(DetectorConfig::default());
        sa.process(&x, &mut |r, p| {
            det.push_row(r, p);
        });
        let before = det.tracks().to_vec();
        assert_eq!(before.len(), 1, "{before:?}");
        let peak = |d: &Detector| {
            (0..SPEC_BINS)
                .max_by(|&a, &b| d.avg[a].total_cmp(&d.avg[b]))
                .unwrap()
        };
        let k0 = peak(&det);
        det.shift(200.0);
        let after = det.tracks().to_vec();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, before[0].id);
        assert!((after[0].freq_hz - (before[0].freq_hz + 200.0)).abs() < 1e-9);
        assert_eq!(peak(&det), k0 + 26);
        det.shift(0.0);
        assert_eq!(det.tracks().len(), 1);
        det.shift(5000.0);
        assert!(det.tracks().is_empty());
    }

    /// The bands `x` one after another, the detector told of each change: the tracks after every update, with the seconds since the band began.
    fn bands(x: &[Vec<f32>], mut visit: impl FnMut(usize, f64, &[Track])) {
        let mut sa = SpectrumAnalyzer::new();
        let mut det = Detector::new(DetectorConfig::default());
        for (i, x) in x.iter().enumerate() {
            let from = sa.total_samples();
            // the rows that begin before the change still hold the other band
            let blind = from.div_ceil(SPEC_HOP as u64);
            if i > 0 {
                det.forget();
                assert!(det.tracks().is_empty());
            }
            sa.process(x, &mut |r, p| {
                if r >= blind && det.push_row(r, p) {
                    let t = (SPEC_HOP as u64 * r + 1024 - from) as f64 / 8000.0;
                    visit(i, t, det.tracks());
                }
            });
        }
    }

    #[test]
    fn a_forgotten_band_leaves_nothing_and_the_new_one_is_found_in_about_a_second() {
        let old = keyed(700.0, 30.0, 10.0);
        let new = keyed(1200.0, 10.0, 8.0);
        // a band that is 20 dB louder or quieter as a whole
        for gain in [1.0, 10.0, 0.1] {
            let new: Vec<f32> = new.iter().map(|x| gain * x).collect();
            let (mut before, mut found) = (0, f64::INFINITY);
            bands(&[old.clone(), new], |band, t, tracks| {
                if band == 0 {
                    before = tracks.last().map_or(before, |x| x.id);
                    return;
                }
                for x in tracks {
                    assert!((x.freq_hz - 1200.0).abs() < 5.0, "gain {gain}, {t}: {x:?}");
                    assert!(x.id > before, "a new id");
                    found = found.min(t);
                }
            });
            assert!(before > 0 && found <= 1.2, "gain {gain}: {found} s");
        }
    }

    #[test]
    fn the_noise_of_a_new_band_seldom_makes_a_track() {
        let mut made = 0;
        for seed in 1..=40 {
            let noise = |s| gen(&[], 0.1, 5.0, s);
            let mut any = false;
            bands(&[noise(seed), noise(100 + seed)], |band, _, t| {
                any |= band == 1 && !t.is_empty();
            });
            made += usize::from(any);
        }
        assert!(made <= 1, "{made} of 40");
    }

    #[test]
    fn many_small_shifts_move_the_spectrum_as_far_as_the_tracks() {
        // 20 steps of 3 Hz: each is less than half a bin, together they are 60 Hz
        let mut sa = SpectrumAnalyzer::new();
        let mut det = Detector::new(DetectorConfig::default());
        sa.process(&keyed(700.0, 20.0, 12.0), &mut |r, p| {
            det.push_row(r, p);
        });
        let peak = |d: &Detector| {
            (0..SPEC_BINS)
                .max_by(|&a, &b| d.avg[a].total_cmp(&d.avg[b]))
                .unwrap()
        };
        let (k0, f0) = (peak(&det), det.tracks()[0].freq_hz);
        for _ in 0..20 {
            det.shift(3.0);
        }
        assert_eq!(peak(&det), k0 + 8); // 62.5 Hz, the nearest whole number of bins
        assert!((det.tracks()[0].freq_hz - f0 - 60.0).abs() < 1e-6);
    }

    #[test]
    fn a_restart_keeps_the_old_tracks_and_finds_no_signal_that_is_gone() {
        let mut sa = SpectrumAnalyzer::new();
        let mut det = Detector::new(DetectorConfig::default());
        let mut row = 0;
        let mut hear = |det: &mut Detector, hz: f64| {
            let from = row + 4; // the windows before it hold the tone before
            sa.process(&keyed(hz, 20.0, 6.0), &mut |_, p| {
                if row >= from {
                    det.push_row(row, p);
                }
                row += 1;
            });
        };
        hear(&mut det, 700.0);
        let id = det.tracks()[0].id;
        hear(&mut det, 1500.0);
        assert_eq!(det.tracks().len(), 2);
        det.restart(5.9);
        assert_eq!(det.tracks().len(), 1, "the young one is not kept");
        assert_eq!(det.tracks()[0].id, id);
        hear(&mut det, 1100.0);
        let hz: Vec<f64> = det.tracks().iter().map(|t| t.freq_hz.round()).collect();
        assert!(hz.iter().all(|f| (f - 1500.0).abs() > 50.0), "{hz:?}");
        assert!(hz.iter().any(|f| (f - 1100.0).abs() < 5.0), "{hz:?}");
    }
}
