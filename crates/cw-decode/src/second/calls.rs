//! A list of callsigns as a tree.

use super::code;
use cw_core::token::SPACE;
use cw_lang::CharTable;
use std::collections::VecDeque;
use std::sync::Arc;

/// Not in the list.
pub(super) const OUT: u32 = u32::MAX;

/// A callsign with fewer signs is not put together from words: chance makes such ones.
pub(super) const LEAST_CUT: usize = 5;

/// A callsign that is on no list has at most so many signs (T67.65); an order of a reading carries no longer one.
pub(super) const OWN_SIGNS: usize = 14;

/// The tokens of the digits.
pub(super) const DIGITS: std::ops::Range<u8> = 28..38;

/// A list of callsigns as a tree of tokens (SPEC §35).
#[derive(Clone, Debug, Default)]
pub struct CallTree {
    /// First child, number of children, whether a callsign ends here.
    node: Vec<(u32, u32, bool)>,
    /// The token of a node.
    token: Vec<u8>,
    /// The node before (always a smaller number).
    up: Vec<u32>,
    /// The chances of the list itself: every callsign equally likely, or as its weight says.
    equal: Chances,
    /// What the callsign that ends at a node weighs, 1 on the average; empty = each of them 1.
    weight: Vec<f64>,
    /// Which nodes are, or lead to, callsigns that are heard in the year of the list ([`CallTree::with_active`]); empty = nobody knows.
    active: Vec<Active>,
    len: usize,
}

/// What a node is for the callsigns that are heard in the year of the list.
#[derive(Clone, Copy, Debug, Default)]
struct Active {
    /// One of them ends here.
    is_one: bool,
    /// One of them that has enough signs goes on from here.
    leads: bool,
}

/// The chances of the steps through a [`CallTree`].
#[derive(Clone, Debug, Default)]
pub struct Chances {
    /// The chance of a node after the one before it, and that the word ends there.
    node: Vec<(f32, f32)>,
    /// What they were made of ([`CallTree::chances`]).
    more: Vec<(u32, f64)>,
    /// When there are callsigns beside the list ([`Beside::chances`]): the tree with them, to which the chances belong, and how much more than one each of
    /// them counts.
    beside: Option<(Arc<Beside>, Vec<f64>)>,
}

impl Chances {
    /// The chance of a node after the one before it.
    #[inline]
    pub(super) fn step(&self, to: u32) -> f32 {
        self.node[to as usize].0
    }

    /// The chance that a word ends at a node.
    #[inline]
    pub(super) fn ends(&self, k: u32) -> f32 {
        self.node[k as usize].1
    }

    /// The callsigns of the list that count as more than one (their nodes in the list), as [`CallTree::chances`] or [`Beside::chances`] got them.
    pub(super) fn more(&self) -> &[(u32, f64)] {
        &self.more
    }

    /// The callsigns beside the list and how much more than one each of them counts.
    pub(super) fn beside(&self) -> Option<(&Beside, &[f64])> {
        self.beside.as_ref().map(|(b, each)| (&**b, &each[..]))
    }

    /// The tree to which they belong: `list` without callsigns beside it.
    pub(super) fn tree<'a>(&'a self, list: &'a CallTree) -> &'a CallTree {
        self.beside.as_ref().map_or(list, |(b, _)| &b.tree)
    }
}

/// The list of callsigns with callsigns beside it (T67.65): a tree of its own for the readings of a conversation that has given callsigns of no list.
#[derive(Debug)]
pub(super) struct Beside {
    /// The callsigns beside the list (tokens), sorted, each once.
    calls: Vec<Vec<u8>>,
    /// The list and these. Which callsigns are on the air these weeks it does not know.
    tree: CallTree,
}

impl Beside {
    /// The list with `calls` (tokens) beside it. Each of them weighs as the mean of the list; one that the list has stays as it is there.
    pub(super) fn of(list: &CallTree, calls: &[Vec<u8>]) -> Beside {
        let mut calls = calls.to_vec();
        calls.sort();
        calls.dedup();
        // the words of the list come out of its tree in order, one after the other in `signs`
        let (mut signs, mut ends) = (Vec::new(), Vec::new());
        let mut path = Vec::new();
        let mut stack: Vec<(u32, usize)> =
            Vec::from_iter((!list.node.is_empty()).then_some((0, 0)));
        while let Some((k, depth)) = stack.pop() {
            let (first, n, is_end) = list.node[k as usize];
            if depth > 0 {
                path.truncate(depth - 1);
                path.push(list.token[k as usize]);
            }
            if is_end {
                signs.extend_from_slice(&path);
                ends.push(signs.len());
            }
            stack.extend((first..first + n).rev().map(|c| (c, depth + 1)));
        }
        let starts = std::iter::once(&0).chain(&ends);
        let mut words: Vec<&[u8]> = starts.zip(&ends).map(|(a, b)| &signs[*a..*b]).collect();
        for call in &calls {
            if let Err(at) = words.binary_search(&&call[..]) {
                words.insert(at, call);
            }
        }
        let mut tree = CallTree::of(&words);
        if !list.weight.is_empty() {
            // both trees are walked at once
            let mut weight = vec![0.0; tree.node.len()];
            let mut here = vec![OUT; tree.node.len()];
            for k in 0..tree.node.len() {
                here[k] = match k {
                    0 => 0,
                    _ => match here[tree.up[k] as usize] {
                        OUT => OUT,
                        before => list.step(before, tree.token[k]),
                    },
                };
                if tree.node[k].2 {
                    let is_listed = here[k] != OUT && list.node[here[k] as usize].2;
                    weight[k] = match is_listed {
                        true => list.weight[here[k] as usize],
                        false => 1.0,
                    };
                }
            }
            tree.weight = weight;
        }
        Beside { calls, tree }
    }

    /// The callsigns beside the list, sorted.
    pub(super) fn calls(&self) -> &[Vec<u8>] {
        &self.calls
    }

    /// The chances when callsigns count as more than one: `more` = those of `list`, the one that this was made of, as for [`CallTree::chances`];
    /// `each` = how much more than one each of the callsigns beside it counts, in the order of [`Beside::calls`].
    pub(super) fn chances(
        self: &Arc<Beside>,
        list: &CallTree,
        more: impl IntoIterator<Item = (u32, f64)>,
        each: Vec<f64>,
    ) -> Chances {
        let more: Vec<(u32, f64)> = more.into_iter().collect();
        let listed = more.iter().filter_map(|(k, x)| {
            ((*k as usize) < list.node.len()).then_some(())?;
            Some((self.tree.node_of(&list.word_of(*k))?, *x))
        });
        let beside = (self.calls.iter().zip(&each))
            .filter_map(|(word, x)| Some((self.tree.node_of(word)?, *x)));
        let chances = self.tree.chances(listed.chain(beside));
        Chances {
            more,
            beside: Some((Arc::clone(self), each)),
            ..chances
        }
    }
}

/// Whether a word (tokens) has the form of a callsign (T67.65): one part with a prefix of one or two signs with a letter, one to three digits and one to four
/// letters, and at most two more parts of one to four signs, divided by strokes; at most [`OWN_SIGNS`] in all, and no report in it.
pub(super) fn has_form(word: &[u8]) -> bool {
    let text = cw_core::token::decode(word);
    if word.len() > OWN_SIGNS || text.contains("5NN") || text.contains("599") {
        return false;
    }
    let is_base = |s: &str| {
        let b = s.as_bytes();
        let Some(last) = b.iter().rposition(u8::is_ascii_digit) else {
            return false;
        };
        let tail = &b[last + 1..];
        let first = match b.iter().skip(1).position(u8::is_ascii_digit) {
            Some(i) => i + 1,
            None => return false,
        };
        let (prefix, digits) = (&b[..first], &b[first..=last]);
        (1..=4).contains(&tail.len())
            && tail.iter().all(u8::is_ascii_uppercase)
            && (1..=3).contains(&digits.len())
            && digits.iter().all(u8::is_ascii_digit)
            && prefix.len() <= 2
            && prefix.iter().any(u8::is_ascii_uppercase)
            && prefix.iter().all(u8::is_ascii_alphanumeric)
    };
    let parts: Vec<&str> = text.split('/').collect();
    let n = parts.iter().filter(|p| is_base(p)).count();
    n == 1
        && parts.len() <= 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && (is_base(p) || p.len() <= 4))
}

impl CallTree {
    /// The tree of a list of callsigns; one with a sign that has no Morse code is left out.
    pub fn new<'a>(calls: impl IntoIterator<Item = &'a str>) -> CallTree {
        let mut tree = CallTree::bare(calls);
        tree.equal = tree.chances([]);
        tree
    }

    /// The tree of callsigns with weights: the chance of each is its weight / the sum of all (T67.68). A weight of 0 counts as 1.
    pub fn with_weights<'a>(calls: impl IntoIterator<Item = (&'a str, u32)>) -> CallTree {
        let calls: Vec<(&str, u32)> = calls.into_iter().collect();
        let mut tree = CallTree::bare(calls.iter().map(|c| c.0));
        let mut weight = vec![0.0; tree.node.len()];
        for (call, w) in calls {
            if let Some(k) = code::tokens(call).and_then(|t| tree.node_of(&t)) {
                weight[k as usize] = f64::from(w.max(1));
            }
        }
        // a mean of 1 keeps the meaning of what is added for a callsign that was heard
        let mean = weight.iter().sum::<f64>() / tree.len.max(1) as f64;
        weight.iter_mut().for_each(|w| *w /= mean);
        tree.weight = weight;
        tree.equal = tree.chances([]);
        tree
    }

    /// The tree with a mark on the callsigns that are heard in the year of the list ([`cw_lang::CallBook::active`]); the chances stay. Those that are not in it are left out.
    pub fn with_active<'a>(mut self, calls: impl IntoIterator<Item = &'a str>) -> CallTree {
        self.active = vec![Active::default(); self.node.len()];
        for word in calls.into_iter().filter_map(code::tokens) {
            let Some(node) = self.node_of(&word) else {
                continue;
            };
            self.active[node as usize].is_one = true;
            let mut k = node;
            while k != 0 && word.len() >= LEAST_CUT {
                k = self.up[k as usize];
                self.active[k as usize].leads = true;
            }
        }
        self
    }

    /// Whether the callsign (as tokens) is heard in the year of the list.
    pub(super) fn is_active(&self, word: &[u8]) -> bool {
        let node = self.node_of(word).and_then(|k| self.active.get(k as usize));
        node.is_some_and(|a| a.is_one)
    }

    /// Whether a callsign that is heard in the year of the list, with [`LEAST_CUT`] signs or more, begins with the word (as tokens) and is longer.
    pub(super) fn leads_to_active(&self, word: &[u8]) -> bool {
        let step = |k: u32, t: &u8| Some(self.step(k, *t)).filter(|k| *k != OUT);
        let node = (!self.active.is_empty() && !self.is_empty())
            .then(|| word.iter().try_fold(0, step))
            .flatten();
        node.is_some_and(|k| self.active[k as usize].leads)
    }

    /// The same without the chances when all are equally likely, for a list of other words.
    pub(super) fn bare<'a>(calls: impl IntoIterator<Item = &'a str>) -> CallTree {
        let mut words: Vec<Vec<u8>> = calls.into_iter().filter_map(code::tokens).collect();
        words.sort();
        words.dedup();
        CallTree::of(&words)
    }

    /// The same for words as tokens, sorted, each once.
    fn of<W: AsRef<[u8]>>(words: &[W]) -> CallTree {
        let mut tree = CallTree {
            len: words.len(),
            ..CallTree::default()
        };
        if words.is_empty() {
            return tree;
        }
        tree.push(0, 0);
        // a node, its words and the length of their common start
        let mut queue = VecDeque::from([(0usize, 0..words.len(), 0usize)]);
        while let Some((k, range, depth)) = queue.pop_front() {
            let ends = words[range.start].as_ref().len() == depth;
            let first = tree.node.len() as u32;
            let mut i = range.start + usize::from(ends);
            while i < range.end {
                let token = words[i].as_ref()[depth];
                let next = i + words[i..range.end].partition_point(|w| w.as_ref()[depth] <= token);
                queue.push_back((tree.node.len(), i..next, depth + 1));
                tree.push(k as u32, token);
                i = next;
            }
            tree.node[k] = (first, tree.node.len() as u32 - first, ends);
        }
        tree
    }

    fn push(&mut self, up: u32, token: u8) {
        self.node.push((0, 0, false));
        self.token.push(token);
        self.up.push(up);
    }

    /// The tokens of all nodes and the weights: they tell one list from another.
    pub(super) fn bytes(&self) -> impl Iterator<Item = u8> + '_ {
        let weights = self.weight.iter().flat_map(|w| w.to_le_bytes());
        self.token.iter().copied().chain(weights)
    }

    /// The chances of the list itself, when no callsign counts as more: all equally likely, or as their weights say.
    pub(super) fn equal(&self) -> &Chances {
        &self.equal
    }

    /// The chances when some callsigns count as more than one: the node of a callsign and how many more.
    pub(super) fn chances(&self, more: impl IntoIterator<Item = (u32, f64)>) -> Chances {
        let mut ends: Vec<f64> = match self.weight.is_empty() {
            true => self.node.iter().map(|n| f64::from(u8::from(n.2))).collect(),
            false => self.weight.clone(),
        };
        let more: Vec<(u32, f64)> = more.into_iter().collect();
        for (k, x) in &more {
            if let Some(e) = ends.get_mut(*k as usize) {
                *e += x;
            }
        }
        Chances {
            more,
            ..self.weighted(&ends)
        }
    }

    /// The chances when a word is as likely as the power `power` of the probability that the character model gives it at the start of a text.
    pub(super) fn by_model(&self, table: &CharTable, power: f64) -> Chances {
        let mut texts = Vec::with_capacity(self.node.len());
        let mut ends = Vec::with_capacity(self.node.len());
        for (k, (&token, &up)) in self.token.iter().zip(&self.up).enumerate() {
            // a node comes after the one before it
            let (ln_p, history) = match k {
                0 => (0.0, table.start()),
                _ => {
                    let (ln_p, history) = texts[up as usize];
                    let (p, history) = table.step(history, token);
                    (ln_p + f64::from(p).ln(), history)
                }
            };
            ends.push(if self.node[k].2 {
                (power * (ln_p + f64::from(table.ln_p(history, SPACE)))).exp()
            } else {
                0.0
            });
            texts.push((ln_p, history));
        }
        self.weighted(&ends)
    }

    /// The chances when the word that ends at a node weighs `ends` of it.
    fn weighted(&self, ends: &[f64]) -> Chances {
        let mut all = ends.to_vec();
        for k in (1..all.len()).rev() {
            all[self.up[k] as usize] += all[k];
        }
        Chances {
            node: (0..all.len())
                .map(|k| {
                    let before = all[self.up[k] as usize];
                    ((all[k] / before) as f32, (ends[k] / all[k]) as f32)
                })
                .collect(),
            more: Vec::new(),
            beside: None,
        }
    }

    /// Whether a callsign that is on the air these weeks has as many signs as `word` (tokens), and differs from it by one dot or dash of one sign (T67.65).
    pub(super) fn has_active_near(&self, word: &[u8]) -> bool {
        use cw_core::morse::pattern;
        if self.active.is_empty() {
            return false;
        }
        let is_sign = |t: &u8| {
            let text = cw_core::token::decode(&[*t]);
            text.bytes().all(|b| b.is_ascii_alphanumeric()) && pattern(*t).is_some()
        };
        let signs: Vec<u8> = (0..cw_core::consts::VOCAB as u8).filter(is_sign).collect();
        let mut other = word.to_vec();
        (0..word.len()).any(|i| {
            let Some(p) = pattern(word[i]) else {
                return false;
            };
            let has = signs.iter().any(|t| {
                other[i] = *t;
                let q = pattern(*t).unwrap_or_default();
                super::glued::is_near(p.as_bytes(), q.as_bytes()) && self.is_active(&other)
            });
            other[i] = word[i];
            has
        })
    }

    /// Number of callsigns.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether there is no callsign.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The node of a callsign (as tokens) of the list.
    pub(super) fn node_of(&self, word: &[u8]) -> Option<u32> {
        if self.is_empty() {
            return None;
        }
        let mut k = 0;
        for &t in word {
            k = self.step(k, t);
            if k == OUT {
                return None;
            }
        }
        self.node[k as usize].2.then_some(k)
    }

    /// The word (tokens) that ends at a node.
    pub(super) fn word_of(&self, node: u32) -> Vec<u8> {
        let up = |k: &u32| Some(self.up[*k as usize]).filter(|k| *k != 0);
        let mut out: Vec<u8> = std::iter::successors(Some(node).filter(|k| *k != 0), up)
            .map(|k| self.token[k as usize])
            .collect();
        out.reverse();
        out
    }

    /// Whether the list has the callsign (as tokens).
    pub fn contains(&self, word: &[u8]) -> bool {
        self.node_of(word).is_some()
    }

    /// Whether the list has the word and it looks like a callsign: letters and digits, three signs at least.
    pub(super) fn is_call(&self, word: &[u8]) -> bool {
        let digits = word.iter().filter(|t| DIGITS.contains(t)).count();
        word.len() > 2 && digits > 0 && digits < word.len() && self.contains(word)
    }

    /// Whether a callsign of the list begins with the word (as tokens), or is it.
    pub(super) fn has_start(&self, word: &[u8]) -> bool {
        let step = |k: u32, t: &u8| Some(self.step(k, *t)).filter(|k| *k != OUT);
        !self.is_empty() && word.iter().try_fold(0, step).is_some()
    }

    /// Whether the node `to` lies on the way to the callsign that ends at the node `call`.
    #[inline]
    pub(super) fn leads(&self, to: u32, call: u32) -> bool {
        let mut k = call;
        while k > to {
            k = self.up[k as usize];
        }
        k == to
    }

    /// The node after one more token, [`OUT`] without one.
    #[inline]
    pub(super) fn step(&self, k: u32, token: u8) -> u32 {
        let (first, n, _) = self.node[k as usize];
        let range = first as usize..(first + n) as usize;
        match self.token[range].iter().position(|t| *t == token) {
            Some(i) => first + i as u32,
            None => OUT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(s: &str) -> Vec<u8> {
        code::tokens(s).unwrap()
    }

    /// The chance of a callsign.
    fn chance(t: &CallTree, c: &Chances, call: &str) -> f32 {
        let (mut k, mut p) = (0, 1.0);
        for s in word(call) {
            k = t.step(k, s);
            p *= c.step(k);
        }
        p * c.ends(k)
    }

    #[test]
    fn the_tree_knows_which_callsigns_are_on_the_air() {
        let calls = ["SP9XYZ", "SP9X", "K1ABC", "K1AB", "OK1VWX"];
        let t = CallTree::new(calls).with_active(["SP9X", "K1ABC", "G4JKL", "k1ab"]);
        for (call, active) in calls.into_iter().zip([false, true, true, true, false]) {
            assert_eq!(t.is_active(&word(call)), active, "{call}");
        }
        assert!(!t.is_active(&word("G4JKL")) && !t.is_active(&word("K1A")));
        // the start of one with five signs at least, not the whole of it
        for (start, leads) in [
            ("K", true),
            ("K1AB", true),
            ("K1ABC", false),
            ("SP9", false),
        ] {
            assert_eq!(t.leads_to_active(&word(start)), leads, "{start}");
        }
        assert!(!t.leads_to_active(&word("OK1")) && !t.leads_to_active(&word("K1Q")));
        // without the list nobody knows
        let t = CallTree::new(calls);
        assert!(!t.is_active(&word("K1ABC")) && !t.leads_to_active(&word("K1")));
        assert!(!CallTree::default().leads_to_active(&word("K1")));
    }

    #[test]
    fn a_callsign_of_the_list_is_found_and_a_part_of_it_is_not() {
        let t = CallTree::new(["K1ABC", "K1ABD", "K1A", "DL2XYZ", "K1ABC", "#BAD"]);
        for c in ["K1ABC", "K1ABD", "K1A", "DL2XYZ"] {
            assert!(t.contains(&word(c)) && t.is_call(&word(c)), "{c}");
        }
        for c in ["K1AB", "K1ABCD", "DL", "N1A"] {
            assert!(!t.contains(&word(c)), "{c}");
        }
        assert!(t.len() == 4 && !t.is_empty() && CallTree::new([]).is_empty());
        assert!(!CallTree::new(["#"]).contains(&word("K1A")));
        // in the list, but not a callsign by its look
        let t = CallTree::new(["CQ", "TEST", "599"]);
        assert!(t.contains(&word("TEST")) && !t.is_call(&word("TEST")));
        assert!(!t.is_call(&word("599")) && !t.is_call(&word("CQ")));
    }

    #[test]
    fn a_word_may_be_the_start_of_a_callsign() {
        let t = CallTree::new(["K1ABC", "DL2XYZ"]);
        for (w, is_start) in [
            ("K1", true),
            ("K1ABC", true),
            ("K1ABCD", false),
            ("K2", false),
        ] {
            assert_eq!(t.has_start(&word(w)), is_start, "{w}");
        }
        assert!(!CallTree::new([]).has_start(&word("K1")));
    }

    #[test]
    fn every_callsign_is_equally_likely_until_one_counts_as_more() {
        let calls = ["K1ABC", "K1ABD", "K1A", "DL2XYZ"];
        let t = CallTree::new(calls);
        for c in calls {
            assert!((chance(&t, t.equal(), c) - 0.25).abs() < 1e-6, "{c}");
        }
        // two of them count as three and as two
        let node = |c: &str| t.node_of(&word(c)).unwrap();
        let more = t.chances([(node("K1A"), 2.0), (node("DL2XYZ"), 1.0)]);
        for (c, n) in calls.into_iter().zip([1.0, 1.0, 3.0, 2.0]) {
            assert!((chance(&t, &more, c) - n / 7.0).abs() < 1e-6, "{c}");
        }
        assert!(t.node_of(&word("K1AB")).is_none());
    }

    #[test]
    fn a_callsign_with_a_weight_is_as_likely_as_its_part_of_all_of_them() {
        let calls = [
            ("K1ABC", 6),
            ("K1ABD", 1),
            ("K1A", 2),
            ("DL2XYZ", 0),
            ("#", 9),
        ];
        let t = CallTree::with_weights(calls);
        for (c, n) in [
            ("K1ABC", 6.0),
            ("K1ABD", 1.0),
            ("K1A", 2.0),
            ("DL2XYZ", 1.0),
        ] {
            assert!((chance(&t, t.equal(), c) - n / 10.0).abs() < 1e-6, "{c}");
        }
        // one that was heard counts as so many callsigns of mean weight (2.5) more
        let heard = t.chances([(t.node_of(&word("K1ABD")).unwrap(), 4.0)]);
        assert!((chance(&t, &heard, "K1ABD") - 11.0 / 20.0).abs() < 1e-6);
        // the same weights are no weights
        let names = ["K1ABC", "K1ABD", "K1A"];
        let (a, b) = (
            CallTree::new(names),
            CallTree::with_weights(names.map(|c| (c, 7))),
        );
        for c in names {
            assert_eq!(
                chance(&a, a.equal(), c).to_bits(),
                chance(&b, b.equal(), c).to_bits()
            );
        }
        // a list is told from another one by its weights too
        let bytes = |t: &CallTree| t.bytes().collect::<Vec<u8>>();
        assert!(bytes(&a) != bytes(&b) && bytes(&a) == bytes(&CallTree::new(names)));
        assert_ne!(
            bytes(&b),
            bytes(&CallTree::with_weights(names.map(|c| (c, c.len() as u32))))
        );
        assert!(CallTree::with_weights([]).is_empty());
    }

    #[test]
    fn a_callsign_beside_the_list_is_as_likely_as_one_of_mean_weight_and_what_it_counts_more() {
        let calls = [("K1ABC", 6), ("K1ABD", 1), ("K1A", 2), ("DL2XYZ", 1)];
        let equal = CallTree::new(calls.map(|c| c.0));
        let weighted = CallTree::with_weights(calls);
        // beside the list: one that begins like one of it, the start of one, one with a stroke; each counts differently
        let beside = [("K1ABX", 2.0), ("K1AB", 0.5), ("SP9XYZ/P", 1.0)];
        for (list, listed) in [
            (&equal, [1.0, 1.0, 1.0, 1.0]),
            (&weighted, [2.4, 0.4, 0.8, 0.4]),
        ] {
            for n in [1, 3] {
                let words: Vec<Vec<u8>> = beside[..n].iter().map(|c| word(c.0)).collect();
                let tree = Arc::new(Beside::of(list, &words));
                let each = tree.calls().iter().map(|w| {
                    let of = beside.iter().find(|c| word(c.0) == *w);
                    of.unwrap().1
                });
                let each: Vec<f64> = each.collect();
                let node = list.node_of(&word("K1ABD")).unwrap();
                let chances = tree.chances(list, [(node, 4.0)], each);
                // the callsigns of the list are still told by their nodes in it
                assert_eq!(chances.more(), [(node, 4.0)]);
                let all = chances.tree(list);
                assert_eq!(all.len(), 4 + n);
                let extra: f64 = beside[..n].iter().map(|c| 1.0 + c.1).sum();
                let total = listed.iter().sum::<f64>() + 4.0 + extra;
                for (i, (call, _)) in calls.into_iter().enumerate() {
                    let want = listed[i] + if i == 1 { 4.0 } else { 0.0 };
                    let got = f64::from(chance(all, &chances, call));
                    assert!((got - want / total).abs() < 1e-6, "{call} {n}: {got}");
                }
                for (call, more) in &beside[..n] {
                    let got = f64::from(chance(all, &chances, call));
                    assert!(
                        (got - (1.0 + more) / total).abs() < 1e-6,
                        "{call} {n}: {got}"
                    );
                }
                assert!(n == 3 || !all.contains(&word("K1AB")));
            }
        }
        // one that the list has is there once, and an empty list takes them alone
        let tree = Beside::of(&equal, &[word("K1ABC"), word("K1ABC")]);
        assert_eq!((tree.tree.len(), tree.calls().len()), (4, 1));
        let empty = CallTree::new([]);
        let tree = Arc::new(Beside::of(&empty, &[word("SP9XYZ")]));
        let chances = tree.chances(&empty, [(7, 1.0)], vec![0.0]);
        assert!((chance(chances.tree(&empty), &chances, "SP9XYZ") - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_word_has_the_form_of_a_callsign_or_not() {
        let yes = [
            "K1ABC",
            "SP9XYZ",
            "9A1A",
            "3Z1AB",
            "F5A",
            "2E0AAA",
            "R100AB",
            "SP9XYZ/P",
            "F/SP9XYZ",
            "SP9XYZ/QRP",
            "EA8/SP9XYZ/P",
        ];
        let no = [
            "CQ",
            "TEST",
            "5NN",
            "599K1A",
            "K1",
            "ABC",
            "73",
            "SP9XYZ1",
            "K1ABCDE",
            "ABC1DE",
            "SP9XYZ/PORTABLE",
            "F/SP9XYZ/P/QRP",
            "DL1A/DL2B",
            "SP9XYZ/",
            "DESP9XYZ",
        ];
        for (words, is_one) in [(&yes[..], true), (&no[..], false)] {
            for w in words {
                assert_eq!(has_form(&word(w)), is_one, "{w}");
            }
        }
        // no longer than an order of a reading takes
        assert!(has_form(&word("EA8/SP9XYZ/QRP")) && !has_form(&word("SV5A/SP9XYZ/QRP")));
    }

    #[test]
    fn an_active_callsign_one_dot_or_dash_off_is_found() {
        let calls = ["SP9XYG", "K1ABC"];
        let t = CallTree::new(calls).with_active(["SP9XYG"]);
        for (w, is_near) in [
            // a dot less, one more dot, a dash for a dot
            ("SP9XYZ", true),
            ("SP9XYO", true),
            ("SP9XYQ", true),
            // itself, two signs off, one sign less, one that is not on the air
            ("SP9XYG", false),
            ("SP9XNZ", false),
            ("SP9XY", false),
            ("K1ABD", false),
        ] {
            assert_eq!(t.has_active_near(&word(w)), is_near, "{w}");
        }
        assert!(!CallTree::new(calls).has_active_near(&word("SP9XYZ")));
    }

    #[test]
    fn a_node_leads_to_the_callsigns_after_it() {
        let t = CallTree::new(["K1ABC", "K1ABD", "DL2XYZ"]);
        let at = |s: &str| word(s).iter().fold(0, |k, &c| t.step(k, c));
        assert!(t.leads(at("K1A"), at("K1ABC")) && t.leads(0, at("K1ABC")));
        assert!(!t.leads(at("K1ABD"), at("K1ABC")) && !t.leads(at("DL"), at("K1ABC")));
        assert_eq!(t.step(at("K1"), 6), OUT);
    }
}
