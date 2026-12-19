//! Classic decoder: speed tracking and character assembly (T3.2).

use crate::mark::MarkDetector;
use cw_core::consts::{FEAT_IDX_N16_CENTER, FEAT_SCALE, WARMUP_FRAMES};
use cw_core::decoder::{ChannelDecoder, DecodedChar, FeatFrame};
use cw_core::morse;
use cw_core::timing::frame_time;
use cw_core::token::SPACE;
use std::collections::VecDeque;

const HISTORY: usize = 24;
const QUESTION: u8 = 39;

/// Keyed dit length from the mean measured dit and dah lengths (frames, SPEC §3 speed report).
///
/// The detector lengthens or shortens every mark by about the same number of frames
/// (window smearing at high SNR, threshold losses at low SNR), so `dah - dit = 2 dits`
/// cancels that offset. The offset is bounded to `[-0.5, +0.6]` dit, which keeps a bad
/// clustering from moving the result far from the measured dit length.
fn speed_dit_estimate(dit_mean: f32, dah_mean: f32) -> f32 {
    let est = 0.5 * (dah_mean - dit_mean);
    est.clamp(dit_mean / 1.6, dit_mean / 0.5)
}

/// Classic threshold-based decoder for one channel.
pub struct ClassicDecoder {
    det: MarkDetector,
    /// Decoding scale in frames: geometric estimate that includes the detector's mark bias.
    dit: f32,
    /// Keyed dit length in frames for the speed report: half the dah-dit difference.
    speed_dit: f32,
    /// Whether `speed_dit` already holds a clustered estimate (the first one replaces the prior).
    speed_locked: bool,
    hist: VecDeque<f32>,
    pattern: String,
    rise_frame: u64,
    fall_frame: u64,
    char_start_frame: u64,
    char_pending: bool,
    space_allowed: bool,
}

impl Default for ClassicDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl ClassicDecoder {
    /// Create a decoder with the initial speed estimate (dit = 15 frames, 20 WPM).
    pub fn new() -> Self {
        ClassicDecoder {
            det: MarkDetector::new(),
            dit: 15.0,
            speed_dit: 15.0,
            speed_locked: false,
            hist: VecDeque::with_capacity(HISTORY + 1),
            pattern: String::new(),
            rise_frame: 0,
            fall_frame: 0,
            char_start_frame: 0,
            char_pending: false,
            space_allowed: false,
        }
    }

    fn update_speed(&mut self, m: f32) {
        let ln_m = m.max(1.0).ln();
        if self.hist.len() == HISTORY {
            self.hist.pop_front();
        }
        self.hist.push_back(ln_m);
        if self.hist.len() < 6 {
            if m < 0.5 * self.dit {
                self.dit = m;
                self.speed_dit = m;
            } else if m > 5.0 * self.dit {
                self.dit = m / 3.0;
                self.speed_dit = self.dit;
            }
        } else {
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for &v in &self.hist {
                lo = lo.min(v);
                hi = hi.max(v);
            }
            let (mut n_lo, mut n_hi) = (0usize, 0usize);
            let (mut lin_lo, mut lin_hi) = (0.0f32, 0.0f32);
            for _ in 0..8 {
                let (mut s_lo, mut s_hi) = (0.0f32, 0.0f32);
                n_lo = 0;
                n_hi = 0;
                lin_lo = 0.0;
                lin_hi = 0.0;
                for &v in &self.hist {
                    if (v - lo).abs() <= (v - hi).abs() {
                        s_lo += v;
                        lin_lo += v.exp();
                        n_lo += 1;
                    } else {
                        s_hi += v;
                        lin_hi += v.exp();
                        n_hi += 1;
                    }
                }
                if n_lo > 0 {
                    lo = s_lo / n_lo as f32;
                }
                if n_hi > 0 {
                    hi = s_hi / n_hi as f32;
                }
            }
            let sep = hi - lo;
            if n_lo > 0 && n_hi > 0 && sep >= 2.0f32.ln() && sep <= 4.5f32.ln() {
                let est = ((lo + hi - 3.0f32.ln()) / 2.0).exp();
                self.dit = 0.7 * self.dit + 0.3 * est;
                let speed_est = speed_dit_estimate(lin_lo / n_lo as f32, lin_hi / n_hi as f32);
                self.speed_dit = if self.speed_locked {
                    0.7 * self.speed_dit + 0.3 * speed_est
                } else {
                    speed_est
                };
                self.speed_locked = true;
            } else {
                let g = (self.hist.iter().sum::<f32>() / self.hist.len() as f32).exp();
                if g < 0.6 * self.dit {
                    self.dit = g;
                    self.speed_dit = g;
                } else if g > 4.5 * self.dit {
                    self.dit = g / 3.0;
                    self.speed_dit = self.dit;
                }
            }
        }
        self.dit = self.dit.clamp(5.0, 40.0);
        self.speed_dit = self.speed_dit.clamp(5.0, 40.0);
    }

    fn emit_pattern(&mut self, out: &mut Vec<DecodedChar>) {
        let (token, confidence) = match morse::token_for_pattern(&self.pattern) {
            Some(t) => (t, 1.0),
            None => (QUESTION, 0.0),
        };
        out.push(DecodedChar::new(
            token,
            frame_time(self.char_start_frame),
            confidence,
        ));
        self.pattern.clear();
        self.char_pending = false;
    }
}

impl ChannelDecoder for ClassicDecoder {
    fn push_frame(&mut self, index: u64, frame: &FeatFrame, out: &mut Vec<DecodedChar>) {
        if index < WARMUP_FRAMES {
            return;
        }
        let level = FEAT_SCALE * frame[FEAT_IDX_N16_CENTER];
        let debounce = ((0.2 * self.dit).round() as i64).clamp(1, 6) as u32;
        if let Some(edge) = self.det.push(index, level, debounce) {
            if edge.rising {
                if self.pattern.is_empty() {
                    self.char_start_frame = edge.frame;
                }
                self.rise_frame = edge.frame;
            } else {
                let m = edge.frame.saturating_sub(self.rise_frame) as f32;
                self.update_speed(m);
                self.pattern
                    .push(if m < 2.0 * self.dit { '.' } else { '-' });
                self.fall_frame = edge.frame;
                self.char_pending = true;
                if self.pattern.len() > 8 {
                    out.push(DecodedChar::new(
                        QUESTION,
                        frame_time(self.char_start_frame),
                        0.0,
                    ));
                    self.pattern.clear();
                    self.char_pending = false;
                }
            }
        }
        if !self.det.is_mark() {
            let gap = index.saturating_sub(self.fall_frame) as f32;
            if self.char_pending && gap >= 2.0 * self.dit {
                self.emit_pattern(out);
                self.space_allowed = true;
            }
            if self.space_allowed && gap >= 5.0 * self.dit {
                // A mark that starts just now is only detected `debounce - 1` frames later and
                // dated back to its first frame: date the space that much earlier so that
                // character times stay non-decreasing.
                let dated = index.saturating_sub(u64::from(debounce) - 1);
                out.push(DecodedChar::new(SPACE, frame_time(dated), 1.0));
                self.space_allowed = false;
            }
        }
    }

    fn flush(&mut self, out: &mut Vec<DecodedChar>) {
        if self.char_pending {
            self.emit_pattern(out);
        }
    }

    fn wpm(&self) -> Option<f32> {
        Some(300.0 / self.speed_dit)
    }

    fn debug_buffer_bytes(&self) -> usize {
        self.hist.capacity() * std::mem::size_of::<f32>() + self.pattern.capacity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_send_and_boxable() {
        let _b: Box<dyn ChannelDecoder> = Box::new(ClassicDecoder::new());
        fn assert_send<T: Send>() {}
        assert_send::<ClassicDecoder>();
    }

    #[test]
    fn warmup_frames_are_ignored() {
        let mut d = ClassicDecoder::new();
        let mut out = Vec::new();
        let mut f = [0.0f32; 23];
        f[1] = 2.5; // level 10
        for i in 0..WARMUP_FRAMES {
            d.push_frame(i, &f, &mut out);
        }
        assert!(!d.det.is_mark());
        assert!(out.is_empty());
        assert!((d.wpm().unwrap() - 20.0).abs() < 1e-3);
    }

    /// Feeds hand-made levels: (level, frames) runs, after the warm-up.
    fn feed(runs: &[(f32, usize)]) -> (Vec<DecodedChar>, ClassicDecoder) {
        let mut d = ClassicDecoder::new();
        let mut out = Vec::new();
        let mut i = 0u64;
        let mut push =
            |d: &mut ClassicDecoder, level: f32, n: usize, out: &mut Vec<DecodedChar>| {
                for _ in 0..n {
                    let mut f = [0.0f32; 23];
                    f[1] = level / 4.0;
                    d.push_frame(i, &f, out);
                    i += 1;
                }
            };
        push(&mut d, 0.5, WARMUP_FRAMES as usize + 10, &mut out);
        for &(l, n) in runs {
            push(&mut d, l, n, &mut out);
        }
        d.flush(&mut out);
        (out, d)
    }

    #[test]
    fn speed_dit_estimate_cancels_constant_mark_offset() {
        // keyed dit 10 frames, every mark 2.5 frames longer: 12.5 and 32.5
        assert!((speed_dit_estimate(12.5, 32.5) - 10.0).abs() < 1e-4);
        // marks shortened by 2 frames: 8 and 28
        assert!((speed_dit_estimate(8.0, 28.0) - 10.0).abs() < 1e-4);
        // implausible clustering is bounded by the measured dit length
        assert!((speed_dit_estimate(10.0, 11.0) - 10.0 / 1.6).abs() < 1e-4);
        assert!((speed_dit_estimate(10.0, 60.0) - 20.0).abs() < 1e-4);
    }

    #[test]
    fn reported_speed_ignores_mark_lengthening() {
        // 20 WPM = dit 15 frames; marks 3 frames too long, gaps 3 frames too short
        let mut runs = Vec::new();
        for _ in 0..6 {
            // "A" = .- then a character gap
            runs.extend([(9.0, 18), (0.5, 12), (9.0, 48), (0.5, 42)]);
        }
        let (_, d) = feed(&runs);
        let wpm = d.wpm().unwrap();
        assert!((wpm - 20.0).abs() < 0.5, "{wpm}");
    }

    #[test]
    fn dash_threshold_is_two_dits() {
        // dit = 15 frames: a 31-frame mark (2.07 dits) is a dash, a 29-frame mark a dot
        let (out, _) = feed(&[(9.0, 31), (0.5, 200)]);
        assert_eq!(cw_core::decoder::chars_to_string(&out), "T ");
        let (out, _) = feed(&[(9.0, 29), (0.5, 200)]);
        assert_eq!(cw_core::decoder::chars_to_string(&out), "E ");
    }

    #[test]
    fn decodes_synthetic_letters() {
        // dit = 15 frames: "A" = .- ; gap 3 dits = 45; then "E" = .
        let (out, d) = feed(&[
            (9.0, 15),
            (0.5, 15),
            (9.0, 45),
            (0.5, 60),
            (9.0, 15),
            (0.5, 200),
        ]);
        let text = cw_core::decoder::chars_to_string(&out);
        assert_eq!(text, "AE ");
        assert!(d.wpm().is_some());
    }
}
