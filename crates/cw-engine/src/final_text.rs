//! The final text of the channels (T67.16, SPEC §35 "Reszta programu"): their raw characters with the revisions put in, given out as far as the
//! second opinion has judged them, and the callsigns that are read from it. [`crate::EngineEvent::FinalText`] carries it to everything that waits for
//! the second opinion: the list of callsigns, the notes, the spots, the cards. Only an engine with a second opinion has one.

use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;
use cw_lang::revised::{place, stretch, WordBorders};
use cw_lang::{CallBook, CallCandidate, CallTracker, TrackerConfig};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Slack of the time up to which a text is judged against the times of its characters, seconds.
const EPS: f64 = 1e-9;

/// A revision that waits until its text is judged ([`FinalTexts::revision`]).
pub(crate) struct Revised<'a> {
    /// Stream time of the first frame of the transmission.
    pub(crate) t_start: f64,
    /// Stream time of its last frame.
    pub(crate) t_end: f64,
    /// Tokens of the raw text.
    pub(crate) raw_tokens: &'a [u8],
    /// Tokens of the text that takes its place.
    pub(crate) ctx_tokens: &'a [u8],
    /// The text is the second opinion's: every character of it is certain.
    pub(crate) second: bool,
}

/// The owned form of [`Revised`].
struct Waiting {
    t_start: f64,
    t_end: f64,
    raw_tokens: Vec<u8>,
    ctx_tokens: Vec<u8>,
    second: bool,
}

/// One channel: what it has heard and what is not judged yet, and the end of the text that was given out.
#[derive(Default)]
struct ChannelText {
    raw: Vec<DecodedChar>,
    revs: Vec<Waiting>,
    end: End,
    /// The time up to which the text was given out (the stream begins at 0).
    given_s: f64,
}

/// The end of the text of a channel.
struct End {
    /// It ends with a space, or nothing was given out yet: no other space follows.
    spaced: bool,
    /// The time of the last character.
    last_s: f64,
    /// The ends of words that the text has not reached yet, the oldest first.
    words: Vec<f64>,
    borders: WordBorders,
    /// When the last text that a revision took away was sent.
    gone_s: f64,
}

impl Default for End {
    fn default() -> Self {
        End {
            spaced: true,
            last_s: f64::NEG_INFINITY,
            words: Vec::new(),
            borders: WordBorders::default(),
            gone_s: 0.0,
        }
    }
}

impl End {
    /// The next character of the text goes to `out`, after the space that is missing before it. Two spaces are one, and the time never goes back.
    fn push(&mut self, ch: DecodedChar, out: &mut Vec<DecodedChar>) {
        self.word_ends(ch.time_s, out);
        let space = ch.token == SPACE;
        if self.borders.missing_before(space) {
            out.push(DecodedChar::new(SPACE, self.gone_s.max(self.last_s), 1.0));
        }
        if space && self.spaced {
            return;
        }
        self.spaced = space;
        self.last_s = self.last_s.max(ch.time_s);
        out.push(DecodedChar {
            time_s: self.last_s,
            ..ch
        });
    }

    /// The text goes on at `t`, or is judged up to there: a word that ended before gets its space.
    fn word_ends(&mut self, t: f64, out: &mut Vec<DecodedChar>) {
        let n = self.words.partition_point(|&end| end <= t + EPS);
        if n > 0 {
            self.words.drain(..n);
            self.push(DecodedChar::new(SPACE, self.last_s, 1.0), out);
        }
    }
}

impl ChannelText {
    /// The text up to `t`; words end at `ends`.
    fn give(&mut self, t: f64, ends: &[f64]) -> Vec<DecodedChar> {
        self.end.words.extend(ends);
        let n = self.raw.partition_point(|c| c.time_s <= t + EPS);
        let raw: Vec<DecodedChar> = self.raw.drain(..n).collect();
        let (mut revs, later) = std::mem::take(&mut self.revs)
            .into_iter()
            .partition::<Vec<_>, _>(|r| r.t_end <= t + EPS);
        self.revs = later;
        revs.sort_by(|a, b| a.t_start.total_cmp(&b.t_start));
        let mut out = Vec::with_capacity(raw.len() + 1);
        let mut from = 0; // the first raw character that is not given out yet
        for r in &revs {
            let at = stretch(&raw, r.t_start, r.t_end);
            let own = place(&raw, r.t_start, r.t_end, &r.raw_tokens, &r.ctx_tokens);
            // without its raw text a revision does not count
            let Some(own) = own.filter(|_| at.start >= from) else {
                continue;
            };
            for c in &raw[from..at.start] {
                self.end.push(c.clone(), &mut out);
            }
            from = at.end;
            // the space of a long pause has the time of the letter after it, but is no part of the revised text
            let spaced = r.raw_tokens.first() == Some(&SPACE);
            if let Some(c) = raw[at].first().filter(|c| c.token == SPACE && !spaced) {
                self.end.push(c.clone(), &mut out);
            }
            let letter = |tokens: &[u8]| tokens.iter().any(|&t| t != SPACE);
            if letter(&r.raw_tokens) && !letter(&r.ctx_tokens) {
                self.end.borders.gone();
                self.end.gone_s = r.t_start;
            }
            for (&token, p) in r.ctx_tokens.iter().zip(&own) {
                let confidence = p.confidence.filter(|_| !r.second).unwrap_or(1.0);
                self.end
                    .push(DecodedChar::new(token, p.time_s, confidence), &mut out);
            }
        }
        for c in &raw[from..] {
            self.end.push(c.clone(), &mut out);
        }
        self.end.word_ends(t, &mut out);
        out
    }
}

/// The channels of an engine with a second opinion, and the callsigns of their final text.
pub(crate) struct FinalTexts {
    channels: BTreeMap<u32, ChannelText>,
    tracker: CallTracker,
}

impl FinalTexts {
    /// No channel yet; `book` gives the candidates their marks, as for the raw text.
    pub(crate) fn new(book: Option<Arc<CallBook>>) -> Self {
        FinalTexts {
            channels: BTreeMap::new(),
            tracker: CallTracker::new(TrackerConfig::default(), book),
        }
    }

    /// A raw character of a channel.
    pub(crate) fn raw(&mut self, channel: u32, ch: &DecodedChar) {
        self.channel(channel).raw.push(ch.clone());
    }

    /// A revision of a channel; it takes the place of its raw text when that is judged.
    pub(crate) fn revision(&mut self, channel: u32, r: Revised<'_>) {
        self.channel(channel).revs.push(Waiting {
            t_start: r.t_start,
            t_end: r.t_end,
            raw_tokens: r.raw_tokens.to_vec(),
            ctx_tokens: r.ctx_tokens.to_vec(),
            second: r.second,
        });
    }

    fn channel(&mut self, channel: u32) -> &mut ChannelText {
        self.channels.entry(channel).or_default()
    }

    /// The text of `channel`, tuned to `freq_hz`, is judged up to `t`, or to its end when it `closes`; `ends`: the transmissions that ended there, a word with
    /// each of them (not told before, the oldest first). Returns the time up to which it is given out now (it never goes back), the characters since the
    /// last call, and the candidates of the callsigns in them.
    pub(crate) fn judged(
        &mut self,
        channel: u32,
        freq_hz: f64,
        (t, ends): (f64, &[f64]),
        closes: bool,
    ) -> (f64, Vec<DecodedChar>, Vec<CallCandidate>) {
        let c = self.channels.entry(channel).or_default();
        let mut t = t.max(c.given_s);
        if closes {
            // the last frames of the network lie beyond the end of the stream
            let ends = c.raw.iter().map(|c| c.time_s);
            t = ends.chain(c.revs.iter().map(|r| r.t_end)).fold(t, f64::max);
        }
        c.given_s = t;
        let chars = c.give(t, ends);
        let mut calls: Vec<CallCandidate> = Vec::new();
        for ch in &chars {
            calls.extend(self.tracker.push(channel, freq_hz, ch));
        }
        if closes {
            calls.extend(self.tracker.end_channel(channel));
        }
        (t, chars, calls)
    }

    /// The channel is closed: what is left of it (a channel that was silenced) goes with it.
    pub(crate) fn closed(&mut self, channel: u32) {
        self.channels.remove(&channel);
        let _ = self.tracker.end_channel(channel);
    }

    /// The dial of the radio moved the tones by `delta_hz`, read at `at_s` ([`CallTracker::note_turn`]).
    pub(crate) fn note_turn(&mut self, delta_hz: f64, at_s: f64) {
        self.tracker.note_turn(delta_hz, at_s);
    }

    /// Bytes reserved by what waits (for memory-bound tests).
    pub(crate) fn buffer_bytes(&self) -> usize {
        use std::mem::size_of;
        let tokens = |r: &Waiting| r.raw_tokens.capacity() + r.ctx_tokens.capacity();
        self.channels
            .values()
            .map(|c| {
                c.raw.capacity() * size_of::<DecodedChar>()
                    + c.revs.capacity() * size_of::<Waiting>()
                    + c.revs.iter().map(tokens).sum::<usize>()
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::{decode, encode};

    fn t(s: &str) -> Vec<u8> {
        encode(s).unwrap()
    }

    /// The characters of `text` from `t0` on, 0.1 s apart, the confidence 0.6.
    fn typed(text: &str, t0: f64) -> Vec<DecodedChar> {
        let of = |(i, &k): (usize, &u8)| DecodedChar {
            alt_token: 5,
            alt_prob: 0.3,
            ..DecodedChar::new(k, t0 + 0.1 * i as f64, 0.6)
        };
        t(text).iter().enumerate().map(of).collect()
    }

    /// The channel 0 with these characters and revisions (`from`, `to`, raw text, new text, second opinion).
    fn texts(chars: &[DecodedChar], revs: &[(f64, f64, &str, &str, bool)]) -> FinalTexts {
        let mut f = FinalTexts::new(None);
        for c in chars {
            f.raw(0, c);
        }
        for r in revs {
            add(&mut f, r);
        }
        f
    }

    fn add(f: &mut FinalTexts, (from, to, raw, new, second): &(f64, f64, &str, &str, bool)) {
        let (raw, new) = (t(raw), t(new));
        let r = Revised {
            t_start: *from,
            t_end: *to,
            raw_tokens: &raw,
            ctx_tokens: &new,
            second: *second,
        };
        f.revision(0, r);
    }

    fn text(chars: &[DecodedChar]) -> String {
        decode(&chars.iter().map(|c| c.token).collect::<Vec<_>>())
    }

    /// The text of the channel up to `at`, which does not close; no word ends.
    fn up_to(f: &mut FinalTexts, at: f64) -> Vec<DecodedChar> {
        f.judged(0, 600.0, (at, &[]), false).1
    }

    /// The same up to the end of a transmission, which ends a word too.
    fn over(f: &mut FinalTexts, at: f64) -> Vec<DecodedChar> {
        f.judged(0, 600.0, (at, &[at]), false).1
    }

    #[test]
    fn the_final_text_is_the_raw_one_with_the_revisions_in_it() {
        let mut chars = typed("CQ TEST", 1.0);
        chars.extend(typed("SP9ABB", 5.0));
        chars.extend(typed("TU", 9.0));
        // the later revision came first; each has its place
        let revs = [
            (5.0, 5.5, "SP9ABB", "SP9ABC", true),
            (1.0, 1.6, "CQ TEST", "CQ TEXT", false),
        ];
        let mut f = texts(&chars, &revs);
        assert!(up_to(&mut f, 0.5).is_empty(), "nothing is judged yet");
        let first = over(&mut f, 3.2);
        assert_eq!(text(&first), "CQ TEXT ");
        // what the context left has the confidence of the raw character, what it changed is certain; a revised character has no second reading
        let conf = [0.6, 0.6, 0.6, 0.6, 0.6, 1.0, 0.6, 1.0];
        let near = |(c, p): (&DecodedChar, f32)| (c.confidence - p).abs() < 1e-6;
        assert!(first.iter().zip(conf).all(near), "{first:?}");
        assert!(first
            .iter()
            .all(|c| c.alt_token == cw_core::token::BLANK && c.alt_prob == 0.0));
        let second = over(&mut f, 7.0);
        assert_eq!(text(&second), "SP9ABC ");
        assert!(second.iter().all(|c| c.confidence > 0.999));
        let times: Vec<f64> = second.iter().map(|c| c.time_s).collect();
        for (a, b) in times.iter().zip([5.0, 5.1, 5.2, 5.3, 5.4, 5.5, 5.5]) {
            assert!((a - b).abs() < 1e-9, "{times:?}");
        }
        // a character that no revision covers goes through as it is
        let rest = up_to(&mut f, 9.5);
        assert_eq!(rest, typed("TU", 9.0));
        assert!(f.channels[&0].raw.is_empty() && f.channels[&0].revs.is_empty());
    }

    #[test]
    fn a_transmission_that_is_over_ends_its_word_and_a_cut_inside_of_one_does_not() {
        // the first text ends at 1.1 s; the raw text has the space of a long pause with the time of the next letter
        let mut chars = typed("AB", 1.0);
        chars.push(DecodedChar::new(SPACE, 6.0, 1.0));
        chars.extend(typed("CD", 6.0));
        chars.extend(typed("EF", 6.7));
        let mut f = texts(&chars, &[(6.0, 6.5, "CD", "CK", true)]);
        assert_eq!(text(&over(&mut f, 2.6)), "AB ");
        // one space between them, not two; and none where a long transmission was cut
        assert_eq!(text(&up_to(&mut f, 6.6)), "CK");
        assert_eq!(text(&up_to(&mut f, 8.0)), "EF");
        // the silence went on: the space comes with the time that says so, once
        assert_eq!(text(&over(&mut f, 8.3)), " ");
        assert!(over(&mut f, 12.0).is_empty());
        // without the end of a transmission before it the space of the pause stays
        let mut f = texts(&chars, &[(6.0, 6.5, "CD", "CK", true)]);
        assert_eq!(text(&up_to(&mut f, 1.9)), "AB");
        assert_eq!(text(&up_to(&mut f, 6.6)), " CK");
    }

    #[test]
    fn a_word_ends_where_the_decoder_says_so_and_not_with_every_transmission() {
        // a slow station: the `0` takes longer than the silence that ends a transmission
        let mut chars = typed("DE DL", 1.0);
        chars.extend(typed("0ABC", 3.1));
        chars.extend(typed("K", 5.2));
        let mut f = texts(&chars, &[]);
        assert_eq!(text(&up_to(&mut f, 2.9)), "DE DL");
        assert_eq!(text(&over(&mut f, 4.9)), "0ABC ");
        // more than one transmission at once: each border has its place, the same as one by one
        let mut f = texts(&chars, &[(3.1, 3.4, "0ABC", "0ABD", true)]);
        let (_, all, calls) = f.judged(0, 600.0, (6.7, &[4.9, 6.7]), false);
        assert_eq!(text(&all), "DE DL0ABD K ");
        assert_eq!(calls[0].text, "DL0ABD");
        let at: Vec<f64> = all[9..].iter().map(|c| c.time_s).collect();
        for (a, b) in at.iter().zip([3.4, 5.2, 5.2]) {
            assert!(
                (a - b).abs() < 1e-9,
                "a space has the time of the letter before it: {at:?}"
            );
        }
        // an end that is not reached yet waits for its text
        let mut f = texts(&chars, &[]);
        let _ = f.judged(0, 600.0, (2.9, &[4.9]), false);
        assert_eq!(text(&up_to(&mut f, 5.3)), "0ABC K");
    }

    #[test]
    fn a_text_that_nobody_sent_is_gone_and_leaves_a_word_border() {
        let mut chars = typed("AB", 1.0);
        chars.extend(typed("E", 1.6));
        chars.extend(typed("K", 2.0));
        let mut f = texts(&chars, &[(1.6, 1.6, "E", "", true)]);
        let all = up_to(&mut f, 2.1);
        assert_eq!(text(&all), "AB K");
        assert!((all[2].time_s - 1.6).abs() < 1e-9);
        // the ends of the transmissions around it make no second one
        let mut f = texts(&chars, &[(1.6, 1.6, "E", "", true)]);
        let (_, all, _) = f.judged(0, 600.0, (2.1, &[1.5, 1.9]), false);
        assert_eq!(text(&all), "AB K");
        // at the end of a text it is just gone
        let mut f = texts(&typed("E", 1.0), &[(1.0, 1.0, "E", "", true)]);
        assert!(over(&mut f, 3.0).is_empty());
    }

    #[test]
    fn a_revision_without_its_raw_text_does_not_count() {
        let chars = typed("SP9ABB", 5.0);
        let mut f = texts(&chars, &[(5.0, 5.5, "SP9ABD", "SP9ABC", true)]);
        assert_eq!(up_to(&mut f, 5.6), chars);
        // it comes too late (the text is given out already): nothing happens
        add(&mut f, &(5.0, 5.5, "SP9ABB", "SP9ABC", true));
        assert!(up_to(&mut f, 6.0).is_empty());
    }

    #[test]
    fn the_callsigns_are_those_of_the_final_text() {
        let mut chars = typed("DE SP9ABB", 1.0);
        chars.extend(typed("SP9ABC", 5.0));
        let book = CallBook::from_calls(["SP9ABC".to_string()]);
        let mut f = FinalTexts::new(Some(Arc::new(book)));
        for c in &chars {
            f.raw(0, c);
        }
        add(&mut f, &(1.0, 1.8, "DE SP9ABB", "DE SP9ABC", true));
        let (_, _, calls) = f.judged(0, 600.0, (3.4, &[3.4]), false);
        assert_eq!(calls.len(), 1);
        assert_eq!((calls[0].text.as_str(), calls[0].seen), ("SP9ABC", 1));
        assert_eq!(calls[0].status, cw_lang::CallStatus::Exact);
        assert!(calls[0].min_conf > 0.99 && (calls[0].t_last - 1.8).abs() < 1e-9);
        // the second one is the same callsign, and the end of the channel ends its word
        let (at, chars, again) = f.judged(0, 601.0, (5.2, &[]), true);
        assert_eq!(text(&chars), "SP9ABC");
        assert!((at - 5.5).abs() < 1e-9, "all of it, {at}");
        assert_eq!((again[0].id, again[0].seen), (calls[0].id, 2));
        f.closed(0);
        assert!(f.channels.is_empty());
    }

    #[test]
    fn the_time_never_goes_back_and_a_silenced_channel_leaves_nothing_behind() {
        let mut f = texts(&typed("SP9ABC", 5.0), &[]);
        for t in [5.2, 4.0] {
            let (at, _, _) = f.judged(0, 600.0, (t, &[]), false);
            assert!((at - 5.2).abs() < 1e-9, "{at}");
        }
        assert!(f.buffer_bytes() > 0);
        // its last characters were never judged: they and the open word go
        f.closed(0);
        assert_eq!(f.buffer_bytes(), 0);
        f.raw(0, &DecodedChar::new(SPACE, 9.0, 1.0));
        assert!(f.judged(0, 600.0, (20.0, &[]), true).2.is_empty());
    }

    #[test]
    fn what_was_heard_while_the_dial_was_turned_fast_names_nobody() {
        let heard = |turn: bool| {
            let mut f = texts(&typed("SP9ABC", 5.0), &[]);
            if turn {
                f.note_turn(2.0 * cw_lang::turns::FAST_TURN_HZ, 5.3);
            }
            f.judged(0, 600.0, (8.0, &[8.0]), false).2.len()
        };
        assert_eq!((heard(false), heard(true)), (1, 0));
    }
}
