//! Which letters of a text the context left alone (T8.5): the text of the program, the letters on the waterfall ([`crate::wf_letters`])
//! and the page (`diffText` of `web/transcript.js`, the same rule) mark the same ones as changed, and the others keep the confidence
//! they were read with. When the characters of a revised text were sent ([`place`]). Where a revision that reaches over the beginning of a row is
//! told in parts ([`divide`]). And where a text that a revision took away ends a word ([`WordBorders`]).

use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;
use std::ops::Range;

/// For every token of `ctx`: the index of the `raw` token it is aligned with, or `None` when the
/// context changed or added it (longest common subsequence; on ties earlier raw tokens win).
pub fn match_map(raw: &[u8], ctx: &[u8]) -> Vec<Option<usize>> {
    let (n, m) = (raw.len(), ctx.len());
    // lcs[i][j]: length of the LCS of raw[i..] and ctx[j..]
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if raw[i] == ctx[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut out = vec![None; m];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if raw[i] == ctx[j] {
            out[j] = Some(i);
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// Slack of the times of a revision against those of its characters, seconds.
const EPS: f64 = 1e-9;
/// Characters that were added before the first raw one come this much before it, seconds: what is marked from the first raw character on
/// (the own callsign) does not begin with them.
const ADDED_BEFORE_S: f64 = 1e-5;

/// The characters (their numbers) from `t_start` to `t_end`; they are in the order of time.
pub fn stretch(chars: &[DecodedChar], t_start: f64, t_end: f64) -> Range<usize> {
    let from = chars.partition_point(|c| c.time_s < t_start - EPS);
    let to = chars.partition_point(|c| c.time_s <= t_end + EPS);
    from..to.max(from)
}

/// What the raw characters say of a character of a revised text ([`place`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Its time: that of the raw character it is or takes the place of, that of the character before it when it was added.
    pub time_s: f64,
    /// The confidence of the raw character it is; `None` when the revision changed or added it.
    pub confidence: Option<f32>,
}

/// The raw text of a revision among the characters of its channel ([`raw_of`]).
struct RawText {
    /// The characters that are it: the one at `raw_tokens[i]` is `chars.start + i - gone`.
    chars: Range<usize>,
    /// 1 when the space at the beginning of `raw_tokens` is not among the characters, else 0.
    gone: usize,
}

/// The characters from `t_start` to `t_end` that are `raw_tokens`, by the rules about a space at the beginning; `None` when they are not there.
fn raw_of(chars: &[DecodedChar], t_start: f64, t_end: f64, raw_tokens: &[u8]) -> Option<RawText> {
    let mut at = stretch(chars, t_start, t_end);
    let spaced = raw_tokens.first() == Some(&SPACE);
    let spaces = chars[at.clone()]
        .iter()
        .take_while(|c| c.token == SPACE)
        .count();
    // the space of a long pause may have the time of the letter after it: then it is no part of the revised text
    if !spaced {
        at.start += spaces;
    }
    // the space before the text may be gone with the text before it
    let gone = usize::from(spaced && spaces == 0);
    let there = chars[at.clone()].iter().map(|c| c.token);
    there
        .eq(raw_tokens.iter().copied().skip(gone))
        .then_some(RawText { chars: at, gone })
}

/// A part of a revision that reaches over the beginning of a row ([`divide`]).
#[derive(Clone, Debug, PartialEq)]
pub struct RowPart {
    /// Stream time of its beginning: that of the revision, or of the letter that begins the row.
    pub t_start: f64,
    /// Stream time of its end: that of the revision, or of its last raw letter.
    pub t_end: f64,
    /// Its tokens among those of the raw text.
    pub raw: Range<usize>,
    /// Its tokens among those of the revised text.
    pub ctx: Range<usize>,
    /// It has no revised letter, and not because they were taken away: a word that reaches over the border has gone to a later row with them.
    pub moved: bool,
}

/// Divides a revision whose raw text reaches over the beginning of a row of the text, one part for each row (T67.84): a row of the page or a paragraph of
/// the program then has all of its correction. `chars` are the characters of the channel and `begins` says of each whether it begins a row
/// ([`crate::over::RowTracker`]); the other values are those of the revision (`ctx_times` may be empty: the times are then those of [`place`]).
///
/// The raw text is cut before each letter that begins a row; the spaces there belong to no part. Words of the revised text are never cut: a word goes to
/// the later side of a border when its last letter comes after the middle of the pause. Spaces between the words of two parts go to the earlier part
/// when the network wrote none there, else they are dropped. `None` when there is nothing to divide, or the raw text is not there.
pub fn divide(
    chars: &[DecodedChar],
    begins: &[bool],
    (t_start, t_end): (f64, f64),
    raw_tokens: &[u8],
    ctx_tokens: &[u8],
    ctx_times: &[f64],
) -> Option<Vec<RowPart>> {
    let found = raw_of(chars, t_start, t_end, raw_tokens)?;
    let char_of = |i: usize| found.chars.start + i - found.gone;
    // the raw letters on the two sides of each border: the last one of the row before, and the one that begins the next
    let mut borders: Vec<(usize, usize)> = Vec::new();
    let mut last = None;
    for (i, _) in raw_tokens.iter().enumerate().filter(|x| *x.1 != SPACE) {
        if let Some(before) = last.filter(|_| begins.get(char_of(i)) == Some(&true)) {
            borders.push((before, i));
        }
        last = Some(i);
    }
    if borders.is_empty() {
        return None;
    }
    let time_of = |i: usize| chars[char_of(i)].time_s;
    let middle: Vec<f64> = borders
        .iter()
        .map(|&(a, b)| (time_of(a) + time_of(b)) / 2.0)
        .collect();
    // the network wrote a space at this border: it stays on the screen
    let spaced: Vec<bool> = borders.iter().map(|&(a, b)| b > a + 1).collect();
    let times: Vec<f64> = if ctx_times.len() == ctx_tokens.len() {
        ctx_times.to_vec()
    } else {
        let placed = place(chars, t_start, t_end, raw_tokens, ctx_tokens)?;
        placed.iter().map(|p| p.time_s).collect()
    };

    let parts = borders.len() + 1;
    let mut ctx: Vec<Option<Range<usize>>> = vec![None; parts];
    // parts that a word has left for a later one
    let mut left = vec![false; parts];
    let mut side = 0; // of the last word: the words stay in their order
    let mut end = 0; // after the last word
    let mut i = 0;
    while i < ctx_tokens.len() {
        if ctx_tokens[i] == SPACE {
            i += 1;
            continue;
        }
        let from = i;
        while i < ctx_tokens.len() && ctx_tokens[i] != SPACE {
            i += 1;
        }
        let of_word = middle.iter().filter(|&&m| times[i - 1] > m).count();
        let of_word = of_word.max(side);
        for (p, &m) in middle.iter().enumerate().take(of_word) {
            left[p] |= times[from] <= m;
        }
        if end == 0 {
            // the spaces at the very beginning stay with the first part
            if from > 0 {
                ctx[0] = Some(0..from);
            }
        } else if of_word > side && !spaced[side..of_word].contains(&true) {
            if let Some(r) = ctx[side].as_mut() {
                r.end = from;
            }
        }
        // the spaces inside a part are a part of it
        let start = match &ctx[of_word] {
            Some(r) => r.start,
            None => from,
        };
        ctx[of_word] = Some(start..i);
        (side, end) = (of_word, i);
    }
    // the spaces at the very end stay with the last part; a text of spaces only stays with the first
    if end == 0 {
        ctx[0] = Some(0..ctx_tokens.len());
    } else if end < ctx_tokens.len() {
        let start = ctx[parts - 1].as_ref().map_or(end, |r| r.start);
        ctx[parts - 1] = Some(start..ctx_tokens.len());
    }

    let mut out = Vec::with_capacity(parts);
    let mut next = 0; // of the revised tokens
    for (p, range) in ctx.into_iter().enumerate() {
        let range = range.unwrap_or(next..next);
        next = range.end;
        let letters = ctx_tokens[range.clone()].iter().any(|&t| t != SPACE);
        out.push(RowPart {
            t_start: match p.checked_sub(1) {
                Some(before) => time_of(borders[before].1),
                None => t_start,
            },
            t_end: borders.get(p).map_or(t_end, |b| time_of(b.0)),
            raw: match p.checked_sub(1) {
                Some(before) => borders[before].1,
                None => 0,
            }..borders.get(p).map_or(raw_tokens.len(), |b| b.0 + 1),
            ctx: range,
            moved: left[p] && !letters,
        });
    }
    Some(out)
}

/// Finds the raw text of a revision (`raw_tokens`, sent from `t_start` to `t_end`) among the characters of its channel and says of every one of
/// `ctx_tokens`, the revised text, what is known from there. `None` when the raw text is not there (it was cleared or trimmed away, whole or in
/// part). The text of the program and the final text of the engine use it. The page (`applyRevision` of `web/transcript.js`) has the same rule but
/// for a space at the beginning: a space that stands there and is not in the raw text is left alone here, and the page then refuses the revision.
pub fn place(
    chars: &[DecodedChar],
    t_start: f64,
    t_end: f64,
    raw_tokens: &[u8],
    ctx_tokens: &[u8],
) -> Option<Vec<Placed>> {
    let found = raw_of(chars, t_start, t_end, raw_tokens)?;
    let (raw, gone) = (&chars[found.chars], found.gone);
    let map = match_map(raw_tokens, ctx_tokens);
    // for each token the first raw one after it that is kept
    let mut kept = vec![raw_tokens.len(); map.len() + 1];
    for (j, m) in map.iter().enumerate().rev() {
        kept[j] = m.unwrap_or(kept[j + 1]);
    }
    let of = |i: usize| raw.get(i.saturating_sub(gone)).or(raw.last());
    let time = |i: usize| of(i).map_or(t_start, |c| c.time_s);
    let mut next = 0; // the first raw token that has no place yet
    let own = map.iter().zip(&kept).map(|(m, &end)| {
        let time_s = match *m {
            Some(i) => time(i),
            None if next < end => time(next),
            None if next > 0 => time(next - 1),
            None => time(0) - ADDED_BEFORE_S,
        };
        next = match *m {
            Some(i) => i + 1,
            None => (next + 1).min(end),
        };
        Placed {
            time_s,
            confidence: m.map(|i| of(i).map_or(1.0, |c| c.confidence)),
        }
    });
    Some(own.collect())
}

/// Whether a revision takes a whole text away: `raw` had a letter, and `ctx` in its place has none.
pub fn takes_all(raw: &str, ctx: &str) -> bool {
    !raw.trim().is_empty() && ctx.trim().is_empty()
}

/// The letters of a revision that only adds spaces, wherever they stand (T67.23, T67.31): for each of `ctx_tokens` the raw one that it is, `None`
/// for an added space; `None` for any other revision, and for one that changes nothing. Such a revision says nothing about the letters: they stay
/// the raw characters, with all that is known of them. Not for a revision of the second opinion, which judges every letter. The page has the same
/// rule (`addedSpaces` of `web/transcript.js`).
pub fn kept_letters(raw_tokens: &[u8], ctx_tokens: &[u8]) -> Option<Vec<Option<usize>>> {
    let mut next = 0;
    let of = |t: &u8| {
        if raw_tokens.get(next) == Some(t) {
            next += 1;
            return Some(Some(next - 1));
        }
        (*t == SPACE).then_some(None)
    };
    let all: Vec<Option<usize>> = ctx_tokens.iter().map(of).collect::<Option<_>>()?;
    (next == raw_tokens.len() && next > 0 && next < all.len()).then_some(all)
}

/// Finds the places of a text where a revision took a whole text away ([`takes_all`]) between two letters. These are the end of one word and the
/// beginning of another, also when the network wrote no space there (it had read a noise between two transmissions): a space belongs between
/// them, in what is shown, copied and clicked. Fed with the text in its order. The page has the same rule (`placeBorders` of `web/transcript.js`).
#[derive(Clone, Copy, Debug, Default)]
pub struct WordBorders {
    /// The last character was a letter.
    letter: bool,
    /// A text was taken away after it.
    gone: bool,
}

impl WordBorders {
    /// Here stood a text that was taken away.
    pub fn gone(&mut self) {
        self.gone = true;
    }

    /// The next character comes, a `space` or a letter; returns whether a space is missing before it.
    pub fn missing_before(&mut self, space: bool) -> bool {
        let missing = self.gone && self.letter && !space;
        (self.letter, self.gone) = (!space, false);
        missing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn t(s: &str) -> Vec<u8> {
        encode(s).unwrap()
    }

    /// The characters of `text` from `t0` on, 0.1 s apart, the confidence 0.8.
    fn typed(text: &str, t0: f64) -> Vec<DecodedChar> {
        let of = |(i, &k): (usize, &u8)| DecodedChar::new(k, t0 + 0.1 * i as f64, 0.8);
        t(text).iter().enumerate().map(of).collect()
    }

    /// The times of a revised text in tenths of a second, `*` after one that is no raw character.
    fn times(p: &[Placed]) -> Vec<String> {
        let one =
            |x: &Placed| format!("{:.0}{}", x.time_s * 10.0, x.confidence.map_or("*", |_| ""));
        p.iter().map(one).collect()
    }

    #[test]
    fn a_character_of_a_revised_text_has_the_time_of_the_raw_one_in_whose_place_it_stands() {
        let chars = typed("SP9ABC", 1.0);
        let of = |ctx: &str| times(&place(&chars, 1.0, 1.5, &t("SP9ABC"), &t(ctx)).unwrap());
        assert_eq!(of("SP9ABC"), ["10", "11", "12", "13", "14", "15"]);
        assert_eq!(of("SP9XBC"), ["10", "11", "12", "13*", "14", "15"]);
        // added characters: at the one before them, or just before the first
        assert_eq!(of("SP9ABCD"), ["10", "11", "12", "13", "14", "15", "15*"]);
        assert_eq!(of("ESP9ABC")[..2], ["10*", "10"]);
        let first = place(&chars, 1.0, 1.5, &t("SP9ABC"), &t("ESP9ABC")).unwrap()[0].time_s;
        assert!(first < 1.0 && first > 0.999);
        // more letters than there were: none comes after the next one that was kept
        assert_eq!(of("S5XYBC"), ["10", "11*", "12*", "13*", "14", "15"]);
        assert_eq!(of(""), Vec::<String>::new());
        let kept = place(&chars, 1.0, 1.5, &t("SP9ABC"), &t("SP9XBC")).unwrap();
        assert!(kept[0].confidence.is_some_and(|c| (c - 0.8).abs() < 1e-6));
        assert_eq!(kept[3].confidence, None);
    }

    #[test]
    fn a_revised_text_has_no_place_where_its_raw_text_is_not() {
        let chars = typed("SP9ABC", 1.0);
        let of = |from: usize, raw: &str| place(&chars[from..], 1.0, 1.5, &t(raw), &t("K"));
        assert!(of(0, "SP9ABC").is_some());
        assert!(of(1, "SP9ABC").is_none(), "a part of it is gone");
        assert!(of(0, "SP9ABD").is_none());
        assert!(place(&[], 1.0, 1.5, &t("K"), &t("K")).is_none());
        // the space of a long pause before the text, with the time of its first letter, is no part of it
        let mut late = vec![DecodedChar::new(SPACE, 1.0, 1.0)];
        late.extend(typed("K", 1.0));
        let p = place(&late, 1.0, 1.0, &t("K"), &t("R")).unwrap();
        assert_eq!(times(&p), ["10*"]);
        // and a space that is a part of it may be gone with the text before it
        let raw = [vec![SPACE], t("K")].concat();
        let p = place(&typed("K", 1.0), 0.9, 1.0, &raw, &raw).unwrap();
        assert_eq!(times(&p), ["10", "10"]);
    }

    #[test]
    fn the_stretch_of_a_revision_has_its_ends() {
        let chars = typed("EEEEE", 1.0);
        assert_eq!(stretch(&chars, 1.1, 1.3), 1..4);
        assert_eq!(stretch(&chars, 0.0, 9.0), 0..5);
        assert_eq!(stretch(&chars, 1.15, 1.16), 2..2);
        assert_eq!(stretch(&chars, 3.0, 2.0), 5..5);
        assert_eq!(stretch(&[], 0.0, 9.0), 0..0);
    }

    #[test]
    fn a_text_taken_away_between_two_letters_leaves_a_word_border() {
        // letters and spaces, `[` for a text that is gone
        let show = |text: &str| -> String {
            let mut borders = WordBorders::default();
            let mut out = String::new();
            for c in text.chars() {
                if c == '[' {
                    borders.gone();
                    continue;
                }
                if borders.missing_before(c == ' ') {
                    out.push('_');
                }
                out.push(c);
            }
            out
        };
        assert_eq!(show("AB[K"), "AB_K");
        assert_eq!(show("AB[[K[L"), "AB_K_L");
        // a space on one side is enough, and there is none at the ends
        assert_eq!(show("AB[ K [L"), "AB K L");
        assert_eq!(show("[AB[ [K["), "AB K");
        assert!(takes_all(" E", "") && takes_all("EE", " "));
        assert!(!takes_all(" ", "") && !takes_all("EE", " E") && !takes_all("", "K"));
    }

    #[test]
    fn a_revision_that_only_adds_spaces_keeps_the_letters() {
        let kept = |raw: &[u8], ctx: &[u8]| {
            let all = kept_letters(raw, ctx)?;
            assert_eq!(all.len(), ctx.len());
            // the added spaces, and the letters in their order
            let raw = (0..raw.len()).collect::<Vec<_>>();
            assert_eq!(all.iter().filter_map(|k| *k).collect::<Vec<_>>(), raw);
            let is_added = |x: &(usize, &Option<usize>)| x.1.is_none();
            Some(
                all.iter()
                    .enumerate()
                    .filter(is_added)
                    .map(|x| x.0)
                    .collect(),
            )
        };
        let spaced = |s: &str| [vec![SPACE], t(s)].concat();
        assert_eq!(kept(&t("K1ABC R"), &spaced("K1ABC R")), Some(vec![0usize]));
        assert_eq!(kept(&t("FUN=TNX"), &t("FUN = TNX")), Some(vec![3, 5]));
        assert_eq!(kept(&spaced("AB"), &spaced("A B")), Some(vec![2]));
        assert_eq!(
            kept(&t("AB"), &[t("AB"), vec![SPACE]].concat()),
            Some(vec![2])
        );
        // another text, no space, one that was there, one that is gone, and no letter
        assert_eq!(kept(&t("K1ABC R"), &spaced("K1ABD R")), None);
        assert_eq!(kept(&t("K1ABC"), &t("K1ABC")), None);
        assert_eq!(kept(&spaced("K1ABC"), &spaced("K1ABC")), None);
        assert_eq!(kept(&t("A BC"), &t("AB C")), None);
        assert_eq!(kept(&t("ABC"), &t("A B")), None);
        assert_eq!(kept(&[], &[SPACE]), None);
        assert_eq!(kept(&t("K"), &[]), None);
    }

    #[test]
    fn alignment_marks_only_the_changed_characters() {
        let m = match_map(&t("SP9ABC"), &t("SP9A8C"));
        assert_eq!(m, vec![Some(0), Some(1), Some(2), Some(3), None, Some(5)]);
        // an inserted and a deleted character
        assert_eq!(match_map(&t("AB"), &t("AXB")), vec![Some(0), None, Some(1)]);
        assert_eq!(match_map(&t("AXB"), &t("AB")), vec![Some(0), Some(2)]);
        assert!(match_map(&[], &[]).is_empty());
        assert_eq!(match_map(&[], &t("AB")), vec![None, None]);
        assert_eq!(match_map(&t("AB"), &[]), Vec::<Option<usize>>::new());
        // the same example as in tools/web/test-diff.mjs
        assert_eq!(
            match_map(&t("RIAAUP"), &t("AA2A UP")),
            vec![Some(2), Some(3), None, None, None, Some(4), Some(5)]
        );
    }

    /// The characters of `text`, 0.1 s apart from 1.0 on; each `|` is a pause of 3.5 s after which a row begins, and each `_` a space with the time of the
    /// character after it.
    fn rows(text: &str) -> (Vec<DecodedChar>, Vec<bool>) {
        let (mut chars, mut begins) = (Vec::new(), Vec::new());
        let (mut time, mut row) = (1.0, false);
        for c in text.chars() {
            match c {
                '|' => {
                    time += 3.5;
                    row = true;
                }
                '_' => {
                    chars.push(DecodedChar::new(SPACE, time, 1.0));
                    begins.push(false);
                }
                c => {
                    let token = match c {
                        ' ' => SPACE,
                        c => t(&c.to_string())[0],
                    };
                    chars.push(DecodedChar::new(token, time, 0.8));
                    begins.push(row && token != SPACE);
                    row &= token == SPACE;
                    time += 0.1;
                }
            }
        }
        (chars, begins)
    }

    /// `encode` leaves the spaces at the ends out; here they count.
    fn all(text: &str) -> Vec<u8> {
        let token = |c: char| match c {
            ' ' => SPACE,
            c => t(&c.to_string())[0],
        };
        text.chars().map(token).collect()
    }

    /// The parts of the revision of the whole of `heard` into `ctx`, each as `raw>ctx`, with `!` after a part that a word has left. `times`: the time of each
    /// revised token, or nothing for a revision of the context.
    fn divided(heard: &str, raw: &str, ctx: &str, times: &[f64]) -> Option<Vec<String>> {
        let (chars, begins) = rows(heard);
        let (raw, ctx) = (all(raw), all(ctx));
        let end = chars.last().map_or(0.0, |c| c.time_s);
        let parts = divide(&chars, &begins, (1.0, end), &raw, &ctx, times)?;
        let text = |t: &[u8]| cw_core::token::decode(t);
        let one = |p: &RowPart| {
            let moved = if p.moved { "!" } else { "" };
            let (raw, ctx) = (text(&raw[p.raw.clone()]), text(&ctx[p.ctx.clone()]));
            format!("{raw}>{ctx}{moved}")
        };
        Some(parts.iter().map(one).collect())
    }

    #[test]
    fn a_revision_over_the_beginning_of_a_row_is_divided_there() {
        let parts = |heard, raw, ctx, times| divided(heard, raw, ctx, times).unwrap();
        // the fault: the end of one station and the callsign of the next in one revision
        assert_eq!(parts("K |0K2", "K 0K2", "K 0K2", &[]), ["K>K", "0K2>0K2"]);
        assert_eq!(parts("K |0K2", "K 0K2", "K OK2", &[]), ["K>K", "0K2>OK2"]);
        // letters that the network missed in the pause go to the nearer side: K at 1.0, L at 4.7
        let times = [1.0, 1.1, 1.3, 1.4, 4.5, 4.7, 4.8, 4.9, 5.0];
        assert_eq!(
            parts("K |LDLL", "K LDLL", "K OK LDLL", &times),
            ["K>K OK", "LDLL>LDLL"]
        );
        let times = [1.0, 1.1, 4.0, 4.2, 4.5, 4.7, 4.8, 4.9, 5.0];
        assert_eq!(
            parts("K |LDLL", "K LDLL", "K OK LDLL", &times),
            ["K>K", "LDLL>OK LDLL"]
        );
        // a letter added at the beginning of the first word of the new row goes with its word
        assert_eq!(parts("K |K2X", "K K2X", "K OK2X", &[]), ["K>K", "K2X>OK2X"]);
        // two rows in one revision
        assert_eq!(
            parts("AB |CD |EF", "AB CD EF", "AB CD EG", &[]),
            ["AB>AB", "CD>CD", "EF>EG"]
        );
    }

    #[test]
    fn a_word_is_never_cut_by_a_row() {
        let parts = |heard, raw, ctx, times| divided(heard, raw, ctx, times).unwrap();
        // one word over the border goes to the later row, whole; the earlier part is left without a letter
        let times = [1.0, 4.7, 4.8, 4.9];
        assert_eq!(
            parts("O |K2X", "O K2X", "OK2X", &times),
            ["O>!", "K2X>OK2X"]
        );
        // ... which keeps its other words, and then nothing is taken for moved
        let times = [1.0, 1.05, 1.1, 4.7, 4.8, 4.9];
        assert_eq!(
            parts("AO |K2X", "AO K2X", "A OK2X", &times),
            ["AO>A", "K2X>OK2X"]
        );
        // letters that the second opinion took away are not moved
        let times = [4.7, 4.8, 4.9];
        assert_eq!(parts("E |K2X", "E K2X", "K2X", &times), ["E>", "K2X>K2X"]);
        let times = [1.0];
        assert_eq!(parts("K |EE", "K EE", "K", &times), ["K>K", "EE>"]);
        assert_eq!(parts("E |E", "E E", "", &[]), ["E>", "E>"]);
        // a word over two borders leaves both parts before it
        let times = [1.0, 4.7, 8.6];
        assert_eq!(
            parts("O |K |X", "O K X", "OKX", &times),
            ["O>!", "K>!", "X>OKX"]
        );
    }

    #[test]
    fn the_spaces_at_a_border_are_those_of_the_network() {
        let parts = |heard, raw, ctx| divided(heard, raw, ctx, &[]).unwrap();
        // at the very beginning with the first part, at the very end with the last
        assert_eq!(parts(" K |R ", " K R ", " K R "), [" K> K", "R >R "]);
        // the network wrote no space: the one of the revision goes to the earlier part
        assert_eq!(parts("K|R", "KR", "K R"), ["K>K ", "R>R"]);
        assert_eq!(parts("K|R", "KR", "K X"), ["K>K ", "R>X"]);
        // no space in either: nothing is added
        assert_eq!(parts("K|R", "KR", "KR"), ["K>!", "R>KR"]);
        // a space of a long pause with the time of the letter after it belongs to no part
        let (chars, begins) = rows("K|_R");
        let p = divide(
            &chars,
            &begins,
            (1.0, chars[2].time_s),
            &all("K R"),
            &all("K R"),
            &[],
        )
        .unwrap();
        assert_eq!(
            (p[0].t_end, p[1].t_start),
            (chars[0].time_s, chars[2].time_s)
        );
        for (p, raw) in p.iter().zip(["K", "R"]) {
            assert!(place(&chars, p.t_start, p.t_end, &all(raw), &all(raw)).is_some());
        }
    }

    #[test]
    fn a_revision_with_no_row_inside_is_not_divided() {
        // no row, a row at the first letter (also after a space of the revision), and a raw text that is not there
        assert_eq!(divided("K R", "K R", "K R", &[]), None);
        assert_eq!(divided("|KR", "KR", "KR", &[]), None);
        assert_eq!(divided(" |KR", " KR", " KR", &[]), None);
        assert_eq!(divided("K |R", "K X", "K R", &[]), None);
        assert_eq!(divided("K |R", "", "K", &[]), None);
        // slow keying: the tracker of the rows begins none, whatever the pause
        let mut tracker = crate::over::RowTracker::new(Some(crate::wf_letters::Stamp::AfterEnd));
        let letters = t("EEEEEEKR");
        let at = [1.0, 1.9, 2.8, 3.7, 4.6, 5.5, 6.4, 9.6];
        let chars: Vec<DecodedChar> = letters
            .iter()
            .zip(at)
            .map(|(&k, at)| DecodedChar::new(k, at, 0.8))
            .collect();
        let begins: Vec<bool> = chars.iter().map(|c| tracker.on_char(c)).collect();
        assert!(!begins[1..].contains(&true), "{begins:?}");
        assert_eq!(
            divide(&chars, &begins, (1.0, 9.6), &letters, &letters, &[]),
            None
        );
    }
}
