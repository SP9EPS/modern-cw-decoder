//! Look-back buffer of recent 8 kHz audio (T14.2).
//!
//! In `Multi` mode the detector confirms a signal about 0.6-1.0 s after it starts, so a channel
//! opened at that moment loses the first character or two. The engine keeps the last
//! [`LOOKBACK_S`] seconds of audio here and feeds them to every channel it opens in `Multi` (and,
//! from T37.1, to a channel `Single` reopens on another track), so the channel starts that much
//! earlier in stream time. `push` never allocates (fixed ring buffer).

/// Length of the look-back buffer in seconds (SPEC §14, *tuned* on `pileup-v1` clips 1000-1099,
/// never on the gate clips). 3 s was the first choice; it puts a channel's first character about
/// 2.7 s after the channel start, where the neural decoder clears its GRU state after 3 s of
/// silence and loses it, so it was chosen: 2 s (decision 2026-11-21).
pub const LOOKBACK_S: f64 = 2.0;

/// Ring buffer holding the most recent samples, up to a fixed capacity.
#[derive(Clone, Debug)]
pub struct Lookback {
    buf: Vec<f32>,
    /// Index of the next write.
    head: usize,
    /// Samples currently held (≤ capacity).
    len: usize,
}

impl Lookback {
    /// Forgets the audio held (the capacity stays).
    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    /// Buffer for `seconds` of audio at `sample_rate` (rounded to whole samples; at least 0).
    pub fn new(seconds: f64, sample_rate: u32) -> Self {
        let cap = (seconds.max(0.0) * f64::from(sample_rate)).round() as usize;
        Lookback {
            buf: vec![0.0; cap],
            head: 0,
            len: 0,
        }
    }

    /// Append samples, dropping the oldest when full. Does not allocate.
    pub fn push(&mut self, audio: &[f32]) {
        let cap = self.buf.len();
        if cap == 0 {
            return;
        }
        // only the last `cap` samples of a long block can survive
        let audio = &audio[audio.len().saturating_sub(cap)..];
        let first = (cap - self.head).min(audio.len());
        self.buf[self.head..self.head + first].copy_from_slice(&audio[..first]);
        let rest = audio.len() - first;
        self.buf[..rest].copy_from_slice(&audio[first..]);
        self.head = (self.head + audio.len()) % cap;
        self.len = (self.len + audio.len()).min(cap);
    }

    /// Replace the contents of `out` with the held samples, oldest first.
    pub fn copy_to(&self, out: &mut Vec<f32>) {
        out.clear();
        let cap = self.buf.len();
        if self.len == 0 {
            return;
        }
        let start = (self.head + cap - self.len) % cap;
        let first = (cap - start).min(self.len);
        out.extend_from_slice(&self.buf[start..start + first]);
        out.extend_from_slice(&self.buf[..self.len - first]);
    }

    /// Number of samples held.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether no samples are held.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Bytes of the internal buffer (fixed after `new`), for the memory soak test.
    pub fn debug_buffer_bytes(&self) -> usize {
        self.buf.capacity() * std::mem::size_of::<f32>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(a: usize, b: usize) -> Vec<f32> {
        (a..b).map(|i| i as f32).collect()
    }

    #[test]
    fn keeps_the_last_samples_in_order() {
        let mut lb = Lookback::new(1.0, 10); // 10 samples
        assert!(lb.is_empty());
        let mut out = vec![99.0];
        lb.copy_to(&mut out);
        assert!(out.is_empty());
        lb.push(&ramp(0, 4));
        lb.copy_to(&mut out);
        assert_eq!(out, ramp(0, 4));
        lb.push(&ramp(4, 13)); // wraps
        assert_eq!(lb.len(), 10);
        lb.copy_to(&mut out);
        assert_eq!(out, ramp(3, 13));
        lb.push(&ramp(13, 40)); // longer than the buffer
        lb.copy_to(&mut out);
        assert_eq!(out, ramp(30, 40));
        lb.push(&[]);
        lb.copy_to(&mut out);
        assert_eq!(out, ramp(30, 40));
    }

    #[test]
    fn many_small_pushes_equal_one_large() {
        let mut a = Lookback::new(0.5, 8000);
        let mut b = Lookback::new(0.5, 8000);
        let x: Vec<f32> = (0..10_000).map(|i| (i as f32 * 0.37).sin()).collect();
        for c in x.chunks(256) {
            a.push(c);
        }
        b.push(&x);
        let (mut oa, mut ob) = (Vec::new(), Vec::new());
        a.copy_to(&mut oa);
        b.copy_to(&mut ob);
        assert_eq!(oa.len(), 4000);
        assert!(oa.iter().zip(&ob).all(|(p, q)| p.to_bits() == q.to_bits()));
        assert!(oa
            .iter()
            .zip(&x[6000..])
            .all(|(p, q)| p.to_bits() == q.to_bits()));
    }

    #[test]
    fn size_is_fixed() {
        let mut lb = Lookback::new(LOOKBACK_S, 8000);
        assert_eq!(lb.debug_buffer_bytes(), 16_000 * 4);
        for _ in 0..200 {
            lb.push(&[0.5; 256]);
        }
        assert_eq!(lb.len(), 16_000);
        assert_eq!(lb.debug_buffer_bytes(), 16_000 * 4);
        let mut z = Lookback::new(0.0, 8000);
        z.push(&[1.0; 10]);
        assert!(z.is_empty());
        assert_eq!(z.debug_buffer_bytes(), 0);
    }

    #[test]
    fn clear_forgets_the_audio_and_keeps_the_capacity() {
        let mut l = Lookback::new(1.0, 8000);
        l.push(&[1.0; 100]);
        assert_eq!(l.len(), 100);
        l.clear();
        assert!(l.is_empty());
        let mut out = Vec::new();
        l.copy_to(&mut out);
        assert!(out.is_empty());
        l.push(&[2.0; 10]);
        l.copy_to(&mut out);
        assert_eq!(out, vec![2.0; 10]);
    }
}
