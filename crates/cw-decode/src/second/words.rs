//! A list of ordinary words as a tree, with the chance of each (SPEC §35, "Lista zwykłych słów").

use super::calls::{CallTree, Chances, OUT};
use cw_core::token::SPACE;
use cw_lang::CharTable;
use std::sync::Arc;

/// A list of ordinary words with the chance of each.
#[derive(Clone, Debug, Default)]
pub struct WordTree {
    tree: Arc<CallTree>,
    chances: Chances,
}

impl WordTree {
    /// The tree of a list of words; one with a sign that has no Morse code is left out. The chance of a word goes with the power `power`
    /// of the probability that the character model `table` gives it at the start of a text: 0 = every word is equally likely, 1 = the
    /// list only says which words there are.
    pub fn new<'a>(
        words: impl IntoIterator<Item = &'a str>,
        table: &CharTable,
        power: f64,
    ) -> WordTree {
        let tree = CallTree::bare(words);
        let chances = tree.by_model(table, power);
        let tree = Arc::new(tree);
        WordTree { tree, chances }
    }

    /// The same words with their chances in another character model.
    pub(super) fn in_model(&self, table: &CharTable, power: f64) -> WordTree {
        WordTree {
            tree: Arc::clone(&self.tree),
            chances: self.tree.by_model(table, power),
        }
    }

    /// Number of words.
    pub fn len(&self) -> usize {
        self.tree.len()
    }

    /// Whether there is no word.
    pub fn is_empty(&self) -> bool {
        self.tree.is_empty()
    }

    /// Whether the list has the word (tokens).
    pub(super) fn contains(&self, word: &[u8]) -> bool {
        self.tree.contains(word)
    }

    /// Whether a word of the list begins with these tokens, or is them.
    pub(super) fn has_start(&self, word: &[u8]) -> bool {
        self.tree.has_start(word)
    }

    /// The node after one more token (that of the start of a word after a space) and the chance of it; [`OUT`] and 0 without one.
    #[inline]
    pub(super) fn next(&self, k: u32, token: u8) -> (u32, f32) {
        if token == SPACE {
            return (0, self.chances.ends(k));
        }
        match self.tree.step(k, token) {
            OUT => (OUT, 0.0),
            to => (to, self.chances.step(to)),
        }
    }

    /// `ln P` of a word (tokens) of the list with the end after it, minus infinity for another one.
    pub(super) fn ln_p(&self, word: &[u8]) -> f32 {
        if self.is_empty() {
            return f32::NEG_INFINITY;
        }
        let (mut sum, mut k) = (0.0, 0);
        for &t in word.iter().chain(&[SPACE]) {
            let (to, chance) = self.next(k, t);
            if to == OUT {
                return f32::NEG_INFINITY;
            }
            (sum, k) = (sum + chance.ln(), to);
        }
        sum
    }
}

#[cfg(test)]
mod tests {
    use super::super::code;
    use super::*;
    use cw_core::token::encode;
    use cw_lang::NgramModel;

    fn word(s: &str) -> Vec<u8> {
        code::tokens(s).unwrap()
    }

    #[test]
    fn a_word_is_as_likely_as_the_power_of_its_probability_in_the_model() {
        let mut model = NgramModel::new();
        for text in ["THE RIG", "THE ANT", "THE RIG"] {
            model.train(&encode(text).unwrap());
        }
        let table = CharTable::witten_bell(&model, 0.2).unwrap();
        // what the model says about a word at the start of a text
        let own = |w: &str| {
            let step = |(sum, h), &t: &u8| (sum + table.ln_p(h, t), table.then(h, t));
            let (sum, h) = word(w).iter().fold((0.0, table.start()), step);
            sum + table.ln_p(h, SPACE)
        };
        let words = ["THE", "RIG", "THEN", "ZEBRA"];
        for power in [0.0, 0.5, 1.0] {
            let t = WordTree::new(words.into_iter().chain(["THE", "#"]), &table, power);
            assert!(t.len() == 4 && !t.is_empty());
            let sum: f32 = words.iter().map(|w| t.ln_p(&word(w)).exp()).sum();
            assert!((sum - 1.0).abs() < 1e-4, "{power}: {sum}");
            for w in &words[1..] {
                let got = t.ln_p(&word(w)) - t.ln_p(&word("THE"));
                let want = power as f32 * (own(w) - own("THE"));
                assert!((got - want).abs() < 1e-3, "{power} {w}: {got} {want}");
            }
            for other in ["TH", "RIGS", "A"] {
                assert_eq!(t.ln_p(&word(other)), f32::NEG_INFINITY, "{other}");
                assert!(!t.contains(&word(other)) && t.contains(&word("RIG")));
            }
        }
        let none = WordTree::new([], &table, 0.5);
        assert!(none.is_empty());
        assert_eq!(none.len(), 0);
        assert_eq!(none.ln_p(&word("THE")), f32::NEG_INFINITY);
        assert!(!none.contains(&word("THE")));
    }
}
