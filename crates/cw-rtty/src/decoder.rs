//! Whole RTTY decoder of one channel: demodulator → framing → ITA2 (T36.7, SPEC §17.11).

use crate::config::{code_logp, RttyChar, RttyConfig};
use crate::demod::{Decision, Demod, Front};
use crate::error::RttyError;
use crate::squelch::{Squelch, SquelchConfig};
use crate::sync::{FadeFlywheel, Frame, Sync};
use cw_core::ita2;

/// Silence fed by [`RttyDecoder::flush`] so that the last stop bit reaches its sampling point, seconds.
/// Shorter than the delay to the next start-bit sampling point, so it gives no garbage frame.
pub const FLUSH_S: f64 = 0.03;

/// Statistics of one decoding run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RttyStats {
    /// Frames accepted.
    pub frames: u64,
    /// Frames rejected by the start or stop bit check.
    pub framing_errors: u64,
    /// Characters without a token (D3).
    pub dropped: u64,
    /// Good frames dropped by the squelch.
    pub squelched: u64,
    /// Frames forced by the fade flywheel.
    pub forced: u64,
}

/// Decoder of one RTTY channel (fixed frequency).
pub struct RttyDecoder {
    demod: Demod,
    sync: Sync,
    ita: ita2::Decoder,
    frames: Vec<Frame>,
    delay: f64,
    n_frames: u64,
    squelch: Option<Squelch>,
    hold_s: f64,
    /// Frames waiting for the squelch hold: (release time, frame).
    pending: std::collections::VecDeque<(f64, Frame)>,
    new_frames: Vec<Frame>,
}

impl RttyDecoder {
    /// A decoder for `cfg` (channel of SPEC §7) with the tone rule `decision` and the default
    /// squelch.
    pub fn new(cfg: &RttyConfig, decision: Decision) -> Result<Self, RttyError> {
        Self::with_squelch(cfg, decision, Some(SquelchConfig::default()))
    }

    /// Like [`RttyDecoder::new`] with the given squelch (`None` = always open).
    pub fn with_squelch(
        cfg: &RttyConfig,
        decision: Decision,
        squelch: Option<SquelchConfig>,
    ) -> Result<Self, RttyError> {
        let demod = Demod::new(cfg, Front::for_shift(cfg.shift_hz), decision)?;
        let mut sync = Sync::new(cfg.baud, decision);
        sync.set_flywheel(Some(FadeFlywheel::default()));
        let hold_s = squelch.as_ref().map_or(0.0, |c| c.hold_s);
        let squelch = squelch.map(|c| Squelch::new(c, demod.fs_bb()));
        let delay = demod.delay_s();
        Ok(RttyDecoder {
            demod,
            sync,
            ita: ita2::Decoder::new(cfg.usos),
            frames: Vec::new(),
            delay,
            n_frames: 0,
            squelch,
            hold_s,
            pending: std::collections::VecDeque::new(),
            new_frames: Vec::new(),
        })
    }

    /// Consumes 8 kHz audio; appends every framed character (also shift codes, which have no token).
    pub fn process(&mut self, audio: &[f32], out: &mut Vec<RttyChar>) {
        let (sync, frames, sq) = (&mut self.sync, &mut self.frames, &mut self.squelch);
        let (pending, new_frames, hold) = (&mut self.pending, &mut self.new_frames, self.hold_s);
        self.demod.process_with(audio, |s, atc| {
            let Some(q) = sq.as_mut() else {
                sync.push(s, atc, frames);
                return;
            };
            let open = q.update(s);
            sync.set_open(open);
            sync.push(s, atc, new_frames);
            for f in new_frames.drain(..) {
                pending.push_back((s.t_s + hold, f));
            }
            if !open {
                pending.clear();
            }
            while pending.front().is_some_and(|(t, _)| *t <= s.t_s) {
                if let Some((_, f)) = pending.pop_front() {
                    frames.push(f);
                }
            }
        });
        for f in self.frames.drain(..) {
            let lp = code_logp(&f.llr);
            let (code, best) =
                lp.iter()
                    .enumerate()
                    .fold((0usize, f32::NEG_INFINITY), |acc, (c, &v)| {
                        if v > acc.1 {
                            (c, v)
                        } else {
                            acc
                        }
                    });
            let code = code as u8;
            // the code table has 32 entries, so `push` cannot fail here
            let token = self.ita.push(code).ok().flatten();
            out.push(RttyChar {
                time_s: f.t_cross - self.delay,
                llr: f.llr,
                frame_llr: (f.llr_start, f.llr_stop),
                code_logp: lp,
                code,
                token,
                confidence: best.exp(),
            });
            self.n_frames += 1;
        }
    }

    /// End of stream: feeds [`FLUSH_S`] of silence, then releases the characters still held by the
    /// squelch if it is open.
    pub fn flush(&mut self, out: &mut Vec<RttyChar>) {
        let tail = vec![0.0f32; (FLUSH_S * 8000.0) as usize];
        self.process(&tail, out);
        if self.squelch.as_ref().is_some_and(Squelch::is_open) {
            let held: Vec<Frame> = self.pending.drain(..).map(|(_, f)| f).collect();
            self.frames.extend(held);
            self.process(&[], out);
        }
        self.pending.clear();
    }

    /// Turns the fade flywheel (T36.19, default on) on or off.
    pub fn set_fade_flywheel(&mut self, f: Option<FadeFlywheel>) {
        self.sync.set_flywheel(f);
    }

    /// Counts so far.
    pub fn stats(&self) -> RttyStats {
        RttyStats {
            frames: self.n_frames,
            framing_errors: self.sync.framing_errors(),
            dropped: self.ita.dropped(),
            squelched: self.sync.squelched(),
            forced: self.sync.forced_frames(),
        }
    }
}

/// Decodes a whole 8 kHz clip; returns the characters (with flush).
pub fn decode_clip(
    audio: &[f32],
    cfg: &RttyConfig,
    decision: Decision,
) -> Result<(Vec<RttyChar>, RttyStats), RttyError> {
    decode_clip_with(audio, cfg, decision, Some(SquelchConfig::default()))
}

/// Like [`decode_clip`] with the given squelch (`None` = always open).
pub fn decode_clip_with(
    audio: &[f32],
    cfg: &RttyConfig,
    decision: Decision,
    squelch: Option<SquelchConfig>,
) -> Result<(Vec<RttyChar>, RttyStats), RttyError> {
    decode_clip_opts(audio, cfg, decision, squelch, Some(FadeFlywheel::default()))
}

/// Like [`decode_clip_with`] with the fade flywheel given too (`None` = off).
pub fn decode_clip_opts(
    audio: &[f32],
    cfg: &RttyConfig,
    decision: Decision,
    squelch: Option<SquelchConfig>,
    flywheel: Option<FadeFlywheel>,
) -> Result<(Vec<RttyChar>, RttyStats), RttyError> {
    let mut dec = RttyDecoder::with_squelch(cfg, decision, squelch)?;
    dec.set_fade_flywheel(flywheel);
    let mut out = Vec::new();
    for chunk in audio.chunks(4000) {
        dec.process(chunk, &mut out);
    }
    dec.flush(&mut out);
    Ok((out, dec.stats()))
}

/// The tokens of decoded characters (characters without a token are skipped).
pub fn tokens_of(chars: &[RttyChar]) -> Vec<u8> {
    chars.iter().filter_map(|c| c.token).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token;
    use cw_sim::rtty::{render, RttyScenario};

    #[test]
    fn clean_text_decodes_exactly() {
        let text = "CQ TEST SP9ABC SP9ABC 599 15 TU W1AW/P 73";
        let (audio, l) = render(&RttyScenario::clean(text, 21)).unwrap();
        let (chars, st) = decode_clip(&audio, &RttyConfig::default(), Decision::Atc).unwrap();
        assert_eq!(token::decode(&tokens_of(&chars)), text);
        assert_eq!(tokens_of(&chars), l.tokens);
        assert_eq!(st.framing_errors, 0);
        // characters with a token carry their start-edge time
        let text_chars: Vec<&RttyChar> = chars.iter().filter(|c| c.token.is_some()).collect();
        // the text starts with LTRS (no token); `C` is the second text character
        let c_start = l.chars.iter().filter(|c| !c.idle).nth(1).unwrap().t_start;
        assert!((text_chars[0].time_s - c_start).abs() < 0.3 / 45.45);
        // before the level statistics are ready (first characters) the LLR scale is a fixed fallback
        assert!(text_chars.iter().skip(2).all(|c| c.confidence > 0.99));
        assert!(chars[0].decoded().is_none() && text_chars[0].decoded().is_some());
    }

    #[test]
    fn noisy_text_is_mostly_right_and_confidence_drops() {
        let text = "CQ TEST SP9ABC SP9ABC 599 15 TU THE QUICK BROWN FOX 0123456789 ".repeat(4);
        let mut sc = RttyScenario::clean(&text, 22);
        sc.snr_db = Some(-7.0);
        let (audio, l) = render(&sc).unwrap();
        let (chars, _) = decode_clip(&audio, &RttyConfig::default(), Decision::Atc).unwrap();
        let hyp = tokens_of(&chars);
        let cer = cw_core::score::edit_distance(&l.tokens, &hyp) as f64 / l.tokens.len() as f64;
        assert!(cer < 0.15, "{cer}");
        let mean: f32 = chars.iter().map(|c| c.confidence).sum::<f32>() / chars.len() as f32;
        assert!(mean < 0.99 && mean > 0.5, "{mean}");
    }

    #[test]
    fn chunking_does_not_change_the_result() {
        let mut sc = RttyScenario::clean("RYRY CQ 599 TEST", 23);
        sc.snr_db = Some(-3.0);
        let (audio, _) = render(&sc).unwrap();
        let (a, _) = decode_clip(&audio, &RttyConfig::default(), Decision::Atc).unwrap();
        let mut dec = RttyDecoder::new(&RttyConfig::default(), Decision::Atc).unwrap();
        let mut b = Vec::new();
        for c in audio.chunks(37) {
            dec.process(c, &mut b);
        }
        dec.flush(&mut b);
        assert_eq!(a, b);
    }

    #[test]
    fn wide_shifts_decode_clean_text() {
        for shift in [200.0, 425.0, 850.0] {
            let text = "CQ TEST SP9ABC SP9ABC 599 15 TU W1AW/P 73";
            let mut sc = RttyScenario::clean(text, 24);
            sc.tx.shift_hz = shift;
            let (audio, l) = render(&sc).unwrap();
            let cfg = RttyConfig {
                shift_hz: shift,
                ..RttyConfig::default()
            };
            let (chars, st) = decode_clip(&audio, &cfg, Decision::Plain).unwrap();
            assert_eq!(tokens_of(&chars), l.tokens, "shift {shift}");
            assert_eq!(st.framing_errors, 0, "shift {shift}");
        }
    }

    #[test]
    fn invalid_config() {
        let cfg = RttyConfig {
            baud: 1000.0,
            ..RttyConfig::default()
        };
        assert!(RttyDecoder::new(&cfg, Decision::Atc).is_err());
    }

    #[test]
    fn level_keeps_the_characters_and_their_times() {
        let mut sc = RttyScenario::clean("CQ TEST SP9ABC SP9ABC CQ TU 599 14 14", 25);
        sc.snr_db = Some(0.0);
        let (audio, labels) = render(&sc).unwrap();
        let cfg = RttyConfig::default();
        let (plain, _) = decode_clip(&audio, &cfg, Decision::Plain).unwrap();
        let (level, _) = decode_clip(&audio, &cfg, Decision::Level).unwrap();
        let times = |c: &[RttyChar]| c.iter().map(|c| c.time_s.to_bits()).collect::<Vec<_>>();
        assert_eq!(times(&plain), times(&level));
        assert_eq!(tokens_of(&level), labels.tokens);
    }
}
