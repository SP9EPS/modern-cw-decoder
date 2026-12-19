//! Filter for runs of the single-dash character `T` (T31.1, SPEC §10 "Filtr serii `T`").
//!
//! Narrow-band interference is read by the decoders as a long run of `T` (one short pulse = one
//! single-element character). A run is not text: the first [`RUN_MAX_T`]` - 1` characters pass as
//! usual, the following `T` (and the spaces inside the run) are dropped. Nothing already emitted is
//! taken back and nothing is held back, so the filter adds no latency.

use cw_core::decoder::DecodedChar;
use cw_core::token::{decode, encode_lossy, SPACE};

/// Token id of `T` (SPEC §2: `A` = 2, so `T` = 21).
pub const TOKEN_T: u8 = 21;
/// The `RUN_MAX_T`-th `T` of a run and every later one is dropped (the run keeps `RUN_MAX_T - 1`).
pub const RUN_MAX_T: usize = 6;
/// A pause longer than this (s) between two `T` characters starts a new run.
pub const RUN_GAP_S: f64 = 10.0;

/// Per-channel state of the run filter; one instance sees one channel's characters in order.
#[derive(Clone, Debug, Default)]
pub struct RunFilter {
    /// `T` characters of the current run (spaces do not break it).
    count: usize,
    /// Time of the latest `T` of the run.
    last_t_s: f64,
    /// Whether at least one `T` of the current run was dropped.
    dropping: bool,
    /// The first space dropped inside the dropped part of the run.
    pending_space: Option<DecodedChar>,
    /// Whether the latest character passed on was a space (no second space is added after it).
    last_out_space: bool,
    /// Number of characters dropped so far (informational).
    dropped: u64,
}

impl RunFilter {
    /// A filter at the start of a stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of characters (`T` and spaces) dropped so far.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Passes one character: appends to `out` what is to be reported (nothing, the character, or
    /// a space and the character).
    pub fn push(&mut self, ch: DecodedChar, out: &mut Vec<DecodedChar>) {
        if ch.token == TOKEN_T {
            if self.count > 0 && ch.time_s - self.last_t_s > RUN_GAP_S {
                self.end_run(out);
            }
            self.count += 1;
            self.last_t_s = ch.time_s;
            if self.count >= RUN_MAX_T {
                self.dropping = true;
                self.dropped += 1;
                return;
            }
            self.last_out_space = false;
            out.push(ch);
        } else if ch.token == SPACE {
            if self.dropping {
                self.dropped += 1;
                if self.pending_space.is_none() {
                    self.pending_space = Some(ch);
                }
            } else {
                self.last_out_space = true;
                out.push(ch);
            }
        } else {
            self.end_run(out);
            self.last_out_space = false;
            out.push(ch);
        }
    }

    /// Ends the current run, reporting the one space that stood for the dropped ones (unless a
    /// space was the last thing reported).
    fn end_run(&mut self, out: &mut Vec<DecodedChar>) {
        if let Some(sp) = self.pending_space.take() {
            if !self.last_out_space {
                self.dropped -= 1;
                self.last_out_space = true;
                out.push(sp);
            }
        }
        self.count = 0;
        self.dropping = false;
    }

    /// End of the stream: a space dropped at the end of a dropped run is not reported.
    pub fn flush(&mut self) {
        self.pending_space = None;
        self.count = 0;
        self.dropping = false;
    }
}

/// The same rule on a token sequence without times (a finished transmission; gaps cannot be
/// seen, so the whole sequence counts as one stream).
pub fn filter_tokens(tokens: &[u8]) -> Vec<u8> {
    let mut f = RunFilter::new();
    let mut out: Vec<DecodedChar> = Vec::new();
    for (i, &t) in tokens.iter().enumerate() {
        f.push(DecodedChar::new(t, i as f64 * 0.001, 1.0), &mut out);
    }
    out.iter().map(|c| c.token).collect()
}

/// The same rule on a text (`<SK>` and the other prosigns are one character each); a text with
/// characters outside the alphabet is returned unchanged.
pub fn filter_text(text: &str) -> String {
    let tokens = encode_lossy(text);
    let kept = filter_tokens(&tokens);
    if kept.len() == tokens.len() {
        text.to_string()
    } else {
        decode(&kept)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn ch(token: u8, t: f64) -> DecodedChar {
        DecodedChar::new(token, t, 1.0)
    }

    fn run_stream(items: &[(u8, f64)]) -> Vec<u8> {
        let mut f = RunFilter::new();
        let mut out = Vec::new();
        for &(t, s) in items {
            f.push(ch(t, s), &mut out);
        }
        f.flush();
        out.iter().map(|c| c.token).collect()
    }

    fn txt(s: &str) -> String {
        decode(&filter_tokens(&encode(s).unwrap()))
    }

    #[test]
    fn token_t_matches_the_alphabet() {
        assert_eq!(encode("T").unwrap(), vec![TOKEN_T]);
    }

    #[test]
    fn legitimate_text_passes_unchanged() {
        for s in [
            "TU",
            "TEST",
            "TT2",
            "5NN TTT1",
            "ET",
            "TTTTT",
            "TTTTT 5NN",
            "T T T T T",
            "CQ TEST DE SP9ABC",
            "EEEEEEEE",
            "TETETETETETE",
            "5NN TTT TT",
            "<SK> TTTTT",
        ] {
            assert_eq!(txt(s), s, "{s}");
        }
    }

    #[test]
    fn run_of_six_loses_the_sixth_and_later() {
        assert_eq!(txt("TTTTTT"), "TTTTT");
        assert_eq!(txt(&"T".repeat(40)), "TTTTT");
        assert_eq!(txt("TTTTTTTT 5NN"), "TTTTT 5NN");
    }

    #[test]
    fn spaces_do_not_break_a_run() {
        // 5 T pass, the space after the fifth is already out, the sixth T and the rest go
        assert_eq!(txt("TTT TTT"), "TTT TT");
        assert_eq!(txt("TTTT TTTT TTTT AB"), "TTTT T AB");
        assert_eq!(txt("TTTTTTT TTTT ATTTT"), "TTTTT ATTTT");
    }

    #[test]
    fn another_character_starts_a_new_run() {
        assert_eq!(txt("TTTTTETTTTTETTTTT"), "TTTTTETTTTTETTTTT");
        assert_eq!(txt("TTTTTTKTTTTTTK"), "TTTTTKTTTTTK");
    }

    #[test]
    fn a_long_pause_starts_a_new_run() {
        let mut items: Vec<(u8, f64)> = (0..5).map(|i| (TOKEN_T, i as f64)).collect();
        items.push((TOKEN_T, 5.0 + RUN_GAP_S + 1.0));
        assert_eq!(run_stream(&items).len(), 6);
        let mut items: Vec<(u8, f64)> = (0..6).map(|i| (TOKEN_T, i as f64)).collect();
        items.push((TOKEN_T, 5.0 + RUN_GAP_S - 1.0));
        assert_eq!(run_stream(&items).len(), 5);
    }

    #[test]
    fn dropped_space_is_reported_once_before_the_next_character() {
        let mut f = RunFilter::new();
        let mut out = Vec::new();
        let mut t = 0.0;
        for tok in [21u8, 21, 21, 21, 21, 21, SPACE, 21, SPACE, 21] {
            t += 0.3;
            f.push(ch(tok, t), &mut out);
        }
        // five T out, the sixth T, the space, T, space, T dropped
        assert_eq!(out.len(), 5);
        assert_eq!(f.dropped(), 5);
        f.push(ch(2, t + 0.3), &mut out);
        assert_eq!(out.len(), 7);
        assert_eq!(out[5].token, SPACE);
        assert!((out[5].time_s - 2.1).abs() < 1e-9);
        assert_eq!(out[6].token, 2);
        assert_eq!(f.dropped(), 4);
    }

    #[test]
    fn no_second_space_after_a_reported_space() {
        assert_eq!(txt("TTTTT TTT A"), "TTTTT A");
        assert_eq!(txt("TTTTT TTT TTT A B"), "TTTTT A B");
    }

    #[test]
    fn no_space_is_added_when_none_was_dropped() {
        assert_eq!(txt("TTTTTTA"), "TTTTTA");
    }

    #[test]
    fn text_filter_keeps_prosigns_and_other_text() {
        assert_eq!(filter_text("CQ <SK> TU"), "CQ <SK> TU");
        assert_eq!(filter_text("TTTTTTTTTT K"), "TTTTT K");
        assert_eq!(filter_text("A#TTTTTTT"), "ATTTTT");
        assert_eq!(filter_text(""), "");
    }

    #[test]
    fn flush_forgets_the_run() {
        let mut f = RunFilter::new();
        let mut out = Vec::new();
        for i in 0..8 {
            f.push(ch(TOKEN_T, i as f64 * 0.3), &mut out);
        }
        assert_eq!(out.len(), 5);
        f.flush();
        f.push(ch(TOKEN_T, 3.0), &mut out);
        assert_eq!(out.len(), 6);
    }
}
