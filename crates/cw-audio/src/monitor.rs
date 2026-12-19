//! The "tape recorder" of the Learn area (M49, T49.4): the last minutes of the input as 8 kHz audio in a ring buffer, and the
//! transport that decides what the learner hears: the live sound, a replay of the past, or a pause with the way back to live.
//!
//! Everything here is plain data and arithmetic (no device, no thread, no clock), so the device code of `cw-app` only moves the
//! samples: the buffer is allocated once ([`ReplayBuffer::new`]), so writing to it never allocates; the transport counts in
//! samples of the buffer, and the stream time of a sample is its index divided by [`RATE`] (the same time as the characters of the
//! engine, which counts the same input samples).
//!
//! A loop (T49.11) is a replay of a fragment `start..end` of the buffer that begins again at `start` when it reaches `end`: the position wraps,
//! the fragment fades out and in over [`LOOP_FADE`] samples at its two ends (no click), and the loop ends only on request ([`Transport::live_now`]
//! or a new replay).
//!
//! While a replay or a pause is in force the live sound is not played at all ([`Transport::live`] is false): there is one stream to
//! the output, the one at [`Transport::pos`], so the replay and the live sound never overlap.

/// The rate of the buffer, Hz (the rate of the decoder).
pub const RATE: u32 = 8000;
/// Seconds of audio the buffer holds (2.4 million samples, 9.6 MB of `f32`).
pub const BUFFER_S: usize = 300;

/// The shortest fragment a loop may have, seconds.
pub const MIN_LOOP_S: f64 = 0.5;
/// The length of the fade at each end of the fragment of a loop, samples (10 ms).
pub const LOOP_FADE: u64 = 80;

/// The speeds of a replay the Learn area offers (T49.5): 100, 75, 50 and 35 % of the speed of the sound (the quality of the time
/// stretch at each: `docs/results/t495-rozciaganie-czasu.md`).
pub const SPEEDS: [f32; 4] = [1.0, 0.75, 0.5, 0.35];

/// A ring buffer of the newest [`BUFFER_S`] seconds of 8 kHz audio. Samples are numbered from the first one written (the number
/// never wraps), so a position stays valid until the buffer has moved [`BUFFER_S`] seconds past it.
pub struct ReplayBuffer {
    data: Vec<f32>,
    head: u64,
}

impl ReplayBuffer {
    /// A buffer of [`BUFFER_S`] seconds, empty.
    pub fn new() -> Self {
        Self::with_capacity(BUFFER_S * RATE as usize)
    }

    /// A buffer of `n` samples (tests use short ones).
    pub fn with_capacity(n: usize) -> Self {
        ReplayBuffer {
            data: vec![0.0; n.max(1)],
            head: 0,
        }
    }

    /// The number of samples the buffer holds at most.
    pub fn capacity(&self) -> usize {
        self.data.len()
    }

    /// The number of samples written so far: the number of the next one.
    pub fn head(&self) -> u64 {
        self.head
    }

    /// The number of the oldest sample still in the buffer.
    pub fn oldest(&self) -> u64 {
        self.head.saturating_sub(self.data.len() as u64)
    }

    /// Writes one sample (the oldest one is lost when the buffer is full). Never allocates.
    pub fn push(&mut self, s: f32) {
        let i = (self.head % self.data.len() as u64) as usize;
        self.data[i] = s;
        self.head += 1;
    }

    /// Copies the samples from number `start` into `out`; returns how many were copied (fewer than `out.len()` at the head, none when
    /// `start` is not in the buffer: older than [`ReplayBuffer::oldest`] or not written yet).
    pub fn read(&self, start: u64, out: &mut [f32]) -> usize {
        if start < self.oldest() || start >= self.head {
            return 0;
        }
        let n = out.len().min((self.head - start) as usize);
        let cap = self.data.len() as u64;
        for (k, o) in out[..n].iter_mut().enumerate() {
            *o = self.data[((start + k as u64) % cap) as usize];
        }
        n
    }
}

impl Default for ReplayBuffer {
    fn default() -> Self {
        Self::new()
    }
}

/// Brings audio of any rate to [`RATE`] by averaging (each output sample is the mean of `rate / 8000` input samples, edge samples
/// weighted when the ratio is not whole), and writes it to a [`ReplayBuffer`]. It is the same simple filter in both editions; the
/// replay is for the ear, the decoder gets the audio as it always did.
pub struct Decimator {
    ratio: f64,
    sum: f64,
    filled: f64,
}

impl Decimator {
    /// A decimator for input of `rate` Hz (a rate below 8 kHz is taken as 8 kHz).
    pub fn new(rate: u32) -> Self {
        Decimator {
            ratio: f64::from(rate.max(RATE)) / f64::from(RATE),
            sum: 0.0,
            filled: 0.0,
        }
    }

    /// Writes the input to `buf`; it never allocates.
    pub fn process(&mut self, input: &[f32], buf: &mut ReplayBuffer) {
        for &x in input {
            let mut left = 1.0f64;
            while left > 1e-12 {
                let take = left.min(self.ratio - self.filled);
                self.sum += f64::from(x) * take;
                self.filled += take;
                left -= take;
                if self.filled >= self.ratio - 1e-12 {
                    buf.push((self.sum / self.ratio) as f32);
                    self.sum = 0.0;
                    self.filled = 0.0;
                }
            }
        }
    }
}

/// What the learner hears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The sound as it arrives.
    Live,
    /// The past, played on until it reaches the live sound again.
    Replay,
    /// Stopped at a point of the past; resuming goes on from there.
    Paused,
}

/// The place in the buffer that is played, and what to do with it. The play position only moves when the caller says how many samples
/// it took ([`Transport::advance`]); a replay that reaches the head is the live sound again.
#[derive(Clone, Debug)]
pub struct Transport {
    mode: Mode,
    pos: u64,
    /// The speed of a replay (T49.5): 1.0 plays the past as it was, less is slower (the sound is stretched, `cw-stretch`). The live
    /// sound always plays at 1.0.
    speed: f32,
    /// The fragment that is played again and again (T49.11): `start..end` in samples of the buffer; the play position stays inside it.
    looping: Option<(u64, u64)>,
}

impl Default for Transport {
    fn default() -> Self {
        Self::new()
    }
}

impl Transport {
    /// A transport that plays live from the start.
    pub fn new() -> Self {
        Transport {
            mode: Mode::Live,
            pos: 0,
            speed: 1.0,
            looping: None,
        }
    }

    /// The fragment of the loop, `start..end` in samples of the buffer, while there is one.
    pub fn loop_range(&self) -> Option<(u64, u64)> {
        self.looping
    }

    /// Whether a loop is in force.
    pub fn is_looping(&self) -> bool {
        self.looping.is_some()
    }

    /// Starts a loop on the fragment `start..end` (cut to what the buffer holds) from its beginning. A fragment shorter than [`MIN_LOOP_S`] is
    /// refused (`false`, nothing changes).
    pub fn start_loop(&mut self, buf: &ReplayBuffer, start: u64, end: u64) -> bool {
        let (start, end) = (start.max(buf.oldest()), end.min(buf.head()));
        if end < start + (MIN_LOOP_S * f64::from(RATE)) as u64 {
            return false;
        }
        self.looping = Some((start, end));
        self.pos = start;
        self.mode = Mode::Replay;
        true
    }

    /// The place `p` (a real number of samples, which may be before the start of the fragment: what waits in the output was played
    /// before the position wrapped, or after it for a stretched sound) mapped into the fragment of the loop; without a loop `p` itself.
    pub fn in_loop(&self, p: f64) -> f64 {
        match self.looping {
            Some((s, e)) => {
                let (s, len) = (s as f64, (e - s) as f64);
                s + (p - s).rem_euclid(len)
            }
            None => p,
        }
    }

    /// Applies the fade of the ends of the fragment to `chunk`, whose first sample has the number `first` (the part of the fragment near its
    /// start rises from 0, the part near its end falls to 0); without a loop it does nothing.
    pub fn fade(&self, first: u64, chunk: &mut [f32]) {
        let Some((s, e)) = self.looping else { return };
        for (k, v) in chunk.iter_mut().enumerate() {
            let p = first + k as u64;
            let up = (p.saturating_sub(s) + 1) as f32 / (LOOP_FADE + 1) as f32;
            let down = (e.saturating_sub(p)) as f32 / (LOOP_FADE + 1) as f32;
            *v *= up.min(down).min(1.0);
        }
    }

    /// The same place, but a position inside the loop is kept inside it: for a change of the speed during a loop, which goes on from the
    /// sound that is heard (`start` is clamped to the fragment).
    pub fn seek(&mut self, buf: &ReplayBuffer, start: u64) {
        match self.looping {
            Some((s, e)) => {
                // the fragment may have fallen off the buffer before `normalize` ran: the low end must not pass the high one
                let lo = s.max(buf.oldest());
                self.pos = start.clamp(lo, e.saturating_sub(1).max(lo));
                self.mode = Mode::Replay;
            }
            None => self.replay_from(buf, start),
        }
    }

    /// The mode.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Whether the live sound is the one that plays (false during a replay and a pause: the live monitor is muted).
    pub fn live(&self) -> bool {
        self.mode == Mode::Live
    }

    /// The number of the next sample to play.
    pub fn pos(&self) -> u64 {
        self.pos
    }

    /// The speed of a replay (1.0, or one of [`SPEEDS`]).
    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// Sets the speed of a replay (limited to 0.2..=1.0); the play position does not move.
    pub fn set_speed(&mut self, speed: f32) {
        self.speed = if speed.is_finite() {
            speed.clamp(0.2, 1.0)
        } else {
            1.0
        };
    }

    /// Samples between the play position and the head: how far behind the live sound the playback is.
    pub fn lag_samples(&self, buf: &ReplayBuffer) -> u64 {
        buf.head().saturating_sub(self.pos)
    }

    /// Plays on from sample `start` (clamped to what the buffer holds). A start at the head is the live sound.
    pub fn replay_from(&mut self, buf: &ReplayBuffer, start: u64) {
        self.looping = None;
        self.pos = start.clamp(buf.oldest(), buf.head());
        self.mode = if self.pos >= buf.head() {
            Mode::Live
        } else {
            Mode::Replay
        };
    }

    /// Plays the last `seconds` again (counted from the head).
    pub fn replay_last(&mut self, buf: &ReplayBuffer, seconds: f64) {
        let back = (seconds.max(0.0) * f64::from(RATE)) as u64;
        self.replay_from(buf, buf.head().saturating_sub(back));
    }

    /// Plays on from the stream time `t_s` (a word of the text), `lead_s` earlier.
    pub fn replay_from_time(&mut self, buf: &ReplayBuffer, t_s: f64, lead_s: f64) {
        let t = (t_s - lead_s).max(0.0);
        self.replay_from(buf, (t * f64::from(RATE)) as u64);
    }

    /// Stops at `heard`, the sample that is being heard now (the play position minus what waits in the output; at live, the head).
    pub fn pause(&mut self, buf: &ReplayBuffer, heard: u64) {
        self.pos = heard.clamp(buf.oldest(), buf.head());
        self.mode = Mode::Paused;
    }

    /// Goes on after a pause from where it stopped (a loop goes on as a loop); it does nothing in the other modes.
    pub fn resume(&mut self, buf: &ReplayBuffer) {
        if self.mode == Mode::Paused {
            self.mode = Mode::Replay;
            self.normalize(buf);
        }
    }

    /// Jumps to the live sound.
    pub fn live_now(&mut self, buf: &ReplayBuffer) {
        self.looping = None;
        self.pos = buf.head();
        self.mode = Mode::Live;
    }

    /// How many samples can be played now: at most `want`, none while paused.
    pub fn available(&mut self, buf: &ReplayBuffer, want: usize) -> usize {
        self.normalize(buf);
        if self.mode == Mode::Paused {
            return 0;
        }
        // a loop plays up to the end of its fragment, then the position wraps (`advance`)
        let limit = self.looping.map_or(buf.head(), |(_, e)| e);
        want.min(limit.saturating_sub(self.pos) as usize)
    }

    /// Copies up to `out.len()` samples from the play position and moves it; returns how many (0 while paused). A replay that
    /// reaches the head becomes the live sound.
    pub fn take(&mut self, buf: &ReplayBuffer, out: &mut [f32]) -> usize {
        let n = self.available(buf, out.len());
        let got = buf.read(self.pos, &mut out[..n]);
        self.advance(buf, got);
        got
    }

    /// Moves the play position by `n` samples that were played; the end of a replay is the live sound.
    pub fn advance(&mut self, buf: &ReplayBuffer, n: usize) {
        self.pos += n as u64;
        if let Some((s, e)) = self.looping {
            if self.pos >= e {
                self.pos = s + (self.pos - s) % (e - s);
            }
        }
        self.normalize(buf);
    }

    /// The position fell off the old end of the buffer: it goes to the oldest sample; a replay at the head is live. A loop whose fragment
    /// fell off the old end of the buffer is cut to what is left, and ends (the replay goes on) when that is shorter than [`MIN_LOOP_S`].
    fn normalize(&mut self, buf: &ReplayBuffer) {
        if let Some((s, e)) = self.looping {
            if s < buf.oldest() {
                if e >= buf.oldest() + (MIN_LOOP_S * f64::from(RATE)) as u64 {
                    self.looping = Some((buf.oldest(), e));
                } else {
                    self.looping = None;
                }
            }
        }
        self.pos = self.pos.max(buf.oldest());
        if self.mode == Mode::Replay && self.looping.is_none() && self.pos >= buf.head() {
            self.mode = Mode::Live;
            self.pos = buf.head();
        }
    }
}

/// The stream time of a sample number, seconds.
pub fn time_of(sample: u64) -> f64 {
    sample as f64 / f64::from(RATE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(n: usize, cap: usize) -> ReplayBuffer {
        let mut b = ReplayBuffer::with_capacity(cap);
        for i in 0..n {
            b.push(i as f32);
        }
        b
    }

    #[test]
    fn the_buffer_keeps_the_newest_samples_and_numbers_never_wrap() {
        let mut b = filled(10, 16);
        assert_eq!((b.oldest(), b.head()), (0, 10));
        let mut out = [0.0f32; 4];
        assert_eq!(b.read(3, &mut out), 4);
        assert_eq!(out, [3.0, 4.0, 5.0, 6.0]);
        // at the head fewer come, past it none
        assert_eq!(b.read(8, &mut out), 2);
        assert_eq!(b.read(10, &mut out), 0);
        // it wraps: 40 samples through 16 places keep 24..40
        for i in 10..40 {
            b.push(i as f32);
        }
        assert_eq!((b.oldest(), b.head()), (24, 40));
        assert_eq!(b.read(23, &mut out), 0, "the lost ones are not there");
        assert_eq!(b.read(24, &mut out), 4);
        assert_eq!(out, [24.0, 25.0, 26.0, 27.0]);
        // a read across the end of the storage
        assert_eq!(b.read(30, &mut out), 4);
        assert_eq!(out, [30.0, 31.0, 32.0, 33.0]);
        // exactly full, oldest is 0 again when it has not yet gone past
        assert_eq!(filled(16, 16).oldest(), 0);
        assert_eq!(filled(17, 16).oldest(), 1);
    }

    #[test]
    fn the_default_buffer_is_five_minutes_of_8_khz() {
        let b = ReplayBuffer::new();
        assert_eq!(b.capacity(), 300 * 8000);
        assert_eq!(
            b.capacity() * 4,
            9_600_000,
            "2.4 million samples of 4 bytes"
        );
    }

    #[test]
    fn the_decimator_averages_and_keeps_the_rate() {
        let mut b = ReplayBuffer::with_capacity(100_000);
        let mut d = Decimator::new(48_000);
        let input: Vec<f32> = (0..48_000).map(|i| (i % 6) as f32).collect();
        d.process(&input, &mut b);
        assert_eq!(b.head(), 8000);
        let mut out = [0.0f32; 3];
        b.read(0, &mut out);
        assert!(out.iter().all(|x| (x - 2.5).abs() < 1e-5), "{out:?}");
        // a ratio that is not whole: 44.1 kHz gives 8 kHz within a sample, whatever the blocks
        let mut b2 = ReplayBuffer::with_capacity(100_000);
        let mut d2 = Decimator::new(44_100);
        for block in vec![0.5f32; 44_100].chunks(1000) {
            d2.process(block, &mut b2);
        }
        assert!((b2.head() as i64 - 8000).abs() <= 1, "{}", b2.head());
        let mut one = [0.0f32; 1];
        b2.read(100, &mut one);
        assert!((one[0] - 0.5).abs() < 1e-5);
        // the blocks do not matter
        let mut b3 = ReplayBuffer::with_capacity(100_000);
        let mut d3 = Decimator::new(44_100);
        d3.process(&vec![0.5f32; 44_100], &mut b3);
        assert_eq!(b3.head(), b2.head());
    }

    #[test]
    fn a_replay_of_the_last_seconds_is_clamped_to_the_buffer_and_plays_up_to_live() {
        let mut b = filled(100, 100);
        let mut t = Transport::new();
        assert!(t.live());
        // 20 s of 8 kHz is more than there is: it starts at the oldest sample
        t.replay_last(&b, 20.0);
        assert_eq!((t.mode(), t.pos()), (Mode::Replay, 0));
        assert!(!t.live());
        let mut out = [0.0f32; 60];
        assert_eq!(t.take(&b, &mut out), 60);
        assert_eq!(out[59], 59.0);
        assert_eq!(t.lag_samples(&b), 40);
        // new audio arrives while the past plays: the lag stays, the replay goes on
        for i in 100..110 {
            b.push(i as f32);
        }
        assert_eq!(t.lag_samples(&b), 50);
        let mut rest = [0.0f32; 100];
        assert_eq!(t.take(&b, &mut rest), 50);
        // the end of the replay is live again, with no lag
        assert!(t.live());
        assert_eq!(t.lag_samples(&b), 0);
        assert_eq!(t.take(&b, &mut rest), 0);
    }

    #[test]
    fn the_live_sound_is_muted_during_a_replay_and_a_pause() {
        let mut b = filled(8000 * 3, 8000 * 10);
        let mut t = Transport::new();
        t.replay_last(&b, 1.0);
        let mut out = [0.0f32; 16];
        t.take(&b, &mut out);
        // what plays is from the past, not the newest samples
        assert!((out[0] - (8000 * 2) as f32).abs() < 0.5);
        assert!(!t.live());
        t.pause(&b, t.pos());
        assert_eq!(t.mode(), Mode::Paused);
        assert!(!t.live());
        for _ in 0..500 {
            b.push(0.25);
        }
        assert_eq!(t.available(&b, 100), 0, "nothing plays during a pause");
        assert_eq!(t.take(&b, &mut out), 0);
    }

    #[test]
    fn a_pause_goes_on_from_the_same_place_and_live_catches_the_head() {
        let mut b = filled(1000, 4000);
        let mut t = Transport::new();
        // pause at live: the position is the head of that moment
        t.pause(&b, b.head());
        for i in 1000..1800 {
            b.push(i as f32);
        }
        assert_eq!(t.lag_samples(&b), 800, "the lag grows while paused");
        t.resume(&b);
        assert_eq!(t.mode(), Mode::Replay);
        let mut out = [0.0f32; 4];
        assert_eq!(t.take(&b, &mut out), 4);
        assert_eq!(
            out,
            [1000.0, 1001.0, 1002.0, 1003.0],
            "from where it stopped"
        );
        assert_eq!(t.speed(), 1.0, "a replay is at full speed unless told");
        t.set_speed(0.5);
        assert_eq!(t.speed(), 0.5);
        t.set_speed(f32::NAN);
        assert_eq!(t.speed(), 1.0);
        // "Live" jumps to the head
        t.live_now(&b);
        assert!(t.live());
        assert_eq!(t.lag_samples(&b), 0);
        // a resume with nothing to resume does nothing
        t.resume(&b);
        assert!(t.live());
    }

    #[test]
    fn a_pause_in_a_buffer_that_moved_on_falls_to_the_oldest_sample() {
        let mut b = filled(50, 50);
        let mut t = Transport::new();
        t.pause(&b, 10);
        for _ in 0..100 {
            b.push(1.0);
        }
        assert_eq!(b.oldest(), 100);
        t.resume(&b);
        assert_eq!(t.available(&b, 1000), 50);
        assert_eq!(t.pos(), 100);
    }

    #[test]
    fn a_replay_from_a_time_starts_a_little_before_it() {
        let b = filled(8000 * 10, 8000 * 20);
        let mut t = Transport::new();
        t.replay_from_time(&b, 4.0, 0.5);
        assert_eq!(t.pos(), 28_000);
        assert!((time_of(t.pos()) - 3.5).abs() < 1e-9);
        // a time at or after the head is live
        t.replay_from_time(&b, 12.0, 0.0);
        assert!(t.live());
    }

    #[test]
    fn a_loop_wraps_at_its_end_and_never_reaches_live() {
        let mut b = filled(8000 * 10, 8000 * 20);
        let mut t = Transport::new();
        // too short a fragment is refused and nothing changes
        assert!(!t.start_loop(&b, 1000, 1000 + 3999));
        assert!(t.live() && !t.is_looping());
        // 2 s from 3 s to 5 s, the end cut to the head
        assert!(t.start_loop(&b, 8000 * 3, 8000 * 5));
        assert_eq!(t.loop_range(), Some((24_000, 40_000)));
        assert_eq!((t.mode(), t.pos()), (Mode::Replay, 24_000));
        let mut out = vec![0.0f32; 5000];
        let mut seen = Vec::new();
        for _ in 0..8 {
            let n = t.take(&b, &mut out);
            assert!(n > 0);
            seen.extend_from_slice(&out[..n]);
        }
        // a take never goes past the end: every sample is inside the fragment, and the second pass begins at the start again
        assert!(seen.iter().all(|&v| (24_000.0..40_000.0).contains(&v)));
        assert_eq!(
            seen[16_000], 24_000.0,
            "the sample after the last one is the first"
        );
        assert_eq!(seen[15_999], 39_999.0);
        assert_eq!(
            t.mode(),
            Mode::Replay,
            "a loop that is at the head of the buffer is not live"
        );
        // new sound arrives and the loop is the same
        for i in 0..1000 {
            b.push(i as f32);
        }
        assert_eq!(t.loop_range(), Some((24_000, 40_000)));
        // `in_loop` maps a place before the start (what waits in the output) to the end of the fragment
        assert!((t.in_loop(23_900.0) - 39_900.0).abs() < 1e-9);
        assert!((t.in_loop(30_000.0) - 30_000.0).abs() < 1e-9);
        assert!((t.in_loop(40_100.0) - 24_100.0).abs() < 1e-9);
    }

    #[test]
    fn a_loop_ends_on_live_a_new_replay_and_a_pause_keeps_it() {
        let b = filled(8000 * 10, 8000 * 20);
        let mut t = Transport::new();
        assert!(t.start_loop(&b, 8000, 8000 * 4));
        t.pause(&b, 16_000);
        assert_eq!(t.mode(), Mode::Paused);
        assert!(t.is_looping(), "a pause keeps the loop");
        t.resume(&b);
        assert!(t.is_looping() && t.mode() == Mode::Replay);
        assert_eq!(t.pos(), 16_000);
        // a change of speed seeks inside the loop and keeps it
        t.seek(&b, 20_000);
        assert!(t.is_looping() && t.pos() == 20_000);
        t.seek(&b, 90_000);
        assert_eq!(
            t.pos(),
            31_999,
            "a seek beyond the end stays in the fragment"
        );
        // a new replay is not a loop; "Live" ends it
        t.replay_last(&b, 1.0);
        assert!(!t.is_looping());
        assert!(t.start_loop(&b, 8000, 8000 * 4));
        t.live_now(&b);
        assert!(!t.is_looping() && t.live());
        assert_eq!(t.lag_samples(&b), 0);
    }

    #[test]
    fn the_fade_makes_the_ends_of_the_fragment_silent_and_the_middle_whole() {
        let b = filled(8000 * 3, 8000 * 5);
        let mut t = Transport::new();
        assert!(t.start_loop(&b, 8000, 8000 * 2));
        let mut x = vec![1.0f32; 8000];
        t.fade(8000, &mut x);
        // rises from near 0 at the start, falls to near 0 at the last sample, is 1 in the middle
        assert!(x[0] < 0.02 && x[7999] < 0.02);
        assert!((x[4000] - 1.0).abs() < 1e-6);
        assert!(x[..80].windows(2).all(|w| w[1] > w[0]));
        assert!(x[7920..].windows(2).all(|w| w[1] < w[0]));
        // no loop: nothing changes
        let mut t2 = Transport::new();
        let mut y = vec![1.0f32; 100];
        t2.replay_from(&b, 8000);
        t2.fade(8000, &mut y);
        assert!(y.iter().all(|&v| v == 1.0));
    }

    #[test]
    fn a_loop_whose_fragment_fell_off_the_buffer_is_cut_and_then_ends() {
        let mut b = filled(100, 100);
        let mut t = Transport::new();
        // 0.5 s is the shortest loop: 4000 samples in a buffer of 100 cannot hold one
        assert!(!t.start_loop(&b, 0, 100));
        let mut b2 = filled(16_000, 16_000);
        assert!(t.start_loop(&b2, 0, 8000));
        for _ in 0..2000 {
            b2.push(0.0);
        }
        let mut out = [0.0f32; 16];
        t.take(&b2, &mut out);
        assert_eq!(t.loop_range(), Some((2000, 8000)));
        for _ in 0..4000 {
            b2.push(0.0);
        }
        t.take(&b2, &mut out);
        assert!(!t.is_looping(), "less than half a second is left");
        let _ = &mut b;
    }

    #[test]
    fn a_seek_in_a_loop_whose_fragment_fell_off_the_buffer_does_not_panic() {
        let mut b = filled(16_000, 16_000);
        let mut t = Transport::new();
        assert!(t.start_loop(&b, 0, 8000));
        // the whole fragment falls off before anything is played (no `normalize` yet)
        for _ in 0..10_000 {
            b.push(0.0);
        }
        t.seek(&b, 5000);
        assert!(t.pos() >= b.oldest());
    }
}
