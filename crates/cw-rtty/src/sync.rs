//! Character framing (T36.6, SPEC §17.10): start-edge detection, bit sampling, stop-bit check,
//! resynchronisation after a framing error, bit-rate tracking.

use crate::demod::{Atc, Decision, DemodSample};
use std::collections::VecDeque;

/// Sampling points of the start bit, the five data bits and the stop bit, in bits after the
/// mark→space crossing of the demodulator output.
pub const BIT_OFFSETS: [f64; 7] = [0.5, 1.5, 2.5, 3.5, 4.5, 5.5, 6.75];
/// After a good character the next start edge is searched from this many bits after its crossing.
pub const NEXT_HUNT_BITS: f64 = 7.0;
/// Shortest mark before a start edge, in bits (the stop bit is 1.5 bits). *(tuned)*
pub const MIN_MARK_BITS: f64 = 0.75;
/// Weight of the measured crossing against the predicted one (previous good crossing + 7.5 bits)
/// when they are within [`FLYWHEEL_WINDOW_BITS`]. *(tuned)*
pub const FLYWHEEL_GAIN: f64 = 0.3;
/// Largest distance (bits) of a crossing from the prediction that the flywheel corrects.
pub const FLYWHEEL_WINDOW_BITS: f64 = 0.5;
/// Largest relative deviation of the tracked bit time from nominal.
pub const MAX_RATE_DEV: f64 = 0.01;
/// Step of the bit-time tracker per back-to-back character. *(tuned)*
pub const RATE_GAIN: f64 = 0.1;

/// Flywheel through fades (T36.19): characters sampled at the predicted place when the start edge
/// does not come, and a weak stop bit accepted when the timing agrees.
#[derive(Clone, Debug, PartialEq)]
pub struct FadeFlywheel {
    /// At most this many forced frames in a row. *(tuned)*
    pub max_forced: u32,
    /// A forced frame is dropped when its start bit is mark with an LLR above this (end of text). *(tuned)*
    pub start_max: f32,
    /// A frame timed by the prediction is kept when its stop-bit LLR is above this (negative). *(tuned)*
    pub weak_stop: f32,
}

impl Default for FadeFlywheel {
    fn default() -> Self {
        FadeFlywheel {
            max_forced: 3,
            start_max: 1.0,
            weak_stop: -2.0,
        }
    }
}

/// One framed character before ITA2 decoding.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// Baseband time of the start edge's crossing (subtract the demodulator delay for audio time).
    pub t_cross: f64,
    /// LLR of the start bit (negative for a good frame).
    pub llr_start: f32,
    /// LLRs of the data bits `b1..b5`.
    pub llr: [f32; 5],
    /// LLR of the stop bit (positive for a good frame).
    pub llr_stop: f32,
}

#[derive(Clone, Debug)]
enum State {
    Hunt {
        not_before: f64,
    },
    InChar {
        t_cross: f64,
        k: usize,
        llr: [f32; 7],
        amp: [[f64; 2]; 7],
        /// Started at the prediction without a start edge.
        forced: bool,
        /// Its start agrees with the prediction (forced, or a crossing inside the window).
        timed: bool,
    },
}

/// Framing state machine over demodulator samples.
pub struct Sync {
    tb_nom: f64,
    tb: f64,
    decision: Decision,
    state: State,
    buf: VecDeque<DemodSample>,
    idx: usize,
    last_good: Option<f64>,
    framing_errors: u64,
    /// Start of the current run of positive LLR (mark) while hunting.
    mark_since: Option<f64>,
    /// Squelch gate: while closed, good frames are neither learned nor emitted (T36.20).
    open: bool,
    squelched: u64,
    flywheel: Option<FadeFlywheel>,
    forced_run: u32,
    forced: u64,
}

impl Sync {
    /// A synchroniser for `baud`, combining tones by `decision`.
    pub fn new(baud: f64, decision: Decision) -> Self {
        let tb = 1.0 / baud;
        Sync {
            tb_nom: tb,
            tb,
            decision,
            state: State::Hunt { not_before: 0.0 },
            buf: VecDeque::new(),
            idx: 0,
            last_good: None,
            framing_errors: 0,
            mark_since: None,
            open: true,
            squelched: 0,
            flywheel: None,
            forced_run: 0,
            forced: 0,
        }
    }

    /// Current bit time estimate, seconds.
    pub fn bit_time(&self) -> f64 {
        self.tb
    }

    /// Turns the fade flywheel on (`Some`) or off.
    pub fn set_flywheel(&mut self, f: Option<FadeFlywheel>) {
        self.flywheel = f;
    }

    /// Forced (flywheel) frames emitted so far.
    pub fn forced_frames(&self) -> u64 {
        self.forced
    }

    /// Sets the squelch gate (open = frames pass).
    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// Good frames dropped by the closed squelch.
    pub fn squelched(&self) -> u64 {
        self.squelched
    }

    /// Frames rejected because the start bit or the stop bit was wrong.
    pub fn framing_errors(&self) -> u64 {
        self.framing_errors
    }

    /// Consumes one demodulator sample; appends finished frames to `out` and learns their bit centres
    /// into `atc`.
    pub fn push(&mut self, s: &DemodSample, atc: &mut Atc, out: &mut Vec<Frame>) {
        self.buf.push_back(*s);
        while self.idx < self.buf.len() {
            if self.idx == 0 {
                self.idx = 1;
                continue;
            }
            let (p, c) = (self.buf[self.idx - 1], self.buf[self.idx]);
            self.step(p, c, atc, out);
        }
        self.trim();
    }

    /// Bytes held in the sample buffer (for memory-bound tests).
    pub fn debug_buffer_bytes(&self) -> usize {
        self.buf.capacity() * std::mem::size_of::<DemodSample>()
    }

    fn trim(&mut self) {
        if self.idx < 2 {
            return;
        }
        let keep_from = match &self.state {
            // hunting needs only the last processed sample (rewinds start from a character)
            // (with the fade flywheel also the samples from the predicted next start on)
            State::Hunt { .. } => {
                let t = self.buf[self.idx - 1].t_s;
                match (&self.flywheel, self.last_good) {
                    (Some(_), Some(prev)) => t.min(prev + 7.5 * self.tb),
                    _ => t,
                }
            }
            // a framing error rewinds to just after the crossing
            State::InChar { t_cross, .. } => *t_cross,
        };
        // keep one sample at or before the anchor (for interpolation and the crossing test)
        while self.buf.len() > 2 && self.idx > 1 && self.buf[1].t_s <= keep_from {
            self.buf.pop_front();
            self.idx -= 1;
        }
    }

    fn step(&mut self, p: DemodSample, c: DemodSample, atc: &mut Atc, out: &mut Vec<Frame>) {
        match &mut self.state {
            State::Hunt { not_before } => {
                if c.llr > 0.0 && (p.llr <= 0.0 || self.mark_since.is_none()) {
                    self.mark_since = Some(c.t_s);
                }
                let pred = self.last_good.map(|prev| prev + 7.5 * self.tb);
                // no start edge up to the end of the window: sample at the prediction (fade flywheel)
                if let (Some(fw), Some(pr)) = (&self.flywheel, pred) {
                    if self.forced_run < fw.max_forced
                        && c.t_s >= pr + FLYWHEEL_WINDOW_BITS * self.tb
                        && pr >= *not_before
                    {
                        self.forced_run += 1;
                        self.state = State::InChar {
                            t_cross: pr,
                            k: 0,
                            llr: [0.0; 7],
                            amp: [[0.0; 2]; 7],
                            forced: true,
                            timed: true,
                        };
                        self.rewind_in_char(pr);
                        return;
                    }
                }
                if c.t_s >= *not_before && p.llr > 0.0 && c.llr <= 0.0 {
                    let f = f64::from(p.llr) / f64::from(p.llr - c.llr);
                    let mut t_cross = p.t_s + f * (c.t_s - p.t_s);
                    let mut timed = false;
                    if let Some(pr) = pred {
                        if (t_cross - pr).abs() < FLYWHEEL_WINDOW_BITS * self.tb {
                            t_cross = pr + FLYWHEEL_GAIN * (t_cross - pr);
                            timed = true;
                        }
                    }
                    // a start bit follows at least MIN_MARK_BITS of mark (the stop bit or idle)
                    let long_mark = self
                        .mark_since
                        .is_some_and(|t0| t_cross - t0 >= MIN_MARK_BITS * self.tb);
                    self.mark_since = None;
                    if t_cross >= *not_before && long_mark {
                        self.state = State::InChar {
                            t_cross,
                            k: 0,
                            llr: [0.0; 7],
                            amp: [[0.0; 2]; 7],
                            forced: false,
                            timed,
                        };
                        // the same sample may already be past the first sampling point
                        return;
                    }
                }
                self.idx += 1;
            }
            State::InChar {
                t_cross,
                k,
                llr,
                amp,
                forced,
                timed,
            } => {
                let target = *t_cross + BIT_OFFSETS[*k] * self.tb;
                if c.t_s < target {
                    self.idx += 1;
                    return;
                }
                let span = c.t_s - p.t_s;
                let f = if span > 0.0 {
                    ((target - p.t_s) / span).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let a = [
                    f64::from(p.a[0]) + (f64::from(c.a[0]) - f64::from(p.a[0])) * f,
                    f64::from(p.a[1]) + (f64::from(c.a[1]) - f64::from(p.a[1])) * f,
                ];
                let l = atc.llr(a, self.decision) as f32;
                llr[*k] = l;
                amp[*k] = a;
                let t_cross = *t_cross;
                let (forced, timed) = (*forced, *timed);
                let start_max = match (&self.flywheel, forced) {
                    (Some(fw), true) => fw.start_max,
                    _ => 0.0,
                };
                if *k == 0 && l > start_max {
                    // false start (or, forced, the text has ended): hunt again just after it
                    self.framing_errors += u64::from(!forced);
                    if forced {
                        self.last_good = None;
                        self.forced_run = 0;
                    }
                    self.rewind(t_cross + 0.5 * self.tb);
                    return;
                }
                if *k < 6 {
                    *k += 1;
                    return;
                }
                let (mut llr, amp) = (*llr, *amp);
                let stop_min = match (&self.flywheel, timed) {
                    (Some(fw), true) => fw.weak_stop,
                    _ => 0.0,
                };
                if l <= stop_min {
                    self.framing_errors += 1;
                    self.last_good = None;
                    self.rewind(t_cross + 0.5 * self.tb);
                    return;
                }
                if self.open && self.decision == Decision::Level {
                    let better = atc.learn_char(&amp);
                    for (l, b) in llr.iter_mut().zip(better).take(6).skip(1) {
                        *l = b as f32;
                    }
                }
                // forced frames and weak stops are not clean enough to learn from
                if self.open && !forced && l > 0.0 {
                    for (i, a) in amp.iter().enumerate() {
                        atc.learn(*a, llr[i] > 0.0);
                    }
                }
                if forced {
                    self.forced += 1;
                } else {
                    self.forced_run = 0;
                }
                if let Some(prev) = self.last_good {
                    let n = (t_cross - prev) / self.tb_nom;
                    if (7.0..=8.0).contains(&n) {
                        let meas = (t_cross - prev) / 7.5;
                        let lo = self.tb_nom * (1.0 - MAX_RATE_DEV);
                        let hi = self.tb_nom * (1.0 + MAX_RATE_DEV);
                        self.tb = (self.tb + RATE_GAIN * (meas - self.tb)).clamp(lo, hi);
                    }
                }
                self.last_good = Some(t_cross);
                if !self.open {
                    self.squelched += 1;
                } else {
                    out.push(Frame {
                        t_cross,
                        llr_start: llr[0],
                        llr: [llr[1], llr[2], llr[3], llr[4], llr[5]],
                        llr_stop: llr[6],
                    });
                }
                self.state = State::Hunt {
                    not_before: t_cross + NEXT_HUNT_BITS * self.tb,
                };
                // the stop bit (mark) began 6 bits after the crossing
                self.mark_since = Some(t_cross + 6.0 * self.tb);
            }
        }
    }

    /// Positions the scan for a character starting at `t` (a forced frame): from the first buffered
    /// sample at or after its first sampling point's predecessor.
    fn rewind_in_char(&mut self, t: f64) {
        let first = self
            .buf
            .iter()
            .position(|s| s.t_s >= t)
            .unwrap_or(self.buf.len());
        self.idx = first.max(1);
    }

    /// Back to hunting from `t`: rescans the buffered samples after `t`.
    fn rewind(&mut self, t: f64) {
        self.state = State::Hunt { not_before: t };
        self.mark_since = None;
        let first = self
            .buf
            .iter()
            .position(|s| s.t_s >= t)
            .unwrap_or(self.buf.len());
        self.idx = first.max(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RttyConfig;
    use crate::demod::{Demod, Front};
    use cw_sim::rtty::{render, RttyLabels, RttyScenario};

    fn frames(audio: &[f32], baud: f64) -> (Vec<Frame>, f64, u64) {
        let cfg = RttyConfig::default();
        let mut dm = Demod::new(&cfg, Front::Spec7, Decision::Atc).unwrap();
        let mut sync = Sync::new(baud, Decision::Atc);
        let mut out = Vec::new();
        // 0.2 s of silence at the end so that the last stop bit reaches the sampling point
        let tail = vec![0.0f32; 1600];
        for chunk in audio.chunks(500).chain(std::iter::once(&tail[..])) {
            dm.process_with(chunk, |s, atc| sync.push(s, atc, &mut out));
        }
        (out, dm.delay_s(), sync.framing_errors())
    }

    fn hard(f: &Frame) -> u8 {
        f.llr
            .iter()
            .enumerate()
            .map(|(i, &l)| u8::from(l > 0.0) << i)
            .sum()
    }

    fn long_text(n: usize) -> String {
        let words = [
            "CQ", "TEST", "SP9ABC", "599", "15", "TU", "RYRY", "QRZ", "0123", "THE",
        ];
        let mut s = String::new();
        let mut i = 0;
        while s.len() < n {
            s.push_str(words[i % words.len()]);
            s.push(' ');
            i += 7;
        }
        s
    }

    /// Matches frames to labels by time; returns (matched with the right code, labels, frames).
    fn score(fr: &[Frame], delay: f64, l: &RttyLabels, tb: f64) -> (usize, usize, usize) {
        let mut ok = 0;
        for c in &l.chars {
            if fr
                .iter()
                .any(|f| (f.t_cross - delay - c.t_start).abs() < 0.5 * tb && hard(f) == c.code)
            {
                ok += 1;
            }
        }
        (ok, l.chars.len(), fr.len())
    }

    #[test]
    fn thousand_chars_at_10_db_without_errors() {
        let mut sc = RttyScenario::clean(&long_text(1000), 11);
        sc.snr_db = Some(10.0);
        sc.tx.idle = cw_sim::rtty::Idle::Diddle;
        let (audio, l) = render(&sc).unwrap();
        assert!(l.chars.len() >= 1000);
        let (fr, delay, errs) = frames(&audio, 45.45);
        let (ok, n, nf) = score(&fr, delay, &l, 1.0 / 45.45);
        // the first diddle character starts at t = 0 with no mark before it: no start edge to see
        assert_eq!(l.chars[0].t_start, 0.0);
        assert_eq!(ok, n - 1);
        // the silence appended at the end may give one garbage frame or framing error (no squelch)
        let end = l.chars[n - 1].t_start + delay + 0.5 / 45.45;
        // a start-up frame from the channel filling (before the first label character) is allowed too
        let inside = fr
            .iter()
            .filter(|f| f.t_cross < end && f.t_cross - delay > 0.05)
            .count();
        assert_eq!(inside, n - 1);
        assert!(nf <= n + 1 && errs <= 1, "{nf} {errs}");
        // times: crossing minus delay is the start edge within a quarter bit
        let body = fr.iter().filter(|f| f.t_cross - delay > 0.05);
        for (f, c) in body.take(n - 1).zip(&l.chars[1..]) {
            assert!((f.t_cross - delay - c.t_start).abs() < 0.25 / 45.45);
        }
    }

    #[test]
    fn resynchronises_when_starting_inside_a_character() {
        // continuous text without idle; the decoder starts 3.5 bits into character 20
        let mut sc = RttyScenario::clean(&long_text(200), 12);
        sc.snr_db = Some(10.0);
        sc.tx.lead_s = 0.0;
        let (audio, l) = render(&sc).unwrap();
        let tb = 1.0 / 45.45;
        for extra in [0.5, 2.5, 3.5, 5.0] {
            let t0 = l.chars[20].t_start + extra * tb;
            let cut = (t0 * 8000.0) as usize;
            let (fr, delay, _) = frames(&audio[cut..], 45.45);
            // the first label character from which every later one is decoded
            let shifted: Vec<(f64, u8)> = fr
                .iter()
                .map(|f| (f.t_cross - delay + t0, hard(f)))
                .collect();
            let good = |c: &cw_sim::rtty::RttyCharLabel| {
                shifted
                    .iter()
                    .any(|(t, code)| (t - c.t_start).abs() < 0.5 * tb && *code == c.code)
            };
            let last_bad = l.chars.iter().rposition(|c| c.t_start > t0 && !good(c));
            let lost = last_bad.map_or(0, |i| i - 20);
            assert!(
                lost <= 3,
                "offset {extra} bits: {lost} characters before sync"
            );
        }
    }

    #[test]
    fn tracks_half_percent_baud_error() {
        let mut sc = RttyScenario::clean(&long_text(600), 13);
        sc.snr_db = Some(6.0);
        sc.tx.baud_error_ppm = 5000.0;
        sc.tx.lead_s = 0.0;
        let (audio, l) = render(&sc).unwrap();
        let (fr, delay, _) = frames(&audio, 45.45);
        let (ok, n, _) = score(&fr, delay, &l, 1.0 / 45.45);
        assert!(ok + 2 >= n, "{ok} of {n}");
    }

    #[test]
    fn noise_alone_gives_few_frames() {
        let mut rng = cw_core::rng::Rng::from_seed(14);
        let noise: Vec<f32> = (0..80_000).map(|_| (0.05 * rng.normal()) as f32).collect();
        let (fr, _, errs) = frames(&noise, 45.45);
        // garbage is expected in pure noise; the stop-bit check rejects part of it
        assert!(errs > 0);
        assert!(fr.len() < 80);
    }

    #[test]
    fn buffer_stays_bounded() {
        let mut sc = RttyScenario::clean(&long_text(400), 15);
        sc.snr_db = Some(0.0);
        let (audio, _) = render(&sc).unwrap();
        let cfg = RttyConfig::default();
        let mut dm = Demod::new(&cfg, Front::Spec7, Decision::Atc).unwrap();
        let mut sync = Sync::new(45.45, Decision::Atc);
        let mut out = Vec::new();
        let mut max_len = 0;
        for chunk in audio.chunks(400) {
            dm.process_with(chunk, |s, atc| {
                sync.push(s, atc, &mut out);
                max_len = max_len.max(sync.buf.len());
            });
        }
        assert!(max_len < 200, "{max_len}");
        assert!(sync.debug_buffer_bytes() < 64 * 1024);
        assert!((sync.bit_time() - 1.0 / 45.45).abs() < 0.01 / 45.45);
    }
}
