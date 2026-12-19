//! Automatic frequency control from the N=64 feature bins (T2.6).

use cw_core::consts::WARMUP_FRAMES;
use cw_core::decoder::FeatFrame;

const EVERY: u32 = 125;
/// Width of an N=64 feature bin in Hz.
const BIN64_HZ: f64 = 500.0 / 64.0;
const _: () = assert!(EVERY as u64 == WARMUP_FRAMES);
const MIN_COUNT: u32 = 10;
const LEVEL_GATE: f64 = 6.0;
/// Level gate while the capture step is pending: at 25 Hz off tune the channel filter lowers the
/// peak to about 4 (measured), below the tracking gate of 6.
const CAPTURE_LEVEL_GATE: f64 = 3.5;
/// Counted frames needed in a capture window (tracking needs `MIN_COUNT` in 125).
const CAPTURE_MIN_COUNT: u32 = 10;
/// Length of a capture window in frames (after the discarded warm-up window).
const CAPTURE_WINDOW: u32 = 62;
/// Largest disagreement (Hz) of the two halves of a capture window.
const CAPTURE_HALVES_HZ: f64 = 6.0;
/// Minimal count of counted frames in each half.
const CAPTURE_HALF_MIN_COUNT: u32 = 3;
/// Largest |k| of the peak bin accepted while capturing (4 bins = 31 Hz).
const CAPTURE_MAX_BIN: usize = 4;
/// Largest first correction in capture mode (the estimate itself is bounded by +-6 bins = +-47 Hz).
const CAPTURE_MAX_HZ: f64 = 30.0;

/// AFC: estimates the tuning error of a channel from feature frames.
pub struct Afc {
    num: f64,
    den: f64,
    count: u32,
    frames: u32,
    /// The first window after creation/reset is discarded (feature cold start, SPEC §8.6).
    warmup: bool,
    /// Capture mode enabled (see [`Afc::set_capture`]).
    capture: bool,
    /// The next correction is the capture step (full error instead of the tracking step).
    armed: bool,
    /// Accumulators of the second half of a capture window (used only while armed).
    num_b: f64,
    den_b: f64,
    count_b: u32,
}

impl Default for Afc {
    fn default() -> Self {
        Self::new()
    }
}

impl Afc {
    /// Create an AFC with empty accumulators.
    pub fn new() -> Self {
        Afc {
            num: 0.0,
            den: 0.0,
            count: 0,
            frames: 0,
            warmup: true,
            capture: false,
            armed: false,
            num_b: 0.0,
            den_b: 0.0,
            count_b: 0,
        }
    }

    /// Enables or disables capture mode. In capture mode the first correction after creation
    /// or [`Afc::reset`] applies the whole measured error (at most 30 Hz) instead of the
    /// tracking step of 0.25 of the error limited to +-2 Hz; later corrections track as usual.
    /// Off by default (T2.6 behaviour).
    pub fn set_capture(&mut self, on: bool) {
        self.capture = on;
        self.armed = on;
    }

    /// Feed every feature frame. Returns Some(delta_hz) every 125 frames (0.5 s)
    /// when enough signal was seen; the caller adds delta to the channel frequency.
    pub fn push(&mut self, frame: &FeatFrame) -> Option<f64> {
        let mut levels = [0.0f64; 13];
        for (l, &f) in levels.iter_mut().zip(&frame[10..=22]) {
            *l = 4.0 * f64::from(f);
        }
        let max = levels.iter().copied().fold(f64::MIN, f64::max);
        // Capture only trusts frames whose peak lies well inside the window: a peak on its edge is
        // a signal outside the capture range (an interferer), not a tuning error.
        let peak_inside = levels
            .iter()
            .position(|&l| l == max)
            .is_some_and(|i| i.abs_diff(6) <= CAPTURE_MAX_BIN);
        let gate = if self.armed {
            CAPTURE_LEVEL_GATE
        } else {
            LEVEL_GATE
        };
        // While capturing (after the discarded warm-up window) the window is short and its second
        // half is also accumulated separately, to check that both halves agree.
        let capturing = self.armed && !self.warmup;
        let window = if capturing { CAPTURE_WINDOW } else { EVERY };
        if max > gate && (!self.armed || peak_inside) {
            let second_half = capturing && self.frames >= CAPTURE_WINDOW / 2;
            for (i, l) in levels.iter().enumerate() {
                let k = i as f64 - 6.0;
                let p = l.exp();
                self.num += k * p;
                self.den += p;
                if second_half {
                    self.num_b += k * p;
                    self.den_b += p;
                }
            }
            self.count += 1;
            if second_half {
                self.count_b += 1;
            }
        }
        self.frames += 1;
        if self.frames < window {
            return None;
        }
        let out = if self.warmup {
            self.warmup = false;
            None
        } else if capturing {
            self.capture_step()
        } else if self.count >= MIN_COUNT && self.den > 0.0 {
            let err = (self.num / self.den) * BIN64_HZ;
            (err.abs() > 1.0).then(|| (0.25 * err).clamp(-2.0, 2.0))
        } else {
            None
        };
        self.clear();
        out
    }

    /// The capture correction of a finished capture window, if the window is trustworthy:
    /// enough counted frames in total and in each half, and both halves agree on the error.
    fn capture_step(&mut self) -> Option<f64> {
        let count_a = self.count - self.count_b;
        let (den_a, num_a) = (self.den - self.den_b, self.num - self.num_b);
        if self.count < CAPTURE_MIN_COUNT
            || count_a < CAPTURE_HALF_MIN_COUNT
            || self.count_b < CAPTURE_HALF_MIN_COUNT
            || self.den <= 0.0
            || den_a <= 0.0
            || self.den_b <= 0.0
        {
            return None;
        }
        let err = (self.num / self.den) * BIN64_HZ;
        let err_a = (num_a / den_a) * BIN64_HZ;
        let err_b = (self.num_b / self.den_b) * BIN64_HZ;
        if (err_a - err_b).abs() > CAPTURE_HALVES_HZ {
            return None;
        }
        (err.abs() > 1.0).then(|| {
            self.armed = false;
            err.clamp(-CAPTURE_MAX_HZ, CAPTURE_MAX_HZ)
        })
    }

    /// Clears accumulators and the frame counter and restarts the warm-up window
    /// (call it when the channel and its feature extractor are restarted).
    pub fn reset(&mut self) {
        self.warmup = true;
        self.armed = self.capture;
        self.clear();
    }

    fn clear(&mut self) {
        self.num = 0.0;
        self.den = 0.0;
        self.count = 0;
        self.frames = 0;
        self.num_b = 0.0;
        self.den_b = 0.0;
        self.count_b = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channelizer::Channelizer;
    use crate::features::FeatureExtractor;
    use cw_core::rng::Rng;
    use std::f64::consts::PI;

    /// Runs the closed loop; returns (channel freq after each second, all deltas).
    fn closed_loop(
        tone_hz: f64,
        duty: Option<(f64, f64)>,
        snr_db: f64,
        start_hz: f64,
        secs: usize,
        seed: u64,
    ) -> (Vec<f64>, Vec<f64>) {
        let sigma = (0.5f64 * 4000.0 / (2500.0 * 10f64.powf(snr_db / 10.0))).sqrt();
        let mut rng = Rng::from_seed(seed);
        let (mut ch, mut fx, mut afc) = (
            Channelizer::new(start_hz),
            FeatureExtractor::new(),
            Afc::new(),
        );
        let (mut hist, mut deltas) = (Vec::new(), Vec::new());
        let (mut bb, mut fr) = (Vec::new(), Vec::new());
        for sec in 0..secs {
            for blk in 0..50 {
                let x: Vec<f32> = (0..160)
                    .map(|i| {
                        let n = sec * 8000 + blk * 160 + i;
                        let t = n as f64 / 8000.0;
                        let on = duty.is_none_or(|(on, period)| t % period < on);
                        let tone = if on {
                            (2.0 * PI * tone_hz * t).sin()
                        } else {
                            0.0
                        };
                        (tone + sigma * rng.normal()) as f32
                    })
                    .collect();
                bb.clear();
                fr.clear();
                ch.process(&x, &mut bb);
                fx.process(&bb, &mut fr);
                for f in &fr {
                    if let Some(d) = afc.push(f) {
                        deltas.push(d);
                        let nf = ch.freq_hz() + d;
                        ch.set_freq_hz(nf);
                    }
                }
            }
            hist.push(ch.freq_hz());
        }
        (hist, deltas)
    }

    #[test]
    fn converges_on_continuous_tone() {
        let (hist, _) = closed_loop(610.0, None, 10.0, 600.0, 14, 1);
        assert!((hist[7] - 610.0).abs() <= 2.0, "{}", hist[7]);
        for h in &hist[8..=12] {
            assert!((h - hist[7]).abs() < 1.0, "{hist:?}");
        }
    }

    #[test]
    fn no_correction_when_on_tone() {
        let (_, deltas) = closed_loop(600.0, None, 10.0, 600.0, 10, 2);
        assert!(deltas.iter().all(|d| d.abs() <= 0.5), "{deltas:?}");
    }

    #[test]
    fn noise_never_triggers() {
        let mut rng = Rng::from_seed(3);
        let x: Vec<f32> = (0..30 * 8000).map(|_| rng.normal() as f32).collect();
        let (mut ch, mut fx, mut afc) =
            (Channelizer::new(600.0), FeatureExtractor::new(), Afc::new());
        let (mut bb, mut fr) = (Vec::new(), Vec::new());
        ch.process(&x, &mut bb);
        fx.process(&bb, &mut fr);
        assert!(fr.len() > 7000);
        for (i, f) in fr.iter().enumerate() {
            let r = afc.push(f);
            assert!(r.is_none(), "frame {i}: {r:?}");
        }
    }

    #[test]
    fn keyed_tone_offset_converges() {
        let (hist, _) = closed_loop(588.0, Some((0.06, 0.2)), 10.0, 600.0, 10, 4);
        assert!((hist[9] - 588.0).abs() <= 3.0, "{hist:?}");
    }

    #[test]
    fn reset_restarts_warmup() {
        let mut afc = Afc::new();
        let mut f = [0.0f32; 23];
        f[10 + 6 + 3] = 2.0; // strong bin at k = +3 -> error ~ 23 Hz
        let window = |afc: &mut Afc| (0..125).filter_map(|_| afc.push(&f)).last();
        assert!(window(&mut afc).is_none(), "first window is warm-up");
        assert!(window(&mut afc).is_some());
        for _ in 0..60 {
            afc.push(&f); // partial window
        }
        afc.reset();
        assert!(window(&mut afc).is_none(), "warm-up again after reset");
        assert!(window(&mut afc).is_some());
    }

    #[test]
    fn strong_offset_is_clamped() {
        let mut afc = Afc::new();
        let mut f = [0.0f32; 23];
        f[10 + 6 + 5] = 2.0; // level 8 at k = +5 -> err ~ 39 Hz
        let mut got = None;
        for _ in 0..250 {
            got = afc.push(&f).or(got);
        }
        assert!((got.unwrap() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn capture_takes_the_whole_error_once() {
        let mut afc = Afc::new();
        afc.set_capture(true);
        let mut f = [0.0f32; 23];
        f[10 + 6 + 3] = 2.0; // k = +3 -> err ~ 23 Hz
        let mut got = Vec::new();
        for _ in 0..500 {
            got.extend(afc.push(&f));
        }
        assert_eq!(got.len(), 3, "{got:?}");
        assert!((got[0] - 23.4375).abs() < 0.5, "{got:?}");
        assert!(
            (got[1] - 2.0).abs() < 1e-9 && (got[2] - 2.0).abs() < 1e-9,
            "{got:?}"
        );
        afc.reset();
        let again: Vec<f64> = (0..250).filter_map(|_| afc.push(&f)).collect();
        assert!(again[0] > 20.0, "capture re-armed by reset: {again:?}");
    }

    #[test]
    fn capture_ignores_a_peak_on_the_window_edge() {
        let mut afc = Afc::new();
        afc.set_capture(true);
        let mut f = [0.0f32; 23];
        f[10 + 6 + 6] = 2.0; // k = +6: an interferer outside the capture range
        let got: Vec<f64> = (0..500).filter_map(|_| afc.push(&f)).collect();
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn capture_waits_when_the_two_halves_disagree() {
        let mut afc = Afc::new();
        afc.set_capture(true);
        let (mut a, mut b) = ([0.0f32; 23], [0.0f32; 23]);
        a[10 + 6 + 3] = 2.0; // k = +3
        b[10 + 6 - 3] = 2.0; // k = -3
        for _ in 0..125 {
            afc.push(&a); // warm-up window
        }
        let mut got = Vec::new();
        for i in 0..62 {
            got.extend(afc.push(if i < 31 { &a } else { &b }));
        }
        assert!(got.is_empty(), "halves disagree: {got:?}");
        for _ in 0..62 {
            got.extend(afc.push(&a));
        }
        assert_eq!(got.len(), 1, "a consistent window captures: {got:?}");
        assert!(got[0] > 20.0);
    }

    #[test]
    fn capture_is_limited_to_30_hz() {
        let mut afc = Afc::new();
        afc.set_capture(true);
        let mut f = [0.0f32; 23];
        f[10 + 6 + 4] = 2.0; // k = +4 -> err ~ 31 Hz, the edge of the capture range
        let got: Vec<f64> = (0..250).filter_map(|_| afc.push(&f)).collect();
        assert!((got[0] - 30.0).abs() < 1e-9, "{got:?}");
    }

    #[test]
    fn capture_converges_from_25_hz_within_two_seconds() {
        for (tone, start) in [(600.0, 575.0), (600.0, 625.0)] {
            let (hist, _) = closed_loop_capture(tone, start, 4, 11);
            assert!((hist[2] - tone).abs() <= 3.0, "{tone} {start}: {hist:?}");
        }
    }

    #[test]
    fn capture_never_triggers_on_noise() {
        let mut rng = Rng::from_seed(3);
        let x: Vec<f32> = (0..30 * 8000).map(|_| rng.normal() as f32).collect();
        let (mut ch, mut fx, mut afc) =
            (Channelizer::new(600.0), FeatureExtractor::new(), Afc::new());
        afc.set_capture(true);
        let (mut bb, mut fr) = (Vec::new(), Vec::new());
        ch.process(&x, &mut bb);
        fx.process(&bb, &mut fr);
        for (i, f) in fr.iter().enumerate() {
            let r = afc.push(f);
            assert!(r.is_none(), "frame {i}: {r:?}");
        }
    }

    /// Closed loop with capture mode on a continuous tone at 10 dB SNR.
    fn closed_loop_capture(tone_hz: f64, start_hz: f64, secs: usize, seed: u64) -> (Vec<f64>, ()) {
        let sigma = (0.5f64 * 4000.0 / (2500.0 * 10f64.powf(1.0))).sqrt();
        let mut rng = Rng::from_seed(seed);
        let (mut ch, mut fx, mut afc) = (
            Channelizer::new(start_hz),
            FeatureExtractor::new(),
            Afc::new(),
        );
        afc.set_capture(true);
        let mut hist = Vec::new();
        let (mut bb, mut fr) = (Vec::new(), Vec::new());
        for sec in 0..secs {
            for blk in 0..50 {
                let x: Vec<f32> = (0..160)
                    .map(|i| {
                        let t = (sec * 8000 + blk * 160 + i) as f64 / 8000.0;
                        ((2.0 * PI * tone_hz * t).sin() + sigma * rng.normal()) as f32
                    })
                    .collect();
                bb.clear();
                fr.clear();
                ch.process(&x, &mut bb);
                fx.process(&bb, &mut fr);
                for f in &fr {
                    if let Some(d) = afc.push(f) {
                        let nf = ch.freq_hz() + d;
                        ch.set_freq_hz(nf);
                    }
                }
            }
            hist.push(ch.freq_hz());
        }
        (hist, ())
    }
}
