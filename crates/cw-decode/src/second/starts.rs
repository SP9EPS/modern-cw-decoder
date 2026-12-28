//! Callsigns whose first sign lost its start (SPEC §35, "Znak bez początku pierwszej litery"): the transmitter was not there yet, or a fade
//! took the first marks. What is left of the sign is another one, or nothing, and the word is no callsign of the list any more.

use super::calls::CallTree;
use super::code::{dots, tokens};
use super::config::SecondConfig;
use super::fist::DOT_S;
use super::glued;
use super::language::{Language, Past, Word};
use super::SecondChar;
use crate::greedy::GreedyCtc;
use cw_core::consts::VOCAB;
use cw_core::morse;
use cw_core::token::{decode, SPACE};
use std::ops::Range;

/// The signs of a callsign: letters and digits.
const SIGNS: Range<u8> = 2..38;
/// Marks that a sign may lose while something of it is left.
const MOST: usize = 3;

/// The network writes a sign this long after the start of the next one (s).
const WRITTEN_S: f64 = 0.01;
/// The dot of a text without two signs in a word (s).
const USUAL_DOT_S: f64 = 0.048;

/// What is left of the first sign.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Left {
    Nothing,
    /// The first sign of the word that was read.
    Part,
}

/// The evidence of the network (nats) for a sign with the log-odds `x` in its place: for one of which nothing is left, and for one
/// that is read as another. Where a sign was not lost, the odds of the others are about -11 and -9 there (measured on the band).
fn evidence(x: f32, left: Left) -> f32 {
    match left {
        Left::Nothing => (x + 9.0).clamp(-2.0, 6.0),
        Left::Part => (x + 6.6).clamp(-1.2, 6.0),
    }
}

/// The usual log-odds of a sign that nobody sends, where a transmission begins.
const USUAL_ODDS: f32 = -12.6;

/// The log-odds of the network for a `token` behind the filter of a receiver: `odds(token)` less what most signs have there more than usual. The AGC makes the noise before a
/// transmission as loud as the station, and the network takes its end for that of a sign, of any one.
pub(super) fn odds_behind(odds: impl Fn(u8) -> Option<f32>, token: u8) -> Option<f32> {
    let mut all: Vec<f32> = SIGNS.filter_map(&odds).collect();
    all.sort_by(f32::total_cmp);
    let most = all.get(all.len() / 2)?;
    odds(token).map(|x| x - (most - USUAL_ODDS).max(0.0))
}

/// Whether the sign `whole` turns into `left` when it loses its first marks, or when its first dash is cut to a dot.
fn turns_into(whole: u8, left: u8) -> bool {
    let (Some(x), Some(y)) = (morse::pattern(whole), morse::pattern(left)) else {
        return false;
    };
    let lost = x.len().wrapping_sub(y.len());
    (1..=MOST).contains(&lost) && x.ends_with(y)
        || lost == 0 && x.starts_with('-') && y.starts_with('.') && x[1..] == y[1..]
}

/// What the network writes in its rows, the first of which has the number `first`: the tokens, and when the next one begins (s).
fn written(rows: &[[f32; VOCAB]], first: usize) -> Vec<(u8, f64)> {
    let (mut greedy, mut out) = (GreedyCtc::new(), Vec::new());
    for (j, row) in rows.iter().enumerate() {
        greedy.push((first + j) as u64, row, &mut out);
    }
    greedy.flush(&mut out);
    out.iter()
        .map(|c| (c.token, c.time_s - WRITTEN_S))
        .collect()
}

/// The characters of the network's text (tokens) with the times that its rows give them. `from` = the row with which the
/// transmission begins, or a part of one. `None` when the text has not as many words as the rows.
///
/// A sign is written when the next one begins: every sign of a word but the first one began when the one before was written, and
/// the first one its own length and a letter gap before it was written itself.
pub(super) fn timed(net: &[f32], from: usize, text: &[u8]) -> Option<Vec<SecondChar>> {
    let (before, rows) = net.as_chunks::<VOCAB>().0.split_at_checked(from)?;
    let signs = written(rows, from);
    let raw: Vec<&[(u8, f64)]> = signs
        .split(|c| c.0 == SPACE)
        .filter(|w| !w.is_empty())
        .collect();
    let text: Vec<&[u8]> = text
        .split(|t| *t == SPACE)
        .filter(|w| !w.is_empty())
        .collect();
    if raw.len() != text.len() {
        return None;
    }
    let dot = dot_of(&signs).unwrap_or(USUAL_DOT_S);
    let mut out = Vec::new();
    let before = written(before, 0);
    let mut last = before
        .iter()
        .rfind(|c| c.0 != SPACE)
        .map_or(f64::NEG_INFINITY, |c| c.1);
    for (r, t) in raw.iter().zip(text) {
        let first = r[0].1 - (dots(r[0].0) + 3.0) * dot;
        for (i, &token) in t.iter().enumerate() {
            let k = i.min(r.len() - 1);
            let start_s = if k == 0 { first } else { r[k - 1].1 };
            out.push(SecondChar {
                token,
                start_s,
                end_s: (r[k].1 - 3.0 * dot).max(start_s),
                wpm: DOT_S / dot,
                starts_word: i == 0,
                starts_transmission: i == 0 && first - last > 7.0 * dot,
                ..SecondChar::default()
            });
        }
        last = r[r.len() - 1].1;
    }
    Some(out)
}

/// The dot of a text (s). `signs` = its tokens with the times at which the network wrote them: when the next one began. `None` when no
/// word has two signs.
fn dot_of(signs: &[(u8, f64)]) -> Option<f64> {
    let mut lengths: Vec<f64> = signs
        .split(|c| c.0 == SPACE)
        .flat_map(|w| w.windows(2))
        .map(|c| (c[1].1 - c[0].1) / (dots(c[1].0) + 3.0))
        .filter(|d| *d > 0.0)
        .collect();
    lengths.sort_by(f64::total_cmp);
    lengths.get(lengths.len() / 2).copied()
}

/// [`dot_of`] a text, or else of the one before it.
pub(super) fn dot(before: &[(u8, f64)], signs: &[(u8, f64)]) -> f64 {
    let dot = dot_of(signs).or_else(|| dot_of(before));
    dot.unwrap_or(USUAL_DOT_S)
}

/// Whether the first word of a text may be the rest of the last one `before` it: no space lies between them, and its first sign
/// begins about when the last one before it was written. At a slow speed a long sign takes more than the silence that ends a
/// transmission. Both texts as for [`dot_of`].
pub(super) fn goes_on(before: &[(u8, f64)], signs: &[(u8, f64)]) -> bool {
    let (Some(last), Some(first)) = (before.last(), signs.first()) else {
        return false;
    };
    let dot = dot(before, signs);
    let begins_s = first.1 - (dots(first.0) + 3.0) * dot;
    last.0 != SPACE && first.0 != SPACE && begins_s - last.1 < 2.5 * dot
}

/// [`goes_on`] for the text of the rows from `from` on.
pub(super) fn is_joined(net: &[f32], from: usize) -> bool {
    let parts = net.as_chunks::<VOCAB>().0.split_at_checked(from);
    parts.is_some_and(|(before, rows)| goes_on(&written(before, 0), &written(rows, from)))
}

/// Puts the first sign of a callsign right where a word is not in the list, a callsign of the list would leave it when its first
/// sign loses its start, and that is more likely than the word itself: by the chances of both as a text, the cost of such a loss
/// and what the network says about the sign: `odds(token, t)` = its log-odds for a token whose follower begins at `t` (s).
/// `first` = the first reading: its callsigns are likely here, too. `begins`, `ends` = whether the first word begins and the last one
/// ends in the text: a word that was cut stays as it is. Returns whether there is such a word.
pub(super) fn mend(
    language: &Language,
    calls: &CallTree,
    odds: impl Fn(u8, f64) -> Option<f32>,
    first: &str,
    cfg: &SecondConfig,
    [begins, ends]: [bool; 2],
    chars: &mut Vec<SecondChar>,
) -> bool {
    if calls.is_empty() || cfg.cut_share >= 1.0 {
        return false;
    }
    let mut some = false;
    let old = std::mem::take(chars);
    let words: Vec<Vec<u8>> = old
        .chunk_by(|_, c| !c.starts_word)
        .map(|w| w.iter().map(|c| c.token).collect())
        .collect();
    let mut known: Vec<Vec<u8>> = first.split_whitespace().filter_map(tokens).collect();
    known.extend(words.iter().cloned());
    let mut before = (language.begin(), language.start());
    let mut from = 0;
    for (k, w) in words.iter().enumerate() {
        let is_whole = (k > 0 || begins) && (k + 1 < words.len() || ends);
        let part = &old[from..from + w.len()];
        from += w.len();
        if part[0].starts_transmission {
            before.0 = language.begin();
        }
        // the report before a number may be in the part before
        let is_number = k == 0 && cfg.number_after_report && glued::is_number(&decode(w));
        let found = (is_whole && !is_number)
            .then(|| whole(language, calls, &odds, &known, cfg, before, part))
            .flatten();
        for &t in w.iter().chain(&[SPACE]) {
            let (_, word, history) = language.next(before.0, before.1, t);
            before = (history, word);
        }
        let Some((sign, left)) = found else {
            chars.extend_from_slice(part);
            continue;
        };
        some = true;
        let head = part[0];
        match left {
            Left::Part => chars.push(SecondChar {
                token: sign,
                ..head
            }),
            Left::Nothing => {
                let dot = DOT_S / head.wpm;
                let end_s = (head.start_s - 3.0 * dot).max(0.0);
                chars.push(SecondChar {
                    token: sign,
                    start_s: (end_s - dots(sign) * dot).max(0.0),
                    end_s,
                    evidence: 0.0,
                    ..head
                });
                chars.push(SecondChar {
                    starts_word: false,
                    starts_transmission: false,
                    ..head
                });
            }
        }
        chars.extend_from_slice(&part[1..]);
    }
    some
}

/// The sign with which the characters `part` of a word are a callsign of the list, and what is left of it.
fn whole(
    language: &Language,
    calls: &CallTree,
    odds: &impl Fn(u8, f64) -> Option<f32>,
    known: &[Vec<u8>],
    cfg: &SecondConfig,
    (history, start): (Past, Word),
    part: &[SecondChar],
) -> Option<(u8, Left)> {
    let word: Vec<u8> = part.iter().map(|c| c.token).collect();
    if word.len() < 2 || calls.contains(&word) {
        return None;
    }
    let mut own = None;
    let mut all = 1.0;
    let mut best: Option<(f32, u8, Left)> = None;
    for sign in SIGNS {
        for left in [Left::Nothing, Left::Part] {
            let rest = match left {
                Left::Nothing => &word[..],
                Left::Part if turns_into(sign, word[0]) => &word[1..],
                Left::Part => continue,
            };
            let call = [&[sign], rest].concat();
            if !calls.is_call(&call) {
                continue;
            }
            // the next sign begins there
            let next = match left {
                Left::Nothing => part[0].start_s,
                Left::Part => part[1].start_s,
            };
            let own = *own.get_or_insert_with(|| language.own(history, &start, &word));
            let listed = language.listed(&start, &call);
            let chance = if known.contains(&call) {
                (listed.exp() + language.again(&start)).ln()
            } else {
                listed
            };
            let later = if part[0].starts_transmission {
                0.0
            } else {
                cfg.cut_word
            };
            let voice = odds(sign, next).map_or(0.0, |x| evidence(x, left));
            let s = (chance - own - (cfg.cut + later) as f32 + voice).min(60.0);
            all += s.exp();
            if best.is_none_or(|b| s > b.0) {
                best = Some((s, sign, left));
            }
        }
    }
    best.filter(|b| f64::from(b.0.exp() / all) >= cfg.cut_share)
        .map(|b| (b.1, b.2))
}

#[cfg(test)]
mod tests {
    use super::super::net::{odds_before, tests::network, NetVoice};
    use super::*;
    use cw_core::token;
    use cw_lang::{CharTable, NgramModel};

    /// The characters of a text at 30 WPM from 2 s on; "|" begins another transmission.
    fn chars(text: &str) -> Vec<SecondChar> {
        let (mut out, mut t) = (Vec::new(), 2.0);
        for (k, w) in text.split(' ').enumerate() {
            let new = k == 0 || w.starts_with('|');
            for (i, &token) in tokens(w.trim_start_matches('|'))
                .unwrap()
                .iter()
                .enumerate()
            {
                let end_s = t + 0.04 * dots(token);
                out.push(SecondChar {
                    token,
                    start_s: t,
                    end_s,
                    wpm: 30.0,
                    starts_word: i == 0,
                    starts_transmission: i == 0 && new,
                    ..SecondChar::default()
                });
                t = end_s + 0.12;
            }
            t += 0.16;
        }
        out
    }

    /// What the rule makes of a text with a list of callsigns, a first reading and a network that hears the given signs at the
    /// given times (s).
    fn read(
        table: &CharTable,
        calls: &[&str],
        text: &str,
        first: &str,
        hears: &[(f64, &str)],
    ) -> String {
        let calls = CallTree::new(calls.iter().copied());
        let cfg = SecondConfig::default();
        let language = Language::new(table, &calls, None, None, &cfg);
        let out: Vec<(usize, &str)> = hears
            .iter()
            .map(|(t, s)| (((t - 0.189) / 0.016).round() as usize, *s))
            .collect();
        let rows = if hears.is_empty() {
            Vec::new()
        } else {
            network(400, &out, 0.9)
        };
        let mut c = chars(text);
        let (n, before) = (c.len(), super::super::tidy::text(&c));
        let voice = NetVoice::new(&rows, &cfg);
        let odds = |k, t| {
            let x = voice.odds_before(k, t);
            assert_eq!(x, odds_before(&rows, k, t));
            x
        };
        let whole = [true, true];
        let some = mend(&language, &calls, odds, first, &cfg, whole, &mut c);
        assert_eq!(some, super::super::tidy::text(&c) != before);
        assert!(c.len() >= n);
        assert!(c.iter().all(|c| c.start_s < c.end_s && c.start_s >= 0.0));
        assert!(c.windows(2).all(|c| c[0].end_s < c[1].start_s));
        assert!(c.iter().all(|c| c.starts_word || !c.starts_transmission));
        assert_eq!(c.iter().filter(|c| c.starts_transmission).count(), 1);
        super::super::tidy::text(&c)
    }

    #[test]
    fn a_callsign_whose_first_sign_lost_its_start_is_put_right() {
        let every = CharTable::every_letter();
        let calls = ["EA4XYZ", "SP5ABC", "DL2XYZ", "LZ5R", "K1ABC", "A4XYW"];
        for (text, want) in [
            // the whole sign, one and two marks, a dash cut to a dot
            ("A4XYZ 5NN 33", "EA4XYZ 5NN 33"),
            ("IP5ABC", "SP5ABC"),
            ("EP5ABC TU", "SP5ABC TU"),
            ("DZ5R K1ABC", "LZ5R K1ABC"),
            ("SL2XYZ", "DL2XYZ"),
            ("TU A4XYZ", "TU EA4XYZ"),
            // a callsign of the list, a word too different from all of them, a mark too much
            ("A4XYW", "A4XYW"),
            ("A4XYV", "A4XYV"),
            ("HP5ABC", "HP5ABC"),
            ("5NN 33", "5NN 33"),
        ] {
            assert_eq!(read(&every, &calls, text, "", &[]), want);
        }
        // without a list nothing is known, and a share of 1 is never reached
        assert_eq!(read(&every, &[], "A4XYZ", "", &[]), "A4XYZ");
        let (calls, cfg) = (
            CallTree::new(calls),
            SecondConfig {
                cut_share: 1.0,
                ..SecondConfig::default()
            },
        );
        let language = Language::new(&every, &calls, None, None, &cfg);
        let mut c = chars("A4XYZ");
        let whole = [true, true];
        assert!(!mend(
            &language,
            &calls,
            |_, _| None,
            "",
            &cfg,
            whole,
            &mut c
        ));
        assert_eq!(super::super::tidy::text(&c), "A4XYZ");
    }

    #[test]
    fn a_word_that_was_cut_stays_as_it_is() {
        let every = CharTable::every_letter();
        let (calls, cfg) = (CallTree::new(["EA4XYZ"]), SecondConfig::default());
        let language = Language::new(&every, &calls, None, None, &cfg);
        let read = |text: &str, whole: [bool; 2]| {
            let mut c = chars(text);
            mend(&language, &calls, |_, _| None, "", &cfg, whole, &mut c);
            super::super::tidy::text(&c)
        };
        let text = "A4XYZ TU A4XYZ TU A4XYZ";
        assert_eq!(read(text, [true, true]), "EA4XYZ TU EA4XYZ TU EA4XYZ");
        assert_eq!(read(text, [false, true]), "A4XYZ TU EA4XYZ TU EA4XYZ");
        assert_eq!(read(text, [true, false]), "EA4XYZ TU EA4XYZ TU A4XYZ");
        assert_eq!(read("A4XYZ", [true, false]), "A4XYZ");
        assert_eq!(read("A4XYZ", [false, true]), "A4XYZ");
    }

    /// T67.46a: a number after a report gets no sign in front, also when the report stands in the part of the transmission before (`E9TT`: invented).
    #[test]
    fn a_number_after_a_report_does_not_become_a_callsign() {
        let every = CharTable::every_letter();
        let calls = CallTree::new(["E9TT", "EA4XYZ"]);
        for (number_after_report, texts) in [
            (false, ["E9TT TU", "5NN E9TT", "TU E9TT", "EA4XYZ"]),
            (true, ["9TT TU", "5NN 9TT", "TU E9TT", "EA4XYZ"]),
        ] {
            let cfg = SecondConfig {
                number_after_report,
                ..SecondConfig::default()
            };
            let language = Language::new(&every, &calls, None, None, &cfg);
            for (text, want) in ["9TT TU", "5NN 9TT", "TU 9TT", "A4XYZ"].iter().zip(texts) {
                let mut c = chars(text);
                let voice = |_, _| Some(-3.0);
                mend(&language, &calls, voice, "", &cfg, [true; 2], &mut c);
                assert_eq!(super::super::tidy::text(&c), want, "{number_after_report}");
            }
        }
    }

    /// The rows of a network that writes the characters 10 ms after the start of the next one, a letter gap after their end when
    /// a word is over, and a space 0.1 s later.
    fn rows(chars: &[SecondChar]) -> Vec<f32> {
        let mut out: Vec<(usize, &str)> = Vec::new();
        for (i, c) in chars.iter().enumerate() {
            let next = chars.get(i + 1).filter(|n| !n.starts_word);
            let at = next.map_or(c.end_s + 0.12, |n| n.start_s);
            let row = ((at - 0.189) / 0.016).round() as usize;
            out.push((row, token::token_str(c.token).unwrap()));
            if next.is_none() {
                out.push((row + 6, " "));
            }
        }
        network(700, &out, 0.9)
    }

    #[test]
    fn the_rows_of_the_network_give_the_times_of_its_text() {
        let real = chars("A4XYZ 5NN |TU");
        let net = rows(&real);
        let text = |s: &str| token::encode(s).unwrap();
        let c = timed(&net, 0, &text(" A4XYZ 5NN TU ")).unwrap();
        assert_eq!(c.len(), real.len());
        for (x, y) in c.iter().zip(&real) {
            assert_eq!((x.token, x.starts_word), (y.token, y.starts_word));
            assert!((x.start_s - y.start_s).abs() < 0.03, "{x:?} {y:?}");
            assert!((x.end_s - y.end_s).abs() < 0.03, "{x:?} {y:?}");
            assert!((x.wpm - 30.0).abs() < 2.0);
        }
        // the context may have other signs in a word, more or fewer of them, but not another number of words
        let c = timed(&net, 0, &text("EA4XYZ 5N TU")).unwrap();
        assert_eq!(super::super::tidy::text(&c), "EA4XYZ 5N TU");
        assert!((c[0].start_s - real[0].start_s).abs() < 0.03);
        assert!(timed(&net, 0, &text("A4XYZ 5NN")).is_none());
        // what was written before the row with which a part begins does not count, but the part is no start of a transmission
        let from = ((real[5].start_s - 0.189) / 0.016) as usize;
        let part = timed(&net, from, &text("5NN TU")).unwrap();
        assert_eq!(part.len(), 5);
        assert!(c[0].starts_transmission && !part[0].starts_transmission);
        assert!((part[0].start_s - real[5].start_s).abs() < 0.03);
        assert!(timed(&net, 701, &text("TU")).is_none());
        assert!(timed(&[], 0, &[]).unwrap().is_empty() && timed(&[], 0, &text("E")).is_none());
    }

    #[test]
    fn behind_a_filter_a_sign_has_to_stand_out_from_the_others() {
        let odds = |usual: f32| {
            move |t: u8| {
                (t < 40).then_some(match t {
                    7 => usual + 5.0,
                    8 => 9.0,
                    _ => usual,
                })
            }
        };
        let near = |x: Option<f32>, want: f32| assert!((x.unwrap() - want).abs() < 1e-5, "{x:?}");
        // the noise before a transmission is loud, and the network hears any sign more easily
        near(odds_behind(odds(-8.6), 7), -7.6);
        near(odds_behind(odds(-8.6), 9), -12.6);
        // as usual, or less
        near(odds_behind(odds(-12.6), 7), -7.6);
        near(odds_behind(odds(-15.0), 7), -10.0);
        assert!(odds_behind(odds(-8.6), 45).is_none() && odds_behind(|_| None, 7).is_none());
    }

    #[test]
    fn a_callsign_in_the_text_of_the_network_is_put_right() {
        let r = super::super::tests::reader(SecondConfig::default(), &["EA4XYZ", "K1ABC"]);
        let text = |s: &str| token::encode(s).unwrap();
        let net = rows(&chars("A4XYZ 5NN K1ABC"));
        let right = |s: &str| {
            r.put_right(&net, 0, &text(s), None, false)
                .map(|t| token::decode(&t))
        };
        assert_eq!(
            right("A4XYZ 5NN K1ABC").as_deref(),
            Some("EA4XYZ 5NN K1ABC")
        );
        assert_eq!(
            r.put_right(&net, 0, &text(" A4XYZ 5NN K1ABC "), None, false),
            Some(text(" EA4XYZ 5NN K1ABC "))
        );
        assert!(right("EA4XYZ 5NN K1ABC").is_none() && right("A4XYZ").is_none());
        // words without a space between them, also in a text that has not as many words as the rows
        for (s, want) in [
            ("A4XYZ 5NN K1ABC5NN", "EA4XYZ 5NN K1ABC 5NN"),
            ("EA4XYZ5NN 5NN K1ABC", "EA4XYZ 5NN 5NN K1ABC"),
            ("EA4XYZ5NN K1ABC", "EA4XYZ 5NN K1ABC"),
        ] {
            assert_eq!(right(s).as_deref(), Some(want));
        }
        let cfg = SecondConfig {
            divide: false,
            ..SecondConfig::default()
        };
        let r = super::super::tests::reader(cfg, &["EA4XYZ", "K1ABC"]);
        let got = r.put_right(&net, 0, &text("A4XYZ 5NN K1ABC5NN"), None, false);
        assert_eq!(got, Some(text("EA4XYZ 5NN K1ABC5NN")));
        assert_eq!(r.put_right(&net, 0, &text("K1ABC5NN"), None, false), None);
    }

    /// A long sign of a slow station takes more than the silence that ends a transmission: the text before has the first signs of the
    /// word.
    #[test]
    fn the_rest_of_a_word_is_no_callsign_without_its_first_sign() {
        let r = super::super::tests::reader(SecondConfig::default(), &["EA4XYZ"]);
        let text = |s: &str| token::encode(s).unwrap();
        for (sent, right) in [("TU EA4XYZ", None), ("TU A4XYZ", Some("EA4XYZ"))] {
            let real = chars(sent);
            let net = rows(&real);
            // the A begins when the sign before it is written
            let a = real.len() - 5;
            let from = ((real[a].start_s - 0.189) / 0.016).round() as usize + 1;
            assert_eq!(is_joined(&net, from), right.is_none());
            let got = r.put_right(&net, from, &text("A4XYZ"), None, false);
            assert_eq!(got, right.map(text));
        }
        // the speed of a single sign is that of the text before it
        let (before, slow) = ([(4, 1.0), (5, 1.0 + 0.1 * (dots(5) + 3.0))], 0.1);
        let last = before[1].1;
        let next = |t: u8, gap: f64| [(t, last + (gap + dots(t) + 3.0) * slow)];
        assert!((dot(&before, &next(9, 0.0)) - slow).abs() < 1e-9);
        assert!(goes_on(&before, &next(9, 0.0)) && !goes_on(&before, &next(9, 4.0)));
        assert!(!goes_on(&[], &next(9, 0.0)) && !goes_on(&before, &[]));
        assert!(!goes_on(&before, &[(SPACE, last + slow)]));
        assert!((dot(&[], &next(9, 0.0)) - USUAL_DOT_S).abs() < 1e-9);
    }

    #[test]
    fn of_two_callsigns_the_first_reading_or_the_network_chooses() {
        let every = CharTable::every_letter();
        let others: Vec<String> = (0..676u32)
            .map(|i| {
                format!(
                    "K1{}{}",
                    char::from(65 + (i / 26) as u8),
                    char::from(65 + (i % 26) as u8)
                )
            })
            .collect();
        let mut calls = vec!["EA4XYZ", "UA4XYZ"];
        calls.extend(others.iter().map(String::as_str));
        // both are as likely
        assert_eq!(read(&every, &calls, "A4XYZ", "", &[]), "A4XYZ");
        assert_eq!(read(&every, &calls, "A4XYZ", "UA4XYZ TU", &[]), "UA4XYZ");
        assert_eq!(
            read(&every, &calls, "A4XYZ EA4XYZ", "", &[]),
            "EA4XYZ EA4XYZ"
        );
        // the lost sign comes out when the next one begins
        assert_eq!(read(&every, &calls, "A4XYZ", "", &[(2.0, "U")]), "UA4XYZ");
        assert_eq!(read(&every, &calls, "A4XYZ", "", &[(2.0, "E")]), "EA4XYZ");
        // a sign that is not there is no evidence for one of them
        assert_eq!(read(&every, &calls, "A4XYZ", "", &[(3.0, "E")]), "A4XYZ");
    }

    #[test]
    fn a_word_that_is_likely_itself_stays() {
        let calls = ["RN4WA", "EA4XYZ"];
        let mut model = NgramModel::new();
        for _ in 0..200 {
            model.train(&token::encode("N4WA 5NN").unwrap());
        }
        let table = CharTable::witten_bell(&model, 0.0).unwrap();
        assert_eq!(read(&table, &calls, "N4WA", "", &[]), "N4WA");
        assert_eq!(
            read(&CharTable::every_letter(), &calls, "N4WA", "", &[]),
            "RN4WA"
        );
        assert_eq!(read(&table, &calls, "A4XYZ", "", &[]), "EA4XYZ");
    }

    #[test]
    fn signs_turn_into_others_when_their_start_is_lost() {
        let t = |s: &str| tokens(s).unwrap()[0];
        for (whole, left) in [
            ("R", "N"),
            ("L", "D"),
            ("H", "E"),
            ("D", "S"),
            ("9", "J"),
            ("Y", "W"),
        ] {
            assert_eq!(
                turns_into(t(whole), t(left)),
                whole != "9",
                "{whole} {left}"
            );
        }
        assert!(!turns_into(t("N"), t("R")) && !turns_into(t("5"), t("E")));
        assert!(!turns_into(t("K"), t("K")) && !turns_into(t("U"), t("K")));
        assert!((dots(t("E")) - 1.0).abs() < 1e-9 && (dots(t("0")) - 19.0).abs() < 1e-9);
    }
}
