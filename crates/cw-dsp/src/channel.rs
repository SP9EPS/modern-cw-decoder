//! One decoded signal: channelizer, features and optional AFC (T2.7).

use crate::afc::Afc;
use crate::channelizer::{Channelizer, Cplx};
use crate::features::FeatureExtractor;
use cw_core::decoder::FeatFrame;

/// A channel from 8 kHz audio to feature frames.
pub struct Channel {
    chan: Channelizer,
    feat: FeatureExtractor,
    afc: Option<Afc>,
    /// Frequency interval AFC may not leave (T29.2); `None` = unbounded.
    afc_bounds: Option<(f64, f64)>,
    bb: Vec<Cplx>,
    /// Number of audio samples consumed so far.
    n: u64,
}

impl Channel {
    /// Create a channel tuned to `freq_hz`; `afc` enables automatic fine tuning.
    pub fn new(freq_hz: f64, afc: bool) -> Self {
        Channel {
            chan: Channelizer::new(freq_hz),
            feat: FeatureExtractor::new(),
            afc: afc.then(Afc::new),
            afc_bounds: None,
            bb: Vec::with_capacity(4),
            n: 0,
        }
    }

    /// Enables or disables AFC capture mode (see `Afc::set_capture`); no effect without AFC.
    pub fn set_afc_capture(&mut self, on: bool) {
        if let Some(afc) = self.afc.as_mut() {
            afc.set_capture(on);
        }
    }

    /// Switches AFC on or off while the channel runs. Switching on starts a fresh AFC (its first window
    /// is discarded as at the start of a channel); switching off keeps the frequency where it is.
    /// Calling it with the state the channel already has changes nothing, so a repeated call never
    /// restarts the AFC. Set the capture mode afterwards ([`Channel::set_afc_capture`]).
    pub fn set_afc(&mut self, on: bool) {
        if on != self.afc.is_some() {
            self.afc = on.then(Afc::new);
        }
    }

    /// True when AFC is on.
    pub fn afc_on(&self) -> bool {
        self.afc.is_some()
    }

    /// Sets (or with `None` removes) the interval `[lo_hz, hi_hz]` AFC corrections may not leave
    /// (T29.2): a correction is shortened so that the frequency does not move beyond a bound, but
    /// a channel that is already outside is never pulled back, only stopped from going further
    /// out. Without bounds (the default) AFC is unchanged.
    pub fn set_afc_bounds(&mut self, bounds: Option<(f64, f64)>) {
        self.afc_bounds = bounds;
    }

    /// Moves the tuning by `delta_hz` (the whole spectrum was shifted, e.g. the radio was retuned): the phase stays continuous, the AFC
    /// bounds move with it, and the AFC keeps its state (it measures the error against the tuning, which the shift keeps).
    pub fn shift_freq(&mut self, delta_hz: f64) {
        let f = self.chan.freq_hz() + delta_hz;
        self.chan.set_freq_hz(f);
        if let Some((lo, hi)) = self.afc_bounds.as_mut() {
            *lo += delta_hz;
            *hi += delta_hz;
        }
    }

    /// Current tuning frequency (moves with AFC).
    pub fn freq_hz(&self) -> f64 {
        self.chan.freq_hz()
    }

    /// Consumes 8 kHz audio, appends feature frames to `out`.
    ///
    /// The audio is processed so that the sample producing a baseband output is
    /// handled alone and any AFC correction applies from the next sample on; the
    /// result therefore does not depend on how the input is split into blocks.
    pub fn process(&mut self, audio: &[f32], out: &mut Vec<FeatFrame>) {
        let mut pos = 0;
        while pos < audio.len() {
            let to_boundary = 16 - (self.n % 16) as usize;
            let len = if self.n.is_multiple_of(16) {
                1
            } else {
                to_boundary.min(audio.len() - pos)
            };
            self.bb.clear();
            self.chan.process(&audio[pos..pos + len], &mut self.bb);
            self.n += len as u64;
            pos += len;
            if self.bb.is_empty() {
                continue;
            }
            let first_new = out.len();
            self.feat.process(&self.bb, out);
            if let Some(afc) = self.afc.as_mut() {
                for frame in &out[first_new..] {
                    if let Some(d) = afc.push(frame) {
                        let cur = self.chan.freq_hz();
                        let mut f = cur + d;
                        if let Some((lo, hi)) = self.afc_bounds {
                            f = f.clamp(lo.min(cur), hi.max(cur));
                        }
                        self.chan.set_freq_hz(f);
                    }
                }
            }
        }
    }

    /// Capacity (bytes) of the growable internal buffers (for memory-bound tests).
    pub fn debug_buffer_bytes(&self) -> usize {
        self.bb.capacity() * std::mem::size_of::<Cplx>()
    }

    /// Number of feature frames produced so far.
    pub fn frames_emitted(&self) -> u64 {
        self.feat.frames_emitted()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channelizer::Channelizer;
    use crate::features::FeatureExtractor;
    use cw_core::rng::Rng;
    use cw_testkit::{blocks, random_blocks, read_f32};
    use std::f64::consts::PI;

    fn run_blocks(mut ch: Channel, blocks: &[&[f32]]) -> Vec<FeatFrame> {
        let mut out = Vec::new();
        for b in blocks {
            ch.process(b, &mut out);
        }
        assert_eq!(ch.frames_emitted() as usize, out.len());
        out
    }

    fn test_signal(secs: usize, tone_hz: f64, seed: u64) -> Vec<f32> {
        let mut rng = Rng::from_seed(seed);
        (0..secs * 8000)
            .map(|n| {
                let t = n as f64 / 8000.0;
                ((2.0 * PI * tone_hz * t).sin() + 0.2 * rng.normal()) as f32
            })
            .collect()
    }

    #[test]
    fn matches_golden_without_afc() {
        let x = read_f32("testdata/golden/chan_input_8k.f32");
        let got = run_blocks(Channel::new(605.0, false), &[&x]);
        let want = read_f32("testdata/golden/feat_v1_expected.f32");
        assert_eq!(got.len(), 735);
        for (i, f) in got.iter().enumerate() {
            for (j, v) in f.iter().enumerate() {
                assert!((v - want[i * 23 + j]).abs() <= 2e-3, "{i} {j}");
            }
        }
    }

    #[test]
    fn identical_to_manual_chain_without_afc() {
        let x = read_f32("testdata/golden/chan_input_8k.f32");
        let got = run_blocks(Channel::new(605.0, false), &[&x]);
        let mut bb = Vec::new();
        Channelizer::new(605.0).process(&x, &mut bb);
        let mut want = Vec::new();
        FeatureExtractor::new().process(&bb, &mut want);
        assert_eq!(got, want);
    }

    #[test]
    fn block_independence_with_and_without_afc() {
        let x = test_signal(12, 611.0, 1);
        for afc in [false, true] {
            let whole = run_blocks(Channel::new(600.0, afc), &[&x]);
            let b1 = run_blocks(Channel::new(600.0, afc), &blocks(&x));
            let b2 = run_blocks(Channel::new(600.0, afc), &random_blocks(&x, 700, 3));
            assert_eq!(whole, b1, "afc={afc}");
            assert_eq!(whole, b2, "afc={afc} random");
            let xs = &x[..4 * 8000];
            let w4 = run_blocks(Channel::new(600.0, afc), &[xs]);
            let c16: Vec<&[f32]> = xs.chunks(16).collect();
            let c1: Vec<&[f32]> = xs.chunks(1).collect();
            assert_eq!(
                w4,
                run_blocks(Channel::new(600.0, afc), &c16),
                "afc={afc} 16"
            );
            assert_eq!(w4, run_blocks(Channel::new(600.0, afc), &c1), "afc={afc} 1");
        }
    }

    #[test]
    fn afc_converges() {
        // T2.6 scenario: 610 Hz tone, SNR +10 dB, channel starts at 600 Hz
        let sigma = (0.5f64 * 4000.0 / (2500.0 * 10.0)).sqrt();
        let mut rng = Rng::from_seed(2);
        let x: Vec<f32> = (0..14 * 8000)
            .map(|n| {
                let t = n as f64 / 8000.0;
                ((2.0 * PI * 610.0 * t).sin() + sigma * rng.normal()) as f32
            })
            .collect();
        let mut ch = Channel::new(600.0, true);
        let mut out = Vec::new();
        let mut hist = Vec::new();
        for sec in x.chunks(8000) {
            ch.process(sec, &mut out);
            hist.push(ch.freq_hz());
        }
        assert!((hist[7] - 610.0).abs() <= 2.0, "{hist:?}");
        for h in &hist[8..] {
            assert!((h - hist[7]).abs() < 1.0, "{hist:?}");
        }
        let mut ch = Channel::new(600.0, false);
        ch.process(&x, &mut out);
        assert!((ch.freq_hz() - 600.0).abs() < 1e-12);
    }

    #[test]
    fn afc_can_be_switched_while_running() {
        let x = tone_610();
        // on from the start, off after 4 s: the frequency stops where it is
        let mut ch = Channel::new(600.0, true);
        let mut out = Vec::new();
        ch.process(&x[..4 * 8000], &mut out);
        let moved = ch.freq_hz();
        assert!(moved > 600.5, "AFC moved it: {moved}");
        ch.set_afc(false);
        assert!(!ch.afc_on());
        ch.process(&x[4 * 8000..], &mut out);
        assert!((ch.freq_hz() - moved).abs() < 1e-12, "off: no more moves");
        // off from the start, on after 4 s: it converges later
        let mut ch = Channel::new(600.0, false);
        ch.process(&x[..4 * 8000], &mut out);
        assert!((ch.freq_hz() - 600.0).abs() < 1e-12);
        ch.set_afc(true);
        ch.set_afc(true); // a repeat does not restart it
        assert!(ch.afc_on());
        ch.process(&x[4 * 8000..], &mut out);
        assert!((ch.freq_hz() - 610.0).abs() <= 2.0, "{}", ch.freq_hz());
        // the same state again gives the same frames as never calling it
        let a = run_blocks(Channel::new(600.0, true), &[&x]);
        let mut same = Channel::new(600.0, true);
        same.set_afc(true);
        assert_eq!(a, run_blocks(same, &[&x]));
    }

    /// 610 Hz tone at 10 dB SNR, 14 s, as in `afc_converges`.
    fn tone_610() -> Vec<f32> {
        let sigma = (0.5f64 * 4000.0 / (2500.0 * 10.0)).sqrt();
        let mut rng = Rng::from_seed(2);
        (0..14 * 8000)
            .map(|n| {
                let t = n as f64 / 8000.0;
                ((2.0 * PI * 610.0 * t).sin() + sigma * rng.normal()) as f32
            })
            .collect()
    }

    #[test]
    fn afc_bounds_stop_a_correction_at_the_bound() {
        let x = tone_610();
        let mut out = Vec::new();
        // the signal is at 610 Hz, the bound allows at most 4 Hz up from 600 Hz
        let mut ch = Channel::new(600.0, true);
        ch.set_afc_bounds(Some((596.0, 604.0)));
        for sec in x.chunks(8000) {
            ch.process(sec, &mut out);
            assert!(ch.freq_hz() <= 604.0 + 1e-9, "{}", ch.freq_hz());
        }
        assert!(
            ch.freq_hz() > 602.0,
            "still moves up to the bound: {}",
            ch.freq_hz()
        );
        // wide bounds do not change anything
        let mut a = Channel::new(600.0, true);
        let mut b = Channel::new(600.0, true);
        b.set_afc_bounds(Some((500.0, 700.0)));
        let (mut oa, mut ob) = (Vec::new(), Vec::new());
        a.process(&x, &mut oa);
        b.process(&x, &mut ob);
        assert_eq!(oa, ob);
        assert_eq!(a.freq_hz().to_bits(), b.freq_hz().to_bits());
    }

    #[test]
    fn afc_bounds_never_pull_a_channel_back() {
        let x = tone_610();
        let mut out = Vec::new();
        // the bounds lie below the start (600 Hz) and the signal above: AFC wants to go up,
        // which is outside the bounds, and nothing pulls the channel down to 595 Hz
        let mut ch = Channel::new(600.0, true);
        ch.set_afc_bounds(Some((590.0, 595.0)));
        ch.process(&x[..8 * 8000], &mut out);
        assert!((ch.freq_hz() - 600.0).abs() < 1e-9, "{}", ch.freq_hz());
        // removing the bounds restores normal AFC
        ch.set_afc_bounds(None);
        ch.process(&x[8 * 8000..], &mut out);
        assert!(ch.freq_hz() > 604.0, "{}", ch.freq_hz());
    }

    #[test]
    #[ignore = "performance check, run manually with --release"]
    fn performance_60s() {
        let x = test_signal(60, 610.0, 3);
        let mut ch = Channel::new(600.0, true);
        let mut out = Vec::with_capacity(16_000);
        let t0 = std::time::Instant::now();
        for b in x.chunks(512) {
            ch.process(b, &mut out);
        }
        let dt = t0.elapsed().as_secs_f64();
        eprintln!("60 s of audio in {dt:.3} s");
        assert!(dt < 0.6, "{dt}");
    }

    #[test]
    fn shift_moves_the_tuning_and_the_afc_bounds() {
        let mut ch = Channel::new(600.0, true);
        ch.set_afc_bounds(Some((580.0, 620.0)));
        ch.shift_freq(200.0);
        assert!((ch.freq_hz() - 800.0).abs() < 1e-9);
        assert_eq!(ch.afc_bounds, Some((780.0, 820.0)));
        ch.shift_freq(-300.0);
        assert!((ch.freq_hz() - 500.0).abs() < 1e-9);
    }
}
