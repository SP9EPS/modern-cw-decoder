//! Greedy CTC decoding (T5.3).

use cw_core::consts::VOCAB;
use cw_core::decoder::{DecodedChar, ProsignFallback, ProsignRule};
use cw_core::timing::out_time;
use cw_core::token::{is_prosign, BLANK, SPACE};

/// Streaming greedy CTC decoder: emits a character when a run of one token ends.
pub struct GreedyCtc {
    prev: u8,
    run_start: u64,
    run_prob_sum: f32,
    run_len: u32,
    blank_run: u64,
    /// 1 / temperature: logits are scaled by it before the softmax that gives the confidence.
    inv_temp: f32,
    /// Sum over the frames of the current run of the probability of every token (for the
    /// runner-up of the character, T15.14); no allocation per frame.
    acc: [f32; VOCAB],
    /// Optional rule against invented prosigns and `<ERR>` (T21.22); `None` = off.
    prosign: Option<ProsignRule>,
}

impl Default for GreedyCtc {
    fn default() -> Self {
        Self::new()
    }
}

/// Index and probability of the largest logit (lowest index wins ties). The probability is the
/// softmax of `logits * inv_temp`; the index does not depend on the temperature.
fn argmax_prob(logits: &[f32], inv_temp: f32) -> (u8, f32) {
    let mut best = 0usize;
    let mut max = f32::NEG_INFINITY;
    for (i, &v) in logits.iter().enumerate() {
        if v > max {
            max = v;
            best = i;
        }
    }
    let sum: f32 = logits.iter().map(|&v| ((v - max) * inv_temp).exp()).sum();
    (best as u8, 1.0 / sum)
}

/// Adds the softmax of `logits * inv_temp` (the same numbers as `argmax_prob` uses) to `acc`.
fn add_probs(acc: &mut [f32; VOCAB], logits: &[f32], max: f32, inv_temp: f32) {
    let sum: f32 = logits.iter().map(|&v| ((v - max) * inv_temp).exp()).sum();
    for (a, &v) in acc.iter_mut().zip(logits) {
        *a += ((v - max) * inv_temp).exp() / sum;
    }
}

/// The token with the highest mean probability that is not a prosign, `BLANK` or `SPACE`
/// (the lowest index on ties), and that mean; `None` when none has any probability.
fn best_non_prosign(acc: &[f32; VOCAB], len: u32) -> Option<(u8, f32)> {
    let mut best: Option<(u8, f32)> = None;
    for (i, &a) in acc.iter().enumerate() {
        let t = i as u8;
        if t == BLANK || t == SPACE || is_prosign(t) {
            continue;
        }
        if a > best.map_or(0.0, |b| b.1 * len as f32) {
            best = Some((t, a / len as f32));
        }
    }
    best
}

/// The runner-up of a run: the token with the highest mean probability other than `winner`,
/// `BLANK` and `SPACE` (the lowest index on ties), and that mean; `(BLANK, 0.0)` when none has
/// any probability.
pub fn runner_up(acc: &[f32; VOCAB], len: u32, winner: u8) -> (u8, f32) {
    let mut best = (BLANK, 0.0f32);
    for (i, &a) in acc.iter().enumerate() {
        let t = i as u8;
        if t == winner || t == BLANK || t == SPACE {
            continue;
        }
        if a > best.1 * len as f32 {
            best = (t, a / len as f32);
        }
    }
    best
}

impl GreedyCtc {
    /// Create a decoder in the blank state (temperature 1).
    pub fn new() -> Self {
        Self::with_temperature(1.0)
    }

    /// Like [`GreedyCtc::new`], with the confidence temperature of a calibrated model
    /// (`conf_temperature` in `model.json`). Logits are divided by it only to compute the
    /// confidence; the decoded tokens do not change. A value that is not finite and positive
    /// counts as 1.
    pub fn with_temperature(temperature: f32) -> Self {
        // the reciprocal must be finite too (a subnormal temperature would give infinity)
        let t = if temperature.is_finite() && temperature > 0.0 && (1.0 / temperature).is_finite() {
            temperature
        } else {
            1.0
        };
        GreedyCtc {
            inv_temp: 1.0 / t,
            prev: BLANK,
            run_start: 0,
            run_prob_sum: 0.0,
            run_len: 0,
            blank_run: 0,
            acc: [0.0; VOCAB],
            prosign: None,
        }
    }

    /// The temperature of the confidence (see [`GreedyCtc::with_temperature`]).
    pub fn temperature(&self) -> f32 {
        1.0 / self.inv_temp
    }

    /// Turns the prosign rule (T21.22) on or off. With a rule, a run of a prosign or `<ERR>`
    /// token whose `confidence` is below `min_conf` is dropped or replaced (see
    /// [`ProsignFallback`]); every other token is emitted as without it.
    pub fn set_prosign_rule(&mut self, rule: Option<ProsignRule>) {
        self.prosign = rule;
    }

    fn emit(&self, out: &mut Vec<DecodedChar>) {
        if self.prev != BLANK && self.run_len > 0 {
            let (alt_token, alt_prob) = runner_up(&self.acc, self.run_len, self.prev);
            let confidence = (self.run_prob_sum / self.run_len as f32).clamp(0.0, 1.0);
            let mut ch = DecodedChar {
                token: self.prev,
                time_s: out_time(self.run_start),
                confidence,
                alt_token,
                alt_prob,
                line_break: false,
            };
            if let Some(rule) = self.prosign {
                if is_prosign(self.prev) && confidence < rule.min_conf {
                    match rule.fallback {
                        ProsignFallback::Drop => return,
                        ProsignFallback::Alternative => {
                            let Some((tok, p)) = best_non_prosign(&self.acc, self.run_len) else {
                                return;
                            };
                            ch.token = tok;
                            ch.confidence = p.clamp(0.0, 1.0);
                            ch.alt_token = self.prev;
                            ch.alt_prob = confidence;
                        }
                    }
                }
            }
            out.push(ch);
        }
    }

    /// Feed one output frame. Emits a character when a token run ENDS.
    pub fn push(&mut self, index: u64, logits: &[f32], out: &mut Vec<DecodedChar>) {
        let (tok, p) = argmax_prob(logits, self.inv_temp);
        if tok == BLANK {
            self.blank_run += 1;
        } else {
            self.blank_run = 0;
        }
        if tok == self.prev && self.run_len > 0 {
            self.run_prob_sum += p;
            self.run_len += 1;
            if tok != BLANK {
                add_probs(&mut self.acc, logits, logits[tok as usize], self.inv_temp);
            }
            return;
        }
        self.emit(out);
        self.prev = tok;
        self.run_start = index;
        self.run_prob_sum = p;
        self.run_len = 1;
        if tok != BLANK {
            self.acc = [0.0; VOCAB];
            add_probs(&mut self.acc, logits, logits[tok as usize], self.inv_temp);
        }
    }

    /// Emit the unfinished non-blank run, if any.
    pub fn flush(&mut self, out: &mut Vec<DecodedChar>) {
        self.emit(out);
        self.prev = BLANK;
        self.run_len = 0;
    }

    /// Output frames since the last non-blank frame.
    pub fn blank_run(&self) -> u64 {
        self.blank_run
    }

    /// Whether the last frame is of a space.
    pub fn in_space(&self) -> bool {
        self.prev == SPACE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temperature_lowers_confidence_of_a_sharp_distribution_but_not_the_token() {
        let frames = forced(&[0, 5, 5, 0]);
        let decode = |t: f32| {
            let mut g = GreedyCtc::with_temperature(t);
            let mut out = Vec::new();
            for (i, l) in frames.iter().enumerate() {
                g.push(i as u64, l, &mut out);
            }
            g.flush(&mut out);
            out
        };
        let (plain, hot) = (decode(1.0), decode(2.0));
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].token, hot[0].token);
        assert!(plain[0].confidence > 0.99);
        // logit 10 against 48 zeros: p = 1 / (1 + 48 e^-5) = 0.756 at T = 2
        assert!(
            (hot[0].confidence - 0.756).abs() < 0.01,
            "{}",
            hot[0].confidence
        );
        assert!(hot[0].confidence < plain[0].confidence);
        // a lower temperature sharpens
        assert!(decode(0.5)[0].confidence >= plain[0].confidence);
        // an invalid temperature means 1
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, 1e-40] {
            assert_eq!(decode(bad)[0].confidence, plain[0].confidence, "{bad}");
        }
    }

    /// Logits whose softmax at T = 1 is exactly `probs` (token index, probability), the rest ~0.
    fn with_probs(probs: &[(usize, f32)]) -> Vec<f32> {
        let mut l = vec![-30.0f32; 49];
        for &(t, p) in probs {
            l[t] = p.ln();
        }
        l
    }

    fn one_run(frames: &[Vec<f32>]) -> DecodedChar {
        let mut g = GreedyCtc::new();
        let mut out = Vec::new();
        for (i, l) in frames.iter().enumerate() {
            g.push(i as u64, l, &mut out);
        }
        g.flush(&mut out);
        assert_eq!(out.len(), 1);
        out.remove(0)
    }

    #[test]
    fn the_temperature_is_the_one_that_was_given() {
        for t in [1.0, 1.62, 2.0] {
            assert!((GreedyCtc::with_temperature(t).temperature() - t).abs() < 1e-6);
        }
        assert!((GreedyCtc::new().temperature() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_runner_up_is_the_second_most_probable_token() {
        let c = one_run(&[with_probs(&[(5, 0.6), (9, 0.3), (12, 0.1)])]);
        assert_eq!(c.token, 5);
        assert!((c.confidence - 0.6).abs() < 1e-5);
        assert_eq!(c.alt_token, 9);
        assert!((c.alt_prob - 0.3).abs() < 1e-5, "{}", c.alt_prob);
    }

    #[test]
    fn a_blank_or_space_runner_up_is_skipped() {
        // the second is BLANK (0): the third, SPACE (1), is skipped too, then token 12
        let c = one_run(&[with_probs(&[(5, 0.55), (0, 0.25), (1, 0.12), (12, 0.08)])]);
        assert_eq!((c.token, c.alt_token), (5, 12));
        assert!((c.alt_prob - 0.08).abs() < 1e-5);
    }

    #[test]
    fn equal_runners_up_choose_the_lower_index() {
        let c = one_run(&[with_probs(&[(5, 0.5), (20, 0.25), (8, 0.25)])]);
        assert_eq!(c.alt_token, 8);
    }

    #[test]
    fn the_runner_up_is_the_mean_over_the_frames_of_the_run() {
        let a = with_probs(&[(5, 0.8), (9, 0.2)]);
        let b = with_probs(&[(5, 0.6), (9, 0.1), (12, 0.3)]);
        let c = one_run(&[a, b]);
        // token 9: (0.2 + 0.1) / 2 = 0.15; token 12: 0.15: a tie, the lower index wins
        assert_eq!(c.alt_token, 9);
        assert!((c.alt_prob - 0.15).abs() < 1e-5);
        assert!((c.confidence - 0.7).abs() < 1e-5);
    }

    #[test]
    fn a_sharp_character_has_no_meaningful_runner_up_and_the_run_resets() {
        let mut g = GreedyCtc::new();
        let mut out = Vec::new();
        let frames = [
            with_probs(&[(5, 0.6), (9, 0.4)]),
            forced(&[0])[0].clone(),
            forced(&[7])[0].clone(),
        ];
        for (i, l) in frames.iter().enumerate() {
            g.push(i as u64, l, &mut out);
        }
        g.flush(&mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].alt_token, 9);
        // the second character does not inherit the first one's probabilities
        assert!(out[1].alt_prob < 0.01, "{}", out[1].alt_prob);
    }

    #[test]
    fn the_confidence_and_tokens_are_what_they_were_before_the_runner_up() {
        // forced logits: same numbers as the older tests expect
        let (mut g, mut out) = run(&[0, 5, 5, 0, 5, 1, 1, 0]);
        g.flush(&mut out);
        assert_eq!(
            out.iter().map(|c| c.token).collect::<Vec<_>>(),
            vec![5, 5, 1]
        );
        assert!(out.iter().all(|c| c.confidence > 0.99));
    }

    fn rule_run(rule: Option<ProsignRule>, frames: &[Vec<f32>]) -> Vec<DecodedChar> {
        let mut g = GreedyCtc::new();
        g.set_prosign_rule(rule);
        let mut out = Vec::new();
        for (i, l) in frames.iter().enumerate() {
            g.push(i as u64, l, &mut out);
        }
        g.flush(&mut out);
        out
    }

    fn rule(min_conf: f32, fallback: ProsignFallback) -> Option<ProsignRule> {
        Some(ProsignRule { min_conf, fallback })
    }

    #[test]
    fn a_prosign_below_the_threshold_is_dropped_and_at_or_above_it_is_kept() {
        // token 45 = <SK> with probability 0.6, letter 5 with 0.3
        let frames = [with_probs(&[(45, 0.6), (5, 0.3), (9, 0.1)])];
        let off = rule_run(None, &frames);
        assert_eq!((off.len(), off[0].token), (1, 45));
        let below = rule_run(rule(0.7, ProsignFallback::Drop), &frames);
        assert!(below.is_empty());
        let above = rule_run(rule(0.5, ProsignFallback::Drop), &frames);
        assert_eq!(above, off);
        // the threshold is inclusive (0.6 in f32 against the same value computed from ln)
        let at = rule_run(rule(off[0].confidence, ProsignFallback::Drop), &frames);
        assert_eq!(at, off);
    }

    #[test]
    fn tokens_that_are_not_prosigns_are_never_touched_by_the_rule() {
        // a letter, a space, the hyphen (44) and `+` (43) with a low confidence of 0.4
        for t in [5usize, 1, 44, 43, 42] {
            let frames = [with_probs(&[(t, 0.4), (9, 0.35), (12, 0.25)])];
            let off = rule_run(None, &frames);
            for fb in [ProsignFallback::Drop, ProsignFallback::Alternative] {
                assert_eq!(rule_run(rule(0.99, fb), &frames), off, "token {t}");
            }
        }
    }

    #[test]
    fn every_prosign_and_err_token_is_subject_to_the_rule() {
        for t in [45usize, 46, 47, 48] {
            let frames = [with_probs(&[(t, 0.4), (9, 0.35), (12, 0.25)])];
            assert!(rule_run(rule(0.5, ProsignFallback::Drop), &frames).is_empty());
        }
    }

    #[test]
    fn the_alternative_is_the_best_non_prosign_token_of_the_run() {
        // <SK> 0.4, <ERR> 0.3 (a prosign: skipped), `E` (token 3) 0.2, `T` (token 4) 0.1
        let frames = [with_probs(&[(45, 0.4), (48, 0.3), (3, 0.2), (4, 0.1)])];
        let out = rule_run(rule(0.5, ProsignFallback::Alternative), &frames);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].token, 3);
        assert!(
            (out[0].confidence - 0.2).abs() < 1e-4,
            "{}",
            out[0].confidence
        );
        assert_eq!(out[0].alt_token, 45);
        assert!((out[0].alt_prob - 0.4).abs() < 1e-4);
        // above the threshold the prosign stays
        let kept = rule_run(rule(0.4, ProsignFallback::Alternative), &frames);
        assert_eq!(kept[0].token, 45);
    }

    #[test]
    fn the_alternative_without_any_candidate_drops_the_token() {
        // only prosigns have probability (the others are 1e-13 from the -30 logits: still > 0, so
        // use exact zeros through a hand-made distribution)
        let mut l = vec![-1000.0f32; 49];
        l[45] = 0.0;
        l[46] = 0.0;
        let out = rule_run(rule(0.9, ProsignFallback::Alternative), &[l]);
        assert!(out.is_empty());
    }

    #[test]
    fn dropping_a_prosign_keeps_the_neighbouring_characters() {
        let a = with_probs(&[(5, 0.99)]);
        let sk = with_probs(&[(45, 0.5), (3, 0.4)]);
        let blank = forced(&[0])[0].clone();
        let frames = [a.clone(), blank.clone(), sk, blank.clone(), a];
        let out = rule_run(rule(0.9, ProsignFallback::Drop), &frames);
        assert_eq!(out.iter().map(|c| c.token).collect::<Vec<_>>(), vec![5, 5]);
    }

    fn forced(tokens: &[usize]) -> Vec<Vec<f32>> {
        tokens
            .iter()
            .map(|&t| {
                let mut l = vec![0.0f32; 49];
                l[t] = 10.0;
                l
            })
            .collect()
    }

    fn run(tokens: &[usize]) -> (GreedyCtc, Vec<DecodedChar>) {
        let mut g = GreedyCtc::new();
        let mut out = Vec::new();
        for (i, l) in forced(tokens).iter().enumerate() {
            g.push(i as u64, l, &mut out);
        }
        (g, out)
    }

    #[test]
    fn forced_sequence() {
        let (mut g, mut out) = run(&[0, 5, 5, 0, 5, 1, 1, 0]);
        g.flush(&mut out);
        let toks: Vec<u8> = out.iter().map(|c| c.token).collect();
        assert_eq!(toks, vec![5, 5, 1]);
        for (c, j) in out.iter().zip([1u64, 4, 5]) {
            assert!((c.time_s - out_time(j)).abs() < 1e-12);
            assert!(c.confidence > 0.99, "{}", c.confidence);
        }
    }

    #[test]
    fn run_at_end_needs_flush() {
        let (mut g, mut out) = run(&[0, 7, 7]);
        assert!(out.is_empty());
        g.flush(&mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].token, 7);
        g.flush(&mut out);
        assert_eq!(out.len(), 1, "flush is idempotent");
    }

    #[test]
    fn zero_logits_are_blank() {
        let mut g = GreedyCtc::new();
        let mut out = Vec::new();
        for i in 0..20 {
            g.push(i, &[0.0; 49], &mut out);
        }
        g.flush(&mut out);
        assert!(out.is_empty());
        assert_eq!(g.blank_run(), 20);
    }

    #[test]
    fn blank_run_counts_and_resets() {
        let mut g = GreedyCtc::new();
        let mut out = Vec::new();
        let l = forced(&[0, 0, 0, 9, 0, 0]);
        let mut seen = Vec::new();
        for (i, x) in l.iter().enumerate() {
            g.push(i as u64, x, &mut out);
            seen.push(g.blank_run());
        }
        assert_eq!(seen, vec![1, 2, 3, 0, 1, 2]);
    }

    #[test]
    fn the_last_frame_is_of_a_space_or_not() {
        assert!(!GreedyCtc::new().in_space());
        let space = SPACE as usize;
        for (tokens, want) in [
            (vec![9, space], true),
            (vec![space, space], true),
            (vec![space, 0], false),
            (vec![space, 9], false),
        ] {
            assert_eq!(run(&tokens).0.in_space(), want, "{tokens:?}");
        }
    }
}
