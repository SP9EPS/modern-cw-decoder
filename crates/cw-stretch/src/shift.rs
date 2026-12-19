//! Pitch placement of the sound of a station: the "own tone" of the Learn area (M49, T49.10). The station sends a tone anywhere between a few
//! hundred and a few thousand hertz; the learner hears it at a tone chosen once (600 Hz by default), whichever station is followed.
//!
//! The method is the one of a single-sideband receiver. The sound is mixed down by the tone of the station with a complex oscillator
//! (the station goes to 0 Hz, its mirror image to twice the tone), a narrow low-pass filter keeps `+-` [`CUTOFF_HZ`] around it (this
//! is the CW filter: neighbours and most of the noise go out) and the result is mixed up with the chosen tone; the real part is the
//! sound. A keyed tone `A cos(2 pi f t)` comes out as `A cos(2 pi g t)` with the keying unchanged, at the same level.
//!
//! It is a stream that works one sample at a time with state only (the history of the filter and the phases of the two oscillators), so
//! the output is the same bit for bit whatever the blocks of the input were. It allocates when it is made and never again. The filter is a
//! symmetric FIR of [`TAPS`] taps: its delay is [`ToneShifter::delay_samples`] samples (12 ms) for every frequency. When the tone of the station
//! or the chosen tone changes (AFC, another channel, the setting) the frequency of the oscillator moves to the new one at most
//! [`SLEW_HZ_PER_S`] hertz a second with the phase kept continuous, so there is no click; the first tone after a [`ToneShifter::reset`]
//! or after the start has no history (a short rise, as if the station had just begun).
//!
//! Switching the shift on or off (the chosen tone taken away, the station gone because its channel closed, or both back) does not cut the
//! sound: the output is a linear cross-fade of [`FADE_SAMPLES`] samples (10 ms) between the plain input and the shifted sound (T49.21). The
//! fade is a count of samples, one step a sample, so the output is still the same bit for bit whatever the blocks were. While it fades
//! out ([`ToneShifter::busy`]) the oscillators go on with the last tones; when it is over the history of the filter is cleared.
//!
//! The same arithmetic is in `web/tone-shift.js` (the page runs it in the audio worklet, which cannot load wasm); `cw-web` exposes this one
//! to the tests of the page, which compare the two.

use std::f64::consts::PI;

/// The rate of the audio, Hz.
pub const RATE: u32 = 8000;
/// The length of the filter (odd, so that the delay is a whole number of samples).
pub const TAPS: usize = 191;
/// The half-width of the filter, Hz: the gain is 0.5 here (-6 dB), the sound `+-` 100 Hz is passed, beyond `+-` 220 Hz it is under -50 dB.
pub const CUTOFF_HZ: f64 = 150.0;
/// The fastest move of the frequency of an oscillator, Hz a second (a tone that jumps takes up to half a second to be followed).
pub const SLEW_HZ_PER_S: f64 = 4000.0;
/// The length of the cross-fade between the plain and the shifted sound when the shift is switched on or off, samples (10 ms).
pub const FADE_SAMPLES: u32 = 80;
/// The lowest tone of a station that is shifted (below it the mirror image would fall into the filter); a lower one is played as it is.
pub const MIN_STATION_HZ: f64 = 200.0;
/// The highest tone of a station that is shifted (the mirror image of the sum frequency would come too near to the Nyquist frequency).
pub const MAX_STATION_HZ: f64 = 3700.0;
/// The lowest chosen tone.
pub const MIN_TARGET_HZ: f64 = 200.0;
/// The highest chosen tone.
pub const MAX_TARGET_HZ: f64 = 1500.0;

/// The coefficients of the low-pass filter (Hamming window, gain 1 at 0 Hz).
pub fn filter_taps() -> Vec<f64> {
    let m = (TAPS - 1) as f64 / 2.0;
    let wc = 2.0 * CUTOFF_HZ / f64::from(RATE);
    let mut h: Vec<f64> = (0..TAPS)
        .map(|k| {
            let x = k as f64 - m;
            let sinc = if x == 0.0 {
                1.0
            } else {
                (PI * wc * x).sin() / (PI * wc * x)
            };
            let w = 0.54 - 0.46 * (2.0 * PI * k as f64 / (TAPS - 1) as f64).cos();
            wc * sinc * w
        })
        .collect();
    let sum: f64 = h.iter().sum();
    for v in &mut h {
        *v /= sum;
    }
    h
}

/// One oscillator whose frequency moves to its target at a limited speed and whose phase is continuous.
#[derive(Clone, Copy, Debug)]
struct Osc {
    freq: f64,
    target: f64,
    phase: f64,
}

impl Osc {
    fn new(freq: f64) -> Self {
        Osc {
            freq,
            target: freq,
            phase: 0.0,
        }
    }

    /// Moves the frequency a step toward the target and the phase on; returns (cos, sin) of the new phase.
    fn next(&mut self) -> (f64, f64) {
        let max_step = SLEW_HZ_PER_S / f64::from(RATE);
        self.freq += (self.target - self.freq).clamp(-max_step, max_step);
        self.phase += 2.0 * PI * self.freq / f64::from(RATE);
        if self.phase >= 2.0 * PI {
            self.phase -= 2.0 * PI;
        }
        let (s, c) = self.phase.sin_cos();
        (c, s)
    }
}

/// Plays a station at a tone of its own choice (see the module).
pub struct ToneShifter {
    h: Vec<f64>,
    /// The history of the real and of the imaginary part of the mixed-down sound, twice [`TAPS`] long: the newest [`TAPS`] samples are
    /// contiguous in `hist[pos + 1..pos + 1 + TAPS]` (oldest first), so the filter needs no modulo.
    hist_i: Vec<f64>,
    hist_q: Vec<f64>,
    pos: usize,
    src: Osc,
    dst: Osc,
    station: Option<f64>,
    target: Option<f64>,
    /// The step of the cross-fade, 0 (the plain sound) to [`FADE_SAMPLES`] (the shifted one).
    fade: u32,
    /// Whether the history of the filter holds sound that has to be cleared when the fade is over.
    dirty: bool,
}

impl Default for ToneShifter {
    fn default() -> Self {
        Self::new()
    }
}

impl ToneShifter {
    /// A shifter that does nothing until it is told a station and a tone.
    pub fn new() -> Self {
        ToneShifter {
            h: filter_taps(),
            hist_i: vec![0.0; 2 * TAPS],
            hist_q: vec![0.0; 2 * TAPS],
            pos: 0,
            src: Osc::new(MIN_STATION_HZ),
            dst: Osc::new(MIN_TARGET_HZ),
            station: None,
            target: None,
            fade: 0,
            dirty: false,
        }
    }

    /// The delay of the filter, samples.
    pub fn delay_samples(&self) -> usize {
        (TAPS - 1) / 2
    }

    /// The tone of the station, Hz (`None`, NaN or a tone outside [`MIN_STATION_HZ`]..=[`MAX_STATION_HZ`]: the sound is played as it is).
    /// The first tone after none starts the oscillator at once, a new one after a tone is followed at [`SLEW_HZ_PER_S`].
    pub fn set_station(&mut self, hz: Option<f64>) {
        let hz = hz.filter(|f| f.is_finite() && (MIN_STATION_HZ..=MAX_STATION_HZ).contains(f));
        if self.station.is_none() && self.fade == 0 {
            if let Some(f) = hz {
                self.src.freq = f;
            }
        }
        if let Some(f) = hz {
            self.src.target = f;
        }
        self.station = hz;
    }

    /// The tone to play, Hz (`None` or NaN: the sound is played as it is; a tone is put into [`MIN_TARGET_HZ`]..=[`MAX_TARGET_HZ`]).
    pub fn set_target(&mut self, hz: Option<f64>) {
        let hz = hz
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(MIN_TARGET_HZ, MAX_TARGET_HZ));
        if self.target.is_none() && self.fade == 0 {
            if let Some(f) = hz {
                self.dst.freq = f;
            }
        }
        if let Some(f) = hz {
            self.dst.target = f;
        }
        self.target = hz;
    }

    /// Whether the sound is shifted now (a station and a tone are known).
    pub fn active(&self) -> bool {
        self.station.is_some() && self.target.is_some()
    }

    /// Whether the shifter still changes the sound: it is [`ToneShifter::active`], or it is fading out after it was (the caller has to go on
    /// passing the sound through [`ToneShifter::process`] until this is false).
    pub fn busy(&self) -> bool {
        self.active() || self.fade > 0
    }

    /// Forgets the history of the filter (the place of the sound jumped: a replay, "Live"): the next sound begins as from silence.
    pub fn reset(&mut self) {
        self.hist_i.iter_mut().for_each(|v| *v = 0.0);
        self.hist_q.iter_mut().for_each(|v| *v = 0.0);
        self.pos = 0;
    }

    /// Shifts the samples in place; does nothing while [`ToneShifter::busy`] is false. A shift that was switched on fades in from the plain
    /// sound and one that was switched off fades out to it, in [`FADE_SAMPLES`] samples.
    pub fn process(&mut self, x: &mut [f32]) {
        let on = self.active();
        for v in x.iter_mut() {
            if on {
                self.fade = (self.fade + 1).min(FADE_SAMPLES);
            } else if self.fade > 0 {
                self.fade -= 1;
            } else {
                if self.dirty {
                    self.reset();
                    self.dirty = false;
                }
                continue;
            }
            self.dirty = true;
            let (cs, ss) = self.src.next();
            let xin = f64::from(*v);
            // x * e^{-j phase}
            self.pos = if self.pos == 0 {
                TAPS - 1
            } else {
                self.pos - 1
            };
            let (i, q) = (xin * cs, -xin * ss);
            self.hist_i[self.pos] = i;
            self.hist_i[self.pos + TAPS] = i;
            self.hist_q[self.pos] = q;
            self.hist_q[self.pos + TAPS] = q;
            // the newest sample is at `pos`; the filter is symmetric, so the order does not matter
            let wi = &self.hist_i[self.pos..self.pos + TAPS];
            let wq = &self.hist_q[self.pos..self.pos + TAPS];
            let (mut bi, mut bq) = (0.0f64, 0.0f64);
            for ((h, a), b) in self.h.iter().zip(wi).zip(wq) {
                bi += h * a;
                bq += h * b;
            }
            let (cd, sd) = self.dst.next();
            let shifted = 2.0 * (bi * cd - bq * sd);
            // the cross-fade: the weight of the shifted sound goes 0 to 1 in FADE_SAMPLES steps
            let w = f64::from(self.fade) / f64::from(FADE_SAMPLES);
            *v = (w * shifted + (1.0 - w) * xin) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(f: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (0.5 * (2.0 * PI * f * i as f64 / f64::from(RATE)).sin()) as f32)
            .collect()
    }

    fn run(station: f64, target: f64, x: &[f32], block: usize) -> Vec<f32> {
        let mut s = ToneShifter::new();
        s.set_station(Some(station));
        s.set_target(Some(target));
        let mut y = x.to_vec();
        for b in y.chunks_mut(block) {
            s.process(b);
        }
        y
    }

    #[test]
    fn the_filter_has_unit_gain_at_zero_and_is_symmetric() {
        let h = filter_taps();
        assert_eq!(h.len(), TAPS);
        assert!((h.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        for k in 0..TAPS / 2 {
            assert!((h[k] - h[TAPS - 1 - k]).abs() < 1e-15);
        }
    }

    #[test]
    fn a_tone_comes_out_at_the_chosen_pitch_and_the_same_level() {
        for station in [300.0, 450.0, 700.0, 1200.0, 2500.0] {
            let x = tone(station, 8000 * 3);
            let y = run(station, 600.0, &x, 800);
            let mid = &y[8000..16000];
            let f = cw_testkit::peak_freq(mid);
            assert!((f - 600.0).abs() < 2.0, "{station} Hz: {f}");
            let db = 20.0 * (cw_testkit::rms(mid) / cw_testkit::rms(&x[8000..16000])).log10();
            assert!(db.abs() < 0.3, "{station} Hz: {db} dB");
        }
    }

    #[test]
    fn the_blocks_do_not_change_a_bit_of_the_output() {
        let x: Vec<f32> = tone(1000.0, 8000 * 2)
            .iter()
            .enumerate()
            .map(|(i, v)| v + 0.1 * (((i * 7919) % 101) as f32 / 101.0 - 0.5))
            .collect();
        let a = run(1000.0, 600.0, &x, 64);
        assert_eq!(a, run(1000.0, 600.0, &x, 800));
        assert_eq!(a, run(1000.0, 600.0, &x, 4096));
        assert_eq!(a, run(1000.0, 600.0, &x, 1));
    }

    #[test]
    fn a_neighbour_far_from_the_station_is_not_heard_and_the_station_is() {
        let n = 8000 * 3;
        let a = tone(800.0, n);
        let b = tone(1100.0, n);
        let mix: Vec<f32> = a.iter().zip(&b).map(|(p, q)| p + q).collect();
        let y = run(800.0, 600.0, &mix, 512);
        let seg = &y[8000..16000];
        // the neighbour 300 Hz away would be at 900 Hz after the shift
        let at = |f: f64| {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for (i, v) in seg.iter().enumerate() {
                let p = 2.0 * PI * f * i as f64 / f64::from(RATE);
                re += f64::from(*v) * p.cos();
                im += f64::from(*v) * p.sin();
            }
            (re * re + im * im).sqrt()
        };
        let db = 20.0 * (at(600.0) / at(900.0)).log10();
        assert!(db > 40.0, "{db}");
    }

    #[test]
    fn a_change_of_the_station_tone_is_followed_without_a_click() {
        let mut s = ToneShifter::new();
        s.set_station(Some(500.0));
        s.set_target(Some(600.0));
        let x = tone(500.0, 8000);
        let mut y = x.clone();
        s.process(&mut y);
        let steady = y[4000..8000]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        // the tone of the station goes to 900 Hz (an AFC step); the sound follows it
        s.set_station(Some(900.0));
        let mut z = tone(900.0, 8000);
        s.process(&mut z);
        let step = z
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        // the largest step of a 600 Hz tone is 2 pi 600 / 8000 times its amplitude; a click would be far beyond it
        assert!(step < 1.5 * steady + 0.01, "{step} {steady}");
        // after the move it is at the tone again
        let f = cw_testkit::peak_freq(&z[4000..]);
        assert!((f - 600.0).abs() < 3.0, "{f}");
    }

    #[test]
    fn without_a_station_or_a_tone_the_sound_is_left_alone() {
        let x = tone(700.0, 1000);
        let mut y = x.clone();
        let mut s = ToneShifter::new();
        s.process(&mut y);
        assert_eq!(x, y);
        s.set_target(Some(600.0));
        s.process(&mut y);
        assert_eq!(x, y);
        // a tone outside the range of a station, NaN, and a tone switched off
        s.set_station(Some(50.0));
        s.process(&mut y);
        assert_eq!(x, y);
        s.set_station(Some(f64::NAN));
        assert!(!s.active());
        s.set_station(Some(700.0));
        assert!(s.active());
        s.set_target(None);
        assert!(!s.active());
        s.process(&mut y);
        assert_eq!(x, y);
        // the chosen tone is put into its range
        s.set_target(Some(5000.0));
        s.set_station(Some(700.0));
        let mut z = tone(700.0, 8000);
        s.process(&mut z);
        assert!(s.active());
    }

    #[test]
    fn the_reset_forgets_the_history() {
        let x = tone(700.0, 4000);
        let a = run(700.0, 600.0, &x, 400);
        let mut s = ToneShifter::new();
        s.set_station(Some(700.0));
        s.set_target(Some(600.0));
        let mut junk = tone(300.0, 2000);
        s.process(&mut junk);
        s.reset();
        // the oscillators go on, the history is empty: the same tone begins as from silence (the level is right after the delay)
        let mut y = x.clone();
        s.process(&mut y);
        let (r, r0) = (cw_testkit::rms(&y[2000..]), cw_testkit::rms(&a[2000..]));
        assert!((20.0 * (r / r0).log10()).abs() < 0.3);
        assert!(y[..20].iter().all(|v| v.abs() < 0.2));
    }

    #[test]
    fn switching_off_fades_to_the_plain_sound_and_on_fades_in() {
        let x = tone(700.0, 8000);
        let mut s = ToneShifter::new();
        s.set_station(Some(700.0));
        s.set_target(Some(600.0));
        let mut y = x.clone();
        s.process(&mut y[..4000]);
        assert!(s.busy() && s.active());
        s.set_target(None);
        assert!(!s.active() && s.busy());
        s.process(&mut y[4000..]);
        // after FADE_SAMPLES samples the sound is the plain input again, bit for bit, and the shifter is idle
        let n = FADE_SAMPLES as usize;
        assert_eq!(&y[4000 + n..], &x[4000 + n..]);
        assert!(!s.busy());
        // on again: the first samples are still the plain sound, then it is shifted
        s.set_target(Some(600.0));
        assert!(s.busy());
        let mut z = tone(700.0, 4000);
        let z0 = z.clone();
        s.process(&mut z);
        assert!((z[0] - z0[0]).abs() < 0.05);
        let f = cw_testkit::peak_freq(&z[2000..]);
        assert!((f - 600.0).abs() < 3.0, "{f}");
    }

    #[test]
    fn the_cross_fade_does_not_depend_on_the_blocks() {
        let x = tone(1000.0, 4000);
        let go = |block: usize| {
            let mut s = ToneShifter::new();
            s.set_station(Some(1000.0));
            s.set_target(Some(600.0));
            let mut y = x.clone();
            // the switch is at sample 1700, whatever the block
            let mut at = 0;
            while at < y.len() {
                let end = if at < 1700 {
                    (at + block).min(1700)
                } else {
                    (at + block).min(y.len())
                };
                if at == 1700 {
                    s.set_station(None);
                }
                s.process(&mut y[at..end]);
                at = end;
            }
            y
        };
        let a = go(1);
        assert_eq!(a, go(64));
        assert_eq!(a, go(800));
    }

    #[test]
    fn switching_off_does_not_click() {
        for station in [400.0, 700.0, 1200.0] {
            let x = tone(station, 6000);
            let mut s = ToneShifter::new();
            s.set_station(Some(station));
            s.set_target(Some(600.0));
            let mut y = x.clone();
            s.process(&mut y[..3000]);
            s.set_target(None);
            s.process(&mut y[3000..]);
            let step = |a: usize, b: usize| {
                y[a..b]
                    .windows(2)
                    .map(|w| (w[1] - w[0]).abs())
                    .fold(0.0f32, f32::max)
            };
            let steady = step(1500, 2800).max(step(4000, 5800));
            assert!(step(2999, 3160) <= 2.0 * steady, "{station} Hz");
        }
    }
}
