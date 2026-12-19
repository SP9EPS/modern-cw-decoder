//! Revised transmissions (T8.5): which characters the context changed, and what to show.
//!
//! The raw characters are never thrown away: a revision is stored next to them and applied only
//! when the text is drawn, so switching the context display off shows the raw text again.

use cw_core::decoder::DecodedChar;
use cw_core::token::token_str;

/// A revision as reported by the engine, with its raw version for the tooltip.
#[derive(Clone, Debug, PartialEq)]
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
}

/// The longest line of the tooltip of a revised fragment, characters.
pub const HOVER_LINE_CHARS: usize = 72;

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
    /// Tooltip text: the raw version and the alternatives, in the language of the window; each line is cut at
    /// [`HOVER_LINE_CHARS`] characters (a long over repeated three times covered the text being read, PR-7).
    pub fn hover(&self) -> String {
        let mut t = crate::strings::fill(crate::strings::s().rev_raw, &[&clip(&self.raw)]);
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
    /// The runner-up reading of the decoder: its text and probability (T15.14); never set for
    /// characters the context changed or added.
    pub alt: Option<(String, f32)>,
}

/// The marker drawn after a transmission whose zone does not fit the sender's country.
pub const ZONE_MARK: &str = " ⚠";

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

fn text_of(token: u8) -> String {
    token_str(token).unwrap_or("?").to_string()
}

/// The characters to draw. With `revised`, the characters of each revised transmission are
/// replaced by the revision's tokens (placed at its start time); otherwise the raw text. Zone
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
/// `unsettled`; `None` (the option is off, or the channel never got one) flags nothing, so the look is today's. A zone marker
/// is never flagged.
pub fn display_chars_settled(
    chars: &[DecodedChar],
    revs: &[AppliedRevision],
    revised: bool,
    marks: &[(f64, String)],
    settled_t: Option<f64>,
) -> Vec<(f64, DChar)> {
    let mut out = display_chars_timed(chars, revs, revised, marks);
    if let Some(t0) = settled_t {
        for (t, c) in &mut out {
            c.unsettled = c.mark.is_none() && *t > t0;
        }
        // a cut forced in the middle of a word (the engine cuts at 12 s whatever is being sent) dims the word from its start:
        // the look only, as a half-dimmed word reads as two words
        if let Some(first) = out.iter().position(|(_, c)| c.unsettled) {
            let mut i = first;
            while i > 0 {
                let (t_prev, prev) = &out[i - 1];
                let (t_now, now) = &out[i];
                let in_word = prev.mark.is_none()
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

/// Like [`display_chars_marked`], each character with the time it is placed at: a revised
/// transmission's characters share the revision's start time, a zone marker the warning's time.
pub fn display_chars_timed(
    chars: &[DecodedChar],
    revs: &[AppliedRevision],
    revised: bool,
    marks: &[(f64, String)],
) -> Vec<(f64, DChar)> {
    const EPS: f64 = 1e-9;
    let plain = |c: &DecodedChar| DChar {
        text: text_of(c.token),
        confidence: c.confidence,
        rev: None,
        changed: false,
        mark: None,
        alarm: None,
        unsettled: false,
        alt: (c.alt_token != cw_core::token::BLANK && c.alt_prob > 0.0)
            .then(|| (text_of(c.alt_token), c.alt_prob)),
    };
    let mark_items = || {
        marks.iter().map(|(t, m)| {
            (
                *t,
                2u8,
                vec![DChar {
                    text: ZONE_MARK.to_string(),
                    confidence: 1.0,
                    rev: None,
                    changed: false,
                    mark: Some(m.clone()),
                    alarm: None,
                    unsettled: false,
                    alt: None,
                }],
            )
        })
    };
    if !revised || revs.is_empty() {
        if marks.is_empty() {
            return chars.iter().map(|c| (c.time_s, plain(c))).collect();
        }
        let mut items: Vec<(f64, u8, Vec<DChar>)> = chars
            .iter()
            .map(|c| (c.time_s, 1, vec![plain(c)]))
            .collect();
        items.extend(mark_items());
        items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        return flatten_timed(items);
    }
    let inside = |t: f64, r: &AppliedRevision| t >= r.t_start - EPS && t <= r.t_end + EPS;
    // (time, order, characters): a revision comes before the plain characters of its instant
    let mut items: Vec<(f64, u8, Vec<DChar>)> = Vec::new();
    for (i, r) in revs.iter().enumerate() {
        let raw_chars: Vec<&DecodedChar> = chars.iter().filter(|c| inside(c.time_s, r)).collect();
        let map = match_map(&r.raw_tokens, &r.ctx_tokens);
        let group = r
            .ctx_tokens
            .iter()
            .zip(&map)
            .map(|(&t, m)| DChar {
                text: text_of(t),
                confidence: m
                    .and_then(|j| raw_chars.get(j))
                    .map_or(1.0, |c| c.confidence),
                rev: Some(i),
                changed: m.is_none(),
                mark: None,
                alarm: None,
                unsettled: false,
                alt: None,
            })
            .collect();
        items.push((r.t_start, 0, group));
    }
    for c in chars
        .iter()
        .filter(|c| !revs.iter().any(|r| inside(c.time_s, r)))
    {
        items.push((c.time_s, 1, vec![plain(c)]));
    }
    items.extend(mark_items());
    items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    flatten_timed(items)
}

fn flatten_timed(items: Vec<(f64, u8, Vec<DChar>)>) -> Vec<(f64, DChar)> {
    items
        .into_iter()
        .flat_map(|(t, _, group)| group.into_iter().map(move |c| (t, c)))
        .collect()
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
        }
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
        let r = rev(0.0, 2.0, "EEE", "ENE");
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
        let r = rev(5.0, 5.5, "SP9ABC", "SP9A8C");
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
        let revs = vec![
            rev(1.0, 1.0, "A", "X"),
            rev(3.0, 3.5, "", "Z"),
            rev(5.0, 5.0, "B", "B1"),
        ];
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
}
