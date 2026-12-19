//! Time stretch of 8 kHz audio that keeps the pitch and the level: the slow replay of the Learn area (M49, T49.5). The module [`shift`] is the
//! other half of the sound of that area: the station played at a tone of the learner's choice (T49.10).
//!
//! The method is WSOLA (waveform similarity overlap-add). The output is built from frames of [`WIN`] samples laid down every
//! [`HOP`] output samples with a Hann window (the two halves of neighbouring windows add up to 1, so the level is kept). Frame `k`
//! is cut from the input near the place `k * HOP * r` (`r` is the speed: 0.5 plays at half speed, so the output is twice as long);
//! within `+-`[`TOL`] samples of it the cut is moved to where the input best continues the frame before (the largest normalised
//! cross-correlation of the part that overlaps), so a tone stays in phase across the joins: no pitch change and no clicks.
//!
//! The stretcher is a stream: [`Stretcher::push`] takes input of any block size and appends the output that is ready. A frame is
//! made only when the input holds all it needs, and nothing depends on where the blocks ended, so the output is the same bit for bit
//! whatever the blocks were. It allocates only when its buffers grow (a few kilobytes, once). Pure arithmetic: the program and the
//! page (through `cw-web`) run this one code.

pub mod farnsworth;
pub mod magnify;
pub mod shift;
pub use farnsworth::Farnsworth;
pub use shift::ToneShifter;

use std::f64::consts::PI;

/// The rate of the audio, Hz.
pub const RATE: u32 = 8000;
/// Samples between the starts of two output frames (5 ms).
pub const HOP: usize = 40;
/// The length of a frame (10 ms: four periods of a 400 Hz tone).
pub const WIN: usize = 2 * HOP;
/// How far a cut may be moved from its nominal place, samples (4 ms each way: more than a period of a 300 Hz tone).
pub const TOL: usize = 32;
/// The slowest speed accepted.
pub const MIN_SPEED: f64 = 0.2;
/// The fastest speed accepted.
pub const MAX_SPEED: f64 = 2.0;

/// A stream that stretches time by `1 / speed`.
pub struct Stretcher {
    speed: f64,
    window: [f32; WIN],
    /// The input not yet dropped; `inp[0]` is the sample number `base`.
    inp: Vec<f32>,
    base: u64,
    /// The number of the next input sample that will arrive.
    next_in: u64,
    /// The nominal start of the next frame in input samples (the cut is moved from here).
    nominal: f64,
    /// The start of the frame cut last (`None` before the first frame).
    prev: Option<u64>,
    /// The second half of the last frame, windowed, waiting for the first half of the next one.
    tail: [f32; HOP],
    /// The place of the next output sample in the input, in samples (the number of the input sample that is being heard).
    src_next: f64,
}

impl Stretcher {
    /// A stretcher at `speed` (clamped to [`MIN_SPEED`]..=[`MAX_SPEED`]) for input whose first sample has the number `origin`
    /// (the numbers only matter for [`Stretcher::source_pos`]).
    pub fn new(speed: f64, origin: u64) -> Self {
        let mut window = [0.0f32; WIN];
        for (i, w) in window.iter_mut().enumerate() {
            *w = (0.5 - 0.5 * (2.0 * PI * i as f64 / WIN as f64).cos()) as f32;
        }
        Stretcher {
            speed: clamp_speed(speed),
            window,
            inp: Vec::new(),
            base: origin,
            next_in: origin,
            nominal: origin as f64,
            prev: None,
            tail: [0.0; HOP],
            src_next: origin as f64,
        }
    }

    /// The speed now (1 is the speed of the input).
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Changes the speed from the next frame on (clamped as in [`Stretcher::new`]); the joins stay in phase.
    pub fn set_speed(&mut self, speed: f64) {
        self.speed = clamp_speed(speed);
    }

    /// The number of the input sample that the next output sample belongs to (a real number: the output is longer or shorter than
    /// the input). The sound that is heard is at this place, minus what was already given out and not yet played.
    pub fn source_pos(&self) -> f64 {
        self.src_next
    }

    /// Takes the next samples of the input and appends the output that is ready to `out`.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.inp.extend_from_slice(input);
        self.next_in += input.len() as u64;
        while self.step(out) {}
        self.drop_old();
    }

    /// The input after the end: `WIN + TOL + HOP` samples of silence are pushed, so the last real samples come out as well.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        let zeros = vec![0.0f32; WIN + TOL + HOP];
        self.push(&zeros, out);
    }

    /// Makes one frame if the input holds all it needs; false when it has to wait.
    fn step(&mut self, out: &mut Vec<f32>) -> bool {
        let nom = self.nominal.max(self.base as f64).round() as u64;
        // the frame may be cut as far as TOL after the nominal place: all that, and the whole frame, must be there
        let first = nom.saturating_sub(TOL as u64).max(self.base);
        let last = nom + TOL as u64;
        if last + WIN as u64 > self.next_in {
            return false;
        }
        let start = match self.prev {
            None => self.base,
            Some(p) => self.best_cut(p, first, last),
        };
        let off = (start - self.base) as usize;
        let frame = &self.inp[off..off + WIN];
        // first half: adds to the tail of the frame before, and is final
        for (i, t) in self.tail.iter().enumerate() {
            out.push(t + self.window[i] * frame[i]);
        }
        for (i, t) in self.tail.iter_mut().enumerate() {
            *t = self.window[HOP + i] * frame[HOP + i];
        }
        self.prev = Some(start);
        self.src_next = self.nominal + HOP as f64;
        self.nominal += HOP as f64 * self.speed;
        true
    }

    /// The cut in `first..=last` whose first `HOP` samples best match the natural continuation of the frame cut at `prev`.
    fn best_cut(&self, prev: u64, first: u64, last: u64) -> u64 {
        let nominal = self.nominal.max(self.base as f64).round() as u64;
        let t0 = (prev + HOP as u64 - self.base) as usize;
        let template = &self.inp[t0..t0 + HOP];
        let et: f32 = template.iter().map(|x| x * x).sum();
        if et < 1e-12 * HOP as f32 {
            return nominal.clamp(first, last);
        }
        let mut best = (f32::NEG_INFINITY, nominal.clamp(first, last));
        for c in first..=last {
            let o = (c - self.base) as usize;
            let cand = &self.inp[o..o + HOP];
            let (mut dot, mut e) = (0.0f32, 0.0f32);
            for (a, b) in template.iter().zip(cand) {
                dot += a * b;
                e += b * b;
            }
            let score = dot / (e + 1e-12 * HOP as f32).sqrt();
            // ties go to the place nearest the nominal one: the same sound is not slid about
            let near = c.abs_diff(nominal);
            if score > best.0 || (score == best.0 && near < best.1.abs_diff(nominal)) {
                best = (score, c);
            }
        }
        best.1
    }

    /// Drops the input that no later frame needs.
    fn drop_old(&mut self) {
        let nom = self.nominal.max(self.base as f64).round() as u64;
        let mut keep = nom.saturating_sub(TOL as u64);
        if let Some(p) = self.prev {
            keep = keep.min(p + HOP as u64);
        }
        let keep = keep.max(self.base).min(self.next_in);
        let n = (keep - self.base) as usize;
        if n >= 4096 {
            self.inp.drain(..n);
            self.base = keep;
        }
    }
}

fn clamp_speed(s: f64) -> f64 {
    if s.is_finite() {
        s.clamp(MIN_SPEED, MAX_SPEED)
    } else {
        1.0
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

    fn run(speed: f64, x: &[f32], block: usize) -> Vec<f32> {
        let mut s = Stretcher::new(speed, 0);
        let mut out = Vec::new();
        for b in x.chunks(block) {
            s.push(b, &mut out);
        }
        out
    }

    #[test]
    fn the_output_is_as_long_as_the_input_over_the_speed() {
        let x = tone(600.0, 8000 * 4);
        for r in [1.0, 0.75, 0.5, 0.35] {
            let y = run(r, &x, 1000);
            let want = x.len() as f64 / r;
            assert!(
                (y.len() as f64 - want).abs() < 0.02 * want,
                "r {r}: {} for {want}",
                y.len()
            );
        }
    }

    #[test]
    fn the_blocks_do_not_change_a_bit_of_the_output() {
        let x: Vec<f32> = tone(600.0, 8000 * 3)
            .iter()
            .enumerate()
            .map(|(i, v)| v + 0.1 * (((i * 7919) % 101) as f32 / 101.0 - 0.5))
            .collect();
        let a = run(0.5, &x, 64);
        assert_eq!(a, run(0.5, &x, 800));
        assert_eq!(a, run(0.5, &x, 4096));
        assert_eq!(a, run(0.5, &x, 1));
    }

    #[test]
    fn a_tone_keeps_its_pitch_and_its_level() {
        let x = tone(600.0, 8000 * 4);
        let y = run(0.5, &x, 512);
        let mid = &y[8000..8000 + 8000];
        let f = cw_testkit::peak_freq(mid);
        assert!((f - 600.0).abs() < 6.0, "{f}");
        let (a, b) = (cw_testkit::rms(&x[4000..28000]), cw_testkit::rms(mid));
        assert!((20.0 * (b / a).log10()).abs() < 1.5, "{a} {b}");
    }

    #[test]
    fn the_speed_can_change_in_the_stream_and_the_place_follows_it() {
        let x = tone(600.0, 8000 * 4);
        let mut s = Stretcher::new(1.0, 1000);
        let mut out = Vec::new();
        s.push(&x[..16000], &mut out);
        let at = s.source_pos();
        let n0 = out.len();
        s.set_speed(0.5);
        assert!((s.speed() - 0.5).abs() < 1e-12);
        s.push(&x[16000..], &mut out);
        // 0.5 s of output later the place has moved by about half as much
        let moved = s.source_pos() - at;
        let given = (out.len() - n0) as f64;
        assert!((moved / given - 0.5).abs() < 0.05, "{moved} {given}");
        // a speed that is nonsense is brought into range
        s.set_speed(f64::NAN);
        assert!((s.speed() - 1.0).abs() < 1e-12);
        s.set_speed(0.0);
        assert!((s.speed() - MIN_SPEED).abs() < 1e-12);
    }

    #[test]
    fn silence_stays_silent_and_finish_gives_out_the_end() {
        let mut s = Stretcher::new(0.5, 0);
        let mut out = Vec::new();
        s.push(&vec![0.0f32; 8000], &mut out);
        assert!(out.iter().all(|&v| v == 0.0));
        let mut s2 = Stretcher::new(0.5, 0);
        let mut o2 = Vec::new();
        s2.push(&tone(600.0, 8000), &mut o2);
        let before = o2.len();
        s2.finish(&mut o2);
        assert!(o2.len() > before);
        assert!((o2.len() as f64 - 16000.0).abs() < 1200.0, "{}", o2.len());
    }
}
