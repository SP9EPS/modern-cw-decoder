//! Which letters of a text the context left alone (T8.5): the text of the program, the letters on the waterfall ([`crate::wf_letters`])
//! and the page (`diffText` of `web/transcript.js`, the same rule) mark the same ones as changed, and the others keep the confidence
//! they were read with. When the characters of a revised text were sent ([`place`]). And where a text that a revision took away ends a word
//! ([`WordBorders`]).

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
    let raw = &chars[stretch(chars, t_start, t_end)];
    let spaced = raw_tokens.first() == Some(&SPACE);
    let spaces = raw.iter().take_while(|c| c.token == SPACE).count();
    // the space of a long pause may have the time of the letter after it: then it is no part of the revised text
    let raw = if spaced { raw } else { &raw[spaces..] };
    // the space before the text may be gone with the text before it
    let gone = usize::from(spaced && spaces == 0);
    let there = raw.iter().map(|c| c.token);
    if !there.eq(raw_tokens.iter().copied().skip(gone)) {
        return None;
    }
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
}
