//! Context after the end of an RTTY transmission (T69.2, SPEC §17.12): the frames of the transmission are searched again with the
//! language scorers, as the CW decoder does with its log-probabilities, and what differs is reported as [`Revision`]s.
//!
//! The text decoded live is never touched. CR and LF start a new line in the text, so each line that changed has a revision of its
//! own, although the search reads the transmission whole.

use crate::engine::ContextConfig;
use cw_core::decoder::Revision;
use cw_core::ita2::{self, is_line_break, Shift};
use cw_core::token::{decode, SPACE};
use cw_decode::jobs::AfterJobs;
use cw_lang::{ContextProfile, Scorer};
use cw_rtty::search::{search_from, SearchConfig};
use cw_rtty::{RttyChar, RttyConfig};
use std::path::PathBuf;
use std::sync::Arc;

/// Weight of the n-gram model for RTTY (the value of every measurement since T36.9).
pub const RTTY_LM_WEIGHT: f32 = 0.1;
/// Bonus for a known callsign for RTTY (the value of every measurement since T36.9).
pub const RTTY_CALL_BONUS: f32 = 2.0;
/// A transmission ends when the next character starts more than this after the last one: the pause between two overs.
pub const RTTY_GAP_S: f64 = cw_lang::over::OVER_GAP_S;
/// A transmission longer than this is cut after the next space ...
pub const RTTY_MAX_S: f64 = 60.0;
/// ... and in any case after this much, which bounds the memory (as for CW).
pub const RTTY_HARD_MAX_S: f64 = 68.0;
/// Time the decoder may hold a finished character back (squelch, filters), with a margin, seconds.
const HOLD_MARGIN_S: f64 = 0.8;

/// The context of the RTTY receiver: the language model, the callsign book and the profile, with the weights measured for RTTY
/// (not the ones the person set for CW). The profile is the general one unless an RTTY contest is chosen ([`rtty_profile`]).
pub fn rtty_context(
    lm_path: PathBuf,
    scp_path: Option<PathBuf>,
    profile: ContextProfile,
) -> ContextConfig {
    ContextConfig {
        lm_path,
        scp_path,
        active_path: None,
        lm_weight: RTTY_LM_WEIGHT,
        call_bonus: RTTY_CALL_BONUS,
        profile,
        cty_path: None,
        length_bonus: 0.0,
        beam: cw_decode::context::DEFAULT_BEAM,
        n_best: cw_decode::context::DEFAULT_N_BEST,
        lm_mode: false,
        memory: false,
        rolling: false,
        words_path: None,
        abbrev_path: None,
        word_bonus: 0.0,
        word_letter_bonus: 0.0,
        second: None,
    }
}

/// The profile of the RTTY context: the contest one with the exchange of `chosen` when it is an RTTY contest, else the general one.
pub fn rtty_profile(chosen: Option<&cw_lang::ContestEntry>) -> ContextProfile {
    match chosen {
        Some(e) if e.mode == cw_lang::contest::ContestMode::Rtty => e.profile(),
        _ => ContextProfile::General,
    }
}

/// The transmission being received by one RTTY channel, and the searches of the ones before it.
pub(crate) struct RttyAfter {
    scorer: Arc<dyn Scorer>,
    cfg: SearchConfig,
    /// How long after the start of the last character it is certain that no other one follows within [`RTTY_GAP_S`].
    end_after_s: f64,
    frames: Vec<RttyChar>,
    /// Shift state before the first of `frames`.
    start: Shift,
    jobs: AfterJobs<(), Vec<Revision>>,
    ready: Vec<Revision>,
}

impl RttyAfter {
    pub(crate) fn new(rtty: &RttyConfig, context: &ContextConfig, scorer: Arc<dyn Scorer>) -> Self {
        let contest = matches!(context.profile, ContextProfile::Contest { .. });
        let cfg = SearchConfig {
            beam: context.beam,
            n_best: context.n_best,
            ..SearchConfig::for_receiver(rtty, contest)
        };
        RttyAfter {
            scorer,
            end_after_s: RTTY_GAP_S + cfg.char_s + HOLD_MARGIN_S,
            cfg,
            frames: Vec::new(),
            start: Shift::Letters,
            jobs: AfterJobs::new(),
            ready: Vec::new(),
        }
    }

    /// Takes the characters the decoder has just given (all of them, the shift codes too), in order.
    pub(crate) fn push(&mut self, chars: &[RttyChar]) {
        for c in chars {
            if let (Some(first), Some(last)) = (self.frames.first(), self.frames.last()) {
                let length = last.time_s - first.time_s;
                if c.time_s - last.time_s > RTTY_GAP_S
                    || length > RTTY_HARD_MAX_S
                    || (length > RTTY_MAX_S && last.token == Some(SPACE))
                {
                    self.end();
                }
            }
            self.frames.push(c.clone());
        }
    }

    /// The decoder has read the channel up to `now_s`: ends the transmission when its pause is long enough.
    pub(crate) fn advance(&mut self, now_s: f64) {
        if self
            .frames
            .last()
            .is_some_and(|c| now_s - c.time_s > self.end_after_s)
        {
            self.end();
        }
    }

    /// End of the stream: ends the transmission and waits for every search.
    pub(crate) fn finish(&mut self) {
        self.end();
        while let Some((_, done)) = self.jobs.join_oldest() {
            self.ready.extend(done.into_iter().flatten());
        }
    }

    /// The revisions that are ready, in channel time.
    pub(crate) fn take(&mut self) -> Vec<Revision> {
        for (_, done) in self.jobs.take_finished() {
            self.ready.extend(done.into_iter().flatten());
        }
        self.ready.sort_by(|a, b| a.t_start.total_cmp(&b.t_start));
        std::mem::take(&mut self.ready)
    }

    /// The shift state after the frames held.
    fn state(&self) -> Shift {
        let mut d = ita2::Decoder::new(self.cfg.usos);
        d.set_shift(self.start);
        for c in &self.frames {
            // the code comes from the 32-entry table: `push` cannot fail
            let _ = d.push(c.code);
        }
        d.shift()
    }

    /// Hands the frames over to a search. The next ones start in the shift state these end in, as the live decoder reads them: a
    /// pause in the middle of a number does not turn its other half into letters.
    fn end(&mut self) {
        let next = self.state();
        let frames = std::mem::take(&mut self.frames);
        let start = std::mem::replace(&mut self.start, next);
        if frames.iter().all(|c| c.token.is_none_or(|t| t == SPACE)) {
            return;
        }
        let (scorer, cfg) = (Arc::clone(&self.scorer), self.cfg.clone());
        let done = self
            .jobs
            .submit((), move || revise(&frames, scorer.as_ref(), &cfg, start));
        for (_, revisions) in done {
            self.ready.extend(revisions.into_iter().flatten());
        }
    }
}

/// `tokens` without the spaces around it.
fn trimmed(tokens: &[u8]) -> &[u8] {
    let Some(a) = tokens.iter().position(|&t| t != SPACE) else {
        return &[];
    };
    let b = tokens.iter().rposition(|&t| t != SPACE).unwrap_or(a);
    &tokens[a..=b]
}

/// Searches one transmission and gives a revision for each of its lines that reads differently. A line is what lies between two
/// line breaks, from its first letter to its last; a line without a letter has none, and no line is ever emptied.
fn revise(
    frames: &[RttyChar],
    scorer: &dyn Scorer,
    cfg: &SearchConfig,
    start: Shift,
) -> Vec<Revision> {
    if !cfg.trusts(frames) {
        return Vec::new();
    }
    let found = search_from(frames, scorer, cfg, start);
    let Some((best, others)) = found.split_first() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut from = 0;
    for line in frames.split_inclusive(|c| is_line_break(c.code) && c.token == Some(SPACE)) {
        let to = from + line.len();
        let letter = |c: &RttyChar| c.token.is_some_and(|t| t != SPACE);
        if let (Some(a), Some(b)) = (line.iter().position(letter), line.iter().rposition(letter)) {
            let raw_tokens: Vec<u8> = line[a..=b].iter().filter_map(|c| c.token).collect();
            let read = |h: &cw_rtty::search::RttyHypothesis| {
                let i = h.frames.partition_point(|&f| f < from);
                let j = h.frames.partition_point(|&f| f < to);
                trimmed(&h.tokens[i..j]).to_vec()
            };
            let ctx_tokens = read(best);
            if !ctx_tokens.is_empty() && ctx_tokens != raw_tokens {
                let ctx = decode(&ctx_tokens);
                let mut alternatives: Vec<String> = Vec::new();
                for h in others {
                    let t = decode(&read(h));
                    if !t.is_empty() && t != ctx && !alternatives.contains(&t) {
                        alternatives.push(t);
                    }
                }
                out.push(Revision {
                    t_start: line[a].time_s,
                    t_end: line[b].time_s,
                    raw: decode(&raw_tokens),
                    ctx,
                    alternatives,
                    raw_tokens,
                    ctx_tokens,
                    ctx_times: Vec::new(),
                    second: false,
                    apart: false,
                });
            }
        }
        from = to;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::ita2::{encode, CR_CODE, LF_CODE};
    use cw_core::token::encode as text;
    use cw_lang::{CallBook, CallScorer, NullScorer};
    use cw_rtty::config::code_logp;

    /// Frames of `codes` one character apart from `t0`, each bit with LLR magnitude 6; read from the LTRS state.
    fn frames(codes: &[u8], t0: f64) -> Vec<RttyChar> {
        let mut d = ita2::Decoder::new(true);
        codes
            .iter()
            .enumerate()
            .map(|(k, &code)| {
                let llr: [f32; 5] =
                    std::array::from_fn(|i| if (code >> i) & 1 == 1 { 6.0 } else { -6.0 });
                let logp = code_logp(&llr);
                RttyChar {
                    time_s: t0 + k as f64 * 0.165,
                    llr,
                    frame_llr: (-6.0, 6.0),
                    code_logp: logp,
                    code,
                    token: d.push(code).unwrap(),
                    confidence: logp[code as usize].exp(),
                }
            })
            .collect()
    }

    fn codes(s: &str) -> Vec<u8> {
        encode(&text(s).unwrap(), true).unwrap()
    }

    /// The frame with one bit turned over, and unsure of it: the search may take the other value.
    fn spoil(f: &mut RttyChar, bit: usize) {
        f.llr[bit] = -f.llr[bit].signum() * 0.2;
        f.code_logp = code_logp(&f.llr);
        f.code ^= 1 << bit;
        f.token = ita2::Decoder::new(true).push(f.code).unwrap();
    }

    fn book() -> Arc<dyn Scorer> {
        Arc::new(CallScorer {
            book: CallBook::from_calls(["SP9ABC".to_string()]),
            bonus: 2.0,
        })
    }

    fn after(scorer: Arc<dyn Scorer>) -> RttyAfter {
        let context = rtty_context(PathBuf::new(), None, ContextProfile::General);
        RttyAfter::new(&RttyConfig::default(), &context, scorer)
    }

    /// `CQ DE SP9ABC K` whose last letter of the callsign is read as another one.
    fn spoiled(t0: f64) -> Vec<RttyChar> {
        let mut f = frames(&codes("CQ DE SP9ABC K"), t0);
        let c = f.len() - 3;
        assert_eq!(f[c].token, text("C").unwrap().first().copied());
        spoil(&mut f[c], 0);
        f
    }

    #[test]
    fn the_context_and_its_profile_are_those_of_the_measurement() {
        let c = rtty_context("lm".into(), None, ContextProfile::General);
        assert!((c.lm_weight - 0.1).abs() < 1e-6 && (c.call_bonus - 2.0).abs() < 1e-6);
        let cat = cw_lang::Catalogue::from_json(
            r#"{"version":1,"contests":[
              {"id":"a","name":"A","exchange":{"zone":true},"source":"t"},
              {"id":"b","name":"B","mode":"rtty","exchange":{"zone":true},"source":"t"}]}"#,
            std::path::Path::new("."),
        )
        .unwrap();
        assert_eq!(rtty_profile(None), ContextProfile::General);
        assert_eq!(
            rtty_profile(cat.get("a")),
            ContextProfile::General,
            "a CW contest"
        );
        assert!(matches!(
            rtty_profile(cat.get("b")),
            ContextProfile::Contest { .. }
        ));
    }

    #[test]
    fn a_pause_inside_a_number_leaves_its_other_half_in_figures() {
        // the pause comes after the figure 4: the live decoder reads on in FIGS
        let mut f = frames(&codes("FREQ 14085 K"), 0.0);
        let at = f.len() - 5;
        for c in &mut f[at..] {
            c.time_s += 3.0;
        }
        let digits: Vec<u8> = f[at..].iter().filter_map(|c| c.token).collect();
        assert_eq!(decode(&digits), "085 K");
        // whether the pause is seen by the clock or by the next character
        for by_clock in [false, true] {
            let mut a = after(Arc::new(NullScorer));
            a.push(&f[..at]);
            if by_clock {
                a.advance(f[at].time_s);
                assert!(a.frames.is_empty());
            }
            a.push(&f[at..]);
            assert_eq!(a.start, Shift::Figures);
            a.finish();
            assert_eq!(a.take(), Vec::new());
        }
    }

    #[test]
    fn a_transmission_is_revised_after_its_pause_and_not_before() {
        let mut a = after(book());
        a.push(&spoiled(1.0));
        let last = a.frames.last().unwrap().time_s;
        a.advance(last + RTTY_GAP_S);
        assert!(
            !a.frames.is_empty(),
            "the next character may still be on its way"
        );
        a.advance(last + a.end_after_s + 0.01);
        assert!(a.frames.is_empty());
        a.finish();
        let r = a.take();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].ctx, "CQ DE SP9ABC K");
        assert_ne!(r[0].raw, r[0].ctx);
        // the first letter comes after the letters code
        assert!((r[0].t_start - 1.165).abs() < 1e-9 && (r[0].t_end - last).abs() < 1e-9);
        assert!(a.take().is_empty(), "handed out once");
    }

    #[test]
    fn two_transmissions_have_two_revisions_in_order() {
        let mut a = after(book());
        a.push(&spoiled(0.0));
        a.push(&spoiled(20.0));
        a.finish();
        let t: Vec<f64> = a.take().iter().map(|r| r.t_start).collect();
        assert_eq!(t.len(), 2);
        assert!(t[0] < 1.0 && t[1] >= 20.0);
    }

    #[test]
    fn a_text_that_is_right_has_no_revision() {
        for s in [book(), Arc::new(NullScorer) as Arc<dyn Scorer>] {
            let mut a = after(s);
            a.push(&frames(&codes("CQ DE SP9ABC 599 15 K"), 0.0));
            a.finish();
            assert!(a.take().is_empty());
        }
    }

    #[test]
    fn a_revision_never_crosses_a_line_break() {
        let mut a = after(book());
        let first = spoiled(0.0);
        let n = first.len() as f64;
        let mut f = first;
        f.extend(frames(&[CR_CODE, LF_CODE], n * 0.165));
        f.extend(spoiled((n + 2.0) * 0.165));
        a.push(&f);
        a.finish();
        let r = a.take();
        assert_eq!(r.len(), 2, "one for each line");
        let breaks = (n * 0.165, (n + 1.0) * 0.165);
        assert!(r[0].t_end < breaks.0 && r[1].t_start > breaks.1);
        for x in &r {
            assert_eq!(x.ctx, "CQ DE SP9ABC K");
            // what the screens require: the raw text is that of the characters between the two times
            let live: Vec<u8> = f
                .iter()
                .filter(|c| c.time_s >= x.t_start - 1e-9 && c.time_s <= x.t_end + 1e-9)
                .filter_map(|c| c.token)
                .collect();
            assert_eq!(live, x.raw_tokens);
        }
    }

    #[test]
    fn unsure_frames_are_left_alone() {
        let mut f = spoiled(0.0);
        f.iter_mut().for_each(|c| c.confidence = 0.6);
        let mut a = after(book());
        a.push(&f);
        a.finish();
        assert!(a.take().is_empty());
    }

    #[test]
    fn a_long_transmission_is_cut_at_a_space_and_keeps_its_shift_state() {
        let mut a = after(Arc::new(NullScorer));
        let words = "CQ DE SP9ABC 599 ".repeat(60);
        let f = frames(&codes(words.trim()), 0.0);
        let mut longest = 0;
        for c in &f {
            a.push(std::slice::from_ref(c));
            longest = longest.max(a.frames.len());
        }
        assert!(f.last().unwrap().time_s > 2.0 * RTTY_MAX_S);
        assert!(longest as f64 * 0.165 < RTTY_HARD_MAX_S);
        a.finish();
        assert!(a.take().is_empty(), "the right text stays as it is");

        // no space at all: the hard limit, in the middle of a group of figures
        let mut a = after(Arc::new(NullScorer));
        let f = frames(&codes(&"5".repeat(900)), 0.0);
        a.push(&f);
        assert!(a.frames.len() < f.len());
        assert_eq!(a.start, Shift::Figures);
        a.finish();
        assert!(a.take().is_empty(), "the rest is still read as figures");
    }
}
