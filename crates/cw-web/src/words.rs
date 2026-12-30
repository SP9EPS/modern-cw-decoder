//! Finished words of the transcript for the page (T18.3): the kind of each word comes from
//! `cw_lang::words::classify`, the code the desktop window colours with. A word is finished by the
//! space after it, the end of its paragraph or channel, the end of the stream, or a pause the rule
//! of `cw_lang::wordfeed::WordEnds` calls the end of the word (T34.31, the same rule as the desktop
//! window); a word still being sent has no kind (the page keeps the plain look, so colours do not jump).
//!
//! The tracker keeps the text of each channel AS THE PAGE SHOWS IT (T67.7): a revision takes the place of the raw letters it
//! replaces, with the time of the raw letter each revised letter stands for ([`own_times`]), so a word told after a revision is the
//! word on the screen, also when the border of two parts of a transmission lies inside it.

use cw_core::token::{encode, token_str, SPACE};
use cw_lang::revised::match_map;
use cw_lang::turns::TextTurns;
use cw_lang::wordfeed::WordEnds;
use cw_lang::words::{classify_masked, mask_low_confidence, WordKind, CALL_MIN_CONF};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Characters of each channel kept for the words of revisions.
const HISTORY: usize = 4000;
/// The time of a revised character is matched to the raw character with this slack.
const EPS: f64 = 1e-6;
/// Callsigns kept for a turn of the dial that is told of after them.
const CALLS_KEPT: usize = 64;

/// A finished word.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Word {
    /// Channel id.
    pub channel: u32,
    /// Stream time of the first character.
    pub t_start: f64,
    /// Stream time of the last character.
    pub t_end: f64,
    /// The word as decoded (prosigns as `<AR>`).
    pub text: String,
    /// `call`, `proc`, `report`, `number` or `plain`.
    pub kind: &'static str,
    /// Number of signs of the word (a prosign is one): the page finds the word by its end time and this number.
    pub n: usize,
    /// Only for the words of a revision: the place of its first sign counted from the first sign of the revised text (negative: before it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
}

/// `masked` is `text` with the characters below [`CALL_MIN_CONF`] as `?`: a word that is not a
/// callsign any more in that form (`TU5` read as `TU?`) is not coloured as one, which agrees with
/// the callsign chips.
fn word(channel: u32, t_start: f64, t_end: f64, text: String, masked: &str, n: usize) -> Word {
    let kind = classify_masked(&text, masked).as_str();
    Word {
        channel,
        t_start,
        t_end,
        text,
        kind,
        n,
        at: None,
    }
}

/// One sign of the text of a channel as shown.
#[derive(Clone, Debug)]
struct Sign {
    /// Stream time (of the raw letter it is, for a revised one).
    t: f64,
    /// Text of the sign (`" "` for a space, a prosign as `<AR>`).
    text: String,
    /// Confidence (1.0 for a revised sign: it is a corrected reading).
    conf: f32,
    /// A paragraph begins with this sign.
    brk: bool,
}

impl Sign {
    fn is_space(&self) -> bool {
        self.text == " "
    }
}

/// The text of the paragraph a revision belongs to, as shown, for the label of its sender.
#[derive(Clone, Debug, PartialEq)]
pub struct ParagraphText {
    /// Stream time of the first letter of the paragraph (names it).
    pub t_start: f64,
    /// The words that are finished (the one still being sent is left out).
    pub words: Vec<String>,
    /// Stream time of the first letter of the last of them (of the paragraph when there are none).
    pub last_start: f64,
}

/// What a revision does to the text of the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Revised {
    /// The words that have a letter of the revised stretch (with `at`), joined to the letters beside it.
    pub words: Vec<Word>,
    /// The paragraph of the revision.
    pub paragraph: Option<ParagraphText>,
}

/// The time of each revised sign: the time of the raw sign it stands for. `map[j]` is the raw sign that revised sign `j` is (`None`:
/// the context changed or added it, [`match_map`]); an unchanged sign has its own time, a changed one the time of the raw sign it
/// replaces (the last of the replaced stretch when there are more), an added one without anything removed the time of the sign
/// before it. The page has the same rule (`applyRevision` of `web/transcript.js`), and so has the program (`AppliedRevision::place`),
/// where only a sign added before the first raw one comes a little before it.
pub fn own_times(map: &[Option<usize>], raw: &[f64], t_start: f64) -> Vec<f64> {
    let (mut next, mut out) = (0usize, Vec::with_capacity(map.len()));
    for (j, m) in map.iter().enumerate() {
        let end = map[j..]
            .iter()
            .flatten()
            .next()
            .copied()
            .unwrap_or(raw.len());
        let i = m.unwrap_or(if next < end {
            next
        } else {
            next.saturating_sub(1)
        });
        next = i + 1;
        out.push(
            raw.get(i.min(raw.len().saturating_sub(1)))
                .map_or(t_start, |t| *t),
        );
    }
    out
}

/// The signs of a text as the decoder sends them: a prosign (`<SK>`) is one, every other character is one.
fn signs(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let mut n = c.len_utf8();
        if c == '<' {
            if let Some(end) = rest.find('>') {
                if end > 1 && rest[1..end].chars().all(|x| x.is_ascii_uppercase()) {
                    n = end + 1;
                }
            }
        }
        out.push(&rest[..n]);
        rest = &rest[n..];
    }
    out
}

/// The first and last index of the word that holds sign `i` (not a space): a space or the begin of a paragraph ends a word.
fn word_span(h: &VecDeque<Sign>, i: usize) -> (usize, usize) {
    let (mut a, mut b) = (i, i);
    while a > 0 && !h[a].brk && !h[a - 1].is_space() {
        a -= 1;
    }
    while b + 1 < h.len() && !h[b + 1].brk && !h[b + 1].is_space() {
        b += 1;
    }
    (a, b)
}

/// The word of the signs `a..=b` of `channel`.
fn word_of(channel: u32, h: &VecDeque<Sign>, a: usize, b: usize) -> Word {
    let text: String = (a..=b).map(|i| h[i].text.as_str()).collect();
    let masked = mask_low_confidence(
        (a..=b).map(|i| (h[i].text.as_str(), h[i].conf)),
        CALL_MIN_CONF,
    );
    word(channel, h[a].t, h[b].t, text, &masked, b - a + 1)
}

/// Collects the characters of each channel into words.
#[derive(Clone, Debug, Default)]
pub struct WordTracker {
    /// The text of each channel as shown, at most [`HISTORY`] signs.
    history: BTreeMap<u32, VecDeque<Sign>>,
    /// Channels whose last word is being sent: not told yet.
    open: BTreeSet<u32>,
    /// Channels whose next sign begins a paragraph.
    brk_next: BTreeSet<u32>,
    /// When the word being sent ends without a space.
    ends: WordEnds,
    /// When the dial of the radio was turned fast: a word of that time is no callsign.
    turns: TextTurns,
    /// The newest callsigns told, at most [`CALLS_KEPT`]: a reading of the dial can come after the word.
    calls: VecDeque<Word>,
    /// Channels of which a revision took the newest text away whole, or whose transmission is over, with its time: a letter that comes next begins a word.
    gaps: BTreeMap<u32, f64>,
    /// The words without their beginning or their end: the first word of a channel (T67.69) and those at a hole in the sound (T44.43), by the times of
    /// their letters (from, to). They are no callsigns, also after a revision.
    cuts: BTreeMap<u32, Vec<(f64, f64)>>,
}

/// The most letters of cut words kept of a channel.
const CUTS_KEPT: usize = 128;

impl WordTracker {
    /// The word with the look it has: a callsign heard around a fast turn of the dial, or one without its beginning, is a plain word, for it names nobody.
    fn judged(&mut self, mut w: Word) -> Word {
        let call = WordKind::Call.as_str();
        let mut cuts = self.cuts.get(&w.channel).into_iter().flatten();
        let cut = cuts.any(|c| w.t_start <= c.1 + EPS && c.0 <= w.t_end + EPS);
        if w.kind == call && (cut || self.turns.hides(w.t_start, w.t_end)) {
            w.kind = WordKind::Plain.as_str();
        } else if w.kind == call {
            if self.calls.len() == CALLS_KEPT {
                self.calls.pop_front();
            }
            self.calls.push_back(w.clone());
        }
        w
    }

    /// The dial of the radio moved the tones by `delta_hz`, read at the stream time `at_s` (`cw_lang::turns`). Returns the words told as callsigns
    /// that are none after it.
    pub fn note_turn(&mut self, delta_hz: f64, at_s: f64) -> Vec<Word> {
        if !self.turns.note(delta_hz, at_s) {
            return Vec::new();
        }
        let calls = std::mem::take(&mut self.calls);
        let (now_plain, still): (VecDeque<Word>, VecDeque<Word>) = calls
            .into_iter()
            .partition(|w| self.turns.hides(w.t_start, w.t_end));
        self.calls = still;
        now_plain.into_iter().map(|w| self.judged(w)).collect()
    }

    /// A decoded character of `channel` (`text` is its text, `" "` for a space, `conf` its
    /// confidence). Returns the word this character finished (a space finishes the word before it, and so does a letter after a text that
    /// a revision took away: a space stands in the place of that text).
    pub fn on_char(&mut self, channel: u32, time_s: f64, text: &str, conf: f32) -> Option<Word> {
        let brk = self.brk_next.remove(&channel);
        let last = self.history.get(&channel).and_then(VecDeque::back);
        let two_words = !brk && text != " " && last.is_some_and(|s| !s.is_space());
        let gap = self.gaps.remove(&channel).filter(|_| two_words);
        let done = gap.and_then(|t| self.on_char(channel, t, " ", 1.0));
        let h = self.history.entry(channel).or_default();
        h.push_back(Sign {
            t: time_s,
            text: text.to_string(),
            conf,
            brk,
        });
        while h.len() > HISTORY {
            h.pop_front();
        }
        if text == " " {
            return self.finish_channel(channel);
        }
        self.ends.on_char(channel, time_s);
        self.open.insert(channel);
        done
    }

    /// A paragraph begins with the next character of `channel`: the word being sent ends (and is returned).
    pub fn begin_paragraph(&mut self, channel: u32) -> Option<Word> {
        let done = self.finish_channel(channel);
        self.brk_next.insert(channel);
        done
    }

    /// A transmission of `channel` is over and its text is judged up to `t` (the final text ends with a space there, T67.41): what comes after it is
    /// another word. `None` when a space or a paragraph stands there anyway; else the words that this parts, with their looks (none when the next
    /// letter has yet to come).
    pub fn word_over(&mut self, channel: u32, t: f64) -> Option<Vec<Word>> {
        let h = self.history.get_mut(&channel)?;
        let at = h.partition_point(|s| s.t <= t + EPS);
        if at == 0 || h[at - 1].is_space() || h.get(at).is_some_and(|s| s.is_space() || s.brk) {
            return None;
        }
        if at == h.len() {
            self.gaps.insert(channel, t);
            return Some(Vec::new());
        }
        h.insert(
            at,
            Sign {
                t,
                text: " ".to_string(),
                conf: 1.0,
                brk: false,
            },
        );
        let (before, after) = (word_span(h, at - 1), word_span(h, at + 1));
        // the word still being sent is told when it ends
        let open = self.open.contains(&channel) && after.1 + 1 == h.len();
        let spans = [Some(before), (!open).then_some(after)];
        let words: Vec<Word> = (spans.into_iter().flatten())
            .map(|(a, b)| word_of(channel, h, a, b))
            .collect();
        Some(words.into_iter().map(|w| self.judged(w)).collect())
    }

    /// Drops everything kept for `channel` (it is closed and no event can name it again).
    pub fn forget(&mut self, channel: u32) {
        self.history.remove(&channel);
        self.open.remove(&channel);
        self.brk_next.remove(&channel);
        self.gaps.remove(&channel);
        self.cuts.remove(&channel);
        self.ends.forget(channel);
    }

    /// The key silence of `channel` (seconds since the last key-down of its key mask), or `None`
    /// for a channel without a key mask; set before each [`WordTracker::tick`].
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        self.ends.set_key_silence(channel, silence_s);
    }

    /// Stream time advanced to `now_s` (every 0.5 s): the words whose pause says they are over.
    pub fn tick(&mut self, now_s: f64) -> Vec<Word> {
        self.ends
            .tick(now_s)
            .into_iter()
            .filter_map(|c| self.finish_channel(c))
            .collect()
    }

    /// The number of channels and of characters kept for revisions (for tests).
    pub fn retained(&self) -> (usize, usize) {
        (
            self.history.len(),
            self.history.values().map(VecDeque::len).sum(),
        )
    }

    /// Finishes the word of `channel` being sent, if any (a new paragraph, a closed channel). When a letter comes after a word that was
    /// told (no space between), the whole joined word is told again at its end.
    pub fn finish_channel(&mut self, channel: u32) -> Option<Word> {
        self.ends.end_word(channel);
        if !self.open.remove(&channel) {
            return None;
        }
        let h = self.history.get(&channel)?;
        let e = h.iter().rposition(|s| !s.is_space())?;
        let (a, b) = word_span(h, e);
        let w = word_of(channel, h, a, b);
        Some(self.judged(w))
    }

    /// The word that is sent on `channel` is cut (`EngineEvent::WordCut`): it has no beginning or no end; its letters are known up to `time_s`.
    fn note_cut(&mut self, channel: u32, time_s: f64) {
        let first = self.history.get(&channel).is_none_or(|h| {
            let open = h.iter().rev().take_while(|s| !s.is_space()).count();
            h.iter().take(h.len() - open).all(Sign::is_space)
        });
        // (a letter of the first word may be written anew before the time of the raw one; to another one the decoder may have glued a whole word, which the
        // second opinion parts from it)
        let from_s = if first { f64::NEG_INFINITY } else { time_s };
        let cuts = self.cuts.entry(channel).or_default();
        cuts.push((from_s, time_s));
        if cuts.len() > CUTS_KEPT {
            cuts.remove(0);
        }
    }

    /// The program ended the reading of `channel` in the middle of its last word (`EngineEvent::WordCut`), or the sound has a hole there: that word with a plain look, whatever its
    /// letters are like.
    pub fn cut_word(&mut self, channel: u32) -> Option<Word> {
        let w = self.finish_channel(channel)?;
        self.note_cut(channel, w.t_end);
        self.calls
            .retain(|c| c.channel != channel || c.t_start < w.t_start);
        Some(Word {
            kind: WordKind::Plain.as_str(),
            ..w
        })
    }

    /// The first word of `channel`, or the first one after a hole in the sound, has no beginning (`EngineEvent::WordCut` with `start`); its letters are known
    /// up to `time_s`.
    pub fn cut_start(&mut self, channel: u32, time_s: f64) {
        self.note_cut(channel, time_s);
    }

    /// Finishes the words of all channels (the end of the stream or a change of mode).
    pub fn finish_all(&mut self) -> Vec<Word> {
        let ids: Vec<u32> = self.open.iter().copied().collect();
        ids.into_iter()
            .filter_map(|c| self.finish_channel(c))
            .collect()
    }

    /// A revision of the text `raw` of `channel` (between the stream times `t_start` and `t_end`) into `ctx`: the revised signs take the place
    /// of the raw ones in the text kept (each with the time of the raw sign it stands for, [`own_times`]), and the words that have a sign
    /// of the revised stretch are told, joined to the signs before and after it when no space stands between (a word cut by the border of
    /// two parts); a word beside the stretch that lost a letter there as well. Where the whole text is taken away between two letters a
    /// space stands in its place, as on the page. The word still being sent is not told; when it ends it is told whole. A letter that the
    /// context left alone keeps its confidence, one of a second opinion (`second`) is certain. Nothing changes (and nothing is told) when
    /// the text kept for the revised stretch is not exactly `raw`, as the page refuses such a revision.
    pub fn on_revision(
        &mut self,
        channel: u32,
        t_start: f64,
        t_end: f64,
        raw: &str,
        ctx: &str,
        second: bool,
    ) -> Revised {
        let none = Revised::default();
        let (raw_signs, ctx_signs) = (signs(raw), signs(ctx));
        let token = |sign: &&str| -> Option<u8> {
            if *sign == " " {
                Some(SPACE)
            } else {
                encode(sign).ok().and_then(|t| t.first().copied())
            }
        };
        let (Some(raw_tokens), Some(ctx_tokens)) = (
            raw_signs.iter().map(token).collect::<Option<Vec<u8>>>(),
            ctx_signs.iter().map(token).collect::<Option<Vec<u8>>>(),
        ) else {
            return none;
        };
        let Some(h) = self.history.get_mut(&channel) else {
            return none;
        };
        let Some(lo) = h.iter().position(|s| s.t >= t_start - EPS) else {
            return none;
        };
        let mut hi = lo;
        while hi < h.len() && h[hi].t <= t_end + EPS {
            hi += 1;
        }
        if hi == lo {
            return none;
        }
        // the page revises the newest paragraph that has a letter in the range: a range that goes over a paragraph begins at its last one
        let mut start = (lo..hi).rev().find(|&i| h[i].brk).unwrap_or(lo);
        // the space of a pause that the page keeps in the paragraph before: raw has it, the paragraph of the revision has it not
        if raw_signs.first() == Some(&" ") && h[start].brk && start > 0 && h[start - 1].is_space() {
            start -= 1;
        }
        let same = |from: usize| {
            hi - from == raw_signs.len() && (from..hi).zip(&raw_signs).all(|(i, r)| h[i].text == *r)
        };
        if !same(start) {
            // the space of a long pause may have the time of the letter after it: then it is no part of the revised text
            if !(h[start].is_space() && raw_signs.first() != Some(&" ") && same(start + 1)) {
                return none;
            }
            start += 1;
        }
        let old_brk = (start..hi).any(|i| h[i].brk);
        let raw_times: Vec<f64> = (start..hi).map(|i| h[i].t).collect();
        let raw_conf: Vec<f32> = (start..hi).map(|i| h[i].conf).collect();
        let map = match_map(&raw_tokens, &ctx_tokens);
        let times = own_times(&map, &raw_times, t_start);
        let mut new: Vec<Sign> = ctx_tokens
            .iter()
            .zip(&times)
            .zip(&map)
            .map(|((&tok, &t), m)| {
                let read = m.filter(|_| !second).and_then(|i| raw_conf.get(i));
                Sign {
                    t,
                    text: token_str(tok).unwrap_or("?").to_string(),
                    conf: read.copied().unwrap_or(1.0),
                    brk: false,
                }
            })
            .collect();
        let tail: Vec<Sign> = h.drain(hi..).collect();
        // the whole text is gone: what stands on its two sides are two words (a space between them; the second one may not be here yet)
        let had_letter = raw_signs.iter().any(|s| *s != " ");
        let word_before = !old_brk && start > 0 && !h[start - 1].is_space();
        if had_letter && new.is_empty() && word_before {
            match tail.first() {
                None => {
                    self.gaps.insert(channel, t_start);
                }
                Some(s) if s.is_space() || s.brk => {}
                Some(_) => new.push(Sign {
                    t: t_start,
                    text: " ".to_string(),
                    conf: 1.0,
                    brk: false,
                }),
            }
        }
        let n_new = new.len();
        h.truncate(start);
        h.extend(new);
        h.extend(tail);
        // a paragraph that began inside the stretch begins at its first letter now
        if old_brk {
            match (start..start + n_new).find(|&i| !h[i].is_space()) {
                Some(i) => h[i].brk = true,
                None if start + n_new < h.len() => h[start + n_new].brk = true,
                None => {
                    self.brk_next.insert(channel);
                }
            }
        }
        let end_new = start + n_new;
        // a space at the end of the revised text ends the word that was being sent
        if h.back().is_none_or(Sign::is_space) {
            self.open.remove(&channel);
            self.ends.end_word(channel);
        }
        let len = h.len();
        let open = self.open.contains(&channel);
        let mut spans: Vec<(usize, usize)> = Vec::new();
        // (the words beside the stretch that were one with a letter of it, or are one now that a space between them is gone)
        let joined = |edge: Option<&&str>| !had_letter || edge != Some(&" ");
        if word_before && joined(raw_signs.first()) {
            spans.push(word_span(h, start - 1));
        }
        let mut i = start;
        while i < end_new {
            if h[i].is_space() {
                i += 1;
                continue;
            }
            let (a, b) = word_span(h, i);
            spans.push((a, b));
            i = b + 1;
        }
        let word_after = end_new < len && !h[end_new].is_space() && !h[end_new].brk;
        if word_after && joined(raw_signs.last()) {
            spans.push(word_span(h, end_new));
        }
        spans.dedup();
        let mut told: Vec<Word> = spans
            .iter()
            // the word still being sent is told when it ends
            .filter(|&&(_, b)| !(open && b + 1 == len))
            .map(|&(a, b)| {
                let mut w = word_of(channel, h, a, b);
                w.at = Some(a as i64 - start as i64);
                w
            })
            .collect();
        // the paragraph of the revision as shown
        let anchor = (start..end_new)
            .find(|&i| !h[i].is_space())
            .unwrap_or(start);
        let paragraph = (anchor < len)
            .then(|| (0..=anchor).rev().find(|&i| h[i].brk))
            .flatten()
            .map(|p| {
                let q = (p + 1..len).find(|&i| h[i].brk).unwrap_or(len);
                let mut words: Vec<String> = Vec::new();
                let mut starts: Vec<f64> = Vec::new();
                let mut fresh = true;
                for s in (p..q).map(|i| &h[i]) {
                    if s.is_space() {
                        fresh = true;
                    } else if fresh {
                        words.push(s.text.clone());
                        starts.push(s.t);
                        fresh = false;
                    } else if let Some(w) = words.last_mut() {
                        w.push_str(&s.text);
                    }
                }
                if q == len && open && !h[len - 1].is_space() {
                    words.pop();
                    starts.pop();
                }
                ParagraphText {
                    t_start: h[p].t,
                    words,
                    last_start: starts.last().copied().unwrap_or(h[p].t),
                }
            });
        for w in &mut told {
            *w = self.judged(w.clone());
        }
        Revised {
            words: told,
            paragraph,
        }
    }
}

/// The JSON event of finished words, `None` when there are none:
/// `{"type":"words","words":[{"channel":0,"t_start":1.0,"t_end":2.0,"text":"SP9ABC","kind":"call","n":6}]}`.
pub fn words_json(words: &[Word]) -> Option<String> {
    words_event(words, false)
}

/// The JSON event of the words of a revision, `None` when there are none: as [`words_json`] with `"revised":true`, and each word has `at`.
pub fn revised_words_json(words: &[Word]) -> Option<String> {
    words_event(words, true)
}

fn words_event(words: &[Word], revised: bool) -> Option<String> {
    if words.is_empty() {
        return None;
    }
    #[derive(Serialize)]
    struct E<'a> {
        r#type: &'static str,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        revised: bool,
        words: &'a [Word],
    }
    serde_json::to_string(&E {
        r#type: "words",
        revised,
        words,
    })
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(t: &mut WordTracker, ch: u32, start: f64, text: &str) -> Vec<Word> {
        let mut out = Vec::new();
        for (i, c) in text.chars().enumerate() {
            out.extend(t.on_char(ch, start + 0.1 * i as f64, &c.to_string(), 0.9));
        }
        out
    }

    impl WordTracker {
        /// A revision of the context.
        fn revise(&mut self, ch: u32, from: f64, to: f64, raw: &str, ctx: &str) -> Revised {
            self.on_revision(ch, from, to, raw, ctx, false)
        }
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// The words of a revision as `(text, kind, at, n)`.
    fn shape(r: &Revised) -> Vec<(&str, &'static str, i64, usize)> {
        r.words
            .iter()
            .map(|w| (w.text.as_str(), w.kind, w.at.unwrap(), w.n))
            .collect()
    }

    #[test]
    fn a_transmission_that_is_over_ends_its_word() {
        let texts = |w: &[Word]| w.iter().map(|w| w.text.clone()).collect::<Vec<_>>();
        // the next letters are here already: both words are told, but for the one that is still being sent
        let mut t = WordTracker::default();
        feed(&mut t, 0, 21.0, "JE3A");
        feed(&mut t, 0, 24.9, "5NN");
        assert_eq!(texts(&t.word_over(0, 24.0).unwrap()), ["JE3A"]);
        assert_eq!(texts(&feed(&mut t, 0, 25.3, " ")), ["5NN"]);
        // there is a space now: nothing more is told
        assert_eq!(t.word_over(0, 24.0), None);
        assert_eq!(t.word_over(0, 25.4), None);
        // the word after it is over too
        feed(&mut t, 1, 21.0, "JE3A");
        feed(&mut t, 1, 24.9, "5NN 25 ");
        assert_eq!(texts(&t.word_over(1, 24.0).unwrap()), ["JE3A", "5NN"]);
        // the next letter comes later: a space of its own makes no second one, and a paragraph needs none
        feed(&mut t, 2, 21.0, "JE3A");
        assert_eq!(t.word_over(2, 24.0), Some(Vec::new()));
        assert_eq!(texts(&feed(&mut t, 2, 24.9, "5NN ")), ["JE3A", "5NN"]);
        assert_eq!(t.word_over(3, 24.0), None, "a channel without text");
        feed(&mut t, 4, 21.0, "JE3A");
        t.begin_paragraph(4);
        feed(&mut t, 4, 27.0, "5NN");
        assert_eq!(t.word_over(4, 24.0), None);
    }

    #[test]
    fn a_callsign_of_a_fast_turn_is_a_plain_word_also_when_the_turn_is_told_later() {
        let mut t = WordTracker::default();
        let kinds = |w: &[Word]| w.iter().map(|w| w.kind).collect::<Vec<_>>();
        assert_eq!(kinds(&feed(&mut t, 0, 1.0, "SP9ABC ")), ["call"]);
        assert_eq!(kinds(&feed(&mut t, 0, 9.5, "SP9ABC ")), ["call"]);
        assert!(t.note_turn(-9.0, 10.0).is_empty(), "a slow turn");
        // the word before the turn stays
        let w = t.note_turn(-50.0, 10.0);
        assert_eq!((w.len(), w[0].kind, w[0].t_start), (1, "plain", 9.5));
        assert!(t.note_turn(-50.0, 10.25).is_empty());
        let w = feed(&mut t, 0, 11.0, "CQ LZ3GT ");
        assert_eq!(kinds(&w), ["proc", "plain"]);
        // the context's reading of it as well
        let r = t.revise(0, 11.3, 11.7, "LZ3GT", "LZ3GR");
        assert_eq!(kinds(&r.words), ["plain"]);
        assert_eq!(kinds(&feed(&mut t, 0, 15.0, "SP9ABC ")), ["call"]);
    }

    #[test]
    fn a_space_finishes_a_word_with_its_kind_and_times() {
        let mut t = WordTracker::default();
        let w = feed(&mut t, 0, 1.0, "CQ SP9ABC 5NN K ");
        let got: Vec<(&str, &str, usize)> =
            w.iter().map(|w| (w.text.as_str(), w.kind, w.n)).collect();
        assert_eq!(
            got,
            [
                ("CQ", "proc", 2),
                ("SP9ABC", "call", 6),
                ("5NN", "report", 3),
                ("K", "proc", 1)
            ]
        );
        assert!(near(w[1].t_start, 1.3) && near(w[1].t_end, 1.8));
        assert!(w.iter().all(|w| w.at.is_none()));
    }

    #[test]
    fn a_word_with_an_unsure_digit_is_not_a_callsign_any_more() {
        // `TU5` with an unsure `5` reads `TU?` (as the chips do): plain; `SP9XY5` keeps its digit
        let mut t = WordTracker::default();
        let mut got = Vec::new();
        for (i, (c, conf)) in [("T", 0.9), ("U", 0.9), ("5", 0.3), (" ", 1.0)]
            .into_iter()
            .enumerate()
        {
            got.extend(t.on_char(0, 1.0 + 0.1 * i as f64, c, conf));
        }
        for (i, (c, conf)) in [
            ("S", 0.9),
            ("P", 0.9),
            ("9", 0.9),
            ("X", 0.9),
            ("Y", 0.9),
            ("5", 0.3),
            (" ", 1.0),
        ]
        .into_iter()
        .enumerate()
        {
            got.extend(t.on_char(0, 3.0 + 0.1 * i as f64, c, conf));
        }
        let k: Vec<(&str, &str)> = got.iter().map(|w| (w.text.as_str(), w.kind)).collect();
        assert_eq!(k, [("TU5", "plain"), ("SP9XY5", "call")]);
    }

    #[test]
    fn a_word_still_being_sent_has_no_event_until_it_is_finished() {
        let mut t = WordTracker::default();
        assert!(feed(&mut t, 0, 1.0, "SP9AB").is_empty());
        let w = t.finish_channel(0).unwrap();
        assert_eq!((w.text.as_str(), w.kind), ("SP9AB", "call"));
        assert!(t.finish_channel(0).is_none());
        // words of different channels do not mix
        feed(&mut t, 0, 5.0, " DE");
        feed(&mut t, 1, 5.0, "TEST");
        let all = t.finish_all();
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].text.as_str(), all[1].text.as_str()), ("DE", "TEST"));
    }

    #[test]
    fn the_last_word_of_a_transmission_ends_after_its_pause_without_a_space() {
        // T34.31: the rule of `cw_lang::wordfeed` (the desktop window's): keyed at 0.1 s per
        // character, the word waits for the 1 s floor after the tick it arrived at
        let mut t = WordTracker::default();
        assert!(feed(&mut t, 0, 1.0, "SP9ABC").is_empty());
        assert!(t.tick(1.5).is_empty(), "arrived at this tick");
        assert!(
            t.tick(2.0).is_empty(),
            "half a second is a pause inside a word"
        );
        let w = t.tick(2.5);
        assert_eq!(w.len(), 1);
        assert_eq!((w[0].text.as_str(), w[0].kind), ("SP9ABC", "call"));
        assert!(t.tick(3.0).is_empty(), "finished once");
        // a key mask that is still down keeps the word open; one second of its silence ends it
        feed(&mut t, 1, 5.0, "TU");
        t.set_key_silence(1, Some(0.3));
        assert!(t.tick(5.5).is_empty());
        assert!(t.tick(6.0).is_empty());
        t.set_key_silence(1, Some(1.0));
        assert_eq!(t.tick(6.5)[0].text, "TU");
        // a closed channel is forgotten
        feed(&mut t, 2, 7.0, "K");
        t.forget(2);
        assert!(t.tick(20.0).is_empty());
    }

    #[test]
    fn a_letter_after_a_word_told_by_its_pause_tells_the_joined_word_at_its_end() {
        let mut t = WordTracker::default();
        feed(&mut t, 0, 1.0, "SP9A");
        assert!(t.tick(1.5).is_empty());
        t.tick(2.0);
        let w = t.tick(2.5);
        assert_eq!(w[0].text, "SP9A");
        let w = feed(&mut t, 0, 3.0, "BC ");
        assert_eq!((w[0].text.as_str(), w[0].n), ("SP9ABC", 6));
        assert!(near(w[0].t_start, 1.0) && near(w[0].t_end, 3.1));
    }

    #[test]
    fn own_times_follow_the_raw_sign_each_revised_sign_stands_for() {
        let raw = [1.0, 2.0, 3.0, 4.0];
        // unchanged, changed (the raw one), added after (the one before), unchanged
        assert_eq!(
            own_times(&[Some(0), None, None, Some(2)], &raw, 0.0),
            [1.0, 2.0, 2.0, 3.0]
        );
        // two raw signs replaced by one: the last of them is not used; by three: the last is shared
        assert_eq!(
            own_times(&[Some(0), None, Some(3)], &raw, 0.0),
            [1.0, 2.0, 4.0]
        );
        assert_eq!(
            own_times(&[Some(0), None, None, None, Some(3)], &raw, 0.0),
            [1.0, 2.0, 3.0, 3.0, 4.0]
        );
        // an added first sign takes the first one; nothing raw: the start
        assert_eq!(own_times(&[None, Some(0)], &raw, 0.0), [1.0, 1.0]);
        assert_eq!(own_times(&[None], &[], 7.5), [7.5]);
        assert!(own_times(&[], &raw, 0.0).is_empty());
    }

    /// "CQ SP9A8C K " at 10.0, 0.1 s a sign.
    fn exchange() -> WordTracker {
        let mut t = WordTracker::default();
        feed(&mut t, 0, 10.0, "CQ SP9A8C K ");
        t
    }
    const RAW: &str = "CQ SP9A8C K ";

    #[test]
    fn a_revised_text_gives_the_words_as_shown_with_the_times_of_their_raw_letters() {
        let mut t = exchange();
        let r = t.revise(0, 10.0, 11.1, RAW, "CQ SP9ABC K ");
        assert_eq!(
            shape(&r),
            [
                ("CQ", "proc", 0, 2),
                ("SP9ABC", "call", 3, 6),
                ("K", "proc", 10, 1)
            ]
        );
        assert!(near(r.words[1].t_start, 10.3) && near(r.words[1].t_end, 10.8));
        // a confirmed text is told the same
        let mut t = exchange();
        let same = t.revise(0, 10.0, 11.1, RAW, RAW);
        assert_eq!(same.words.len(), 3);
        // the history holds the shown text: the same range reads as the revised text now
        assert!(t
            .revise(0, 10.0, 11.1, "CQ SP9ABC K ", RAW)
            .words
            .is_empty());
    }

    #[test]
    fn a_longer_revised_text_takes_the_time_of_the_letter_before_and_a_shorter_one_keeps_the_others(
    ) {
        let mut t = exchange();
        let r = t.revise(0, 10.0, 11.1, RAW, "CQ SP9ABC/P K ");
        assert_eq!(r.words[1].text, "SP9ABC/P");
        assert_eq!(r.words[1].n, 8);
        // `/` and `P` are added after the changed letter: they have its time; the word after has its own
        assert!(near(r.words[1].t_end, 10.8), "{:?}", r.words[1]);
        assert!(near(r.words[2].t_start, 11.0), "{:?}", r.words[2]);
        let mut t = exchange();
        let r = t.revise(0, 10.0, 11.1, RAW, "CQ SP9AC K ");
        assert_eq!(r.words[1].text, "SP9AC");
        assert!(near(r.words[1].t_end, 10.8) && near(r.words[2].t_start, 11.0));
    }

    /// T67.69: the first word without its beginning is a plain word, also after a revision; the next one is a callsign.
    #[test]
    fn the_first_word_without_its_beginning_is_a_plain_word() {
        for cut in [false, true] {
            let look = if cut { "plain" } else { "call" };
            let mut t = WordTracker::default();
            if cut {
                t.cut_start(0, 1.4);
            }
            let w = feed(&mut t, 0, 1.0, "K1ABC DL1XYZ ");
            assert_eq!([w[0].kind, w[1].kind], [look, "call"]);
            let r = t.revise(0, 1.0, 2.3, "K1ABC DL1XYZ ", "L1ABC DL1XYZ ");
            assert_eq!(r.words[0].text, "L1ABC");
            assert_eq!([r.words[0].kind, r.words[1].kind], [look, "call"]);
        }
    }

    /// T44.43: the words at a hole in the sound are plain ones, also after a revision that parts a whole word from the cut one; the others are callsigns.
    #[test]
    fn the_words_at_a_hole_are_plain_words() {
        let mut t = WordTracker::default();
        assert_eq!(feed(&mut t, 0, 1.0, "K1ABC ")[0].kind, "call");
        // the end is missing
        feed(&mut t, 0, 2.0, "DL1A");
        assert_eq!(t.cut_word(0).unwrap().kind, "plain");
        feed(&mut t, 0, 2.5, " ");
        // the beginning is missing: told before the first letter and after each
        t.cut_start(0, 5.0);
        feed(&mut t, 0, 5.0, "1ABC");
        t.cut_start(0, 5.3);
        assert_eq!(feed(&mut t, 0, 5.4, " ")[0].kind, "plain");
        assert_eq!(feed(&mut t, 0, 6.0, "SP9XYZ ")[0].kind, "call");
    }

    #[test]
    fn a_word_cut_by_the_border_of_two_parts_is_told_as_shown() {
        // part 1 "CQ SP9X" (the word is still being sent), revised to "CQ SP9A"; part 2 "BC K " follows
        let mut t = WordTracker::default();
        feed(&mut t, 0, 1.0, "CQ SP9X");
        let r = t.revise(0, 1.0, 1.6, "CQ SP9X", "CQ SP9A");
        assert_eq!(shape(&r), [("CQ", "proc", 0, 2)], "the open word waits");
        let w = feed(&mut t, 0, 1.7, "BC K ");
        assert_eq!(w[0].text, "SP9ABC", "told whole at its end: {w:?}");
        assert_eq!((w[0].kind, w[0].n), ("call", 6));
        assert!(near(w[0].t_start, 1.3) && near(w[0].t_end, 1.8));
        // part 2 revised: the word is told again with its place before the part
        let r = t.revise(0, 1.7, 2.1, "BC K ", "BC K ");
        assert_eq!(r.words[0].text, "SP9ABC");
        assert_eq!(r.words[0].at, Some(-4));
        assert_eq!(r.words[1].at, Some(3));
    }

    #[test]
    fn the_letters_of_the_second_part_may_come_before_the_revision_of_the_first() {
        let mut t = WordTracker::default();
        feed(&mut t, 0, 1.0, "CQ SP9X");
        let w = feed(&mut t, 0, 1.7, "BC K ");
        assert_eq!(w[0].text, "SP9XBC");
        // the revision of part 1 changes the word the page shows: it is told joined to the letters after the part
        let r = t.revise(0, 1.0, 1.6, "CQ SP9X", "CQ SP9A");
        assert_eq!(
            shape(&r),
            [("CQ", "proc", 0, 2), ("SP9ABC", "call", 3, 6)],
            "{r:?}"
        );
        assert!(near(r.words[1].t_end, 1.8));
        // a revision of part 2 that is confirmed tells the joined word with a place before it
        let r = t.revise(0, 1.7, 2.1, "BC K ", "BC K ");
        assert_eq!(r.words[0].at, Some(-4));
        assert_eq!(r.words[0].text, "SP9ABC");
    }

    #[test]
    fn a_revision_that_is_empty_or_only_a_space_or_ends_with_a_space() {
        // empty: the letters on both sides of the stretch are two words, with a space between them
        let mut t = WordTracker::default();
        feed(&mut t, 0, 1.0, "AB CD ");
        let r = t.revise(0, 1.1, 1.3, "B C", "");
        assert_eq!(shape(&r), [("A", "plain", -1, 1), ("D", "plain", 1, 1)]);
        assert_eq!(t.retained().1, 4);
        // the word before was whole already, the one after it lost a letter
        let mut t = WordTracker::default();
        feed(&mut t, 0, 1.0, "AB CD ");
        let r = t.revise(0, 1.2, 1.3, " C", "");
        assert_eq!(shape(&r), [("D", "plain", 1, 1)]);
        // only the space between two words is taken away: they are one
        let mut t = WordTracker::default();
        feed(&mut t, 0, 1.0, "AB CD ");
        let r = t.revise(0, 1.2, 1.2, " ", "");
        assert_eq!(shape(&r), [("ABCD", "plain", -2, 4)]);
        // a whole word taken away with its space: nothing is joined, nothing told
        let mut t = WordTracker::default();
        feed(&mut t, 0, 1.0, "AB CD EF ");
        assert!(t.revise(0, 1.3, 1.5, "CD ", "").words.is_empty());
        // only a space
        let mut t = WordTracker::default();
        feed(&mut t, 0, 1.0, "AB ");
        let r = t.revise(0, 1.0, 1.1, "AB", " ");
        assert!(r.words.is_empty());
        assert_eq!(r.paragraph, None, "no paragraph began");
        // ends with a space while the word was being sent: it is told, and no longer open
        let mut t = WordTracker::default();
        feed(&mut t, 0, 10.0, "CQ SP9A8C");
        let r = t.revise(0, 10.0, 10.8, "CQ SP9A8C", "CQ SP9ABC ");
        assert_eq!(shape(&r)[1], ("SP9ABC", "call", 3, 6));
        assert!(t.finish_channel(0).is_none());
        // and one that is still being sent is not told
        let mut t = WordTracker::default();
        feed(&mut t, 0, 10.0, "CQ SP9A8C");
        let r = t.revise(0, 10.0, 10.8, "CQ SP9A8C", "CQ SP9ABC");
        assert_eq!(shape(&r), [("CQ", "proc", 0, 2)]);
        let w = t.finish_channel(0).unwrap();
        assert_eq!((w.text.as_str(), w.kind, w.n), ("SP9ABC", "call", 6));
        assert!(near(w.t_end, 10.8));
    }

    #[test]
    fn a_text_that_is_not_the_text_kept_is_not_revised() {
        let mut t = exchange();
        assert!(t
            .revise(0, 10.0, 11.1, "CQ SP9A8C X ", RAW)
            .words
            .is_empty());
        assert!(t.revise(0, 99.0, 100.0, "X", "X").words.is_empty());
        assert!(t.revise(5, 10.0, 11.1, RAW, RAW).words.is_empty());
        // a text the codes cannot give
        assert!(t
            .revise(0, 10.0, 11.1, RAW, "CQ \u{1F600}")
            .words
            .is_empty());
        // nothing changed
        let r = t.revise(0, 10.0, 11.1, RAW, "CQ SP9ABC K ");
        assert_eq!(r.words.len(), 3);
    }

    #[test]
    fn a_prosign_is_one_sign_and_the_space_of_a_long_pause_is_not_part_of_the_stretch() {
        let mut t = WordTracker::default();
        let mut at = 5.0;
        for sign in ["K", "<SK>", " ", "D", "L", "1", "A", "B", "8", " "] {
            at += 0.1;
            t.on_char(0, at, sign, 0.9);
        }
        let r = t.revise(0, 5.1, 6.0, "K<SK> DL1AB8 ", "K<SK> DL1ABC ");
        assert_eq!(
            shape(&r),
            [("K<SK>", "plain", 0, 2), ("DL1ABC", "call", 3, 6)]
        );
        assert!(near(r.words[0].t_start, 5.1) && near(r.words[0].t_end, 5.2));
        assert!(near(r.words[1].t_start, 5.4) && near(r.words[1].t_end, 5.9));
        // the decoder stamped the space of the pause with the time of the next letter: the revision of the new transmission has no space
        t.on_char(0, 20.0, " ", 1.0);
        for (i, c) in ["D", "L", "1", "A", "B", "8"].into_iter().enumerate() {
            t.on_char(0, 20.0 + 0.1 * i as f64, c, 0.9);
        }
        t.on_char(0, 20.6, " ", 1.0);
        let r = t.revise(0, 20.0, 20.6, "DL1AB8 ", "DL1ABC ");
        assert!(near(r.words[0].t_start, 20.0) && near(r.words[0].t_end, 20.5));
        // with a paragraph, the space belongs to the one before and a revision that names it keeps its place
        let mut t = WordTracker::default();
        feed(&mut t, 0, 1.0, "AB");
        t.begin_paragraph(0);
        t.on_char(0, 20.0, " ", 1.0); // (the space is in the paragraph before)
        t.begin_paragraph(0);
        for (i, c) in ["D", "L", "1", "A", "B", "8", " "].into_iter().enumerate() {
            t.on_char(0, 20.0 + 0.1 * i as f64, c, 0.9);
        }
        let r = t.revise(0, 20.0, 20.6, " DL1AB8 ", " DL1ABC ");
        assert_eq!(shape(&r), [("DL1ABC", "call", 1, 6)]);
        assert_eq!(r.paragraph.unwrap().t_start, 20.0);
    }

    #[test]
    fn two_channels_have_their_own_text() {
        let mut t = WordTracker::default();
        feed(&mut t, 0, 10.0, "CQ SP9A8C ");
        feed(&mut t, 1, 10.0, "CQ DL1A8C ");
        let r = t.revise(1, 10.0, 10.9, "CQ DL1A8C ", "CQ DL1ABC ");
        assert_eq!(r.words[1].text, "DL1ABC");
        assert_eq!(r.words[1].channel, 1);
        // channel 0 is as it was
        let r = t.revise(0, 10.0, 10.9, "CQ SP9A8C ", "CQ SP9A8C ");
        assert_eq!(r.words[1].text, "SP9A8C");
    }

    #[test]
    fn a_paragraph_ends_a_word_and_a_revision_belongs_to_one_paragraph() {
        let mut t = WordTracker::default();
        assert!(t.begin_paragraph(0).is_none());
        feed(&mut t, 0, 1.0, "AB");
        assert_eq!(t.begin_paragraph(0).unwrap().text, "AB");
        let w = feed(&mut t, 0, 5.0, "CD ");
        assert_eq!(w[0].text, "CD", "the paragraph ends the word before it");
        feed(&mut t, 0, 5.3, "EF");
        // the newest paragraph: the open word is not in its words
        let r = t.revise(0, 5.0, 5.4, "CD EF", "CD EG");
        assert_eq!(r.words.len(), 1);
        let p = r.paragraph.unwrap();
        assert_eq!(
            (p.t_start, p.words.as_slice()),
            (5.0, &["CD".to_string()][..])
        );
        // an older paragraph
        let r = t.revise(0, 1.0, 1.1, "AB", "AC");
        assert_eq!(shape(&r), [("AC", "plain", 0, 2)]);
        let p = r.paragraph.unwrap();
        assert_eq!((p.t_start, p.words), (1.0, vec!["AC".to_string()]));
        // a range over both paragraphs is no revision of the page
        assert!(t.revise(0, 1.0, 5.4, "ACCD EG", "X").words.is_empty());
        // a paragraph that began inside the revised stretch begins at its first letter: no word joins it to the one before
        let mut t = WordTracker::default();
        feed(&mut t, 0, 1.0, "AB");
        t.begin_paragraph(0);
        feed(&mut t, 0, 5.0, "CD ");
        let r = t.revise(0, 5.0, 5.1, "CD", "XCD");
        assert_eq!(shape(&r), [("XCD", "plain", 0, 3)]);
        assert_eq!(r.paragraph.unwrap().t_start, 5.0);
    }

    #[test]
    fn a_long_text_keeps_a_bounded_history() {
        let mut t = WordTracker::default();
        for i in 0..(HISTORY + 500) {
            t.on_char(0, i as f64, if i % 5 == 4 { " " } else { "E" }, 0.9);
        }
        assert_eq!(t.retained(), (1, HISTORY));
        // a revision of the newest letters works; one of letters that are gone does not
        let last = (HISTORY + 499) as f64;
        let r = t.revise(0, last - 3.0, last, "EEE ", "EET ");
        assert_eq!(r.words.len(), 1);
        assert!(t.revise(0, 0.0, 3.0, "EEEE", "TTTT").words.is_empty());
        // a revision that adds many signs does not let the history grow without end
        let r = t.revise(0, last - 3.0, last, "EET ", &"E".repeat(50));
        assert!(!r.words.is_empty() || r.paragraph.is_none());
        for i in 0..100 {
            t.on_char(0, last + 1.0 + i as f64, "E", 0.9);
        }
        assert!(t.retained().1 <= HISTORY);
        t.forget(0);
        assert_eq!(t.retained(), (0, 0));
    }

    #[test]
    fn the_letters_of_a_second_opinion_are_certain_and_the_context_leaves_the_doubt_of_the_others()
    {
        // "SP9ABC TESE " with an unsure `9`: as `?` it makes no callsign
        let conf = |i: usize| if i == 2 { 0.4 } else { 0.9 };
        let kinds = |ctx: &str, second: bool| {
            let mut t = WordTracker::default();
            for (i, c) in "SP9ABC TESE ".chars().enumerate() {
                t.on_char(0, 1.0 + 0.1 * i as f64, &c.to_string(), conf(i));
            }
            let r = t.on_revision(0, 1.0, 2.1, "SP9ABC TESE ", ctx, second);
            r.words.iter().map(|w| w.kind).collect::<Vec<_>>()
        };
        assert_eq!(kinds("SP9ABC TEST ", false), ["plain", "proc"]);
        assert_eq!(kinds("SP9ABC TEST ", true), ["call", "proc"]);
        // a letter that the context put in is certain
        assert_eq!(kinds("SP8ABC TEST ", false), ["call", "proc"]);
    }

    #[test]
    fn a_text_that_is_taken_away_whole_ends_the_word_before_it() {
        // the noise `E` between a callsign and `K`, with no space in what the network wrote
        let mut t = WordTracker::default();
        feed(&mut t, 0, 0.5, "SP9ABC");
        t.finish_channel(0);
        feed(&mut t, 0, 3.3, "E");
        assert_eq!(t.finish_channel(0).unwrap().text, "SP9ABCE");
        // the letter after it is here already
        let mut late = t.clone();
        assert_eq!(late.on_char(0, 5.4, "K", 0.9), None);
        let r = late.on_revision(0, 3.3, 4.8, "E", "", true);
        assert_eq!(shape(&r), [("SP9ABC", "call", -6, 6)], "K is still sent");
        assert_eq!(late.finish_channel(0).unwrap().text, "K");
        // it comes after the revision
        let r = t.on_revision(0, 3.3, 4.8, "E", "", true);
        assert_eq!(shape(&r), [("SP9ABC", "call", -6, 6)]);
        let mut open = t.clone();
        assert_eq!(t.on_char(0, 5.4, "K", 0.9), None);
        assert_eq!(t.finish_channel(0).unwrap().text, "K");
        // with a space of its own, or in a paragraph of its own, there is no other space
        let had = open.retained().1;
        let mut own = open.clone();
        own.on_char(0, 5.3, " ", 0.9);
        own.on_char(0, 5.4, "K", 0.9);
        open.begin_paragraph(0);
        open.on_char(0, 7.4, "K", 0.9);
        assert_eq!((own.retained().1, open.retained().1), (had + 2, had + 1));
        assert_eq!(open.finish_channel(0).unwrap().text, "K");
        // a word that nothing ended before is told when the letter after the text comes
        let mut t = WordTracker::default();
        feed(&mut t, 0, 0.5, "SP9ABCE");
        assert!(t.on_revision(0, 1.1, 1.1, "E", "", true).words.is_empty());
        assert_eq!(t.on_char(0, 3.4, "K", 0.9).unwrap().text, "SP9ABC");
    }

    #[test]
    fn the_json_form_is_fixed() {
        assert!(words_json(&[]).is_none());
        assert!(revised_words_json(&[]).is_none());
        let mut t = WordTracker::default();
        let w = feed(&mut t, 2, 1.0, "SP9ABC ");
        assert_eq!(
            words_json(&w).unwrap(),
            r#"{"type":"words","words":[{"channel":2,"t_start":1.0,"t_end":1.5,"text":"SP9ABC","kind":"call","n":6}]}"#
        );
        let r = t.revise(2, 1.0, 1.6, "SP9ABC ", "SP9ABC ");
        assert_eq!(
            revised_words_json(&r.words).unwrap(),
            r#"{"type":"words","revised":true,"words":[{"channel":2,"t_start":1.0,"t_end":1.5,"text":"SP9ABC","kind":"call","n":6,"at":0}]}"#
        );
    }

    #[test]
    fn every_kind_has_a_name() {
        let mut t = WordTracker::default();
        let w = feed(&mut t, 0, 0.0, "DE 1TT SP9XYZ/P HELLO <AR> ");
        let kinds: Vec<&str> = w.iter().map(|w| w.kind).collect();
        assert_eq!(kinds, ["proc", "number", "call", "plain", "proc"]);
    }
}
