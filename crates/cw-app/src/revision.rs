//! Revised transmissions (T8.5): which characters the context changed, and what to show.
//!
//! The raw characters are never thrown away: a revision is stored next to them and applied only
//! when the text is drawn, so switching the context display off (of CW and of RTTY, `CwApp::revised_shown`) shows the raw text again.

use cw_core::decoder::DecodedChar;
use cw_core::token::{decode, token_str, SPACE};
use cw_lang::revised::{kept_letters, match_map, place, stretch, WordBorders};
use std::ops::Range;

/// A revision as reported by the engine, with its raw version for the tooltip.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppliedRevision {
    /// Stream time of the first frame of the transmission.
    pub t_start: f64,
    /// Stream time of its last frame.
    pub t_end: f64,
    /// Greedy text.
    pub raw: String,
    /// Other hypotheses.
    pub alternatives: Vec<String>,
    /// Tokens of the greedy text.
    pub raw_tokens: Vec<u8>,
    /// Tokens of the revised text.
    pub ctx_tokens: Vec<u8>,
    /// The text is the second opinion's (T67.7): another decoder read the transmission from its sound. Every character of it is
    /// certain, also one that it did not change; it may be empty (nobody sent what the network wrote).
    pub second: bool,
    /// What the raw characters say of each of `ctx_tokens`; made by [`AppliedRevision::place`].
    pub own: Vec<OwnChar>,
    /// A second opinion: for each of `ctx_tokens` that is underlined the raw words that stood there, for its tooltip ([`second_marks`]);
    /// made by [`AppliedRevision::place`].
    pub was: Vec<Option<String>>,
}

/// What is known of a character of a revised text from the raw characters it stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OwnChar {
    /// Stream time: that of the raw character it is or takes the place of, that of the character before it when it was added.
    pub time_s: f64,
    /// Confidence: the raw character's, 1.0 for one that was changed or added, and for every one of a second opinion.
    pub confidence: f32,
    /// It is underlined: the revision changed or added it; a second opinion also underlines the letters beside one that is gone ([`second_marks`]).
    pub changed: bool,
}

/// Whether there is a letter among the tokens (anything but a space).
fn has_letter(tokens: &[u8]) -> bool {
    tokens.iter().any(|&t| t != SPACE)
}

/// Whether a letter is left in the text to draw ([`display_chars_timed`]): revisions may have taken all of it away (T67.7).
pub fn shows_a_letter(chars: &[DecodedChar], revs: &[AppliedRevision], revised: bool) -> bool {
    let revs = if revised { revs } else { &[] };
    if revs.iter().any(|r| has_letter(&r.ctx_tokens)) {
        return true;
    }
    let mut hidden = vec![false; chars.len()];
    for r in revs {
        hidden[r.covers(chars)].fill(true);
    }
    let mut left = chars.iter().zip(&hidden);
    left.any(|(c, hidden)| !hidden && c.token != SPACE)
}

/// How each token of the text `ctx` of a second opinion is drawn (T67.7): `None` as it is, else underlined, with the range of the `raw` tokens that its
/// tooltip tells: the whole words, without spaces at their ends, that stood where its word stands (an empty range when nothing stood there).
/// Underlined are the letters that were changed or added; where letters are gone and none came in their place, the nearest letter on each
/// side. A space never is, so a word that was only divided or joined has no mark. The page has the same rule (`secondMarks` of
/// `web/transcript.js`), checked against the same vectors (`testdata/ui/second-marks.json`).
pub fn second_marks(raw: &[u8], ctx: &[u8]) -> Vec<Option<Range<usize>>> {
    let map = match_map(raw, ctx);
    // the raw tokens between the kept ones on both sides of the word that has the token `at` of `ctx`
    let word = |at: usize| -> Range<usize> {
        let from = ctx[..at].iter().rposition(|&t| t == SPACE);
        let to = ctx[at..].iter().position(|&t| t == SPACE);
        let mut before = map[..from.map_or(0, |i| i + 1)].iter().rev().flatten();
        let mut after = map[to.map_or(ctx.len(), |i| at + i)..].iter().flatten();
        before.next().map_or(0, |i| i + 1)..after.next().map_or(raw.len(), |&i| i)
    };
    let mut out: Vec<Option<Range<usize>>> = vec![None; ctx.len()];
    let mut mark = |at: usize, stood: Range<usize>| {
        out[at] = Some(match out[at].take() {
            Some(old) if !old.is_empty() && !stood.is_empty() => {
                old.start.min(stood.start)..old.end.max(stood.end)
            }
            Some(old) if !old.is_empty() => old,
            _ => stood,
        });
    };
    // the stretches between two tokens that were kept
    let kept = map
        .iter()
        .enumerate()
        .filter_map(|(j, m)| m.map(|i| (i, j)));
    let (mut gone_from, mut new_from) = (0, 0);
    for (i, j) in kept.chain([(raw.len(), ctx.len())]) {
        let (gone, new) = (gone_from..i, new_from..j);
        (gone_from, new_from) = (i + 1, j + 1);
        if has_letter(&ctx[new.clone()]) {
            for at in new.filter(|&at| ctx[at] != SPACE) {
                mark(at, word(at));
            }
        } else if has_letter(&raw[gone.clone()]) {
            let before = ctx[..new.start].iter().rposition(|&t| t != SPACE);
            let after = ctx[new.end..].iter().position(|&t| t != SPACE);
            for at in before.into_iter().chain(after.map(|n| new.end + n)) {
                mark(at, word(at));
                mark(at, gone.clone());
            }
        }
    }
    let whole = |r: Range<usize>| -> Range<usize> {
        let letter = |i: usize| raw.get(i).is_some_and(|&t| t != SPACE);
        let (mut from, mut to) = (r.start, r.end);
        while from < to && !letter(from) {
            from += 1;
        }
        while from < to && !letter(to - 1) {
            to -= 1;
        }
        // nothing stood there, unless it is a place inside a raw word that was divided
        let divided = r.is_empty() && from > 0 && letter(from - 1) && letter(from);
        if from == to && !divided {
            return from..from;
        }
        while from > 0 && letter(from - 1) {
            from -= 1;
        }
        while letter(to) {
            to += 1;
        }
        from..to
    };
    out.into_iter().map(|m| m.map(whole)).collect()
}

/// The longest line of the tooltip of a revised fragment, characters.
pub const HOVER_LINE_CHARS: usize = 72;
/// The tooltip of the sign of a text that is gone tells at most this many of the raw texts, the newest ones.
pub const GONE_LINES: usize = 6;
/// The sign inside a line where a second opinion took a whole text away (T67.7): it is drawn, but no text. (`∅` stood there first: an operator writes
/// a zero like that.) A paragraph of which nothing else is left has a word instead ([`SecondMark::sign`]).
pub const GONE_SIGN: &str = "…";

/// `text` cut to [`HOVER_LINE_CHARS`] characters, with an ellipsis when something was left out.
fn clip(text: &str) -> String {
    if text.chars().count() <= HOVER_LINE_CHARS {
        return text.to_string();
    }
    let mut s: String = text.chars().take(HOVER_LINE_CHARS).collect();
    s.push('…');
    s
}

impl AppliedRevision {
    /// The end of a transmission at `t`, as the final text tells it (T67.41): it changes no character, but what comes after it is another word.
    pub fn word_end(t: f64) -> Self {
        AppliedRevision {
            t_start: t,
            t_end: t,
            ..Default::default()
        }
    }

    /// Whether it stands for nothing but the end of a word ([`AppliedRevision::word_end`]).
    fn only_ends_word(&self) -> bool {
        self.raw_tokens.is_empty() && self.ctx_tokens.is_empty()
    }

    /// The characters it stands for (their numbers). The end of a word stands for none, also when a letter has its very time: the final text of a
    /// channel that closes ends at the time of its last letter.
    fn covers(&self, chars: &[DecodedChar]) -> Range<usize> {
        let at = stretch(chars, self.t_start, self.t_end);
        if self.only_ends_word() {
            at.end..at.end
        } else {
            at
        }
    }

    /// Finds the raw text of the revision among the characters of its channel and gives every character of the revised text what is known
    /// from there ([`OwnChar`]; [`cw_lang::revised::place`]). Returns false when the raw text is not there (it was cleared or trimmed away, whole or
    /// in part): a text that is gone does not come back with its revision. The characters of a raw text without a letter were all dropped, as the
    /// end of a run of `T` (T67.33e): it is there as long as something before it is.
    pub fn place(&mut self, chars: &[DecodedChar]) -> bool {
        if self.raw_tokens.is_empty() && !chars.iter().any(|c| c.time_s < self.t_start) {
            return false;
        }
        let Some(places) = place(
            chars,
            self.t_start,
            self.t_end,
            &self.raw_tokens,
            &self.ctx_tokens,
        ) else {
            return false;
        };
        self.was = Vec::new();
        if self.second {
            let marks = second_marks(&self.raw_tokens, &self.ctx_tokens);
            let words = |r: Range<usize>| decode(&self.raw_tokens[r]);
            self.was = marks.into_iter().map(|m| m.map(words)).collect();
        }
        let marked = |j: usize| self.was.get(j).is_some_and(Option::is_some);
        let own = places.iter().enumerate().map(|(j, p)| OwnChar {
            time_s: p.time_s,
            confidence: p.confidence.filter(|_| !self.second).unwrap_or(1.0),
            changed: if self.second {
                marked(j)
            } else {
                p.confidence.is_none()
            },
        });
        self.own = own.collect();
        true
    }

    /// Whether the revision took a whole text away: the network wrote letters where, a second opinion says, nobody was sending, and the context may
    /// say it of a stray letter.
    pub fn took_all(&self) -> bool {
        has_letter(&self.raw_tokens) && !has_letter(&self.ctx_tokens)
    }

    /// The characters of a revision that only adds spaces (T67.23), out of `raw`, those of its stretch: `None` stands for an added space. Nothing
    /// is said about the letters, which are drawn as if there was no revision. `None` for any other revision. The page has the same rule
    /// (`addedSpaces` of `web/transcript.js`).
    fn only_spaces<'a>(&self, raw: &'a [DecodedChar]) -> Option<Vec<Option<&'a DecodedChar>>> {
        let kept = kept_letters(&self.raw_tokens, &self.ctx_tokens).filter(|_| !self.second)?;
        // the space of a long pause may have the time of the first letter: it is no part of the text, and there are not two
        let spaced = |tokens: &[u8]| tokens.first() == Some(&SPACE);
        let pause = raw
            .first()
            .filter(|c| c.token == SPACE && !spaced(&self.raw_tokens));
        let letters = &raw[usize::from(pause.is_some())..];
        if letters.len() != self.raw_tokens.len() {
            return None;
        }
        let twice = usize::from(pause.is_some() && spaced(&self.ctx_tokens));
        let kept = kept.into_iter().skip(twice).map(|k| k.map(|i| &letters[i]));
        Some(pause.map(Some).into_iter().chain(kept).collect())
    }

    /// Tooltip text of a revision of the context: the raw version and the alternatives, in the language of the window; each line is
    /// cut at [`HOVER_LINE_CHARS`] characters (a long over repeated three times covered the text being read, PR-7).
    pub fn hover(&self) -> String {
        let mut t = raw_line(&self.raw);
        if !self.alternatives.is_empty() {
            t.push('\n');
            t.push_str(&crate::strings::fill(
                crate::strings::s().rev_other,
                &[&clip(&self.alternatives.join(" | "))],
            ));
        }
        t
    }
}

/// The line of a tooltip that tells what the network read: `text`, or that it was nothing.
pub fn raw_line(text: &str) -> String {
    let words = crate::strings::s();
    let text = if text.is_empty() {
        words.rev_nothing
    } else {
        text
    };
    crate::strings::fill(words.rev_raw, &[&clip(text)])
}

/// What a second opinion (T67.7) did at a place of the drawn text, with what the network had read there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecondMark {
    /// The character is underlined; the raw words that stood where its word stands (empty when nothing did).
    Word(String),
    /// No character: the sign of a text that is gone, or of several in a row; the raw texts, a line each.
    Gone(String),
}

impl SecondMark {
    /// The tooltip, in the language of the window: what it is in the first line, then what the network had read.
    pub fn hover(&self) -> String {
        let words = crate::strings::s();
        match self {
            SecondMark::Word(raw) => format!("{}\n{}", words.rev_second, raw_line(raw)),
            SecondMark::Gone(raw) => {
                let all: Vec<&str> = raw.lines().collect();
                let from = all.len().saturating_sub(GONE_LINES);
                let mut t = words.rev_nobody.to_string();
                if from > 0 {
                    t.push_str("\n…");
                }
                for line in &all[from..] {
                    t.push('\n');
                    t.push_str(&raw_line(line));
                }
                t
            }
        }
    }

    /// What stands for texts that are gone: [`GONE_SIGN`] inside a line; `alone`, in the row of a paragraph of which nothing else is left, the word
    /// "noise" in the language of the window, with how many of them it stands for when there are more. Empty for an underlined character.
    pub fn sign(&self, alone: bool) -> String {
        let noise = crate::strings::s().rev_noise;
        match self {
            SecondMark::Word(_) => String::new(),
            SecondMark::Gone(_) if !alone => GONE_SIGN.to_string(),
            SecondMark::Gone(raw) => match raw.lines().count() {
                0 | 1 => noise.to_string(),
                n => format!("{noise} ×{n}"),
            },
        }
    }
}

/// One character as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct DChar {
    /// Text of the token (prosigns as `<SK>`).
    pub text: String,
    /// Confidence (the raw character's, or 1.0 for a character the context added).
    pub confidence: f32,
    /// Index of the revision the character belongs to.
    pub rev: Option<usize>,
    /// True when the context changed or added this character.
    pub changed: bool,
    /// A zone warning drawn at this place (T10.4): the message; the "character" is the marker.
    pub mark: Option<String>,
    /// The "my callsign" alarm this character belongs to (set when the paragraph is built).
    pub alarm: Option<cw_lang::owncall::OwnCallKind>,
    /// The character is later than the channel's "settled up to" time (T48.5): the context may still change it;
    /// set when the paragraph is built, only while "revise as it goes" is on.
    pub unsettled: bool,
    /// Heard around a fast turn of the dial (T39.36), or of a word whose beginning is missing (T67.69): a word with it has not the look of a callsign; set when the paragraph is built.
    pub turned: bool,
    /// The picture of a contest text begins a new line with it (T67.45); set when the paragraph is built for the screen, no copy or file reads it.
    pub begins: bool,
    /// The runner-up reading of the decoder: its text and probability (T15.14); never set for
    /// characters the context changed or added.
    pub alt: Option<(String, f32)>,
    /// What a second opinion did here (T67.7). [`SecondMark::Gone`] is a sign and no character: its `text` is empty, so it is in no copy.
    pub second: Option<SecondMark>,
}

impl DChar {
    /// A character with nothing special about it.
    pub(crate) fn plain(text: String, confidence: f32) -> Self {
        DChar {
            text,
            confidence,
            rev: None,
            changed: false,
            mark: None,
            alarm: None,
            unsettled: false,
            turned: false,
            begins: false,
            alt: None,
            second: None,
        }
    }

    /// What stood in a text that is gone, when this is its sign.
    pub fn gone(&self) -> Option<&str> {
        match &self.second {
            Some(SecondMark::Gone(raw)) => Some(raw),
            _ => None,
        }
    }
}

/// The marker drawn after a transmission whose zone does not fit the sender's country.
pub const ZONE_MARK: &str = " ⚠";

fn text_of(token: u8) -> String {
    token_str(token).unwrap_or("?").to_string()
}

/// The characters to draw. With `revised`, the characters of each revised transmission are
/// replaced by the revision's tokens (by a sign when a second opinion left none, [`SecondMark::Gone`]); otherwise the raw text. A space
/// stands where a revision took a whole text away between two letters ([`WordBorders`]). Zone
/// warnings (`(time, message)`, T10.4) are drawn as a marker right after the characters up to
/// that time.
#[cfg(test)]
pub fn display_chars_marked(
    chars: &[DecodedChar],
    revs: &[AppliedRevision],
    revised: bool,
    marks: &[(f64, String)],
) -> Vec<DChar> {
    display_chars_timed(chars, revs, revised, marks)
        .into_iter()
        .map(|(_, c)| c)
        .collect()
}

/// Like [`display_chars_timed`], with the characters later than `settled_t` (the channel's "settled up to" time, T48.5) flagged
/// `unsettled`; `None` (the option is off, or the channel never got one) flags nothing, so the look is today's. A zone marker and
/// the sign of a gone text never are.
pub fn display_chars_settled(
    chars: &[DecodedChar],
    revs: &[AppliedRevision],
    revised: bool,
    marks: &[(f64, String)],
    settled_t: Option<f64>,
) -> Vec<(f64, DChar)> {
    let all = f64::NEG_INFINITY;
    display_chars_from(chars, revs, revised, marks, settled_t, all)
}

/// A border must be this far from the ends of a revision, seconds: more than the slack of its times and the time that a character added before
/// its first one has ([`cw_lang::revised::stretch`], [`cw_lang::revised::place`]).
const BORDER_GAP_S: f64 = 2e-5;
/// The places that [`end_from`] tries before it gives up.
const BORDER_TRIES: usize = 32;

/// A place where the end of a text can be drawn alone: at least the last `letters` of the raw `chars`, the number of the first one and a time just
/// before it. Everything of the text is on one side of that time: each character, and each revision with all of its characters. `None` when there
/// is no such place near, or the whole text is not longer.
pub fn end_from(
    chars: &[DecodedChar],
    revs: &[AppliedRevision],
    revised: bool,
    letters: usize,
) -> Option<(usize, f64)> {
    let revs = if revised { revs } else { &[] };
    if !chars.is_sorted_by(|a, b| a.time_s <= b.time_s) {
        return None;
    }
    let mut at = chars.len().checked_sub(letters)?;
    for _ in 0..BORDER_TRIES {
        let before = chars.get(at.checked_sub(1)?)?;
        let border = chars.get(at)?.time_s - 5.0 * BORDER_GAP_S;
        if before.time_s >= border {
            at -= 1;
            continue;
        }
        // where the revisions that reach over the border begin
        let over = |r: &&AppliedRevision| {
            let (from, to) = (border - BORDER_GAP_S, border + BORDER_GAP_S);
            let left = r.t_start < from && r.t_end < from;
            let right = r.t_start > to && r.t_end > to;
            !(left && r.own.iter().all(|o| o.time_s < border)
                || right && r.own.iter().all(|o| o.time_s >= border))
        };
        let begin = revs.iter().filter(over).map(|r| r.t_start);
        let Some(begin) = begin.min_by(f64::total_cmp) else {
            return Some((at, border));
        };
        at = chars.partition_point(|c| c.time_s < begin).min(at - 1);
    }
    None
}

/// [`display_chars_settled`] of the end of a text: `chars` are those after `from_t`, a time of [`end_from`]; what the revisions and the zone warnings
/// before it say is left out. The numbers of the revisions stay those of `revs`. A space that is missing before the first character is not known.
pub fn display_chars_from(
    chars: &[DecodedChar],
    revs: &[AppliedRevision],
    revised: bool,
    marks: &[(f64, String)],
    settled_t: Option<f64>,
    from_t: f64,
) -> Vec<(f64, DChar)> {
    let mut out = drawn_from(chars, revs, revised, marks, from_t);
    if let Some(t0) = settled_t {
        let sign = |c: &DChar| c.mark.is_some() || c.gone().is_some();
        for (t, c) in &mut out {
            c.unsettled = !sign(c) && *t > t0;
        }
        // a cut forced in the middle of a word (the engine cuts at 12 s whatever is being sent) dims the word from its start:
        // the look only, as a half-dimmed word reads as two words
        if let Some(first) = out.iter().position(|(_, c)| c.unsettled) {
            let mut i = first;
            while i > 0 {
                let (t_prev, prev) = &out[i - 1];
                let (t_now, now) = &out[i];
                let in_word = !sign(prev)
                    && prev.text != " "
                    && now.text != " "
                    && t_now - t_prev <= WORD_GAP_MAX_S;
                if !in_word {
                    break;
                }
                out[i - 1].1.unsettled = true;
                i -= 1;
            }
        }
    }
    out
}

/// The longest gap between two characters that still belong to one word when the dimmed text is extended back to the start of a
/// word (T48.5): a pause longer than this is a break between transmissions, not a place inside a word.
const WORD_GAP_MAX_S: f64 = 2.0;

/// Like [`display_chars_marked`], each character with its time: a character of a revised transmission has that of the raw character it
/// stands for ([`OwnChar::time_s`]), a zone marker the warning's time.
#[cfg(test)]
pub fn display_chars_timed(
    chars: &[DecodedChar],
    revs: &[AppliedRevision],
    revised: bool,
    marks: &[(f64, String)],
) -> Vec<(f64, DChar)> {
    drawn_from(chars, revs, revised, marks, f64::NEG_INFINITY)
}

/// The text of [`display_chars_timed`] after `from_t` ([`display_chars_from`]).
fn drawn_from(
    chars: &[DecodedChar],
    revs: &[AppliedRevision],
    revised: bool,
    marks: &[(f64, String)],
    from_t: f64,
) -> Vec<(f64, DChar)> {
    enum Item<'a> {
        Revision(usize, &'a AppliedRevision),
        /// A space that a revision puts between raw characters.
        Space,
        Plain(&'a DecodedChar),
        Mark(&'a str),
    }
    let revs = if revised { revs } else { &[] };
    let mut hidden = vec![false; chars.len()];
    // (time, order, what): a revision comes before the plain characters of its instant, the end of a word after them
    let mut items = Vec::with_capacity(chars.len() + marks.len() + revs.len());
    for (i, r) in revs.iter().enumerate() {
        if r.t_start < from_t {
            continue;
        }
        let at = r.covers(chars);
        hidden[at.clone()].fill(true);
        if let Some(text) = r.only_spaces(&chars[at]) {
            // (the order of the characters stays: the sort is stable, and a space has the time of the one before it)
            let mut last = text.iter().flatten().next().map_or(r.t_start, |c| c.time_s);
            items.extend(text.into_iter().map(|c| match c {
                Some(c) => {
                    last = c.time_s;
                    (last, 1u8, Item::Plain(c))
                }
                None => (last, 1, Item::Space),
            }));
            continue;
        }
        let order = if r.only_ends_word() { 3 } else { 0u8 };
        items.push((r.t_start, order, Item::Revision(i, r)));
    }
    let shown = chars.iter().zip(&hidden).filter(|(_, hidden)| !**hidden);
    items.extend(shown.map(|(c, _)| (c.time_s, 1, Item::Plain(c))));
    let marks = marks.iter().filter(|(t, _)| *t >= from_t);
    items.extend(marks.map(|(t, m)| (*t, 2, Item::Mark(m))));
    items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut drawn = Drawn {
        out: Vec::with_capacity(chars.len()),
        borders: WordBorders::default(),
        gone: (0.0, None),
    };
    for (t, _, item) in items {
        match item {
            Item::Revision(i, r) => {
                if r.took_all() {
                    drawn.gone = (t, Some(i));
                    drawn.borders.gone();
                } else if r.only_ends_word() {
                    drawn.gone = (t, None);
                    drawn.borders.gone();
                }
                // the sign of a gone text stands where its letters stood, after the space before them, which stays
                let mut sign = (r.took_all() && r.second).then(|| {
                    let raw = decode(&r.raw_tokens).trim().to_string();
                    let c = DChar {
                        rev: Some(i),
                        second: Some(SecondMark::Gone(raw)),
                        ..DChar::plain(String::new(), 1.0)
                    };
                    (t, c)
                });
                let before = r.raw_tokens.iter().take_while(|&&k| k == SPACE).count();
                let was = r.was.iter().cloned().chain(std::iter::repeat(None));
                let text = r.ctx_tokens.iter().zip(&r.own).zip(was);
                for (k, ((&token, own), was)) in text.enumerate() {
                    if k == before {
                        drawn.out.extend(sign.take());
                    }
                    let c = DChar {
                        rev: Some(i),
                        changed: own.changed,
                        second: was.map(SecondMark::Word),
                        ..DChar::plain(text_of(token), own.confidence)
                    };
                    drawn.push(own.time_s, c);
                }
                drawn.out.extend(sign);
            }
            Item::Space => drawn.push(t, DChar::plain(text_of(SPACE), 1.0)),
            Item::Plain(c) => {
                let alt = c.alt_token != cw_core::token::BLANK && c.alt_prob > 0.0;
                let c = DChar {
                    alt: alt.then(|| (text_of(c.alt_token), c.alt_prob)),
                    ..DChar::plain(text_of(c.token), c.confidence)
                };
                drawn.push(t, c);
            }
            Item::Mark(m) => {
                let c = DChar {
                    mark: Some(m.to_string()),
                    ..DChar::plain(ZONE_MARK.to_string(), 1.0)
                };
                drawn.out.push((t, c));
            }
        }
    }
    drawn.out
}

/// The text to draw while it is put together ([`display_chars_timed`]).
struct Drawn {
    /// The characters with their times; signs and markers go straight in.
    out: Vec<(f64, DChar)>,
    borders: WordBorders,
    /// The time of the last border between two words that has no character, and the number of the revision that took the text there away, if one did.
    gone: (f64, Option<usize>),
}

impl Drawn {
    /// The next character of the text, after the space that is missing before it.
    fn push(&mut self, t: f64, c: DChar) {
        if self.borders.missing_before(c.text == " ") {
            let space = DChar {
                rev: self.gone.1,
                ..DChar::plain(" ".into(), 1.0)
            };
            self.out.push((self.gone.0, space));
        }
        self.out.push((t, c));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn t(s: &str) -> Vec<u8> {
        encode(s).unwrap()
    }

    fn ch(token: u8, time: f64, conf: f32) -> DecodedChar {
        DecodedChar::new(token, time, conf)
    }

    fn rev(t0: f64, t1: f64, raw: &str, ctx: &str) -> AppliedRevision {
        AppliedRevision {
            t_start: t0,
            t_end: t1,
            raw: raw.into(),
            alternatives: vec!["alt".into()],
            raw_tokens: t(raw),
            ctx_tokens: t(ctx),
            ..Default::default()
        }
    }

    /// The revision placed among the characters of its channel.
    fn placed(mut r: AppliedRevision, chars: &[DecodedChar]) -> AppliedRevision {
        assert!(r.place(chars), "the raw text is there");
        r
    }

    /// The letters of `text` from `t0` on, 0.1 s apart.
    fn typed(text: &str, t0: f64) -> Vec<DecodedChar> {
        let of = |(i, &k): (usize, &u8)| ch(k, t0 + 0.1 * i as f64, 0.8);
        t(text).iter().enumerate().map(of).collect()
    }

    fn text(d: &[DChar]) -> String {
        d.iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn characters_later_than_the_settled_time_are_flagged_and_nothing_else() {
        // "EEE EE": the boundary falls on the space, so the pulling back to the start of a word does not come into it here
        let chars: Vec<DecodedChar> = t("EEE EE")
            .iter()
            .enumerate()
            .map(|(i, &k)| ch(k, i as f64, 1.0))
            .collect();
        let flags = |settled: Option<f64>, revs: &[AppliedRevision]| -> Vec<bool> {
            display_chars_settled(&chars, revs, true, &[], settled)
                .into_iter()
                .map(|(_, c)| c.unsettled)
                .collect()
        };
        // no time (option off, or another profile): the look of today
        assert_eq!(flags(None, &[]), vec![false; 6]);
        // later than the time only (a character at the time itself is settled)
        assert_eq!(
            flags(Some(2.0), &[]),
            vec![false, false, false, true, true, true]
        );
        assert_eq!(flags(Some(9.0), &[]), vec![false; 6]);
        // a revision replaces its stretch in place; the characters after it stay flagged
        let r = placed(rev(0.0, 2.0, "EEE", "ENE"), &chars);
        let f = flags(Some(2.0), std::slice::from_ref(&r));
        assert_eq!(f, vec![false, false, false, true, true, true]);
        // the revised characters keep the marking of the change
        let shown = display_chars_settled(&chars, &[r], true, &[], Some(2.0));
        assert!(shown.iter().any(|(_, c)| c.changed && !c.unsettled));
        // a zone marker is never flagged
        let marks = vec![(5.0, "zone".to_string())];
        let shown = display_chars_settled(&chars, &[], true, &marks, Some(0.0));
        assert!(shown
            .iter()
            .filter(|(_, c)| c.mark.is_some())
            .all(|(_, c)| !c.unsettled));
    }

    #[test]
    fn a_boundary_inside_a_word_dims_the_word_from_its_start_and_never_across_a_space_or_a_pause() {
        // "AB CDEF GH": the characters at 0.5 s steps
        let tokens = t("AB CDEF GH");
        let chars: Vec<DecodedChar> = tokens
            .iter()
            .enumerate()
            .map(|(i, &k)| ch(k, i as f64 * 0.5, 1.0))
            .collect();
        let flags = |settled: f64| -> String {
            display_chars_settled(&chars, &[], true, &[], Some(settled))
                .into_iter()
                .map(|(_, c)| if c.unsettled { 'u' } else { '.' })
                .collect()
        };
        // the time falls inside the word CDEF (after its "D"): the word is dimmed whole, the space before it is not
        assert_eq!(flags(2.0), "...uuuuuuu");
        // on a space: the boundary is between the words, nothing is pulled back
        assert_eq!(flags(1.0), "...uuuuuuu");
        // the whole text dimmed (the channel got no time yet)
        assert_eq!(flags(f64::NEG_INFINITY), "uuuuuuuuuu");
        // a pause longer than a word gap is not a place inside a word
        let far: Vec<DecodedChar> = tokens
            .iter()
            .enumerate()
            .map(|(i, &k)| {
                ch(
                    k,
                    if i >= 5 {
                        i as f64 * 0.5 + 10.0
                    } else {
                        i as f64 * 0.5
                    },
                    1.0,
                )
            })
            .collect();
        let shown = display_chars_settled(&far, &[], true, &[], Some(2.0));
        assert!(!shown[3].1.unsettled && shown[5].1.unsettled);
    }

    /// T67.7: a word cut by the border of two parts ("revise as it goes"): the first part is revised and settled, the second is not. The word is
    /// dimmed from its start, also through the letters of the revision: each of them has the time of its own letter, not all that of the
    /// first one of the part, 8 to 11 s before.
    #[test]
    fn a_boundary_inside_a_word_dims_the_word_from_its_start_in_a_revised_part_too() {
        // 2 s from letter to letter would be a pause; here the part is 9 s long
        let mut chars = typed("CQ CQ DE SP", 0.0);
        chars.iter_mut().for_each(|c| c.time_s *= 9.0);
        let end = chars[10].time_s;
        chars.extend(typed("9ABC K", end + 0.9));
        let r = placed(rev(0.0, end, "CQ CQ DE SP", "CQ CQ DE DP"), &chars);
        let shown = display_chars_settled(&chars, &[r], true, &[], Some(end));
        let look = |(_, c): &(f64, DChar)| if c.unsettled { 'u' } else { '.' };
        let look: String = shown.iter().map(look).collect();
        assert_eq!(look, ".........uuuuuuuu");
    }

    /// T67.7: the time of a revised character: its own when the revision kept it, that of the character it takes the place of, that of the one
    /// before when it was added, a moment before the first one when it was added there.
    #[test]
    fn a_revised_character_has_the_time_of_the_raw_one_it_stands_for() {
        // the numbers of the raw characters the times are of, `-1` for the moment before the first
        let of = |raw: &str, ctx: &str| -> Vec<i32> {
            let chars = typed(raw, 5.0);
            let r = placed(rev(5.0, 5.0 + 0.1 * chars.len() as f64, raw, ctx), &chars);
            let no = |c: &OwnChar| {
                let at = chars
                    .iter()
                    .position(|x| (x.time_s - c.time_s).abs() < 1e-9);
                at.map_or(-1, |i| i as i32)
            };
            assert!(r.own.iter().all(|c| c.time_s >= 5.0 - 2e-5));
            r.own.iter().map(no).collect()
        };
        assert_eq!(of("SP9AB", "SP9AB"), [0, 1, 2, 3, 4]);
        assert_eq!(of("SP9AB", "SP9AC"), [0, 1, 2, 3, 4]);
        // one letter was two, two were one, all are others
        assert_eq!(of("E9AB", "SP9AB"), [0, 0, 1, 2, 3]);
        assert_eq!(of("NN9AB", "C9AB"), [0, 2, 3, 4]);
        assert_eq!(of("EEEE", "TT"), [0, 1]);
        assert_eq!(of("EE", "TTT"), [0, 1, 1]);
        // added at the end, in the middle, before the first one
        assert_eq!(of("AB", "ABC"), [0, 1, 1]);
        assert_eq!(of("AB", "ACB"), [0, 0, 1]);
        assert_eq!(of("AB", "XAB"), [-1, 0, 1]);
        assert!(of("AB", "").is_empty());
    }

    /// T67.7: a revision has a place only where its raw text stands: after a Clear in the middle of the transmission, or when the oldest text was
    /// trimmed away, its characters are not all there and the text does not come back with it.
    #[test]
    fn a_revision_of_a_text_that_is_gone_has_no_place() {
        let chars = typed("CQ DE SP9ABC", 5.0);
        let whole = || rev(5.0, 6.1, "CQ DE SP9ABC", "CQ DE SP9ABD");
        assert!(whole().place(&chars));
        assert!(!whole().place(&chars[6..]), "cleared in the middle");
        assert!(!whole().place(&chars[..6]));
        assert!(!whole().place(&[]));
        assert!(
            !rev(5.0, 6.1, "CQ DE SP9ABB", "CQ").place(&chars),
            "another text"
        );
        // the text before and after it does not matter
        let mut more = typed("TU", 1.0);
        more.extend(chars.clone());
        more.extend(typed("K", 9.0));
        assert!(whole().place(&more));
        // the space of a long pause has the time of the first letter and is no part of the revised text; a space that is part of it may be gone
        let mut spaced = vec![ch(SPACE, 5.0, 1.0)];
        spaced.extend(chars.clone());
        assert!(whole().place(&spaced));
        let mut r = whole();
        r.raw_tokens.insert(0, SPACE);
        r.ctx_tokens.insert(0, SPACE);
        assert!(r.clone().place(&spaced) && r.place(&chars));
        // each of its characters has a time all the same
        assert_eq!(r.own.len(), r.ctx_tokens.len());
        assert!((r.own[0].time_s - 5.0).abs() < 1e-9 && (r.own[1].time_s - 5.0).abs() < 1e-9);
        assert!((r.own[2].time_s - 5.1).abs() < 1e-9);
    }

    /// FUNC6.3: the letters on the waterfall and the page mark the same ones.
    #[test]
    fn the_space_of_a_pause_does_not_shift_the_marks_of_a_revised_transmission() {
        // the decoder stamped the space with the time of the first letter after the pause; the revision has no such space
        let chars: Vec<DecodedChar> = [SPACE]
            .into_iter()
            .chain(t("DL1AB8"))
            .zip([15.5, 15.5, 15.6, 15.7, 15.8, 15.9, 16.0])
            .zip([1.0, 0.9, 0.4, 0.9, 0.9, 0.9, 0.5])
            .map(|((k, time), conf)| ch(k, time, conf))
            .collect();
        let conf = |raw: &str, ctx: &str, lead: bool| -> Vec<f32> {
            let mut r = rev(15.5, 16.0, raw, ctx);
            if lead {
                r.raw_tokens.insert(0, SPACE);
                r.ctx_tokens.insert(0, SPACE);
            }
            let r = placed(r, &chars);
            let shown = display_chars_timed(&chars, &[r], true, &[]);
            let letters = shown.iter().filter(|(_, c)| c.text != " ");
            letters.map(|(_, c)| c.confidence).collect()
        };
        let want = [0.9, 0.4, 0.9, 0.9, 0.9, 1.0];
        assert_eq!(conf("DL1AB8", "DL1ABC", false), want);
        assert_eq!(conf("DL1AB8", "DL1ABC", true), want);
    }

    #[test]
    fn revised_text_replaces_its_transmission_and_flags_changes() {
        let raw = t("SP9ABC");
        let chars: Vec<DecodedChar> = raw
            .iter()
            .enumerate()
            .map(|(i, &x)| ch(x, 5.0 + 0.1 * i as f64, if i == 4 { 0.55 } else { 0.95 }))
            .collect();
        let mut all = vec![ch(t("E")[0], 1.0, 0.9)];
        all.extend(chars);
        all.push(ch(t("K")[0], 9.0, 0.9));
        let r = placed(rev(5.0, 5.5, "SP9ABC", "SP9A8C"), &all);
        let shown = display_chars_marked(&all, std::slice::from_ref(&r), true, &[]);
        assert_eq!(text(&shown), "ESP9A8CK");
        let changed: Vec<bool> = shown.iter().map(|c| c.changed).collect();
        assert_eq!(
            changed,
            vec![false, false, false, false, false, true, false, false]
        );
        // the characters of the revision know their revision; the others do not
        assert!(shown[1..7].iter().all(|c| c.rev == Some(0)));
        assert!(shown[0].rev.is_none() && shown[7].rev.is_none());
        // an unchanged character keeps its confidence, the changed one gets 1.0
        assert!(
            (shown[1].confidence - 0.95).abs() < 1e-6 && (shown[5].confidence - 1.0).abs() < 1e-6
        );
        // switched off: the raw text, nothing lost
        let raw_view = display_chars_marked(&all, &[r], false, &[]);
        assert_eq!(text(&raw_view), "ESP9ABCK");
        assert!(raw_view.iter().all(|c| !c.changed && c.rev.is_none()));
    }

    #[test]
    fn two_revisions_and_an_empty_raw_transmission() {
        let chars = vec![ch(t("A")[0], 1.0, 0.9), ch(t("B")[0], 5.0, 0.9)];
        let revs = [
            rev(1.0, 1.0, "A", "X"),
            rev(3.0, 3.5, "", "Z"),
            rev(5.0, 5.0, "B", "B1"),
        ]
        .map(|r| placed(r, &chars));
        let shown = display_chars_marked(&chars, &revs, true, &[]);
        assert_eq!(text(&shown), "XZB1");
        assert_eq!(shown.iter().filter(|c| c.changed).count(), 3);
        // adjacent revisions keep their order by time
        assert_eq!(shown[1].rev, Some(1));
    }

    #[test]
    fn hover_names_the_raw_text_and_the_alternatives() {
        let h = rev(0.0, 1.0, "SP9ABC", "SP9A8C").hover();
        assert!(h.contains("surowo: SP9ABC") && h.contains("alt"));
        let mut r = rev(0.0, 1.0, "A", "B");
        r.alternatives.clear();
        assert_eq!(r.hover(), "surowo: A");
        // PR-7: the words are the language's own (the strings, not Polish in every window) and a long line is cut
        let long = "R R FB JAN = MY RIG IS HOMEBREW 5W INTO AN EFHW = WX HERE IS COLD AND SUNNY = KEY IS VIBROPLEX BUG FM 1962 ="
            .to_string();
        let r = rev(0.0, 1.0, &long, "X");
        let lines: Vec<String> = r.hover().lines().map(str::to_string).collect();
        assert!(lines[0].starts_with("surowo: ") && lines[0].ends_with('…'));
        assert!(lines[0].chars().count() <= "surowo: ".len() + HOVER_LINE_CHARS + 1);
        let tr = crate::strings::Lang::ALL
            .iter()
            .map(|l| l.strings().rev_raw)
            .collect::<std::collections::BTreeSet<_>>();
        assert!(tr.len() >= 14, "the word is translated: {tr:?}");
    }

    /// T67.7: every character of a second opinion is certain, the unchanged ones too; the changed ones stay marked.
    #[test]
    fn a_second_opinion_makes_every_character_certain_and_marks_what_it_changed() {
        let chars: Vec<DecodedChar> = t("SP9ABC")
            .iter()
            .enumerate()
            .map(|(i, &x)| ch(x, 5.0 + 0.1 * i as f64, if i == 4 { 0.35 } else { 0.8 }))
            .collect();
        let r = placed(rev(5.0, 5.5, "SP9ABC", "SP9A8C"), &chars);
        let conf = |r: &AppliedRevision| -> Vec<f32> {
            display_chars_marked(&chars, std::slice::from_ref(r), true, &[])
                .iter()
                .map(|c| c.confidence)
                .collect()
        };
        assert!(
            (conf(&r)[1] - 0.8).abs() < 1e-6,
            "the context leaves them as they are"
        );
        let r = placed(AppliedRevision { second: true, ..r }, &chars);
        assert!(conf(&r).iter().all(|c| (c - 1.0).abs() < 1e-6));
        let shown = display_chars_marked(&chars, &[r], true, &[]);
        let changed: Vec<bool> = shown.iter().map(|c| c.changed).collect();
        assert_eq!(changed, vec![false, false, false, false, true, false]);
    }

    /// T67.23: a revision that only adds spaces changes nothing on the letters: how sure they are, the other reading, no tooltip of a revision.
    #[test]
    fn a_revision_that_only_adds_spaces_leaves_the_letters_as_they_are() {
        let mut chars: Vec<DecodedChar> = t("ABFUN=TNX")
            .iter()
            .enumerate()
            .map(|(i, &x)| ch(x, i as f64 * 0.2 + if i < 2 { 1.0 } else { 3.2 }, 0.6))
            .collect();
        for c in &mut chars {
            (c.alt_token, c.alt_prob) = (t("X")[0], 0.35);
        }
        let plain = display_chars_marked(&chars, &[], true, &[]);
        let look = |chars: &[DecodedChar], r: &AppliedRevision, revised: bool| {
            display_chars_marked(chars, std::slice::from_ref(r), revised, &[])
        };
        let text = |c: &[DChar]| c.iter().map(|c| c.text.as_str()).collect::<String>();
        for (ctx, all) in [
            (" FUN=TNX", "AB FUN=TNX"),
            ("FUN = TNX", "ABFUN = TNX"),
            (" FUN = TNX", "AB FUN = TNX"),
        ] {
            let mut r = rev(3.6, 5.0, "FUN=TNX", "");
            let space = ctx.starts_with(' ').then_some(SPACE);
            r.ctx_tokens = space.into_iter().chain(t(ctx.trim())).collect();
            let r = placed(r, &chars);
            let shown = look(&chars, &r, true);
            assert_eq!(text(&shown), all);
            let (spaces, letters): (Vec<_>, Vec<_>) =
                shown.into_iter().partition(|c| c.text == " ");
            assert!(spaces.iter().all(|c| *c == DChar::plain(" ".into(), 1.0)));
            assert_eq!(letters, plain);
            assert!(letters.iter().all(|c| c.alt.is_some() && c.rev.is_none()));
            // the raw text has no such space
            assert_eq!(look(&chars, &r, false), plain);
            // the network wrote one before the text after all: there are not two
            let mut spaced = chars.clone();
            spaced.insert(2, ch(SPACE, 3.6, 0.9));
            assert_eq!(text(&look(&spaced, &r, true)), format!("AB {}", ctx.trim()));
            // letters that a second reading has judged are those of the revision
            let r = placed(AppliedRevision { second: true, ..r }, &chars);
            let shown = look(&chars, &r, true);
            let last = shown.last().unwrap();
            assert!(last.rev == Some(0) && last.alt.is_none());
        }
    }

    /// T67.7: an empty second opinion takes the characters away and leaves one sign in their place, no character: it has no text, and it knows
    /// what stood there.
    #[test]
    fn an_empty_second_opinion_leaves_only_its_sign() {
        let mut chars: Vec<DecodedChar> = t("EE TT")
            .iter()
            .enumerate()
            .map(|(i, &x)| ch(x, 1.0 + i as f64, 0.9))
            .collect();
        let empty = AppliedRevision {
            second: true,
            ..rev(1.0, 5.0, "EE TT", "")
        };
        let r = placed(empty.clone(), &chars);
        assert!(r.took_all());
        let shown = display_chars_timed(&chars, &[r], true, &[]);
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert!((shown[0].0 - 1.0).abs() < 1e-9, "at the first letter");
        assert_eq!(
            (shown[0].1.text.as_str(), shown[0].1.gone()),
            ("", Some("EE TT"))
        );
        // another transmission next to it is untouched
        chars.push(ch(t("K")[0], 20.0, 0.9));
        let r = placed(empty, &chars);
        let shown = display_chars_timed(&chars, &[r], true, &[]);
        let texts: Vec<_> = shown
            .iter()
            .map(|(_, c)| (c.text.as_str(), c.gone()))
            .collect();
        assert_eq!(texts, [("", Some("EE TT")), ("K", None)]);
        // the context never leaves a sign, and neither does a second opinion with a letter in it or one of a text without letters
        let chars = typed("EE", 1.0);
        let r = placed(rev(1.0, 1.1, "EE", ""), &chars);
        assert!(r.took_all() && display_chars_marked(&chars, &[r], true, &[]).is_empty());
        for (raw, ctx) in [("EE", "E"), (" ", "")] {
            let r = rev(1.0, 2.0, raw, ctx);
            assert!(!r.took_all(), "{raw:?} -> {ctx:?}");
        }
    }

    /// T67.7: a text that is gone (the network had read a noise between two transmissions, without a space) stood between two words: they are not
    /// one word, whether a second opinion took it away, which leaves a sign, or the context, which leaves nothing.
    #[test]
    fn a_text_that_is_gone_leaves_two_words() {
        let mut chars = typed("SP9ABC", 1.0);
        chars.extend([ch(t("E")[0], 3.3, 0.5), ch(t("T")[0], 4.4, 0.5)]);
        chars.extend(typed("K", 6.0));
        let shown = |second: bool| {
            let gone = [(3.3, "E"), (4.4, "T")].map(|(at, raw)| {
                let r = rev(at, at + 0.5, raw, "");
                placed(AppliedRevision { second, ..r }, &chars)
            });
            display_chars_timed(&chars, &gone, true, &[])
        };
        for second in [false, true] {
            let shown = shown(second);
            let line: String = shown.iter().map(|(_, c)| c.text.as_str()).collect();
            assert_eq!(line, "SP9ABC K");
            let signs = shown.iter().filter(|(_, c)| c.gone().is_some()).count();
            assert_eq!(signs, if second { 2 } else { 0 });
            // the space stands where the last of them was, after its sign, and is nothing special
            let (at, space) = &shown[shown.len() - 2];
            assert!((at - 4.4).abs() < 1e-9);
            assert_eq!(
                *space,
                DChar {
                    rev: Some(1),
                    ..DChar::plain(" ".into(), 1.0)
                }
            );
        }
        // the raw text is as the network wrote it
        let raw = display_chars_marked(&chars, &[], false, &[]);
        assert_eq!(text(&raw), "SP9ABCETK");
    }

    /// T67.7: a text begins as a rule with the space before it, which stays when the text goes: the sign stands after that space, where the letters
    /// stood. Without one it stands before the space that ends the word.
    #[test]
    fn the_sign_of_a_gone_text_stands_after_the_space_before_it() {
        let line = |pause: &str, raw: &str, ctx: &str| -> String {
            // (with the spaces at the ends, as the engine writes them; `encode` drops them)
            let tokens = |s: &str| -> Vec<u8> {
                let of = |c: char| t(&c.to_string()).first().copied().unwrap_or(SPACE);
                s.chars().map(of).collect()
            };
            let all = tokens(&format!("K8{pause}5 DL1"));
            let of = |(i, &k): (usize, &u8)| ch(k, 1.0 + i as f64, 0.8);
            let chars: Vec<DecodedChar> = all.iter().enumerate().map(of).collect();
            let r = AppliedRevision {
                second: true,
                raw_tokens: tokens(raw),
                ctx_tokens: tokens(ctx),
                ..rev(3.0, 3.0 + pause.len() as f64, raw, ctx)
            };
            let shown = display_chars_timed(&chars, &[placed(r, &chars)], true, &[]);
            let of = |c: &DChar| c.gone().map_or(c.text.clone(), |_| GONE_SIGN.to_string());
            shown.iter().map(|(_, c)| of(c)).collect()
        };
        assert_eq!(line(" ", " 5", " "), "K8 … DL1");
        assert_eq!(line("", "5", ""), "K8… DL1");
    }

    /// T67.7: the sign of a text that is gone ends a word: what is not settled after it does not dim the word before it, and the sign is never dimmed.
    #[test]
    fn the_dimming_of_the_last_word_stops_at_the_sign_of_a_gone_text() {
        let mut chars = typed("SP9ABC", 9.5);
        chars.push(ch(t("E")[0], 11.8, 0.5));
        chars.extend(typed("DE", 13.5));
        let gone = AppliedRevision {
            second: true,
            ..rev(11.8, 13.3, "E", "")
        };
        let gone = [placed(gone, &chars)];
        let look = |settled: f64| -> String {
            let shown = display_chars_settled(&chars, &gone, true, &[], Some(settled));
            let look = |c: &DChar| match (c.gone(), c.unsettled) {
                (Some(_), unsettled) => ['#', '!'][usize::from(unsettled)],
                (None, unsettled) => ['.', 'u'][usize::from(unsettled)],
            };
            shown.iter().map(|(_, c)| look(c)).collect()
        };
        assert_eq!(look(13.3), "......#.uu");
        assert_eq!(look(0.0), "uuuuuu#uuu");
    }

    /// T67.33e: the corrections of parts that begin inside of a run of `T`, as the engine reports them, on the cases of the engine and of the page.
    #[test]
    fn a_correction_that_begins_in_a_run_of_t_is_shown() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../../testdata/ui/run-of-t.json")).unwrap();
        for case in v["cases"].as_array().unwrap() {
            let token = |s: &str| if s == " " { SPACE } else { t(s)[0] };
            let tokens = |s: &str| {
                s.chars()
                    .map(|c| token(&c.to_string()))
                    .collect::<Vec<u8>>()
            };
            let time = |v: &serde_json::Value| v.as_f64().unwrap() / 1000.0;
            let chars = case["chars"].as_array().unwrap().iter();
            let chars: Vec<DecodedChar> = chars
                .map(|c| ch(token(c[0].as_str().unwrap()), time(&c[1]), 0.6))
                .collect();
            let first = display_chars_marked(&chars, &[], true, &[]);
            assert_eq!(text(&first), case["first"].as_str().unwrap());
            let mut revs = Vec::new();
            for r in case["revisions"].as_array().unwrap() {
                let of = |key: &str| r[key].as_str().unwrap();
                let end = time(&r["t_end"]);
                let mut one = AppliedRevision {
                    second: true,
                    raw_tokens: tokens(of("raw")),
                    ctx_tokens: tokens(of("ctx")),
                    ..rev(time(&r["t_start"]), end, of("raw").trim(), of("ctx").trim())
                };
                // when the part is over, and when all is there
                let now = chars.partition_point(|c| c.time_s <= end + 1e-9);
                assert!(
                    one.place(&chars[..now]) && one.place(&chars),
                    "{} {r}",
                    case["raw"]
                );
                revs.push(one);
            }
            let last = display_chars_marked(&chars, &revs, true, &[]);
            assert_eq!(
                text(&last),
                case["last"].as_str().unwrap(),
                "{}",
                case["raw"]
            );
        }
    }

    /// T67.33e: a cleared text does not come back with a revision that has no raw text. The page has the same case.
    #[test]
    fn a_revision_without_a_raw_text_needs_the_text_before_it() {
        let mut r = rev(2.0, 2.6, "", "K1ABC");
        assert!(!r.place(&[]) && !r.place(&typed("CQ", 3.0)));
        assert!(r.place(&typed("TTTTT", 1.0)));
    }

    /// T67.7: what is underlined in the text of a second opinion and what its tooltip tells, on the vectors that the page is tested with too.
    #[test]
    fn a_second_opinion_marks_the_letters_and_tells_the_raw_words_as_the_page_does() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../../testdata/ui/second-marks.json")).unwrap();
        let cases = v["cases"].as_array().unwrap();
        assert!(cases.len() >= 18);
        for c in cases {
            let of = |key: &str| t(c[key].as_str().unwrap());
            let (raw, ctx) = (of("raw"), of("ctx"));
            let told: Vec<Option<String>> = second_marks(&raw, &ctx)
                .into_iter()
                .map(|m| m.map(|r| decode(&raw[r])))
                .collect();
            let wanted: Vec<Option<String>> = c["marks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m.as_str().map(str::to_string))
                .collect();
            assert_eq!(told, wanted, "{}", c["name"]);
        }
    }

    /// T67.7: the underlined characters of a second opinion are those of its marks (also a letter that stayed beside one that is gone), and each
    /// knows its raw words; a character that was left as it is has nothing to tell.
    #[test]
    fn the_letter_beside_a_gone_word_is_underlined_and_knows_what_stood_there() {
        let chars = typed("E HANS", 1.0);
        let r = AppliedRevision {
            second: true,
            ..rev(1.0, 1.5, "E HANS", "HANS")
        };
        let shown = display_chars_marked(&chars, &[placed(r.clone(), &chars)], true, &[]);
        let marks: Vec<_> = shown
            .iter()
            .map(|c| (c.changed, c.second.clone()))
            .collect();
        let was = Some(SecondMark::Word("E HANS".into()));
        assert_eq!(
            marks,
            [(true, was), (false, None), (false, None), (false, None)]
        );
        // the same words from the context: nothing was put in, nothing is underlined
        let ctx = placed(AppliedRevision { second: false, ..r }, &chars);
        let shown = display_chars_marked(&chars, &[ctx], true, &[]);
        assert!(shown.iter().all(|c| !c.changed && c.second.is_none()));
    }

    /// T67.7: the tooltip of a second opinion says in its first line what it is, then what the network had read; the sign counts the texts it stands for.
    #[test]
    fn the_tooltips_and_the_sign_of_a_second_opinion() {
        use crate::strings::{with_lang, Lang};
        with_lang(Lang::En, || {
            let word = |raw: &str| SecondMark::Word(raw.into());
            assert_eq!(word("QRL").hover(), "second opinion\nraw: QRL");
            assert_eq!(
                word("").hover(),
                "second opinion\nraw: nothing",
                "nothing stood there"
            );
            assert_eq!(word("QRL").sign(true) + &word("QRL").sign(false), "");
            let long = word(&"E ".repeat(60)).hover();
            assert!(long.ends_with('…'), "{long}");
            let gone = |raw: &str| SecondMark::Gone(raw.into());
            let nobody = "second opinion: nobody was sending";
            assert_eq!(gone("E E").hover(), format!("{nobody}\nraw: E E"));
            assert_eq!(gone("E E").sign(true), "noise");
            assert_eq!(gone("E E").sign(false), "…");
            assert_eq!(
                gone("E E\nT").hover(),
                format!("{nobody}\nraw: E E\nraw: T")
            );
            assert_eq!(gone("E E\nT").sign(true), "noise ×2");
            assert_eq!(gone("E E\nT").sign(false), "…");
            // the newest ones when there are many
            let many: Vec<String> = (1..=8).map(|i| i.to_string()).collect();
            let all = gone(&many.join("\n"));
            assert_eq!(all.sign(true), "noise ×8");
            let tip = all.hover();
            let lines: Vec<&str> = tip.lines().collect();
            assert_eq!(lines[..3], [nobody, "…", "raw: 3"]);
            assert_eq!(
                (lines.len(), lines.last()),
                (2 + GONE_LINES, Some(&"raw: 8"))
            );
        });
        with_lang(Lang::Pl, || {
            let tip = SecondMark::Gone("E E".into()).hover();
            assert_eq!(tip, "druga opinia: nikt nie nadawał\nsurowo: E E");
        });
    }
}
