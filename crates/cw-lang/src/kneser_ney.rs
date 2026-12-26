//! Interpolated modified Kneser-Ney smoothing: version 2 of the language model file (T48.11).
//!
//! The highest order uses the counts of the text; a lower order counts in how many different
//! ways its n-gram is preceded (continuation counts). Each level gives a part of its mass to
//! the next shorter context (three discounts from the counts of counts, Chen and Goodman 1999),
//! down to the uniform distribution, so `P(. | context)` sums to 1 over the tokens 1..`VOCAB`.
//! A dropped n-gram gives its whole count to the shorter context.

use crate::error::LangError;
use cw_core::consts::VOCAB;
use cw_core::token::SPACE;
use std::collections::BTreeMap;

/// Highest order a model may have (6 bits a token in a packed key).
pub(crate) const MAX_ORDER: usize = 8;
/// Step of the stored `ln` values.
const STEP: f32 = 0.005;
/// Largest stored value in steps (two symbols of 6 bits).
const MAX_STEPS: u16 = 4095;
/// The symbols of 6-bit values in the file, in ascending order (`.` = 0).
const SYMBOLS: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// Contexts of one length and what follows them.
#[derive(Clone, Debug, Default, PartialEq)]
struct Level {
    /// The contexts, packed 6 bits a token, ascending.
    contexts: Vec<u64>,
    /// `ln` of the share of each context that goes to the next shorter one.
    backoff: Vec<f32>,
    /// The entries of context `i` are `first[i]..first[i + 1]` (one more value than contexts).
    first: Vec<usize>,
    /// The tokens seen after each context, ascending within a context.
    tokens: Vec<u8>,
    /// `ln P(token | context)` of each entry.
    log_p: Vec<f32>,
}

impl Level {
    fn new() -> Self {
        Level {
            first: vec![0],
            ..Level::default()
        }
    }

    /// Adds a context (greater than all before it) with its entries.
    fn push(&mut self, context: u64, backoff: f32, entries: &[(u8, f32)]) {
        self.contexts.push(context);
        self.backoff.push(backoff);
        for &(t, p) in entries {
            self.tokens.push(t);
            self.log_p.push(p);
        }
        self.first.push(self.tokens.len());
    }

    /// The entries of context `i`: tokens and their `ln P`.
    fn entries(&self, i: usize) -> (&[u8], &[f32]) {
        let r = self.first[i]..self.first[i + 1];
        (&self.tokens[r.clone()], &self.log_p[r])
    }
}

/// An interpolated n-gram model with ready probabilities.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KneserNey {
    /// `levels[m]`: contexts of `m` tokens.
    levels: Vec<Level>,
}

/// Packs the tokens into a key, 6 bits each.
fn pack(tokens: &[u8]) -> u64 {
    tokens.iter().fold(0, |k, &t| k << 6 | u64::from(t))
}

/// The key of the last `n` tokens of a packed key.
fn suffix(key: u64, n: usize) -> u64 {
    key & ((1 << (6 * n)) - 1)
}

/// The discounts of counts 1, 2 and more from the counts of counts of a level.
fn discounts(counts: impl Iterator<Item = u32>) -> [f64; 3] {
    let mut n = [0f64; 5];
    for c in counts {
        if let Some(x) = n.get_mut(c as usize) {
            *x += 1.0;
        }
    }
    let y = if n[1] + n[2] > 0.0 {
        n[1] / (n[1] + 2.0 * n[2])
    } else {
        0.5
    };
    let d = |k: usize| k as f64 - (k as f64 + 1.0) * y * n[k + 1] / n[k].max(1.0);
    // a small text has odd counts of counts: every discount stays inside (0, count)
    [
        d(1).clamp(0.1, 0.95),
        d(2).clamp(0.2, 1.8),
        d(3).clamp(0.3, 2.7),
    ]
}

/// `ln` rounded to the steps of the file.
fn to_steps(ln: f32) -> u16 {
    (-ln / STEP).round().clamp(0.0, f32::from(MAX_STEPS)) as u16
}

fn from_steps(steps: u16) -> f32 {
    -(f32::from(steps) * STEP)
}

fn symbol(value: u16) -> char {
    char::from(SYMBOLS[usize::from(value & 63)])
}

fn value_of(symbol: u8) -> Result<u16, LangError> {
    SYMBOLS
        .binary_search(&symbol)
        .map(|v| v as u16)
        .map_err(|_| LangError::Invalid(format!("byte {symbol} is not a symbol of the model")))
}

fn token_of(symbol: u8) -> Result<u8, LangError> {
    let v = value_of(symbol)?;
    if v == 0 || usize::from(v) >= VOCAB {
        return Err(LangError::Invalid(
            "a token id is outside the vocabulary".into(),
        ));
    }
    Ok(v as u8)
}

impl KneserNey {
    /// Estimates a model of `order` from texts that each start after a space. N-grams of `n`
    /// tokens seen fewer than `min_counts[n - 1]` times are dropped (no entry: all are kept);
    /// single tokens are always kept.
    pub(crate) fn estimate(
        texts: &[Vec<u8>],
        order: usize,
        min_counts: &[u32],
    ) -> Result<Self, LangError> {
        if !(1..=MAX_ORDER).contains(&order) {
            return Err(LangError::Invalid(format!(
                "order {order} is not in 1..={MAX_ORDER}"
            )));
        }
        if texts
            .iter()
            .flatten()
            .any(|&t| t == 0 || usize::from(t) >= VOCAB)
        {
            return Err(LangError::Invalid(
                "a token id is outside the vocabulary".into(),
            ));
        }
        // how often every n-gram occurs; the first token of a text has a context of one space
        let mut seen: Vec<BTreeMap<u64, u32>> = vec![BTreeMap::new(); order];
        for text in texts {
            let mut key = u64::from(SPACE);
            for (i, &t) in text.iter().enumerate() {
                key = suffix(key << 6 | u64::from(t), order);
                for (n, level) in (1..=order.min(i + 2)).zip(&mut seen) {
                    let c = level.entry(suffix(key, n)).or_insert(0);
                    *c = c.saturating_add(1);
                }
            }
        }
        let mut model = KneserNey { levels: Vec::new() };
        for n in 1..=order {
            // a lower order counts the kinds of tokens before the n-gram (at least one)
            let counts = match seen.get(n) {
                Some(longer) => {
                    let mut c: BTreeMap<u64, u32> = seen[n - 1].keys().map(|&k| (k, 0)).collect();
                    for &k in longer.keys() {
                        *c.entry(suffix(k, n)).or_insert(0) += 1;
                    }
                    c.values_mut().for_each(|c| *c = (*c).max(1));
                    c
                }
                None => seen[n - 1].clone(),
            };
            let min = if n == 1 {
                0
            } else {
                min_counts.get(n - 1).copied().unwrap_or(0)
            };
            let level = model.level(
                &counts,
                |k| seen[n - 1].get(&k).is_some_and(|&c| c >= min),
                n,
            );
            model.levels.push(level);
        }
        for level in &mut model.levels {
            for v in level.backoff.iter_mut().chain(&mut level.log_p) {
                *v = from_steps(to_steps(*v));
            }
        }
        Ok(model)
    }

    /// The level of n-grams of `n` tokens from their counts; `keep` tells which are stored. The
    /// shorter levels are already in the model.
    fn level(&self, counts: &BTreeMap<u64, u32>, keep: impl Fn(u64) -> bool, n: usize) -> Level {
        let d = discounts(counts.values().copied());
        let discount = |c: u32| {
            if c == 0 {
                0.0
            } else {
                d[(c as usize).min(3) - 1]
            }
        };
        let mut level = Level::new();
        let all: Vec<(u64, u32)> = if n == 1 {
            // every token of the vocabulary, also one that the texts do not hold
            (1..VOCAB as u64)
                .map(|t| (t, counts.get(&t).copied().unwrap_or(0)))
                .collect()
        } else {
            counts.iter().map(|(&k, &c)| (k, c)).collect()
        };
        for group in all.chunk_by(|a, b| a.0 >> 6 == b.0 >> 6) {
            let kept: Vec<(u64, u32)> = group
                .iter()
                .copied()
                .filter(|g| keep(g.0) || n == 1)
                .collect();
            let Some(context) = kept.first().map(|g| g.0 >> 6) else {
                continue;
            };
            let sum: f64 = group.iter().map(|g| f64::from(g.1)).sum::<f64>().max(1.0);
            let stay: f64 = kept.iter().map(|g| f64::from(g.1) - discount(g.1)).sum();
            let share = if stay > 0.0 { 1.0 - stay / sum } else { 1.0 };
            let entries: Vec<(u8, f32)> = kept
                .iter()
                .map(|&(k, c)| {
                    let shorter = if n == 1 {
                        1.0 / (VOCAB - 1) as f64
                    } else {
                        f64::from(self.log_prob_packed(suffix(k >> 6, n - 2), n - 2, k as u8 & 63))
                            .exp()
                    };
                    let p = (f64::from(c) - discount(c)) / sum + share * shorter;
                    (k as u8 & 63, p.ln() as f32)
                })
                .collect();
            level.push(context, share.ln() as f32, &entries);
        }
        level
    }

    /// `ln P(c | the last tokens of the history)`; the history starts with the space before the
    /// transmission.
    pub(crate) fn log_prob(&self, history: &[u8], c: u8) -> f32 {
        let longest = self.levels.len().saturating_sub(1);
        let tail = &history[history.len().saturating_sub(longest)..];
        let mut len = tail.len();
        let mut key = pack(tail);
        if len < longest {
            key |= u64::from(SPACE) << (6 * len);
            len += 1;
        }
        self.log_prob_packed(key, len, c)
    }

    /// `ln P(c | context)` of a packed context of `len` tokens.
    fn log_prob_packed(&self, context: u64, len: usize, c: u8) -> f32 {
        let mut sum = 0.0f32;
        for m in (0..=len).rev() {
            let Some(level) = self.levels.get(m) else {
                continue;
            };
            if let Ok(i) = level.contexts.binary_search(&suffix(context, m)) {
                let (tokens, log_p) = level.entries(i);
                if let Ok(k) = tokens.binary_search(&c) {
                    return sum + log_p[k];
                }
                sum += level.backoff[i];
            }
        }
        // only a token that is not in the vocabulary (the blank) or a damaged file gets here
        sum + from_steps(MAX_STEPS)
    }

    /// The contexts, the shorter ones first and those of a length in ascending order: the length, the packed key, `ln` of the
    /// share of the next shorter context, and the tokens after it with their `ln P`.
    pub(crate) fn contexts(&self) -> impl Iterator<Item = (usize, u64, f32, (&[u8], &[f32]))> + '_ {
        self.levels.iter().enumerate().flat_map(|(m, l)| {
            let contexts = l.contexts.iter().zip(&l.backoff).enumerate();
            contexts.map(move |(i, (&key, &backoff))| (m, key, backoff, l.entries(i)))
        })
    }

    /// Order of the model.
    pub(crate) fn order(&self) -> usize {
        self.levels.len()
    }

    /// Number of stored n-grams over all levels.
    pub(crate) fn n_grams(&self) -> usize {
        self.levels.iter().map(|l| l.tokens.len()).sum()
    }

    /// The levels as the file stores them: context -> the backoff weight (two symbols), then for
    /// every token after it the token (one symbol) and `-ln P` (two symbols).
    pub(crate) fn to_stored(&self) -> Vec<BTreeMap<String, String>> {
        let two = |out: &mut String, ln: f32| {
            let s = to_steps(ln);
            out.extend([symbol(s >> 6), symbol(s)]);
        };
        let level = |(m, l): (usize, &Level)| {
            let text = |(i, &context): (usize, &u64)| {
                let name: String = (0..m)
                    .rev()
                    .map(|k| symbol((context >> (6 * k)) as u16))
                    .collect();
                let mut value = String::new();
                two(&mut value, l.backoff[i]);
                let (tokens, log_p) = l.entries(i);
                for (&t, &p) in tokens.iter().zip(log_p) {
                    value.push(symbol(u16::from(t)));
                    two(&mut value, p);
                }
                (name, value)
            };
            l.contexts.iter().enumerate().map(text).collect()
        };
        self.levels.iter().enumerate().map(level).collect()
    }

    /// Reads what [`KneserNey::to_stored`] wrote.
    pub(crate) fn from_stored(stored: &[BTreeMap<String, String>]) -> Result<Self, LangError> {
        let bad = |what: &str| LangError::Invalid(what.to_string());
        if !(1..=MAX_ORDER).contains(&stored.len()) {
            return Err(bad("wrong number of levels"));
        }
        let two = |b: &[u8]| -> Result<f32, LangError> {
            match b {
                [high, low] => Ok(from_steps(value_of(*high)? << 6 | value_of(*low)?)),
                _ => Err(bad("a context is cut short")),
            }
        };
        let mut levels = Vec::with_capacity(stored.len());
        for (m, contexts) in stored.iter().enumerate() {
            let mut level = Level::new();
            // the names sort like the packed keys, because the symbols ascend
            for (name, value) in contexts {
                if name.len() != m {
                    return Err(bad("a context has the wrong length"));
                }
                let context = name.bytes().map(token_of).collect::<Result<Vec<u8>, _>>()?;
                let (backoff, rest) = value.as_bytes().split_at(value.len().min(2));
                let backoff = two(backoff)?;
                let entries = rest
                    .chunks(3)
                    .map(|e| Ok((token_of(e[0])?, two(&e[1..])?)))
                    .collect::<Result<Vec<(u8, f32)>, LangError>>()?;
                if entries.is_empty() || !entries.is_sorted_by(|a, b| a.0 < b.0) {
                    return Err(bad("the tokens after a context are not in ascending order"));
                }
                level.push(pack(&context), backoff, &entries);
            }
            levels.push(level);
        }
        if levels[0].tokens.len() != VOCAB - 1 {
            return Err(bad("the model does not hold every single token"));
        }
        Ok(KneserNey { levels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn texts(lines: &[&str]) -> Vec<Vec<u8>> {
        lines.iter().map(|l| encode(l).unwrap()).collect()
    }

    fn sample() -> Vec<Vec<u8>> {
        texts(&[
            "CQ CQ DE SP9ABC SP9ABC K",
            "SP9ABC DE DL1XYZ GM UR RST 599 599 = NAME IS HANS",
            "DL1XYZ DE SP9ABC GM HANS TNX FER RPRT = UR RST 579 = NAME JAN",
            "TNX FER QSO 73 73 DE DL1XYZ <SK>",
        ])
    }

    /// `sum over c of P(c | history)`.
    fn mass(m: &KneserNey, history: &[u8]) -> f64 {
        (1..VOCAB as u8)
            .map(|c| f64::from(m.log_prob(history, c)).exp())
            .sum()
    }

    #[test]
    fn probabilities_sum_to_one_with_and_without_dropped_n_grams() {
        for min in [&[][..], &[1, 1, 1, 2, 2], &[9, 9, 9, 9, 9]] {
            let m = KneserNey::estimate(&sample(), 5, min).unwrap();
            for h in [
                "", "D", "DE ", "SP9A", "RST 5", "QQQQ", "TNX FER ", "= NAME",
            ] {
                let s = mass(&m, &encode(h).unwrap());
                // the stored steps of 0.005 leave at most a quarter of a percent per level
                assert!((s - 1.0).abs() < 0.01, "{min:?} {h:?}: {s}");
            }
        }
    }

    #[test]
    fn a_hand_computed_example() {
        // one text "AB", order 2: the pairs [space A], [A B] and the single tokens A, B
        let (a, b) = (encode("A").unwrap()[0], encode("B").unwrap()[0]);
        let m = KneserNey::estimate(&[vec![a, b]], 2, &[]).unwrap();
        // counts of counts are 2, 0, 0, 0, so y = 1 and the discount of a count of one is
        // 1 - 2 * 0 / 2 = 1, held at 0.95; both single tokens have one token before them
        let share = 0.95f64;
        let one = (1.0 - share) / 2.0 + share / 48.0;
        assert!((f64::from(m.log_prob(&[b, b], a)).exp() / one - 1.0).abs() < 0.01);
        let two = (1.0 - share) + share * one;
        assert!((f64::from(m.log_prob(&[a], b)).exp() / two - 1.0).abs() < 0.01);
        // a token that was never seen has a part of the uniform share
        let never = share / 48.0;
        let c = encode("C").unwrap()[0];
        assert!((f64::from(m.log_prob(&[b, b], c)).exp() / never - 1.0).abs() < 0.01);
    }

    #[test]
    fn lower_orders_count_the_kinds_of_tokens_before() {
        // B follows the same token six times, C follows three different ones
        let t = texts(&["AB", "AB", "AB", "AB", "AB", "AB", "DC", "EC", "FC"]);
        let m = KneserNey::estimate(&t, 3, &[]).unwrap();
        let (b, c, z) = (
            encode("B").unwrap()[0],
            encode("C").unwrap()[0],
            encode("Z").unwrap()[0],
        );
        assert!(m.log_prob(&[z, z], c) > m.log_prob(&[z, z], b));
    }

    #[test]
    fn the_history_starts_with_one_space_and_only_its_end_matters() {
        let m = KneserNey::estimate(&sample(), 4, &[]).unwrap();
        let t = encode("TNX").unwrap();
        assert_eq!(
            m.log_prob(&[], t[0]).to_bits(),
            m.log_prob(&[SPACE], t[0]).to_bits()
        );
        let long: Vec<u8> = encode("QQ TNX FE").unwrap();
        let end = &long[long.len() - 3..];
        let r = encode("R").unwrap()[0];
        assert_eq!(m.log_prob(&long, r).to_bits(), m.log_prob(end, r).to_bits());
        assert!(m.log_prob(&long, r) > -1.0, "FER was seen");
    }

    #[test]
    fn dropped_n_grams_are_not_stored() {
        let all = KneserNey::estimate(&sample(), 5, &[]).unwrap();
        let few = KneserNey::estimate(&sample(), 5, &[0, 0, 0, 2, 2]).unwrap();
        assert!(few.n_grams() < all.n_grams());
        assert_eq!(few.levels[..3], all.levels[..3]);
        assert_eq!((all.order(), few.order()), (5, 5));
    }

    #[test]
    fn stored_levels_read_back_the_same() {
        let m = KneserNey::estimate(&sample(), 5, &[0, 0, 0, 2, 2]).unwrap();
        let stored = m.to_stored();
        assert_eq!(KneserNey::from_stored(&stored).unwrap(), m);
        assert!(stored
            .iter()
            .enumerate()
            .all(|(m, l)| l.keys().all(|k| k.len() == m)));
    }

    #[test]
    fn damaged_levels_are_errors() {
        let good = KneserNey::estimate(&sample(), 3, &[]).unwrap().to_stored();
        let with = |level: usize, name: &str, value: &str| {
            let mut s = good.clone();
            s[level].insert(name.to_string(), value.to_string());
            KneserNey::from_stored(&s)
        };
        let a = symbol(2).to_string();
        assert!(with(1, &a, "..1..").is_ok());
        for (name, value) in [
            ("", "..1.."),       // the wrong length
            ("~", "..1.."),      // not a symbol
            (".", "..1.."),      // the blank
            ("z", "..1.."),      // no such token
            (&a, ""),            // no weight
            (&a, ".."),          // nothing after it
            (&a, "..1."),        // cut short
            (&a, "..1..1.."),    // a token twice
            (&a, "..2..1.."),    // not in ascending order
            (&a, "..z.."),       // no such token
            (&a, "..1.\u{17c}"), // not ASCII
        ] {
            assert!(with(1, name, value).is_err(), "{name:?}: {value:?}");
        }
        assert!(with(0, "", "..1..").is_err(), "single tokens are missing");
        assert!(KneserNey::from_stored(&[]).is_err());
        assert!(KneserNey::from_stored(&vec![BTreeMap::new(); 9]).is_err());
    }

    #[test]
    fn unusable_arguments_are_errors() {
        assert!(KneserNey::estimate(&sample(), 0, &[]).is_err());
        assert!(KneserNey::estimate(&sample(), MAX_ORDER + 1, &[]).is_err());
        assert!(KneserNey::estimate(&[vec![0]], 2, &[]).is_err());
        assert!(KneserNey::estimate(&[vec![VOCAB as u8]], 2, &[]).is_err());
        // no text at all: every token is as likely as any other
        let m = KneserNey::estimate(&[], 3, &[]).unwrap();
        assert!((f64::from(m.log_prob(&[5, 6], 7)).exp() * 48.0 - 1.0).abs() < 0.01);
    }
}
