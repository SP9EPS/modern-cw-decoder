//! Filter for runs of the single-dash character `T` (T31.1, SPEC §10 "Filtr serii `T`").
//!
//! Narrow-band interference is read by the decoders as a long run of `T` (one short pulse = one
//! single-element character). A run is not text: the first [`RUN_MAX_T`]` - 1` characters pass as
//! usual, the following `T` (and the spaces inside the run) are dropped. Nothing already emitted is
//! taken back and nothing is held back, so the filter adds no latency.

use cw_core::decoder::DecodedChar;
use cw_core::token::{decode, encode_lossy, SPACE};
use std::collections::VecDeque;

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
    /// The first space inside the dropped part of a run is reported at once, not with the character that ends the run.
    at_once: bool,
}

impl RunFilter {
    /// A filter at the start of a stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// The filter of a channel with a second opinion (T67.33e): the space that stands for a dropped run comes when it was sent, so it stays in the
    /// part of the transmission that has it.
    pub fn spaces_at_once() -> Self {
        Self {
            at_once: true,
            ..Self::default()
        }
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
            if self.dropping && !(self.at_once && !self.last_out_space) {
                self.dropped += 1;
                if self.pending_space.is_none() && !self.at_once {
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
    filter_from(&mut RunFilter::new(), 0.0, tokens)
}

/// [`filter_tokens`] with the filter `f`, which has seen what came before; the first token was sent at `from_s`.
fn filter_from(f: &mut RunFilter, from_s: f64, tokens: &[u8]) -> Vec<u8> {
    let mut out: Vec<DecodedChar> = Vec::new();
    for (i, &t) in tokens.iter().enumerate() {
        f.push(
            DecodedChar::new(t, from_s + i as f64 * 0.001, 1.0),
            &mut out,
        );
    }
    out.iter().map(|c| c.token).collect()
}

/// How long [`RunLog`] knows the runs of a channel, seconds: longer than a transmission (68 s) and the wait for its second reading.
const LOG_S: f64 = 180.0;
/// Slack of the times of a revision against those of its characters, seconds.
const EPS: f64 = 1e-9;

/// The runs of a channel with a second opinion (T67.33e): a revision of a part that begins inside of a run has to count on where the characters
/// did, or its raw text is not the one that they show. The times are those of the channel.
#[derive(Clone, Debug, Default)]
pub struct RunLog {
    /// The filter after each `T` and space of a run, and after the character that ended it.
    after: VecDeque<(f64, RunFilter)>,
}

impl RunLog {
    /// `live`, the filter of the channel, has just passed the character that was sent at `time_s`.
    pub fn note(&mut self, time_s: f64, live: &RunFilter) {
        if live.count > 0 {
            self.after.push_back((time_s, live.clone()));
        } else if self.after.back().is_some_and(|x| x.1.count > 0) {
            self.after.push_back((time_s, RunFilter::spaces_at_once()));
        }
        while self.after.front().is_some_and(|x| time_s - x.0 > LOG_S) {
            self.after.pop_front();
        }
    }

    /// The filter as the characters left it before `t_start`.
    fn before(&self, t_start: f64) -> RunFilter {
        let n = self.after.partition_point(|x| x.0 < t_start - EPS);
        let last = n.checked_sub(1).and_then(|i| self.after.get(i));
        last.map_or_else(RunFilter::spaces_at_once, |x| x.1.clone())
    }

    /// The raw tokens of a revision that begins at `t_start`, as the characters show them.
    pub fn raw(&self, t_start: f64, tokens: &[u8]) -> Vec<u8> {
        filter_from(&mut self.before(t_start), t_start, tokens)
    }

    /// The tokens of a new text from `t_start` on. In a text of the `second` opinion one `T` directly before another letter may begin a word (`TEST`)
    /// that is no part of the run before it ([`begins_word`]).
    pub fn text(&self, t_start: f64, tokens: &[u8], second: bool) -> Vec<u8> {
        let mut f = self.before(t_start);
        let spaces = tokens.iter().take_while(|&&t| t == SPACE).count();
        let (spaces, word) = tokens.split_at(spaces);
        let mut out = filter_from(&mut f, t_start, spaces);
        if second && begins_word(word) {
            f = RunFilter::spaces_at_once();
        }
        out.extend(filter_from(&mut f, t_start, word));
        out
    }

    /// Bytes of the log.
    pub fn debug_buffer_bytes(&self) -> usize {
        self.after.capacity() * std::mem::size_of::<(f64, RunFilter)>()
    }
}

/// Whether `tokens` begin with one `T` that is the first letter of a word, and not the end of a run of noise that stands before a whole word: a callsign
/// or a report (any word with a digit), `CQ`, `DE` or `QRZ`.
fn begins_word(tokens: &[u8]) -> bool {
    let [TOKEN_T, rest @ ..] = tokens else {
        return false;
    };
    let word = rest.split(|&t| t == SPACE).next().unwrap_or_default();
    let word = decode(word);
    let is_whole = matches!(word.as_str(), "CQ" | "DE" | "QRZ");
    !(word.is_empty()
        || word.starts_with('T')
        || is_whole
        || word.contains(|c: char| c.is_ascii_digit()))
}

/// The same rule on a text (`<SK>` and the other prosigns are one character each); a text with
/// characters outside the alphabet is returned unchanged.
pub fn filter_text(text: &str) -> String {
    text_with(text, filter_tokens)
}

/// `text` after the filter `keep` of its tokens.
pub(crate) fn text_with(text: &str, keep: impl Fn(&[u8]) -> Vec<u8>) -> String {
    let tokens = encode_lossy(text);
    let kept = keep(&tokens);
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

    /// The log of a channel that has got `text`, a character in every 0.1 s, and what it shows.
    fn logged(text: &str) -> (RunLog, String) {
        let (mut f, mut log, mut out) = (RunFilter::spaces_at_once(), RunLog::default(), vec![]);
        for (i, &t) in encode(text).unwrap().iter().enumerate() {
            f.push(ch(t, 0.1 * i as f64), &mut out);
            log.note(0.1 * i as f64, &f);
        }
        (
            log,
            decode(&out.iter().map(|c| c.token).collect::<Vec<u8>>()),
        )
    }

    #[test]
    fn the_space_of_a_dropped_run_is_reported_when_it_was_sent() {
        for text in [
            "TTTTTTT K1ABC",
            "TT TT TT TT K",
            "TTTTTT T T T K",
            "CQ TTT TEST",
        ] {
            assert_eq!(logged(text).1, filter_text(text), "{text}");
        }
        let (mut f, mut out) = (RunFilter::spaces_at_once(), Vec::new());
        for i in 0..7 {
            f.push(ch(TOKEN_T, 0.1 * f64::from(i)), &mut out);
        }
        assert_eq!(out.len(), 5);
        f.push(ch(SPACE, 0.7), &mut out);
        assert_eq!((out.len(), out[5].token, out[5].time_s), (6, SPACE, 0.7));
        f.push(ch(SPACE, 0.8), &mut out);
        assert_eq!((out.len(), f.dropped()), (6, 3));
    }

    #[test]
    fn a_text_goes_on_with_the_run_before_it() {
        let t = |s: &str| encode(s).unwrap();
        let log = logged("ETTTTTTTTK1ABC").0;
        // the raw text and the new one from the character `from` on
        let of = |from: usize, raw: &str, ctx: &str| {
            let from_s = 0.1 * from as f64;
            [log.raw(from_s, &t(raw)), log.text(from_s, &t(ctx), true)].map(|x| decode(&x))
        };
        assert_eq!(of(0, "ETTTTTTTT", "E"), ["ETTTTT", "E"]);
        assert_eq!(of(4, "TTTTTK1ABC", "TTTTTK1ABD"), ["TTK1ABC", "TTK1ABD"]);
        assert_eq!(of(7, "TTK1ABC", "TT"), ["K1ABC", ""]);
        assert_eq!(of(10, "1ABC", "TTTTTTT"), ["1ABC", "TTTTT"]);
        // the first letter of a word is no part of the run, but the characters have dropped it
        assert_eq!(of(8, "TK1ABC", "TEST"), ["K1ABC", "TEST"]);
        assert_eq!(of(8, "T K", "T K"), [" K", " K"]);
        // ... only when the second opinion says so, and no whole word is left without it
        assert_eq!(decode(&log.text(0.8, &t("TEST"), false)), "EST");
        for word in ["K1ABC", "5NN", "599", "CQ", "DE", "QRZ"] {
            assert_eq!(of(8, "K", &format!("T{word} K"))[1], format!("{word} K"));
        }
        // after more than ten seconds it is another run
        let log = logged("TTTTTTTT").0;
        assert_eq!(decode(&log.raw(20.0, &t("TTK"))), "TTK");
        assert!(log.debug_buffer_bytes() > 0);
        assert_eq!(RunLog::default().debug_buffer_bytes(), 0);
    }

    #[test]
    fn the_log_of_the_runs_does_not_grow() {
        let (mut f, mut log) = (RunFilter::spaces_at_once(), RunLog::default());
        for i in 0..100_000 {
            let t = if i % 40_000 < 30_000 { TOKEN_T } else { 5 };
            f.push(ch(t, 0.1 * f64::from(i)), &mut Vec::new());
            log.note(0.1 * f64::from(i), &f);
            assert!(log.after.len() <= (10.0 * LOG_S) as usize + 2);
        }
        assert!(log.after.is_empty() || log.after.len() < 1900);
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
