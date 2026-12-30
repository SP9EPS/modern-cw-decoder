//! The final text of the channels (T67.16, SPEC §35 "Reszta programu"): their raw characters with the revisions put in, given out as far as the
//! second opinion has judged them, and the callsigns that are read from it. [`crate::EngineEvent::FinalText`] carries it to everything that waits for
//! the second opinion: the list of callsigns, the notes, the spots, the cards. Only an engine with a second opinion has one.

use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;
use cw_lang::revised::{kept_letters, place, stretch, WordBorders};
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
    /// The text begins with a space only because of a long silence before it.
    pub(crate) apart: bool,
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
    /// The program ends the reading here, in the middle of the last word.
    cut: bool,
    /// A space after what was given out, which may be one after that word.
    held: Option<DecodedChar>,
    /// When the last raw word began, and whether the raw text stands in a word now.
    word_from_s: f64,
    in_word: bool,
    /// The time of the last letter that was given out.
    letter_s: f64,
    /// The time of the last letter of the first raw word, whose beginning is missing (T67.69), and how far its place in the final text is.
    cut_start_s: Option<f64>,
    first: First,
    /// The words that a hole in the sound cut (T44.43), the oldest first, and whether the text stands in one.
    cuts: Vec<Cut>,
    in_cut: bool,
}

/// A raw word that a hole in the sound cut: the times of its first and last letters. The final text may have two words there: the hole cut the last one, or
/// both when the beginning is missing (`start`): where the raw word is whole again is known from the key.
struct Cut {
    from_s: f64,
    to_s: f64,
    start: bool,
    /// Its word has come in the final text.
    done: bool,
}

/// How far the text that was given out is with the first word.
#[derive(Clone, Copy, Default, PartialEq)]
enum First {
    /// No letter yet.
    #[default]
    Before,
    /// In the word, which is cut.
    Cut,
    /// It is over, or it is whole.
    Over,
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
    /// `chars` of a channel whose first raw word has no beginning, with the mark of the cut after every letter of the first word, whatever the second
    /// opinion reads there. Where that took the cut word away, the first word is a later one, which is whole.
    fn with_cut_start(&mut self, chars: Vec<DecodedChar>, upto_s: f64) -> Vec<DecodedChar> {
        let mut out = Vec::with_capacity(chars.len());
        for c in chars {
            let (letter, t) = (c.token != SPACE && !c.is_word_cut(), c.time_s);
            self.first = match self.first {
                First::Before if !letter => First::Before,
                First::Before if t <= upto_s + EPS => First::Cut,
                First::Cut if letter => First::Cut,
                _ => First::Over,
            };
            out.push(c);
            if self.first == First::Cut {
                out.push(DecodedChar::word_cut(t));
            }
        }
        out
    }

    /// `chars` of a channel with the mark of the cut after the letters of a word that a hole in the sound cut, from one of them on up to its space: who
    /// collects words drops the whole word at a mark. The text is judged up to `t`.
    fn with_holes(&mut self, chars: Vec<DecodedChar>, t: f64) -> Vec<DecodedChar> {
        let letter = |c: &DecodedChar| c.token != SPACE && !c.is_word_cut();
        let mut begins = Vec::new();
        for cut in self.cuts.iter_mut().filter(|c| !c.done) {
            let of_it = |c: &DecodedChar| {
                letter(c) && cut.from_s <= c.time_s + EPS && c.time_s <= cut.to_s + EPS
            };
            if cut.start {
                // (the second opinion may read the rest of a letter as a word of its own: what begins in the cut word is cut)
                begins.extend((0..chars.len()).filter(|&i| of_it(&chars[i])));
                continue;
            }
            let Some(at) = chars.iter().rposition(of_it) else {
                continue;
            };
            // (the rest of the raw word is not judged yet: when this word is over, it is not the last one)
            let later = cut.to_s > t + EPS && chars[at..].iter().any(|c| c.token == SPACE);
            if !later {
                cut.done = cut.to_s <= t + EPS;
                begins.push(at);
            }
        }
        let mut out = Vec::with_capacity(chars.len() + 1);
        for (i, c) in chars.into_iter().enumerate() {
            let mark = letter(&c).then_some(c.time_s);
            self.in_cut = (self.in_cut || begins.contains(&i)) && c.token != SPACE;
            out.push(c);
            out.extend(mark.filter(|_| self.in_cut).map(DecodedChar::word_cut));
        }
        self.cuts.retain(|cut| cut.to_s > t);
        out
    }

    /// `chars` of a channel that the program closes in the middle of a word, up to `t`. A space at their end may be one after that word: it waits for a
    /// letter. When the channel `closes`, it is left out and the mark of the cut stands in its place: the letters stay, the word is none. Where the
    /// second opinion took the cut word away, the word before it is whole and gets its space.
    fn with_cut_word(&mut self, chars: Vec<DecodedChar>, t: f64, closes: bool) -> Vec<DecodedChar> {
        let mut out = Vec::with_capacity(chars.len() + 1);
        for c in chars {
            if c.token != SPACE {
                self.letter_s = c.time_s;
                out.extend(self.held.take());
                out.push(c);
            } else if let Some(space) = self.held.replace(c) {
                out.push(space);
            }
        }
        if closes && self.letter_s + EPS >= self.word_from_s {
            out.push(DecodedChar::word_cut(t));
        } else if closes {
            out.extend(self.held.take());
        }
        out
    }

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
            let mut letters = &raw[at];
            if let Some(c) = letters.first().filter(|c| c.token == SPACE && !spaced) {
                self.end.push(c.clone(), &mut out);
                letters = &letters[1..];
            }
            let letter = |tokens: &[u8]| tokens.iter().any(|&t| t != SPACE);
            if letter(&r.raw_tokens) && !letter(&r.ctx_tokens) {
                self.end.borders.gone();
                self.end.gone_s = r.t_start;
            }
            // only spaces are added: the letters are the raw ones, with all that is known of them
            let kept = kept_letters(&r.raw_tokens, &r.ctx_tokens);
            let kept = kept.filter(|_| !r.second && letters.len() == r.raw_tokens.len());
            for (k, p) in kept.iter().flatten().zip(&own) {
                let c = k.map(|i| letters[i].clone());
                let c = c.unwrap_or_else(|| DecodedChar::new(SPACE, p.time_s, 1.0));
                self.end.push(c, &mut out);
            }
            if kept.is_some() {
                continue;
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
        let c = self.channel(channel);
        let letter = ch.token != SPACE;
        if letter && !c.in_word {
            c.word_from_s = ch.time_s;
        }
        c.in_word = letter;
        c.raw.push(ch.clone());
    }

    /// A revision of a channel; it takes the place of its raw text when that is judged. The space of a long silence is none here (T67.23): a
    /// word ends in this text where it ended without that rule, so lists, cards, spots and alarms stay the same.
    pub(crate) fn revision(&mut self, channel: u32, r: Revised<'_>) {
        let ctx_tokens = match r.ctx_tokens.split_first() {
            Some((&SPACE, text)) if r.apart => text,
            _ => r.ctx_tokens,
        };
        if r.apart && !r.second && ctx_tokens == r.raw_tokens {
            return;
        }
        self.channel(channel).revs.push(Waiting {
            t_start: r.t_start,
            t_end: r.t_end,
            raw_tokens: r.raw_tokens.to_vec(),
            ctx_tokens: ctx_tokens.to_vec(),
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
        let mut chars = c.give(t, ends);
        if c.cut {
            chars = c.with_cut_word(chars, t, closes);
        }
        if let Some(upto_s) = c.cut_start_s.filter(|_| c.first != First::Over) {
            chars = c.with_cut_start(chars, upto_s);
        }
        if c.in_cut || !c.cuts.is_empty() {
            chars = c.with_holes(chars, t);
        }
        let mut calls: Vec<CallCandidate> = Vec::new();
        for ch in &chars {
            calls.extend(self.tracker.push(channel, freq_hz, ch));
        }
        if closes {
            calls.extend(self.tracker.end_channel(channel));
        }
        (t, chars, calls)
    }

    /// The last word of `channel` was cut in the middle ([`crate::EngineEvent::WordCut`]); told before the last texts of the channel are judged.
    pub(crate) fn cut(&mut self, channel: u32) {
        self.channel(channel).cut = true;
    }

    /// The newest raw word of `channel` was cut by a hole in the sound ([`crate::Engine::sound_hole`]); its letters are known up to `time_s`.
    /// `start`: its beginning is missing.
    pub(crate) fn cut_here(&mut self, channel: u32, time_s: f64, start: bool) {
        let c = self.channel(channel);
        let from_s = match c.in_word {
            true => c.word_from_s.min(time_s),
            false => time_s,
        };
        match c.cuts.last_mut() {
            Some(last) if last.start == start && from_s <= last.to_s + EPS => {
                last.to_s = last.to_s.max(time_s);
            }
            _ => c.cuts.push(Cut {
                from_s,
                to_s: time_s,
                start,
                done: false,
            }),
        }
    }

    /// The first word of `channel` has no beginning ([`crate::EngineEvent::WordCut`] with `start`); its letters are known up to `time_s`.
    pub(crate) fn cut_start(&mut self, channel: u32, time_s: f64) {
        self.channel(channel).cut_start_s = Some(time_s);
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
            apart: false,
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

    /// The text up to `at` with `|` where a word is cut, and the callsigns.
    fn marked(f: &mut FinalTexts, at: f64) -> (String, Vec<String>) {
        let (_, chars, calls) = f.judged(0, 600.0, (at, &[]), false);
        let sign = |c: &DecodedChar| match c.is_word_cut() {
            true => "|".to_string(),
            false => decode(&[c.token]),
        };
        let calls = calls.into_iter().map(|c| c.text).collect();
        (chars.iter().map(sign).collect(), calls)
    }

    /// T44.43: the raw text has a whole callsign glued to a cut one; the second opinion parts them.
    #[test]
    fn a_word_cut_by_a_hole_is_marked_and_the_whole_one_beside_it_counts() {
        // the end is missing: the last word of the raw one
        let mut f = texts(&typed("SP9ABCDL1A", 1.0), &[]);
        f.cut_here(0, 1.9, false);
        add(&mut f, &(1.0, 1.9, "SP9ABCDL1A", "SP9ABC DL1A", true));
        f.raw(0, &DecodedChar::new(SPACE, 5.0, 1.0));
        f.raw(0, &typed("K", 5.1)[0]);
        let (text, calls) = marked(&mut f, 5.2);
        assert!(
            text.starts_with("SP9ABC D") && text.ends_with("A| K"),
            "{text}"
        );
        assert_eq!(calls, ["SP9ABC"]);
        // the beginning is missing: the first one
        let mut f = texts(&typed("1ABCSP9ABC", 1.0), &[]);
        f.cut_here(0, 1.0, true);
        f.cut_here(0, 1.3, true);
        add(&mut f, &(1.0, 1.9, "1ABCSP9ABC", "1ABC SP9ABC", true));
        f.raw(0, &DecodedChar::new(SPACE, 2.0, 1.0));
        let (text, calls) = marked(&mut f, 2.1);
        assert_eq!(text, "1|A|B|C| SP9ABC ");
        assert_eq!(calls, ["SP9ABC"]);
        // the rest of a letter is a word of its own in the final text
        let mut f = texts(&typed("GA2XBA", 1.0), &[]);
        f.cut_here(0, 1.0, true);
        f.cut_here(0, 1.5, true);
        add(&mut f, &(1.0, 1.5, "GA2XBA", "M A2XBA", true));
        f.raw(0, &DecodedChar::new(SPACE, 1.6, 1.0));
        let (text, calls) = marked(&mut f, 1.7);
        assert_eq!(
            (text.as_str(), calls),
            ("M| A|2|X|B|A| ", Vec::<String>::new())
        );
        // the text comes in parts, one of them ends in the middle of the cut word
        let mut f = texts(&typed("DL1ABC", 1.0), &[]);
        f.cut_here(0, 1.5, false);
        f.raw(0, &DecodedChar::new(SPACE, 1.6, 1.0));
        f.raw(0, &typed("K", 1.7)[0]);
        assert_eq!(marked(&mut f, 1.2).0, "DL1|");
        assert_eq!(marked(&mut f, 1.9), ("A|B|C| K".to_string(), vec![]));
        assert!(f.channels[&0].cuts.is_empty());
    }

    /// T67.23: the space of a long silence never comes into the final text, not even where no word has ended (a noise keeps the key busy), with
    /// letters that a second reading has judged and with those of the network; the space between two glued words does.
    #[test]
    fn the_space_of_a_long_silence_does_not_come_into_the_final_text() {
        let mut chars = typed("SP9XY", 1.0);
        chars.extend(typed("Z5NN", 3.6));
        for c in &mut chars {
            (c.confidence, c.alt_token, c.alt_prob) = (0.6, 9, 0.3);
        }
        let raw = t("Z5NN");
        let read = |new: &str, second: bool, apart: bool| {
            let mut f = texts(&chars, &[]);
            let ctx = match apart {
                true => [vec![SPACE], t(new)].concat(),
                false => t(new),
            };
            let r = Revised {
                t_start: 3.6,
                t_end: 3.9,
                raw_tokens: &raw,
                ctx_tokens: &ctx,
                second,
                apart,
            };
            f.revision(0, r);
            // no transmission has ended between them
            f.judged(0, 600.0, (5.6, &[5.6]), false)
        };
        let without = texts(&chars, &[]).judged(0, 600.0, (5.6, &[5.6]), false);
        assert_eq!(text(&without.1), "SP9XYZ5NN ");
        assert_eq!(read("Z5NN", false, true), without);
        for (new, second) in [("Z5NN", true), ("Z 5NN", false), ("K5NN", true)] {
            assert_eq!(read(new, second, true), read(new, second, false), "{new}");
        }
        // the space of another rule is one of the text
        let mut f = texts(&chars, &[]);
        let ctx = [vec![SPACE], t("Z5NN")].concat();
        let r = Revised {
            t_start: 3.6,
            t_end: 3.9,
            raw_tokens: &raw,
            ctx_tokens: &ctx,
            second: false,
            apart: false,
        };
        f.revision(0, r);
        let glued = f.judged(0, 600.0, (5.6, &[5.6]), false);
        assert_eq!(text(&glued.1), "SP9XY Z5NN ");
        // ... and its letters keep all that is known of them, as those of a text with an added space inside
        let letters = |c: &[DecodedChar]| {
            let letter = |c: &&DecodedChar| c.token != SPACE;
            c.iter().filter(letter).cloned().collect::<Vec<_>>()
        };
        assert_eq!(letters(&glued.1), letters(&without.1));
        let inside = read("Z 5NN", false, false);
        assert_eq!(text(&inside.1), "SP9XYZ 5NN ");
        assert_eq!(letters(&inside.1), letters(&without.1));
        assert!(letters(&read("Z 5NN", true, false).1) != letters(&without.1));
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
    fn spaces_beside_a_break_leave_every_letter_its_confidence() {
        let revs = [(1.0, 1.6, "FUN=TNX", "FUN = TNX", false)];
        let out = over(&mut texts(&typed("FUN=TNX", 1.0), &revs), 3.2);
        assert_eq!(text(&out), "FUN = TNX ");
        let mut letters = out.iter().filter(|c| c.token != SPACE);
        assert!(
            letters.all(|c| (c.confidence - 0.6).abs() < 1e-6),
            "{out:?}"
        );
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

    /// T67.50 nr 3: the program cut the word `E` after a whole callsign. The mark stands after a cut word that the second opinion left; when it took that
    /// word away, the callsign before it is whole.
    #[test]
    fn the_cut_takes_no_whole_callsign_when_the_cut_word_is_gone() {
        let calls = |raw: &str, new: Option<&str>| {
            let revs: Vec<_> = new.map(|n| (5.0, 7.0, raw, n, true)).into_iter().collect();
            let mut f = texts(&typed(raw, 5.0), &revs);
            f.cut(0);
            let calls = f.judged(0, 600.0, (8.0, &[]), true).2;
            calls.into_iter().map(|c| c.text).collect::<Vec<_>>()
        };
        for new in [
            None,
            Some("DE SP9ABC"),
            Some("DE SP9ABC "),
            Some("DE SP9ABC T"),
        ] {
            assert_eq!(calls("DE SP9ABC E", new), ["SP9ABC"], "{new:?}");
        }
        for new in [None, Some("DE SP9AB"), Some("DE SP9AD")] {
            assert!(calls("DE SP9AB", new).is_empty(), "{new:?}");
        }
    }

    /// T67.69: the first word has no beginning. The mark follows every letter of it, whatever the second opinion reads there; the words after it are whole.
    #[test]
    fn the_first_word_without_its_beginning_names_nobody_whatever_the_second_opinion_reads() {
        let read = |new: Option<&str>| {
            let raw = "L1ABC DL1XYZ K";
            let revs: Vec<_> = new.map(|n| (5.0, 7.0, raw, n, true)).into_iter().collect();
            let mut f = texts(&typed(raw, 5.0), &revs);
            f.cut_start(0, 5.4);
            let (_, chars, calls) = f.judged(0, 600.0, (8.0, &[]), true);
            let marks = chars.iter().filter(|c| c.is_word_cut()).count();
            (marks, calls.into_iter().map(|c| c.text).collect::<Vec<_>>())
        };
        for new in [None, Some("L1ABC DL1XYZ K"), Some("K1ABC DL1XYZ K")] {
            assert_eq!(read(new), (5, vec!["DL1XYZ".to_string()]), "{new:?}");
        }
        assert_eq!(read(Some("HL1ABC DL1XYZ K")).1, ["DL1XYZ"]);
        // the text comes in parts, the first of them in the middle of the word
        let mut f = texts(&typed("L1ABC DL1XYZ K", 5.0), &[]);
        f.cut_start(0, 5.4);
        let mut calls = f.judged(0, 600.0, (5.25, &[]), false).2;
        calls.extend(f.judged(0, 600.0, (8.0, &[]), true).2);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].text, "DL1XYZ");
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
