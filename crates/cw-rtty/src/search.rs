//! Character-synchronous beam search over RTTY frames with the LTRS/FIGS state as an unknown
//! (T36.8, SPEC §17.12). Context comes from the `cw-lang` scorers on SPEC §2 tokens.

use crate::config::{RttyChar, RttyConfig};
use cw_core::ita2::{self, Entry, Shift};
use cw_core::token::SPACE;
use cw_lang::Scorer;
use std::collections::BTreeMap;

/// Penalty of a flip without a gap in the contest profile (T36.16; measured in T36.17 and T69.2).
pub const CONTEST_FLIP_ANYWHERE: f32 = -2.5;
/// The guard of T36.17 as the receiver and `rtty bench` use it (see [`SearchConfig::min_mean_conf`]).
pub const GUARD_MEAN_CONF: f32 = 0.7;

/// Search parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchConfig {
    /// Hypotheses kept after each frame.
    pub beam: usize,
    /// Hypotheses returned.
    pub n_best: usize,
    /// Log-score added each time a character is read in the shift opposite to the hypothesis state
    /// (a lost shift code); negative. *(tuned)*
    pub flip_penalty: f32,
    /// Duration of one character, seconds (7.5 bits).
    pub char_s: f64,
    /// A flip is allowed only before a frame that starts at least this many characters after the
    /// previous one (room for a lost frame), and before the first frame (unknown state).
    pub flip_gap_chars: f64,
    /// Penalty for a flip before a frame without a gap (`None` = not allowed). For the contest and DX
    /// profiles, whose text has few words that read as figures (T36.16); `None` for general text
    /// (ragchew), where `TOO WERE` and the like are real words. *(tuned)*
    pub flip_anywhere_penalty: Option<f32>,
    /// Guard (T36.17): a transmission whose mean frame confidence is below this keeps the hard
    /// decoding (the context is not trusted where the frames are mostly noise). 0 = off. *(tuned)*
    pub min_mean_conf: f32,
    /// Codes less likely than the best of the frame by more than this (natural log) are not tried.
    pub min_log_prob: f32,
    /// At most this many codes per frame are tried.
    pub max_codes: usize,
    /// Unshift on space.
    pub usos: bool,
}

impl Default for SearchConfig {
    fn default() -> Self {
        SearchConfig {
            beam: 16,
            n_best: 4,
            flip_penalty: -1.0,
            char_s: 7.5 / crate::config::RTTY_BAUD,
            flip_gap_chars: 1.5,
            flip_anywhere_penalty: None,
            min_mean_conf: 0.0,
            min_log_prob: -9.0,
            max_codes: 8,
            usos: true,
        }
    }
}

impl SearchConfig {
    /// The search of a receiver set to `rtty` (T69.2): the guard is on, and `contest` allows a flip without a gap.
    pub fn for_receiver(rtty: &RttyConfig, contest: bool) -> Self {
        SearchConfig {
            char_s: 7.5 / rtty.baud,
            flip_anywhere_penalty: contest.then_some(CONTEST_FLIP_ANYWHERE),
            min_mean_conf: GUARD_MEAN_CONF,
            usos: rtty.usos,
            ..SearchConfig::default()
        }
    }

    /// False when the guard keeps the hard text of these frames.
    pub fn trusts(&self, frames: &[RttyChar]) -> bool {
        let sum: f32 = frames.iter().map(|c| c.confidence).sum();
        sum / frames.len().max(1) as f32 >= self.min_mean_conf
    }
}

/// One result of the search.
#[derive(Clone, Debug, PartialEq)]
pub struct RttyHypothesis {
    /// Tokens (SPEC §2).
    pub tokens: Vec<u8>,
    /// For each token, the index of the frame it was read from.
    pub frames: Vec<usize>,
    /// Sum of the chosen codes' log-probabilities.
    pub acoustic: f32,
    /// Sum of the scorer increments (with `finish`).
    pub context: f32,
    /// Number of characters read in the opposite shift.
    pub flips: u32,
    /// Total score: `acoustic + context +` the penalties of the flips.
    pub score: f32,
}

#[derive(Clone, Debug)]
struct Hyp {
    tokens: Vec<u8>,
    frames: Vec<usize>,
    shift: Shift,
    acoustic: f32,
    context: f32,
    flips: u32,
    penalty: f32,
}

impl Hyp {
    fn total(&self) -> f32 {
        self.acoustic + self.context + self.penalty
    }
}

fn shift_key(s: Shift) -> u8 {
    match s {
        Shift::Letters => 0,
        Shift::Figures => 1,
    }
}

fn other(s: Shift) -> Shift {
    match s {
        Shift::Letters => Shift::Figures,
        Shift::Figures => Shift::Letters,
    }
}

/// The codes to try in a frame: the most probable ones, best first (ties by code, for determinism).
fn candidates(c: &RttyChar, cfg: &SearchConfig) -> Vec<(u8, f32)> {
    let best = c
        .code_logp
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    let mut v: Vec<(u8, f32)> = c
        .code_logp
        .iter()
        .enumerate()
        .filter(|(_, &lp)| lp.is_finite() && lp >= best + cfg.min_log_prob)
        .map(|(i, &lp)| (i as u8, lp))
        .collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(cfg.max_codes.max(1));
    v
}

/// Beam search over `frames` (one transmission, in order), starting in the LTRS state.
/// With [`cw_lang::NullScorer`] and a negative flip penalty the best hypothesis is the hard decoding.
pub fn search(frames: &[RttyChar], scorer: &dyn Scorer, cfg: &SearchConfig) -> Vec<RttyHypothesis> {
    search_from(frames, scorer, cfg, Shift::Letters)
}

/// [`search`] starting in the state `start` (the rest of a transmission that was cut).
pub fn search_from(
    frames: &[RttyChar],
    scorer: &dyn Scorer,
    cfg: &SearchConfig,
    start: Shift,
) -> Vec<RttyHypothesis> {
    let mut cur: BTreeMap<(Vec<u8>, u8), Hyp> = BTreeMap::new();
    cur.insert(
        (Vec::new(), shift_key(start)),
        Hyp {
            tokens: Vec::new(),
            frames: Vec::new(),
            shift: start,
            acoustic: 0.0,
            context: 0.0,
            flips: 0,
            penalty: 0.0,
        },
    );
    let mut prev_t: Option<f64> = None;
    for (at, f) in frames.iter().enumerate() {
        let cands = candidates(f, cfg);
        let gap = prev_t.is_none_or(|p| f.time_s - p >= cfg.flip_gap_chars * cfg.char_s);
        // penalty of a flip before this frame, if one is allowed
        let flip_cost = if gap {
            Some(cfg.flip_penalty)
        } else {
            cfg.flip_anywhere_penalty
        };
        prev_t = Some(f.time_s);
        let mut next: BTreeMap<(Vec<u8>, u8), Hyp> = BTreeMap::new();
        for h in cur.values() {
            for &(code, lp) in &cands {
                for flipped in [false, true] {
                    if flipped && flip_cost.is_none() {
                        continue;
                    }
                    let state = if flipped { other(h.shift) } else { h.shift };
                    let Ok(entry) = ita2::lookup(code, state) else {
                        continue;
                    };
                    // a flip only means something for a code that reads differently in the two shifts
                    if flipped {
                        let normal = ita2::lookup(code, h.shift).ok();
                        if matches!(entry, Entry::Shift(_)) || normal == Some(entry) {
                            continue;
                        }
                    }
                    let mut n = h.clone();
                    n.acoustic += lp;
                    if flipped {
                        n.flips += 1;
                        n.penalty += flip_cost.unwrap_or(0.0);
                    }
                    n.shift = state;
                    match entry {
                        Entry::Shift(s) => n.shift = s,
                        Entry::Nothing | Entry::Dropped(_) => {}
                        Entry::Token(t) => {
                            n.context += scorer.extend(&n.tokens, t);
                            n.tokens.push(t);
                            n.frames.push(at);
                            if code == ita2::SPACE_CODE && cfg.usos {
                                n.shift = Shift::Letters;
                            }
                        }
                    }
                    let key = (n.tokens.clone(), shift_key(n.shift));
                    match next.get(&key) {
                        Some(o) if o.total() >= n.total() => {}
                        _ => {
                            next.insert(key, n);
                        }
                    }
                }
            }
        }
        let mut all: Vec<((Vec<u8>, u8), Hyp)> = next.into_iter().collect();
        all.sort_by(|a, b| {
            b.1.total()
                .total_cmp(&a.1.total())
                .then_with(|| a.0.cmp(&b.0))
        });
        all.truncate(cfg.beam.max(1));
        cur = all.into_iter().collect();
    }
    let mut out: Vec<RttyHypothesis> = cur
        .into_values()
        .map(|mut h| {
            h.context += scorer.finish(&h.tokens);
            RttyHypothesis {
                score: h.total(),
                tokens: h.tokens,
                frames: h.frames,
                acoustic: h.acoustic,
                context: h.context,
                flips: h.flips,
            }
        })
        .collect();
    // hypotheses that differ only in the final shift state give the same text: keep the best
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.tokens.cmp(&b.tokens))
    });
    out.dedup_by(|b, a| a.tokens == b.tokens);
    out.truncate(cfg.n_best.max(1));
    out
}

/// Splits frames into transmissions at gaps longer than `gap_s` between character starts.
pub fn transmissions(frames: &[RttyChar], gap_s: f64) -> Vec<&[RttyChar]> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..frames.len() {
        if frames[i].time_s - frames[i - 1].time_s > gap_s {
            out.push(&frames[start..i]);
            start = i;
        }
    }
    if start < frames.len() {
        out.push(&frames[start..]);
    }
    out
}

/// The hard decoding of frames (most probable code of each, ITA2 from the LTRS state).
pub fn hard_tokens(frames: &[RttyChar], usos: bool) -> Vec<u8> {
    let mut d = ita2::Decoder::new(usos);
    frames
        .iter()
        .filter_map(|c| d.push(c.code).ok().flatten())
        .collect()
}

/// Tokens of the best hypothesis of each transmission, joined with a space between transmissions.
pub fn decode_with_context(
    frames: &[RttyChar],
    scorer: &dyn Scorer,
    cfg: &SearchConfig,
    gap_s: f64,
) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    for t in transmissions(frames, gap_s) {
        let tokens = if cfg.trusts(t) {
            search(t, scorer, cfg)
                .into_iter()
                .next()
                .map_or_else(Vec::new, |best| best.tokens)
        } else {
            hard_tokens(t, cfg.usos)
        };
        if !out.is_empty() && !tokens.is_empty() && out.last() != Some(&SPACE) {
            out.push(SPACE);
        }
        out.extend(tokens);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::code_logp;
    use cw_core::ita2::{encode, FIGS};
    use cw_core::token::{decode, encode as text};
    use cw_lang::{
        CallBook, CallScorer, CombinedScorer, ExchangeFormat, ExchangeScorer, NullScorer,
    };

    /// A frame whose bits are `code` with LLR magnitude `m` (all bits equally sure).
    fn frame(code: u8, m: f32, t: f64) -> RttyChar {
        let mut llr = [0.0f32; 5];
        for (i, l) in llr.iter_mut().enumerate() {
            *l = if (code >> i) & 1 == 1 { m } else { -m };
        }
        frame_llr(llr, t)
    }

    fn frame_llr(llr: [f32; 5], t: f64) -> RttyChar {
        let lp = code_logp(&llr);
        let code = (0..32)
            .max_by(|&a, &b| lp[a].total_cmp(&lp[b]))
            .unwrap_or(0) as u8;
        RttyChar {
            time_s: t,
            llr,
            frame_llr: (-5.0, 5.0),
            code_logp: lp,
            code,
            token: None,
            confidence: lp[usize::from(code)].exp(),
        }
    }

    fn frames(codes: &[u8], m: f32) -> Vec<RttyChar> {
        codes
            .iter()
            .enumerate()
            .map(|(i, &c)| frame(c, m, i as f64 * 0.165))
            .collect()
    }

    fn best(f: &[RttyChar], s: &dyn Scorer, cfg: &SearchConfig) -> String {
        decode(&search(f, s, cfg)[0].tokens)
    }

    #[test]
    fn null_scorer_gives_the_hard_decoding() {
        let codes = encode(&text("CQ TEST SP9ABC 599 15 TU").unwrap(), true).unwrap();
        let f = frames(&codes, 4.0);
        let cfg = SearchConfig::default();
        let r = search(&f, &NullScorer, &cfg);
        assert_eq!(decode(&r[0].tokens), "CQ TEST SP9ABC 599 15 TU");
        assert_eq!(r[0].flips, 0);
        assert!(r.len() <= cfg.n_best);
        assert!(r
            .windows(2)
            .all(|w| w[0].score >= w[1].score && w[0].tokens != w[1].tokens));
    }

    #[test]
    fn lost_figs_is_repaired_by_the_exchange() {
        let codes = encode(&text("SP9ABC 599 15").unwrap(), true).unwrap();
        // drop the FIGS before 599: hard reading is "SP9ABC TOO 15"
        let pos = codes.iter().rposition(|&c| c == 24).unwrap() - 2;
        assert_eq!(codes[pos - 1], FIGS);
        // the FIGS frame is lost: the other frames keep their times, so there is a gap
        let mut f = frames(&codes, 4.0);
        f.remove(pos - 1);
        let cfg = SearchConfig::default();
        assert_eq!(best(&f, &NullScorer, &cfg), "SP9ABC TOO 15");
        let ex = ExchangeScorer::new(ExchangeFormat::RstZone);
        assert_eq!(best(&f, &ex, &cfg), "SP9ABC 599 15");
        // the repair costs one flip
        assert_eq!(search(&f, &ex, &cfg)[0].flips, 1);
    }

    #[test]
    fn a_wrong_bit_is_repaired_by_the_callsign_book() {
        // "SP9ABC": the A (code 3) arrives with its first bit unsure and wrong: hard reading gives
        // code 2 (LF -> space) or another letter
        let codes = encode(&text("SP9ABC TU").unwrap(), true).unwrap();
        let mut f = frames(&codes, 4.0);
        let ia = codes.iter().position(|&c| c == 3).unwrap();
        f[ia] = frame_llr([-0.4, 4.0, -4.0, -4.0, -4.0], f[ia].time_s);
        let cfg = SearchConfig::default();
        let hard = best(&f, &NullScorer, &cfg);
        assert_ne!(hard, "SP9ABC TU");
        let calls = CallScorer {
            book: CallBook::from_calls(["SP9ABC".to_string()]),
            bonus: 2.0,
        };
        assert_eq!(best(&f, &calls, &cfg), "SP9ABC TU");
    }

    #[test]
    fn flips_need_room_for_a_lost_frame() {
        // text whose letters would read as figures: no scorer reward, so no flip
        let codes = encode(&text("TOO WERE QUIT").unwrap(), true).unwrap();
        let f = frames(&codes, 4.0);
        let s = CombinedScorer(vec![Box::new(ExchangeScorer::new(
            ExchangeFormat::RstSerial,
        ))]);
        assert_eq!(best(&f, &s, &SearchConfig::default()), "TOO WERE QUIT");
        // the same text after a gap (a lost frame) may be read as figures, once, if context pays
        let mut g = f.clone();
        for x in g.iter_mut().skip(3) {
            x.time_s += 0.165;
        }
        let ex = ExchangeScorer::new(ExchangeFormat::RstSerial);
        let r = search(&g, &ex, &SearchConfig::default());
        assert!(r[0].flips <= 1);
    }

    #[test]
    fn guard_keeps_hard_text_for_unsure_transmissions() {
        let codes = encode(&text("SP9ABC TOO 15").unwrap(), true).unwrap();
        let mut f = frames(&codes, 4.0);
        // make the first frame of TOO look like it followed a lost frame
        let it = codes.iter().position(|&c| c == 16).unwrap();
        for x in f.iter_mut().skip(it) {
            x.time_s += 0.165;
        }
        let ex = ExchangeScorer::new(ExchangeFormat::RstZone);
        let cfg = SearchConfig::default();
        assert_eq!(
            decode(&decode_with_context(&f, &ex, &cfg, 10.0)),
            "SP9ABC 599 15"
        );
        let guarded = SearchConfig {
            min_mean_conf: 0.999,
            ..SearchConfig::default()
        };
        assert_eq!(
            decode(&decode_with_context(&f, &ex, &guarded, 10.0)),
            "SP9ABC TOO 15"
        );
        assert_eq!(decode(&hard_tokens(&f, true)), "SP9ABC TOO 15");
    }

    #[test]
    fn contest_profile_flips_without_a_gap() {
        // the FIGS frame was not lost but is missing from the text (no gap): only the contest rule repairs it
        let codes = encode(&text("SP9ABC 599 15").unwrap(), true).unwrap();
        let pos = codes.iter().rposition(|&c| c == 24).unwrap() - 2;
        let mut damaged = codes.clone();
        damaged.remove(pos - 1);
        let f = frames(&damaged, 4.0);
        let ex = ExchangeScorer::new(ExchangeFormat::RstZone);
        let general = SearchConfig::default();
        assert_eq!(best(&f, &ex, &general), "SP9ABC TOO 15");
        let contest = SearchConfig {
            flip_anywhere_penalty: Some(-1.5),
            ..SearchConfig::default()
        };
        let r = search(&f, &ex, &contest);
        assert_eq!(decode(&r[0].tokens), "SP9ABC 599 15");
        assert!((r[0].score - (r[0].acoustic + r[0].context - 1.5)).abs() < 1e-4);
        // without a reward from the context nothing changes
        assert_eq!(best(&f, &NullScorer, &contest), "SP9ABC TOO 15");
    }

    #[test]
    fn the_search_of_a_receiver_follows_its_speed_and_shift_rule() {
        let rtty = RttyConfig {
            baud: 75.0,
            usos: false,
            ..RttyConfig::default()
        };
        let general = SearchConfig::for_receiver(&rtty, false);
        assert!((general.char_s - 0.1).abs() < 1e-9 && !general.usos);
        assert_eq!(general.flip_anywhere_penalty, None);
        let contest = SearchConfig::for_receiver(&rtty, true);
        assert_eq!(contest.flip_anywhere_penalty, Some(CONTEST_FLIP_ANYWHERE));
        // the guard: sure frames are trusted, unsure ones and none at all are not
        assert!(general.trusts(&frames(&[1, 3, 5], 4.0)));
        assert!(!general.trusts(&frames(&[1, 3, 5], 0.2)));
        assert!(!general.trusts(&[]));
    }

    #[test]
    fn a_search_starts_in_the_given_shift_and_says_which_frame_gave_each_token() {
        // LTRS, then T, FIGS, 5 (the code of T): two frames give no token
        let f = frames(&[ita2::LTRS, 16, FIGS, 16], 4.0);
        let r = search(&f, &NullScorer, &SearchConfig::default());
        assert_eq!(decode(&r[0].tokens), "T5");
        assert_eq!(r[0].frames, [1, 3]);
        let f = frames(&[16], 4.0);
        let read = |start| {
            decode(&search_from(&f, &NullScorer, &SearchConfig::default(), start)[0].tokens)
        };
        assert_eq!(read(Shift::Letters), "T");
        assert_eq!(read(Shift::Figures), "5");
    }

    #[test]
    fn beam_bounds_the_work_and_splitting_by_gap() {
        let codes = encode(&text("RYRYRY THE QUICK BROWN FOX").unwrap(), true).unwrap();
        let mut f = frames(&codes, 0.3); // very unsure: many candidates per frame
        let cfg = SearchConfig {
            beam: 4,
            n_best: 10,
            ..SearchConfig::default()
        };
        let r = search(&f, &NullScorer, &cfg);
        assert!(r.len() <= 4);
        // two transmissions 5 s apart
        for (i, x) in f.iter_mut().enumerate().skip(10) {
            x.time_s = 5.0 + i as f64 * 0.165;
        }
        assert_eq!(transmissions(&f, 1.0).len(), 2);
        assert_eq!(transmissions(&f[..0], 1.0).len(), 0);
        let strong = frames(&codes, 4.0);
        let t = decode(&decode_with_context(
            &strong,
            &NullScorer,
            &SearchConfig::default(),
            1.0,
        ));
        assert_eq!(t, "RYRYRY THE QUICK BROWN FOX");
    }
}
