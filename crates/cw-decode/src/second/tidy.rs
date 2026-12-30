//! What is dropped or put right after the search (SPEC §35, "Sprzątanie").

use super::batch::ln_i0_f64;
use super::calls::{CallTree, DIGITS};
use super::code::{has_dash, marks, tokens, ERR};
use super::config::SecondConfig;
use super::fist::DOT_S;
use super::net::NetVoice;
use super::signal::{Cx, FB, HOP, LEAST_NOISE};
use super::words::WordTree;
use super::SecondChar;
use cw_core::token::{self, SPACE};
use cw_lang::words::is_call_lookalike;
use std::ops::Range;

/// The tokens of the letters.
const LETTERS: Range<u8> = 2..28;
/// The token of the stroke.
const STROKE: u8 = 38;
/// What the noise of a pause has written stands that much (dB) less above the noise than the characters beside it (those of a station: at most 4 dB),
const PAUSE_DB: f64 = 5.0;
/// and has less evidence than this (nats).
const PAUSE_NATS: f64 = 25.0;
/// `K` (over) and `R` (received), the letters that stand alone beside a callsign.
const ALONE: [u8; 2] = [12, 19];

/// The tokens of decoded characters, with a space between two words.
pub(super) fn row(chars: &[SecondChar]) -> Vec<u8> {
    let mut row = Vec::with_capacity(2 * chars.len());
    for c in chars {
        if c.starts_word && !row.is_empty() {
            row.push(SPACE);
        }
        row.push(c.token);
    }
    row
}

/// The text of decoded characters.
pub(super) fn text(chars: &[SecondChar]) -> String {
    token::decode(&row(chars))
}

/// Median level of characters (dB).
fn level(c: &[SecondChar]) -> f64 {
    let mut l: Vec<f64> = c.iter().map(|c| c.level_db).collect();
    l.sort_by(f64::total_cmp);
    l.get(l.len() / 2).copied().unwrap_or(0.0)
}

fn evidence(c: &[SecondChar]) -> f64 {
    c.iter().map(|c| c.evidence).sum()
}

/// Keeps only the transmissions for which `keep` holds.
fn filter(chars: &mut Vec<SecondChar>, mut keep: impl FnMut(&[SecondChar]) -> bool) {
    *chars = chars
        .chunk_by(|_, c| !c.starts_transmission)
        .filter(|part| keep(part))
        .flatten()
        .copied()
        .collect();
}

/// Drops a character that the start of the clip may have cut, and a single mark of a new word that its end cuts: that may be
/// the start of anything. `length_s` = length of the clip.
pub(super) fn drop_cut(chars: &mut Vec<SecondChar>, length_s: f64) {
    if chars
        .first()
        .is_some_and(|c| c.start_s < 2.5 * DOT_S / c.wpm)
    {
        chars.remove(0);
        if let Some(c) = chars.first_mut() {
            (c.starts_word, c.starts_transmission) = (true, true);
        }
    }
    if chars
        .last()
        .is_some_and(|c| c.starts_word && c.end_s > length_s - 0.012 && marks(c.token) == 1)
    {
        chars.pop();
    }
}

/// Drops the transmissions of at least a second that a tone without keying explains better than their text (a carrier, a spur
/// of the receiver).
pub(super) fn drop_unkeyed(b: &[Cx], v: &[f64], evm: f64, chars: &mut Vec<SecondChar>) {
    let at = |t: f64| ((t * FB) as usize).min(b.len());
    filter(chars, |part| {
        let amp = 10f64.powf(level(part) / 20.0);
        let span = at(part[0].start_s)..at(part[part.len() - 1].end_s);
        // how long the tone keeps its phase is not known: 50 ms, 250 ms or 1 s
        let tone = |block: usize| -> f64 {
            b[span.clone()]
                .chunks(block)
                .zip(v[span.clone()].chunks(block))
                .map(|(b, v)| {
                    let (mut r, mut i, mut l) = (0.0, 0.0, 0.0);
                    for (z, v) in b.iter().zip(v) {
                        let w = 1.0 / (v + evm * amp * amp);
                        (r, i, l) = (r + w * z.re, i + w * z.im, l + w);
                    }
                    ln_i0_f64(2.0 * amp * (r * r + i * i).sqrt()) - amp * amp * l
                })
                .sum()
        };
        let best = [25, 125, 500]
            .map(tone)
            .into_iter()
            .fold(f64::MIN, f64::max);
        // the letters of a text are chosen among many
        span.len() < FB as usize || best < evidence(part) - part.len() as f64 * 49f64.ln()
    });
}

/// Drops the transmissions of which the network hears nothing when they have too little evidence for their length (noise) or are
/// much fainter than all that it hears (other stations, echoes).
pub(super) fn drop_unheard(net: &NetVoice, cfg: &SecondConfig, chars: &mut Vec<SecondChar>) {
    if net.is_empty() {
        return;
    }
    // what follows a character may be the next transmission
    let next: Vec<Option<f64>> = (0..chars.len())
        .map(|i| chars.get(i + 1).map(|c| c.start_s))
        .collect();
    let mut i = 0;
    let mut heard = Vec::new();
    let mut quiet: Option<f64> = None;
    for part in chars.chunk_by(|_, c| !c.starts_transmission) {
        let any = part.iter().zip(&next[i..]).any(|(c, next)| {
            let gap = next.map_or(1.0, |t| t - c.end_s);
            net.hears(c.token, c.end_s, DOT_S / c.wpm, gap)
        });
        if any {
            quiet = Some(quiet.map_or(level(part), |q| q.min(level(part))));
        }
        heard.push(any);
        i += part.len();
    }
    let mut heard = heard.into_iter();
    filter(chars, |part| {
        let length = part[part.len() - 1].end_s - part[0].start_s;
        heard.next() == Some(true)
            || evidence(part) >= cfg.alone(length)
                && quiet.is_none_or(|q| level(part) >= q - cfg.faint)
    });
}

/// Drops one or two characters before the first or after the last word gap at which the level changes by more than `db`: such a
/// fragment belongs to another station.
pub(super) fn drop_ghosts(chars: &mut Vec<SecondChar>, db: f64) {
    // the start of every word, and the end
    let words = |c: &[SecondChar]| -> Vec<usize> {
        let mut w: Vec<usize> = (0..c.len())
            .filter(|&i| i == 0 || c[i].starts_word)
            .collect();
        w.push(c.len());
        w
    };
    let w = words(chars);
    let head = (1..w.len() - 1)
        .take_while(|&j| w[j] <= 2)
        .filter(|&j| level(&chars[w[j - 1]..w[j]]) < level(&chars[w[j]..w[j + 1]]) - db)
        .last();
    if let Some(j) = head {
        chars.drain(..w[j]);
    }
    let w = words(chars);
    let tail = (1..w.len() - 1)
        .rev()
        .take_while(|&j| chars.len() - w[j] <= 2)
        .filter(|&j| level(&chars[w[j]..w[j + 1]]) < level(&chars[w[j - 1]..w[j]]) - db)
        .last();
    if let Some(j) = tail {
        chars.truncate(w[j]);
    }
}

/// The letters of one or two marks.
const SHORT: [&str; 6] = ["E", "T", "I", "A", "N", "M"];

/// Drops a word of one letter with one or two marks that the network does not hear and that has less evidence than `least` (nats): noise and the clicks of others
/// write such letters. One for which `is_word` holds stays, because a weak station sends an "A" with less evidence; it is told the letter and whether the word before is made of digits. Nothing is dropped without a network. `ends` = whether the last word is over; one that may go on is no word of one letter.
pub(super) fn drop_stray(
    net: &NetVoice,
    least: f64,
    is_word: impl Fn(u8, bool) -> bool,
    ends: bool,
    chars: &mut Vec<SecondChar>,
) {
    if net.is_empty() || least <= 0.0 {
        return;
    }
    let is_after_number = |i: usize| {
        let word = chars[..i].chunk_by(|_, c| !c.starts_word).next_back();
        word.is_some_and(|w| w.iter().all(|c| DIGITS.contains(&c.token)))
    };
    let is_stray = |i: usize| {
        let (c, next) = (&chars[i], chars.get(i + 1));
        let is_alone = (i == 0 || c.starts_word) && next.map_or(ends, |n| n.starts_word);
        let gap = next.map_or(1.0, |n| n.start_s - c.end_s);
        is_alone
            && c.evidence < least
            && !is_word(c.token, is_after_number(i))
            && SHORT.contains(&&*token::decode(&[c.token]))
            && !net.hears(c.token, c.end_s, DOT_S / c.wpm, gap)
    };
    let stray: Vec<bool> = (0..chars.len()).map(is_stray).collect();
    if !stray.contains(&true) {
        return;
    }
    let mut kept = Vec::with_capacity(chars.len());
    // the letter after it begins what it has begun
    let mut begins = false;
    for (c, stray) in chars.iter().zip(stray) {
        let starts_transmission = c.starts_transmission || begins;
        begins = stray && starts_transmission;
        if !stray {
            kept.push(SecondChar {
                starts_transmission,
                ..*c
            });
        }
    }
    *chars = kept;
}

/// Behind the filter of a receiver: drops one or two characters at an end that the noise has written. The AGC makes the noise of a pause about as loud as the
/// station, so that their level tells nothing; but the marks of the station press the noise down, and these do not. They stand more than [`PAUSE_DB`] less above the noise of their
/// time than those beside them. `noise` = its variance at every sample.
pub(super) fn drop_pauses(chars: &mut Vec<SecondChar>, noise: &[f64]) {
    let at = |t: f64| ((t * FB) as usize).min(noise.len());
    // the level of a character over the noise (dB), and its evidence
    let mut heights: Vec<(f64, f64)> = (chars.iter())
        .map(|c| {
            let (from, to) = (at(c.start_s), at(c.end_s).max(at(c.start_s)));
            // the noise is still loud at the start of a mark that presses it down
            let after = noise.get(to + HOP).copied().unwrap_or(f64::MAX);
            let v = middle(&mut noise[from..to].to_vec()).min(after);
            (c.level_db - 10.0 * v.max(LEAST_NOISE).log10(), c.evidence)
        })
        .collect();
    let head = of_a_pause(&heights);
    heights.reverse();
    let tail = of_a_pause(&heights);
    chars.truncate(chars.len() - tail);
    chars.drain(..head.min(chars.len()));
    if let (Some(c), true) = (chars.first_mut(), head > 0) {
        (c.starts_word, c.starts_transmission) = (true, true);
    }
}

/// The value in the middle; 0 without values.
fn middle(x: &mut [f64]) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    let nth = x.len() / 2;
    *x.select_nth_unstable_by(nth, f64::total_cmp).1
}

/// How many characters at the start the noise of a pause has written. `heights` = level over the noise (dB) and evidence (nats) of every character.
fn of_a_pause(heights: &[(f64, f64)]) -> usize {
    let is_low = |n: &usize| {
        let (ends, beside) = heights.split_at((*n).min(heights.len()));
        let mut beside: Vec<f64> = beside.iter().take(5).map(|x| x.0).collect();
        beside.sort_by(f64::total_cmp);
        beside.len() >= 3 && {
            let least = beside[beside.len() / 2] - PAUSE_DB;
            ends.iter().all(|x| x.0 < least && x.1 < PAUSE_NATS)
        }
    };
    [2, 1].into_iter().find(is_low).unwrap_or(0)
}

/// The sign of an error stays one where the network hears it, although a longer gap between two of its dots has made characters of it: as few
/// characters of dots only as have all its dots together, within a word.
pub(super) fn mend_errors(net: &NetVoice, chars: &mut Vec<SecondChar>) {
    let dots_only = |c: &SecondChar| c.token != ERR && !has_dash(c.token);
    let mut e = 0;
    while e < chars.len() {
        let (mut a, mut n) = (e, 0);
        while dots_only(&chars[a]) {
            n += marks(chars[a].token);
            if n >= marks(ERR) || a == 0 || chars[a].starts_word {
                break;
            }
            a -= 1;
        }
        let last = chars[e];
        let gap = chars.get(e + 1).map_or(1.0, |c| c.start_s - last.end_s);
        if a < e && n >= marks(ERR) && net.hears(ERR, last.end_s, DOT_S / last.wpm, gap) {
            chars[a] = SecondChar {
                token: ERR,
                end_s: last.end_s,
                evidence: evidence(&chars[a..=e]),
                ..chars[a]
            };
            chars.drain(a + 1..=e);
            e = a;
        }
        e += 1;
    }
}

/// A row of dots is one sign of an error, however long: characters of dots only right after it belong to it.
pub(super) fn join_errors(chars: &mut Vec<SecondChar>) {
    chars.dedup_by(|c, last| {
        let more = last.token == ERR && !has_dash(c.token) && (!c.starts_word || c.token == ERR);
        if more {
            last.end_s = c.end_s;
        }
        more
    });
}

/// Words as a row of tokens with the number of their word: a space (no word) between two words.
fn row_of(words: &[Vec<u8>]) -> Vec<(u8, usize)> {
    let mut row = Vec::new();
    for (k, w) in words.iter().enumerate() {
        if k > 0 {
            row.push((SPACE, usize::MAX));
        }
        row.extend(w.iter().map(|&t| (t, k)));
    }
    row
}

/// For every token of `old` the one of `new` in its place on the cheapest way to turn one text into the other.
fn places(old: &[(u8, usize)], new: &[(u8, usize)]) -> Vec<Option<usize>> {
    /// Cost of a token more or less.
    const ONE: usize = 5;
    let swap = |x: u8, y: u8| match (x == y, (x == SPACE) != (y == SPACE)) {
        (true, _) => 0,
        (_, true) => 6,
        _ => 5,
    };
    let mut cost = vec![vec![0usize; new.len() + 1]; old.len() + 1];
    for i in 0..=old.len() {
        for j in 0..=new.len() {
            cost[i][j] = match (i, j) {
                (0, _) => ONE * j,
                (_, 0) => ONE * i,
                _ => (cost[i - 1][j - 1] + swap(old[i - 1].0, new[j - 1].0))
                    .min(cost[i - 1][j] + ONE)
                    .min(cost[i][j - 1] + ONE),
            };
        }
    }
    let mut at = vec![None; old.len()];
    let (mut i, mut j) = (old.len(), new.len());
    while i > 0 && j > 0 {
        if cost[i][j] == cost[i - 1][j - 1] + swap(old[i - 1].0, new[j - 1].0) {
            (i, j) = (i - 1, j - 1);
            at[i] = Some(j);
        } else if cost[i][j] == cost[i - 1][j] + ONE {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    at
}

/// A callsign of the list in the first reading stays when the new one has at least half of its characters but no callsign of
/// the list in its place, unless it is there as often as in the first one. It takes the place of those characters. What else
/// their words have stays as a word of its own when it is longer than one character or has a counterpart in another word of the
/// first reading. The whole callsign with a stroke behind or before it is another callsign.
pub(super) fn keep_known(calls: &CallTree, first: &str, chars: &mut Vec<SecondChar>) {
    let first: Vec<Vec<u8>> = first.split_whitespace().filter_map(tokens).collect();
    if chars.is_empty() || !first.iter().any(|w| calls.is_call(w)) {
        return;
    }
    let mut old = std::mem::take(chars);
    let words: Vec<Vec<u8>> = old
        .chunk_by(|_, c| !c.starts_word)
        .map(|w| w.iter().map(|c| c.token).collect())
        .collect();
    // where every word begins, and the word of every character
    let mut begin = vec![0];
    let mut word = Vec::with_capacity(old.len());
    for (k, w) in words.iter().enumerate() {
        word.resize(word.len() + w.len(), k);
        begin.push(word.len());
    }
    let (p, n) = (row_of(&first), row_of(&words));
    let at = places(&p, &n);
    // the word of the first reading that every character has its counterpart in: before it there is a space for every word
    let mut other = vec![usize::MAX; old.len()];
    for ((_, k), j) in p.iter().zip(&at) {
        if let Some((j, (_, q))) = j.and_then(|j| Some((j, n.get(j)?))) {
            if *q < words.len() {
                other[j - q] = *k;
            }
        }
    }
    let times = |text: &[Vec<u8>], w: &[u8]| text.iter().filter(|x| x[..] == *w).count();
    // the first character that is not yet written
    let mut next = 0;
    for (k, w) in first.iter().enumerate() {
        let place = |c: &usize| *c == k;
        let (Some(a), Some(e)) = (other.iter().position(place), other.iter().rposition(place))
        else {
            continue;
        };
        let same = |i: &usize| p[*i].1 == k && at[*i].is_some_and(|j| p[*i].0 == n[j].0);
        let same = (0..p.len()).filter(same).count();
        if a < next
            || 2 * same < w.len()
            || !calls.is_call(w)
            || times(&words, w) >= times(&first, w)
            || words[word[a]..=word[e]].iter().any(|x| calls.is_call(x))
        {
            continue;
        }
        // a stroke does not belong to it
        let (a, e) = match (a..=e).find(|c| old[*c].token == STROKE) {
            Some(c) if w.contains(&STROKE) || c == a && c == e => (a, e),
            Some(c) if c - a >= e - c => (a, c - 1),
            Some(c) => (c + 1, e),
            None => (a, e),
        };
        let (before, after) = (begin[word[a]].max(next)..a, e + 1..begin[word[e] + 1]);
        let near = [before.clone().last(), after.clone().next()];
        let stroke = near.into_iter().flatten().any(|c| old[c].token == STROKE);
        if stroke && same == w.len() && e + 1 - a == w.len() {
            continue;
        }
        let stays =
            |rest: &Range<usize>| rest.len() > 1 || rest.clone().any(|c| other[c] < first.len());
        let from = if stays(&before) { a } else { before.start };
        let to = if stays(&after) { e + 1 } else { after.end };
        chars.extend_from_slice(&old[next..from]);
        let gone = &old[from..to];
        let (c, len) = (gone[0], w.len() as f64);
        let step = (gone[gone.len() - 1].end_s - c.start_s) / len;
        let share = evidence(gone) / len;
        chars.extend(w.iter().enumerate().map(|(i, &token)| SecondChar {
            token,
            start_s: c.start_s + i as f64 * step,
            end_s: c.start_s + (i as f64 + 0.8) * step,
            evidence: share,
            starts_word: i == 0,
            starts_transmission: i == 0 && c.starts_transmission,
            ..c
        }));
        next = to;
        if let Some(c) = old.get_mut(next) {
            c.starts_word = true;
        }
    }
    chars.extend_from_slice(&old[next..]);
}

/// Whether a word looks like an ordinary callsign, whatever signs stand around it: a prefix of one or two signs, digits and one to three
/// letters. Of a word with strokes the longest part tells.
fn has_form(word: &[u8]) -> bool {
    let letter = |t: &u8| LETTERS.contains(t);
    let digit = |t: &u8| DIGITS.contains(t);
    let part = word
        .split(|t| !letter(t) && !digit(t))
        .max_by_key(|p| p.len());
    let part = part.unwrap_or_default();
    let ends = |p: &[u8], of: &dyn Fn(&u8) -> bool| p.iter().rev().take_while(|t| of(t)).count();
    let n = ends(part, &letter);
    let rest = &part[..part.len() - n];
    let prefix = &rest[..rest.len() - ends(rest, &digit)];
    let is_prefix = match prefix {
        [a] => letter(a),
        // no country has a prefix that begins with 0 or 1
        [a, b] => letter(a) || *a > DIGITS.start + 1 && letter(b),
        _ => false,
    };
    is_prefix && (1..4).contains(&n) && part.len() > 3 && !is_call_lookalike(&token::decode(part))
}

/// Whether a token stands inside words: a letter, a digit or the stroke.
fn in_words(token: u8) -> bool {
    LETTERS.contains(&token) || DIGITS.contains(&token) || token == STROKE
}

/// Whether a word is a number: two digits at least, or digits with a unit (`40M`, `5C`, `3EL`, `2ND`).
pub(super) fn is_number(word: &[u8]) -> bool {
    const UNITS: [&str; 15] = [
        "CM", "DB", "EL", "FT", "KM", "KW", "ND", "RD", "ST", "TH", "KHZ", "MHZ", "UTC", "WPM",
        "YRS",
    ];
    let n = word.iter().take_while(|t| DIGITS.contains(t)).count();
    match word.len() - n {
        0 => n > 1,
        1 => n > 0,
        _ => n > 0 && UNITS.contains(&&*token::decode(&word[n..])),
    }
}

/// The words that end before the character `c` and begin with it, without the signs around them.
fn beside(chars: &[SecondChar], c: usize) -> [Vec<u8>; 2] {
    let (mut a, mut e) = (c, c);
    while a > 0 && in_words(chars[a - 1].token) && (a == c || !chars[a].starts_word) {
        a -= 1;
    }
    while e < chars.len() && in_words(chars[e].token) && (e == c || !chars[e].starts_word) {
        e += 1;
    }
    [a..c, c..e].map(|r| chars[r].iter().map(|c| c.token).collect())
}

/// A callsign of the first reading that the list does not have stays a word of its own when the new reading has all its signs in a row. The
/// language does not know it: it reads a long gap of a hand inside it as a space, above all where a callsign of the list would end
/// (`DU7X CA`), and may join it with the word beside it. The new reading is right about such a place when there is something known on
/// both sides of it (`K1ABDE` is `K1AB DE`, `A40M` is `A 40M`) or when a sign more makes a callsign (`K1AB C`).
pub(super) fn keep_whole(
    calls: &CallTree,
    words: &WordTree,
    first: &str,
    chars: &mut [SecondChar],
) {
    let first: Vec<Vec<u8>> = first.split_whitespace().filter_map(tokens).collect();
    // a sign beside a callsign is none of it
    let first = first.iter().flat_map(|w| w.split(|t| !in_words(*t)));
    let first: Vec<Vec<u8>> = first.filter(|w| !w.is_empty()).map(Vec::from).collect();
    if chars.is_empty() || !first.iter().any(|w| has_form(w)) {
        return;
    }
    let read: Vec<Vec<u8>> = chars
        .chunk_by(|_, c| !c.starts_word)
        .map(|w| w.iter().map(|c| c.token).collect())
        .collect();
    let (p, n) = (row_of(&first), row_of(&read));
    let at = places(&p, &n);
    let is_known = |w: &[u8]| match w {
        [t] => ALONE.contains(t),
        _ => words.contains(w) || calls.contains(w) || has_form(w),
    };
    let are_two = |[x, y]: [Vec<u8>; 2]| {
        // two letters may be a word by chance
        let is_long = |w: &[u8]| w.len() > 2 && words.contains(w);
        is_long(&x)
            || is_long(&y)
            || is_known(&x) && (is_known(&y) || is_number(&y))
            || words.contains(&x) && is_number(&y)
            || is_number(&x) && is_known(&y)
    };
    for (k, w) in first.iter().enumerate() {
        if !has_form(w) || calls.is_call(w) {
            continue;
        }
        // its signs in the new reading: before each there is a space for every word
        let signs = p.iter().zip(&at).filter(|((_, word), _)| *word == k);
        let own = signs.filter_map(|((t, _), j)| {
            let (j, (u, q)) = j.and_then(|j| Some((j, n.get(j)?)))?;
            (u == t && *q < read.len()).then(|| j - q)
        });
        let own: Vec<usize> = own.collect();
        let in_a_row = own.windows(2).all(|c| c[1] == c[0] + 1);
        let (Some(&a), true) = (own.first(), own.len() == w.len() && in_a_row) else {
            continue;
        };
        let e = a + w.len();
        let gaps: Vec<usize> = (a + 1..e).filter(|&c| chars[c].starts_word).collect();
        let is_right = |&c: &usize| chars[c].starts_transmission || are_two(beside(chars, c));
        if gaps.iter().any(is_right) {
            continue;
        }
        for c in gaps {
            chars[c].starts_word = false;
        }
        // where it has grown onto a word beside it
        for c in [a, e] {
            if c == 0 || c == chars.len() || chars[c].starts_word {
                continue;
            }
            let two = beside(chars, c);
            chars[c].starts_word = two.iter().all(|w| !w.is_empty()) && !is_known(&two.concat());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::net::tests::{network, token};
    use super::*;

    /// Characters `sign:level`, a word gap before those that start with a space.
    fn chars(text: &[(&str, f64)]) -> Vec<SecondChar> {
        text.iter()
            .enumerate()
            .map(|(i, (s, level))| SecondChar {
                token: token(s.trim()),
                starts_word: i == 0 || s.starts_with(' '),
                level_db: *level,
                start_s: i as f64,
                end_s: i as f64 + 0.5,
                wpm: 30.0,
                ..SecondChar::default()
            })
            .collect()
    }

    #[test]
    fn characters_that_the_clip_cuts_are_dropped() {
        let mut c = chars(&[("E", 0.0), ("K", 0.0), (" T", 0.0)]);
        drop_cut(&mut c, 2.505);
        assert_eq!(text(&c), "K");
        assert!(c[0].starts_word && c[0].starts_transmission);
        // enough silence before and after
        let mut c = chars(&[("E", 0.0), ("K", 0.0), (" T", 0.0)]);
        c[0].start_s = 0.11;
        drop_cut(&mut c, 2.6);
        assert_eq!(text(&c), "EK T");
        drop_cut(&mut Vec::new(), 1.0);
    }

    #[test]
    fn a_sign_of_an_error_that_fell_apart_is_one_where_the_network_hears_it() {
        let cfg = SecondConfig::default();
        // the sign that ends at 3.5 s comes out within the gap after it
        let net = NetVoice::new(&network(600, &[(222, "<ERR>")], 0.999), &cfg);
        let mend = |net: &NetVoice, signs: &[&str]| {
            let mut c = chars(&signs.iter().map(|s| (*s, 0.0)).collect::<Vec<_>>());
            mend_errors(net, &mut c);
            assert!(c.windows(2).all(|c| c[0].end_s < c[1].start_s));
            text(&c)
        };
        assert_eq!(mend(&net, &["H", "U", "H", "H", " H"]), "HU<ERR> H");
        assert_eq!(mend(&net, &["U", "I", "5", "S", "K"]), "UI<ERR>K");
        assert_eq!(mend(&net, &["U", "I", "S", "S", "K"]), "U<ERR>K");
        // too few dots, a dash among them, or a new word
        assert_eq!(mend(&net, &["U", "N", "I", "5", "K"]), "UNI5K");
        assert_eq!(mend(&net, &["U", "5", "V", "I", "K"]), "U5VIK");
        assert_eq!(mend(&net, &["U", "K", "5", " S", "K"]), "UK5 SK");
        // the network hears it elsewhere, or there is no network
        assert_eq!(mend(&net, &["H", "H", "U", "K", "E"]), "HHUKE");
        assert_eq!(mend(&net, &["U", "K", "K", "K", "H", "H"]), "UKKKHH");
        let silent = NetVoice::new(&[], &cfg);
        assert_eq!(mend(&silent, &["H", "U", "H", "H", " H"]), "HUHH H");
        assert_eq!(mend(&net, &[]), "");
    }

    #[test]
    fn a_row_of_dots_is_one_sign_of_an_error() {
        let mut c = chars(&[
            ("<ERR>", 0.0),
            ("I", 0.0),
            (" <ERR>", 0.0),
            (" E", 0.0),
            ("I", 0.0),
        ]);
        join_errors(&mut c);
        assert_eq!(text(&c), "<ERR> EI");
        assert!((c[0].end_s - 2.5).abs() < 1e-9);
    }

    #[test]
    fn a_faint_fragment_at_an_end_belongs_to_another_station() {
        let mut c = chars(&[
            ("E", -60.0),
            (" T", -40.0),
            ("U", -41.0),
            (" S", -39.0),
            ("P", -40.0),
            ("5", -40.0),
            (" I", -58.0),
        ]);
        drop_ghosts(&mut c, 12.0);
        assert_eq!(text(&c), "TU SP5");
        // a longer word stays, however faint
        let mut c = chars(&[
            ("S", -60.0),
            ("P", -60.0),
            ("5", -60.0),
            (" T", -40.0),
            ("U", -41.0),
        ]);
        drop_ghosts(&mut c, 12.0);
        assert_eq!(text(&c), "SP5 TU");
        drop_ghosts(&mut Vec::new(), 12.0);
    }

    #[test]
    fn what_the_noise_of_a_pause_has_written_is_dropped_at_both_ends() {
        // every character stands `level` dB above the noise of its time: in the pauses both are 20 dB higher, at the first one except for the
        // time `quiet` (s)
        let read_from = |quiet: [f64; 2], signs: &[(&str, f64)], evidence: f64| {
            let mut c = chars(signs);
            let mut noise = Vec::new();
            for (i, c) in c.iter_mut().enumerate() {
                let loud = if (2..6).contains(&i) { 0.0 } else { 20.0 };
                noise.extend(vec![10f64.powf((loud - 60.0) / 10.0); FB as usize]);
                (c.level_db, c.evidence) = (c.level_db + loud - 60.0, evidence);
            }
            noise[(quiet[0] * FB) as usize..(quiet[1] * FB) as usize].fill(1e-6);
            drop_pauses(&mut c, &noise);
            (text(&c), c.first().is_some_and(|c| c.starts_transmission))
        };
        let read = |signs: &[(&str, f64)], evidence: f64| read_from([1.0; 2], signs, evidence);
        let signs = [
            ("E", 0.0),
            ("T", 1.0),
            (" K", 8.0),
            ("1", 7.0),
            ("A", 9.0),
            ("B", 8.0),
            (" E", 2.0),
        ];
        assert_eq!(read(&signs, 20.0), ("K1AB".to_owned(), true));
        // what has more evidence was sent, by a weaker station
        assert_eq!(read(&signs, 30.0), ("ET K1AB E".to_owned(), false));
        // a mark that the station has sent presses the noise down until it ends (at 0.5 s)
        for (from_s, want) in [(0.1, "ET K1AB"), (0.5, "ET K1AB"), (0.52, "K1AB")] {
            assert_eq!(read_from([from_s, 1.0], &signs, 20.0).0, want, "{from_s}");
        }
        // also when the noise is loud again after it: what counts is the noise of most of its time, not the mean
        let mut weaker = signs;
        weaker[0].1 = -1.0;
        assert_eq!(read_from([0.2, 0.5], &weaker, 20.0).0, "ET K1AB");
        // the first sign of a word that fades, and a text of three characters
        let mut fades = signs;
        (fades[0].1, fades[1].1, fades[6].1) = (5.0, 4.0, 4.0);
        assert_eq!(read(&fades, 20.0).0, "ET K1AB E");
        assert_eq!(read(&signs[..3], 20.0).0, "ET K");
        // the second one alone does not count
        fades[1].1 = 0.0;
        assert_eq!(read(&fades, 20.0).0, "ET K1AB E");
        drop_pauses(&mut Vec::new(), &[]);
    }

    #[test]
    fn a_transmission_that_the_network_does_not_hear_needs_evidence_and_level() {
        let cfg = SecondConfig::default();
        // the "K" that ends at 1.4 s comes out within the break after it
        let net = NetVoice::new(&network(600, &[(91, "K")], 0.999), &cfg);
        let part = |sign: &str, start_s: f64, level_db: f64, evidence: f64| SecondChar {
            token: token(sign),
            start_s,
            end_s: start_s + 0.4,
            wpm: 30.0,
            level_db,
            evidence,
            starts_transmission: true,
            starts_word: true,
            ..SecondChar::default()
        };
        // 0.4 s need 54.8 nats
        let mut c = vec![
            part("K", 1.0, -40.0, 20.0),
            part("T", 3.0, -40.0, 54.0),
            part("N", 5.0, -51.0, 500.0),
            part("A", 7.0, -49.0, 55.0),
        ];
        drop_unheard(&net, &cfg, &mut c);
        assert_eq!(text(&c), "K A");
        // and 1.4 s need more
        let mut c = vec![part("K", 1.0, -40.0, 20.0), part("A", 7.0, -40.0, 55.0)];
        c[1].end_s += 1.0;
        drop_unheard(&net, &cfg, &mut c);
        assert_eq!(text(&c), "K");
        // without a network all stay
        let mut c = vec![part("T", 3.0, -40.0, 5.0)];
        drop_unheard(&NetVoice::new(&[], &cfg), &cfg, &mut c);
        assert_eq!(text(&c), "T");
    }

    #[test]
    fn a_stray_letter_needs_evidence_when_the_network_does_not_hear_it() {
        let cfg = SecondConfig::default();
        // a character starts every second and ends half a second later; the network hears the one that ends at 3.5 s
        let net = NetVoice::new(&network(600, &[(222, "T")], 0.999), &cfg);
        let read_with = |net: &NetVoice, least: f64, ends: bool, signs: &[(&str, f64)]| {
            let mut c = chars(signs);
            for (c, (_, evidence)) in c.iter_mut().zip(signs) {
                (c.level_db, c.evidence) = (-40.0, *evidence);
            }
            c[0].starts_transmission = true;
            drop_stray(net, least, |_, _| false, ends, &mut c);
            assert!(c.is_empty() || c[0].starts_word && c[0].starts_transmission);
            text(&c)
        };
        let read = |signs: &[(&str, f64)]| read_with(&net, 60.0, true, signs);
        let sent = |letter: &str, evidence: f64| {
            let word = format!(" {letter}");
            let signs = [
                ("T", 90.0),
                ("U", 90.0),
                (word.as_str(), evidence),
                (" 7", 9.0),
            ];
            read(&signs)
        };
        // the spaces around it become one
        for letter in SHORT {
            assert_eq!(sent(letter, 59.0), "TU 7", "{letter}");
            assert_eq!(sent(letter, 60.0), format!("TU {letter} 7"));
        }
        // longer letters, digits and signs stay
        for letter in ["S", "K", "R", "U", "5", "="] {
            assert_eq!(sent(letter, 5.0), format!("TU {letter} 7"));
        }
        // letters inside a word, and one with a sign of its own beside it
        let word = [
            ("A", 5.0),
            ("T", 5.0),
            (" E", 5.0),
            ("?", 5.0),
            (" =", 5.0),
            ("E", 5.0),
        ];
        assert_eq!(read(&word), "AT E? =E");
        // the network hears the "T" that ends at 3.5 s, not the one that ends at 2.5 s
        let two = [
            ("7", 9.0),
            ("3", 9.0),
            (" T", 5.0),
            (" T", 5.0),
            (" 7", 9.0),
        ];
        assert_eq!(read(&two), "73 T 7");
        // the first letter takes the start of the transmission with it, and one that is alone the whole of it
        assert_eq!(
            read(&[("E", 5.0), (" E", 5.0), (" T", 90.0), ("U", 5.0)]),
            "TU"
        );
        assert_eq!(read(&[("E", 5.0)]), "");
        // nobody knows how the last word goes on when the clip ends in it
        let open = [("T", 90.0), ("U", 90.0), (" E", 5.0)];
        assert_eq!(read(&open), "TU");
        assert_eq!(read_with(&net, 60.0, false, &open), "TU E");
        // with the rule off, and without a network, all stay
        assert_eq!(read_with(&net, 0.0, true, &open), "TU E");
        assert_eq!(
            read_with(&NetVoice::new(&[], &cfg), 60.0, true, &open),
            "TU E"
        );
        drop_stray(&net, 60.0, |_, _| false, true, &mut Vec::new());
        // an ordinary word of one letter stays, and one that is a word behind a number
        let kept = |signs: &[(&str, f64)]| {
            let mut c = chars(signs);
            c.iter_mut().for_each(|c| c.level_db = -40.0);
            let is_word = |t: u8, after_number: bool| match token::decode(&[t]).as_str() {
                "A" => true,
                "M" => after_number,
                _ => false,
            };
            drop_stray(&net, 60.0, is_word, true, &mut c);
            text(&c)
        };
        let signs = [
            ("T", 0.0),
            ("U", 0.0),
            (" A", 0.0),
            (" E", 0.0),
            (" M", 0.0),
        ];
        assert_eq!(kept(&signs), "TU A");
        let signs = [("O", 0.0), ("N", 0.0), (" 2", 0.0), ("0", 0.0), (" M", 0.0)];
        assert_eq!(kept(&signs), "ON 20 M");
        assert_eq!(kept(&[("K", 0.0), ("2", 0.0), (" M", 0.0)]), "K2");
    }

    #[test]
    fn a_text_read_from_a_steady_tone_is_dropped() {
        // the tone at -40 dB, on all the time or in marks of 100 ms, noise variance as strong as the tone
        let n = (4.0 * FB) as usize;
        let signal = |keyed: bool| -> Vec<Cx> {
            (0..n)
                .map(|i| Cx {
                    re: if keyed && i / 50 % 2 == 1 { 0.0 } else { 0.01 },
                    im: 0.0,
                })
                .collect()
        };
        let v = vec![1e-4; n];
        // half of the time is marks: they have half of the evidence that there is for a tone of 3 s
        let fives = || -> Vec<SecondChar> {
            (0..3)
                .map(|i| SecondChar {
                    token: token("5"),
                    start_s: 0.5 + f64::from(i),
                    end_s: 1.5 + f64::from(i),
                    level_db: -40.0,
                    evidence: 250.0,
                    wpm: 12.0,
                    starts_transmission: i == 0,
                    starts_word: i == 0,
                    ..SecondChar::default()
                })
                .collect()
        };
        let mut c = fives();
        drop_unkeyed(&signal(false), &v, 0.05, &mut c);
        assert!(c.is_empty());
        let mut c = fives();
        drop_unkeyed(&signal(true), &v, 0.05, &mut c);
        assert_eq!(text(&c), "555");
        // a single short mark says nothing about keying
        let mut c = fives();
        c.truncate(1);
        c[0].end_s = c[0].start_s + 0.2;
        drop_unkeyed(&signal(false), &v, 0.05, &mut c);
        assert_eq!(text(&c), "5");
    }

    #[test]
    fn a_known_callsign_of_the_first_reading_stays() {
        let calls = CallTree::new(["K1ABC", "K1ABD", "DL2XYZ"]);
        let read = |first: &str, new: &[&str]| -> String {
            let mut c = chars(&new.iter().map(|s| (*s, 0.0)).collect::<Vec<_>>());
            keep_known(&calls, first, &mut c);
            assert!(c.windows(2).all(|c| c[0].start_s < c[1].start_s));
            assert!(c.iter().all(|c| c.start_s < c.end_s));
            text(&c)
        };
        let broken = ["T", "U", " K", "1", " B", "C", " T", "E"];
        assert_eq!(read("TU K1ABC TE", &broken), "TU K1ABC TE");
        // not a callsign of the list, or too little of it in the new reading
        assert_eq!(read("TU K1XBC TE", &broken), "TU K1 BC TE");
        assert_eq!(read("TU DL2XYZ TE", &broken), "TU K1 BC TE");
        // another one of the list in its place, or the same one elsewhere
        let other = ["K", "1", "A", "B", "D", " T", "U"];
        assert_eq!(read("K1ABC TU", &other), "K1ABD TU");
        let twice = ["K", "1", "A", " K", "1", "A", "B", "C"];
        assert_eq!(read("K1ABC", &twice), "K1A K1ABC");
        // in both places when it was sent twice
        assert_eq!(read("K1ABC K1ABC", &twice), "K1ABC K1ABC");
        // a word of the first reading that is glued to it stays
        let sign = |s: &str| -> Vec<String> {
            let mut row = Vec::new();
            for w in s.split(' ') {
                let glue = |i: usize| if i == 0 { " " } else { "" };
                row.extend(
                    w.chars()
                        .enumerate()
                        .map(|(i, c)| format!("{}{c}", glue(i))),
                );
            }
            row
        };
        for (first, new, want) in [
            ("5NN 001 K1ABC", "5NN 001K1ABC", "5NN 001 K1ABC"),
            ("K1ABC 5NN 123", "K1AB5NN 123", "K1ABC 5NN 123"),
            ("DE K1ABC K1ABC K", "DE K1ABC K1ABCK", "DE K1ABC K1ABC K"),
            ("K1ABC DL2XYZ TU", "K1ABDL2XZ TU", "K1ABC DL2XYZ TU"),
            // more than one character without a counterpart, too; one alone is a part of the broken callsign
            ("K1ABC", "73K1AB", "73 K1ABC"),
            ("K1ABC TU", "TA1ABC TU", "K1ABC TU"),
            // a callsign with a stroke is another one
            ("K1ABC", "K1ABC/P", "K1ABC/P"),
            ("K1ABC", "F/K1ABC", "F/K1ABC"),
            ("K1ABC", "K1AB/P", "K1ABC /P"),
        ] {
            let new = sign(new);
            let new: Vec<&str> = new.iter().map(String::as_str).collect();
            assert_eq!(read(first, &new), want);
        }
        assert_eq!(read("K1ABC", &[]), "");
        assert_eq!(read("", &broken), "TU K1 BC TE");
    }

    #[test]
    fn a_callsign_that_the_list_does_not_have_stays_a_word() {
        let table = cw_lang::CharTable::every_letter();
        let calls = CallTree::new(["SP5ABC", "K1ABC", "DU7X", "VL4U"]);
        let words = [
            "A", "AM", "DE", "ES", "GE", "IS", "MY", "ON", "TU", "UR", "TNX", "5NN",
        ];
        let words = WordTree::new(words, &table, 0.0);
        let read = |first: &str, new: &str| -> String {
            let new = new.split_whitespace().filter_map(tokens).flat_map(|w| {
                let sign = |(i, t)| [["", " "][usize::from(i == 0)], &token::decode(&[t])].concat();
                w.into_iter().enumerate().map(sign).collect::<Vec<_>>()
            });
            let new: Vec<String> = new.collect();
            let mut c = chars(&new.iter().map(|s| (s.as_str(), 0.0)).collect::<Vec<_>>());
            keep_whole(&calls, &words, first, &mut c);
            text(&c)
        };
        for (first, new, want) in [
            // a gap inside it, once or more
            ("DE OL3VW TNX", "DE OL3 VW TNX", "DE OL3VW TNX"),
            ("VL4UX", "VL4U X", "VL4UX"),
            ("VL4UX VL4U X", "VL4U X VL4U TU", "VL4UX VL4U TU"),
            ("ON8LXU/QRP K", "ON8LX U/QRP K", "ON8LXU/QRP K"),
            ("DU7XCA DU7XCA", "DU7X CA DU7X CADU", "DU7XCA DU7XCA DU"),
            ("ON5ABC", "ON 5ABC", "ON5ABC"),
            ("A61AB", "A 61AB", "A61AB"),
            // the word beside it
            ("DE BA3ZU GE", "DE BA3ZUGE", "DE BA3ZU GE"),
            ("DE BA3ZU GE", "DEBA3ZU GE", "DE BA3ZU GE"),
            ("UA2DOR K", "UA2DORK", "UA2DOR K"),
            // a sign beside it
            ("DE OL3VW<KN>", "DE OL3 VW <KN>", "DE OL3VW <KN>"),
            ("DE K1ABC<KN>", "DE K1ABC <KN>", "DE K1ABC <KN>"),
            ("= OL3VW ?", "=OL3VW?", "=OL3VW?"),
            // the new reading is right: something known on both sides, or a callsign with one sign more
            ("ER7TDE", "ER7T DE", "ER7T DE"),
            ("DU7XDE DU7XK", "DU7X DE DU7X K", "DU7X DE DU7X K"),
            ("D EK1AB", "DE K1AB", "DE K1AB"),
            ("RK1ABC DE", "R K1ABC DE", "R K1ABC DE"),
            ("Z1KTN X", "Z1K TNX", "Z1K TNX"),
            ("TU5NN 14", "TU 5NN 14", "TU 5NN 14"),
            ("A40M ES", "A 40M ES", "A 40M ES"),
            ("ON6M IS100W", "ON 6M IS 100W", "ON 6M IS 100W"),
            ("A3EL MY2ND", "A 3EL MY 2ND", "A 3EL MY 2ND"),
            ("UR339ES AM65ES", "UR 339 ES AM 65 ES", "UR 339 ES AM 65 ES"),
            ("BA3ZU K", "BA3ZUK", "BA3ZUK"),
            ("UA1KR V", "UA1KRV", "UA1KRV"),
            ("HK6BYT /P", "HK6BYT/P", "HK6BYT/P"),
            // another sign, or no callsign
            ("OL3VW", "OL3 VV", "OL3 VV"),
            ("100W", "100 W", "100 W"),
            ("1C1C", "1C 1C", "1C 1C"),
            ("T9C", "T 9C", "T 9C"),
            // the list knows it
            ("K1ABC", "K1A BC", "K1A BC"),
            ("", "OL3 VW", "OL3 VW"),
            ("OL3VW", "", ""),
        ] {
            assert_eq!(read(first, new), want, "{first}");
        }
        // a longer break inside it is none of its gaps
        let mut c = chars(&["O", "L", "3", " V", "W"].map(|s| (s, 0.0)));
        c[3].starts_transmission = true;
        keep_whole(&calls, &words, "OL3VW", &mut c);
        assert_eq!(text(&c), "OL3 VW");
    }

    #[test]
    fn an_ordinary_callsign_has_a_prefix_digits_and_up_to_three_letters() {
        let form = |w: &str| has_form(&tokens(w).unwrap());
        for w in [
            "K1ABC", "K1AB", "SP100X", "9A1A", "2E0ABC", "E77DX", "DL1ABC/P", "F/K1ABC", "K1ABC?",
        ] {
            assert!(form(w), "{w}");
        }
        for w in [
            "K1A", "599", "5NN", "100W", "40M", "1C1C", "DEK1ABC", "K1ABCD", "IC7300", "TEST",
            "73", "/P",
        ] {
            assert!(!form(w), "{w}");
        }
        let number = |w: &str| is_number(&tokens(w).unwrap());
        for w in ["73", "40M", "5C", "3EL", "2ND", "20WPM"] {
            assert!(number(w), "{w}");
        }
        for w in ["5", "3ZU", "61AB", "EL", "K4"] {
            assert!(!number(w), "{w}");
        }
    }
}
