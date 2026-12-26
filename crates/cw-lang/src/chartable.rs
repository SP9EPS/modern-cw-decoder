//! `ln P(token | the text before it)` as a table, for a decoder that asks for it millions of times (SPEC §35).

use crate::contexts::Contexts;
use crate::error::LangError;
use crate::ngram::NgramModel;
use cw_core::consts::VOCAB;
use cw_core::token::SPACE;
use std::collections::BTreeMap;

/// Values in a row: a token has six bits here, so every six bits are a place in it.
const WIDTH: usize = 64;
/// Number of histories of the count model: three tokens of six bits.
const HISTORIES: usize = 1 << 18;
/// The last token of a text (`<ERR>` comes after it and is in no text).
const LAST: usize = 47;
/// Share of the unigram in every probability of the count model.
const UNIGRAM: f64 = 0.02;
/// The least probability.
const LEAST: f64 = 1e-9;

/// Probabilities of all tokens after one history.
type Row = [f64; VOCAB];

/// The end of a text, as much of it as a [`CharTable`] looks at: two texts with the same one have the same future. Only the table that made
/// it knows what it means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct History(u32);

impl History {
    /// The newest token.
    #[inline]
    pub fn last(self) -> u8 {
        (self.0 & 63) as u8
    }
}

/// `ln P(token | history)` for every history: from a count model ([`CharTable::witten_bell`]) or from a smoothed one
/// ([`CharTable::smoothed`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CharTable {
    model: Model,
}

#[derive(Clone, Debug, PartialEq)]
enum Model {
    Rows(Rows),
    Smoothed(Smoothed),
}

/// The probabilities of a count model. Histories, the last three tokens, with the same probabilities share a row, so the table takes a
/// few MB.
#[derive(Clone, Debug, PartialEq)]
struct Rows {
    /// The row of every history.
    row: Vec<u32>,
    ln_p: Vec<f32>,
}

/// The probabilities of a smoothed model; the history is the longest end of the text that it knows.
#[derive(Clone, Debug, PartialEq)]
struct Smoothed {
    contexts: Contexts,
    /// The share of the model, and what every token gets besides.
    share: f32,
    every: Vec<f32>,
}

impl Rows {
    fn new() -> Rows {
        Rows {
            row: vec![0; HISTORIES],
            ln_p: Vec::new(),
        }
    }

    /// Adds a row.
    fn push(&mut self, p: impl Fn(usize) -> f64) {
        self.ln_p.extend((0..WIDTH).map(|c| {
            let p = if c < VOCAB { p(c) } else { 0.0 };
            p.max(LEAST).ln() as f32
        }));
    }

    #[inline]
    fn ln_p(&self, history: u32, token: u8) -> f32 {
        self.ln_p[self.row[history as usize] as usize * WIDTH + usize::from(token & 63)]
    }
}

impl Smoothed {
    /// The probability of a token to which the model gives `own`.
    #[inline]
    fn mixed(&self, own: f32, token: u8) -> f32 {
        (self.share * own + self.every[usize::from(token & 63)]).max(LEAST as f32)
    }
}

/// Whether `mix` is a share.
fn check_mix(mix: f64) -> Result<(), LangError> {
    match (0.0..=1.0).contains(&mix) {
        true => Ok(()),
        false => Err(LangError::Invalid(format!("share {mix} is not in 0..=1"))),
    }
}

impl CharTable {
    /// The table of a count model with Witten-Bell smoothing: `P_n = (count + t P_(n-1)) / (sum + t)` with `t` = the number of
    /// different tokens seen after the history. The share `mix` (0 to 1) of every probability is that of
    /// [`CharTable::every_letter`], for text that is not like that of the model.
    pub fn witten_bell(model: &NgramModel, mix: f64) -> Result<CharTable, LangError> {
        check_mix(mix)?;
        if !model.has_counts() {
            return Err(LangError::Invalid(
                "a model of counts is needed (file version 1)".into(),
            ));
        }
        let mut p1 = [0.0; VOCAB];
        for p in &mut p1[usize::from(SPACE)..=LAST] {
            *p = 0.5;
        }
        for (token, count) in model.counted(1) {
            if let Some(p) = p1.get_mut(token as usize).filter(|p| **p > 0.0) {
                *p += f64::from(count);
            }
        }
        let total: f64 = p1.iter().sum();
        for p in &mut p1 {
            *p /= total;
        }
        let one = longer(model, 2, |_| p1);
        let two = longer(model, 3, |h| *one.get(&(h & 0xff)).unwrap_or(&p1));
        let three = longer(model, 4, |h| {
            *two.get(&(h & 0xffff))
                .or_else(|| one.get(&(h & 0xff)))
                .unwrap_or(&p1)
        });

        let every = every_letter();
        let mut table = Rows::new();
        let mut add = |p: &Row| -> u32 {
            let row = (table.ln_p.len() / WIDTH) as u32;
            table.push(|c| {
                let own = (1.0 - UNIGRAM) * p[c] + UNIGRAM * p1[c];
                (1.0 - mix) * own + mix * every[c]
            });
            row
        };
        add(&p1);
        let (one, two, three) = [one, two, three]
            .map(|m| m.iter().map(|(&h, p)| (h, add(p))).collect::<Vec<_>>())
            .into();
        // the shorter history first, then the longer ones that are known
        let six = |h: u32| ((h >> 16 & 63) << 12 | (h >> 8 & 63) << 6 | h & 63) as usize;
        for (known, step) in [(one, 1 << 6), (two, 1 << 12), (three, HISTORIES)] {
            for (h, row) in known {
                for i in (six(h)..HISTORIES).step_by(step) {
                    table.row[i] = row;
                }
            }
        }
        Ok(CharTable {
            model: Model::Rows(table),
        })
    }

    /// The table of a smoothed model (file version 2): `(1 - mix) P + mix E` with its `P(token | the longest history that it knows)` and
    /// `E` of [`CharTable::every_letter`].
    pub fn smoothed(model: &NgramModel, mix: f64) -> Result<CharTable, LangError> {
        check_mix(mix)?;
        let contexts = model.contexts().ok_or_else(|| {
            LangError::Invalid("a model of probabilities is needed (file version 2)".into())
        })??;
        let mut every = vec![0.0; WIDTH];
        for (x, p) in every.iter_mut().zip(every_letter()) {
            *x = (mix * p) as f32;
        }
        Ok(CharTable {
            model: Model::Smoothed(Smoothed {
                contexts,
                share: (1.0 - mix) as f32,
                every,
            }),
        })
    }

    /// The table of a model of either kind.
    pub fn new(model: &NgramModel, mix: f64) -> Result<CharTable, LangError> {
        if model.has_counts() {
            CharTable::witten_bell(model, mix)
        } else {
            CharTable::smoothed(model, mix)
        }
    }

    /// Every letter equally likely after every history: a space 0.2, letters and digits 0.776 together, the other signs of a
    /// text 0.024.
    pub fn every_letter() -> CharTable {
        let mut table = Rows::new();
        let every = every_letter();
        table.push(|c| every[c]);
        CharTable {
            model: Model::Rows(table),
        }
    }

    /// The history at the start of a transmission: after spaces.
    pub fn start(&self) -> History {
        const S: u32 = SPACE as u32;
        match &self.model {
            Model::Rows(_) => History(S << 12 | S << 6 | S),
            Model::Smoothed(m) => History(m.contexts.start() << 6 | S),
        }
    }

    /// The history after one more token.
    #[inline]
    pub fn then(&self, history: History, token: u8) -> History {
        let last = u32::from(token & 63);
        match &self.model {
            Model::Rows(_) => History((history.0 << 6 | last) & (HISTORIES as u32 - 1)),
            Model::Smoothed(m) => History(m.contexts.then(history.0 >> 6, token) << 6 | last),
        }
    }

    /// `ln P(token | history)`; tokens that are in no text have the least probability.
    #[inline]
    pub fn ln_p(&self, history: History, token: u8) -> f32 {
        match &self.model {
            Model::Rows(m) => m.ln_p(history.0, token),
            Model::Smoothed(m) => m.mixed(m.contexts.p(history.0 >> 6, token), token).ln(),
        }
    }

    /// `P(token | history)` and the history after the token.
    #[inline]
    pub fn step(&self, history: History, token: u8) -> (f32, History) {
        match &self.model {
            Model::Rows(m) => (m.ln_p(history.0, token).exp(), self.then(history, token)),
            Model::Smoothed(m) => {
                let (own, state) = m.contexts.step(history.0 >> 6, token);
                let last = u32::from(token & 63);
                (m.mixed(own, token), History(state << 6 | last))
            }
        }
    }
}

/// The distribution of [`CharTable::every_letter`].
fn every_letter() -> Row {
    let mut p = [0.0; VOCAB];
    for (c, p) in p.iter_mut().enumerate() {
        *p = match c {
            1 => 0.2,
            2..=37 => 0.8 * 0.97 / 36.0,
            38..=LAST => 0.8 * 0.03 / 10.0,
            _ => 0.0,
        };
    }
    p
}

/// The smoothed probabilities after every history of `n - 1` tokens (packed, eight bits each) that the model knows, from its
/// n-grams of `n` tokens and the probabilities `shorter` for a history without its oldest token.
fn longer(model: &NgramModel, n: usize, shorter: impl Fn(u32) -> Row) -> BTreeMap<u32, Row> {
    let mut rows: BTreeMap<u32, Row> = BTreeMap::new();
    for (gram, count) in model.counted(n) {
        let row = rows.entry(gram >> 8).or_insert([0.0; VOCAB]);
        if let Some(c) = row.get_mut((gram & 0xff) as usize) {
            *c = f64::from(count);
        }
    }
    for (&history, row) in &mut rows {
        let sum: f64 = row.iter().sum();
        let kinds = row.iter().filter(|c| **c > 0.0).count().max(1) as f64;
        for (p, low) in row.iter_mut().zip(shorter(history)) {
            *p = (*p + kinds * low) / (sum + kinds);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn history(t: &CharTable, text: &str) -> History {
        encode(text)
            .unwrap()
            .iter()
            .fold(t.start(), |h, &c| t.then(h, c))
    }

    fn token(sign: &str) -> u8 {
        encode(sign).unwrap()[0]
    }

    fn model() -> NgramModel {
        let mut m = NgramModel::new();
        for text in ["CQ TEST SP5ABC", "CQ CQ DE SP5ABC", "TU 73"] {
            m.train(&encode(text).unwrap());
        }
        m
    }

    #[test]
    fn a_table_is_made_of_a_model_of_either_kind() {
        let counts = model();
        let texts = ["CQ TEST SP5ABC", "TEST CQ"].map(|t| encode(t).unwrap());
        let smooth = NgramModel::kneser_ney(&texts, 3, &[]).unwrap();
        assert_eq!(
            CharTable::new(&counts, 0.2).unwrap(),
            CharTable::witten_bell(&counts, 0.2).unwrap()
        );
        // the share of every letter is taken from the smoothed model as well
        let [own, mixed] = [0.0, 0.3].map(|mix| CharTable::new(&smooth, mix).unwrap());
        let every = CharTable::every_letter();
        for text in ["", "C", "TEST S", "QQ"] {
            let p = |t: &CharTable, c| f64::from(t.ln_p(history(t, text), c)).exp();
            for c in 1..=47 {
                let want = 0.7 * p(&own, c) + 0.3 * p(&every, c);
                assert!((p(&mixed, c) - want).abs() < 1e-6, "{text} {c}");
            }
        }
        assert!(CharTable::smoothed(&counts, 0.2).is_err());
        assert!(CharTable::new(&smooth, 1.1).is_err());
    }

    #[test]
    fn a_history_keeps_the_last_three_tokens() {
        let t = CharTable::witten_bell(&model(), 0.2).unwrap();
        let h = history(&t, "ABCD");
        assert_eq!(h, history(&t, "XBCD"));
        assert_eq!(h.last(), token("D"));
        assert_ne!(h, history(&t, "ACBD"));
        let spaces = [SPACE; 3]
            .iter()
            .fold(history(&t, "A"), |h, &c| t.then(h, c));
        assert_eq!(t.start(), spaces);
    }

    #[test]
    fn the_probabilities_after_every_history_sum_to_one() {
        for t in [
            CharTable::witten_bell(&model(), 0.2).unwrap(),
            CharTable::every_letter(),
        ] {
            for h in ["", "C", "CQ", "TEST SP5", "ZZZ", "QQ", "<SK>"] {
                let sum: f64 = (1..=47)
                    .map(|c| f64::from(t.ln_p(history(&t, h), c)).exp())
                    .sum();
                assert!((sum - 1.0).abs() < 1e-5, "{h}: {sum}");
                let h = history(&t, h);
                assert!(t.ln_p(h, 0) < -20.0 && t.ln_p(h, 48) < -20.0);
            }
        }
    }

    #[test]
    fn the_smoothing_is_that_of_witten_and_bell() {
        // two texts "AB", one "AC": after a space, a space and "A" come B, B, C
        let mut m = NgramModel::new();
        for text in ["AB", "AB", "AC"] {
            m.train(&encode(text).unwrap());
        }
        let t = CharTable::witten_bell(&m, 0.0).unwrap();
        // the unigram: A 3, B 2, C 1 and half a count for each of the 47 tokens
        let p1 = |n: f64| (n + 0.5) / (6.0 + 23.5);
        // every longer history has seen the same three tokens of two kinds
        let step = |n: f64, low: f64| (n + 2.0 * low) / 5.0;
        let b = step(2.0, step(2.0, step(2.0, p1(2.0))));
        let want = 0.98 * b + 0.02 * p1(2.0);
        let got = f64::from(t.ln_p(history(&t, "A"), token("B"))).exp();
        assert!((got - want).abs() < 1e-6, "{got} {want}");
        // a history that the model does not know has the probabilities of the known end of it
        assert_eq!(
            t.ln_p(history(&t, "XYA"), token("B")),
            t.ln_p(history(&t, "ZA"), token("B"))
        );
        assert!((f64::from(t.ln_p(history(&t, "Q"), token("A"))).exp() - p1(3.0)).abs() < 1e-6);
    }

    #[test]
    fn the_share_of_every_letter_lifts_what_the_model_does_not_know() {
        let (own, half) = (
            CharTable::witten_bell(&model(), 0.0).unwrap(),
            CharTable::witten_bell(&model(), 0.5).unwrap(),
        );
        let (h, rare, usual) = (history(&own, "SP5"), token("Q"), token("A"));
        assert!(half.ln_p(h, rare) > own.ln_p(h, rare));
        assert!(half.ln_p(h, usual) < own.ln_p(h, usual));
        assert!(own.ln_p(h, usual) > own.ln_p(h, rare) + 1.0);
    }

    #[test]
    fn a_model_without_counts_and_a_wrong_share_are_errors() {
        let smoothed = NgramModel::kneser_ney(&[encode("CQ TEST").unwrap()], 3, &[]).unwrap();
        assert!(CharTable::witten_bell(&smoothed, 0.2).is_err());
        for mix in [-0.1, 1.1, f64::NAN] {
            assert!(CharTable::witten_bell(&model(), mix).is_err(), "{mix}");
        }
        // an empty model knows nothing: every token of a text is as likely as any other
        let t = CharTable::witten_bell(&NgramModel::new(), 0.0).unwrap();
        assert_eq!(t.ln_p(t.start(), 1), t.ln_p(history(&t, "AB"), 47));
    }
}
